#![allow(dead_code)]

use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

static COUNTER: AtomicU64 = AtomicU64::new(0);

/// Self-cleaning temp directory. Avoids a dev-dependency on `tempfile`.
pub struct TempDir {
    path: PathBuf,
}

impl TempDir {
    pub fn new(label: &str) -> Self {
        let n = COUNTER.fetch_add(1, Ordering::Relaxed);
        let path = std::env::temp_dir().join(format!(
            "disktool-test-{}-{}-{}",
            std::process::id(),
            label,
            n
        ));
        let _ = fs::remove_dir_all(&path);
        fs::create_dir_all(&path).expect("create temp dir");
        Self { path }
    }

    pub fn path(&self) -> &Path {
        &self.path
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.path);
    }
}

pub fn write_file(path: &Path, bytes: &[u8]) {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent).expect("create parent");
    }
    fs::write(path, bytes).expect("write file");
}

/// Deterministic fixture shared by golden and scanner tests.
///
/// Expected totals: 5 files, 7 dirs (including root), 1145 bytes.
pub fn build_fixture(root: &Path) {
    write_file(&root.join("alpha").join("file1.txt"), &[b'a'; 100]);
    write_file(
        &root.join("alpha").join("nested").join("deep.bin"),
        &[0u8; 1024],
    );
    fs::create_dir_all(root.join("beta").join("empty")).expect("create beta/empty");
    fs::create_dir_all(root.join("gamma")).expect("create gamma");
    write_file(&root.join("café").join("résumé.txt"), b"hello world 1234");
    write_file(&root.join("zebra.txt"), b"12345");
    write_file(&root.join("UPPER.TXT"), b"");
}

pub const FIXTURE_FILES: u64 = 5;
pub const FIXTURE_DIRS: u64 = 7;
pub const FIXTURE_BYTES: u64 = 1145;
