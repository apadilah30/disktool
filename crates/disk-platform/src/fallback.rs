use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

use disk_clean::TrashSink;
use disk_core::{DirEntryInfo, DirReader, ScanError, StdDirReader, VolumeInfo, VolumeProvider};

pub struct WindowsVolumeProvider;

impl VolumeProvider for WindowsVolumeProvider {
    fn list_volumes(&self) -> Vec<VolumeInfo> {
        list_volumes()
    }
}

pub fn volume_provider() -> WindowsVolumeProvider {
    WindowsVolumeProvider
}

/// No portable way to enumerate volumes here yet; the desktop app targets Windows first.
pub fn list_volumes() -> Vec<VolumeInfo> {
    Vec::new()
}

pub fn volume_for_path(_path: &Path) -> Option<VolumeInfo> {
    None
}

/// Portable stand-in with the same name as the Windows fast reader.
pub struct FastDirReader;

impl DirReader for FastDirReader {
    fn read_dir(&self, path: &Path) -> Result<Vec<DirEntryInfo>, ScanError> {
        StdDirReader.read_dir(path)
    }
}

/// Minimal trash for non-Windows development/CI: same-volume rename into a base folder.
/// Never copies or deletes; if the rename fails (e.g. different filesystem) the call fails
/// and the original stays untouched.
#[derive(Clone, Debug)]
pub struct FallbackTrash {
    base: PathBuf,
}

impl FallbackTrash {
    pub fn new(base: impl Into<PathBuf>) -> Self {
        Self { base: base.into() }
    }
}

impl Default for FallbackTrash {
    fn default() -> Self {
        Self::new(std::env::temp_dir().join("disktool-trash"))
    }
}

impl TrashSink for FallbackTrash {
    fn recycle(&self, path: &Path) -> Result<String, String> {
        static COUNTER: AtomicU64 = AtomicU64::new(0);
        let meta = fs::symlink_metadata(path)
            .map_err(|e| format!("tidak dapat diakses ({}): {e}", path.display()))?;
        if meta.file_type().is_symlink() {
            return Err("symlink tidak boleh dipindahkan ke trash".into());
        }
        fs::create_dir_all(&self.base)
            .map_err(|e| format!("gagal membuat folder trash {}: {e}", self.base.display()))?;
        let name = path
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_else(|| "item".into());
        for _ in 0..32 {
            let n = COUNTER.fetch_add(1, Ordering::Relaxed);
            let dest = self.base.join(format!(
                "{}-{}-{n}-{name}",
                std::process::id(),
                crate::unix_nanos()
            ));
            if fs::symlink_metadata(&dest).is_ok() {
                continue;
            }
            fs::rename(path, &dest)
                .map_err(|e| format!("gagal memindahkan ke trash (item tidak diubah): {e}"))?;
            return Ok(dest.to_string_lossy().into_owned());
        }
        Err("gagal membuat nama unik di folder trash".into())
    }

    fn restore(&self, trash_locator: &str, original_path: &Path) -> Result<(), String> {
        let src = Path::new(trash_locator);
        if fs::symlink_metadata(src).is_err() {
            return Err("item tidak ditemukan di trash (mungkin sudah dipulihkan)".into());
        }
        if fs::symlink_metadata(original_path).is_ok() {
            return Err(format!("tujuan sudah ada: {}", original_path.display()));
        }
        if let Some(parent) = original_path.parent() {
            fs::create_dir_all(parent).map_err(|e| format!("gagal membuat folder tujuan: {e}"))?;
        }
        fs::rename(src, original_path)
            .map_err(|e| format!("gagal memulihkan dari trash (item tetap di trash): {e}"))
    }
}

pub fn default_trash_sink() -> Box<dyn TrashSink> {
    Box::new(FallbackTrash::default())
}
