import { invoke, isTauri } from '@tauri-apps/api/core';
import { listen } from '@tauri-apps/api/event';
import type { Branch, Commit, ConflictData, ConflictResolution, DirectoryEntry, FilePreviewData, FileSelection, GitDiff, GitOperation, GitStatus, HistoryFile, OperationResult, Preferences, Repository, StashAction, StashEntry, WorktreeEntry } from './types';

export const nativeAvailable = isTauri();
export const errorMessage = (error: unknown): string => error instanceof Error ? error.message : String(error);

export const api = {
  projects: () => invoke<Repository[]>('repository_list'),
  add: (path: string) => invoke<Repository>('repository_add', { path }),
  remove: (repositoryId: string) => invoke<void>('repository_remove', { repositoryId }),
  activate: (repositoryId: string | null) => invoke<void>('repository_activate', { repositoryId }),
  rename: (repositoryId: string, name: string) => invoke<Repository>('repository_rename', { repositoryId, name }),
  listDirectory: (repositoryId: string, path: string) => invoke<DirectoryEntry[]>('repository_list_directory', { repositoryId, path }),
  previewFile: (repositoryId: string, path: string) => invoke<FilePreviewData>('repository_preview_file', { repositoryId, path }),
  saveFile: (repositoryId: string, path: string, expected: string, text: string) =>
    invoke<void>('repository_save_file', { repositoryId, path, expected, text }),
  openFolder: (repositoryId: string) => invoke<void>('repository_open_folder', { repositoryId }),
  openFile: (repositoryId: string, path: string, reveal: boolean) => invoke<void>('repository_open_file', { repositoryId, path, reveal }),
  status: (repositoryId: string) => invoke<GitStatus>('git_status', { repositoryId }),
  diff: (repositoryId: string, selection: FileSelection) => invoke<GitDiff>('git_diff', { repositoryId, ...selection }),
  applyPartial: (repositoryId: string, selection: FileSelection, snapshot: string, hunk: number, lines?: number[]) =>
    invoke<void>('git_apply_partial', { repositoryId, ...selection, snapshot, hunk, lines }),
  conflict: (repositoryId: string, path: string) => invoke<ConflictData>('git_conflict', { repositoryId, path }),
  resolveConflict: (repositoryId: string, path: string, snapshot: string, resolution: ConflictResolution) =>
    invoke<void>('git_conflict_resolve', { repositoryId, path, snapshot, resolution }),
  stashes: (repositoryId: string) => invoke<StashEntry[]>('git_stashes', { repositoryId }),
  stashChange: (repositoryId: string, action: StashAction) => invoke<void>('git_stash_change', { repositoryId, action }),
  worktrees: (repositoryId: string) => invoke<WorktreeEntry[]>('git_worktrees', { repositoryId }),
  worktreeCreate: (repositoryId: string, parent: string, folder: string, branch?: string | null, createBranch = false) =>
    invoke<string>('git_worktree_create', { repositoryId, parent, folder, branch, createBranch }),
  worktreeOpen: (repositoryId: string, path: string) =>
    invoke<void>('git_worktree_open', { repositoryId, path }),
  worktreeRemove: (repositoryId: string, path: string) =>
    invoke<void>('git_worktree_remove', { repositoryId, path }),
  history: (repositoryId: string, graph = false) => invoke<Commit[]>('git_history', { repositoryId, graph }),
  historyFiles: (repositoryId: string, hash: string) => invoke<HistoryFile[]>('git_history_files', { repositoryId, hash }),
  historyDiff: (repositoryId: string, hash: string, file: HistoryFile) =>
    invoke<GitDiff>('git_history_diff', { repositoryId, hash, path: file.path, originalPath: file.originalPath }),
  branches: (repositoryId: string) => invoke<Branch[]>('git_branches', { repositoryId }),
  remotes: (repositoryId: string) => invoke<string[]>('git_remotes', { repositoryId }),
  operate: (repositoryId: string, operation: GitOperation) => invoke<OperationResult>('git_operate', { repositoryId, operation }),
  onStatus: (callback: (status: GitStatus) => void) => listen<GitStatus>('git:status-changed', ({ payload }) => callback(payload)),
  onRepositoryChanged: (callback: () => void) => listen<string>('repository:changed', () => callback()),
  load: () => invoke<Partial<Preferences> | null>('settings_load'),
  save: (value: Preferences) => invoke<void>('settings_save', { value }),
};
