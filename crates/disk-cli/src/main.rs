use std::fs::File;
use std::io::{BufWriter, IsTerminal, Write};
use std::path::{Path, PathBuf};
use std::process::ExitCode;
use std::sync::atomic::AtomicBool;
use std::sync::Mutex;
use std::time::{Duration, Instant};

use clap::{Args, Parser, Subcommand, ValueEnum};
use disk_core::{scan, DirReader, PathCache, Progress, ScanOptions, ScanResult, StdDirReader};
use disk_platform::{volume_for_path, FastDirReader};
use disk_report::{to_csv, write_json};

mod clean;

#[derive(Parser)]
#[command(
    name = "disktool",
    version,
    about = "Fast disk usage scanner: see what is eating your drive"
)]
struct Cli {
    #[command(subcommand)]
    command: Commands,
}

#[derive(Subcommand)]
enum Commands {
    /// List mounted volumes with capacity and filesystem info
    Volumes,
    /// Scan a directory tree and report the biggest folders and files
    Scan(ScanArgs),
    /// Compare the platform-fast reader against the portable std reader
    Bench(BenchArgs),
    /// Cleanup: rules, dry-run plan, apply to Recycle Bin, history log, restore
    Clean(clean::CleanArgs),
    /// Find duplicate files by content (BLAKE3)
    Dupes(clean::DupesArgs),
    /// List the largest files under a root
    Large(clean::LargeArgs),
    /// List old files under a root
    Old(clean::OldArgs),
}

#[derive(Clone, Copy, Debug, ValueEnum)]
enum ReaderKind {
    Fast,
    Std,
}

#[derive(Args)]
struct ScanArgs {
    /// Root directory to scan
    #[arg(long)]
    root: PathBuf,
    /// How many top folders/files to print (0 disables the lists)
    #[arg(long, default_value_t = 15)]
    top: usize,
    /// Write the full scan result as JSON (schema v1) to this file
    #[arg(long)]
    json: Option<PathBuf>,
    /// Write every entry as CSV, sorted by size, to this file
    #[arg(long)]
    csv: Option<PathBuf>,
    /// Worker threads (default: all cores)
    #[arg(long)]
    threads: Option<usize>,
    /// Directory reader backend
    #[arg(long, value_enum, default_value_t = ReaderKind::Fast)]
    reader: ReaderKind,
}

#[derive(Args)]
struct BenchArgs {
    /// Directory to benchmark
    #[arg(long, default_value = ".")]
    root: PathBuf,
    /// Timed scans per reader
    #[arg(long, default_value_t = 2)]
    iterations: u32,
    /// Worker threads (default: all cores)
    #[arg(long)]
    threads: Option<usize>,
}

fn main() -> ExitCode {
    let cli = Cli::parse();
    match run(cli) {
        Ok(()) => ExitCode::SUCCESS,
        Err(message) => {
            eprintln!("error: {message}");
            ExitCode::FAILURE
        }
    }
}

fn run(cli: Cli) -> Result<(), String> {
    match cli.command {
        Commands::Volumes => {
            print_volumes();
            Ok(())
        }
        Commands::Scan(args) => run_scan(args),
        Commands::Bench(args) => run_bench(args),
        Commands::Clean(args) => clean::run(args),
        Commands::Dupes(args) => clean::run_dupes(args),
        Commands::Large(args) => clean::run_large(args),
        Commands::Old(args) => clean::run_old(args),
    }
}

pub(crate) fn format_bytes(bytes: u64) -> String {
    const UNITS: [&str; 5] = ["B", "KiB", "MiB", "GiB", "TiB"];
    let mut value = bytes as f64;
    let mut unit = 0;
    while value >= 1024.0 && unit < UNITS.len() - 1 {
        value /= 1024.0;
        unit += 1;
    }
    if unit == 0 {
        format!("{bytes} B")
    } else {
        format!("{value:.1} {}", UNITS[unit])
    }
}

fn print_volumes() {
    let volumes = disk_platform::list_volumes();
    if volumes.is_empty() {
        println!("No volumes reported on this platform.");
        return;
    }
    for v in volumes {
        let label = if v.label.is_empty() {
            "(no label)".to_string()
        } else {
            v.label.clone()
        };
        if v.ready && v.total_bytes > 0 {
            let used = v.total_bytes.saturating_sub(v.free_bytes);
            let pct = used as f64 / v.total_bytes as f64 * 100.0;
            println!(
                "{:<4} {:<8} {:<10} {:<20} {} free of {} ({:.1}% used)",
                v.mount_point,
                if v.fs.is_empty() { "?" } else { &v.fs },
                format!("{:?}", v.drive_type),
                format!("\"{label}\""),
                format_bytes(v.free_bytes),
                format_bytes(v.total_bytes),
                pct
            );
        } else {
            println!(
                "{:<4} {:<8} {:<10} {:<20} (not ready)",
                v.mount_point,
                if v.fs.is_empty() { "?" } else { &v.fs },
                format!("{:?}", v.drive_type),
                format!("\"{label}\"")
            );
        }
    }
}

/// Scans `root` with a live progress line on stderr (only when stderr is a terminal) and
/// fills in volume info. Shared by every command that needs a full scan.
pub(crate) fn scan_tree(
    root: &Path,
    reader: &dyn DirReader,
    threads: Option<usize>,
) -> Result<ScanResult, String> {
    let options = ScanOptions {
        threads,
        ..Default::default()
    };

    let progress_enabled = std::io::stderr().is_terminal();
    let last_print = Mutex::new(Instant::now() - Duration::from_secs(1));
    let on_progress = |p: Progress| {
        let Ok(mut last) = last_print.lock() else {
            return;
        };
        if progress_enabled && last.elapsed() >= Duration::from_millis(150) {
            *last = Instant::now();
            eprint!(
                "\r  scanning: {} files, {} dirs, {} so far   ",
                p.files,
                p.dirs,
                format_bytes(p.bytes)
            );
            let _ = std::io::stderr().flush();
        }
    };

    let cancel = AtomicBool::new(false);
    let mut result = scan(
        root,
        reader,
        &options,
        &cancel,
        if progress_enabled {
            Some(&on_progress)
        } else {
            None
        },
    );
    if progress_enabled {
        eprintln!("\r{:70}", "");
    }

    if result.totals.files == 0 && result.totals.dirs <= 1 && result.totals.errors > 0 {
        let reason = result
            .errors
            .first()
            .map(|e| e.message.clone())
            .unwrap_or_else(|| "unknown error".into());
        return Err(format!("cannot scan {}: {reason}", root.display()));
    }

    result.volume = volume_for_path(root);
    Ok(result)
}

fn run_scan(args: ScanArgs) -> Result<(), String> {
    let reader: &dyn DirReader = match args.reader {
        ReaderKind::Fast => &FastDirReader,
        ReaderKind::Std => &StdDirReader,
    };
    let result = scan_tree(&args.root, reader, args.threads)?;
    print_report(&result, args.top);

    if let Some(path) = &args.json {
        let file = File::create(path).map_err(|e| format!("create {}: {e}", path.display()))?;
        let mut writer = BufWriter::new(file);
        write_json(&result, &mut writer).map_err(|e| format!("write JSON: {e}"))?;
        writer.flush().map_err(|e| format!("write JSON: {e}"))?;
        println!("JSON written to {}", path.display());
    }
    if let Some(path) = &args.csv {
        let file = File::create(path).map_err(|e| format!("create {}: {e}", path.display()))?;
        let mut writer = BufWriter::new(file);
        to_csv(&result, &mut writer).map_err(|e| format!("write CSV: {e}"))?;
        writer.flush().map_err(|e| format!("write CSV: {e}"))?;
        println!(
            "CSV written to {} ({} rows)",
            path.display(),
            result.entries.len()
        );
    }
    Ok(())
}

fn print_report(result: &ScanResult, top: usize) {
    println!("Scan of {}", result.root_path);
    if let Some(v) = &result.volume {
        let label = if v.label.is_empty() {
            "(no label)"
        } else {
            &v.label
        };
        println!(
            "  volume {:<4} {} {:?} \"{}\"",
            v.mount_point, v.fs, v.drive_type, label
        );
    }
    println!(
        "  {} files, {} dirs, {} in {:.2} s{}",
        group_digits(result.totals.files),
        group_digits(result.totals.dirs),
        format_bytes(result.totals.bytes),
        result.duration_ms as f64 / 1000.0,
        if result.cancelled { " (cancelled)" } else { "" }
    );
    if result.totals.errors > 0 {
        println!(
            "  {} unreadable {} (first {} listed)",
            result.totals.errors,
            if result.totals.errors == 1 {
                "directory"
            } else {
                "directories"
            },
            result.errors.len().min(5)
        );
        for err in result.errors.iter().take(5) {
            println!("    ! {}: {}", err.path, err.message);
        }
    }

    if top == 0 {
        return;
    }
    let mut cache = PathCache::new(4096);

    println!("\nTop folders:");
    for id in result.top_dirs(top) {
        println!(
            "{:>12}  {}",
            format_bytes(result.subtree_size_of(id)),
            cache.path_of(result, id)
        );
    }

    println!("\nTop files:");
    for id in result.top_files(top) {
        println!(
            "{:>12}  {}",
            format_bytes(result.entry(id).logical_size),
            cache.path_of(result, id)
        );
    }
}

pub(crate) fn group_digits(n: u64) -> String {
    let s = n.to_string();
    let mut out = String::with_capacity(s.len() + s.len() / 3);
    for (i, ch) in s.chars().enumerate() {
        if i > 0 && (s.len() - i) % 3 == 0 {
            out.push(',');
        }
        out.push(ch);
    }
    out
}

fn fingerprint(result: &ScanResult) -> (u64, u64, u64, Vec<(String, u64, &'static str)>) {
    let mut cache = PathCache::new(1 << 16);
    let mut rows: Vec<(String, u64, &'static str)> = (0..result.entries.len() as u32)
        .map(|id| {
            let e = result.entry(id);
            (cache.path_of(result, id), e.logical_size, e.kind.as_str())
        })
        .collect();
    rows.sort();
    (
        result.totals.files,
        result.totals.dirs,
        result.totals.bytes,
        rows,
    )
}

fn run_bench(args: BenchArgs) -> Result<(), String> {
    let root: &Path = &args.root;
    let options = ScanOptions {
        threads: args.threads,
        ..Default::default()
    };
    let cancel = AtomicBool::new(false);
    let iterations = args.iterations.max(1) as usize;

    struct Outcome {
        label: &'static str,
        times_ms: Vec<f64>,
        fingerprint: (u64, u64, u64, Vec<(String, u64, &'static str)>),
        entry_count: usize,
    }

    let readers: [(&'static str, &dyn DirReader); 2] =
        [("std ", &StdDirReader), ("fast", &FastDirReader)];
    let mut outcomes = Vec::new();
    for (label, reader) in readers {
        let mut times = Vec::with_capacity(iterations);
        let mut last: Option<ScanResult> = None;
        for run in 0..iterations {
            let started = Instant::now();
            let res = scan(root, reader, &options, &cancel, None);
            let elapsed = started.elapsed().as_secs_f64() * 1000.0;
            if run == 0 {
                let _ = writeln!(std::io::stderr(), "  {label} warm-up run done");
            }
            times.push(elapsed);
            last = Some(res);
        }
        let res = last.expect("at least one iteration");
        let fingerprint = fingerprint(&res);
        outcomes.push(Outcome {
            label,
            times_ms: times,
            fingerprint,
            entry_count: res.entries.len(),
        });
    }

    let best = |o: &Outcome| o.times_ms.iter().cloned().fold(f64::INFINITY, f64::min);
    let first = &outcomes[0];
    println!(
        "Bench on {} ({} entries, {} files, {})",
        root.display(),
        group_digits(first.entry_count as u64),
        group_digits(first.fingerprint.0),
        format_bytes(first.fingerprint.2),
    );
    for o in &outcomes {
        let best_ms = best(o);
        println!(
            "  {} best {:>8.1} ms   all: {}",
            o.label,
            best_ms,
            o.times_ms
                .iter()
                .map(|t| format!("{t:.1}"))
                .collect::<Vec<_>>()
                .join(", ")
        );
    }
    let parity = outcomes[0].fingerprint == outcomes[1].fingerprint;
    println!(
        "  parity: {}",
        if parity {
            "OK (identical trees)"
        } else {
            "MISMATCH"
        }
    );
    if !parity {
        return Err("readers produced different results".into());
    }
    let speedup = best(&outcomes[0]) / best(&outcomes[1]).max(0.001);
    println!("  speedup (best): {speedup:.2}x");
    Ok(())
}
