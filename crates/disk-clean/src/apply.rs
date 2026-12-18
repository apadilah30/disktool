use std::path::Path;
use std::time::Instant;

use serde::{Deserialize, Serialize};

use crate::fsutil::extended_path;
use crate::journal::{new_batch_id, ItemState, Journal, JournalEvent, JOURNAL_SCHEMA_VERSION};
use crate::plan::{CleanupItem, CleanupPlan};
use crate::time::now_unix;

#[cfg(windows)]
const FILE_ATTRIBUTE_REPARSE_POINT: u32 = 0x400;

/// Destination for items being cleaned. Implementations must only *move* items somewhere they
/// can be restored from; they must never permanently delete, overwrite, or follow reparse
/// points. On Windows this is the Recycle Bin, implemented in `disk-platform`.
pub trait TrashSink: Send + Sync {
    /// Move `path` into the trash and return an opaque locator that [`Self::restore`] accepts.
    /// Returning `Err` must leave the original untouched.
    fn recycle(&self, path: &Path) -> Result<String, String>;

    /// Move the trashed item at `trash_locator` back to `original_path`. Must refuse to
    /// overwrite an existing destination and must leave the trashed item in place on error.
    fn restore(&self, trash_locator: &str, original_path: &Path) -> Result<(), String>;
}

#[derive(Clone, Debug)]
pub struct ApplyOptions {
    pub now_unix: u64,
    /// Override for the generated batch id (tests / reproducible runs).
    pub batch_id: Option<String>,
}

impl Default for ApplyOptions {
    fn default() -> Self {
        Self {
            now_unix: now_unix(),
            batch_id: None,
        }
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AppliedItem {
    pub item_id: u32,
    pub path: String,
    pub rule_id: String,
    pub size: u64,
    pub trash_path: String,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ApplyFailure {
    pub item_id: u32,
    pub path: String,
    pub rule_id: String,
    pub error: String,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ApplyReport {
    pub batch_id: String,
    pub root_path: String,
    pub trashed: Vec<AppliedItem>,
    pub failed: Vec<ApplyFailure>,
    pub trashed_count: usize,
    pub trashed_bytes: u64,
    pub failed_count: usize,
    pub duration_ms: u64,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RestoredItem {
    pub item_id: u32,
    pub path: String,
    pub size: u64,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RestoreFailure {
    pub item_id: u32,
    pub path: String,
    pub error: String,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RestoreReport {
    pub batch_id: String,
    pub restored: Vec<RestoredItem>,
    pub failed: Vec<RestoreFailure>,
    pub restored_count: usize,
    pub restored_bytes: u64,
    pub failed_count: usize,
}

fn is_reparse(meta: &std::fs::Metadata) -> bool {
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        meta.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT != 0
    }
    #[cfg(not(windows))]
    {
        meta.file_type().is_symlink()
    }
}

fn is_dir(meta: &std::fs::Metadata) -> bool {
    meta.is_dir()
}

/// Last-moment guard before handing a path to the sink: it must still exist, still be the same
/// kind of item, live under the scan root, and must not have turned into a reparse point since
/// the scan. A failure here means "skip this item", never "force it".
fn validate_target(item: &CleanupItem, root_path: &str) -> Result<(), String> {
    let path = Path::new(&item.path);
    let root = Path::new(root_path);
    if item.path == root_path || !path.starts_with(root) {
        return Err("path berada di luar root scan".into());
    }
    let meta = std::fs::symlink_metadata(extended_path(path))
        .map_err(|e| format!("tidak ditemukan atau tidak dapat diakses: {e}"))?;
    if is_reparse(&meta) {
        return Err("reparse point / symlink ditolak saat pembersihan".into());
    }
    let expect_dir = item.kind == disk_core::EntryKind::Dir;
    if is_dir(&meta) != expect_dir {
        return Err("jenis item berubah sejak pemindaian".into());
    }
    Ok(())
}

/// Moves the selected plan items through `sink`, appending every attempt to the journal.
///
/// Per-item errors never abort the rest of the batch: the item is recorded as failed in both
/// the journal and the returned report, and the next item is attempted. If the journal itself
/// cannot be written after an item moved, that item is moved straight back; if even that
/// fails, the batch stops so no further moves happen without an audit trail.
pub fn apply_items(
    plan: &CleanupPlan,
    items: &[CleanupItem],
    sink: &dyn TrashSink,
    journal: &Journal,
    options: &ApplyOptions,
) -> Result<ApplyReport, String> {
    let batch_id = options
        .batch_id
        .clone()
        .unwrap_or_else(|| new_batch_id(options.now_unix));
    let started = Instant::now();
    let mut report = ApplyReport {
        batch_id: batch_id.clone(),
        root_path: plan.root_path.clone(),
        trashed: Vec::new(),
        failed: Vec::new(),
        trashed_count: 0,
        trashed_bytes: 0,
        failed_count: 0,
        duration_ms: 0,
    };
    if items.is_empty() {
        return Ok(report);
    }

    let planned_bytes: u64 = items.iter().map(|i| i.size).sum();
    journal
        .append(&JournalEvent::BatchStarted {
            schema_version: JOURNAL_SCHEMA_VERSION,
            batch_id: batch_id.clone(),
            at_unix: options.now_unix,
            root_path: plan.root_path.clone(),
            item_count: items.len(),
            total_bytes: planned_bytes,
        })
        .map_err(|e| format!("gagal memulai jurnal: {e}"))?;

    let mut abort_reason: Option<String> = None;

    for (index, item) in items.iter().enumerate() {
        let item_id = index as u32 + 1;
        if let Some(reason) = &abort_reason {
            report.failed.push(ApplyFailure {
                item_id,
                path: item.path.clone(),
                rule_id: item.rule_id.clone(),
                error: format!("tidak diproses: {reason}"),
            });
            continue;
        }

        let path = Path::new(&item.path);
        if let Err(error) = validate_target(item, &plan.root_path) {
            let _ = journal.append(&JournalEvent::ItemFailed {
                batch_id: batch_id.clone(),
                item_id,
                at_unix: options.now_unix,
                rule_id: item.rule_id.clone(),
                rule_name: item.rule_name.clone(),
                original_path: item.path.clone(),
                kind: item.kind,
                size: item.size,
                file_count: item.file_count,
                error: error.clone(),
            });
            report.failed.push(ApplyFailure {
                item_id,
                path: item.path.clone(),
                rule_id: item.rule_id.clone(),
                error,
            });
            continue;
        }

        match sink.recycle(path) {
            Ok(trash_path) => {
                let logged = journal.append(&JournalEvent::ItemTrashed {
                    batch_id: batch_id.clone(),
                    item_id,
                    at_unix: options.now_unix,
                    rule_id: item.rule_id.clone(),
                    rule_name: item.rule_name.clone(),
                    original_path: item.path.clone(),
                    trash_path: trash_path.clone(),
                    kind: item.kind,
                    size: item.size,
                    file_count: item.file_count,
                });
                match logged {
                    Ok(()) => {
                        report.trashed_bytes += item.size;
                        report.trashed.push(AppliedItem {
                            item_id,
                            path: item.path.clone(),
                            rule_id: item.rule_id.clone(),
                            size: item.size,
                            trash_path,
                        });
                    }
                    Err(e) => {
                        // The move happened but could not be audited: try to undo it.
                        let error = match sink.restore(&trash_path, path) {
                            Ok(()) => {
                                format!(
                                    "gagal menulis jurnal; item dikembalikan ke lokasi semula: {e}"
                                )
                            }
                            Err(rollback) => {
                                abort_reason = Some(format!(
                                    "jurnal gagal ditulis dan rollback gagal; item berada di {trash_path}"
                                ));
                                format!(
                                    "gagal menulis jurnal ({e}); rollback juga gagal ({rollback}); \
                                     item ada di {trash_path}"
                                )
                            }
                        };
                        report.failed.push(ApplyFailure {
                            item_id,
                            path: item.path.clone(),
                            rule_id: item.rule_id.clone(),
                            error,
                        });
                    }
                }
            }
            Err(error) => {
                let note = journal
                    .append(&JournalEvent::ItemFailed {
                        batch_id: batch_id.clone(),
                        item_id,
                        at_unix: options.now_unix,
                        rule_id: item.rule_id.clone(),
                        rule_name: item.rule_name.clone(),
                        original_path: item.path.clone(),
                        kind: item.kind,
                        size: item.size,
                        file_count: item.file_count,
                        error: error.clone(),
                    })
                    .err();
                let error = match note {
                    Some(note) => format!("{error} (catatan jurnal gagal: {note})"),
                    None => error,
                };
                report.failed.push(ApplyFailure {
                    item_id,
                    path: item.path.clone(),
                    rule_id: item.rule_id.clone(),
                    error,
                });
            }
        }
    }

    report.trashed_count = report.trashed.len();
    report.failed_count = report.failed.len();
    report.duration_ms = started.elapsed().as_millis() as u64;
    Ok(report)
}

/// Restores items from a journal batch through `sink`.
///
/// `batch_id = None` picks the most recent batch that still has trashed items. `item_ids =
/// None` restores every trashed item in that batch; `Some(ids)` targets specific `itemId`s
/// (1-based positions within the batch). Every attempt is appended to the journal.
pub fn restore_items(
    journal_path: &Path,
    batch_id: Option<&str>,
    item_ids: Option<&[u32]>,
    sink: &dyn TrashSink,
    now_unix: u64,
) -> Result<RestoreReport, String> {
    let journal = Journal::new(journal_path);
    let batches = journal.batches()?;

    let batch = match batch_id {
        Some(id) => batches
            .iter()
            .find(|b| b.batch_id == id)
            .ok_or_else(|| format!("batch '{id}' tidak ada di jurnal"))?,
        None => batches
            .iter()
            .rev()
            .find(|b| b.trashed_count() > 0)
            .ok_or_else(|| "tidak ada batch dengan item yang bisa dipulihkan".to_string())?,
    };

    struct Target {
        item_id: u32,
        original_path: String,
        trash_path: String,
        size: u64,
    }

    // Both branches yield targets in the batch's journal order (sorted by item_id).
    let targets: Vec<Target> = match item_ids {
        Some(ids) => {
            for id in ids {
                let Some(item) = batch.items.iter().find(|i| i.item_id == *id) else {
                    return Err(format!("item {id} tidak ada di batch '{}'", batch.batch_id));
                };
                if item.state != ItemState::Trashed {
                    return Err(format!(
                        "item {id} tidak berstatus di Recycle Bin (status: {:?})",
                        item.state
                    ));
                }
            }
            batch
                .items
                .iter()
                .filter(|i| i.state == ItemState::Trashed && ids.contains(&i.item_id))
                .map(|i| Target {
                    item_id: i.item_id,
                    original_path: i.original_path.clone(),
                    trash_path: i.trash_path.clone().unwrap_or_default(),
                    size: i.size,
                })
                .collect()
        }
        None => batch
            .items
            .iter()
            .filter(|i| i.state == ItemState::Trashed)
            .map(|i| Target {
                item_id: i.item_id,
                original_path: i.original_path.clone(),
                trash_path: i.trash_path.clone().unwrap_or_default(),
                size: i.size,
            })
            .collect(),
    };

    if targets.is_empty() {
        return Err(format!(
            "batch '{}' tidak punya item yang bisa dipulihkan",
            batch.batch_id
        ));
    }

    let mut report = RestoreReport {
        batch_id: batch.batch_id.clone(),
        restored: Vec::new(),
        failed: Vec::new(),
        restored_count: 0,
        restored_bytes: 0,
        failed_count: 0,
    };

    for target in targets {
        match sink.restore(&target.trash_path, Path::new(&target.original_path)) {
            Ok(()) => {
                let logged = journal.append(&JournalEvent::ItemRestored {
                    batch_id: batch.batch_id.clone(),
                    item_id: target.item_id,
                    at_unix: now_unix,
                });
                if let Err(e) = logged {
                    // The file is already back in place; report it as a failure with that
                    // clarification instead of aborting the remaining items.
                    report.failed.push(RestoreFailure {
                        item_id: target.item_id,
                        path: target.original_path,
                        error: format!("item sudah dipulihkan, tetapi jurnal gagal ditulis: {e}"),
                    });
                    continue;
                }
                report.restored_bytes += target.size;
                report.restored.push(RestoredItem {
                    item_id: target.item_id,
                    path: target.original_path,
                    size: target.size,
                });
            }
            Err(error) => {
                let _ = journal.append(&JournalEvent::RestoreFailed {
                    batch_id: batch.batch_id.clone(),
                    item_id: target.item_id,
                    at_unix: now_unix,
                    error: error.clone(),
                });
                report.failed.push(RestoreFailure {
                    item_id: target.item_id,
                    path: target.original_path,
                    error,
                });
            }
        }
    }

    report.restored_count = report.restored.len();
    report.failed_count = report.failed.len();
    Ok(report)
}
