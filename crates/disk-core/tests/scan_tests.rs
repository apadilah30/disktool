mod common;

use std::path::{Path, PathBuf};
use std::sync::atomic::AtomicBool;
use std::sync::Mutex;

use common::{build_fixture, TempDir, FIXTURE_BYTES, FIXTURE_DIRS, FIXTURE_FILES};
use disk_core::*;

/// Removes machine-specific fields so results can be compared across runs and machines.
fn normalize(mut r: ScanResult) -> ScanResult {
    r.root_path = "<root>".into();
    r.entries[0].name = "<root>".into();
    r.duration_ms = 0;
    for e in &mut r.entries {
        e.mtime_unix = 0;
    }
    r
}

fn scan_dir(root: &Path, options: &ScanOptions) -> ScanResult {
    let cancel = AtomicBool::new(false);
    scan(root, &StdDirReader, options, &cancel, None)
}

#[test]
fn scan_counts_files_dirs_and_bytes() {
    let tmp = TempDir::new("counts");
    build_fixture(tmp.path());

    let res = scan_dir(tmp.path(), &ScanOptions::default());

    assert!(!res.cancelled);
    assert_eq!(res.totals.files, FIXTURE_FILES);
    assert_eq!(res.totals.dirs, FIXTURE_DIRS);
    assert_eq!(res.totals.bytes, FIXTURE_BYTES);
    assert_eq!(res.totals.errors, 0);
    assert!(res.errors.is_empty());
    assert_eq!(res.subtree_size.len(), res.entries.len());
    assert_eq!(res.subtree_size_of(res.root), FIXTURE_BYTES);
}

#[test]
fn golden_snapshot() {
    let tmp = TempDir::new("golden");
    build_fixture(tmp.path());
    let res = normalize(scan_dir(
        tmp.path(),
        &ScanOptions {
            threads: Some(2),
            ..Default::default()
        },
    ));

    let actual = serde_json::to_string_pretty(&res).expect("serialize scan result");
    let snapshot_path = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("tests")
        .join("snapshots")
        .join("scan_golden.json");

    if std::env::var_os("UPDATE_SNAPSHOT").is_some() || !snapshot_path.exists() {
        std::fs::create_dir_all(snapshot_path.parent().unwrap()).unwrap();
        std::fs::write(&snapshot_path, format!("{actual}\n")).unwrap();
    }
    let expected = std::fs::read_to_string(&snapshot_path).expect("read snapshot");
    // Keep the comparison independent of git's line-ending checkout on Windows.
    let expected = expected.replace("\r\n", "\n");
    assert_eq!(
        actual.trim_end(),
        expected.trim_end(),
        "scan output drifted from tests/snapshots/scan_golden.json; re-run with UPDATE_SNAPSHOT=1 if intended"
    );
}

#[test]
fn parallel_scan_matches_sequential() {
    let tmp = TempDir::new("parallel");
    build_fixture(tmp.path());

    let seq = normalize(scan_dir(
        tmp.path(),
        &ScanOptions {
            threads: Some(1),
            ..Default::default()
        },
    ));
    for threads in [2, 4, 8] {
        let par = normalize(scan_dir(
            tmp.path(),
            &ScanOptions {
                threads: Some(threads),
                ..Default::default()
            },
        ));
        assert_eq!(
            serde_json::to_value(&seq).unwrap(),
            serde_json::to_value(&par).unwrap(),
            "thread count {threads} changed the result"
        );
    }
}

struct FakeReader;

impl DirReader for FakeReader {
    fn read_dir(&self, path: &Path) -> Result<Vec<DirEntryInfo>, ScanError> {
        let name = path
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_default();
        if name == "denied" {
            return Err(ScanError {
                path: path.display().to_string(),
                message: "access denied".into(),
            });
        }
        let info = |name: &str, kind: EntryKind, size: u64| DirEntryInfo {
            name: name.into(),
            kind,
            logical_size: size,
            allocated_size: size,
            mtime_unix: 0,
            attrs: EntryAttrs::empty(),
            flags: EntryFlags::empty(),
        };
        match name.as_str() {
            "<root>" => Ok(vec![
                info("denied", EntryKind::Dir, 0),
                info("ok", EntryKind::Dir, 0),
                info("f.txt", EntryKind::File, 10),
            ]),
            "ok" => Ok(vec![info("g.txt", EntryKind::File, 5)]),
            _ => Ok(vec![]),
        }
    }
}

#[test]
fn unreadable_directory_is_recorded_and_flagged() {
    let cancel = AtomicBool::new(false);
    let res = scan(
        Path::new("<root>"),
        &FakeReader,
        &ScanOptions::default(),
        &cancel,
        None,
    );

    assert_eq!(res.totals.files, 2);
    assert_eq!(res.totals.dirs, 3);
    assert_eq!(res.totals.errors, 1);
    assert_eq!(res.errors.len(), 1);
    assert!(res.errors[0].path.ends_with("denied"));
    assert_eq!(res.totals.bytes, 15);

    let denied = res.entries.iter().find(|e| &*e.name == "denied").unwrap();
    assert!(denied.flags.contains(EntryFlags::ERROR));
    assert!(denied.first_child.is_none());
}

#[test]
fn error_detail_list_is_capped_but_totals_count_everything() {
    let cancel = AtomicBool::new(false);
    let opts = ScanOptions {
        max_errors: 0,
        ..Default::default()
    };
    let res = scan(Path::new("<root>"), &FakeReader, &opts, &cancel, None);
    assert_eq!(res.totals.errors, 1);
    assert!(res.errors.is_empty());
}

#[test]
fn pre_cancelled_scan_returns_only_root() {
    let tmp = TempDir::new("cancel");
    build_fixture(tmp.path());
    let cancel = AtomicBool::new(true);

    let res = scan(
        tmp.path(),
        &StdDirReader,
        &ScanOptions::default(),
        &cancel,
        None,
    );

    assert!(res.cancelled);
    assert_eq!(res.entries.len(), 1);
    assert_eq!(res.totals.files, 0);
    assert_eq!(res.totals.dirs, 1);
    assert_eq!(res.totals.bytes, 0);
}

#[test]
fn progress_reports_final_totals() {
    let tmp = TempDir::new("progress");
    build_fixture(tmp.path());
    let events = Mutex::new(Vec::new());
    let cb = |p: Progress| events.lock().unwrap().push(p);
    let cancel = AtomicBool::new(false);

    let res = scan(
        tmp.path(),
        &StdDirReader,
        &ScanOptions::default(),
        &cancel,
        Some(&cb),
    );

    let events = events.into_inner().unwrap();
    assert!(!events.is_empty());
    let last = events.last().unwrap();
    assert_eq!(last.files, res.totals.files);
    assert_eq!(last.bytes, FIXTURE_BYTES);
    assert_eq!(last.errors, 0);
}

#[test]
fn missing_root_is_an_error_not_a_panic() {
    let tmp = TempDir::new("missing");
    let missing = tmp.path().join("does-not-exist");
    let res = scan_dir(&missing, &ScanOptions::default());
    assert_eq!(res.entries.len(), 1);
    assert_eq!(res.totals.errors, 1);
    assert!(res.entries[0].flags.contains(EntryFlags::ERROR));
}

#[cfg(unix)]
#[test]
fn symlinks_are_not_followed() {
    use std::os::unix::fs::symlink;

    let tmp = TempDir::new("symlink");
    std::fs::create_dir_all(tmp.path().join("real")).unwrap();
    std::fs::write(tmp.path().join("real").join("a.txt"), b"abcd").unwrap();
    symlink(tmp.path(), tmp.path().join("loop")).unwrap();

    let res = scan(
        tmp.path(),
        &StdDirReader,
        &ScanOptions::default(),
        &AtomicBool::new(false),
        None,
    );

    assert_eq!(res.totals.files, 1);
    assert_eq!(res.totals.bytes, 4);
    let loop_entry = res.entries.iter().find(|e| &*e.name == "loop").unwrap();
    assert!(loop_entry.attrs.contains(EntryAttrs::REPARSE));
    assert!(loop_entry.first_child.is_none());
}
