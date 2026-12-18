//! Safe Recycle Bin integration done directly against the per-user Recycle Bin folder.
//!
//! Why not `SHFileOperationW` / `IFileOperation`? Those may fall back to a permanent delete on
//! volumes with the Recycle Bin disabled, and they give no reliable way to learn the `$R`
//! locator for an individual item. Here a recycle is a same-volume rename into
//! `<drive>:\$Recycle.Bin\<SID>\$R<id>[.ext]` plus a standard `$I<id>[.ext]` metadata file
//! (version, original size, deletion FILETIME, UTF-16LE original path) so Explorer shows the
//! item and can restore it too. If the rename fails, nothing was deleted. Restore is the
//! reverse rename and refuses to overwrite an existing destination.

use std::fs;
use std::os::windows::fs::MetadataExt;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::OnceLock;
use std::time::{SystemTime, UNIX_EPOCH};

use disk_clean::TrashSink;
use windows_sys::Win32::Foundation::{CloseHandle, LocalFree};
use windows_sys::Win32::Security::Authorization::ConvertSidToStringSidW;
use windows_sys::Win32::Security::{GetTokenInformation, TokenUser, TOKEN_QUERY, TOKEN_USER};
use windows_sys::Win32::Storage::FileSystem::{
    MoveFileExW, FILE_ATTRIBUTE_REPARSE_POINT, MOVEFILE_WRITE_THROUGH,
};
use windows_sys::Win32::System::Threading::{GetCurrentProcess, OpenProcessToken};

use super::wide::to_wide;

/// Windows Recycle Bin sink. Zero-sized and cheap to share across threads.
#[derive(Clone, Copy, Debug, Default)]
pub struct WindowsRecycleBin;

impl WindowsRecycleBin {
    pub fn new() -> Self {
        Self
    }
}

/// Absolute path with a `\\?\` (or `\\?\UNC\`) prefix so moves and metadata work past MAX_PATH.
fn extended(path: &Path) -> PathBuf {
    let abs = std::path::absolute(path).unwrap_or_else(|_| path.to_path_buf());
    let s = abs.to_string_lossy();
    if s.starts_with(r"\\?\") || s.starts_with(r"\\.\") {
        abs
    } else if let Some(rest) = s.strip_prefix(r"\\") {
        PathBuf::from(format!(r"\\?\UNC\{rest}"))
    } else {
        PathBuf::from(format!(r"\\?\{s}"))
    }
}

/// Removes our `\\?\` prefix (and turns `\\?\UNC\` back into `\\`) for paths stored in `$I`
/// metadata and journal entries.
fn strip_extended(path: &str) -> String {
    if let Some(rest) = path.strip_prefix(r"\\?\UNC\") {
        format!(r"\\{rest}")
    } else if let Some(rest) = path.strip_prefix(r"\\?\") {
        rest.to_string()
    } else {
        path.to_string()
    }
}

/// Validates that a DOS path lives on a local drive letter and returns that letter uppercase.
fn parse_drive(dos_path: &str) -> Result<char, String> {
    let bytes = dos_path.as_bytes();
    if bytes.len() >= 3
        && bytes[0].is_ascii_alphabetic()
        && bytes[1] == b':'
        && (bytes[2] == b'\\' || bytes[2] == b'/')
    {
        Ok(bytes[0].to_ascii_uppercase() as char)
    } else {
        Err(format!(
            "Recycle Bin hanya didukung di drive lokal (mis. C:\\...), bukan '{dos_path}'"
        ))
    }
}

/// SID string (`S-1-5-21-...`) of the user running this process, cached after first success.
fn current_user_sid() -> Result<String, String> {
    static SID: OnceLock<String> = OnceLock::new();
    if let Some(sid) = SID.get() {
        return Ok(sid.clone());
    }
    let sid = query_user_sid()?;
    let _ = SID.set(sid.clone());
    Ok(sid)
}

fn query_user_sid() -> Result<String, String> {
    unsafe {
        let mut token = std::ptr::null_mut();
        if OpenProcessToken(GetCurrentProcess(), TOKEN_QUERY, &mut token) == 0 {
            return Err(format!(
                "OpenProcessToken gagal: {}",
                std::io::Error::last_os_error()
            ));
        }

        let mut needed = 0u32;
        GetTokenInformation(token, TokenUser, std::ptr::null_mut(), 0, &mut needed);
        if needed == 0 {
            CloseHandle(token);
            return Err(format!(
                "GetTokenInformation (ukuran) gagal: {}",
                std::io::Error::last_os_error()
            ));
        }
        // u64 words keep the buffer 8-byte aligned for TOKEN_USER.
        let mut buffer = vec![0u64; (needed as usize).div_ceil(8)];
        let ok = GetTokenInformation(
            token,
            TokenUser,
            buffer.as_mut_ptr().cast(),
            needed,
            &mut needed,
        );
        CloseHandle(token);
        if ok == 0 {
            return Err(format!(
                "GetTokenInformation gagal: {}",
                std::io::Error::last_os_error()
            ));
        }

        let user = &*(buffer.as_ptr() as *const TOKEN_USER);
        let mut raw: *mut u16 = std::ptr::null_mut();
        if ConvertSidToStringSidW(user.User.Sid, &mut raw) == 0 || raw.is_null() {
            return Err(format!(
                "ConvertSidToStringSidW gagal: {}",
                std::io::Error::last_os_error()
            ));
        }
        let mut len = 0usize;
        while *raw.add(len) != 0 {
            len += 1;
        }
        let sid = String::from_utf16_lossy(std::slice::from_raw_parts(raw, len));
        LocalFree(raw as _);
        Ok(sid)
    }
}

fn random_suffix() -> String {
    static COUNTER: AtomicU64 = AtomicU64::new(0);
    let n = COUNTER.fetch_add(1, Ordering::Relaxed);
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_nanos() as u64)
        .unwrap_or(0);
    let mut x =
        nanos ^ (u64::from(std::process::id()) << 32) ^ n.wrapping_mul(0x9E37_79B9_7F4A_7C15);
    x = (x ^ (x >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
    x = (x ^ (x >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
    x ^= x >> 31;
    const ALPHABET: &[u8; 36] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZ0123456789";
    let mut out = String::with_capacity(8);
    for _ in 0..8 {
        out.push(ALPHABET[(x % 36) as usize] as char);
        x /= 36;
    }
    out
}

/// Original extension to carry into `$R<id>.<ext>` / `$I<id>.<ext>`, when it is short and plain.
fn recycle_extension(file_name: &str) -> Option<String> {
    let (_, ext) = file_name.rsplit_once('.')?;
    if ext.is_empty() || ext.len() > 16 || !ext.chars().all(|c| c.is_ascii_alphanumeric()) {
        return None;
    }
    Some(ext.to_string())
}

fn now_filetime() -> u64 {
    let since_epoch = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default();
    // 100-nanosecond intervals since 1601-01-01.
    (since_epoch.as_secs() + 11_644_473_600) * 10_000_000
        + u64::from(since_epoch.subsec_nanos() / 100)
}

fn write_info_file(
    info_path: &Path,
    original_dos: &str,
    meta: &fs::Metadata,
    is_dir: bool,
) -> std::io::Result<()> {
    let size: u64 = if is_dir { 0 } else { meta.len() };
    let mut bytes = Vec::with_capacity(24 + original_dos.len() * 2 + 2);
    bytes.extend_from_slice(&1u64.to_le_bytes()); // $I version 1 (Vista+)
    bytes.extend_from_slice(&size.to_le_bytes());
    bytes.extend_from_slice(&now_filetime().to_le_bytes());
    for unit in original_dos.encode_utf16() {
        bytes.extend_from_slice(&unit.to_le_bytes());
    }
    bytes.extend_from_slice(&0u16.to_le_bytes());
    fs::write(info_path, bytes)
}

fn move_existing_to_new(src: &Path, dst: &Path) -> std::io::Result<()> {
    let src_w = to_wide(&src.to_string_lossy());
    let dst_w = to_wide(&dst.to_string_lossy());
    let ok = unsafe { MoveFileExW(src_w.as_ptr(), dst_w.as_ptr(), MOVEFILE_WRITE_THROUGH) };
    if ok == 0 {
        Err(std::io::Error::last_os_error())
    } else {
        Ok(())
    }
}

impl TrashSink for WindowsRecycleBin {
    fn recycle(&self, path: &Path) -> Result<String, String> {
        let abs = std::path::absolute(path)
            .map_err(|e| format!("tidak bisa menentukan path absolut {}: {e}", path.display()))?;
        let dos = strip_extended(&abs.to_string_lossy());
        let drive = parse_drive(&dos)?;

        let meta = fs::symlink_metadata(extended(&abs))
            .map_err(|e| format!("tidak dapat diakses ({dos}): {e}"))?;
        if meta.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT != 0 {
            return Err("reparse point / symlink tidak boleh dipindahkan ke Recycle Bin".into());
        }
        let is_dir = meta.is_dir();

        let sid = current_user_sid()?;
        let bin_dir = format!("{drive}:\\$Recycle.Bin\\{sid}");
        fs::create_dir_all(extended(Path::new(&bin_dir)))
            .map_err(|e| format!("tidak bisa menyiapkan folder Recycle Bin {bin_dir}: {e}"))?;

        let file_name = abs
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_default();
        let ext = if is_dir {
            None
        } else {
            recycle_extension(&file_name)
        };

        let ext_suffix = match &ext {
            Some(ext) => format!(".{ext}"),
            None => String::new(),
        };

        let mut chosen: Option<(String, String)> = None;
        for _ in 0..32 {
            let tail = format!("{}{ext_suffix}", random_suffix());
            let r_path = format!("{bin_dir}\\$R{tail}");
            let i_path = format!("{bin_dir}\\$I{tail}");
            let r_taken = fs::symlink_metadata(extended(Path::new(&r_path))).is_ok();
            let i_taken = fs::symlink_metadata(extended(Path::new(&i_path))).is_ok();
            if !r_taken && !i_taken {
                chosen = Some((r_path, i_path));
                break;
            }
        }
        let (recycle_bin_path, info_path) =
            chosen.ok_or_else(|| "gagal membuat nama unik di Recycle Bin".to_string())?;

        let src_ext = extended(&abs);
        let dst_ext = extended(Path::new(&recycle_bin_path));
        move_existing_to_new(&src_ext, &dst_ext)
            .map_err(|e| format!("gagal memindahkan ke Recycle Bin (item tidak diubah): {e}"))?;

        // From here on the item sits at `$R...`; if the metadata write fails, move it straight back.
        if let Err(write_err) =
            write_info_file(&extended(Path::new(&info_path)), &dos, &meta, is_dir)
        {
            let rollback = move_existing_to_new(&dst_ext, &src_ext);
            let _ = fs::remove_file(extended(Path::new(&info_path)));
            return Err(match rollback {
                Ok(()) => format!(
                    "gagal menulis metadata Recycle Bin ({write_err}); item dikembalikan ke lokasi semula"
                ),
                Err(rollback_err) => format!(
                    "gagal menulis metadata Recycle Bin ({write_err}) dan rollback gagal ({rollback_err}); \
                     item berada di {recycle_bin_path}"
                ),
            });
        }

        Ok(recycle_bin_path)
    }

    fn restore(&self, trash_locator: &str, original_path: &Path) -> Result<(), String> {
        let r_path = Path::new(trash_locator);
        let Some(name) = r_path.file_name().and_then(|n| n.to_str()) else {
            return Err("locator Recycle Bin tidak valid".into());
        };
        let Some(tail) = name.strip_prefix("$R") else {
            return Err("locator Recycle Bin tidak valid (bukan berkas $R...)".into());
        };
        let Some(parent) = r_path.parent() else {
            return Err("locator Recycle Bin tidak punya folder induk".into());
        };
        let i_path = parent.join(format!("$I{tail}"));

        let r_ext = extended(r_path);
        let meta = fs::symlink_metadata(&r_ext).map_err(|_| {
            "item tidak ditemukan di Recycle Bin (mungkin sudah dipulihkan atau dihapus)"
                .to_string()
        })?;
        if meta.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT != 0 {
            return Err("reparse point / symlink ditolak saat pemulihan".into());
        }

        let original_abs = std::path::absolute(original_path)
            .map_err(|e| format!("tidak bisa menentukan path tujuan: {e}"))?;
        let original_dos = strip_extended(&original_abs.to_string_lossy());
        parse_drive(&original_dos)?;
        let original_ext = extended(Path::new(&original_dos));
        if fs::symlink_metadata(&original_ext).is_ok() {
            return Err(format!("tujuan sudah ada: {original_dos}"));
        }
        if let Some(folder) = Path::new(&original_dos).parent() {
            if !folder.as_os_str().is_empty() {
                fs::create_dir_all(extended(folder)).map_err(|e| {
                    format!("gagal membuat folder tujuan {}: {e}", folder.display())
                })?;
            }
        }

        move_existing_to_new(&r_ext, &original_ext).map_err(|e| {
            format!("gagal memulihkan dari Recycle Bin (item tetap di Recycle Bin): {e}")
        })?;
        // The $I metadata file is no longer needed. Failing to remove it must not turn a
        // successful restore into an error, so this is best-effort.
        let _ = fs::remove_file(extended(&i_path));
        Ok(())
    }
}
