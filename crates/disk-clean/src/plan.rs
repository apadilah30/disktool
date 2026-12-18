use disk_core::{EntryAttrs, EntryFlags, EntryId, EntryKind, PathCache, ScanResult};
use serde::{Deserialize, Serialize};

use crate::rules::{Rule, RuleSet, RuleTarget};

/// One proposed cleanup item. Paths are absolute and were produced from a scan of `root_path`;
/// they are informational for the dry-run and are re-checked on disk before anything moves.
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CleanupItem {
    pub entry_id: EntryId,
    pub path: String,
    pub relative_path: String,
    pub kind: EntryKind,
    pub rule_id: String,
    pub rule_name: String,
    /// Reclaimable logical bytes: aggregated for folders, own size for files.
    pub size: u64,
    /// Number of files inside (1 for a file item).
    pub file_count: u64,
    /// Own mtime for files; newest mtime anywhere in the subtree for folders.
    pub mtime_unix: i64,
    pub hidden: bool,
    pub system: bool,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RuleSummary {
    pub rule_id: String,
    pub rule_name: String,
    pub items: usize,
    pub bytes: u64,
}

/// A dry-run: what the rule pack would move to the Recycle Bin, and why.
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CleanupPlan {
    pub root_path: String,
    pub generated_at_unix: u64,
    pub total_items: usize,
    pub total_bytes: u64,
    pub total_files: u64,
    pub items: Vec<CleanupItem>,
    pub summary: Vec<RuleSummary>,
}

impl CleanupPlan {
    pub fn is_empty(&self) -> bool {
        self.items.is_empty()
    }

    pub fn total_bytes_for(&self, rule_id: &str) -> u64 {
        self.summary
            .iter()
            .find(|s| s.rule_id == rule_id)
            .map(|s| s.bytes)
            .unwrap_or(0)
    }
}

fn relative_path(entries: &[disk_core::Entry], id: EntryId) -> String {
    let mut parts: Vec<&str> = Vec::new();
    let mut cur = Some(id);
    while let Some(c) = cur {
        let entry = &entries[c as usize];
        if entry.parent.is_none() {
            break;
        }
        parts.push(&entry.name);
        cur = entry.parent;
    }
    parts.reverse();
    parts.join("/")
}

/// Builds the dry-run plan from a finished scan. `now_unix` is explicit so age-based rules are
/// deterministic in tests; pass [`crate::now_unix()`] in production.
///
/// Safety invariants, in addition to the scan engine never following reparse points:
/// - the scan root itself is never proposed;
/// - entries with the REPARSE attribute, cloud placeholders (RECALL_ON_ACCESS), or read
///   errors are always skipped, whatever the rules say;
/// - once a folder is proposed, nothing inside it is proposed separately;
/// - each entry is claimed by at most one rule (first enabled rule in rule-set order wins).
pub fn build_plan(scan: &ScanResult, rules: &RuleSet, now_unix: u64) -> CleanupPlan {
    let entries = &scan.entries;
    let n = entries.len();
    let mut plan = CleanupPlan {
        root_path: scan.root_path.clone(),
        generated_at_unix: now_unix,
        total_items: 0,
        total_bytes: 0,
        total_files: 0,
        items: Vec::new(),
        summary: Vec::new(),
    };
    if n <= 1 {
        return plan;
    }

    // Effective mtime and file count per entry, rolled up in reverse id order (parents always
    // have smaller ids than their children).
    let mut newest_mtime: Vec<i64> = entries.iter().map(|e| e.mtime_unix).collect();
    let mut file_count: Vec<u64> = entries
        .iter()
        .map(|e| u64::from(e.kind == EntryKind::File))
        .collect();
    for id in (1..n).rev() {
        if let Some(parent) = entries[id].parent {
            let p = parent as usize;
            if newest_mtime[id] > newest_mtime[p] {
                newest_mtime[p] = newest_mtime[id];
            }
            file_count[p] += file_count[id];
        }
    }

    let enabled: Vec<(usize, &Rule)> = rules
        .rules
        .iter()
        .enumerate()
        .filter(|(_, r)| r.enabled)
        .collect();
    if enabled.is_empty() {
        return plan;
    }

    // `taken[id]` means this folder is a proposed item or lives inside one; descendants of a
    // taken folder are skipped.
    let mut taken = vec![false; n];
    let mut cache = PathCache::new(4096);
    let mut rel_buf: Option<String>;
    let mut scored: Vec<(usize, CleanupItem)> = Vec::new();

    for id in 1..n {
        rel_buf = None; // cached relative path is per entry, never carried over
        let entry = &entries[id];
        let Some(parent) = entry.parent else {
            continue;
        };
        if taken[parent as usize] {
            if entry.kind == EntryKind::Dir {
                taken[id] = true;
            }
            continue;
        }
        let blocked = entry.attrs.contains(EntryAttrs::REPARSE)
            || entry
                .flags
                .intersects(EntryFlags::RECALL_ON_ACCESS | EntryFlags::ERROR);
        if blocked {
            if entry.kind == EntryKind::Dir {
                taken[id] = true;
            }
            continue;
        }

        let entry_id = id as EntryId;
        let size = match entry.kind {
            EntryKind::Dir => scan.subtree_size_of(entry_id),
            EntryKind::File => entry.logical_size,
        };
        let effective_mtime = match entry.kind {
            EntryKind::Dir => newest_mtime[id],
            EntryKind::File => entry.mtime_unix,
        };
        let parent_name: &str = &entries[parent as usize].name;

        for (rule_rank, rule) in &enabled {
            if !rule.matches_meta(entry, Some(parent_name), effective_mtime, size, now_unix) {
                continue;
            }
            if rule.needs_path() {
                let rel = rel_buf.get_or_insert_with(|| relative_path(entries, entry_id));
                if !rule.matches_path(rel) {
                    continue;
                }
            }
            let rel = rel_buf.get_or_insert_with(|| relative_path(entries, entry_id));
            let path = cache.path_of(scan, entry_id);
            scored.push((
                *rule_rank,
                CleanupItem {
                    entry_id,
                    path,
                    relative_path: rel.clone(),
                    kind: entry.kind,
                    rule_id: rule.id.clone(),
                    rule_name: rule.name.clone(),
                    size,
                    file_count: file_count[id],
                    mtime_unix: effective_mtime,
                    hidden: entry.attrs.contains(EntryAttrs::HIDDEN),
                    system: entry.attrs.contains(EntryAttrs::SYSTEM),
                },
            ));
            if entry.kind == EntryKind::Dir {
                taken[id] = true;
            }
            break;
        }
    }

    // Group by rule (in rule-set order), largest first inside each group.
    scored.sort_by(|(ra, a), (rb, b)| {
        ra.cmp(rb)
            .then(b.size.cmp(&a.size))
            .then(a.path.cmp(&b.path))
    });
    let items: Vec<CleanupItem> = scored.into_iter().map(|(_, item)| item).collect();

    plan.total_items = items.len();
    plan.total_bytes = items.iter().map(|i| i.size).sum();
    plan.total_files = items.iter().map(|i| i.file_count).sum();

    for rule in &rules.rules {
        let mut count = 0usize;
        let mut bytes = 0u64;
        for item in &items {
            if item.rule_id == rule.id {
                count += 1;
                bytes += item.size;
            }
        }
        if count > 0 {
            plan.summary.push(RuleSummary {
                rule_id: rule.id.clone(),
                rule_name: rule.name.clone(),
                items: count,
                bytes,
            });
        }
    }
    plan.items = items;
    plan
}

/// Whether a rule's target matches an entry kind; kept public for callers that render rule docs.
pub fn rule_target_matches(rule: &Rule, kind: EntryKind) -> bool {
    matches!(
        (rule.target, kind),
        (RuleTarget::Files, EntryKind::File) | (RuleTarget::Dirs, EntryKind::Dir)
    )
}
