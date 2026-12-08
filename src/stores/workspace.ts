import { create } from 'zustand';
import type { AgentCommands, DockPosition, GitStatus, Preferences, ProjectLayout, ProjectUI, Repository } from '../services/tauri/types';

const baseLayout: ProjectLayout = {
  sidebar: false, terminal: true, diff: false, expanded: false,
  horizontal: { sidebar: 25, workarea: 75 },
  vertical: { diff: 60, terminal: 40 },
  terminalPosition: 'bottom',
  sideBySide: { diff: 58, terminal: 42 },
  sidebarPosition: 'left',
  sidebarVertical: { sidebar: 30, workarea: 70 },
};

const initialPreferences: Preferences = {
  theme: 'dark',
  terminalFontSize: 12,
  separateUntracked: false,
  agentCommands: {},
  projectAgentCommands: {},
  activeId: null,
  projects: {},
  recent: [],
};

function terminalFontSize(value: unknown) {
  return typeof value === 'number' && Number.isFinite(value)
    ? Math.max(8, Math.min(28, Math.round(value)))
    : initialPreferences.terminalFontSize;
}

function dockPosition(value: unknown, fallback: DockPosition): DockPosition {
  return value === 'top' || value === 'bottom' || value === 'left' || value === 'right' ? value : fallback;
}

export function projectLayout(saved?: Partial<ProjectLayout>): ProjectLayout {
  return {
    ...baseLayout, ...saved,
    terminalPosition: dockPosition(saved?.terminalPosition, baseLayout.terminalPosition),
    sidebarPosition: dockPosition(saved?.sidebarPosition, baseLayout.sidebarPosition),
  };
}

export function isSidebarToggle(event: Pick<KeyboardEvent, 'key' | 'metaKey' | 'ctrlKey' | 'altKey' | 'shiftKey' | 'repeat' | 'isComposing'>) {
  if (event.repeat || event.altKey || event.shiftKey || event.isComposing) return false;
  return (event.metaKey || event.ctrlKey) && event.key.toLowerCase() === 'b';
}

export function isTerminalToggle(event: Pick<KeyboardEvent, 'key' | 'metaKey' | 'ctrlKey' | 'altKey' | 'shiftKey' | 'repeat' | 'isComposing'>) {
  if (event.repeat || event.altKey || event.shiftKey || event.ctrlKey || event.isComposing) return false;
  return event.metaKey && event.key.toLowerCase() === 'j';
}

export function nextSidebar(open: boolean): Partial<ProjectLayout> {
  return open ? { sidebar: false } : { sidebar: true, expanded: false };
}

export function projectState(saved?: ProjectUI): ProjectUI {
  return { commitMessage: '', selection: null, ...saved, layout: projectLayout(saved?.layout) };
}

export function latestStatus(current: GitStatus | undefined, incoming: GitStatus): GitStatus {
  return current && current.revision >= incoming.revision ? current : incoming;
}

function recentProjects(recent: Preferences['recent'], repo: Repository): Preferences['recent'] {
  return [
    { name: repo.name, rootPath: repo.rootPath },
    ...recent.filter((item) => item.rootPath !== repo.rootPath),
  ].slice(0, 12);
}

function ordered(repositories: Repository[], order: string[] | undefined) {
  if (!order?.length) return repositories;
  const rank = new Map(order.map((id, index) => [id, index]));
  return repositories
    .map((repo, index) => ({ repo, rank: rank.get(repo.id) ?? order.length + index }))
    .sort((left, right) => left.rank - right.rank)
    .map(({ repo }) => repo);
}

interface State {
  ready: boolean;
  repositories: Repository[];
  statuses: Record<string, GitStatus>;
  busy: Record<string, boolean>;
  running: Record<string, boolean>;
  preferences: Preferences;
  initialize: (repositories: Repository[], saved: Partial<Preferences> | null) => void;
  select: (id: string) => void;
  add: (repo: Repository) => void;
  /** Shows repositories added elsewhere, such as from the phone, without switching to them. */
  include: (repositories: Repository[]) => void;
  rename: (repo: Repository) => void;
  reorder: (id: string, targetId: string, side: 'before' | 'after') => void;
  remove: (id: string) => void;
  putStatus: (status: GitStatus) => void;
  setBusy: (id: string, busy: boolean) => void;
  setRunning: (id: string, running: boolean) => void;
  agentCommandsFor: (rootPath: string) => AgentCommands;
  saveProjectAgents: (rootPath: string, commands: AgentCommands) => void;
  editPreferences: (patch: Partial<Preferences>) => void;
  adjustTerminalFontSize: (delta: 1 | -1) => void;
  editProject: (id: string, patch: Partial<ProjectUI>) => void;
  editLayout: (id: string, patch: Partial<ProjectLayout>) => void;
}

export const useWorkspace = create<State>()((set, get) => ({
  ready: false,
  repositories: [],
  statuses: {},
  busy: {},
  running: {},
  preferences: initialPreferences,
  initialize: (repositories, saved) => set(() => {
    const preferences = { ...initialPreferences, ...saved };
    preferences.terminalFontSize = terminalFontSize(preferences.terminalFontSize);
    preferences.activeId = repositories.some(({ id }) => id === preferences.activeId)
      ? preferences.activeId
      : repositories[0]?.id ?? null;
    preferences.projects = Object.fromEntries(repositories.map(({ id }) => [id, projectState(preferences.projects[id])]));
    return { repositories: ordered(repositories, preferences.projectOrder), preferences, ready: true };
  }),
  select: (activeId) => set((state) => {
    const repo = state.repositories.find(({ id }) => id === activeId);
    if (!repo) return state;
    return { preferences: { ...state.preferences, activeId, recent: recentProjects(state.preferences.recent, repo) } };
  }),
  include: (incoming) => set((state) => {
    const added = incoming.filter((repo) => !state.repositories.some(({ id }) => id === repo.id));
    if (!added.length) return state;
    const projects = { ...state.preferences.projects };
    for (const repo of added) projects[repo.id] = projectState(projects[repo.id]);
    return {
      repositories: [...state.repositories, ...added],
      preferences: { ...state.preferences, activeId: state.preferences.activeId ?? added[0].id, projects },
    };
  }),
  add: (repo) => set((state) => {
    const repositories = state.repositories.some(({ id }) => id === repo.id)
      ? state.repositories.map((other) => other.id === repo.id ? repo : other)
      : [...state.repositories, repo];
    return {
      repositories,
      preferences: {
        ...state.preferences,
        activeId: repo.id,
        projects: { ...state.preferences.projects, [repo.id]: projectState(state.preferences.projects[repo.id]) },
        recent: recentProjects(state.preferences.recent, repo),
      },
    };
  }),
  rename: (repo) => set((state) => ({
    repositories: state.repositories.map((item) => item.id === repo.id ? repo : item),
    preferences: { ...state.preferences, recent: recentProjects(state.preferences.recent, repo) },
  })),
  reorder: (id, targetId, side) => set((state) => {
    const from = state.repositories.findIndex((repo) => repo.id === id);
    const target = state.repositories.findIndex((repo) => repo.id === targetId);
    if (from < 0 || target < 0) return state;
    const boundary = side === 'after' ? target + 1 : target;
    const to = from < boundary ? boundary - 1 : boundary;
    if (from === to) return state;
    const repositories = [...state.repositories];
    const [moved] = repositories.splice(from, 1);
    repositories.splice(to, 0, moved);
    return { repositories, preferences: { ...state.preferences, projectOrder: repositories.map((repo) => repo.id) } };
  }),
  remove: (id) => set((state) => {
    const oldIndex = state.repositories.findIndex((item) => item.id === id);
    if (oldIndex < 0) return state;
    const repositories = state.repositories.filter((item) => item.id !== id);
    const activeId = state.preferences.activeId === id
      ? repositories[Math.min(oldIndex, repositories.length - 1)]?.id ?? null
      : state.preferences.activeId;
    const projects = { ...state.preferences.projects };
    const statuses = { ...state.statuses };
    const running = { ...state.running };
    const busy = { ...state.busy };
    delete projects[id];
    delete statuses[id];
    delete running[id];
    delete busy[id];
    return { repositories, statuses, running, busy, preferences: { ...state.preferences, activeId, projects } };
  }),
  putStatus: (status) => set((state) => {
    if (!state.repositories.some(({ id }) => id === status.repositoryId)) return state;
    const previous = state.statuses[status.repositoryId];
    const next = latestStatus(previous, status);
    if (previous === next) return state;
    return { statuses: { ...state.statuses, [status.repositoryId]: next } };
  }),
  setBusy: (id, busy) => set((state) => state.repositories.some((repo) => repo.id === id)
    ? { busy: { ...state.busy, [id]: busy } } : state),
  setRunning: (id, running) => set((state) => state.repositories.some((repo) => repo.id === id) && Boolean(state.running[id]) !== running
    ? { running: { ...state.running, [id]: running } } : state),
  agentCommandsFor: (rootPath) => {
    const { agentCommands, projectAgentCommands } = get().preferences;
    return { ...agentCommands, ...projectAgentCommands[rootPath] };
  },
  saveProjectAgents: (rootPath, commands) => set(({ preferences }) => {
    const projectAgentCommands = { ...preferences.projectAgentCommands };
    if (Object.keys(commands).length) projectAgentCommands[rootPath] = commands;
    else delete projectAgentCommands[rootPath];
    return { preferences: { ...preferences, projectAgentCommands } };
  }),
  editPreferences: (patch) => set((state) => ({ preferences: { ...state.preferences, ...patch } })),
  adjustTerminalFontSize: (delta) => set((state) => {
    const size = terminalFontSize(state.preferences.terminalFontSize + delta);
    if (size === state.preferences.terminalFontSize) return state;
    return { preferences: { ...state.preferences, terminalFontSize: size } };
  }),
  editProject: (id, patch) => set((state) => {
    if (!state.repositories.some((repo) => repo.id === id)) return state;
    const projects = state.preferences.projects;
    return { preferences: { ...state.preferences, projects: { ...projects, [id]: { ...projectState(projects[id]), ...patch } } } };
  }),
  editLayout: (id, patch) => {
    const state = get();
    state.editProject(id, { layout: { ...projectLayout(state.preferences.projects[id]?.layout), ...patch } });
  },
}));

export const changeCount = (status?: GitStatus): number => status
  ? new Set([...status.staged, ...status.unstaged, ...status.untracked, ...status.conflicts].map(({ path }) => path)).size
  : 0;
