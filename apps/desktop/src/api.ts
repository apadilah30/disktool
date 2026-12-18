import { invoke } from '@tauri-apps/api/core';

export type EntryKind = 'file' | 'dir';

export interface VolumeInfo {
  mount_point: string;
  label: string;
  fs: string;
  drive_type: string;
  total_bytes: number;
  free_bytes: number;
  ready: boolean;
}

export interface ChildInfo {
  id: number;
  name: string;
  kind: EntryKind;
  logicalSize: number;
  allocatedSize: number;
  subtreeSize: number;
  mtimeUnix: number;
  hasChildren: boolean;
  hidden: boolean;
  system: boolean;
  reparse: boolean;
  recallOnAccess: boolean;
  error: boolean;
  hardLinkDup: boolean;
}

/** Size shown in lists and the treemap: aggregated for folders, own size for files. */
export function itemSize(item: ChildInfo): number {
  return item.kind === 'dir' ? item.subtreeSize : item.logicalSize;
}

export interface ChildPage {
  parent: number;
  total: number;
  offset: number;
  entries: ChildInfo[];
}

export interface Crumb {
  id: number;
  name: string;
}

export interface ProgressEvent {
  files: number;
  dirs: number;
  bytes: number;
  errors: number;
}

export interface ScanSummary {
  rootPath: string;
  files: number;
  dirs: number;
  bytes: number;
  errors: number;
  errorSamples: string[];
  durationMs: number;
  cancelled: boolean;
  volume: VolumeInfo | null;
  entryCount: number;
}

// ---------- Phase 2: cleanup, journal/restore, duplicates ----------
// Shapes mirror the camelCase-serialized structs in `disk-clean`.

export interface CleanupItem {
  entryId: number;
  path: string;
  relativePath: string;
  kind: EntryKind;
  ruleId: string;
  ruleName: string;
  size: number;
  fileCount: number;
  mtimeUnix: number;
  hidden: boolean;
  system: boolean;
}

export interface RuleSummary {
  ruleId: string;
  ruleName: string;
  items: number;
  bytes: number;
}

export interface CleanupPlan {
  rootPath: string;
  generatedAtUnix: number;
  totalItems: number;
  totalBytes: number;
  totalFiles: number;
  items: CleanupItem[];
  summary: RuleSummary[];
}

export interface AppliedItem {
  itemId: number;
  path: string;
  ruleId: string;
  size: number;
  trashPath: string;
}

export interface ApplyFailure {
  itemId: number;
  path: string;
  ruleId: string;
  error: string;
}

export interface ApplyReport {
  batchId: string;
  rootPath: string;
  trashed: AppliedItem[];
  failed: ApplyFailure[];
  trashedCount: number;
  trashedBytes: number;
  failedCount: number;
  durationMs: number;
}

export interface RestoredItem {
  itemId: number;
  path: string;
  size: number;
}

export interface RestoreFailure {
  itemId: number;
  path: string;
  error: string;
}

export interface RestoreReport {
  batchId: string;
  restored: RestoredItem[];
  failed: RestoreFailure[];
  restoredCount: number;
  restoredBytes: number;
  failedCount: number;
}

export type ItemState = 'trashed' | 'failed' | 'restored';

export interface JournalItemView {
  itemId: number;
  ruleId: string;
  ruleName: string;
  originalPath: string;
  trashPath: string | null;
  kind: EntryKind;
  size: number;
  fileCount: number;
  state: ItemState;
  error: string | null;
  trashedAtUnix: number | null;
  restoredAtUnix: number | null;
}

export interface BatchView {
  batchId: string;
  rootPath: string;
  startedAtUnix: number;
  plannedItems: number;
  plannedBytes: number;
  items: JournalItemView[];
}

export interface BatchStats {
  trashedCount: number;
  trashedBytes: number;
  restoredCount: number;
  restoredBytes: number;
  failedCount: number;
}

/** Journal batches ship only their items; counts are derived here. */
export function batchStats(batch: BatchView): BatchStats {
  const stats: BatchStats = {
    trashedCount: 0,
    trashedBytes: 0,
    restoredCount: 0,
    restoredBytes: 0,
    failedCount: 0,
  };
  for (const item of batch.items) {
    if (item.state === 'trashed') {
      stats.trashedCount += 1;
      stats.trashedBytes += item.size;
    } else if (item.state === 'restored') {
      stats.restoredCount += 1;
      stats.restoredBytes += item.size;
    } else if (item.state === 'failed') {
      stats.failedCount += 1;
    }
  }
  return stats;
}

export interface DuplicateFile {
  entryId: number;
  path: string;
  mtimeUnix: number;
}

export interface DuplicateGroup {
  size: number;
  hash: string;
  files: DuplicateFile[];
  wastedBytes: number;
}

export interface DupesReport {
  rootPath: string;
  minSize: number;
  groups: DuplicateGroup[];
  totalGroups: number;
  totalFiles: number;
  totalWastedBytes: number;
  filesHashed: number;
  bytesRead: number;
  errors: number;
  errorSamples: string[];
  truncated: boolean;
  durationMs: number;
}

export const api = {
  listVolumes: () => invoke<VolumeInfo[]>('list_volumes'),
  startScan: (root: string) => invoke<void>('start_scan', { root }),
  cancelScan: () => invoke<void>('cancel_scan'),
  getSummary: () => invoke<ScanSummary | null>('get_summary'),
  getChildren: (parent: number, offset: number, limit: number) =>
    invoke<ChildPage>('get_children', { parent, offset, limit }),
  getTreemap: (parent: number, limit: number) =>
    invoke<ChildPage>('get_treemap', { parent, limit }),
  getTop: (kind: 'files' | 'dirs', n: number) => invoke<ChildInfo[]>('get_top', { kind, n }),
  getBreadcrumb: (id: number) => invoke<Crumb[]>('get_breadcrumb', { id }),
  getPath: (id: number) => invoke<string>('get_path', { id }),
  reveal: (id: number) => invoke<void>('reveal_in_explorer', { id }),
  exportCsv: (path: string) => invoke<string>('export_csv', { path }),
  exportJson: (path: string) => invoke<string>('export_json', { path }),
  getCleanupPlan: () => invoke<CleanupPlan>('get_cleanup_plan'),
  applyCleanup: (entryIds: number[]) => invoke<ApplyReport>('apply_cleanup', { entryIds }),
  getJournalBatches: () => invoke<BatchView[]>('get_journal_batches'),
  restoreBatch: (batchId: string, itemIds?: number[]) =>
    invoke<RestoreReport>('restore_batch', { batchId, itemIds: itemIds ?? null }),
  findDuplicates: (minSize: number, top: number) =>
    invoke<DupesReport>('find_duplicates', { minSize, top }),
};
