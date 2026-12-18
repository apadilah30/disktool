use std::collections::HashMap;
use std::fs::{self, OpenOptions};
use std::io::{BufRead, BufReader, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

use disk_core::EntryKind;
use serde::{Deserialize, Serialize};

use crate::time::utc_stamp;

pub const JOURNAL_SCHEMA_VERSION: u32 = 1;

/// Append-only audit events. Every line in the journal file is one event serialized as JSON.
/// The current state of a batch/item is derived by replaying events in order.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "event", rename_all = "snake_case")]
pub enum JournalEvent {
    BatchStarted {
        schema_version: u32,
        batch_id: String,
        at_unix: u64,
        root_path: String,
        item_count: usize,
        total_bytes: u64,
    },
    ItemTrashed {
        batch_id: String,
        item_id: u32,
        at_unix: u64,
        rule_id: String,
        rule_name: String,
        original_path: String,
        trash_path: String,
        kind: EntryKind,
        size: u64,
        file_count: u64,
    },
    ItemFailed {
        batch_id: String,
        item_id: u32,
        at_unix: u64,
        rule_id: String,
        rule_name: String,
        original_path: String,
        kind: EntryKind,
        size: u64,
        file_count: u64,
        error: String,
    },
    ItemRestored {
        batch_id: String,
        item_id: u32,
        at_unix: u64,
    },
    RestoreFailed {
        batch_id: String,
        item_id: u32,
        at_unix: u64,
        error: String,
    },
}

impl JournalEvent {
    pub fn batch_id(&self) -> &str {
        match self {
            JournalEvent::BatchStarted { batch_id, .. }
            | JournalEvent::ItemTrashed { batch_id, .. }
            | JournalEvent::ItemFailed { batch_id, .. }
            | JournalEvent::ItemRestored { batch_id, .. }
            | JournalEvent::RestoreFailed { batch_id, .. } => batch_id,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ItemState {
    Trashed,
    Failed,
    Restored,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct JournalItemView {
    pub item_id: u32,
    pub rule_id: String,
    pub rule_name: String,
    pub original_path: String,
    pub trash_path: Option<String>,
    pub kind: EntryKind,
    pub size: u64,
    pub file_count: u64,
    pub state: ItemState,
    pub error: Option<String>,
    pub trashed_at_unix: Option<u64>,
    pub restored_at_unix: Option<u64>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct BatchView {
    pub batch_id: String,
    pub root_path: String,
    pub started_at_unix: u64,
    pub planned_items: usize,
    pub planned_bytes: u64,
    pub items: Vec<JournalItemView>,
}

impl BatchView {
    pub fn trashed_items(&self) -> impl Iterator<Item = &JournalItemView> {
        self.items.iter().filter(|i| i.state == ItemState::Trashed)
    }

    pub fn trashed_count(&self) -> usize {
        self.trashed_items().count()
    }

    pub fn restored_count(&self) -> usize {
        self.items
            .iter()
            .filter(|i| i.state == ItemState::Restored)
            .count()
    }

    pub fn failed_count(&self) -> usize {
        self.items
            .iter()
            .filter(|i| i.state == ItemState::Failed)
            .count()
    }

    pub fn trashed_bytes(&self) -> u64 {
        self.trashed_items().map(|i| i.size).sum()
    }

    pub fn restored_bytes(&self) -> u64 {
        self.items
            .iter()
            .filter(|i| i.state == ItemState::Restored)
            .map(|i| i.size)
            .sum()
    }
}

/// JSONL audit journal. Cheap enough to open per append; events are flushed after each write
/// so a crash mid-batch still leaves a usable record of what already moved.
#[derive(Clone, Debug)]
pub struct Journal {
    path: PathBuf,
}

impl Journal {
    pub fn new(path: impl Into<PathBuf>) -> Self {
        Self { path: path.into() }
    }

    pub fn path(&self) -> &Path {
        &self.path
    }

    pub fn append(&self, event: &JournalEvent) -> Result<(), String> {
        if let Some(parent) = self.path.parent() {
            if !parent.as_os_str().is_empty() {
                fs::create_dir_all(parent).map_err(|e| {
                    format!("gagal membuat folder jurnal {}: {e}", parent.display())
                })?;
            }
        }
        let line =
            serde_json::to_string(event).map_err(|e| format!("gagal serialisasi jurnal: {e}"))?;
        let mut file = OpenOptions::new()
            .create(true)
            .append(true)
            .open(&self.path)
            .map_err(|e| format!("gagal membuka jurnal {}: {e}", self.path.display()))?;
        writeln!(file, "{line}").map_err(|e| format!("gagal menulis jurnal: {e}"))?;
        file.flush()
            .map_err(|e| format!("gagal menulis jurnal: {e}"))
    }

    pub fn read_events(&self) -> Result<Vec<JournalEvent>, String> {
        let file = match fs::File::open(&self.path) {
            Ok(file) => file,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(Vec::new()),
            Err(e) => return Err(format!("gagal membaca jurnal {}: {e}", self.path.display())),
        };
        let mut events = Vec::new();
        for (index, line) in BufReader::new(file).lines().enumerate() {
            let line = line.map_err(|e| format!("gagal membaca jurnal: {e}"))?;
            if line.trim().is_empty() {
                continue;
            }
            let event: JournalEvent = serde_json::from_str(&line)
                .map_err(|e| format!("baris {} jurnal rusak: {e}", index + 1))?;
            events.push(event);
        }
        Ok(events)
    }

    /// Replays the journal into batches in chronological (first-seen) order.
    pub fn batches(&self) -> Result<Vec<BatchView>, String> {
        replay(&self.read_events()?)
    }

    /// Newest batch first — what the UI history panel shows.
    pub fn batches_newest_first(&self) -> Result<Vec<BatchView>, String> {
        let mut batches = self.batches()?;
        batches.reverse();
        Ok(batches)
    }

    pub fn batch(&self, batch_id: &str) -> Result<Option<BatchView>, String> {
        Ok(self.batches()?.into_iter().find(|b| b.batch_id == batch_id))
    }
}

pub fn replay(events: &[JournalEvent]) -> Result<Vec<BatchView>, String> {
    let mut batches: Vec<BatchView> = Vec::new();
    let mut batch_index: HashMap<String, usize> = HashMap::new();
    let mut item_index: HashMap<(String, u32), usize> = HashMap::new();

    for event in events {
        match event {
            JournalEvent::BatchStarted {
                schema_version,
                batch_id,
                at_unix,
                root_path,
                item_count,
                total_bytes,
            } => {
                if *schema_version != JOURNAL_SCHEMA_VERSION {
                    return Err(format!(
                        "schema jurnal {schema_version} tidak didukung (harus {JOURNAL_SCHEMA_VERSION})"
                    ));
                }
                if batch_index.contains_key(batch_id) {
                    continue; // ignore duplicate start events
                }
                batch_index.insert(batch_id.clone(), batches.len());
                batches.push(BatchView {
                    batch_id: batch_id.clone(),
                    root_path: root_path.clone(),
                    started_at_unix: *at_unix,
                    planned_items: *item_count,
                    planned_bytes: *total_bytes,
                    items: Vec::new(),
                });
            }
            JournalEvent::ItemTrashed {
                batch_id,
                item_id,
                at_unix,
                rule_id,
                rule_name,
                original_path,
                trash_path,
                kind,
                size,
                file_count,
            } => {
                let Some(&bi) = batch_index.get(batch_id) else {
                    continue; // event for a batch whose start is missing/corrupt: ignore safely
                };
                let item = JournalItemView {
                    item_id: *item_id,
                    rule_id: rule_id.clone(),
                    rule_name: rule_name.clone(),
                    original_path: original_path.clone(),
                    trash_path: Some(trash_path.clone()),
                    kind: *kind,
                    size: *size,
                    file_count: *file_count,
                    state: ItemState::Trashed,
                    error: None,
                    trashed_at_unix: Some(*at_unix),
                    restored_at_unix: None,
                };
                insert_or_update_item(&mut batches[bi], &mut item_index, item, batch_id);
            }
            JournalEvent::ItemFailed {
                batch_id,
                item_id,
                at_unix: _,
                rule_id,
                rule_name,
                original_path,
                kind,
                size,
                file_count,
                error,
            } => {
                let Some(&bi) = batch_index.get(batch_id) else {
                    continue;
                };
                let item = JournalItemView {
                    item_id: *item_id,
                    rule_id: rule_id.clone(),
                    rule_name: rule_name.clone(),
                    original_path: original_path.clone(),
                    trash_path: None,
                    kind: *kind,
                    size: *size,
                    file_count: *file_count,
                    state: ItemState::Failed,
                    error: Some(error.clone()),
                    trashed_at_unix: None,
                    restored_at_unix: None,
                };
                insert_or_update_item(&mut batches[bi], &mut item_index, item, batch_id);
            }
            JournalEvent::ItemRestored {
                batch_id,
                item_id,
                at_unix,
            } => {
                let Some(item) = find_item(&mut batches, &mut item_index, batch_id, *item_id)
                else {
                    continue;
                };
                item.state = ItemState::Restored;
                item.restored_at_unix = Some(*at_unix);
                item.error = None;
            }
            JournalEvent::RestoreFailed {
                batch_id,
                item_id,
                error,
                ..
            } => {
                let Some(item) = find_item(&mut batches, &mut item_index, batch_id, *item_id)
                else {
                    continue;
                };
                item.error = Some(error.clone());
            }
        }
    }

    for batch in &mut batches {
        batch.items.sort_by_key(|i| i.item_id);
    }
    Ok(batches)
}

fn insert_or_update_item(
    batch: &mut BatchView,
    item_index: &mut HashMap<(String, u32), usize>,
    item: JournalItemView,
    batch_id: &str,
) {
    let key = (batch_id.to_string(), item.item_id);
    if let Some(&idx) = item_index.get(&key) {
        batch.items[idx] = item;
    } else {
        item_index.insert(key, batch.items.len());
        batch.items.push(item);
    }
}

fn find_item<'a>(
    batches: &'a mut [BatchView],
    item_index: &mut HashMap<(String, u32), usize>,
    batch_id: &str,
    item_id: u32,
) -> Option<&'a mut JournalItemView> {
    let bi = batches.iter().position(|b| b.batch_id == batch_id)?;
    let idx = *item_index.get(&(batch_id.to_string(), item_id))?;
    batches[bi].items.get_mut(idx)
}

static BATCH_COUNTER: AtomicU64 = AtomicU64::new(0);

/// Human-sortable batch id: `b-YYYYMMDD-HHMMSS-xxxx`. Unique enough per machine; the journal
/// itself is the authority on which ids exist.
pub fn new_batch_id(now_unix: u64) -> String {
    let counter = BATCH_COUNTER.fetch_add(1, Ordering::Relaxed);
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.subsec_nanos() as u64)
        .unwrap_or(0);
    let mut x = now_unix.wrapping_mul(0x9E37_79B9_7F4A_7C15)
        ^ nanos.rotate_left(17)
        ^ (u64::from(std::process::id()) << 32)
        ^ counter.wrapping_mul(0xBF58_476D_1CE4_E5B9);
    // splitmix64 finalizer
    x = (x ^ (x >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
    x = (x ^ (x >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
    x ^= x >> 31;
    format!("b-{}-{:04x}", utc_stamp(now_unix), x & 0xFFFF)
}

/// Default audit log location: `%LOCALAPPDATA%\disktool\journal.jsonl` on Windows,
/// `$XDG_DATA_HOME/disktool/journal.jsonl` (or `~/.local/share/...`) elsewhere.
pub fn default_journal_path() -> PathBuf {
    let base = if cfg!(windows) {
        std::env::var_os("LOCALAPPDATA")
            .map(PathBuf::from)
            .or_else(|| std::env::var_os("USERPROFILE").map(|p| PathBuf::from(p).join(".disktool")))
            .unwrap_or_else(std::env::temp_dir)
    } else {
        std::env::var_os("XDG_DATA_HOME")
            .map(PathBuf::from)
            .or_else(|| {
                std::env::var_os("HOME").map(|p| PathBuf::from(p).join(".local").join("share"))
            })
            .unwrap_or_else(std::env::temp_dir)
    };
    base.join("disktool").join("journal.jsonl")
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp_path(tag: &str) -> PathBuf {
        static N: AtomicU64 = AtomicU64::new(0);
        let n = N.fetch_add(1, Ordering::Relaxed);
        let dir = std::env::temp_dir().join(format!(
            "disktool-journal-{}-{}-{}",
            std::process::id(),
            n,
            tag
        ));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        dir.join("journal.jsonl")
    }

    #[test]
    fn replay_derives_item_states_and_batch_totals() {
        let events = vec![
            JournalEvent::BatchStarted {
                schema_version: 1,
                batch_id: "b1".into(),
                at_unix: 100,
                root_path: "C:\\".into(),
                item_count: 3,
                total_bytes: 60,
            },
            JournalEvent::ItemTrashed {
                batch_id: "b1".into(),
                item_id: 1,
                at_unix: 101,
                rule_id: "temp-files".into(),
                rule_name: "Berkas sementara".into(),
                original_path: "C:\\a.tmp".into(),
                trash_path: "C:\\$Recycle.Bin\\S\\$RAAA.tmp".into(),
                kind: EntryKind::File,
                size: 10,
                file_count: 1,
            },
            JournalEvent::ItemFailed {
                batch_id: "b1".into(),
                item_id: 2,
                at_unix: 102,
                rule_id: "temp-files".into(),
                rule_name: "Berkas sementara".into(),
                original_path: "C:\\b.tmp".into(),
                kind: EntryKind::File,
                size: 20,
                file_count: 1,
                error: "akses ditolak".into(),
            },
            JournalEvent::ItemTrashed {
                batch_id: "b1".into(),
                item_id: 3,
                at_unix: 103,
                rule_id: "old-logs".into(),
                rule_name: "Log".into(),
                original_path: "C:\\c.log".into(),
                trash_path: "C:\\$Recycle.Bin\\S\\$RBBB.log".into(),
                kind: EntryKind::File,
                size: 30,
                file_count: 1,
            },
            JournalEvent::RestoreFailed {
                batch_id: "b1".into(),
                item_id: 3,
                at_unix: 104,
                error: "tujuan sudah ada".into(),
            },
            JournalEvent::ItemRestored {
                batch_id: "b1".into(),
                item_id: 1,
                at_unix: 105,
            },
        ];
        let batches = replay(&events).unwrap();
        assert_eq!(batches.len(), 1);
        let b = &batches[0];
        assert_eq!(b.items.len(), 3);
        assert_eq!(b.trashed_count(), 1);
        assert_eq!(b.restored_count(), 1);
        assert_eq!(b.failed_count(), 1);
        assert_eq!(b.trashed_bytes(), 30);
        assert_eq!(b.restored_bytes(), 10);
        assert_eq!(b.items[0].state, ItemState::Restored);
        assert_eq!(b.items[0].restored_at_unix, Some(105));
        assert_eq!(b.items[1].state, ItemState::Failed);
        assert_eq!(b.items[2].state, ItemState::Trashed);
        assert_eq!(b.items[2].error.as_deref(), Some("tujuan sudah ada"));
    }

    #[test]
    fn replay_rejects_unknown_schema_but_ignores_orphan_events() {
        let orphan = JournalEvent::ItemRestored {
            batch_id: "missing".into(),
            item_id: 9,
            at_unix: 1,
        };
        assert!(replay(&[orphan]).unwrap().is_empty());

        let bad = JournalEvent::BatchStarted {
            schema_version: 99,
            batch_id: "b".into(),
            at_unix: 0,
            root_path: "C:\\".into(),
            item_count: 0,
            total_bytes: 0,
        };
        assert!(replay(&[bad]).is_err());
    }

    #[test]
    fn journal_appends_and_reads_back_jsonl() {
        let path = temp_path("append");
        let journal = Journal::new(&path);
        assert!(journal.read_events().unwrap().is_empty()); // missing file = empty journal

        let start = JournalEvent::BatchStarted {
            schema_version: 1,
            batch_id: "b-1".into(),
            at_unix: 5,
            root_path: "C:\\data".into(),
            item_count: 0,
            total_bytes: 0,
        };
        journal.append(&start).unwrap();
        journal.append(&start).unwrap();
        let events = journal.read_events().unwrap();
        assert_eq!(events.len(), 2);
        assert_eq!(events[0], start);

        fs::write(&path, "{not json}\n").unwrap();
        let err = journal.read_events().unwrap_err();
        assert!(err.contains("baris 1"), "{err}");
        let _ = fs::remove_dir_all(path.parent().unwrap());
    }

    #[test]
    fn batch_ids_are_sortable_and_unique() {
        let a = new_batch_id(1_797_523_509);
        let b = new_batch_id(1_797_523_509);
        assert!(a.starts_with("b-20261217-160509-"), "{a}");
        assert_eq!(a.len(), 22);
        assert_ne!(a, b);
    }
}
