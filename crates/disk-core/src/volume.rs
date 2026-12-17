use serde::{Deserialize, Serialize};

use crate::model::{DriveType, VolumeInfo};

/// Source of mounted volumes. Implemented per OS in `disk-platform`; tests can fake it.
pub trait VolumeProvider: Send + Sync {
    fn list_volumes(&self) -> Vec<VolumeInfo>;
}

impl<T: VolumeProvider + ?Sized> VolumeProvider for &T {
    fn list_volumes(&self) -> Vec<VolumeInfo> {
        (**self).list_volumes()
    }
}

/// A tiny deterministic provider for tests and doctests.
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct FakeVolumeProvider {
    pub volumes: Vec<VolumeInfo>,
}

impl VolumeProvider for FakeVolumeProvider {
    fn list_volumes(&self) -> Vec<VolumeInfo> {
        self.volumes.clone()
    }
}

impl FakeVolumeProvider {
    pub fn sample() -> Self {
        Self {
            volumes: vec![VolumeInfo {
                mount_point: "C:\\".into(),
                label: "OS".into(),
                fs: "NTFS".into(),
                drive_type: DriveType::Fixed,
                total_bytes: 512_000_000_000,
                free_bytes: 128_000_000_000,
                ready: true,
            }],
        }
    }
}
