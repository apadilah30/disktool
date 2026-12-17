use disk_core::{DirEntryInfo, DirReader, ScanError, StdDirReader, VolumeInfo, VolumeProvider};
use std::path::Path;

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
