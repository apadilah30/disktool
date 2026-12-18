use disk_core::{EntryId, EntryKind, PathCache, ScanResult};
use serde::{Deserialize, Serialize};

/// A file surfaced by the `large` / `old` finders. Read-only insight, not a cleanup proposal.
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct FileInsight {
    pub entry_id: EntryId,
    pub path: String,
    pub size: u64,
    pub mtime_unix: i64,
}

/// Largest files at or above `min_size_bytes`, biggest first, capped at `limit`.
pub fn large_files(scan: &ScanResult, min_size_bytes: u64, limit: usize) -> Vec<FileInsight> {
    if limit == 0 {
        return Vec::new();
    }
    let mut cache = PathCache::new(4096);
    scan.top_files(limit)
        .into_iter()
        .filter(|&id| scan.entry(id).logical_size >= min_size_bytes)
        .map(|id| {
            let entry = scan.entry(id);
            FileInsight {
                entry_id: id,
                path: cache.path_of(scan, id),
                size: entry.logical_size,
                mtime_unix: entry.mtime_unix,
            }
        })
        .collect()
}

/// Oldest files (mtime strictly before `older_than_unix`, unknown mtimes excluded) that are at
/// least `min_size_bytes`, oldest first. Ties go to the larger file.
pub fn old_files(
    scan: &ScanResult,
    older_than_unix: i64,
    min_size_bytes: u64,
    limit: usize,
) -> Vec<FileInsight> {
    if limit == 0 {
        return Vec::new();
    }
    let mut hits: Vec<EntryId> = scan
        .entries
        .iter()
        .enumerate()
        .filter(|(_, e)| {
            e.kind == EntryKind::File
                && e.logical_size >= min_size_bytes
                && e.mtime_unix > 0
                && e.mtime_unix < older_than_unix
        })
        .map(|(i, _)| i as EntryId)
        .collect();
    hits.sort_by(|&a, &b| {
        let (ea, eb) = (scan.entry(a), scan.entry(b));
        ea.mtime_unix
            .cmp(&eb.mtime_unix)
            .then(eb.logical_size.cmp(&ea.logical_size))
            .then(a.cmp(&b))
    });
    hits.truncate(limit);

    let mut cache = PathCache::new(4096);
    hits.into_iter()
        .map(|id| {
            let entry = scan.entry(id);
            FileInsight {
                entry_id: id,
                path: cache.path_of(scan, id),
                size: entry.logical_size,
                mtime_unix: entry.mtime_unix,
            }
        })
        .collect()
}
