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
};
