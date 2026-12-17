mod common;

use std::sync::atomic::AtomicBool;

use common::{build_fixture, TempDir};
use disk_core::*;

fn fixture_scan() -> (TempDir, ScanResult) {
    let tmp = TempDir::new("query");
    build_fixture(tmp.path());
    let cancel = AtomicBool::new(false);
    let res = scan(
        tmp.path(),
        &StdDirReader,
        &ScanOptions::default(),
        &cancel,
        None,
    );
    (tmp, res)
}

fn child_by_name(res: &ScanResult, parent: EntryId, name: &str) -> EntryId {
    res.children(parent)
        .into_iter()
        .find(|&id| &*res.entry(id).name == name)
        .unwrap_or_else(|| panic!("child {name} not found"))
}

#[test]
fn children_are_sorted_case_insensitively() {
    let (_tmp, res) = fixture_scan();
    let names: Vec<&str> = res
        .children(res.root)
        .into_iter()
        .map(|id| &*res.entry(id).name)
        .collect();
    assert_eq!(
        names,
        vec!["alpha", "beta", "café", "gamma", "UPPER.TXT", "zebra.txt"]
    );
    assert_eq!(res.child_count(res.root), 6);
}

#[test]
fn children_page_windows_match_full_list() {
    let (_tmp, res) = fixture_scan();
    let all = res.children(res.root);

    for offset in 0..all.len() + 2 {
        for limit in 0..4 {
            let expected: Vec<EntryId> = all.iter().skip(offset).take(limit).copied().collect();
            assert_eq!(res.children_page(res.root, offset, limit), expected);
        }
    }
    assert_eq!(res.children_page(res.root, 100, 10), Vec::<EntryId>::new());
}

#[test]
fn path_of_rebuilds_absolute_paths() {
    let (tmp, res) = fixture_scan();
    assert_eq!(res.path_of(res.root), tmp.path().display().to_string());

    let alpha = child_by_name(&res, res.root, "alpha");
    let nested = child_by_name(&res, alpha, "nested");
    let deep = child_by_name(&res, nested, "deep.bin");

    assert_eq!(
        res.path_of(deep),
        tmp.path()
            .join("alpha")
            .join("nested")
            .join("deep.bin")
            .display()
            .to_string()
    );
}

#[test]
fn subtree_sizes_roll_up() {
    let (_tmp, res) = fixture_scan();
    let alpha = child_by_name(&res, res.root, "alpha");
    let nested = child_by_name(&res, alpha, "nested");
    let beta = child_by_name(&res, res.root, "beta");
    let cafe = child_by_name(&res, res.root, "café");

    assert_eq!(res.subtree_size_of(res.root), 1145);
    assert_eq!(res.subtree_size_of(alpha), 1124);
    assert_eq!(res.subtree_size_of(nested), 1024);
    assert_eq!(res.subtree_size_of(beta), 0);
    assert_eq!(res.subtree_size_of(cafe), 16);
}

#[test]
fn top_files_orders_by_size_and_respects_n() {
    let (_tmp, res) = fixture_scan();
    let names = |ids: Vec<EntryId>| -> Vec<String> {
        ids.into_iter()
            .map(|id| res.entry(id).name.to_string())
            .collect()
    };

    assert_eq!(
        names(res.top_files(2)),
        vec!["deep.bin".to_string(), "file1.txt".to_string()]
    );
    let all = res.top_files(100);
    assert_eq!(all.len(), 5);
    assert_eq!(
        names(all),
        vec![
            "deep.bin",
            "file1.txt",
            "résumé.txt",
            "zebra.txt",
            "UPPER.TXT"
        ]
    );
    assert!(res.top_files(0).is_empty());
    assert_eq!(res.top_files(2).len(), 2);
}

#[test]
fn top_children_ranks_direct_children_by_size() {
    let (_tmp, res) = fixture_scan();
    let names = |ids: Vec<EntryId>| -> Vec<String> {
        ids.into_iter()
            .map(|id| res.entry(id).name.to_string())
            .collect()
    };

    // Root children: alpha (dir, 1124), café (dir, 16), zebra.txt (5), beta/gamma/UPPER.TXT (0).
    assert_eq!(names(res.top_children(res.root, 2)), vec!["alpha", "café"]);
    assert_eq!(
        names(res.top_children(res.root, 10)),
        vec!["alpha", "café", "zebra.txt", "beta", "gamma", "UPPER.TXT"]
    );
    assert_eq!(names(res.top_children(res.root, 0)), Vec::<String>::new());

    let alpha = child_by_name(&res, res.root, "alpha");
    assert_eq!(
        names(res.top_children(alpha, 5)),
        vec!["nested", "file1.txt"]
    );

    let nested = child_by_name(&res, alpha, "nested");
    assert_eq!(names(res.top_children(nested, 5)), vec!["deep.bin"]);

    let beta = child_by_name(&res, res.root, "beta");
    assert_eq!(names(res.top_children(beta, 5)), vec!["empty"]);

    let gamma = child_by_name(&res, res.root, "gamma");
    assert!(res.top_children(gamma, 5).is_empty());
}

#[test]
fn top_dirs_excludes_root_and_orders_by_subtree_size() {
    let (_tmp, res) = fixture_scan();
    let names = |ids: Vec<EntryId>| -> Vec<String> {
        ids.into_iter()
            .map(|id| res.entry(id).name.to_string())
            .collect()
    };

    let all = res.top_dirs(100);
    assert_eq!(all.len(), 6, "7 dirs minus the root");
    assert!(!all.contains(&res.root));
    assert_eq!(names(res.top_dirs(3)), vec!["alpha", "nested", "café"]);
    assert_eq!(names(res.top_dirs(1)), vec!["alpha"]);
    assert!(res.top_dirs(0).is_empty());
}

#[test]
fn path_cache_agrees_with_path_of_and_stays_bounded() {
    let (_tmp, res) = fixture_scan();
    let ids: Vec<EntryId> = (0..res.entries.len() as EntryId).collect();

    let mut cache = PathCache::new(4);
    for &id in &ids {
        assert_eq!(cache.path_of(&res, id), res.path_of(id));
        assert!(cache.len() <= 4, "cache exceeded its capacity");
    }

    // Second pass should be served from cache and still be correct.
    for &id in &ids {
        assert_eq!(cache.path_of(&res, id), res.path_of(id));
    }
}
