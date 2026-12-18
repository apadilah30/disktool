mod common;

use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU32, Ordering};

use common::{age_days, set_mtime, TempTree, NOW};
use disk_clean::{
    apply_items, build_plan, restore_items, ApplyOptions, CleanupPlan, ItemState, Journal, RuleSet,
    TrashSink,
};

/// Moves files into a sibling "trash" folder with plain renames; enough to exercise the
/// engine's bookkeeping, recovery, and failure paths without touching the real Recycle Bin.
struct TestTrash {
    dir: PathBuf,
    counter: AtomicU32,
}

impl TestTrash {
    fn new(dir: PathBuf) -> Self {
        fs::create_dir_all(&dir).unwrap();
        Self {
            dir,
            counter: AtomicU32::new(0),
        }
    }
}

impl TrashSink for TestTrash {
    fn recycle(&self, path: &Path) -> Result<String, String> {
        if !path.exists() {
            return Err(format!("tidak ditemukan: {}", path.display()));
        }
        let name = path
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_else(|| "item".into());
        let n = self.counter.fetch_add(1, Ordering::Relaxed);
        let dest = self.dir.join(format!("{n}-{name}"));
        fs::rename(path, &dest).map_err(|e| format!("gagal memindahkan: {e}"))?;
        Ok(dest.to_string_lossy().into_owned())
    }

    fn restore(&self, trash_locator: &str, original_path: &Path) -> Result<(), String> {
        let src = Path::new(trash_locator);
        if fs::symlink_metadata(src).is_err() {
            return Err("item tidak ada di trash".into());
        }
        if fs::symlink_metadata(original_path).is_ok() {
            return Err("tujuan sudah ada".into());
        }
        if let Some(parent) = original_path.parent() {
            fs::create_dir_all(parent).map_err(|e| format!("gagal membuat folder: {e}"))?;
        }
        fs::rename(src, original_path).map_err(|e| format!("gagal memulihkan: {e}"))
    }
}

struct Fixture {
    tree: TempTree,
    trash: TestTrash,
    journal: Journal,
    plan: CleanupPlan,
}

impl Drop for Fixture {
    fn drop(&mut self) {
        if let Some(dir) = self.trash.dir.parent() {
            let _ = fs::remove_dir_all(dir);
        }
    }
}

/// Root contains two old .tmp files (b/old2.tmp = 20 B, a/old.tmp = 10 B) and a keep.txt.
/// Built-in rules propose exactly the two .tmp files, largest first.
fn fixture(tag: &str) -> Fixture {
    let tree = TempTree::new(tag);
    let b = tree.write("b/old2.tmp", b"01234567890123456789");
    let a = tree.write("a/old.tmp", b"0123456789");
    let keep = tree.write("c/keep.txt", b"keep");
    age_days(&b, 10);
    age_days(&a, 10);
    age_days(&keep, 100);
    let scan = tree.scan();
    let plan = build_plan(&scan, &RuleSet::builtin(), NOW);
    assert_eq!(plan.total_items, 2, "fixture should plan two items");
    assert!(plan.items[0].relative_path.ends_with("old2.tmp"));
    assert!(plan.items[1].relative_path.ends_with("old.tmp"));

    let trash_root = common::unique_temp_dir(&format!("trash-{tag}"));
    let trash = TestTrash::new(trash_root.join("bin"));
    let journal = Journal::new(trash_root.join("journal.jsonl"));
    Fixture {
        tree,
        trash,
        journal,
        plan,
    }
}

fn opts(batch: &str) -> ApplyOptions {
    ApplyOptions {
        now_unix: NOW,
        batch_id: Some(batch.into()),
    }
}

#[test]
fn apply_moves_items_logs_them_and_restore_brings_them_back() {
    let fx = fixture("roundtrip");
    let report = apply_items(
        &fx.plan,
        &fx.plan.items,
        &fx.trash,
        &fx.journal,
        &opts("b-1"),
    )
    .unwrap();
    assert_eq!(report.batch_id, "b-1");
    assert_eq!(report.trashed_count, 2);
    assert_eq!(report.trashed_bytes, 30);
    assert_eq!(report.failed_count, 0);
    assert_eq!(report.trashed[0].path, fx.plan.items[0].path);
    assert!(Path::new(&report.trashed[0].trash_path).exists());
    assert!(!fx.tree.path("a/old.tmp").exists());
    assert!(!fx.tree.path("b/old2.tmp").exists());
    assert!(fx.tree.path("c/keep.txt").exists());

    let batches = fx.journal.batches().unwrap();
    assert_eq!(batches.len(), 1);
    let batch = &batches[0];
    assert_eq!(batch.batch_id, "b-1");
    assert_eq!(batch.planned_items, 2);
    assert_eq!(batch.planned_bytes, 30);
    assert_eq!(batch.trashed_count(), 2);
    assert_eq!(batch.trashed_bytes(), 30);
    assert_eq!(batch.restored_count(), 0);
    assert_eq!(batch.items[0].state, ItemState::Trashed);
    assert_eq!(batch.items[0].item_id, 1);
    assert_eq!(batch.items[0].original_path, fx.plan.items[0].path);
    assert!(batch.items[0]
        .trash_path
        .as_deref()
        .unwrap()
        .contains("bin"));

    let restored = restore_items(fx.journal.path(), Some("b-1"), None, &fx.trash, NOW + 5).unwrap();
    assert_eq!(restored.batch_id, "b-1");
    assert_eq!(restored.restored_count, 2);
    assert_eq!(restored.restored_bytes, 30);
    assert_eq!(restored.failed_count, 0);
    assert_eq!(fs::read(fx.tree.path("a/old.tmp")).unwrap(), b"0123456789");
    assert_eq!(
        fs::read(fx.tree.path("b/old2.tmp")).unwrap(),
        b"01234567890123456789"
    );
    assert!(!fx.trash.dir.read_dir().unwrap().any(|_| true));

    let batch = fx.journal.batch("b-1").unwrap().unwrap();
    assert_eq!(batch.trashed_count(), 0);
    assert_eq!(batch.restored_count(), 2);
    assert_eq!(batch.restored_bytes(), 30);
    assert!(batch.items.iter().all(|i| i.state == ItemState::Restored));
    assert_eq!(batch.items[0].restored_at_unix, Some(NOW + 5));
    assert_eq!(batch.items[0].error, None);

    // Nothing left to restore in this batch.
    let err = restore_items(fx.journal.path(), Some("b-1"), None, &fx.trash, NOW + 6).unwrap_err();
    assert!(err.contains("tidak punya item"), "{err}");
    let err = restore_items(fx.journal.path(), None, None, &fx.trash, NOW + 6).unwrap_err();
    assert!(err.contains("tidak ada batch"), "{err}");
}

#[test]
fn apply_can_take_a_subset_and_restore_can_target_single_items() {
    let fx = fixture("subset");

    // Only the second planned item (a/old.tmp) is cleaned.
    let report = apply_items(
        &fx.plan,
        &fx.plan.items[1..2],
        &fx.trash,
        &fx.journal,
        &opts("b-subset"),
    )
    .unwrap();
    assert_eq!(report.trashed_count, 1);
    assert_eq!(report.trashed_bytes, 10);
    assert!(fx.tree.path("b/old2.tmp").exists());
    assert!(!fx.tree.path("a/old.tmp").exists());
    let batch = fx.journal.batch("b-subset").unwrap().unwrap();
    assert_eq!(batch.items.len(), 1);
    assert_eq!(batch.items[0].item_id, 1);
    assert!(
        batch.items[0].original_path.ends_with("a\\old.tmp")
            || batch.items[0].original_path.ends_with("a/old.tmp")
    );

    // Restoring item 1 brings just that file back.
    let restored = restore_items(
        fx.journal.path(),
        Some("b-subset"),
        Some(&[1]),
        &fx.trash,
        NOW + 1,
    )
    .unwrap();
    assert_eq!(restored.restored_count, 1);
    assert!(fx.tree.path("a/old.tmp").exists());
}

#[test]
fn restore_without_batch_id_picks_latest_batch_with_trashed_items() {
    let fx = fixture("latest");

    // Batch one: only b/old2.tmp (item index 0).
    apply_items(
        &fx.plan,
        &fx.plan.items[0..1],
        &fx.trash,
        &fx.journal,
        &opts("b-one"),
    )
    .unwrap();
    // Batch two: only a/old.tmp (item index 1) — but it gets item_id 1 in its own batch.
    apply_items(
        &fx.plan,
        &fx.plan.items[1..2],
        &fx.trash,
        &fx.journal,
        &opts("b-two"),
    )
    .unwrap();
    assert_eq!(fx.journal.batches().unwrap().len(), 2);

    // No explicit batch: restores batch two (the newest) only.
    let restored = restore_items(fx.journal.path(), None, None, &fx.trash, NOW + 2).unwrap();
    assert_eq!(restored.batch_id, "b-two");
    assert_eq!(restored.restored_count, 1);
    assert!(fx.tree.path("a/old.tmp").exists());
    assert!(!fx.tree.path("b/old2.tmp").exists());

    // Next call picks batch one, the latest batch that still has trashed items.
    let restored = restore_items(fx.journal.path(), None, None, &fx.trash, NOW + 3).unwrap();
    assert_eq!(restored.batch_id, "b-one");
    assert!(fx.tree.path("b/old2.tmp").exists());

    // Newest-first listing for the history panel.
    let newest = fx.journal.batches_newest_first().unwrap();
    assert_eq!(newest[0].batch_id, "b-two");
    assert_eq!(newest[1].batch_id, "b-one");
}

#[test]
fn restore_validates_item_ids() {
    let fx = fixture("ids");
    apply_items(
        &fx.plan,
        &fx.plan.items,
        &fx.trash,
        &fx.journal,
        &opts("b-ids"),
    )
    .unwrap();

    let err = restore_items(
        fx.journal.path(),
        Some("b-ids"),
        Some(&[99]),
        &fx.trash,
        NOW,
    )
    .unwrap_err();
    assert!(err.contains("item 99 tidak ada"), "{err}");
    let err = restore_items(fx.journal.path(), Some("nope"), None, &fx.trash, NOW).unwrap_err();
    assert!(err.contains("tidak ada di jurnal"), "{err}");

    // Restore only item 2 (a/old.tmp). Item 1 stays in the trash, item 2 is restored.
    let restored = restore_items(
        fx.journal.path(),
        Some("b-ids"),
        Some(&[2]),
        &fx.trash,
        NOW + 1,
    )
    .unwrap();
    assert_eq!(restored.restored_count, 1);
    assert!(restored.restored[0].path.ends_with("old.tmp"));
    assert!(fx.tree.path("a/old.tmp").exists());
    assert!(!fx.tree.path("b/old2.tmp").exists());

    // Item 2 is no longer "trashed", so asking for it again is rejected.
    let err = restore_items(
        fx.journal.path(),
        Some("b-ids"),
        Some(&[2]),
        &fx.trash,
        NOW + 2,
    )
    .unwrap_err();
    assert!(err.contains("tidak berstatus"), "{err}");

    // Remaining item can still be restored.
    let restored =
        restore_items(fx.journal.path(), Some("b-ids"), None, &fx.trash, NOW + 3).unwrap();
    assert_eq!(restored.restored_count, 1);
    assert!(restored.restored[0].path.ends_with("old2.tmp"));
    assert!(fx.tree.path("b/old2.tmp").exists());
}

#[test]
fn apply_records_failures_and_continues_with_the_rest() {
    let fx = fixture("failure");
    // a/old.tmp vanishes after the scan but before apply.
    fs::remove_file(fx.tree.path("a/old.tmp")).unwrap();

    let report = apply_items(
        &fx.plan,
        &fx.plan.items,
        &fx.trash,
        &fx.journal,
        &opts("b-fail"),
    )
    .unwrap();
    assert_eq!(report.trashed_count, 1);
    assert_eq!(report.failed_count, 1);
    assert_eq!(report.trashed_bytes, 20);
    assert_eq!(report.failed[0].item_id, 2);
    assert!(report.failed[0].path.ends_with("old.tmp"));
    assert!(
        report.failed[0].error.contains("tidak ditemukan"),
        "{}",
        report.failed[0].error
    );
    assert!(!fx.tree.path("b/old2.tmp").exists());

    let batch = fx.journal.batch("b-fail").unwrap().unwrap();
    assert_eq!(batch.items.len(), 2);
    assert_eq!(batch.items[0].state, ItemState::Trashed);
    assert_eq!(batch.items[1].state, ItemState::Failed);
    assert_eq!(batch.trashed_count(), 1);
    assert_eq!(batch.failed_count(), 1);
    assert!(batch.items[1]
        .error
        .as_deref()
        .unwrap()
        .contains("tidak ditemukan"));

    // Only the successfully trashed item can be restored.
    let restored =
        restore_items(fx.journal.path(), Some("b-fail"), None, &fx.trash, NOW + 1).unwrap();
    assert_eq!(restored.restored_count, 1);
    assert!(fx.tree.path("b/old2.tmp").exists());
    let batch = fx.journal.batch("b-fail").unwrap().unwrap();
    assert_eq!(batch.restored_count(), 1);
    assert_eq!(batch.failed_count(), 1);

    let err = restore_items(
        fx.journal.path(),
        Some("b-fail"),
        Some(&[2]),
        &fx.trash,
        NOW + 2,
    )
    .unwrap_err();
    assert!(err.contains("tidak berstatus"), "{err}");
}

#[test]
fn restore_refuses_to_overwrite_and_can_be_retried() {
    let fx = fixture("conflict");
    apply_items(
        &fx.plan,
        &fx.plan.items,
        &fx.trash,
        &fx.journal,
        &opts("b-conflict"),
    )
    .unwrap();

    // A new file now occupies the original path of a/old.tmp (item 2).
    fx.tree.write("a/old.tmp", b"BARU");
    let restored = restore_items(
        fx.journal.path(),
        Some("b-conflict"),
        None,
        &fx.trash,
        NOW + 1,
    )
    .unwrap();
    assert_eq!(restored.restored_count, 1);
    assert_eq!(restored.failed_count, 1);
    assert!(restored.failed[0].path.ends_with("old.tmp"));
    assert!(restored.failed[0].error.contains("tujuan sudah ada"));
    assert_eq!(fs::read(fx.tree.path("a/old.tmp")).unwrap(), b"BARU");
    assert!(fx.tree.path("b/old2.tmp").exists());

    let batch = fx.journal.batch("b-conflict").unwrap().unwrap();
    assert_eq!(batch.items[1].state, ItemState::Trashed);
    assert_eq!(batch.items[1].error.as_deref(), Some("tujuan sudah ada"));
    // The failed restore did not lose the trashed copy.
    let locator = batch.items[1].trash_path.clone().unwrap();
    assert_eq!(fs::read(&locator).unwrap(), b"0123456789");

    // Remove the conflict and retry just that item: content comes back intact.
    fs::remove_file(fx.tree.path("a/old.tmp")).unwrap();
    let restored = restore_items(
        fx.journal.path(),
        Some("b-conflict"),
        Some(&[2]),
        &fx.trash,
        NOW + 2,
    )
    .unwrap();
    assert_eq!(restored.restored_count, 1);
    assert_eq!(restored.failed_count, 0);
    assert_eq!(fs::read(fx.tree.path("a/old.tmp")).unwrap(), b"0123456789");
    let batch = fx.journal.batch("b-conflict").unwrap().unwrap();
    assert_eq!(batch.items[1].state, ItemState::Restored);
    assert_eq!(batch.items[1].error, None);
}

#[test]
fn empty_selection_does_not_start_a_batch() {
    let fx = fixture("empty");
    let report = apply_items(&fx.plan, &[], &fx.trash, &fx.journal, &opts("b-empty")).unwrap();
    assert_eq!(report.trashed_count, 0);
    assert_eq!(report.failed_count, 0);
    assert!(fx.journal.read_events().unwrap().is_empty());

    let err = restore_items(fx.journal.path(), None, None, &fx.trash, NOW).unwrap_err();
    assert!(err.contains("tidak ada batch"), "{err}");
}

#[test]
fn reports_serialize_with_camel_case_fields() {
    let fx = fixture("json");
    let report = apply_items(
        &fx.plan,
        &fx.plan.items[0..1],
        &fx.trash,
        &fx.journal,
        &opts("b-json"),
    )
    .unwrap();
    let v = serde_json::to_value(&report).unwrap();
    assert_eq!(v["trashedCount"], 1);
    assert_eq!(v["batchId"], "b-json");
    assert!(v["trashed"][0]["trashPath"].is_string());
    set_mtime(&fx.tree.path("c/keep.txt"), NOW as i64);
}
