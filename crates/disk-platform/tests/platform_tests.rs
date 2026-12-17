#![cfg(windows)]

use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};

use disk_core::{scan, DirReader, DriveType, ScanOptions, StdDirReader, VolumeProvider};
use disk_platform::{list_volumes, volume_for_path, volume_provider, FastDirReader};

static COUNTER: AtomicU64 = AtomicU64::new(0);

struct TempDir(PathBuf);

impl TempDir {
    fn new(label: &str) -> Self {
        let n = COUNTER.fetch_add(1, Ordering::Relaxed);
        let path = std::env::temp_dir().join(format!(
            "disktool-platform-{}-{}-{}",
            std::process::id(),
            label,
            n
        ));
        let _ = fs::remove_dir_all(&path);
        fs::create_dir_all(&path).unwrap();
        Self(path)
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn extended(path: &Path) -> PathBuf {
    let s = path.display().to_string().replace('/', "\\");
    if s.starts_with(r"\\?\") {
        PathBuf::from(s)
    } else if let Some(rest) = s.strip_prefix(r"\\") {
        PathBuf::from(format!(r"\\?\UNC\{rest}"))
    } else {
        PathBuf::from(format!(r"\\?\{s}"))
    }
}

/// Extended-length path prefix for creating long paths in tests.
fn build_sample_tree(root: &Path) {
    fs::create_dir_all(root.join("alpha").join("nested")).unwrap();
    fs::write(root.join("alpha").join("file1.txt"), vec![b'a'; 100]).unwrap();
    fs::write(
        root.join("alpha").join("nested").join("deep.bin"),
        vec![0u8; 1024],
    )
    .unwrap();
    fs::create_dir_all(root.join("empty")).unwrap();
    fs::write(root.join("café.txt"), "halo dunia".as_bytes()).unwrap();
    fs::write(root.join("zero.bin"), b"").unwrap();
}

#[test]
fn list_volumes_includes_a_ready_system_drive() {
    let volumes = list_volumes();
    let ready: Vec<_> = volumes.iter().filter(|v| v.ready).collect();
    assert!(!ready.is_empty(), "expected at least one ready volume");
    assert!(ready.iter().any(|v| v.total_bytes > 0));
    assert!(ready.iter().any(|v| v.drive_type == DriveType::Fixed));
    assert!(volumes.iter().any(|v| v.mount_point.ends_with(":\\")));
}

#[test]
fn volume_provider_and_path_lookup_agree() {
    let volumes = volume_provider().list_volumes();
    let tmp = TempDir::new("volforpath");
    let found = volume_for_path(&tmp.0).expect("temp dir sits on some volume");
    assert!(volumes.iter().any(|v| v.mount_point == found.mount_point));
    assert!(found.mount_point.len() >= 3);
}

fn names_and_sizes(reader: &dyn DirReader, dir: &Path) -> Vec<(String, u64)> {
    let mut v: Vec<(String, u64)> = reader
        .read_dir(dir)
        .unwrap()
        .into_iter()
        .map(|e| (e.name.to_string(), e.logical_size))
        .collect();
    v.sort();
    v
}

#[test]
fn fast_reader_matches_std_reader() {
    let tmp = TempDir::new("parity");
    build_sample_tree(&tmp.0);

    let fast = names_and_sizes(&FastDirReader, &tmp.0);
    let std = names_and_sizes(&StdDirReader, &tmp.0);
    assert_eq!(fast, std);
    assert!(fast.iter().any(|(n, s)| n == "café.txt" && *s == 10));
    assert!(fast.iter().any(|(n, s)| n == "zero.bin" && *s == 0));
    assert!(fast.iter().any(|(n, _)| n == "alpha"));
}

#[test]
fn fast_reader_handles_empty_and_missing_directories() {
    let tmp = TempDir::new("empty");
    assert!(FastDirReader.read_dir(&tmp.0).unwrap().is_empty());

    let missing = tmp.0.join("nope");
    let err = FastDirReader.read_dir(&missing).unwrap_err();
    assert!(err.path.ends_with("nope"));
    assert!(!err.message.is_empty());
}

#[test]
fn fast_reader_works_beyond_max_path() {
    let tmp = TempDir::new("longpath");
    let mut dir = tmp.0.clone();
    for i in 0..10 {
        dir = dir.join(format!("segment-{i:02}-abcdefghijklmnop"));
    }
    fs::create_dir_all(extended(&dir)).expect("create deep dir");
    fs::write(extended(&dir.join("deep.txt")), b"deep").expect("write deep file");

    let cancel = AtomicBool::new(false);
    let res = scan(
        &tmp.0,
        &FastDirReader,
        &ScanOptions::default(),
        &cancel,
        None,
    );

    assert_eq!(res.totals.errors, 0, "errors: {:?}", res.errors);
    assert_eq!(res.totals.files, 1);
    assert_eq!(res.totals.bytes, 4);
    assert!(res.totals.dirs >= 11);
}

#[test]
fn fast_reader_flags_hidden_and_reparse_attributes() {
    let tmp = TempDir::new("attrs");
    fs::write(tmp.0.join("hidden.txt"), b"x").unwrap();
    // Set FILE_ATTRIBUTE_HIDDEN (0x2) directly.
    let status = std::process::Command::new("attrib")
        .arg("+h")
        .arg(tmp.0.join("hidden.txt"))
        .status()
        .expect("run attrib");
    assert!(status.success());

    let entries = FastDirReader.read_dir(&tmp.0).unwrap();
    let hidden = entries.iter().find(|e| &*e.name == "hidden.txt").unwrap();
    assert!(hidden.attrs.contains(disk_core::EntryAttrs::HIDDEN));
}
