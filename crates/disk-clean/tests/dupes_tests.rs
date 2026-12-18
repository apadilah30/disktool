mod common;

use common::{age_days, id_of, TempTree, NOW};
use disk_clean::{find_duplicates, DupesOptions};
use disk_core::EntryFlags;

const P: &[u8] = &[b'A'; 4096];
const Q: &[u8] = &[b'B'; 4096];
const Y: &[u8] = &[b'Y'; 2048];

struct DupFixture {
    tree: TempTree,
}

fn fixture(tag: &str) -> DupFixture {
    let tree = TempTree::new(tag);
    // Group 1: three identical 4096-byte files; oldest is a/dup.bin, then c/dup.bin, then b/dup.bin.
    for (rel, age) in [("a/dup.bin", 300), ("c/dup.bin", 200), ("b/dup.bin", 100)] {
        let path = tree.write(rel, P);
        age_days(&path, age);
    }
    // Same size, different content: must not be grouped.
    let other = tree.write("d/other.bin", Q);
    age_days(&other, 250);
    // Unique size.
    let unique = tree.write("e/unique.bin", &[b'U'; 5000]);
    age_days(&unique, 50);
    // Group 2: two identical 2048-byte files.
    for rel in ["g/g1.bin", "g/g2.bin"] {
        let path = tree.write(rel, Y);
        age_days(&path, 20);
    }
    // Below the default minimum size, but duplicates of each other.
    for rel in ["small/s1.bin", "small/s2.bin"] {
        let path = tree.write(rel, &[b'S'; 100]);
        age_days(&path, 10);
    }
    DupFixture { tree }
}

fn names(group: &disk_clean::DuplicateGroup) -> Vec<String> {
    group
        .files
        .iter()
        .map(|f| {
            f.path
                .replace('\\', "/")
                .rsplit('/')
                .take(2)
                .collect::<Vec<_>>()
                .into_iter()
                .rev()
                .collect::<Vec<_>>()
                .join("/")
        })
        .collect()
}

#[test]
fn finds_duplicate_groups_with_full_hash_and_oldest_kept_first() {
    let fx = fixture("dupes-full");
    let scan = fx.tree.scan();
    let opts = DupesOptions {
        min_size: 1024,
        partial_bytes: 512, // smaller than every candidate -> exercises quick hash + full hash
        max_groups: None,
        threads: Some(2),
    };
    let report = find_duplicates(&scan, &opts);

    assert_eq!(report.total_groups, 2);
    assert_eq!(report.groups.len(), 2);
    assert_eq!(report.total_files, 5);
    assert_eq!(report.total_wasted_bytes, 2 * 4096 + 2048);
    assert_eq!(report.errors, 0);
    assert!(!report.truncated);
    assert!(report.error_samples.is_empty());

    let g1 = &report.groups[0];
    assert_eq!(g1.size, 4096);
    assert_eq!(g1.hash, blake3::hash(P).to_hex().as_str());
    assert_eq!(g1.files.len(), 3);
    assert_eq!(g1.wasted_bytes, 8192);
    assert_eq!(names(g1), vec!["a/dup.bin", "c/dup.bin", "b/dup.bin"]);
    assert_eq!(g1.files[0].mtime_unix, (NOW - 300 * 86_400) as i64);

    let g2 = &report.groups[1];
    assert_eq!(g2.size, 2048);
    assert_eq!(g2.hash, blake3::hash(Y).to_hex().as_str());
    assert_eq!(names(g2), vec!["g/g1.bin", "g/g2.bin"]);
    assert_eq!(g2.wasted_bytes, 2048);

    // 6 candidates quick-hashed (a,b,c,d,g1,g2); a,b,c,g1,g2 then fully hashed.
    assert_eq!(report.files_hashed, 11);
    assert_eq!(report.bytes_read, 6 * 512 + 3 * 4096 + 2 * 2048);

    // JSON shape for CLI/UI.
    let v = serde_json::to_value(&report).unwrap();
    assert_eq!(v["totalWastedBytes"], 10240);
    assert!(v["groups"][0]["files"][0]["entryId"].is_u64());
    assert!(v["groups"][0]["wastedBytes"].is_u64());
}

#[test]
fn small_files_are_fully_hashed_in_the_first_pass() {
    let fx = fixture("dupes-quick");
    let scan = fx.tree.scan();
    let opts = DupesOptions {
        min_size: 1024,
        partial_bytes: 64 * 1024,
        max_groups: None,
        threads: None,
    };
    let report = find_duplicates(&scan, &opts);
    assert_eq!(report.total_groups, 2);
    assert_eq!(report.total_files, 5);
    assert_eq!(report.total_wasted_bytes, 10240);
    assert_eq!(report.groups[0].hash, blake3::hash(P).to_hex().as_str());
    // 6 candidates, one pass each: the prefix hash already covered whole files.
    assert_eq!(report.files_hashed, 6);
    assert_eq!(report.bytes_read, 4 * 4096 + 2 * 2048);
}

#[test]
fn min_size_and_max_groups_are_honoured_without_skewing_totals() {
    let fx = fixture("dupes-opts");
    let scan = fx.tree.scan();

    let low = find_duplicates(
        &scan,
        &DupesOptions {
            min_size: 50,
            ..DupesOptions::default()
        },
    );
    assert_eq!(low.total_groups, 3);
    assert_eq!(low.total_files, 7);
    assert_eq!(low.total_wasted_bytes, 10240 + 100);
    let small = low.groups.iter().find(|g| g.size == 100).unwrap();
    assert_eq!(small.files.len(), 2);
    assert_eq!(small.hash, blake3::hash(&[b'S'; 100]).to_hex().as_str());

    let capped = find_duplicates(
        &scan,
        &DupesOptions {
            min_size: 1024,
            max_groups: Some(1),
            ..DupesOptions::default()
        },
    );
    assert_eq!(capped.groups.len(), 1);
    assert_eq!(capped.groups[0].size, 4096);
    assert_eq!(capped.total_groups, 2);
    assert_eq!(capped.total_files, 5);
    assert_eq!(capped.total_wasted_bytes, 10240);
    assert!(capped.truncated);

    let none = find_duplicates(
        &scan,
        &DupesOptions {
            min_size: 1024,
            max_groups: Some(0),
            ..DupesOptions::default()
        },
    );
    assert!(none.groups.is_empty());
    assert!(none.truncated);
    assert_eq!(none.total_groups, 2);

    let huge = find_duplicates(
        &scan,
        &DupesOptions {
            min_size: 1_000_000,
            ..DupesOptions::default()
        },
    );
    assert_eq!(huge.total_groups, 0);
    assert_eq!(huge.files_hashed, 0);
    assert!(huge.groups.is_empty());
}

#[test]
fn cloud_placeholders_and_hardlink_dups_are_skipped() {
    let fx = fixture("dupes-flags");
    let mut scan = fx.tree.scan();
    let b = id_of(&scan, "b/dup.bin") as usize;
    scan.entries[b].flags.insert(EntryFlags::RECALL_ON_ACCESS);
    let g2 = id_of(&scan, "g/g2.bin") as usize;
    scan.entries[g2].flags.insert(EntryFlags::HARD_LINK_DUP);

    let report = find_duplicates(
        &scan,
        &DupesOptions {
            min_size: 1024,
            ..DupesOptions::default()
        },
    );
    assert_eq!(report.total_groups, 1);
    let g = &report.groups[0];
    assert_eq!(g.size, 4096);
    assert_eq!(names(g), vec!["a/dup.bin", "c/dup.bin"]);
    assert_eq!(g.wasted_bytes, 4096);
    assert_eq!(report.total_files, 2);
    assert_eq!(report.total_wasted_bytes, 4096);
    assert_eq!(report.errors, 0);
}

#[test]
fn unreadable_or_mutated_files_are_reported_as_errors_not_matches() {
    let fx = fixture("dupes-errors");
    let scan = fx.tree.scan();
    // One same-size candidate disappears, another changes size after the scan.
    std::fs::remove_file(fx.tree.path("d/other.bin")).unwrap();
    let mut f = std::fs::OpenOptions::new()
        .append(true)
        .open(fx.tree.path("b/dup.bin"))
        .unwrap();
    use std::io::Write;
    f.write_all(b"extra").unwrap();
    drop(f);

    let report = find_duplicates(
        &scan,
        &DupesOptions {
            min_size: 1024,
            ..DupesOptions::default()
        },
    );
    assert_eq!(report.errors, 2, "{:?}", report.error_samples);
    assert_eq!(report.error_samples.len(), 2);
    assert!(report
        .error_samples
        .iter()
        .any(|e| e.contains("ukuran berubah")));
    // a and c are still a valid duplicate pair; the mutated b is excluded.
    assert_eq!(report.total_groups, 2);
    let g = report.groups.iter().find(|g| g.size == 4096).unwrap();
    assert_eq!(names(g), vec!["a/dup.bin", "c/dup.bin"]);
    assert_eq!(g.wasted_bytes, 4096);
    // Default partial size covers whole files: a, c, g1, g2 are read once; d (missing) and
    // b (changed size) fail before being read and are counted as errors instead.
    assert_eq!(report.files_hashed, 4);
}
