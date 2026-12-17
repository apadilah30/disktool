use std::ffi::c_void;
use std::os::windows::ffi::OsStrExt;
use std::path::Path;
use std::ptr::null;

use disk_core::{DirEntryInfo, DirReader, EntryAttrs, EntryFlags, EntryKind, ScanError};
use windows_sys::Win32::Foundation::{ERROR_FILE_NOT_FOUND, FILETIME, INVALID_HANDLE_VALUE};
use windows_sys::Win32::Storage::FileSystem::{
    FindClose, FindExInfoBasic, FindExSearchNameMatch, FindFirstFileExW, FindNextFileW,
    FILE_ATTRIBUTE_DIRECTORY, FILE_ATTRIBUTE_HIDDEN, FILE_ATTRIBUTE_OFFLINE,
    FILE_ATTRIBUTE_READONLY, FILE_ATTRIBUTE_RECALL_ON_DATA_ACCESS, FILE_ATTRIBUTE_RECALL_ON_OPEN,
    FILE_ATTRIBUTE_REPARSE_POINT, FILE_ATTRIBUTE_SYSTEM, FIND_FIRST_EX_LARGE_FETCH,
    WIN32_FIND_DATAW,
};

use super::wide::from_wide;

/// Windows directory reader built on `FindFirstFileExW` with an extended-length path prefix
/// (`\\?\`) and `FIND_FIRST_EX_LARGE_FETCH`. Returns everything in one syscall loop and never
/// opens child files, so cloud placeholders are never hydrated and contents are never read.
pub struct FastDirReader;

impl DirReader for FastDirReader {
    fn read_dir(&self, path: &Path) -> Result<Vec<DirEntryInfo>, ScanError> {
        read_dir_fast(path)
    }
}

fn read_dir_fast(path: &Path) -> Result<Vec<DirEntryInfo>, ScanError> {
    let pattern = search_pattern(path);
    let mut data: WIN32_FIND_DATAW = unsafe { std::mem::zeroed() };

    let handle = unsafe {
        FindFirstFileExW(
            pattern.as_ptr(),
            FindExInfoBasic,
            &mut data as *mut WIN32_FIND_DATAW as *mut c_void,
            FindExSearchNameMatch,
            null(),
            FIND_FIRST_EX_LARGE_FETCH,
        )
    };

    if handle == INVALID_HANDLE_VALUE {
        let err = std::io::Error::last_os_error();
        if err.raw_os_error() == Some(ERROR_FILE_NOT_FOUND as i32) {
            return Ok(Vec::new()); // empty directory
        }
        return Err(ScanError {
            path: path.display().to_string(),
            message: err.to_string(),
        });
    }

    let mut out = Vec::new();
    loop {
        push_entry(&data, &mut out);
        let more = unsafe { FindNextFileW(handle, &mut data) };
        if more == 0 {
            break;
        }
    }
    unsafe { FindClose(handle) };
    Ok(out)
}

fn push_entry(data: &WIN32_FIND_DATAW, out: &mut Vec<DirEntryInfo>) {
    let name = from_wide(&data.cFileName);
    if name.is_empty() || name == "." || name == ".." {
        return;
    }

    let raw = data.dwFileAttributes;
    let is_dir = raw & FILE_ATTRIBUTE_DIRECTORY != 0;

    let mut attrs = EntryAttrs::empty();
    if raw & FILE_ATTRIBUTE_READONLY != 0 {
        attrs |= EntryAttrs::READONLY;
    }
    if raw & FILE_ATTRIBUTE_HIDDEN != 0 {
        attrs |= EntryAttrs::HIDDEN;
    }
    if raw & FILE_ATTRIBUTE_SYSTEM != 0 {
        attrs |= EntryAttrs::SYSTEM;
    }
    if raw & FILE_ATTRIBUTE_REPARSE_POINT != 0 {
        attrs |= EntryAttrs::REPARSE;
    }

    let mut flags = EntryFlags::empty();
    if raw & FILE_ATTRIBUTE_RECALL_ON_DATA_ACCESS != 0
        || raw & FILE_ATTRIBUTE_RECALL_ON_OPEN != 0
        || raw & FILE_ATTRIBUTE_OFFLINE != 0
    {
        flags |= EntryFlags::RECALL_ON_ACCESS;
    }

    let size = ((data.nFileSizeHigh as u64) << 32) | data.nFileSizeLow as u64;
    let logical_size = if is_dir { 0 } else { size };

    out.push(DirEntryInfo {
        name: name.into(),
        kind: if is_dir {
            EntryKind::Dir
        } else {
            EntryKind::File
        },
        logical_size,
        // Allocated size needs GetCompressedFileSizeW per file; scheduled for phase 1b.
        allocated_size: logical_size,
        mtime_unix: filetime_to_unix(&data.ftLastWriteTime),
        attrs,
        flags,
    });
}

fn filetime_to_unix(ft: &FILETIME) -> i64 {
    let ticks = ((ft.dwHighDateTime as u64) << 32) | ft.dwLowDateTime as u64;
    (ticks / 10_000_000) as i64 - 11_644_473_600
}

/// Builds the NUL-terminated search pattern (`<dir>\*`) for `FindFirstFileExW`.
///
/// Absolute paths are rewritten to extended-length form so paths over `MAX_PATH` work:
/// `C:\dir` becomes `\\?\C:\dir\*`, and `\\server\share` becomes `\\?\UNC\server\share\*`.
fn search_pattern(path: &Path) -> Vec<u16> {
    let raw: Vec<u16> = path
        .as_os_str()
        .encode_wide()
        .map(|c| if c == b'/' as u16 { b'\\' as u16 } else { c })
        .collect();

    let mut out: Vec<u16> = Vec::with_capacity(raw.len() + 10);
    if path.is_absolute() {
        if raw.starts_with(&[b'\\' as u16, b'\\' as u16]) {
            out.extend("\\\\?\\UNC\\".encode_utf16());
            out.extend_from_slice(&raw[2..]);
        } else {
            out.extend("\\\\?\\".encode_utf16());
            out.extend_from_slice(&raw);
        }
    } else {
        out.extend_from_slice(&raw);
    }

    if !matches!(out.last(), Some(&c) if c == b'\\' as u16) {
        out.push(b'\\' as u16);
    }
    out.push(b'*' as u16);
    out.push(0);
    out
}

#[cfg(test)]
mod tests {
    use super::search_pattern;
    use std::path::Path;

    #[test]
    fn search_pattern_rewrites_absolute_paths_to_extended_form() {
        let wide = search_pattern(Path::new(r"C:\Users"));
        let s = String::from_utf16(&wide[..wide.len() - 1]).unwrap();
        assert_eq!(s, r"\\?\C:\Users\*");

        let wide = search_pattern(Path::new(r"C:\"));
        let s = String::from_utf16(&wide[..wide.len() - 1]).unwrap();
        assert_eq!(s, r"\\?\C:\*");

        let wide = search_pattern(Path::new(r"\\server\share\dir"));
        let s = String::from_utf16(&wide[..wide.len() - 1]).unwrap();
        assert_eq!(s, r"\\?\UNC\server\share\dir\*");

        let wide = search_pattern(Path::new(r"C:/Users/"));
        let s = String::from_utf16(&wide[..wide.len() - 1]).unwrap();
        assert_eq!(s, r"\\?\C:\Users\*");
    }
}
