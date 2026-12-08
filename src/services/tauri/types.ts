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

export interface DirectoryEntry {
  name: string;
  kind: 'directory' | 'file';
}

export type FilePreviewData =
  | { kind: 'text'; text: string; truncated: boolean }
  | { kind: 'image'; mime: string; base64: string }
  | { kind: 'binary' | 'tooLarge' };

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
  inProgress: InProgress | null;
  head: string | null;
  revision: number;
}

export type InProgress = 'merge' | 'rebase' | 'cherryPick' | 'revert';
export type ResetMode = 'soft' | 'mixed' | 'hard';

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
  | { type: 'setUpstream'; upstream: string }
  | { type: 'checkoutCommit' | 'revert'; hash: string }
  | { type: 'switchPrevious' | 'forcePush' }
  | { type: 'createBranchAt'; name: string; hash: string; checkout: boolean }
  | { type: 'cherryPick'; hash: string; noCommit: boolean }
  | { type: 'restoreTo'; hash: string; push: boolean }
  | { type: 'reset'; hash: string; mode: ResetMode; forcePush: boolean }
  | { type: 'createTag'; name: string; hash: string; message: string | null; remote: string | null }
  | { type: 'deleteTag'; name: string }
  | { type: 'pushTag'; name: string; remote: string }
  | { type: 'merge'; reference: string; noFf: boolean }
  | { type: 'rebase'; reference: string }
  | { type: 'resolve'; resolution: 'continue' | 'skip' | 'abort' };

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

export type DockPosition = 'top' | 'bottom' | 'left' | 'right';

export interface ProjectLayout {
  sidebar: boolean;
  terminal: boolean;
  diff: boolean;
  expanded: boolean;
  horizontal: Record<string, number>;
  vertical: Record<string, number>;
  terminalPosition: DockPosition;
  sideBySide: Record<string, number>;
  sidebarPosition: DockPosition;
  sidebarVertical: Record<string, number>;
}

export interface ProjectUI {
  commitMessage: string;
  selection: FileSelection | null;
  layout: ProjectLayout;
}

export type CommitAiProvider = 'cursor' | 'codex' | 'claude';
export type CommitAiSelection = CommitAiProvider | 'auto';

export interface CommitAiSettings {
  provider: CommitAiSelection;
  language: 'history' | 'ko' | 'en' | 'custom';
  customLanguage: string;
  style: 'history' | 'conventional' | 'simple' | 'custom';
  customInstructions: string;
  fallback: boolean;
  order: CommitAiProvider[];
  allowed: CommitAiProvider[];
  models: Partial<Record<CommitAiProvider, string>>;
  enabled: boolean;
  accepted: boolean;
}

export interface Preferences {
  theme: 'dark' | 'light';
  terminalFontSize: number;
  separateUntracked: boolean;
  agentCommands: AgentCommands;
  projectAgentCommands: Record<string, AgentCommands>;
  commitAi?: CommitAiSettings;
  projectCommitAi?: Record<string, Partial<CommitAiSettings>>;
  activeId: string | null;
  projectOrder?: string[];
  projects: Record<string, ProjectUI>;
  recent: Pick<Repository, 'name' | 'rootPath'>[];
}

export interface Commit {
  hash: string;
  author: string;
  date: string;
  message: string;
  refs: string[];
  parents: string[];
}

export interface HistoryFile {
  path: string;
  originalPath?: string;
  status: string;
}

export interface ConflictData {
  base: string | null;
  ours: string | null;
  theirs: string | null;
  current: string | null;
  snapshot: string;
  editable: boolean;
  reason?: string | null;
  markerSize?: number | null;
}

export type ConflictResolution =
  | { type: 'ours' | 'theirs' | 'delete' }
  | { type: 'manual'; content: string };

export interface StashEntry {
  selector: string;
  hash: string;
  message: string;
}

export type StashAction =
  | { type: 'create'; message?: string; includeUntracked: boolean }
  | { type: 'apply' | 'pop'; selector: string; hash: string; restoreIndex: boolean }
  | { type: 'drop'; selector: string; hash: string };

export interface WorktreeEntry {
  path: string;
  branch: string | null;
  main: boolean;
  current: boolean;
  locked: boolean;
  prunable: boolean;
  dirty: boolean | null;
}
