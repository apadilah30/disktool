mod common;

use std::collections::HashMap;

use common::{age_days, id_of, set_mtime, TempTree, NOW};
use disk_clean::{build_plan, CleanupPlan, Rule, RuleSet, RuleTarget};
use disk_core::{EntryAttrs, EntryFlags};

fn rule_for<'a>(plan: &'a CleanupPlan, rel: &str) -> Option<&'a str> {
    plan.items
        .iter()
        .find(|i| i.relative_path == rel)
        .map(|i| i.rule_id.as_str())
}

fn builtin_fixture() -> TempTree {
    let tree = TempTree::new("builtin");

    // temp-files: old .tmp anywhere; fresh .tmp and old .txt are left alone.
    let old_tmp = tree.write("backup.tmp", &[7u8; 1000]);
    age_days(&old_tmp, 5);
    let old_tmp2 = tree.write("Temp/old.tmp", &[1u8; 300]);
    age_days(&old_tmp2, 10);
    let fresh_tmp = tree.write("Temp/fresh.tmp", &[2u8; 300]);
    age_days(&fresh_tmp, 0);
    let notes = tree.write("Temp/notes.txt", b"keep me");
    age_days(&notes, 100);

    // office-lock-files: old ~$* files.
    let lock = tree.write("Office/~$laporan.docx", b"lock");
    age_days(&lock, 3);

    // old-logs: >= 5 MiB and older than 30 days.
    let big_log = tree.write_sized("Logs/app.log", 6 * 1024 * 1024);
    age_days(&big_log, 40);
    let small_log = tree.write_sized("Logs/small.log", 1024);
    age_days(&small_log, 40);
    let fresh_log = tree.write_sized("Logs/fresh.log", 6 * 1024 * 1024);
    age_days(&fresh_log, 5);

    // browser-cache: whole Cache dir, untouched for 10 days. It also contains an old .tmp
    // which must NOT be proposed again inside the folder proposal.
    let cache_file = tree.write(
        "Users/bob/AppData/Local/Google/Chrome/User Data/Default/Cache/cache.dat",
        &[3u8; 4096],
    );
    let nested_tmp = tree.write(
        "Users/bob/AppData/Local/Google/Chrome/User Data/Default/Cache/old.tmp",
        &[4u8; 500],
    );
    age_days(&cache_file, 10);
    age_days(&nested_tmp, 10);
    age_days(
        &tree.path("Users/bob/AppData/Local/Google/Chrome/User Data/Default/Cache"),
        10,
    );

    // A cache folder that was touched today must not be proposed.
    let hot_cache = tree.write(
        "Users/bob/AppData/Local/Microsoft/Edge/User Data/Default/Cache/hot.dat",
        &[5u8; 4096],
    );
    age_days(&hot_cache, 0);
    age_days(
        &tree.path("Users/bob/AppData/Local/Microsoft/Edge/User Data/Default/Cache"),
        10, // directory itself is old, but a descendant is fresh -> newest mtime wins
    );

    // windows-temp / windows-update-cache.
    let wu = tree.write("Windows/Temp/wu.dat", &[6u8; 128]);
    age_days(&wu, 5);
    let wu_fresh = tree.write("Windows/Temp/wu-fresh.dat", &[6u8; 128]);
    age_days(&wu_fresh, 1);
    let cab = tree.write(
        "Windows/SoftwareDistribution/Download/update.cab",
        &[8u8; 2048],
    );
    age_days(&cab, 4);
    let cab_fresh = tree.write(
        "Windows/SoftwareDistribution/Download/new.cab",
        &[8u8; 2048],
    );
    age_days(&cab_fresh, 1);

    // old-installers: >= 20 MiB in Downloads, older than 30 days.
    let setup = tree.write_sized("Users/bob/Downloads/setup.exe", 21 * 1024 * 1024);
    age_days(&setup, 40);
    let new_setup = tree.write_sized("Users/bob/Downloads/new-setup.exe", 21 * 1024 * 1024);
    age_days(&new_setup, 5);
    let readme = tree.write("Users/bob/Downloads/readme.txt", &[9u8; 64]);
    age_days(&readme, 400);

    // windows-old: folder proposal, old subtree.
    let old_os = tree.write("Windows.old/Windows/old.dat", &[9u8; 1024]);
    let old_os_dir = tree.path("Windows.old/Windows");
    age_days(&old_os, 20);
    age_days(&old_os_dir, 20);
    age_days(&tree.path("Windows.old"), 20);

    // crash-dumps: .dmp >= 1 MiB and older than 14 days.
    let dump = tree.write_sized("Users/bob/AppData/Local/CrashDumps/app.dmp", 1024 * 1024);
    age_days(&dump, 20);
    let tiny_dump = tree.write("Users/bob/AppData/Local/CrashDumps/tiny.dmp", &[1u8; 32]);
    age_days(&tiny_dump, 20);

    tree
}

#[test]
fn builtin_rules_produce_the_expected_dry_run_plan() {
    let tree = builtin_fixture();
    let scan = tree.scan();
    let plan = build_plan(&scan, &RuleSet::builtin(), NOW);

    assert_eq!(rule_for(&plan, "backup.tmp"), Some("temp-files"));
    assert_eq!(rule_for(&plan, "Temp/old.tmp"), Some("temp-files"));
    assert_eq!(rule_for(&plan, "Temp/fresh.tmp"), None);
    assert_eq!(rule_for(&plan, "Temp/notes.txt"), None);
    assert_eq!(
        rule_for(&plan, "Office/~$laporan.docx"),
        Some("office-lock-files")
    );
    assert_eq!(rule_for(&plan, "Logs/app.log"), Some("old-logs"));
    assert_eq!(rule_for(&plan, "Logs/small.log"), None);
    assert_eq!(rule_for(&plan, "Logs/fresh.log"), None);
    assert_eq!(
        rule_for(
            &plan,
            "Users/bob/AppData/Local/Google/Chrome/User Data/Default/Cache"
        ),
        Some("browser-cache")
    );
    // The nested old.tmp lives inside a folder that is already proposed, so it is not listed.
    assert_eq!(
        rule_for(
            &plan,
            "Users/bob/AppData/Local/Google/Chrome/User Data/Default/Cache/old.tmp"
        ),
        None
    );
    // Cache dir with a fresh descendant is not proposed.
    assert_eq!(
        rule_for(
            &plan,
            "Users/bob/AppData/Local/Microsoft/Edge/User Data/Default/Cache"
        ),
        None
    );
    assert_eq!(rule_for(&plan, "Windows/Temp/wu.dat"), Some("windows-temp"));
    assert_eq!(rule_for(&plan, "Windows/Temp/wu-fresh.dat"), None);
    assert_eq!(
        rule_for(&plan, "Windows/SoftwareDistribution/Download/update.cab"),
        Some("windows-update-cache")
    );
    assert_eq!(
        rule_for(&plan, "Windows/SoftwareDistribution/Download/new.cab"),
        None
    );
    assert_eq!(
        rule_for(&plan, "Users/bob/Downloads/setup.exe"),
        Some("old-installers")
    );
    assert_eq!(rule_for(&plan, "Users/bob/Downloads/new-setup.exe"), None);
    assert_eq!(rule_for(&plan, "Users/bob/Downloads/readme.txt"), None);
    assert_eq!(rule_for(&plan, "Windows.old"), Some("windows-old"));
    assert_eq!(rule_for(&plan, "Windows.old/Windows/old.dat"), None);
    assert_eq!(
        rule_for(&plan, "Users/bob/AppData/Local/CrashDumps/app.dmp"),
        Some("crash-dumps")
    );
    assert_eq!(
        rule_for(&plan, "Users/bob/AppData/Local/CrashDumps/tiny.dmp"),
        None
    );

    // Folder aggregation: Cache = cache.dat (4096) + old.tmp (500); Windows.old = 1024.
    let cache = plan
        .items
        .iter()
        .find(|i| i.rule_id == "browser-cache")
        .unwrap();
    assert_eq!(cache.size, 4596);
    assert_eq!(cache.file_count, 2);
    assert!(cache.path.ends_with("Cache"));
    assert!(cache
        .path
        .starts_with(&tree.root.to_string_lossy().to_string()));
    let winold = plan
        .items
        .iter()
        .find(|i| i.rule_id == "windows-old")
        .unwrap();
    assert_eq!(winold.size, 1024);
    assert_eq!(winold.file_count, 1);
    assert_eq!(winold.relative_path, "Windows.old");

    // Totals are consistent with the items, and summary groups by rule in rule-set order.
    assert_eq!(plan.total_items, plan.items.len());
    assert_eq!(
        plan.total_bytes,
        plan.items.iter().map(|i| i.size).sum::<u64>()
    );
    assert_eq!(
        plan.total_files,
        plan.items.iter().map(|i| i.file_count).sum::<u64>()
    );
    let summary_bytes: u64 = plan.summary.iter().map(|s| s.bytes).sum();
    let summary_items: usize = plan.summary.iter().map(|s| s.items).sum();
    assert_eq!(summary_bytes, plan.total_bytes);
    assert_eq!(summary_items, plan.total_items);
    let rule_ids: Vec<&str> = plan.summary.iter().map(|s| s.rule_id.as_str()).collect();
    let expected_order = [
        "temp-files",
        "office-lock-files",
        "browser-cache",
        "windows-temp",
        "windows-update-cache",
        "windows-old",
        "crash-dumps",
        "old-logs",
        "old-installers",
    ];
    let mut last = 0usize;
    for id in &rule_ids {
        let pos = expected_order.iter().position(|x| x == id).unwrap();
        assert!(pos >= last, "summary order wrong: {rule_ids:?}");
        last = pos;
    }
    assert_eq!(plan.total_bytes_for("temp-files"), 1300);
    assert_eq!(plan.total_bytes_for("nope"), 0);

    // Items are grouped by rule, largest first within a group.
    let temp_positions: Vec<usize> = plan
        .items
        .iter()
        .enumerate()
        .filter(|(_, i)| i.rule_id == "temp-files")
        .map(|(idx, _)| idx)
        .collect();
    assert_eq!(temp_positions, vec![0, 1]);
    assert_eq!(plan.items[0].relative_path, "backup.tmp");
    assert_eq!(plan.items[1].relative_path, "Temp/old.tmp");
}

#[test]
fn plans_are_deterministic_and_serialize_for_the_ui() {
    let tree = builtin_fixture();
    let scan = tree.scan();
    let rules = RuleSet::builtin();
    let a = build_plan(&scan, &rules, NOW);
    let b = build_plan(&scan, &rules, NOW);
    assert_eq!(
        serde_json::to_string(&a).unwrap(),
        serde_json::to_string(&b).unwrap()
    );

    let value: serde_json::Value = serde_json::to_value(&a).unwrap();
    assert!(value.get("totalBytes").is_some());
    assert!(value["items"][0].get("ruleId").is_some());
    assert!(value["items"][0].get("relativePath").is_some());
    assert!(value["summary"][0].get("ruleName").is_some());
}

#[test]
fn disabled_rules_are_ignored_and_rule_filters_can_narrow_the_plan() {
    let tree = builtin_fixture();
    let scan = tree.scan();

    let mut rules = RuleSet::builtin();
    for rule in &mut rules.rules {
        if rule.id == "temp-files" {
            rule.enabled = false;
        }
    }
    let plan = build_plan(&scan, &rules, NOW);
    assert_eq!(rule_for(&plan, "backup.tmp"), None);
    assert_eq!(
        rule_for(&plan, "Office/~$laporan.docx"),
        Some("office-lock-files")
    );

    let only = RuleSet::builtin()
        .only_ids(&["browser-cache".into()])
        .unwrap();
    let plan = build_plan(&scan, &only, NOW);
    assert_eq!(plan.items.len(), 1);
    assert_eq!(plan.items[0].rule_id, "browser-cache");
}

#[test]
fn unsafe_entries_are_never_proposed_even_if_a_rule_matches() {
    let tree = TempTree::new("unsafe");
    let a = tree.write("one.tmp", b"a");
    let b = tree.write("two.tmp", b"b");
    let c = tree.write("three.tmp", b"c");
    let d = tree.write("four.tmp", b"d");
    age_days(&a, 30);
    age_days(&b, 30);
    age_days(&c, 30);
    age_days(&d, 30);
    let mut scan = tree.scan();

    // Simulate a cloud placeholder, a reparse point, and an unreadable entry.
    let one = id_of(&scan, "one.tmp") as usize;
    let two = id_of(&scan, "two.tmp") as usize;
    let three = id_of(&scan, "three.tmp") as usize;
    let four = id_of(&scan, "four.tmp") as usize;
    scan.entries[one].flags.insert(EntryFlags::RECALL_ON_ACCESS);
    scan.entries[two].attrs.insert(EntryAttrs::REPARSE);
    scan.entries[three].flags.insert(EntryFlags::ERROR);
    // Simulate a hidden entry: default rules skip it, a rule with skip_hidden=false proposes it.
    scan.entries[four].attrs.insert(EntryAttrs::HIDDEN);

    let plan = build_plan(&scan, &RuleSet::builtin(), NOW);
    assert!(plan.items.is_empty(), "got {:?}", plan.items);

    let permissive = RuleSet {
        schema_version: 1,
        rules: vec![Rule {
            id: "everything-tmp".into(),
            name: "Semua tmp".into(),
            description: String::new(),
            enabled: true,
            target: RuleTarget::Files,
            path_globs: Vec::new(),
            names: vec!["*.tmp".into()],
            extensions: Vec::new(),
            parent_names: Vec::new(),
            min_size_bytes: 0,
            min_age_days: 0,
            skip_hidden: false,
            skip_system: false,
        }],
    };
    let plan = build_plan(&scan, &permissive, NOW);
    let rels: Vec<&str> = plan
        .items
        .iter()
        .map(|i| i.relative_path.as_str())
        .collect();
    assert_eq!(rels, vec!["four.tmp"], "only the hidden file may pass");
    assert!(plan.items[0].hidden);
}

#[test]
fn root_and_first_match_wins_and_parent_names_work() {
    let tree = TempTree::new("overlap");
    let f1 = tree.write("Chrome/Cache/x.bin", b"1234567890");
    let f2 = tree.write("Chrome/Cache/sub/y.tmp", b"12345");
    age_days(&f1, 10);
    age_days(&f2, 10);
    age_days(&tree.path("Chrome/Cache/sub"), 10);
    age_days(&tree.path("Chrome/Cache"), 10);
    let scan = tree.scan();

    // Two rules match the Cache dir; the earlier one claims it.
    let custom = |id: &str, glob: &str| Rule {
        id: id.into(),
        name: id.into(),
        description: String::new(),
        enabled: true,
        target: RuleTarget::Dirs,
        path_globs: vec![glob.into()],
        names: Vec::new(),
        extensions: Vec::new(),
        parent_names: Vec::new(),
        min_size_bytes: 0,
        min_age_days: 0,
        skip_hidden: true,
        skip_system: true,
    };
    let rules = RuleSet {
        schema_version: 1,
        rules: vec![custom("first", "**/Cache"), custom("second", "**/Cache")],
    };
    let plan = build_plan(&scan, &rules, NOW);
    let by_path: HashMap<&str, &str> = plan
        .items
        .iter()
        .map(|i| (i.relative_path.as_str(), i.rule_id.as_str()))
        .collect();
    assert_eq!(by_path.get("Chrome/Cache"), Some(&"first"));
    assert_eq!(plan.items.len(), 1);

    // parent_names matches the immediate parent folder name ("Chrome" -> its child "Cache").
    let rules = RuleSet {
        schema_version: 1,
        rules: vec![Rule {
            id: "child-of-chrome".into(),
            name: "Anak Chrome".into(),
            description: String::new(),
            enabled: true,
            target: RuleTarget::Dirs,
            path_globs: Vec::new(),
            names: Vec::new(),
            extensions: Vec::new(),
            parent_names: vec!["Chrome".into()],
            min_size_bytes: 0,
            min_age_days: 0,
            skip_hidden: true,
            skip_system: true,
        }],
    };
    let plan = build_plan(&scan, &rules, NOW);
    assert_eq!(plan.items.len(), 1);
    assert_eq!(plan.items[0].relative_path, "Chrome/Cache");

    // A catch-all rule never proposes the scan root itself, and only the topmost folder of a
    // taken branch is listed.
    let rules = RuleSet {
        schema_version: 1,
        rules: vec![Rule {
            id: "all-dirs".into(),
            name: "Semua folder".into(),
            description: String::new(),
            enabled: true,
            target: RuleTarget::Dirs,
            path_globs: Vec::new(),
            names: vec!["*".into()],
            extensions: Vec::new(),
            parent_names: Vec::new(),
            min_size_bytes: 0,
            min_age_days: 0,
            skip_hidden: true,
            skip_system: true,
        }],
    };
    let plan = build_plan(&scan, &rules, NOW);
    assert_eq!(plan.items.len(), 1);
    assert_eq!(plan.items[0].relative_path, "Chrome");
    assert!(plan.items.iter().all(|i| i.entry_id != scan.root));
}

#[test]
fn empty_scan_and_empty_rules_yield_empty_plans() {
    let tree = TempTree::new("empty");
    let scan = tree.scan();
    let plan = build_plan(&scan, &RuleSet::builtin(), NOW);
    assert!(plan.is_empty());
    assert_eq!(plan.total_bytes, 0);

    let tree = TempTree::new("norules");
    let f = tree.write("x.tmp", b"x");
    age_days(&f, 10);
    let scan = tree.scan();
    let empty = RuleSet {
        schema_version: 1,
        rules: Vec::new(),
    };
    assert!(build_plan(&scan, &empty, NOW).is_empty());

    // A clock before any mtime means age-gated rules never fire.
    let plan = build_plan(&scan, &RuleSet::builtin(), 1);
    assert!(plan.is_empty());
    set_mtime(&f, NOW as i64);
}
