export interface Repository {
  id: string;
  name: string;
  path: string;
  rootPath: string;
  gitDir: string;
  commonGitDir: string;
  createdAt: number;
  lastOpenedAt: number;
}

export interface GitFile {
  path: string;
  originalPath?: string | null;
  indexStatus: string;
  workTreeStatus: string;
}

export interface GitStatus {
  repositoryId: string;
  branch: string | null;
  upstream: string | null;
  ahead: number | null;
  behind: number | null;
  staged: GitFile[];
  unstaged: GitFile[];
  conflicts: GitFile[];
  untracked: GitFile[];
  isDetachedHead: boolean;
  isUnborn: boolean;
  revision: number;
}

export type DiffKind = 'staged' | 'unstaged' | 'untracked' | 'conflict';

export interface FileSelection {
  path: string;
  originalPath?: string | null;
  kind: DiffKind;
}

export interface GitDiff {
  patch: string;
  before: string;
  after: string;
  binary: boolean;
  tooLarge: boolean;
}

export interface Branch {
  name: string;
  current: boolean;
  remote: boolean;
}

export type GitOperation =
  | { type: 'stage' | 'unstage'; path: string; originalPath?: string | null }
  | { type: 'stageAll' | 'unstageAll' | 'push' | 'sync' | 'previousMessage' }
  | { type: 'discard'; path: string }
  | { type: 'commit'; message: string; amend: boolean; push?: boolean; all?: boolean }
  | { type: 'publish'; remote: string; branch: string }
  | { type: 'pull'; strategy: 'ffOnly' | 'merge' | 'rebase' }
  | { type: 'fetch'; remote?: string }
  | { type: 'switchBranch'; name: string; remote: boolean }
  | { type: 'createBranch' | 'deleteBranch'; name: string }
  | { type: 'renameBranch'; name: string; newName: string }
  | { type: 'setUpstream'; upstream: string };

export interface OperationResult {
  message: string;
  committed: boolean;
}

export interface GitViewProps {
  repository: Repository;
  status: GitStatus | null;
  selection: FileSelection | null;
  commitMessage: string;
  separateUntracked: boolean;
  busy: boolean;
  onSelect: (selection: FileSelection | null) => void;
  onCommitMessage: (value: string) => void;
  onOperation: (operation: GitOperation) => Promise<OperationResult | undefined>;
  onRefresh: () => void;
  onError: (msg: string) => void;
}

export type Agent = 'cursor' | 'codex' | 'claude' | 'opencode';
export type AgentCommands = Partial<Record<Agent, { command: string; args: string[] }>>;

export interface ProjectLayout {
  sidebar: boolean;
  terminal: boolean;
  diff: boolean;
  expanded: boolean;
  horizontal: Record<string, number>;
  vertical: Record<string, number>;
}

export interface ProjectUI {
  commitMessage: string;
  selection: FileSelection | null;
  layout: ProjectLayout;
}

export interface Preferences {
  theme: 'dark' | 'light';
  separateUntracked: boolean;
  agentCommands: AgentCommands;
  activeId: string | null;
  projects: Record<string, ProjectUI>;
  recent: Pick<Repository, 'name' | 'rootPath'>[];
}

export interface Commit {
  hash: string;
  author: string;
  date: string;
  message: string;
  refs: string[];
}

export interface HistoryFile {
  path: string;
  originalPath?: string;
  status: string;
}
