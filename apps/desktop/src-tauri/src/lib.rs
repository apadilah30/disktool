//! Tauri command layer. Deliberately thin: every algorithm lives in `disk-core`,
//! `disk-platform`, and `disk-report`. Nothing here ships the whole entry arena to the
//! frontend; the UI asks for small pages (`get_treemap`, `get_top`, `get_breadcrumb`).

use std::collections::HashSet;
use std::io::{BufWriter, Write};
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use disk_clean::{
    apply_items, build_plan, default_journal_path, now_unix, restore_items, ApplyOptions,
    ApplyReport, BatchView, CleanupItem, CleanupPlan, DupesOptions, DupesReport, Journal,
    RestoreReport, RuleSet, RuleSummary,
};
use disk_core::{
    scan, EntryAttrs, EntryFlags, EntryId, EntryKind, PathCache, Progress, ScanOptions, ScanResult,
    VolumeInfo,
};
use disk_platform::{volume_for_path, FastDirReader};
use disk_report::{to_csv, write_json};
use serde::{Deserialize, Serialize};
use tauri::{AppHandle, Emitter, Manager, State};

const PROGRESS_INTERVAL: Duration = Duration::from_millis(120);

struct AppState {
    scan: Mutex<Option<Arc<ScanResult>>>,
    cancel: Mutex<Option<Arc<AtomicBool>>>,
    running: Mutex<bool>,
    path_cache: Mutex<PathCache>,
    /// Serializes cleanup apply/restore so two batches never interleave moves or journal writes.
    cleanup_lock: Mutex<()>,
}

impl Default for AppState {
    fn default() -> Self {
        Self {
            scan: Mutex::new(None),
            cancel: Mutex::new(None),
            running: Mutex::new(false),
            path_cache: Mutex::new(PathCache::new(8192)),
            cleanup_lock: Mutex::new(()),
        }
    }
}

impl AppState {
    fn current(&self) -> Result<Arc<ScanResult>, String> {
        self.scan
            .lock()
            .map_err(|_| "state tidak tersedia".to_string())?
            .clone()
            .ok_or_else(|| "Belum ada hasil pemindaian".to_string())
    }
}

#[derive(Serialize, Clone)]
struct ProgressEvent {
    files: u64,
    dirs: u64,
    bytes: u64,
    errors: u64,
}

#[derive(Serialize, Clone)]
#[serde(rename_all = "camelCase")]
struct ChildInfo {
    id: EntryId,
    name: String,
    kind: EntryKind,
    logical_size: u64,
    allocated_size: u64,
    subtree_size: u64,
    mtime_unix: i64,
    has_children: bool,
    hidden: bool,
    system: bool,
    reparse: bool,
    recall_on_access: bool,
    error: bool,
    hard_link_dup: bool,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct ChildPage {
    parent: EntryId,
    total: usize,
    offset: usize,
    entries: Vec<ChildInfo>,
}

#[derive(Serialize)]
struct Crumb {
    id: EntryId,
    name: String,
}

#[derive(Serialize, Clone)]
#[serde(rename_all = "camelCase")]
struct ScanSummary {
    root_path: String,
    files: u64,
    dirs: u64,
    bytes: u64,
    errors: u64,
    error_samples: Vec<String>,
    duration_ms: u64,
    cancelled: bool,
    volume: Option<VolumeInfo>,
    entry_count: usize,
}

impl ScanSummary {
    fn from_result(result: &ScanResult) -> Self {
        Self {
            root_path: result.root_path.clone(),
            files: result.totals.files,
            dirs: result.totals.dirs,
            bytes: result.totals.bytes,
            errors: result.totals.errors,
            error_samples: result
                .errors
                .iter()
                .take(10)
                .map(|e| format!("{}: {}", e.path, e.message))
                .collect(),
            duration_ms: result.duration_ms,
            cancelled: result.cancelled,
            volume: result.volume.clone(),
            entry_count: result.entries.len(),
        }
    }
}

fn child_info(scan: &ScanResult, id: EntryId) -> ChildInfo {
    let entry = scan.entry(id);
    ChildInfo {
        id,
        name: if entry.parent.is_none() {
            scan.root_path.clone()
        } else {
            entry.name.to_string()
        },
        kind: entry.kind,
        logical_size: entry.logical_size,
        allocated_size: entry.allocated_size,
        subtree_size: scan.subtree_size_of(id),
        mtime_unix: entry.mtime_unix,
        has_children: entry.first_child.is_some(),
        hidden: entry.attrs.contains(EntryAttrs::HIDDEN),
        system: entry.attrs.contains(EntryAttrs::SYSTEM),
        reparse: entry.attrs.contains(EntryAttrs::REPARSE),
        recall_on_access: entry.flags.contains(EntryFlags::RECALL_ON_ACCESS),
        error: entry.flags.contains(EntryFlags::ERROR),
        hard_link_dup: entry.flags.contains(EntryFlags::HARD_LINK_DUP),
    }
}

fn check_id(scan: &ScanResult, id: EntryId) -> Result<(), String> {
    if (id as usize) < scan.entries.len() {
        Ok(())
    } else {
        Err(format!("entri tidak valid: {id}"))
    }
}

#[tauri::command]
fn list_volumes() -> Vec<VolumeInfo> {
    disk_platform::list_volumes()
}

#[tauri::command]
fn start_scan(app: AppHandle, state: State<'_, AppState>, root: String) -> Result<(), String> {
    let path = PathBuf::from(root.trim());
    if root.trim().is_empty() {
        return Err("Lokasi tidak boleh kosong".into());
    }
    if !path.is_dir() {
        return Err(format!("Folder tidak ditemukan: {}", path.display()));
    }

    {
        let mut running = state.running.lock().map_err(|_| "state tidak tersedia")?;
        if *running {
            return Err(
                "Pemindaian lain masih berjalan. Batalkan dulu atau tunggu selesai.".into(),
            );
        }
        *running = true;
    }

    let token = Arc::new(AtomicBool::new(false));
    *state.cancel.lock().map_err(|_| "state tidak tersedia")? = Some(token.clone());
    *state.scan.lock().map_err(|_| "state tidak tersedia")? = None;
    if let Ok(mut cache) = state.path_cache.lock() {
        *cache = PathCache::new(8192);
    }

    let handle = app.clone();
    let spawn = std::thread::Builder::new()
        .name("disk-scan".into())
        .spawn(move || {
            let last_emit = Mutex::new(Instant::now() - PROGRESS_INTERVAL);
            let on_progress = |p: Progress| {
                let Ok(mut last) = last_emit.lock() else {
                    return;
                };
                if last.elapsed() >= PROGRESS_INTERVAL {
                    *last = Instant::now();
                    let _ = handle.emit(
                        "scan-progress",
                        ProgressEvent {
                            files: p.files,
                            dirs: p.dirs,
                            bytes: p.bytes,
                            errors: p.errors,
                        },
                    );
                }
            };

            let mut result = scan(
                &path,
                &FastDirReader,
                &ScanOptions::default(),
                &token,
                Some(&on_progress),
            );
            result.volume = volume_for_path(&path);
            let summary = ScanSummary::from_result(&result);

            let state = handle.state::<AppState>();
            if let Ok(mut slot) = state.scan.lock() {
                *slot = Some(Arc::new(result));
            }
            if let Ok(mut cache) = state.path_cache.lock() {
                *cache = PathCache::new(8192);
            }
            if let Ok(mut cancel) = state.cancel.lock() {
                *cancel = None;
            }
            if let Ok(mut running) = state.running.lock() {
                *running = false;
            }
            let _ = handle.emit("scan-done", summary);
        });

    if spawn.is_err() {
        if let Ok(mut running) = state.running.lock() {
            *running = false;
        }
        return Err("Gagal memulai thread pemindaian".into());
    }
    Ok(())
}

#[tauri::command]
fn cancel_scan(state: State<'_, AppState>) {
    if let Ok(cancel) = state.cancel.lock() {
        if let Some(token) = cancel.as_ref() {
            token.store(true, Ordering::Relaxed);
        }
    }
}

#[tauri::command]
fn get_summary(state: State<'_, AppState>) -> Option<ScanSummary> {
    let scan = state.scan.lock().ok()?.clone()?;
    Some(ScanSummary::from_result(&scan))
}

#[tauri::command]
fn get_children(
    state: State<'_, AppState>,
    parent: EntryId,
    offset: usize,
    limit: usize,
) -> Result<ChildPage, String> {
    let scan = state.current()?;
    check_id(&scan, parent)?;
    let total = scan.child_count(parent);
    let entries = scan
        .children_page(parent, offset, limit.min(2000))
        .into_iter()
        .map(|id| child_info(&scan, id))
        .collect();
    Ok(ChildPage {
        parent,
        total,
        offset,
        entries,
    })
}

#[tauri::command]
fn get_treemap(
    state: State<'_, AppState>,
    parent: EntryId,
    limit: usize,
) -> Result<ChildPage, String> {
    let scan = state.current()?;
    check_id(&scan, parent)?;
    let total = scan.child_count(parent);
    let entries = scan
        .top_children(parent, limit.min(3000))
        .into_iter()
        .map(|id| child_info(&scan, id))
        .collect();
    Ok(ChildPage {
        parent,
        total,
        offset: 0,
        entries,
    })
}

#[derive(Deserialize)]
#[serde(rename_all = "lowercase")]
enum TopKind {
    Files,
    Dirs,
}

#[tauri::command]
fn get_top(state: State<'_, AppState>, kind: TopKind, n: usize) -> Result<Vec<ChildInfo>, String> {
    let scan = state.current()?;
    let ids = match kind {
        TopKind::Files => scan.top_files(n.min(500)),
        TopKind::Dirs => scan.top_dirs(n.min(500)),
    };
    Ok(ids.into_iter().map(|id| child_info(&scan, id)).collect())
}

#[tauri::command]
fn get_breadcrumb(state: State<'_, AppState>, id: EntryId) -> Result<Vec<Crumb>, String> {
    let scan = state.current()?;
    check_id(&scan, id)?;
    let mut crumbs = Vec::new();
    let mut cur = Some(id);
    while let Some(cid) = cur {
        let entry = scan.entry(cid);
        crumbs.push(Crumb {
            id: cid,
            name: if entry.parent.is_none() {
                scan.root_path.clone()
            } else {
                entry.name.to_string()
            },
        });
        cur = entry.parent;
    }
    crumbs.reverse();
    Ok(crumbs)
}

#[tauri::command]
fn get_path(state: State<'_, AppState>, id: EntryId) -> Result<String, String> {
    let scan = state.current()?;
    check_id(&scan, id)?;
    let mut cache = state
        .path_cache
        .lock()
        .map_err(|_| "state tidak tersedia")?;
    Ok(cache.path_of(&scan, id))
}

#[tauri::command]
fn reveal_in_explorer(state: State<'_, AppState>, id: EntryId) -> Result<(), String> {
    let scan = state.current()?;
    check_id(&scan, id)?;
    let path = {
        let mut cache = state
            .path_cache
            .lock()
            .map_err(|_| "state tidak tersedia")?;
        cache.path_of(&scan, id)
    };
    reveal_path(&path)
}

#[cfg(windows)]
fn reveal_path(path: &str) -> Result<(), String> {
    use std::os::windows::process::CommandExt;
    use std::process::Command;

    const CREATE_NO_WINDOW: u32 = 0x0800_0000;
    Command::new("explorer")
        .arg(format!("/select,{path}"))
        .creation_flags(CREATE_NO_WINDOW)
        .spawn()
        .map(|_| ())
        .map_err(|e| format!("gagal membuka Explorer: {e}"))
}

#[cfg(not(windows))]
fn reveal_path(_path: &str) -> Result<(), String> {
    Err("Tampilkan di Explorer hanya didukung di Windows".into())
}

#[tauri::command]
fn export_csv(state: State<'_, AppState>, path: String) -> Result<String, String> {
    let scan = state.current()?;
    let file = std::fs::File::create(&path).map_err(|e| format!("gagal membuat {path}: {e}"))?;
    let mut writer = BufWriter::new(file);
    to_csv(&scan, &mut writer).map_err(|e| format!("gagal menulis CSV: {e}"))?;
    writer
        .flush()
        .map_err(|e| format!("gagal menulis CSV: {e}"))?;
    Ok(path)
}

#[tauri::command]
fn export_json(state: State<'_, AppState>, path: String) -> Result<String, String> {
    let scan = state.current()?;
    let file = std::fs::File::create(&path).map_err(|e| format!("gagal membuat {path}: {e}"))?;
    let mut writer = BufWriter::new(file);
    write_json(&scan, &mut writer).map_err(|e| format!("gagal menulis JSON: {e}"))?;
    writer
        .flush()
        .map_err(|e| format!("gagal menulis JSON: {e}"))?;
    Ok(path)
}

// ---------- Phase 2: cleanup, history/restore, duplicates ----------

/// Existence check used to drop stale plan entries after items have been cleaned. Uses the
/// Windows extended-length prefix so long paths are checked correctly.
fn cleanup_path_exists(path: &str) -> bool {
    #[cfg(windows)]
    let check = {
        let s = path.replace('/', "\\");
        if s.starts_with(r"\\?\") || s.starts_with(r"\\.\") {
            s
        } else if let Some(rest) = s.strip_prefix(r"\\") {
            format!(r"\\?\UNC\{rest}")
        } else {
            format!(r"\\?\{s}")
        }
    };
    #[cfg(not(windows))]
    let check = path.to_string();
    std::fs::symlink_metadata(check).is_ok()
}

fn rebuild_plan_totals(plan: &mut CleanupPlan) {
    plan.total_items = plan.items.len();
    plan.total_bytes = plan.items.iter().map(|i| i.size).sum();
    plan.total_files = plan.items.iter().map(|i| i.file_count).sum();
    let mut summary: Vec<RuleSummary> = Vec::new();
    for item in &plan.items {
        match summary.iter_mut().find(|s| s.rule_id == item.rule_id) {
            Some(entry) => {
                entry.items += 1;
                entry.bytes += item.size;
            }
            None => summary.push(RuleSummary {
                rule_id: item.rule_id.clone(),
                rule_name: item.rule_name.clone(),
                items: 1,
                bytes: item.size,
            }),
        }
    }
    plan.summary = summary;
}

/// Dry-run plan for the current scan with built-in rules. Entries that no longer exist on
/// disk (already cleaned or removed elsewhere) are dropped so the UI never offers ghosts.
fn current_cleanup_plan(scan: &ScanResult) -> CleanupPlan {
    let now = now_unix();
    let mut plan = build_plan(scan, &RuleSet::builtin(), now);
    plan.items.retain(|item| cleanup_path_exists(&item.path));
    rebuild_plan_totals(&mut plan);
    plan.generated_at_unix = now;
    plan
}

#[tauri::command(async)]
fn get_cleanup_plan(state: State<'_, AppState>) -> Result<CleanupPlan, String> {
    let scan = state.current()?;
    Ok(current_cleanup_plan(&scan))
}

/// Moves the selected entries (by scan entry id) to the Recycle Bin. Only entries that are
/// part of the freshly computed plan are eligible, so a stale or forged id cannot move
/// anything the rules do not currently propose.
#[tauri::command(async)]
fn apply_cleanup(
    state: State<'_, AppState>,
    entry_ids: Vec<EntryId>,
) -> Result<ApplyReport, String> {
    let _guard = state
        .cleanup_lock
        .lock()
        .map_err(|_| "state tidak tersedia".to_string())?;
    if entry_ids.is_empty() {
        return Err("Tidak ada item yang dipilih untuk dibersihkan".into());
    }
    let scan = state.current()?;
    let plan = build_plan(&scan, &RuleSet::builtin(), now_unix());
    let selected: HashSet<EntryId> = entry_ids.into_iter().collect();
    let items: Vec<CleanupItem> = plan
        .items
        .iter()
        .filter(|item| selected.contains(&item.entry_id))
        .cloned()
        .collect();
    if items.is_empty() {
        return Err("Item yang dipilih sudah tidak ada atau tidak lagi memenuhi aturan".into());
    }
    let sink = disk_platform::default_trash_sink();
    let journal = Journal::new(default_journal_path());
    apply_items(
        &plan,
        &items,
        sink.as_ref(),
        &journal,
        &ApplyOptions::default(),
    )
}

#[tauri::command(async)]
fn get_journal_batches() -> Result<Vec<BatchView>, String> {
    let batches = Journal::new(default_journal_path()).batches_newest_first()?;
    Ok(batches.into_iter().take(30).collect())
}

#[tauri::command(async)]
fn restore_batch(
    state: State<'_, AppState>,
    batch_id: String,
    item_ids: Option<Vec<u32>>,
) -> Result<RestoreReport, String> {
    let _guard = state
        .cleanup_lock
        .lock()
        .map_err(|_| "state tidak tersedia".to_string())?;
    let sink = disk_platform::default_trash_sink();
    restore_items(
        &default_journal_path(),
        Some(&batch_id),
        item_ids.as_deref(),
        sink.as_ref(),
        now_unix(),
    )
}

#[tauri::command(async)]
fn find_duplicates(
    state: State<'_, AppState>,
    min_size: u64,
    top: usize,
) -> Result<DupesReport, String> {
    let scan = state.current()?;
    let opts = DupesOptions {
        min_size,
        max_groups: Some(top.clamp(1, 100)),
        ..DupesOptions::default()
    };
    Ok(disk_clean::find_duplicates(&scan, &opts))
}

#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    tauri::Builder::default()
        .plugin(tauri_plugin_dialog::init())
        .manage(AppState::default())
        .invoke_handler(tauri::generate_handler![
            list_volumes,
            start_scan,
            cancel_scan,
            get_summary,
            get_children,
            get_treemap,
            get_top,
            get_breadcrumb,
            get_path,
            reveal_in_explorer,
            export_csv,
            export_json,
            get_cleanup_plan,
            apply_cleanup,
            get_journal_batches,
            restore_batch,
            find_duplicates
        ])
        .run(tauri::generate_context!())
        .expect("error while running disktool");
}

#[cfg(test)]
mod tests {
    use super::*;
    use disk_core::model::{Entry, ScanError, Totals};

    /// root(0) ─ docs(1) ─ a.txt(2, 100 B)
    ///          └ b.bin(3, 300 B)
    fn tiny_scan() -> ScanResult {
        let entry = |parent, first_child, next_sibling, name: &str, kind, size| Entry {
            parent,
            first_child,
            next_sibling,
            name: name.into(),
            kind,
            logical_size: size,
            allocated_size: size,
            mtime_unix: 0,
            attrs: EntryAttrs::empty(),
            flags: EntryFlags::empty(),
        };
        ScanResult {
            root: 0,
            root_path: r"C:\data".into(),
            entries: vec![
                entry(None, Some(1), None, "data", EntryKind::Dir, 0),
                entry(Some(0), Some(2), Some(3), "docs", EntryKind::Dir, 0),
                entry(Some(1), None, None, "a.txt", EntryKind::File, 100),
                entry(Some(0), None, None, "b.bin", EntryKind::File, 300),
            ],
            subtree_size: vec![400, 100, 100, 300],
            volume: None,
            totals: Totals {
                files: 2,
                dirs: 2,
                bytes: 400,
                errors: 12,
            },
            errors: (0..12)
                .map(|i| ScanError {
                    path: format!(r"C:\data\secret{i}"),
                    message: "access denied".into(),
                })
                .collect(),
            duration_ms: 42,
            cancelled: false,
        }
    }

    #[test]
    fn child_info_maps_entries_for_the_ui() {
        let scan = tiny_scan();

        let root = child_info(&scan, 0);
        assert_eq!(root.name, r"C:\data");
        assert_eq!(root.kind, EntryKind::Dir);
        assert!(root.has_children);
        assert_eq!(root.subtree_size, 400);

        let docs = child_info(&scan, 1);
        assert_eq!(docs.name, "docs");
        assert_eq!(docs.subtree_size, 100);
        assert!(docs.has_children);

        let file = child_info(&scan, 3);
        assert_eq!(file.name, "b.bin");
        assert_eq!(file.kind, EntryKind::File);
        assert!(!file.has_children);
        assert_eq!(file.logical_size, 300);
        assert_eq!(file.subtree_size, 300);
        assert!(!file.hidden && !file.system && !file.error);
    }

    #[test]
    fn summary_caps_error_samples_but_keeps_total() {
        let summary = ScanSummary::from_result(&tiny_scan());
        assert_eq!(summary.files, 2);
        assert_eq!(summary.dirs, 2);
        assert_eq!(summary.bytes, 400);
        assert_eq!(summary.errors, 12);
        assert_eq!(summary.error_samples.len(), 10);
        assert!(summary.error_samples[0].contains("secret0"));
        assert_eq!(summary.duration_ms, 42);
        assert_eq!(summary.entry_count, 4);
        assert!(!summary.cancelled);
    }

    #[test]
    fn check_id_rejects_out_of_range_ids() {
        let scan = tiny_scan();
        assert!(check_id(&scan, 0).is_ok());
        assert!(check_id(&scan, 3).is_ok());
        assert!(check_id(&scan, 4).is_err());
        assert!(check_id(&scan, u32::MAX).is_err());
    }

    #[test]
    fn cleanup_path_exists_handles_missing_and_present_paths() {
        let dir = std::env::temp_dir().join(format!("disktool-app-clean-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let file = dir.join("old.tmp");
        std::fs::write(&file, b"x").unwrap();
        assert!(cleanup_path_exists(&file.to_string_lossy()));
        assert!(!cleanup_path_exists(
            &dir.join("nope.tmp").to_string_lossy()
        ));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn rebuild_plan_totals_regroups_items_by_rule() {
        let item = |entry_id, rule_id: &str, rule_name: &str, size| CleanupItem {
            entry_id,
            path: format!(r"C:\data\{entry_id}"),
            relative_path: format!("{entry_id}.tmp"),
            kind: EntryKind::File,
            rule_id: rule_id.into(),
            rule_name: rule_name.into(),
            size,
            file_count: 1,
            mtime_unix: 0,
            hidden: false,
            system: false,
        };
        let stale = |rule_id: &str, rule_name: &str| RuleSummary {
            rule_id: rule_id.into(),
            rule_name: rule_name.into(),
            items: 9,
            bytes: 9,
        };
        let mut plan = CleanupPlan {
            root_path: r"C:\data".into(),
            generated_at_unix: 0,
            total_items: 99,
            total_bytes: 99,
            total_files: 99,
            items: vec![
                item(0, "a", "Aturan A", 10),
                item(1, "b", "Aturan B", 20),
                item(2, "a", "Aturan A", 5),
            ],
            summary: vec![stale("a", "Aturan A"), stale("b", "Aturan B")],
        };
        rebuild_plan_totals(&mut plan);
        assert_eq!(plan.total_items, 3);
        assert_eq!(plan.total_bytes, 35);
        assert_eq!(plan.total_files, 3);
        assert_eq!(plan.summary.len(), 2);
        assert_eq!(plan.summary[0].rule_id, "a");
        assert_eq!(plan.summary[0].items, 2);
        assert_eq!(plan.summary[0].bytes, 15);
        assert_eq!(plan.summary[1].rule_id, "b");
        assert_eq!(plan.summary[1].items, 1);
        assert_eq!(plan.summary[1].bytes, 20);
    }
}
