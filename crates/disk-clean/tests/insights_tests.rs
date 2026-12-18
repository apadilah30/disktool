mod common;

use common::{age_days, TempTree, NOW};
use disk_clean::{large_files, old_files};

fn fixture() -> TempTree {
    let tree = TempTree::new("insights");
    let small = tree.write("small.bin", &[1u8; 100]);
    age_days(&small, 600);
    let big = tree.write_sized("big.bin", 5000);
    age_days(&big, 500);
    let mid = tree.write_sized("mid.bin", 3000);
    age_days(&mid, 400);
    let new = tree.write_sized("new.bin", 4000);
    age_days(&new, 0);
    let fresh_old = tree.write_sized("folder/fresh_old.bin", 2500);
    age_days(&fresh_old, 100);
    tree
}

fn base(path: &str) -> String {
    path.replace('\\', "/")
        .rsplit('/')
        .next()
        .unwrap()
        .to_string()
}

#[test]
fn large_files_respects_threshold_limit_and_size_order() {
    let tree = fixture();
    let scan = tree.scan();

    let top = large_files(&scan, 0, 10);
    let sizes: Vec<u64> = top.iter().map(|f| f.size).collect();
    assert_eq!(sizes, vec![5000, 4000, 3000, 2500, 100]);
    assert_eq!(base(&top[0].path), "big.bin");
    assert_eq!(base(&top[1].path), "new.bin");
    assert!(top[0].entry_id < scan.entries.len() as u32);

    let big_only = large_files(&scan, 3000, 10);
    let names: Vec<String> = big_only.iter().map(|f| base(&f.path)).collect();
    assert_eq!(names, vec!["big.bin", "new.bin", "mid.bin"]);

    let limited = large_files(&scan, 3000, 2);
    assert_eq!(limited.len(), 2);
    let names: Vec<String> = limited.iter().map(|f| base(&f.path)).collect();
    assert_eq!(names, vec!["big.bin", "new.bin"]);

    assert!(large_files(&scan, 6000, 10).is_empty());
    assert!(large_files(&scan, 0, 0).is_empty());
}

#[test]
fn old_files_lists_oldest_first_and_filters_by_age_and_size() {
    let tree = fixture();
    let scan = tree.scan();

    // 365 days before NOW: big (500d), small (600d), mid (400d) qualify; folder/fresh_old (100d) and new (today) do not.
    let old = old_files(&scan, (NOW - 365 * 86_400) as i64, 0, 10);
    let names: Vec<String> = old.iter().map(|f| base(&f.path)).collect();
    assert_eq!(names, vec!["small.bin", "big.bin", "mid.bin"]);
    assert!(old[0].mtime_unix < old[1].mtime_unix && old[1].mtime_unix < old[2].mtime_unix);

    // Size threshold drops small.bin.
    let big_old = old_files(&scan, (NOW - 365 * 86_400) as i64, 1000, 10);
    let names: Vec<String> = big_old.iter().map(|f| base(&f.path)).collect();
    assert_eq!(names, vec!["big.bin", "mid.bin"]);

    // Limit keeps the oldest ones.
    let two = old_files(&scan, (NOW - 365 * 86_400) as i64, 0, 2);
    let names: Vec<String> = two.iter().map(|f| base(&f.path)).collect();
    assert_eq!(names, vec!["small.bin", "big.bin"]);

    // Cutoff in the far past selects nothing; a cutoff in the future selects everything.
    assert!(old_files(&scan, 1, 0, 10).is_empty());
    assert_eq!(old_files(&scan, (NOW + 10) as i64, 0, 10).len(), 5);
    assert!(old_files(&scan, (NOW + 10) as i64, 0, 0).is_empty());
}

#[test]
fn insights_serialize_for_cli_json() {
    let tree = fixture();
    let scan = tree.scan();
    let v = serde_json::to_value(large_files(&scan, 0, 1)).unwrap();
    assert_eq!(v[0]["size"], 5000);
    assert!(v[0]["entryId"].is_u64());
    assert!(v[0]["mtimeUnix"].is_i64());
}
