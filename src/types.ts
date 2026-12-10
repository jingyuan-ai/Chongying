export type FileStatus = "ok" | "missing" | "unreadable";

export interface FileEntry {
  path: string;
  name: string;
  md5: string;
  size: number;
  mtimeMs: number;
  status: FileStatus;
  rootPath: string;
  hardlinkKey: string | null;
  dirty: boolean;
}

export interface DuplicateGroup {
  md5: string;
  files: FileEntry[];
  fileCount: number;
  totalBytes: number;
  reclaimableBytes: number;
  hiddenResolved: boolean;
}

export interface DuplicatePage {
  totalGroups: number;
  hiddenResolved: number;
  actionableGroups: number;
  reclaimableBytes: number;
  duplicateFiles: number;
  offset: number;
  limit: number;
  groups: DuplicateGroup[];
}

export interface MissingPage {
  total: number;
  offset: number;
  limit: number;
  unreadableCount: number;
  files: FileEntry[];
}

export interface RootInfo {
  path: string;
  addedAtMs: number;
  lastScannedAtMs: number | null;
  fileCount: number;
  missingCount: number;
  exists: boolean;
}

export interface Stats {
  fileCount: number;
  missingCount: number;
  unreadableCount: number;
  rootCount: number;
  resolvedCount: number;
  dbPath: string;
  cpuCount: number;
}

export interface ScanReport {
  roots: string[];
  filesSeen: number;
  filesHashed: number;
  filesSkipped: number;
  filesMissing: number;
  bytesHashed: number;
  warnings: string[];
  warningCount: number;
  elapsedMs: number;
  cancelled: boolean;
}

export interface ProgressSnapshot {
  running: boolean;
  kind: string;
  phase: string;
  filesSeen: number;
  filesTotal: number;
  filesHashed: number;
  filesSkipped: number;
  filesMissing: number;
  bytesHashed: number;
  currentPath: string;
  startedMs: number;
  elapsedMs: number;
  jobId: number;
  cancelled: boolean;
  error: string | null;
  lastReport: ScanReport | null;
}

export interface Bootstrap {
  stats: Stats;
  roots: RootInfo[];
  progress: ProgressSnapshot;
}

export interface PathMessage {
  path: string;
  message: string;
}

export interface AddRootsResponse {
  added: RootInfo[];
  errors: PathMessage[];
  notices: PathMessage[];
  roots: RootInfo[];
}

export interface RemoveRootReport {
  path: string;
  removedFiles: number;
  roots: RootInfo[];
}

export interface ResolveReport {
  md5: string;
  keepAll: boolean;
  keptPath: string | null;
  trashed: string[];
  removedRecords: string[];
  errors: PathMessage[];
  hardlinkNotes: string[];
}

export interface CleanReport {
  removedFiles: number;
  removedRoots: number;
  removedResolutions: number;
  errors: PathMessage[];
}

export interface ForgetReport {
  removed: number;
}

export interface JobStart {
  started: boolean;
  jobId: number;
}
