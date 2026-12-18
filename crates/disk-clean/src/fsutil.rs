use std::path::{Path, PathBuf};

/// Absolute path with the Windows extended-length prefix so filesystem calls keep working
/// beyond `MAX_PATH` (matching the scanner and the Recycle Bin sink). Identity elsewhere.
#[cfg(windows)]
pub(crate) fn extended_path(path: &Path) -> PathBuf {
    match std::path::absolute(path) {
        Ok(abs) => {
            let s = abs.to_string_lossy();
            if s.starts_with(r"\\?\") || s.starts_with(r"\\.\") {
                abs
            } else if let Some(rest) = s.strip_prefix(r"\\") {
                PathBuf::from(format!(r"\\?\UNC\{rest}"))
            } else {
                PathBuf::from(format!(r"\\?\{s}"))
            }
        }
        Err(_) => path.to_path_buf(),
    }
}

#[cfg(not(windows))]
pub(crate) fn extended_path(path: &Path) -> PathBuf {
    path.to_path_buf()
}
