use std::path::Path;

use disk_core::{DriveType, VolumeInfo, VolumeProvider};
use windows_sys::Win32::Storage::FileSystem::{
    GetDiskFreeSpaceExW, GetDriveTypeW, GetLogicalDrives, GetVolumeInformationW,
};
use windows_sys::Win32::System::WindowsProgramming::{
    DRIVE_CDROM, DRIVE_FIXED, DRIVE_RAMDISK, DRIVE_REMOTE, DRIVE_REMOVABLE,
};

use super::wide::{from_wide, to_wide};

pub struct WindowsVolumeProvider;

impl VolumeProvider for WindowsVolumeProvider {
    fn list_volumes(&self) -> Vec<VolumeInfo> {
        list_volumes()
    }
}

pub fn volume_provider() -> WindowsVolumeProvider {
    WindowsVolumeProvider
}

/// Enumerates mounted drive letters (`A:\` .. `Z:\`). Unready volumes (empty card readers,
/// disconnected network drives) are still returned with `ready: false` so the UI can grey them.
pub fn list_volumes() -> Vec<VolumeInfo> {
    let mask = unsafe { GetLogicalDrives() };
    let mut out = Vec::new();
    for i in 0..26u32 {
        if mask & (1 << i) == 0 {
            continue;
        }
        let letter = (b'A' + i as u8) as char;
        out.push(query_volume(&format!("{letter}:\\")));
    }
    out
}

/// Longest-prefix match of `path` against the mounted volumes.
pub fn volume_for_path(path: &Path) -> Option<VolumeInfo> {
    let mut norm = path
        .display()
        .to_string()
        .replace('/', "\\")
        .to_ascii_uppercase();
    if !norm.ends_with('\\') {
        norm.push('\\');
    }
    list_volumes()
        .into_iter()
        .filter(|v| norm.starts_with(&v.mount_point.to_ascii_uppercase()))
        .max_by_key(|v| v.mount_point.len())
}

fn query_volume(mount_point: &str) -> VolumeInfo {
    let root = to_wide(mount_point);

    let drive_type = unsafe { GetDriveTypeW(root.as_ptr()) };
    let kind = match drive_type {
        DRIVE_FIXED => DriveType::Fixed,
        DRIVE_REMOVABLE => DriveType::Removable,
        DRIVE_REMOTE => DriveType::Network,
        DRIVE_CDROM => DriveType::CdRom,
        DRIVE_RAMDISK => DriveType::RamDisk,
        _ => DriveType::Unknown,
    };

    let mut label_buf = [0u16; 261];
    let mut fs_buf = [0u16; 261];
    let info_ok = unsafe {
        GetVolumeInformationW(
            root.as_ptr(),
            label_buf.as_mut_ptr(),
            label_buf.len() as u32,
            std::ptr::null_mut(),
            std::ptr::null_mut(),
            std::ptr::null_mut(),
            fs_buf.as_mut_ptr(),
            fs_buf.len() as u32,
        )
    } != 0;

    let mut free_available: u64 = 0;
    let mut total: u64 = 0;
    let mut total_free: u64 = 0;
    let space_ok = unsafe {
        GetDiskFreeSpaceExW(
            root.as_ptr(),
            &mut free_available,
            &mut total,
            &mut total_free,
        )
    } != 0;

    VolumeInfo {
        mount_point: mount_point.to_string(),
        label: if info_ok {
            from_wide(&label_buf)
        } else {
            String::new()
        },
        fs: if info_ok {
            from_wide(&fs_buf)
        } else {
            String::new()
        },
        drive_type: kind,
        total_bytes: if space_ok { total } else { 0 },
        free_bytes: if space_ok { free_available } else { 0 },
        ready: info_ok && space_ok,
    }
}
