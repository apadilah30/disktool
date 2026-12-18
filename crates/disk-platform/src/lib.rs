//! OS-specific implementations behind the `disk-core` traits.
//!
//! Windows uses `FindFirstFileExW` with extended-length paths and large fetch hints, plus
//! Win32 volume enumeration. Other targets fall back to portable `std` implementations so
//! the workspace still builds and tests on Unix CI.

#[cfg(windows)]
mod windows;
#[cfg(windows)]
pub use windows::{
    default_trash_sink, list_volumes, volume_for_path, volume_provider, FastDirReader,
    WindowsRecycleBin, WindowsVolumeProvider,
};

#[cfg(not(windows))]
mod fallback;
#[cfg(not(windows))]
pub use fallback::{
    default_trash_sink, list_volumes, volume_for_path, volume_provider, FallbackTrash,
    FastDirReader, WindowsVolumeProvider,
};

pub use disk_core::VolumeProvider;

#[cfg(not(windows))]
fn unix_nanos() -> u128 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0)
}
