import { describe, expect, it } from 'vitest';
import { latestStatus, projectLayout } from './workspace';
import type { GitStatus } from '../services/tauri/types';

const baseline: GitStatus = {
  repositoryId: 'project', branch: 'main', upstream: null, ahead: null, behind: null,
  staged: [], unstaged: [], conflicts: [], untracked: [], isDetachedHead: false, isUnborn: false, revision: 2,
};

describe('workspace state', () => {
  it('keeps the newer status when a command finishes after a watcher event', () => {
    expect(latestStatus(baseline, { ...baseline, revision: 1 })).toBe(baseline);
    expect(latestStatus(baseline, { ...baseline, revision: 3 }).revision).toBe(3);
  });

  it('loads a complete layout from a partial older saved layout', () => {
    expect(projectLayout({ sidebar: false }).sidebar).toBe(false);
    expect(projectLayout({ sidebar: false }).terminal).toBe(true);
  });
});
