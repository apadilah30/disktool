#![allow(dead_code)]

use std::fs::{self, OpenOptions};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};

use disk_core::{scan, ScanOptions, ScanResult, StdDirReader};

/// Fixed "now" for deterministic age-based tests: 2027-01-15T08:00:00Z.
pub const NOW: u64 = 1_800_000_000;

static COUNTER: AtomicU64 = AtomicU64::new(0);

pub struct TempTree {
    pub root: PathBuf,
}

pub fn unique_temp_dir(tag: &str) -> PathBuf {
    let n = COUNTER.fetch_add(1, Ordering::Relaxed);
    let dir = std::env::temp_dir().join(format!(
        "disktool-clean-{}-{}-{}",
        tag,
        std::process::id(),
        n
    ));
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(&dir).unwrap();
    dir
}

impl TempTree {
    pub fn new(tag: &str) -> Self {
        Self {
            root: unique_temp_dir(tag),
        }
    }

    pub fn path(&self, rel: &str) -> PathBuf {
        self.root.join(rel)
    }

    pub fn write(&self, rel: &str, bytes: &[u8]) -> PathBuf {
        let path = self.path(rel);
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent).unwrap();
        }
        fs::write(&path, bytes).unwrap();
        path
    }

    /// Creates a file of `size` bytes instantly (sparse-style `set_len`) for size-threshold tests.
    pub fn write_sized(&self, rel: &str, size: u64) -> PathBuf {
        let path = self.path(rel);
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent).unwrap();
        }
        let file = OpenOptions::new()
            .create(true)
            .write(true)
            .truncate(true)
            .open(&path)
            .unwrap();
        file.set_len(size).unwrap();
        path
    }

    pub fn scan(&self) -> ScanResult {
        let cancel = AtomicBool::new(false);
        scan(
            &self.root,
            &StdDirReader,
            &ScanOptions::default(),
            &cancel,
            None,
        )
    }
}

impl Drop for TempTree {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.root);
    }
}

/// Sets mtime on a file or directory to `NOW - days_ago * 86400` (or other explicit unix time).
pub fn age_days(path: &Path, days_ago: u64) {
    set_mtime(path, NOW.saturating_sub(days_ago * 86_400) as i64);
}

#[allow(deprecated)] // std has no path-level setter that works on directories on Windows
pub fn set_mtime(path: &Path, unix_secs: i64) {
    filetime::set_file_mtime(path, filetime::FileTime::from_unix_time(unix_secs, 0)).unwrap();
}

/// Finds the entry id for a `/`-separated path relative to the scan root.
pub fn id_of(result: &ScanResult, rel: &str) -> u32 {
    let want = rel.replace('\\', "/");
    for id in 0..result.entries.len() as u32 {
        let mut parts = Vec::new();
        let mut cur = Some(id);
        while let Some(c) = cur {
            let e = result.entry(c);
            if e.parent.is_none() {
                break;
            }
            parts.push(e.name.to_string());
            cur = e.parent;
        }
        parts.reverse();
        if parts.join("/") == want {
            return id;
        }
    }
    panic!("entry not found in scan: {rel}");
}
