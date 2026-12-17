//! Core domain for disktool: arena-based scan model, parallel scan engine,
//! aggregation, and queries. This crate is OS-agnostic; platform code lives in
//! `disk-platform` behind the [`DirReader`] and [`VolumeProvider`] traits.

pub mod aggregate;
pub mod model;
pub mod query;
pub mod scan;
pub mod volume;

pub use aggregate::finalize;
pub use model::*;
pub use query::PathCache;
pub use scan::{scan, DirReader, Progress, ScanOptions, StdDirReader};
pub use volume::VolumeProvider;
