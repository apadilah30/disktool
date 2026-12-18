use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};

use disk_core::scan::{scan, ScanOptions, StdDirReader};
use disk_core::ScanResult;
use disk_report::{to_csv_string, to_json, ExportDocument, CSV_HEADER, SCHEMA_VERSION};

static COUNTER: AtomicU64 = AtomicU64::new(0);

struct TempDir(PathBuf);

impl TempDir {
    fn new(label: &str) -> Self {
        let n = COUNTER.fetch_add(1, Ordering::Relaxed);
        let path = std::env::temp_dir().join(format!(
            "disktool-report-{}-{}-{}",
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

fn empty_result(tmp: &Path) -> ScanResult {
    fs::create_dir_all(tmp).unwrap();
    let cancel = AtomicBool::new(false);
    scan(tmp, &StdDirReader, &ScanOptions::default(), &cancel, None)
}

fn fixture_result(tmp: &Path) -> ScanResult {
    fs::create_dir_all(tmp.join("docs")).unwrap();
    fs::write(tmp.join("docs").join("a,b report.txt"), vec![b'x'; 40]).unwrap();
    fs::write(tmp.join("big.bin"), vec![0u8; 300]).unwrap();
    fs::write(tmp.join("small.txt"), b"tiny").unwrap();
    let cancel = AtomicBool::new(false);
    scan(tmp, &StdDirReader, &ScanOptions::default(), &cancel, None)
}

#[test]
fn json_has_schema_version_and_roundtrips() {
    let tmp = TempDir::new("json");
    let result = fixture_result(&tmp.0);

    let json = to_json(&result).unwrap();
    let doc: ExportDocument = serde_json::from_str(&json).unwrap();

    assert_eq!(SCHEMA_VERSION, 1);
    assert_eq!(doc.schema_version, 1);
    assert_eq!(doc.scan.totals, result.totals);
    assert_eq!(doc.scan.entries.len(), result.entries.len());
    assert_eq!(doc.scan.subtree_size, result.subtree_size);
    assert_eq!(doc.scan.root_path, result.root_path);
}

#[test]
fn csv_has_header_and_is_sorted_by_subtree_size() {
    let tmp = TempDir::new("csv");
    let result = fixture_result(&tmp.0);
    let csv = to_csv_string(&result).unwrap();

    let mut reader = csv::Reader::from_reader(csv.as_bytes());
    let headers = reader.headers().unwrap().clone();
    assert_eq!(headers.iter().collect::<Vec<_>>(), CSV_HEADER.to_vec());

    let records: Vec<csv::StringRecord> = reader.records().map(|r| r.unwrap()).collect();
    assert_eq!(records.len(), result.entries.len());

    // Root first (holds every byte), then the biggest file, then docs.
    assert_eq!(records[0].get(1), Some("dir"));
    assert_eq!(records[0].get(3), Some("344"));
    assert!(records[1].get(0).unwrap().ends_with("big.bin"));
    assert_eq!(records[1].get(3), Some("300"));
    assert!(records[2].get(0).unwrap().ends_with("docs"));
    assert_eq!(records[2].get(3), Some("40"));

    let sizes: Vec<u64> = records
        .iter()
        .map(|r| r.get(3).unwrap().parse().unwrap())
        .collect();
    assert!(sizes.windows(2).all(|w| w[0] >= w[1]));

    // Commas inside the file name must survive CSV escaping (the field gets quoted).
    let quoted = records
        .iter()
        .find(|r| r.get(0).unwrap().ends_with("a,b report.txt"))
        .expect("row for comma-named file");
    let expected = format!("docs{}a,b report.txt", std::path::MAIN_SEPARATOR);
    assert!(quoted.get(0).unwrap().contains(&expected));
    assert_eq!(quoted.get(2), Some("40"));
    // Raw output must quote the field per RFC 4180 because it contains a comma.
    assert!(csv
        .lines()
        .any(|line| line.starts_with('"') && line.contains("a,b report.txt\"")));
}

#[test]
fn empty_tree_exports_without_crashing() {
    let tmp = TempDir::new("empty");
    let result = empty_result(&tmp.0);
    let json = to_json(&result).unwrap();
    assert!(json.contains("\"schema_version\": 1"));
    let csv = to_csv_string(&result).unwrap();
    assert_eq!(csv.lines().count(), 2, "header plus root row");
}
