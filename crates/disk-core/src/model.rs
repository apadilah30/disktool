use serde::{Deserialize, Serialize};

/// Index into [`ScanResult::entries`]. Parents always have a smaller id than their children.
pub type EntryId = u32;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum EntryKind {
    File,
    Dir,
}

impl EntryKind {
    pub fn as_str(self) -> &'static str {
        match self {
            EntryKind::File => "file",
            EntryKind::Dir => "dir",
        }
    }
}

bitflags::bitflags! {
    /// Filesystem attributes that matter for display and safety rules.
    #[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
    pub struct EntryAttrs: u32 {
        const HIDDEN = 0x1;
        const SYSTEM = 0x2;
        const REPARSE = 0x4;
        const READONLY = 0x8;
    }

    /// Scan-time annotations.
    #[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
    pub struct EntryFlags: u32 {
        /// Entry shares its data with an earlier-seen hard link; not counted in totals.
        const HARD_LINK_DUP = 0x1;
        /// Cloud placeholder (OneDrive and friends). Never open these during cleanup.
        const RECALL_ON_ACCESS = 0x2;
        /// The directory could not be read; its children are missing.
        const ERROR = 0x4;
    }
}

/// One node in the scan tree. Paths are not stored; resolve them through the parent chain.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Entry {
    pub parent: Option<EntryId>,
    pub first_child: Option<EntryId>,
    pub next_sibling: Option<EntryId>,
    pub name: Box<str>,
    pub kind: EntryKind,
    pub logical_size: u64,
    pub allocated_size: u64,
    pub mtime_unix: i64,
    pub attrs: EntryAttrs,
    pub flags: EntryFlags,
}

/// What a [`DirReader`](crate::DirReader) returns for each child.
#[derive(Clone, Debug)]
pub struct DirEntryInfo {
    pub name: Box<str>,
    pub kind: EntryKind,
    pub logical_size: u64,
    pub allocated_size: u64,
    pub mtime_unix: i64,
    pub attrs: EntryAttrs,
    pub flags: EntryFlags,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct ScanError {
    pub path: String,
    pub message: String,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DriveType {
    Fixed,
    Removable,
    Network,
    CdRom,
    RamDisk,
    Unknown,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct VolumeInfo {
    /// Mount point, e.g. `C:\`.
    pub mount_point: String,
    pub label: String,
    pub fs: String,
    pub drive_type: DriveType,
    pub total_bytes: u64,
    pub free_bytes: u64,
    /// False when the volume has no media or cannot be queried (empty card reader, etc.).
    pub ready: bool,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Totals {
    pub files: u64,
    pub dirs: u64,
    pub bytes: u64,
    /// Number of directories that could not be read (also capped `errors` detail list).
    pub errors: u64,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct ScanResult {
    /// Always 0.
    pub root: EntryId,
    pub root_path: String,
    pub entries: Vec<Entry>,
    /// Aggregated logical size per entry: own size for files, sum of descendants for dirs.
    #[serde(default)]
    pub subtree_size: Vec<u64>,
    pub volume: Option<VolumeInfo>,
    pub totals: Totals,
    /// Detailed errors, capped by `ScanOptions::max_errors`.
    pub errors: Vec<ScanError>,
    pub duration_ms: u64,
    pub cancelled: bool,
}
