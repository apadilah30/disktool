# DiskTool

Pemindai ruang disk yang cepat, lokal, dan offline untuk Windows. Fase 1 mencakup mesin
pemindaian paralel, pembaca direktori Win32, ekspor CSV/JSON, CLI headless, dan aplikasi
desktop Tauri dengan treemap interaktif. Fase 2 menambahkan pembersihan berbasis aturan
dengan dry-run, Recycle Bin, jurnal audit yang bisa di-undo, deteksi duplikat BLAKE3, serta
daftar berkas besar dan tua.

Tidak ada telemetri dan tidak ada unggahan berkas. Pembersihan tidak pernah menghapus
permanen: item dipindahkan ke Recycle Bin dan setiap batch tercatat di jurnal lokal.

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

## Fitur fase 2

- Rule engine deklaratif: 9 aturan bawaan (`temp-files`, `office-lock-files`,
  `browser-cache`, `windows-temp`, `windows-update-cache`, `windows-old`, `crash-dumps`,
  `old-logs`, `old-installers`) dengan kriteria glob, ukuran minimum, dan umur minimum.
- Dry-run: `clean plan` dan panel desktop hanya menampilkan usulan, belum menyentuh apa pun.
- Eksekusi hanya lewat Recycle Bin Windows (`$Recycle.Bin`), lengkap dengan metadata `$I`
  sehingga item tetap bisa dipulihkan dari Explorer.
- Jurnal audit append-only (JSONL) per batch; `clean log` dan `clean restore` bisa
  mengembalikan seluruh batch atau item tertentu ke path aslinya.
- Deteksi duplikat isi dengan BLAKE3 (size bucket → hash sebagian → hash penuh), tanpa
  menghapus otomatis.
- Insight berkas besar dan berkas tua (ukuran + umur) untuk CLI dan desktop.
- Panel desktop "Pembersihan": checklist per aturan, konfirmasi sebelum eksekusi, ringkasan
  hasil, riwayat batch dengan tombol pulihkan, dan pencarian duplikat.

Aturan keamanan yang selalu berlaku: reparse point, placeholder cloud
(`RECALL_ON_ACCESS`), dan entri `ERROR` dilewati; root pemindaian tidak pernah diusulkan;
aturan tanpa kriteria ditolak; JSON aturan kustom menolak field tak dikenal.

## Struktur

```
crates/disk-core      model arena, mesin scan, agregasi, query (OS-agnostic)
crates/disk-platform  volume enumeration + pembaca direktori cepat + Recycle Bin (Windows)
crates/disk-clean     rule engine, apply/restore + jurnal, duplikat BLAKE3, insight
crates/disk-report    ekspor JSON/CSV schema v1
crates/disk-cli       binary `disktool` (volumes, scan, bench, clean, dupes, large, old)
apps/desktop          Tauri v2 + React/TypeScript
xtask                 generator fixture deterministik
```

Aturan dependensi: `desktop → core + platform + report + clean`,
`cli → core + platform + report + clean`, dan `disk-core` tidak pernah bergantung pada
`disk-platform` maupun Tauri. `disk-clean` hanya bergantung pada `disk-core` plus
`blake3`/`rayon`/`serde`, sehingga tetap bisa dites di Linux.

## Menjalankan

Prasyarat: Rust stable (MSVC), Node 22+, WebView2 (sudah ada di Windows 10/11).

```powershell
# CLI
cargo run --release -p disk-cli -- volumes
cargo run --release -p disk-cli -- scan --root C:\Users --top 15 --csv scan.csv
cargo run --release -p disk-cli -- bench --root C:\Windows\System32 --iterations 3

# Fase 2: pembersihan (dry-run dulu)
cargo run --release -p disk-cli -- clean rules
cargo run --release -p disk-cli -- clean plan --root C:\Users\Nama --top 30
cargo run --release -p disk-cli -- clean apply --root C:\Users\Nama --yes
cargo run --release -p disk-cli -- clean log
cargo run --release -p disk-cli -- clean restore --batch b-20260101-120000-abcd

# Insight: duplikat, berkas besar, berkas tua
cargo run --release -p disk-cli -- dupes --root C:\Users\Nama --min-size 1MiB
cargo run --release -p disk-cli -- large --root C:\Users\Nama --min-size 100MiB
cargo run --release -p disk-cli -- old --root C:\Users\Nama --older-than-days 365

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

## Pembersihan (fase 2)

`clean plan` menjalankan pemindaian lalu mencocokkan aturan bawaan; `clean apply`
memindahkan item terpilih ke Recycle Bin. Tanpa `--yes` di terminal non-interaktif,
perintah apply menolak berjalan; di terminal interaktif ia meminta konfirmasi `YES`.

```powershell
disktool clean rules --format json              # daftar aturan + kriterianya
disktool clean plan --root C:\Users\Nama        # dry-run, tidak menyentuh apa pun
disktool clean apply --root C:\Users\Nama --yes # pindah ke Recycle Bin
disktool clean log --format json                # isi jurnal audit
disktool clean restore --batch b-20260101-120000-abcd
disktool clean restore --batch <id> --item 3 --item 7
```

Jurnal audit ada di `%LOCALAPPDATA%\disktool\journal.jsonl` (Linux:
`$XDG_DATA_HOME/disktool/journal.jsonl`). Formatnya append-only JSONL; setiap event
mencatat batch, item, path asli, path di Recycle Bin, ukuran, dan waktu. Restore menolak
menimpa berkas yang sudah ada dan membuat folder induk bila perlu.

Aturan kustom bisa diberikan lewat `--rules <file>` (menggantikan aturan bawaan) atau
`--rule <id>` untuk memilih sebagian aturan bawaan:

```json
{
  "schema_version": 1,
  "rules": [
    {
      "id": "my-logs",
      "name": "Log aplikasi saya",
      "description": "Berkas .log lebih dari 30 hari di folder logs",
      "enabled": true,
      "target": "files",
      "path_globs": ["logs/**"],
      "extensions": ["log"],
      "min_size_bytes": 1048576,
      "min_age_days": 30
    }
  ]
}
```

`target` berisi `files` atau `dirs`. Kriteria pencocokan (`path_globs`, `names`,
`extensions`, `parent_names`) opsional satu per satu, tetapi minimal satu harus diisi —
aturan tanpa kriteria ditolak saat validasi, begitu pula field JSON yang tidak dikenal
(termasuk salah ketik). `min_size_bytes` dan `min_age_days` hanya mempersempit, bukan
kriteria tunggal yang sah.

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

## Batasan saat ini

- `allocated_size` saat ini sama dengan `logical_size` (butuh `GetCompressedFileSizeW`
  per file; dijadwalkan fase 1b).
- Hardlink belum di-dedupe (field `HARD_LINK_DUP` sudah disiapkan).
- Partisi read-only (peta partisi) dan health/SMART menyusul di fase 3.
- Pembersihan tidak pernah menghapus permanen dan tidak punya penjadwal otomatis; item
  selalu lewat Recycle Bin Windows, jadi placeholder cloud dan reparse point aman.
- Restore ke Recycle Bin memakai metadata `$I`/`$R`; bila metadata itu sudah dihapus dari
  luar, item tetap bisa dikembalikan manual dari Recycle Bin Windows.
- Desktop saat ini memakai aturan bawaan saja; aturan kustom lewat `--rules` baru tersedia
  di CLI.
- Hanya Windows yang punya implementasi platform penuh; crate lain tetap bisa dibangun
  dan dites di Linux lewat fallback `std` (Recycle Bin di non-Windows berupa folder
  karantina biasa).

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
2. **Fase 2** — selesai: cleanup engine (dry-run, Recycle Bin, log undo), deteksi duplikat
   `blake3`, file besar/tua, panel pembersihan di desktop.
3. **Fase 3** — health disk (`Get-PhysicalDisk`, `Get-StorageReliabilityCounter`),
   riwayat suhu/wear, peta partisi read-only.
4. **Fase 4** — mode `$MFT` opsional untuk kecepatan ekstrem (butuh admin).

## Lisensi

MIT. Lihat `LICENSE`.
