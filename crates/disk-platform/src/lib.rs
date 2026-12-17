//! OS-specific implementations behind the `disk-core` traits.
//!
//! Windows uses `FindFirstFileExW` with extended-length paths and large fetch hints, plus
//! Win32 volume enumeration. Other targets fall back to portable `std` implementations so
//! the workspace still builds and tests on Unix CI.

#[cfg(windows)]
mod windows;
#[cfg(windows)]
pub use windows::{
    list_volumes, volume_for_path, volume_provider, FastDirReader, WindowsVolumeProvider,
};

#[cfg(not(windows))]
mod fallback;
#[cfg(not(windows))]
pub use fallback::{
    list_volumes, volume_for_path, volume_provider, FastDirReader, WindowsVolumeProvider,
};

pub use disk_core::VolumeProvider;
