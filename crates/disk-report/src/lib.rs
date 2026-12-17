//! Export scan results as JSON or CSV. The JSON envelope carries a `schema_version` so the
//! format can evolve without breaking consumers; CSV columns are fixed for schema v1.

use std::io::Write;

use disk_core::{EntryId, PathCache, ScanResult};
use serde::{Deserialize, Serialize};

pub const SCHEMA_VERSION: u32 = 1;

/// CSV column order for schema v1.
pub const CSV_HEADER: [&str; 7] = [
    "path",
    "kind",
    "logical_size",
    "subtree_size",
    "mtime_unix",
    "attrs",
    "flags",
];

/// Owned form of the JSON document, for consumers reading an export back.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct ExportDocument {
    pub schema_version: u32,
    pub scan: ScanResult,
}

#[derive(Serialize)]
struct ExportRef<'a> {
    schema_version: u32,
    scan: &'a ScanResult,
}

/// Pretty-printed JSON document. Borrows the scan result, so no clone of the entry arena.
pub fn to_json(result: &ScanResult) -> serde_json::Result<String> {
    serde_json::to_string_pretty(&ExportRef {
        schema_version: SCHEMA_VERSION,
        scan: result,
    })
}

pub fn write_json<W: Write>(result: &ScanResult, writer: W) -> serde_json::Result<()> {
    serde_json::to_writer_pretty(
        writer,
        &ExportRef {
            schema_version: SCHEMA_VERSION,
            scan: result,
        },
    )
}

/// Writes every entry (directories and files) sorted by aggregated size, largest first.
/// Paths are quoted per RFC 4180 by the `csv` crate.
pub fn to_csv<W: Write>(result: &ScanResult, writer: W) -> csv::Result<()> {
    let mut w = csv::Writer::from_writer(writer);
    w.write_record(CSV_HEADER)?;

    let mut order: Vec<EntryId> = (0..result.entries.len() as EntryId).collect();
    order.sort_unstable_by(|&a, &b| {
        result
            .subtree_size_of(b)
            .cmp(&result.subtree_size_of(a))
            .then_with(|| a.cmp(&b))
    });

    let mut cache = PathCache::new(4096);
    for id in order {
        let entry = result.entry(id);
        let path = cache.path_of(result, id);
        w.write_record([
            path.as_str(),
            entry.kind.as_str(),
            &entry.logical_size.to_string(),
            &result.subtree_size_of(id).to_string(),
            &entry.mtime_unix.to_string(),
            &entry.attrs.bits().to_string(),
            &entry.flags.bits().to_string(),
        ])?;
    }
    w.flush()?;
    Ok(())
}

pub fn to_csv_string(result: &ScanResult) -> csv::Result<String> {
    let mut buf = Vec::new();
    to_csv(result, &mut buf)?;
    String::from_utf8(buf).map_err(|e| csv::Error::from(std::io::Error::other(e)))
}
