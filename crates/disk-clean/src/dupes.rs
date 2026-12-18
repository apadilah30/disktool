use std::collections::HashMap;
use std::fs::File;
use std::io::Read;
use std::path::PathBuf;
use std::time::Instant;

use disk_core::{EntryFlags, EntryId, EntryKind, PathCache, ScanResult};
use rayon::prelude::*;
use serde::{Deserialize, Serialize};

use crate::fsutil::extended_path;

pub const DEFAULT_DUPES_MIN_SIZE: u64 = 1024 * 1024;
pub const DEFAULT_PARTIAL_BYTES: u64 = 64 * 1024;

#[derive(Clone, Debug)]
pub struct DupesOptions {
    /// Files smaller than this are ignored (bytes).
    pub min_size: u64,
    /// How many leading bytes to hash first to cheaply rule out same-size files.
    pub partial_bytes: u64,
    /// Cap the number of groups returned in the report (totals still cover every group).
    pub max_groups: Option<usize>,
    /// Worker threads for hashing; `None` uses the global rayon pool.
    pub threads: Option<usize>,
}

impl Default for DupesOptions {
    fn default() -> Self {
        Self {
            min_size: DEFAULT_DUPES_MIN_SIZE,
            partial_bytes: DEFAULT_PARTIAL_BYTES,
            max_groups: None,
            threads: None,
        }
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DuplicateFile {
    pub entry_id: EntryId,
    pub path: String,
    pub mtime_unix: i64,
}

/// Files with identical size and BLAKE3 content. `files[0]` is the suggested copy to keep
/// (oldest mtime, then path); every other file is reclaimable.
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DuplicateGroup {
    pub size: u64,
    pub hash: String,
    pub files: Vec<DuplicateFile>,
    pub wasted_bytes: u64,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DupesReport {
    pub root_path: String,
    pub min_size: u64,
    pub groups: Vec<DuplicateGroup>,
    /// Total duplicate groups found, even if `groups` was capped by `max_groups`.
    pub total_groups: usize,
    pub total_files: usize,
    pub total_wasted_bytes: u64,
    /// Successful hash passes (a file read by the quick pass and again by the full pass counts
    /// twice; files small enough for the quick pass to cover them entirely count once).
    pub files_hashed: usize,
    pub bytes_read: u64,
    /// Files skipped because they vanished, changed size, or could not be read.
    pub errors: usize,
    pub error_samples: Vec<String>,
    pub truncated: bool,
    pub duration_ms: u64,
}

#[derive(Clone)]
struct Candidate {
    entry_id: EntryId,
    path: String,
    size: u64,
    mtime_unix: i64,
}

#[derive(Clone, Copy)]
struct HashJob<'a> {
    path: &'a str,
    size: u64,
    /// Bytes to hash (the whole file, or just the prefix for a quick pass).
    take: u64,
}

struct Hashed {
    hex: String,
    bytes_read: u64,
}

fn hash_file(job: &HashJob<'_>) -> Result<Hashed, String> {
    let path = PathBuf::from(job.path);
    let meta = std::fs::metadata(extended_path(&path)).map_err(|e| format!("{}: {e}", job.path))?;
    if meta.len() != job.size {
        return Err(format!("{}: ukuran berubah sejak pemindaian", job.path));
    }
    let mut file = File::open(extended_path(&path)).map_err(|e| format!("{}: {e}", job.path))?;
    let mut hasher = blake3::Hasher::new();
    let mut buf = vec![0u8; 256 * 1024];
    let mut remaining = job.take.min(job.size);
    let mut bytes_read = 0u64;
    while remaining > 0 {
        let want = remaining.min(buf.len() as u64) as usize;
        let n = file
            .read(&mut buf[..want])
            .map_err(|e| format!("{}: {e}", job.path))?;
        if n == 0 {
            return Err(format!("{}: berkas terpotong saat dibaca", job.path));
        }
        hasher.update(&buf[..n]);
        remaining -= n as u64;
        bytes_read += n as u64;
    }
    Ok(Hashed {
        hex: hasher.finalize().to_hex().to_string(),
        bytes_read,
    })
}

fn run_hash_jobs(jobs: &[HashJob<'_>], threads: Option<usize>) -> Vec<Result<Hashed, String>> {
    let work = || jobs.par_iter().map(hash_file).collect::<Vec<_>>();
    match threads {
        Some(n) if n > 0 => match rayon::ThreadPoolBuilder::new().num_threads(n).build() {
            Ok(pool) => pool.install(work),
            Err(_) => work(),
        },
        _ => work(),
    }
}

fn is_excluded_location(scan: &ScanResult, id: EntryId) -> bool {
    let entries = &scan.entries;
    let mut cur = Some(id);
    while let Some(c) = cur {
        let entry = &entries[c as usize];
        let name = entry.name.to_ascii_lowercase();
        if name == "$recycle.bin" || name == "system volume information" {
            return true;
        }
        cur = entry.parent;
    }
    false
}

/// Finds duplicate files by size → 64 KiB prefix hash → full BLAKE3 hash. Files flagged as
/// cloud placeholders or read errors are never opened; hard-link duplicates are skipped so
/// shared data is not reported as reclaimable twice.
pub fn find_duplicates(scan: &ScanResult, opts: &DupesOptions) -> DupesReport {
    let started = Instant::now();
    let mut report = DupesReport {
        root_path: scan.root_path.clone(),
        min_size: opts.min_size,
        groups: Vec::new(),
        total_groups: 0,
        total_files: 0,
        total_wasted_bytes: 0,
        files_hashed: 0,
        bytes_read: 0,
        errors: 0,
        error_samples: Vec::new(),
        truncated: false,
        duration_ms: 0,
    };

    // 1. Candidates grouped by exact logical size; sizes with a single file cannot be dupes.
    let mut by_size: HashMap<u64, Vec<EntryId>> = HashMap::new();
    for (index, entry) in scan.entries.iter().enumerate() {
        let id = index as EntryId;
        if entry.kind != EntryKind::File || entry.logical_size < opts.min_size {
            continue;
        }
        if entry.flags.intersects(
            EntryFlags::RECALL_ON_ACCESS | EntryFlags::ERROR | EntryFlags::HARD_LINK_DUP,
        ) {
            continue;
        }
        if is_excluded_location(scan, id) {
            continue;
        }
        by_size.entry(entry.logical_size).or_default().push(id);
    }

    let mut cache = PathCache::new(8192);
    let mut candidates: Vec<Candidate> = Vec::new();
    let mut sizes: Vec<u64> = by_size
        .iter()
        .filter(|(_, ids)| ids.len() >= 2)
        .map(|(size, _)| *size)
        .collect();
    sizes.sort_unstable_by(|a, b| b.cmp(a)); // biggest potential wins first
    for size in sizes {
        let mut ids = by_size.remove(&size).unwrap_or_default();
        ids.sort_unstable();
        for id in ids {
            candidates.push(Candidate {
                entry_id: id,
                path: cache.path_of(scan, id),
                size,
                mtime_unix: scan.entries[id as usize].mtime_unix,
            });
        }
    }
    // Keep same-size files adjacent in one contiguous slice (par_iter preserves order).
    if candidates.is_empty() {
        report.duration_ms = started.elapsed().as_millis() as u64;
        return report;
    }

    let record_error = |report: &mut DupesReport, error: String| {
        report.errors += 1;
        if report.error_samples.len() < 10 {
            report.error_samples.push(error);
        }
    };

    // 2. Quick hash of the first N bytes.
    let quick_jobs: Vec<HashJob<'_>> = candidates
        .iter()
        .map(|c| HashJob {
            path: &c.path,
            size: c.size,
            take: opts.partial_bytes.max(1),
        })
        .collect();
    let quick = run_hash_jobs(&quick_jobs, opts.threads);
    let mut quick_ok: Vec<Option<String>> = Vec::with_capacity(candidates.len());
    for result in quick {
        match result {
            Ok(h) => {
                report.files_hashed += 1;
                report.bytes_read += h.bytes_read;
                quick_ok.push(Some(h.hex));
            }
            Err(e) => {
                record_error(&mut report, e);
                quick_ok.push(None);
            }
        }
    }

    // 3. Within each size bucket, only quick-hash collisions proceed to a full hash.
    let mut full_jobs: Vec<HashJob<'_>> = Vec::new();
    let mut full_meta: Vec<usize> = Vec::new(); // candidate index for each full job
    let mut quick_groups: Vec<Vec<usize>> = Vec::new();
    let mut i = 0usize;
    while i < candidates.len() {
        let size = candidates[i].size;
        let mut end = i;
        while end < candidates.len() && candidates[end].size == size {
            end += 1;
        }
        let mut buckets: HashMap<&str, Vec<usize>> = HashMap::new();
        for (idx, quick_hex) in quick_ok.iter().enumerate().take(end).skip(i) {
            if let Some(hex) = quick_hex {
                buckets.entry(hex.as_str()).or_default().push(idx);
            }
        }
        for (_, members) in buckets {
            if members.len() < 2 {
                continue;
            }
            if size <= opts.partial_bytes.max(1) {
                // The "quick" pass already read the entire file.
                quick_groups.push(members);
            } else {
                for &idx in &members {
                    full_jobs.push(HashJob {
                        path: &candidates[idx].path,
                        size,
                        take: size,
                    });
                    full_meta.push(idx);
                }
            }
        }
        i = end;
    }

    // 4. Full hash of the remaining candidates.
    let full_results = run_hash_jobs(&full_jobs, opts.threads);
    let mut full_ok: HashMap<usize, String> = HashMap::new();
    for (result, &idx) in full_results.into_iter().zip(full_meta.iter()) {
        match result {
            Ok(h) => {
                report.files_hashed += 1;
                report.bytes_read += h.bytes_read;
                full_ok.insert(idx, h.hex);
            }
            Err(e) => record_error(&mut report, e),
        }
    }

    // For files whose quick hash was already the full hash, reuse it as the final hash.
    let mut final_hash: HashMap<usize, String> = HashMap::new();
    for (idx, quick_hex) in quick_ok.iter().enumerate() {
        if let Some(hex) = quick_hex {
            if candidates[idx].size <= opts.partial_bytes.max(1) {
                final_hash.insert(idx, hex.clone());
            }
        }
    }
    for (idx, hex) in full_ok {
        final_hash.insert(idx, hex);
    }

    // 5. Final groups: same size bucket + same full hash, at least two surviving members.
    let mut groups: Vec<DuplicateGroup> = Vec::new();
    for members in quick_groups {
        let mut files: Vec<&Candidate> = members
            .iter()
            .filter_map(|&idx| {
                final_hash.get(&idx)?;
                Some(&candidates[idx])
            })
            .collect();
        if files.len() >= 2 {
            files.sort_by(|a, b| {
                a.mtime_unix
                    .cmp(&b.mtime_unix)
                    .then_with(|| a.path.cmp(&b.path))
            });
            let hash = members
                .iter()
                .find_map(|idx| final_hash.get(idx))
                .cloned()
                .unwrap_or_default();
            groups.push(make_group(files[0].size, hash, &files));
        }
    }
    // Rebuild full-hash buckets by (size, hash) using candidate order (size groups are contiguous).
    let mut i = 0usize;
    while i < candidates.len() {
        let size = candidates[i].size;
        if size <= opts.partial_bytes.max(1) {
            i += 1;
            continue;
        }
        let mut end = i;
        while end < candidates.len() && candidates[end].size == size {
            end += 1;
        }
        let mut buckets: HashMap<&str, Vec<usize>> = HashMap::new();
        for idx in i..end {
            if let Some(hex) = final_hash.get(&idx) {
                buckets.entry(hex.as_str()).or_default().push(idx);
            }
        }
        for (hex, members) in buckets {
            if members.len() < 2 {
                continue;
            }
            let mut files: Vec<&Candidate> = members.iter().map(|&idx| &candidates[idx]).collect();
            files.sort_by(|a, b| {
                a.mtime_unix
                    .cmp(&b.mtime_unix)
                    .then_with(|| a.path.cmp(&b.path))
            });
            groups.push(make_group(size, hex.to_string(), &files));
        }
        i = end;
    }

    groups.sort_by(|a, b| {
        b.wasted_bytes
            .cmp(&a.wasted_bytes)
            .then(b.size.cmp(&a.size))
            .then(a.hash.cmp(&b.hash))
    });

    report.total_groups = groups.len();
    report.total_files = groups.iter().map(|g| g.files.len()).sum();
    report.total_wasted_bytes = groups.iter().map(|g| g.wasted_bytes).sum();
    if let Some(cap) = opts.max_groups {
        if groups.len() > cap {
            groups.truncate(cap);
            report.truncated = true;
        }
    }
    report.groups = groups;
    report.duration_ms = started.elapsed().as_millis() as u64;
    report
}

fn make_group(size: u64, hash: String, files: &[&Candidate]) -> DuplicateGroup {
    DuplicateGroup {
        size,
        hash,
        files: files
            .iter()
            .map(|c| DuplicateFile {
                entry_id: c.entry_id,
                path: c.path.clone(),
                mtime_unix: c.mtime_unix,
            })
            .collect(),
        wasted_bytes: size.saturating_mul((files.len() as u64).saturating_sub(1)),
    }
}
