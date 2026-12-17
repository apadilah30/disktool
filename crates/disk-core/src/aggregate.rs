use crate::model::{Entry, EntryId, EntryKind, ScanResult};

/// Post-scan pass: sorts siblings by name, then computes subtree sizes bottom-up.
///
/// Entries are appended as they are discovered, so every parent index is smaller than its
/// children's. That lets a single reverse pass accumulate sizes into parents.
pub fn finalize(mut result: ScanResult) -> ScanResult {
    sort_siblings(&mut result.entries);

    let n = result.entries.len();
    let mut subtree: Vec<u64> = result
        .entries
        .iter()
        .map(|e| match e.kind {
            EntryKind::File => e.logical_size,
            EntryKind::Dir => 0,
        })
        .collect();

    for i in (1..n).rev() {
        if let Some(parent) = result.entries[i].parent {
            let parent_idx = parent as usize;
            subtree[parent_idx] = subtree[parent_idx].saturating_add(subtree[i]);
        }
    }

    result.totals.bytes = subtree.get(result.root as usize).copied().unwrap_or(0);
    result.subtree_size = subtree;
    result
}

/// Case-insensitive name order with a case-sensitive tiebreaker, so results are deterministic.
pub fn cmp_names(a: &str, b: &str) -> std::cmp::Ordering {
    a.chars()
        .flat_map(char::to_lowercase)
        .cmp(b.chars().flat_map(char::to_lowercase))
        .then_with(|| a.cmp(b))
}

fn sort_siblings(entries: &mut [Entry]) {
    for parent_idx in 0..entries.len() {
        let Some(first) = entries[parent_idx].first_child else {
            continue;
        };
        // Zero or one child: nothing to sort.
        if entries[first as usize].next_sibling.is_none() {
            continue;
        }

        let mut kids: Vec<EntryId> = Vec::new();
        let mut cur = Some(first);
        while let Some(id) = cur {
            kids.push(id);
            cur = entries[id as usize].next_sibling;
        }

        kids.sort_by(|&a, &b| cmp_names(&entries[a as usize].name, &entries[b as usize].name));

        entries[parent_idx].first_child = Some(kids[0]);
        for pair in kids.windows(2) {
            entries[pair[0] as usize].next_sibling = Some(pair[1]);
        }
        let last = *kids.last().expect("kids is non-empty");
        entries[last as usize].next_sibling = None;
    }
}
