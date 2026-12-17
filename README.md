# DiskTool

Pemindai ruang disk yang cepat, lokal, dan offline untuk Windows. Fase 1 mencakup mesin
pemindaian paralel, pembaca direktori Win32, ekspor CSV/JSON, CLI headless, dan aplikasi
desktop Tauri dengan treemap interaktif.

Belum ada telemetri, belum ada unggahan file, dan belum ada operasi destruktif.

## Fitur fase 1

- Pemindaian paralel (rayon) dengan hasil deterministik dan progres live.
- Pembaca direktori Windows berbasis `FindFirstFileExW` + `FIND_FIRST_EX_LARGE_FETCH`,
  mendukung path lebih dari `MAX_PATH` lewat prefix `\\?\`.
- Pohon hasil memakai arena `Vec<Entry>` + indeks; path tidak disimpan, sehingga volume
  berisi jutaan entri tetap hemat memori.
- Query: halaman anak folder, N terbesar (file/folder/anak folder), breadcrumb, cache path.
- Ekspor JSON (schema v1) dan CSV (satu baris per entri, diurutkan berdasarkan ukuran).
- Aplikasi desktop: pemilih volume, progres, treemap squarified yang bisa di-drill-down,
  daftar folder/file terbesar, detail item, buka di Explorer, ekspor.
- Tidak pernah membuka file saat memindai, jadi placeholder OneDrive tidak terunduh.
- Reparse point / junction tidak diikuti, jadi tidak ada loop.

## Struktur

```
crates/disk-core      model arena, mesin scan, agregasi, query (OS-agnostic)
crates/disk-platform  volume enumeration + pembaca direktori cepat (Windows)
crates/disk-report    ekspor JSON/CSV schema v1
crates/disk-cli       binary `disktool` (volumes, scan, bench)
apps/desktop          Tauri v2 + React/TypeScript
xtask                 generator fixture deterministik
```

Aturan dependensi: `desktop → core + platform + report`, `cli → core + platform + report`,
dan `disk-core` tidak pernah bergantung pada `disk-platform` maupun Tauri.

## Menjalankan

Prasyarat: Rust stable (MSVC), Node 22+, WebView2 (sudah ada di Windows 10/11).

```powershell
# CLI
cargo run --release -p disk-cli -- volumes
cargo run --release -p disk-cli -- scan --root C:\Users --top 15 --csv scan.csv
cargo run --release -p disk-cli -- bench --root C:\Windows\System32 --iterations 3

# Fixture deterministik untuk uji manual / benchmark
cargo xtask fixture .\target\fixture

# Desktop (dev)
cd apps/desktop
npm install
npm run tauri dev

# Desktop (build installer)
npm run tauri build
```

Tanpa hak admin, folder yang tidak bisa dibaca dilewati dan dihitung sebagai error
(detailnya dibatasi 10.000 entri pertama, totalnya tetap dihitung semua).

## Format ekspor

JSON:

```json
{
  "schema_version": 1,
  "scan": {
    "root": 0,
    "root_path": "C:\\",
    "entries": [
      {
        "parent": null,
        "first_child": 1,
        "next_sibling": null,
        "name": "C:\\",
        "kind": "dir",
        "logical_size": 0,
        "allocated_size": 0,
        "mtime_unix": 0,
        "attrs": "",
        "flags": ""
      }
    ],
    "subtree_size": [123],
    "volume": { "mount_point": "C:\\", "label": "", "fs": "NTFS" },
    "totals": { "files": 1, "dirs": 1, "bytes": 123, "errors": 0 },
    "errors": [],
    "duration_ms": 42,
    "cancelled": false
  }
}
```

CSV (schema v1) memakai kolom:
`path,kind,logical_size,subtree_size,mtime_unix,attrs,flags`.
`attrs` dan `flags` adalah bitmask: attrs `HIDDEN=1 SYSTEM=2 REPARSE=4 READONLY=8`;
flags `HARD_LINK_DUP=1 RECALL_ON_ACCESS=2 ERROR=4`.

## Catatan performa (jujur)

- `FastDirReader` dan `StdDirReader` kira-kira setara di mesin uji: `std::fs::read_dir`
  di Rust modern sudah memakai `FindFirstFileExW` dengan flag yang mirip. Keunggulan
  utama pembaca kita adalah dukungan path panjang, bukan kecepatan mentah.
- Lingkungan uji saat ini sangat bising (best-of-N berkisar 0,9x–1,5x). Gunakan
  `disktool bench` di mesin target sebelum mengklaim angka.
- Jalur cepat berikutnya adalah parser `$MFT` (fase 4). Itu yang bisa memberi lompatan
  besar seperti WizTree, tetapi butuh hak admin dan penanganan NTFS yang hati-hati.

## Batasan fase 1

- `allocated_size` saat ini sama dengan `logical_size` (butuh `GetCompressedFileSizeW`
  per file; dijadwalkan fase 1b).
- Hardlink belum di-dedupe (field `HARD_LINK_DUP` sudah disiapkan).
- Partisi read-only (peta partisi) dan health/SMART menyusul di fase 3.
- Cleanup belum ada. Fase 2 akan menambahkan rule engine dengan dry-run + Recycle Bin.
- Hanya Windows yang punya implementasi platform penuh; crate lain tetap bisa dibangun
  dan dites di Linux lewat fallback `std`.

## Testing

```powershell
cargo test --workspace
cargo clippy --workspace --all-targets -- -D warnings
cd apps/desktop; npm run build
```

Snapshot hasil scan ada di `crates/disk-core/tests/snapshots/scan_golden.json`. Set
`UPDATE_SNAPSHOT=1` saat memang ingin memperbarui snapshot.

## Roadmap

1. **Fase 1b** — allocated size, dedupe hardlink, kolom tambahan di UI.
2. **Fase 2** — cleanup engine (dry-run, Recycle Bin, log undo), deteksi duplikat `blake3`,
   file besar/tua.
3. **Fase 3** — health disk (`Get-PhysicalDisk`, `Get-StorageReliabilityCounter`),
   riwayat suhu/wear, peta partisi read-only.
4. **Fase 4** — mode `$MFT` opsional untuk kecepatan ekstrem (butuh admin).

## Lisensi

MIT. Lihat `LICENSE`.
