//! Phase 2: safe, auditable cleanup.
//!
//! Everything here is OS-agnostic. Deciding what *could* be cleaned is a pure function of a
//! scan result plus a declarative rule set; executing that decision is delegated to a
//! [`TrashSink`] (on Windows the Recycle Bin, implemented in `disk-platform`). Nothing in
//! this crate ever permanently deletes user data — a sink may only move items somewhere
//! they can be restored from.
//!
//! Flow: [`build_plan`] (dry-run) → user picks items → [`apply_items`] moves them through a
//! sink and appends every step to a [`Journal`] → [`restore_items`] uses the same journal to
//! move them back.

pub mod apply;
pub mod dupes;
mod fsutil;
pub mod insights;
pub mod journal;
pub mod plan;
pub mod rules;
pub mod time;

pub use apply::{
    apply_items, restore_items, AppliedItem, ApplyFailure, ApplyOptions, ApplyReport,
    RestoreFailure, RestoreReport, RestoredItem, TrashSink,
};
pub use dupes::{find_duplicates, DupesOptions, DupesReport, DuplicateFile, DuplicateGroup};
pub use insights::{large_files, old_files, FileInsight};
pub use journal::{
    default_journal_path, new_batch_id, BatchView, ItemState, Journal, JournalEvent,
    JournalItemView, JOURNAL_SCHEMA_VERSION,
};
pub use plan::{build_plan, CleanupItem, CleanupPlan, RuleSummary};
pub use rules::{Rule, RuleSet, RuleTarget};
pub use time::{now_unix, utc_stamp};
