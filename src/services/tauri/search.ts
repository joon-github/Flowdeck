import { invoke } from '@tauri-apps/api/core';

export interface TextQuery {
  query: string;
  caseSensitive: boolean;
  wholeWord: boolean;
  regex: boolean;
  include: string;
  exclude: string;
}

export interface TextMatch {
  path: string;
  line: number;
  character: number;
  preview: string;
  previewStart: number;
}

export interface TextSearch {
  matches: TextMatch[];
  truncated: boolean;
}

export const searchApi = {
  files: (repositoryId: string) => invoke<string[]>('search_files', { repositoryId }),
  text: (repositoryId: string, query: TextQuery) => invoke<TextSearch>('search_text', { repositoryId, query }),
};
