use std::cmp::Reverse;
use std::collections::{BinaryHeap, HashMap};

use crate::model::{Entry, EntryId, EntryKind, ScanResult};

impl ScanResult {
    pub fn entry(&self, id: EntryId) -> &Entry {
        &self.entries[id as usize]
    }

    /// Children of `id` in sorted order.
    pub fn children(&self, id: EntryId) -> Vec<EntryId> {
        let mut out = Vec::new();
        let mut cur = self.entries[id as usize].first_child;
        while let Some(child) = cur {
            out.push(child);
            cur = self.entries[child as usize].next_sibling;
        }
        out
    }

    pub fn child_count(&self, id: EntryId) -> usize {
        let mut count = 0;
        let mut cur = self.entries[id as usize].first_child;
        while let Some(child) = cur {
            count += 1;
            cur = self.entries[child as usize].next_sibling;
        }
        count
    }

    /// A window into the sorted child list, for paged UI tables. Never ships whole volumes.
    pub fn children_page(&self, id: EntryId, offset: usize, limit: usize) -> Vec<EntryId> {
        let mut out = Vec::new();
        let mut cur = self.entries[id as usize].first_child;
        let mut skipped = 0;
        while let Some(child) = cur {
            if skipped < offset {
                skipped += 1;
            } else if out.len() < limit {
                out.push(child);
            } else {
                break;
            }
            cur = self.entries[child as usize].next_sibling;
        }
        out
    }

    /// Absolute path of an entry, rebuilt from its parent chain.
    pub fn path_of(&self, id: EntryId) -> String {
        let mut parts: Vec<&str> = Vec::new();
        let mut cur = Some(id);
        while let Some(c) = cur {
            let entry = &self.entries[c as usize];
            let Some(parent) = entry.parent else {
                break; // reached the root
            };
            parts.push(&entry.name);
            cur = Some(parent);
        }

        if parts.is_empty() {
            return self.root_path.clone();
        }

        let sep = std::path::MAIN_SEPARATOR;
        let mut out = self.root_path.clone();
        if !out.ends_with(['\\', '/']) {
            out.push(sep);
        }
        for (i, part) in parts.iter().rev().enumerate() {
            if i > 0 {
                out.push(sep);
            }
            out.push_str(part);
        }
        out
    }

    /// Aggregated size: the sum of all files below the entry (own size for files).
    pub fn subtree_size_of(&self, id: EntryId) -> u64 {
        self.subtree_size
            .get(id as usize)
            .copied()
            .unwrap_or_else(|| self.entries[id as usize].logical_size)
    }

    /// Largest files by logical size. Ties are broken by entry id for determinism.
    pub fn top_files(&self, n: usize) -> Vec<EntryId> {
        top_n(
            n,
            self.entries
                .iter()
                .enumerate()
                .filter(|(_, e)| e.kind == EntryKind::File)
                .map(|(i, e)| (i as EntryId, e.logical_size)),
        )
    }

    /// Largest direct children of `id` by size (aggregated size for folders, own size for
    /// files), largest first. Used to build treemaps without shipping every child.
    pub fn top_children(&self, id: EntryId, n: usize) -> Vec<EntryId> {
        let mut items: Vec<(EntryId, u64)> = Vec::new();
        let mut cur = self.entries[id as usize].first_child;
        while let Some(child) = cur {
            let entry = &self.entries[child as usize];
            let size = match entry.kind {
                EntryKind::Dir => self.subtree_size_of(child),
                EntryKind::File => entry.logical_size,
            };
            items.push((child, size));
            cur = entry.next_sibling;
        }
        top_n(n, items.into_iter())
    }

    /// Largest directories by aggregated size, excluding the scan root itself.
    pub fn top_dirs(&self, n: usize) -> Vec<EntryId> {
        top_n(
            n,
            self.entries
                .iter()
                .enumerate()
                .filter(|(i, e)| e.kind == EntryKind::Dir && *i as EntryId != self.root)
                .map(|(i, _)| {
                    let id = i as EntryId;
                    (id, self.subtree_size_of(id))
                }),
        )
    }
}

fn top_n(n: usize, items: impl Iterator<Item = (EntryId, u64)>) -> Vec<EntryId> {
    if n == 0 {
        return Vec::new();
    }
    // Bounded min-heap keeps the n largest (size, id) pairs: O(total * log n) time, O(n) memory.
    let mut heap: BinaryHeap<Reverse<(u64, EntryId)>> = BinaryHeap::with_capacity(n + 1);
    for (id, size) in items {
        if heap.len() < n {
            heap.push(Reverse((size, id)));
        } else if let Some(&Reverse(smallest)) = heap.peek() {
            if (size, id) > smallest {
                heap.pop();
                heap.push(Reverse((size, id)));
            }
        }
    }

    let mut top: Vec<(u64, EntryId)> = heap.into_iter().map(|Reverse(pair)| pair).collect();
    top.sort_unstable_by(|a, b| b.0.cmp(&a.0).then(a.1.cmp(&b.1)));
    top.into_iter().map(|(_, id)| id).collect()
}

/// Bounded cache for resolved paths. Path computation is O(depth); the cache makes repeated
/// lookups (table rendering, CSV export of top rows) O(1) amortized.
pub struct PathCache {
    map: HashMap<EntryId, Box<str>>,
    capacity: usize,
}

impl PathCache {
    pub fn new(capacity: usize) -> Self {
        Self {
            map: HashMap::new(),
            capacity: capacity.max(1),
        }
    }

    pub fn len(&self) -> usize {
        self.map.len()
    }

    pub fn is_empty(&self) -> bool {
        self.map.is_empty()
    }

    pub fn path_of(&mut self, result: &ScanResult, id: EntryId) -> String {
        if let Some(hit) = self.map.get(&id) {
            return hit.to_string();
        }

        // Walk up until we hit a cached ancestor (or the root), then extend downward and
        // cache every step. The cached ancestor itself is already part of `base`.
        let mut chain: Vec<EntryId> = Vec::new();
        let mut cur = id;
        let mut base = loop {
            if let Some(hit) = self.map.get(&cur) {
                break hit.to_string();
            }
            if cur == result.root {
                break result.root_path.clone();
            }
            chain.push(cur);
            match result.entries[cur as usize].parent {
                Some(parent) => cur = parent,
                None => break result.root_path.clone(),
            }
        };

        let sep = std::path::MAIN_SEPARATOR;
        for &cid in chain.iter().rev() {
            if !base.ends_with(['\\', '/']) {
                base.push(sep);
            }
            base.push_str(&result.entries[cid as usize].name);
            self.insert(cid, &base);
        }
        self.insert(result.root, &result.root_path);
        base
    }

    fn insert(&mut self, id: EntryId, path: &str) {
        if self.map.len() >= self.capacity {
            self.map.clear();
        }
        self.map.insert(id, path.into());
    }
}
