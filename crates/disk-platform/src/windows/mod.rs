mod dir_reader;
mod recycle;
mod volume;
mod wide;

pub use dir_reader::FastDirReader;
pub use recycle::WindowsRecycleBin;
pub use volume::{list_volumes, volume_for_path, volume_provider, WindowsVolumeProvider};

/// The platform's trash backend: the real Recycle Bin on Windows.
pub fn default_trash_sink() -> Box<dyn disk_clean::TrashSink> {
    Box::new(WindowsRecycleBin)
}
