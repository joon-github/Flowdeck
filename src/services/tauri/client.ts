import { invoke, isTauri } from '@tauri-apps/api/core';
import { listen } from '@tauri-apps/api/event';
import type { Branch, Commit, FileSelection, GitDiff, GitOperation, GitStatus, HistoryFile, OperationResult, Preferences, Repository } from './types';

export const nativeAvailable = isTauri();
export const errorMessage = (error: unknown): string => error instanceof Error ? error.message : String(error);

export const api = {
  projects: () => invoke<Repository[]>('repository_list'),
  add: (path: string) => invoke<Repository>('repository_add', { path }),
  remove: (repositoryId: string) => invoke<void>('repository_remove', { repositoryId }),
  activate: (repositoryId: string | null) => invoke<void>('repository_activate', { repositoryId }),
  rename: (repositoryId: string, name: string) => invoke<Repository>('repository_rename', { repositoryId, name }),
  openFile: (repositoryId: string, path: string, reveal: boolean) => invoke<void>('repository_open_file', { repositoryId, path, reveal }),
  status: (repositoryId: string) => invoke<GitStatus>('git_status', { repositoryId }),
  diff: (repositoryId: string, selection: FileSelection) => invoke<GitDiff>('git_diff', { repositoryId, ...selection }),
  history: (repositoryId: string) => invoke<Commit[]>('git_history', { repositoryId }),
  historyFiles: (repositoryId: string, hash: string) => invoke<HistoryFile[]>('git_history_files', { repositoryId, hash }),
  historyDiff: (repositoryId: string, hash: string, file: HistoryFile) =>
    invoke<GitDiff>('git_history_diff', { repositoryId, hash, path: file.path, originalPath: file.originalPath }),
  branches: (repositoryId: string) => invoke<Branch[]>('git_branches', { repositoryId }),
  remotes: (repositoryId: string) => invoke<string[]>('git_remotes', { repositoryId }),
  operate: (repositoryId: string, operation: GitOperation) => invoke<OperationResult>('git_operate', { repositoryId, operation }),
  onStatus: (callback: (status: GitStatus) => void) => listen<GitStatus>('git:status-changed', ({ payload }) => callback(payload)),
  load: () => invoke<Partial<Preferences> | null>('settings_load'),
  save: (value: Preferences) => invoke<void>('settings_save', { value }),
};
