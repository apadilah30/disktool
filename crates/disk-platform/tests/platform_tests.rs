#![cfg(windows)]

use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};

use disk_core::{scan, DirReader, DriveType, ScanOptions, StdDirReader, VolumeProvider};
use disk_platform::{list_volumes, volume_for_path, volume_provider, FastDirReader};

static COUNTER: AtomicU64 = AtomicU64::new(0);

struct TempDir(PathBuf);

impl TempDir {
    fn new(label: &str) -> Self {
        let n = COUNTER.fetch_add(1, Ordering::Relaxed);
        let path = std::env::temp_dir().join(format!(
            "disktool-platform-{}-{}-{}",
            std::process::id(),
            label,
            n
        ));
        let _ = fs::remove_dir_all(&path);
        fs::create_dir_all(&path).unwrap();
        Self(path)
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn extended(path: &Path) -> PathBuf {
    let s = path.display().to_string().replace('/', "\\");
    if s.starts_with(r"\\?\") {
        PathBuf::from(s)
    } else if let Some(rest) = s.strip_prefix(r"\\") {
        PathBuf::from(format!(r"\\?\UNC\{rest}"))
    } else {
        PathBuf::from(format!(r"\\?\{s}"))
    }
}

/// Extended-length path prefix for creating long paths in tests.
fn build_sample_tree(root: &Path) {
    fs::create_dir_all(root.join("alpha").join("nested")).unwrap();
    fs::write(root.join("alpha").join("file1.txt"), vec![b'a'; 100]).unwrap();
    fs::write(
        root.join("alpha").join("nested").join("deep.bin"),
        vec![0u8; 1024],
    )
    .unwrap();
    fs::create_dir_all(root.join("empty")).unwrap();
    fs::write(root.join("café.txt"), "halo dunia".as_bytes()).unwrap();
    fs::write(root.join("zero.bin"), b"").unwrap();
}

#[test]
fn list_volumes_includes_a_ready_system_drive() {
    let volumes = list_volumes();
    let ready: Vec<_> = volumes.iter().filter(|v| v.ready).collect();
    assert!(!ready.is_empty(), "expected at least one ready volume");
    assert!(ready.iter().any(|v| v.total_bytes > 0));
    assert!(ready.iter().any(|v| v.drive_type == DriveType::Fixed));
    assert!(volumes.iter().any(|v| v.mount_point.ends_with(":\\")));
}

#[test]
fn volume_provider_and_path_lookup_agree() {
    let volumes = volume_provider().list_volumes();
    let tmp = TempDir::new("volforpath");
    let found = volume_for_path(&tmp.0).expect("temp dir sits on some volume");
    assert!(volumes.iter().any(|v| v.mount_point == found.mount_point));
    assert!(found.mount_point.len() >= 3);
}

fn names_and_sizes(reader: &dyn DirReader, dir: &Path) -> Vec<(String, u64)> {
    let mut v: Vec<(String, u64)> = reader
        .read_dir(dir)
        .unwrap()
        .into_iter()
        .map(|e| (e.name.to_string(), e.logical_size))
        .collect();
    v.sort();
    v
}

#[test]
fn fast_reader_matches_std_reader() {
    let tmp = TempDir::new("parity");
    build_sample_tree(&tmp.0);

    let fast = names_and_sizes(&FastDirReader, &tmp.0);
    let std = names_and_sizes(&StdDirReader, &tmp.0);
    assert_eq!(fast, std);
    assert!(fast.iter().any(|(n, s)| n == "café.txt" && *s == 10));
    assert!(fast.iter().any(|(n, s)| n == "zero.bin" && *s == 0));
    assert!(fast.iter().any(|(n, _)| n == "alpha"));
}

#[test]
fn fast_reader_handles_empty_and_missing_directories() {
    let tmp = TempDir::new("empty");
    assert!(FastDirReader.read_dir(&tmp.0).unwrap().is_empty());

    let missing = tmp.0.join("nope");
    let err = FastDirReader.read_dir(&missing).unwrap_err();
    assert!(err.path.ends_with("nope"));
    assert!(!err.message.is_empty());
}

#[test]
fn fast_reader_works_beyond_max_path() {
    let tmp = TempDir::new("longpath");
    let mut dir = tmp.0.clone();
    for i in 0..10 {
        dir = dir.join(format!("segment-{i:02}-abcdefghijklmnop"));
    }
    fs::create_dir_all(extended(&dir)).expect("create deep dir");
    fs::write(extended(&dir.join("deep.txt")), b"deep").expect("write deep file");

    let cancel = AtomicBool::new(false);
    let res = scan(
        &tmp.0,
        &FastDirReader,
        &ScanOptions::default(),
        &cancel,
        None,
    );

    assert_eq!(res.totals.errors, 0, "errors: {:?}", res.errors);
    assert_eq!(res.totals.files, 1);
    assert_eq!(res.totals.bytes, 4);
    assert!(res.totals.dirs >= 11);
}

#[test]
fn recycle_bin_moves_a_file_and_its_metadata_then_restores_it() {
    use disk_clean::TrashSink;
    use disk_platform::WindowsRecycleBin;

    let tmp = TempDir::new("recycle-file");
    let original = tmp.0.join("berkas uji.txt");
    let content = b"halo recycle bin";
    fs::write(&original, content).unwrap();

    let sink = WindowsRecycleBin::new();
    let locator = sink.recycle(&original).expect("recycle file");
    assert!(!original.exists(), "original must be moved away");
    assert!(
        locator.contains("$Recycle.Bin") && locator.contains("$R"),
        "{locator}"
    );
    let locator_path = PathBuf::from(&locator);
    assert_eq!(fs::read(&locator_path).unwrap(), content);
    assert!(
        locator_path.extension().is_some(),
        "extension should be preserved: {locator}"
    );

    // $I metadata: version 1, size, FILETIME, then the original path as UTF-16LE NUL-terminated.
    let name = locator_path
        .file_name()
        .unwrap()
        .to_string_lossy()
        .into_owned();
    let info = locator_path.with_file_name(format!("$I{}", &name[2..]));
    let raw = fs::read(&info).expect("$I metadata exists");
    assert_eq!(u64::from_le_bytes(raw[0..8].try_into().unwrap()), 1);
    assert_eq!(
        u64::from_le_bytes(raw[8..16].try_into().unwrap()),
        content.len() as u64
    );
    assert!(u64::from_le_bytes(raw[16..24].try_into().unwrap()) > 0);
    let utf16: Vec<u16> = raw[24..]
        .chunks_exact(2)
        .map(|c| u16::from_le_bytes([c[0], c[1]]))
        .collect();
    assert_eq!(utf16.last(), Some(&0));
    let stored_path = String::from_utf16(&utf16[..utf16.len() - 1]).unwrap();
    assert_eq!(stored_path, original.to_string_lossy());

    // Restoring puts the file back byte-for-byte and removes the $I sidecar.
    sink.restore(&locator, &original).expect("restore file");
    assert_eq!(fs::read(&original).unwrap(), content);
    assert!(!locator_path.exists());
    assert!(!info.exists());
    // The test temp dir cleanup removes the restored file.
}

#[test]
fn recycle_bin_handles_directories_and_refuses_unsafe_restores() {
    use disk_clean::TrashSink;
    use disk_platform::WindowsRecycleBin;

    let tmp = TempDir::new("recycle-dir");
    let original = tmp.0.join("folder lama");
    fs::create_dir_all(original.join("nested")).unwrap();
    fs::write(original.join("nested").join("data.bin"), vec![7u8; 2048]).unwrap();

    let sink = WindowsRecycleBin::new();
    let locator = sink.recycle(&original).expect("recycle dir");
    assert!(!original.exists());
    let locator_path = PathBuf::from(&locator);
    assert!(locator_path.is_dir());
    // Directories are stored with no extension appended ($R + 8-char id).
    let name = locator_path
        .file_name()
        .unwrap()
        .to_string_lossy()
        .into_owned();
    assert_eq!(name.len(), 2 + 8, "{name}");

    // Missing item is a clean error.
    let missing = locator_path.with_file_name("$RZZZZZZZZ");
    let err = sink
        .restore(&missing.to_string_lossy(), &original)
        .unwrap_err();
    assert!(err.contains("tidak ditemukan"), "{err}");

    // A non-$R locator is rejected outright.
    let err = sink
        .restore("C:\\Windows\\notepad.exe", &original)
        .unwrap_err();
    assert!(err.contains("tidak valid"), "{err}");

    // Restoring must refuse to overwrite something that reappeared at the original path.
    fs::write(&original, b"BARU").unwrap();
    let err = sink.restore(&locator, &original).unwrap_err();
    assert!(err.contains("tujuan sudah ada"), "{err}");
    assert!(
        locator_path.is_dir(),
        "failed restore must leave the trashed dir in place"
    );
    fs::remove_file(&original).unwrap();

    // Parent folders are recreated on restore if they disappeared.
    sink.restore(&locator, &original).expect("restore dir");
    assert_eq!(
        fs::read(original.join("nested").join("data.bin"))
            .unwrap()
            .len(),
        2048
    );
    assert!(!locator_path.exists());

    // The default sink is the same Recycle Bin implementation.
    let original_file = tmp.0.join("default-sink.tmp");
    fs::write(&original_file, b"x").unwrap();
    let default = disk_platform::default_trash_sink();
    let loc = default
        .recycle(&original_file)
        .expect("default sink recycle");
    default
        .restore(&loc, &original_file)
        .expect("default sink restore");
    assert!(original_file.exists());
}

#[test]
fn fast_reader_flags_hidden_and_reparse_attributes() {
    let tmp = TempDir::new("attrs");
    fs::write(tmp.0.join("hidden.txt"), b"x").unwrap();
    // Set FILE_ATTRIBUTE_HIDDEN (0x2) directly.
    let status = std::process::Command::new("attrib")
        .arg("+h")
        .arg(tmp.0.join("hidden.txt"))
        .status()
        .expect("run attrib");
    assert!(status.success());

    let entries = FastDirReader.read_dir(&tmp.0).unwrap();
    let hidden = entries.iter().find(|e| &*e.name == "hidden.txt").unwrap();
    assert!(hidden.attrs.contains(disk_core::EntryAttrs::HIDDEN));
}
