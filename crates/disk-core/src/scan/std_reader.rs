use std::fs;
use std::path::Path;
use std::time::UNIX_EPOCH;

use crate::model::*;
use crate::scan::DirReader;

/// Portable reader built on `std::fs`. Used on non-Windows targets, in tests, and as the
/// baseline in benchmarks.
pub struct StdDirReader;

impl DirReader for StdDirReader {
    fn read_dir(&self, path: &Path) -> Result<Vec<DirEntryInfo>, ScanError> {
        let io_err = |e: std::io::Error| ScanError {
            path: path.display().to_string(),
            message: e.to_string(),
        };

        let rd = fs::read_dir(path).map_err(io_err)?;
        let mut out = Vec::new();
        for item in rd {
            let entry = item.map_err(io_err)?;
            let md = entry.metadata().map_err(io_err)?;
            let ft = md.file_type();
            let is_symlink = ft_is_symlink(&ft);
            let (attrs, flags) = map_attrs(&md, is_symlink);

            // A symlink to a folder is still reported as a directory (like Win32 does for
            // directory reparse points) but never descended into, and its own size is 0.
            let points_to_dir = is_symlink
                && fs::metadata(entry.path())
                    .map(|target| target.is_dir())
                    .unwrap_or(false);
            let kind = if (ft.is_dir() && !is_symlink) || points_to_dir {
                EntryKind::Dir
            } else {
                EntryKind::File
            };
            let logical_size = if kind == EntryKind::File && !is_symlink {
                md.len()
            } else {
                0
            };

            out.push(DirEntryInfo {
                name: entry.file_name().to_string_lossy().into_owned().into(),
                kind,
                logical_size,
                // Allocated size needs a per-file syscall (GetCompressedFileSizeW); phase 1b.
                allocated_size: logical_size,
                mtime_unix: mtime_unix(&md),
                attrs,
                flags,
            });
        }
        Ok(out)
    }
}

fn ft_is_symlink(ft: &fs::FileType) -> bool {
    ft.is_symlink()
}

#[cfg(windows)]
fn map_attrs(md: &fs::Metadata, is_symlink: bool) -> (EntryAttrs, EntryFlags) {
    use std::os::windows::fs::MetadataExt;

    let raw = md.file_attributes();
    let mut attrs = EntryAttrs::empty();
    if raw & 0x1 != 0 {
        attrs |= EntryAttrs::READONLY;
    }
    if raw & 0x2 != 0 {
        attrs |= EntryAttrs::HIDDEN;
    }
    if raw & 0x4 != 0 {
        attrs |= EntryAttrs::SYSTEM;
    }
    if raw & 0x400 != 0 || is_symlink {
        attrs |= EntryAttrs::REPARSE;
    }

    let mut flags = EntryFlags::empty();
    // RECALL_ON_DATA_ACCESS | RECALL_ON_OPEN | OFFLINE: cloud placeholders.
    if raw & 0x40_0000 != 0 || raw & 0x4_0000 != 0 || raw & 0x1000 != 0 {
        flags |= EntryFlags::RECALL_ON_ACCESS;
    }
    (attrs, flags)
}

#[cfg(not(windows))]
fn map_attrs(_md: &fs::Metadata, is_symlink: bool) -> (EntryAttrs, EntryFlags) {
    let attrs = if is_symlink {
        EntryAttrs::REPARSE
    } else {
        EntryAttrs::empty()
    };
    (attrs, EntryFlags::empty())
}

fn mtime_unix(md: &fs::Metadata) -> i64 {
    match md.modified() {
        Ok(t) => match t.duration_since(UNIX_EPOCH) {
            Ok(d) => d.as_secs() as i64,
            Err(e) => -(e.duration().as_secs() as i64),
        },
        Err(_) => 0,
    }
}
