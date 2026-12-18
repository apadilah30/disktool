//! Phase 2 CLI: declarative cleanup, Recycle Bin history/restore, duplicate finder, and
//! large/old file insights.

use std::fs;
use std::io::{BufWriter, IsTerminal, Write};
use std::path::{Path, PathBuf};

use clap::{Args, Subcommand, ValueEnum};
use disk_clean::{
    apply_items, build_plan, default_journal_path, find_duplicates, large_files, now_unix,
    old_files, restore_items, utc_stamp, ApplyOptions, CleanupItem, CleanupPlan, DupesOptions,
    FileInsight, ItemState, Journal, Rule, RuleSet, RuleTarget,
};
use disk_core::{DirReader, ScanResult};
use disk_platform::FastDirReader;
use serde::Serialize;

use crate::{format_bytes, group_digits, scan_tree};

#[derive(Clone, Copy, Debug, ValueEnum)]
pub(crate) enum OutputFormat {
    Text,
    Json,
}

#[derive(Args)]
pub(crate) struct CleanArgs {
    #[command(subcommand)]
    command: CleanCommand,
}

#[derive(Subcommand)]
enum CleanCommand {
    /// List cleanup rules (built-in, or from a JSON rule file)
    Rules(RulesArgs),
    /// Dry-run: show what would be moved to the Recycle Bin, changing nothing
    Plan(PlanArgs),
    /// Move the planned items to the Recycle Bin (needs --yes or interactive confirmation)
    Apply(ApplyArgs),
    /// Show cleanup history from the audit journal
    Log(LogArgs),
    /// Restore items from the Recycle Bin using the audit journal
    Restore(RestoreArgs),
}

#[derive(Args)]
struct RulesArgs {
    /// Read rules from this JSON file instead of the built-in pack
    #[arg(long)]
    rules: Option<PathBuf>,
    /// Output format
    #[arg(long, value_enum, default_value_t = OutputFormat::Text)]
    format: OutputFormat,
}

#[derive(Args)]
struct PlanArgs {
    /// Root directory to scan
    #[arg(long)]
    root: PathBuf,
    /// JSON rule pack file (replaces the built-in rules)
    #[arg(long)]
    rules: Option<PathBuf>,
    /// Only use this rule id (repeatable)
    #[arg(long = "rule")]
    rule: Vec<String>,
    /// How many items to list, largest first (0 lists every item)
    #[arg(long, default_value_t = 30)]
    top: usize,
    /// Write the full plan as JSON to this file
    #[arg(long)]
    json: Option<PathBuf>,
    /// Worker threads (default: all cores)
    #[arg(long)]
    threads: Option<usize>,
}

#[derive(Args)]
struct ApplyArgs {
    /// Root directory to scan
    #[arg(long)]
    root: PathBuf,
    /// JSON rule pack file (replaces the built-in rules)
    #[arg(long)]
    rules: Option<PathBuf>,
    /// Only use this rule id (repeatable)
    #[arg(long = "rule")]
    rule: Vec<String>,
    /// How many items to preview before applying (0 lists every item)
    #[arg(long, default_value_t = 20)]
    top: usize,
    /// Skip the interactive confirmation prompt
    #[arg(long)]
    yes: bool,
    /// Audit journal path (default: per-user disktool data folder)
    #[arg(long)]
    journal: Option<PathBuf>,
    /// Write the apply report as JSON to this file
    #[arg(long)]
    json: Option<PathBuf>,
    /// Worker threads (default: all cores)
    #[arg(long)]
    threads: Option<usize>,
}

#[derive(Args)]
struct LogArgs {
    /// Audit journal path (default: per-user disktool data folder)
    #[arg(long)]
    journal: Option<PathBuf>,
    /// Output format
    #[arg(long, value_enum, default_value_t = OutputFormat::Text)]
    format: OutputFormat,
}

#[derive(Args)]
struct RestoreArgs {
    /// Batch id to restore from (default: most recent batch with trashed items)
    #[arg(long)]
    batch: Option<String>,
    /// Restore only this item id within the batch (repeatable; default: all trashed items)
    #[arg(long = "item")]
    item: Vec<u32>,
    /// Audit journal path (default: per-user disktool data folder)
    #[arg(long)]
    journal: Option<PathBuf>,
    /// Write the restore report as JSON to this file
    #[arg(long)]
    json: Option<PathBuf>,
}

#[derive(Args)]
pub(crate) struct DupesArgs {
    /// Root directory to scan
    #[arg(long)]
    root: PathBuf,
    /// Minimum file size (e.g. 1MiB, 500KiB, 1048576)
    #[arg(long, default_value = "1MiB")]
    min_size: String,
    /// Maximum groups to list, largest win first (0 lists every group)
    #[arg(long, default_value_t = 20)]
    top: usize,
    /// Write the full report as JSON to this file
    #[arg(long)]
    json: Option<PathBuf>,
    /// Worker threads for hashing (default: all cores)
    #[arg(long)]
    threads: Option<usize>,
}

#[derive(Args)]
pub(crate) struct LargeArgs {
    /// Root directory to scan
    #[arg(long)]
    root: PathBuf,
    /// Minimum file size (e.g. 100MiB, 1GiB, 1048576)
    #[arg(long, default_value = "100MiB")]
    min_size: String,
    /// How many files to list (0 lists every matching file)
    #[arg(long, default_value_t = 20)]
    top: usize,
    /// Write the result as JSON to this file
    #[arg(long)]
    json: Option<PathBuf>,
    /// Worker threads (default: all cores)
    #[arg(long)]
    threads: Option<usize>,
}

#[derive(Args)]
pub(crate) struct OldArgs {
    /// Root directory to scan
    #[arg(long)]
    root: PathBuf,
    /// Minimum age in days
    #[arg(long, default_value_t = 365)]
    older_than_days: u32,
    /// Minimum file size (e.g. 10MiB, 500KiB, 1048576)
    #[arg(long, default_value = "10MiB")]
    min_size: String,
    /// How many files to list, oldest first (0 lists every matching file)
    #[arg(long, default_value_t = 20)]
    top: usize,
    /// Write the result as JSON to this file
    #[arg(long)]
    json: Option<PathBuf>,
    /// Worker threads (default: all cores)
    #[arg(long)]
    threads: Option<usize>,
}

pub(crate) fn run(args: CleanArgs) -> Result<(), String> {
    match args.command {
        CleanCommand::Rules(a) => run_rules(a),
        CleanCommand::Plan(a) => run_plan(a),
        CleanCommand::Apply(a) => run_apply(a),
        CleanCommand::Log(a) => run_log(a),
        CleanCommand::Restore(a) => run_restore(a),
    }
}

fn scan_fast(root: &Path, threads: Option<usize>) -> Result<ScanResult, String> {
    let reader: &dyn DirReader = &FastDirReader;
    scan_tree(root, reader, threads)
}

fn load_rules(file: Option<&Path>, only: &[String]) -> Result<RuleSet, String> {
    let base = match file {
        Some(path) => {
            let text = fs::read_to_string(path)
                .map_err(|e| format!("cannot read rules {}: {e}", path.display()))?;
            RuleSet::from_json_str(&text).map_err(|e| format!("{}: {e}", path.display()))?
        }
        None => RuleSet::builtin(),
    };
    base.only_ids(only)
}

fn write_json_file<T: Serialize>(path: &Path, value: &T, what: &str) -> Result<(), String> {
    let file = fs::File::create(path).map_err(|e| format!("create {}: {e}", path.display()))?;
    let mut writer = BufWriter::new(file);
    serde_json::to_writer_pretty(&mut writer, value)
        .map_err(|e| format!("write {what} JSON: {e}"))?;
    writer
        .write_all(b"\n")
        .map_err(|e| format!("write {what} JSON: {e}"))?;
    writer
        .flush()
        .map_err(|e| format!("write {what} JSON: {e}"))?;
    println!("{what} JSON written to {}", path.display());
    Ok(())
}

/// `YYYYMMDD-HHMMSS` -> `YYYY-MM-DD HH:MM:SS UTC`.
fn format_utc(unix_secs: u64) -> String {
    let s = utc_stamp(unix_secs);
    if s.len() == 15 {
        format!(
            "{}-{}-{} {}:{}:{} UTC",
            &s[0..4],
            &s[4..6],
            &s[6..8],
            &s[9..11],
            &s[11..13],
            &s[13..15]
        )
    } else {
        s
    }
}

fn format_utc_signed(unix_secs: i64) -> String {
    if unix_secs <= 0 {
        "unknown time".into()
    } else {
        format_utc(unix_secs as u64)
    }
}

/// Parses human sizes like `10MiB`, `2 GB`, `500k`, `1048576` (binary multiples, 1024-based).
pub(crate) fn parse_byte_size(input: &str) -> Result<u64, String> {
    let cleaned: String = input
        .trim()
        .chars()
        .filter(|c| !c.is_whitespace() && *c != '_')
        .collect::<String>()
        .to_ascii_lowercase();
    if cleaned.is_empty() {
        return Err("empty size value (examples: 10MiB, 500KiB, 1048576)".into());
    }
    let split = cleaned
        .find(|c: char| c.is_ascii_alphabetic())
        .unwrap_or(cleaned.len());
    let (number, unit) = cleaned.split_at(split);
    if number.is_empty() {
        return Err(format!("invalid size '{input}': missing number"));
    }
    let multiplier: u64 = match unit {
        "" | "b" => 1,
        "k" | "kb" | "kib" => 1024,
        "m" | "mb" | "mib" => 1024 * 1024,
        "g" | "gb" | "gib" => 1024 * 1024 * 1024,
        "t" | "tb" | "tib" => 1024u64 * 1024 * 1024 * 1024,
        _ => {
            return Err(format!(
                "invalid size unit '{unit}' in '{input}' (use B, KiB, MiB, GiB, or TiB)"
            ))
        }
    };
    let value: f64 = number
        .parse()
        .map_err(|_| format!("invalid size '{input}': '{number}' is not a number"))?;
    if !value.is_finite() || value < 0.0 {
        return Err(format!("invalid size '{input}'"));
    }
    let bytes = value * multiplier as f64;
    if bytes > u64::MAX as f64 {
        return Err(format!("size '{input}' is too large"));
    }
    Ok(bytes.round() as u64)
}

fn describe_criteria(rule: &Rule) -> String {
    let mut parts = Vec::new();
    if !rule.path_globs.is_empty() {
        parts.push(format!("path_globs={}", rule.path_globs.join(",")));
    }
    if !rule.names.is_empty() {
        parts.push(format!("names={}", rule.names.join(",")));
    }
    if !rule.extensions.is_empty() {
        parts.push(format!("extensions={}", rule.extensions.join(",")));
    }
    if !rule.parent_names.is_empty() {
        parts.push(format!("parent_names={}", rule.parent_names.join(",")));
    }
    if rule.min_size_bytes > 0 {
        parts.push(format!("min_size>= {}", format_bytes(rule.min_size_bytes)));
    }
    if rule.min_age_days > 0 {
        parts.push(format!("min_age>= {}d", rule.min_age_days));
    }
    if !rule.skip_hidden {
        parts.push("include_hidden".into());
    }
    if !rule.skip_system {
        parts.push("include_system".into());
    }
    parts.join("; ")
}

fn run_rules(args: RulesArgs) -> Result<(), String> {
    let rules = load_rules(args.rules.as_deref(), &[])?;
    match args.format {
        OutputFormat::Json => {
            println!("{}", rules.to_json_pretty());
        }
        OutputFormat::Text => {
            let source = match &args.rules {
                Some(path) => format!(
                    "Rules from {} (schema v{})",
                    path.display(),
                    rules.schema_version
                ),
                None => format!("Built-in cleanup rules (schema v{})", rules.schema_version),
            };
            println!("{source} — {} rule(s)", rules.rules.len());
            for rule in &rules.rules {
                let target = match rule.target {
                    RuleTarget::Files => "files",
                    RuleTarget::Dirs => "dirs ",
                };
                println!(
                    "\n  {}  [{}]  {}{}",
                    rule.id,
                    target,
                    rule.name,
                    if rule.enabled { "" } else { "  (disabled)" }
                );
                if !rule.description.is_empty() {
                    println!("      {}", rule.description);
                }
                println!("      criteria: {}", describe_criteria(rule));
            }
            println!(
                "\nSafety: reparse points/symlinks, cloud placeholders, unreadable entries, and \
                 the scan root are never proposed."
            );
        }
    }
    Ok(())
}

fn print_plan_summary(plan: &CleanupPlan) {
    println!("Cleanup plan (dry-run) for {}", plan.root_path);
    println!(
        "  {} items, {} ({} files){}",
        group_digits(plan.total_items as u64),
        format_bytes(plan.total_bytes),
        group_digits(plan.total_files),
        if plan.total_items == 0 {
            " — nothing matched the rules"
        } else {
            " — nothing has been changed"
        }
    );
    if plan.total_items == 0 {
        return;
    }
    println!("\nBy rule:");
    for s in &plan.summary {
        println!(
            "  {:<22} {:>12}  {:>6} items  {}",
            s.rule_id,
            format_bytes(s.bytes),
            s.items,
            s.rule_name
        );
    }
}

fn print_plan_items(plan: &CleanupPlan, top: usize) {
    let mut items: Vec<&CleanupItem> = plan.items.iter().collect();
    items.sort_by(|a, b| {
        b.size
            .cmp(&a.size)
            .then(a.relative_path.cmp(&b.relative_path))
    });
    let shown = if top == 0 {
        items.len()
    } else {
        items.len().min(top)
    };
    println!(
        "\nItems (largest first, showing {} of {}):",
        group_digits(shown as u64),
        group_digits(items.len() as u64)
    );
    for item in items.iter().take(shown) {
        println!(
            "  {:>12}  {:<22} {:<4} {}",
            format_bytes(item.size),
            item.rule_id,
            item.kind.as_str(),
            item.relative_path
        );
    }
    if shown < items.len() {
        println!(
            "  ... and {} more (use --top 0 to list all)",
            group_digits((items.len() - shown) as u64)
        );
    }
}

fn run_plan(args: PlanArgs) -> Result<(), String> {
    let rules = load_rules(args.rules.as_deref(), &args.rule)?;
    let scan = scan_fast(&args.root, args.threads)?;
    let plan = build_plan(&scan, &rules, now_unix());

    print_plan_summary(&plan);
    if plan.total_items > 0 {
        print_plan_items(&plan, args.top);
    }
    if let Some(path) = &args.json {
        write_json_file(path, &plan, "Plan")?;
    }
    Ok(())
}

fn confirm_apply(items: usize, bytes: u64) -> Result<(), String> {
    let stdin = std::io::stdin();
    if !stdin.is_terminal() {
        return Err(
            "refusing to move items without confirmation: pass --yes for non-interactive use"
                .into(),
        );
    }
    print!(
        "\nMove {items} item(s) ({}) to the Recycle Bin? Type YES to continue: ",
        format_bytes(bytes)
    );
    let _ = std::io::stdout().flush();
    let mut line = String::new();
    stdin
        .read_line(&mut line)
        .map_err(|e| format!("read confirmation: {e}"))?;
    let answer = line.trim().to_ascii_lowercase();
    if matches!(answer.as_str(), "yes" | "y" | "ya") {
        Ok(())
    } else {
        Err("aborted: nothing was moved".into())
    }
}

fn run_apply(args: ApplyArgs) -> Result<(), String> {
    let rules = load_rules(args.rules.as_deref(), &args.rule)?;
    let scan = scan_fast(&args.root, args.threads)?;
    let plan = build_plan(&scan, &rules, now_unix());

    print_plan_summary(&plan);
    if plan.total_items == 0 {
        return Ok(());
    }
    print_plan_items(&plan, args.top);

    if !args.yes {
        confirm_apply(plan.total_items, plan.total_bytes)?;
    }

    let journal_path = args.journal.clone().unwrap_or_else(default_journal_path);
    let sink = disk_platform::default_trash_sink();
    let options = ApplyOptions::default();
    let report = apply_items(
        &plan,
        &plan.items,
        sink.as_ref(),
        &Journal::new(&journal_path),
        &options,
    )?;

    println!(
        "\nBatch {}: {} item(s) ({}) moved to the Recycle Bin in {} ms",
        report.batch_id,
        group_digits(report.trashed_count as u64),
        format_bytes(report.trashed_bytes),
        report.duration_ms
    );
    println!("Journal: {}", journal_path.display());
    println!(
        "Undo with: disktool clean restore --batch {}",
        report.batch_id
    );
    for f in &report.failed {
        println!("  ! #{} {}: {}", f.item_id, f.path, f.error);
    }
    if report.failed_count > 0 {
        println!(
            "  {} item(s) failed and were left untouched.",
            report.failed_count
        );
    }
    if let Some(path) = &args.json {
        write_json_file(path, &report, "Apply report")?;
    }
    if report.failed_count > 0 {
        return Err(format!(
            "{} item(s) could not be cleaned",
            report.failed_count
        ));
    }
    Ok(())
}

fn run_log(args: LogArgs) -> Result<(), String> {
    let path = args.journal.unwrap_or_else(default_journal_path);
    let journal = Journal::new(&path);
    let batches = journal.batches_newest_first()?;

    match args.format {
        OutputFormat::Json => {
            let json = serde_json::to_string_pretty(&batches)
                .map_err(|e| format!("serialize journal: {e}"))?;
            println!("{json}");
        }
        OutputFormat::Text => {
            println!("Journal: {}", path.display());
            if batches.is_empty() {
                println!("No cleanup history yet.");
                return Ok(());
            }
            println!("{} batch(es), newest first (times in UTC)", batches.len());
            for b in &batches {
                println!(
                    "\nBatch {}  {}  root {}",
                    b.batch_id,
                    format_utc(b.started_at_unix),
                    b.root_path
                );
                println!(
                    "  planned {} item(s) / {}; in Recycle Bin: {} ({}) · restored: {} · failed: {}",
                    b.planned_items,
                    format_bytes(b.planned_bytes),
                    b.trashed_count(),
                    format_bytes(b.trashed_bytes()),
                    b.restored_count(),
                    b.failed_count()
                );
                for item in &b.items {
                    let state = match item.state {
                        ItemState::Trashed => "in bin  ",
                        ItemState::Restored => "restored",
                        ItemState::Failed => "failed  ",
                    };
                    println!(
                        "  #{:<3} {} {:>12}  {:<22} {}",
                        item.item_id,
                        state,
                        format_bytes(item.size),
                        item.rule_id,
                        item.original_path
                    );
                    if let Some(err) = &item.error {
                        println!("        error: {err}");
                    }
                }
            }
        }
    }
    Ok(())
}

fn run_restore(args: RestoreArgs) -> Result<(), String> {
    let journal_path = args.journal.unwrap_or_else(default_journal_path);
    let sink = disk_platform::default_trash_sink();
    let ids = if args.item.is_empty() {
        None
    } else {
        Some(args.item.as_slice())
    };
    let report = restore_items(
        &journal_path,
        args.batch.as_deref(),
        ids,
        sink.as_ref(),
        now_unix(),
    )?;

    let total = report.restored_count + report.failed_count;
    println!(
        "Batch {}: restored {} of {} item(s) ({}).",
        report.batch_id,
        report.restored_count,
        total,
        format_bytes(report.restored_bytes)
    );
    for r in &report.restored {
        println!(
            "  + #{:<3} {:>12}  {}",
            r.item_id,
            format_bytes(r.size),
            r.path
        );
    }
    for f in &report.failed {
        println!("  ! #{:<3} {}: {}", f.item_id, f.path, f.error);
    }
    if let Some(path) = &args.json {
        write_json_file(path, &report, "Restore report")?;
    }
    if report.failed_count > 0 {
        return Err(format!(
            "{} item(s) could not be restored (still in the Recycle Bin; see above)",
            report.failed_count
        ));
    }
    Ok(())
}

pub(crate) fn run_dupes(args: DupesArgs) -> Result<(), String> {
    let min_size = parse_byte_size(&args.min_size)?;
    let scan = scan_fast(&args.root, args.threads)?;
    let opts = DupesOptions {
        min_size,
        max_groups: if args.top == 0 { None } else { Some(args.top) },
        threads: args.threads,
        ..DupesOptions::default()
    };
    let report = find_duplicates(&scan, &opts);

    println!(
        "Duplicate files in {} (size >= {})",
        scan.root_path,
        format_bytes(min_size)
    );
    println!(
        "  {} group(s), {} file(s), {} reclaimable — {} hash pass(es), read {}, {:.2} s",
        group_digits(report.total_groups as u64),
        group_digits(report.total_files as u64),
        format_bytes(report.total_wasted_bytes),
        group_digits(report.files_hashed as u64),
        format_bytes(report.bytes_read),
        report.duration_ms as f64 / 1000.0
    );
    if report.errors > 0 {
        println!(
            "  {} file(s) skipped (vanished, changed size, or unreadable):",
            report.errors
        );
        for e in report.error_samples.iter().take(5) {
            println!("    ! {e}");
        }
    }
    if report.groups.is_empty() {
        println!("\nNo duplicate files found.");
        return Ok(());
    }

    for (i, g) in report.groups.iter().enumerate() {
        let short_hash: String = g.hash.chars().take(16).collect();
        println!(
            "\n{}. {} copies × {} — {} reclaimable  (blake3 {short_hash}…)",
            i + 1,
            g.files.len(),
            format_bytes(g.size),
            format_bytes(g.wasted_bytes)
        );
        for (j, f) in g.files.iter().enumerate() {
            let tag = if j == 0 { "keep" } else { "dup " };
            let note = if j == 0 { "  (oldest)" } else { "" };
            println!(
                "   {tag}  {}  {}{note}",
                format_utc_signed(f.mtime_unix),
                f.path
            );
        }
    }
    if report.truncated {
        println!(
            "\nShowing top {} of {} group(s) (use --top 0 for all).",
            report.groups.len(),
            report.total_groups
        );
    }
    if let Some(path) = &args.json {
        write_json_file(path, &report, "Duplicates report")?;
    }
    Ok(())
}

fn print_insights(files: &[FileInsight]) {
    if files.is_empty() {
        println!("\nNo files matched.");
        return;
    }
    for f in files {
        println!(
            "  {:>12}  {}  {}",
            format_bytes(f.size),
            format_utc_signed(f.mtime_unix),
            f.path
        );
    }
}

pub(crate) fn run_large(args: LargeArgs) -> Result<(), String> {
    let min_size = parse_byte_size(&args.min_size)?;
    let scan = scan_fast(&args.root, args.threads)?;
    let limit = if args.top == 0 {
        scan.entries.len()
    } else {
        args.top
    };
    let files = large_files(&scan, min_size, limit);

    println!(
        "Largest files in {} (size >= {}, showing {})",
        scan.root_path,
        format_bytes(min_size),
        files.len()
    );
    print_insights(&files);
    if let Some(path) = &args.json {
        write_json_file(path, &files, "Large files")?;
    }
    Ok(())
}

pub(crate) fn run_old(args: OldArgs) -> Result<(), String> {
    let min_size = parse_byte_size(&args.min_size)?;
    let scan = scan_fast(&args.root, args.threads)?;
    let now = now_unix();
    let cutoff = now.saturating_sub(u64::from(args.older_than_days) * 86_400) as i64;
    let limit = if args.top == 0 {
        scan.entries.len()
    } else {
        args.top
    };
    let files = old_files(&scan, cutoff, min_size, limit);

    println!(
        "Oldest files in {} (older than {} day(s), size >= {}, showing {})",
        scan.root_path,
        args.older_than_days,
        format_bytes(min_size),
        files.len()
    );
    print_insights(&files);
    if let Some(path) = &args.json {
        write_json_file(path, &files, "Old files")?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn byte_size_parser_handles_units_and_plain_numbers() {
        assert_eq!(parse_byte_size("1024").unwrap(), 1024);
        assert_eq!(parse_byte_size("0").unwrap(), 0);
        assert_eq!(parse_byte_size("512B").unwrap(), 512);
        assert_eq!(parse_byte_size("10KiB").unwrap(), 10 * 1024);
        assert_eq!(parse_byte_size("10 KB").unwrap(), 10 * 1024);
        assert_eq!(parse_byte_size("1.5MiB").unwrap(), 1024 * 1024 + 512 * 1024);
        assert_eq!(parse_byte_size(" 2 gb ").unwrap(), 2 * 1024 * 1024 * 1024);
        assert_eq!(parse_byte_size("1TiB").unwrap(), 1024u64.pow(4));
        assert_eq!(parse_byte_size("1_000").unwrap(), 1000);
        assert!(parse_byte_size("").is_err());
        assert!(parse_byte_size("MiB").is_err());
        assert!(parse_byte_size("10XB").is_err());
        assert!(parse_byte_size("-5").is_err());
        assert!(parse_byte_size("abc").is_err());
    }

    #[test]
    fn utc_formatting_is_human_readable() {
        assert_eq!(format_utc(1_797_523_509), "2026-12-17 16:05:09 UTC");
        assert_eq!(format_utc_signed(0), "unknown time");
    }
}
