use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Instant;

use rayon::prelude::*;

use crate::aggregate::finalize;
use crate::model::*;

mod std_reader;
pub use std_reader::StdDirReader;

/// Reads one directory's children. The core scanner never touches the filesystem directly,
/// which keeps it testable and lets `disk-platform` plug in a faster Windows reader.
pub trait DirReader: Send + Sync {
    fn read_dir(&self, path: &std::path::Path) -> Result<Vec<DirEntryInfo>, ScanError>;
}

#[derive(Clone, Debug)]
pub struct ScanOptions {
    /// Cap on the detailed error list stored in the result. Totals still count every error.
    pub max_errors: usize,
    /// Worker threads. `None` uses rayon's global pool.
    pub threads: Option<usize>,
}

impl Default for ScanOptions {
    fn default() -> Self {
        Self {
            max_errors: 10_000,
            threads: None,
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Progress {
    pub files: u64,
    pub dirs: u64,
    pub bytes: u64,
    pub errors: u64,
}

/// Scans the directory tree under `root`, breadth-first in parallel rounds.
///
/// Each round reads a batch of directories in parallel; results are merged in batch order,
/// which keeps the output deterministic regardless of thread count. The progress callback is
/// invoked once per round (the caller is responsible for throttling).
pub fn scan(
    root: &Path,
    reader: &dyn DirReader,
    options: &ScanOptions,
    cancel: &AtomicBool,
    progress: Option<&(dyn Fn(Progress) + Send + Sync)>,
) -> ScanResult {
    let started = Instant::now();
    // Absolutize up front: pending paths grow as traversal goes deeper, and the Windows fast
    // reader can only apply the `\\?\` extended-length prefix to absolute paths.
    let root = std::path::absolute(root).unwrap_or_else(|_| root.to_path_buf());
    let root_path = root.display().to_string();

    let root_name: Box<str> = root
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .filter(|n| !n.is_empty())
        .unwrap_or_else(|| root_path.clone())
        .into();

    let mut entries: Vec<Entry> = Vec::with_capacity(1024);
    entries.push(Entry {
        parent: None,
        first_child: None,
        next_sibling: None,
        name: root_name,
        kind: EntryKind::Dir,
        logical_size: 0,
        allocated_size: 0,
        mtime_unix: 0,
        attrs: EntryAttrs::empty(),
        flags: EntryFlags::empty(),
    });
    // Last appended child per parent, so appending stays O(1) with a singly linked child list.
    let mut last_child: Vec<Option<EntryId>> = vec![None];

    let pool = options.threads.map(|t| {
        rayon::ThreadPoolBuilder::new()
            .num_threads(t.max(1))
            .thread_name(|i| format!("disk-scan-{i}"))
            .build()
            .expect("build rayon scan pool")
    });

    let mut pending: Vec<(PathBuf, EntryId)> = vec![(root.to_path_buf(), 0)];
    let mut totals = Totals {
        dirs: 1, // the root itself
        ..Totals::default()
    };
    let mut errors: Vec<ScanError> = Vec::new();
    let mut file_bytes: u64 = 0;
    let mut cancelled = false;
    let mut overflow = false;

    while !pending.is_empty() && !cancelled && !overflow {
        if cancel.load(Ordering::Relaxed) {
            cancelled = true;
            break;
        }

        let batch = std::mem::take(&mut pending);
        let work = || {
            batch
                .into_par_iter()
                .map(|(path, id)| {
                    let res = if cancel.load(Ordering::Relaxed) {
                        Ok(Vec::new())
                    } else {
                        reader.read_dir(&path)
                    };
                    (id, path, res)
                })
                .collect::<Vec<_>>()
        };
        let results = match &pool {
            Some(pool) => pool.install(work),
            None => work(),
        };

        for (parent_id, parent_path, res) in results {
            if cancel.load(Ordering::Relaxed) {
                cancelled = true;
                break;
            }
            match res {
                Ok(mut children) => {
                    // The underlying reader's order is filesystem-dependent (NTFS returns
                    // names sorted, ext4 does not). Sorting here keeps entry ids, sibling
                    // order, and exported reports identical across platforms and runs.
                    children.sort_by_cached_key(|c| (c.name.to_lowercase(), c.name.clone()));
                    for info in children {
                        if entries.len() >= EntryId::MAX as usize {
                            overflow = true;
                            break;
                        }
                        let id = entries.len() as EntryId;
                        let is_dir = info.kind == EntryKind::Dir;
                        let descend = is_dir && !info.attrs.contains(EntryAttrs::REPARSE);

                        entries.push(Entry {
                            parent: Some(parent_id),
                            first_child: None,
                            next_sibling: None,
                            name: info.name.clone(),
                            kind: info.kind,
                            logical_size: info.logical_size,
                            allocated_size: info.allocated_size,
                            mtime_unix: info.mtime_unix,
                            attrs: info.attrs,
                            flags: info.flags,
                        });
                        match last_child[parent_id as usize] {
                            Some(prev) => entries[prev as usize].next_sibling = Some(id),
                            None => entries[parent_id as usize].first_child = Some(id),
                        }
                        last_child[parent_id as usize] = Some(id);
                        last_child.push(None);

                        if is_dir {
                            totals.dirs += 1;
                            if descend {
                                pending.push((parent_path.join(&*info.name), id));
                            }
                        } else {
                            totals.files += 1;
                            file_bytes = file_bytes.saturating_add(info.logical_size);
                        }
                    }
                }
                Err(err) => {
                    totals.errors += 1;
                    entries[parent_id as usize].flags |= EntryFlags::ERROR;
                    if errors.len() < options.max_errors {
                        errors.push(err);
                    }
                }
            }
            if overflow {
                break;
            }
        }

        if let Some(cb) = progress {
            cb(Progress {
                files: totals.files,
                dirs: totals.dirs,
                bytes: file_bytes,
                errors: totals.errors,
            });
        }
    }

    let result = ScanResult {
        root: 0,
        root_path,
        entries,
        subtree_size: Vec::new(),
        volume: None,
        totals,
        errors,
        duration_ms: started.elapsed().as_millis() as u64,
        cancelled,
    };
    finalize(result)
}
