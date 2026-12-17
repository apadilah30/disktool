//! Developer tasks. Run via `cargo xtask <command>`.
//!
//! Commands:
//!   fixture <dir>   Create a deterministic sample tree for manual scans and benchmarks.

use std::fs;
use std::path::Path;

struct Stats {
    files: u64,
    dirs: u64,
    bytes: u64,
}

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    match args.first().map(String::as_str) {
        Some("fixture") => {
            let Some(dir) = args.get(1) else {
                eprintln!("usage: cargo xtask fixture <dir>");
                std::process::exit(2);
            };
            if let Err(err) = fixture(Path::new(dir)) {
                eprintln!("error: {err}");
                std::process::exit(1);
            }
        }
        _ => {
            eprintln!("usage: cargo xtask fixture <dir>");
            std::process::exit(2);
        }
    }
}

fn fixture(root: &Path) -> std::io::Result<()> {
    if root.exists() {
        fs::remove_dir_all(root)?;
    }
    fs::create_dir_all(root)?;
    let mut stats = Stats {
        files: 0,
        dirs: 0,
        bytes: 0,
    };

    // Photos: 12 months x 6 files x 8 KiB.
    for month in 1..=12 {
        for i in 0..6 {
            write(
                &root.join(format!("Media/2024/{month:02}/photo-{i:02}.jpg")),
                8 * 1024,
                &mut stats,
            )?;
        }
    }

    // A fake node_modules: 30 packages x 8 files x 1 KiB, plus nested scoped packages.
    for pkg in 0..30 {
        for f in 0..8 {
            write(
                &root.join(format!(
                    "Projects/web/node_modules/pkg-{pkg:02}/lib/file-{f}.js"
                )),
                1024,
                &mut stats,
            )?;
        }
    }
    for scope in 0..3 {
        for pkg in 0..4 {
            for f in 0..5 {
                write(
                    &root.join(format!(
                        "Projects/web/node_modules/@scope{scope}/pkg-{pkg}/dist/index-{f}.js"
                    )),
                    2 * 1024,
                    &mut stats,
                )?;
            }
        }
    }

    // Documents: mixed sizes, unicode names, an empty file and an empty directory.
    for i in 0..20 {
        write(
            &root.join(format!("Documents/reports/laporan-{i:02}.pdf")),
            (i as u64 + 1) * 3 * 1024,
            &mut stats,
        )?;
    }
    write(&root.join("Documents/café/résumé.txt"), 16, &mut stats)?;
    write(&root.join("Documents/empty.txt"), 0, &mut stats)?;
    fs::create_dir_all(root.join("Documents/empty-folder"))?;
    stats.dirs += 1;

    // Backups: a few large files plus deep nesting.
    write(
        &root.join("Backups/laptop-2023/system.img"),
        6 * 1024 * 1024,
        &mut stats,
    )?;
    write(
        &root.join("Backups/laptop-2024/system.img"),
        8 * 1024 * 1024,
        &mut stats,
    )?;
    let mut deep = root.join("Backups/deep");
    for level in 0..24 {
        deep = deep.join(format!("level-{level:02}"));
    }
    write(&deep.join("leaf.bin"), 512, &mut stats)?;

    // Count directories deterministically by walking what we created.
    stats.dirs += count_dirs(root)?;
    println!(
        "fixture created at {}: {} files, {} dirs, {} bytes",
        root.display(),
        stats.files,
        stats.dirs,
        stats.bytes
    );
    Ok(())
}

fn write(path: &Path, size: u64, stats: &mut Stats) -> std::io::Result<()> {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent)?;
    }
    fs::write(path, vec![b'x'; size as usize])?;
    stats.files += 1;
    stats.bytes += size;
    Ok(())
}

fn count_dirs(root: &Path) -> std::io::Result<u64> {
    let mut count = 0;
    let mut stack = vec![root.to_path_buf()];
    while let Some(dir) = stack.pop() {
        for entry in fs::read_dir(&dir)? {
            let entry = entry?;
            if entry.file_type()?.is_dir() {
                count += 1;
                stack.push(entry.path());
            }
        }
    }
    Ok(count)
}
