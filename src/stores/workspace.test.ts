import { describe, expect, it } from 'vitest';
import { isSidebarToggle, isTerminalToggle, latestStatus, nextSidebar, projectLayout, useWorkspace } from './workspace';
import type { GitStatus, Repository } from '../services/tauri/types';

const baseline: GitStatus = {
  repositoryId: 'project', branch: 'main', upstream: null, ahead: null, behind: null,
  staged: [], unstaged: [], conflicts: [], untracked: [], isDetachedHead: false, isUnborn: false, inProgress: null, head: null, revision: 2,
};

describe('workspace state', () => {
  it('keeps the newer status when a command finishes after a watcher event', () => {
    expect(latestStatus(baseline, { ...baseline, revision: 1 })).toBe(baseline);
    expect(latestStatus(baseline, { ...baseline, revision: 3 }).revision).toBe(3);
  });

  it('loads a complete layout from a partial older saved layout', () => {
    expect(projectLayout({ sidebar: false }).sidebar).toBe(false);
    expect(projectLayout({ sidebar: false }).terminal).toBe(true);
    const old = projectLayout({ vertical: { diff: 70, terminal: 30 } });
    expect(old.terminalPosition).toBe('bottom');
    expect(old.sidebarPosition).toBe('left');
    expect(old.vertical).toEqual({ diff: 70, terminal: 30 });
    expect(old.sideBySide.terminal).toBeGreaterThan(0);
  });

  it('shows only the terminal for new projects and keeps each project layout when switching', () => {
    const repo = (id: string) => ({ id, name: id, path: `/${id}`, rootPath: `/${id}`, gitDir: `/${id}/.git`, commonGitDir: `/${id}/.git`, createdAt: 0, lastOpenedAt: 0 }) as Repository;
    expect(projectLayout()).toMatchObject({ sidebar: false, diff: false, terminal: true });
    const store = useWorkspace.getState();
    store.initialize([repo('one'), repo('two')], null);
    store.select('two');
    store.editLayout('two', { sidebar: true, diff: true });
    store.select('one');
    store.select('two');
    expect(useWorkspace.getState().preferences.projects.two.layout).toMatchObject({ sidebar: true, diff: true });
    expect(useWorkspace.getState().preferences.projects.one.layout).toMatchObject({ sidebar: false, diff: false, terminal: true });
    store.initialize([], null);
  });

  it('restores saved positions for the sidebar and the terminal', () => {
    const layout = projectLayout({ sidebarPosition: 'bottom', terminalPosition: 'top' });
    expect(layout.sidebarPosition).toBe('bottom');
    expect(layout.terminalPosition).toBe('top');
  });

  it('restores terminal font size and bounds adjustments', () => {
    const workspace = useWorkspace.getState();
    workspace.initialize([], null);
    expect(useWorkspace.getState().preferences.terminalFontSize).toBe(12);
    workspace.initialize([], { terminalFontSize: 27 });
    workspace.adjustTerminalFontSize(1);
    workspace.adjustTerminalFontSize(1);
    expect(useWorkspace.getState().preferences.terminalFontSize).toBe(28);
    workspace.initialize([], { terminalFontSize: 1 });
    workspace.adjustTerminalFontSize(-1);
    expect(useWorkspace.getState().preferences.terminalFontSize).toBe(8);
    workspace.initialize([], null);
  });

  it('folds the open left panel with Command+B and opens it again', () => {
    const shortcut = { key: 'b', metaKey: true, ctrlKey: false, altKey: false, shiftKey: false, repeat: false, isComposing: false };
    expect(isSidebarToggle(shortcut)).toBe(true);
    expect(isSidebarToggle({ ...shortcut, key: 'B', metaKey: false, ctrlKey: true })).toBe(true);
    expect(isSidebarToggle({ ...shortcut, shiftKey: true })).toBe(false);
    expect(isSidebarToggle({ ...shortcut, repeat: true })).toBe(false);
    expect(isTerminalToggle({ ...shortcut, key: 'j' })).toBe(true);
    expect(isTerminalToggle({ ...shortcut, key: 'j', metaKey: false, ctrlKey: true })).toBe(false);
    expect(nextSidebar(true)).toEqual({ sidebar: false });
    expect(nextSidebar(false)).toEqual({ sidebar: true, expanded: false });
  });
});

describe('project Agent CLI settings', () => {
  const project = (id: string, path: string): Repository => ({
    id, name: id, path, rootPath: path, gitDir: path + '/.git', commonGitDir: path + '/.git',
    createdAt: 0, lastOpenedAt: 0,
  });
  const first = project('first', '/repos/first');
  const second = project('second', '/repos/second');
  const defaults = { codex: { command: 'codex', args: ['--default'] }, claude: { command: 'claude', args: [] } };

  it('inherits previous global preferences and persists an independent override by Worktree path', () => {
    const store = useWorkspace.getState();
    store.initialize([first, second], { agentCommands: defaults });
    expect(store.agentCommandsFor(first.rootPath)).toEqual(defaults);

    const override = { codex: { command: '/opt/bin/codex', args: ['--project'] } };
    store.saveProjectAgents(first.rootPath, override);
    expect(store.agentCommandsFor(first.rootPath)).toEqual({ ...defaults, ...override });
    expect(store.agentCommandsFor(second.rootPath)).toEqual(defaults);

    const saved = JSON.parse(JSON.stringify(useWorkspace.getState().preferences));
    store.initialize([project('new-id', first.rootPath), second], saved);
    expect(store.agentCommandsFor(first.rootPath)).toEqual({ ...defaults, ...override });
    store.saveProjectAgents(first.rootPath, {});
    expect(store.agentCommandsFor(first.rootPath)).toEqual(defaults);
  });

  it('reorders project tabs and restores the saved order with new projects last', () => {
    const repo = (id: string) => ({ id, name: id, path: `/${id}`, rootPath: `/${id}`, gitDir: `/${id}/.git`, commonGitDir: `/${id}/.git`, createdAt: 0, lastOpenedAt: 0 }) as Repository;
    const store = useWorkspace.getState();
    const ids = () => useWorkspace.getState().repositories.map(({ id }) => id);
    store.initialize([repo('a'), repo('b'), repo('c')], null);
    store.reorder('a', 'c', 'after');
    expect(ids()).toEqual(['b', 'c', 'a']);
    store.reorder('a', 'b', 'before');
    expect(ids()).toEqual(['a', 'b', 'c']);
    store.reorder('c', 'b', 'before');
    expect(ids()).toEqual(['a', 'c', 'b']);
    const saved = useWorkspace.getState().preferences.projectOrder;
    expect(saved).toEqual(['a', 'c', 'b']);
    store.initialize([repo('a'), repo('b'), repo('d'), repo('c')], { projectOrder: saved });
    expect(ids()).toEqual(['a', 'c', 'b', 'd']);
    store.initialize([], null);
  });
});
