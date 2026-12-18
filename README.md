<p align="center">
  <img src="assets/branding/banner.svg" alt="DiskTool — pemindai dan pembersih ruang disk" width="100%">
</p>

<p align="center">
  <a href="LICENSE"><img src="https://img.shields.io/badge/lisensi-MIT-22d3ee?labelColor=0b1220" alt="Lisensi: MIT"></a>
  <a href="https://github.com/apadilah30/disktool/actions/workflows/ci.yml"><img src="https://github.com/apadilah30/disktool/actions/workflows/ci.yml/badge.svg" alt="Status CI"></a>
  <a href="https://github.com/apadilah30/disktool/releases"><img src="https://img.shields.io/github/v/release/apadilah30/disktool?label=rilis&color=22d3ee&labelColor=0b1220" alt="Rilis terbaru"></a>
  <img src="https://img.shields.io/badge/platform-Windows%2010%20%2F%2011-0b1220" alt="Platform: Windows 10 / 11">
  <img src="https://img.shields.io/badge/Rust-1.80%2B-f97316?labelColor=0b1220" alt="Rust 1.80+">
</p>

<p align="center"><strong>Lihat ke mana ruang diskmu pergi. Bersihkan dengan aman.</strong></p>

**DiskTool** adalah pemindai dan pembersih ruang disk yang cepat, lokal, dan offline untuk
Windows. Ada versi desktop (Tauri + React) dan CLI headless (`disktool`). Pemindaian tidak
pernah membuka isi berkas, dan pembersihan tidak pernah menghapus permanen — semua item
dipindahkan ke Recycle Bin dan dicatat di jurnal lokal yang bisa di-undo.

Tidak ada telemetri, tidak ada akun, dan tidak ada unggahan berkas.

[Fitur](#fitur) · [Instalasi](#instalasi) · [CLI](#menjalankan) · [Pembersihan](#pembersihan-fase-2) · [Keamanan](#keamanan--privasi) · [Kontribusi](#kontribusi) · [Lisensi](#lisensi)

## Fitur

- **Pemindaian paralel** (rayon) dengan urutan hasil deterministik di semua platform dan
  progres langsung.
- **Pembaca direktori Windows** berbasis `FindFirstFileExW` + `FIND_FIRST_EX_LARGE_FETCH`,
  mendukung path lebih dari `MAX_PATH` lewat prefix `\\?\`.
- **Hemat memori**: pohon hasil memakai arena `Vec<Entry>` + indeks; path tidak disimpan,
  sehingga volume berisi jutaan entri tetap ringan.
- **Aman saat memindai**: berkas tidak pernah dibuka (placeholder OneDrive tidak terunduh),
  reparse point/junction tidak diikuti.
- **Eksplorasi**: halaman anak folder, N terbesar (berkas/folder), breadcrumb, cache path,
  ekspor JSON (schema v1) dan CSV.
- **Aplikasi desktop**: pemilih volume, progres, treemap squarified yang bisa di-drill-down,
  daftar folder/berkas terbesar, detail item, buka di Explorer, ekspor.
- **Rule engine pembersihan**: 9 aturan bawaan (`temp-files`, `office-lock-files`,
  `browser-cache`, `windows-temp`, `windows-update-cache`, `windows-old`, `crash-dumps`,
  `old-logs`, `old-installers`), rule pack JSON kustom, dan dry-run.
- **Eksekusi lewat Recycle Bin**: item dipindahkan ke `$Recycle.Bin` Windows lengkap dengan
  metadata `$I`, tidak pernah dihapus permanen.
- **Jurnal audit & restore**: jurnal append-only JSONL per batch di
  `%LOCALAPPDATA%\disktool\journal.jsonl`; batch atau item bisa dipulihkan ke path aslinya.
- **Deteksi duplikat BLAKE3**: bucket ukuran → hash sebagian → hash penuh, tanpa menghapus
  otomatis.
- **Insight berkas besar & tua**: untuk CLI (`large`, `old`) dan desktop.
- **Panel desktop "Pembersihan"**: checklist per aturan, konfirmasi sebelum eksekusi,
  ringkasan hasil, riwayat batch dengan tombol Pulihkan, dan pencarian duplikat.
- **Privasi**: 100% offline, tanpa telemetri, tanpa unggahan berkas.

Aturan keamanan yang selalu berlaku: reparse point, placeholder cloud
(`RECALL_ON_ACCESS`), dan entri `ERROR` dilewati; root pemindaian tidak pernah diusulkan;
aturan tanpa kriteria ditolak; JSON aturan kustom menolak field tak dikenal.

## Instalasi

### Desktop (Windows 10/11)

Unduh installer dari halaman [Releases](https://github.com/apadilah30/disktool/releases):

- **Windows Installer (`*-setup.exe` / `.msi`)** — jalankan dan ikuti langkahnya. WebView2
  sudah tersedia di Windows 10/11.
- Build rilis publik saat ini belum ditandatangani secara digital, jadi Windows SmartScreen
  bisa menampilkan peringatan "Windows protected your PC". Pilih **More info → Run anyway**,
  atau bangun sendiri dari sumber dengan perintah di bawah.

Build sendiri:

```powershell
cd apps\desktop
npm ci
npm run tauri build
```

Installer hasil build ada di `target\release\bundle\` (MSI dan NSIS).

### CLI

Unduh `disktool-cli-windows-x86_64.zip` dari [Releases](https://github.com/apadilah30/disktool/releases),
ekstrak `disktool.exe`, lalu letakkan di `PATH` (atau jalankan langsung dengan path lengkap).
Arsip `disktool-cli-linux-x86_64.tar.gz` tersedia untuk crate headless di Linux.

Atau build dari sumber:

```powershell
cargo install --path crates/disk-cli
# atau
cargo build --release -p disk-cli   # target/release/disktool.exe
```

Prasyarat build: Rust stable (MSVC), Node 22+, WebView2.

## Menjalankan

```powershell
# CLI
disktool volumes
disktool scan --root C:\Users --top 15 --csv scan.csv
disktool bench --root C:\Windows\System32 --iterations 3

# Fase 2: pembersihan (dry-run dulu)
disktool clean rules
disktool clean plan --root C:\Users\Nama --top 30
disktool clean apply --root C:\Users\Nama --yes
disktool clean log
disktool clean restore --batch b-20260101-120000-abcd

# Insight: duplikat, berkas besar, berkas tua
disktool dupes --root C:\Users\Nama --min-size 1MiB
disktool large --root C:\Users\Nama --min-size 100MiB
disktool old --root C:\Users\Nama --older-than-days 365

# Fixture deterministik untuk uji manual / benchmark
cargo xtask fixture .\target\fixture

# Desktop (dev)
cd apps\desktop
npm ci
npm run tauri dev
```

Dari sumber, ganti `disktool ...` dengan `cargo run --release -p disk-cli -- ...`.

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

## Keamanan & privasi

- Tidak ada koneksi jaringan, telemetri, akun, atau unggahan data.
- Pemindaian hanya membaca metadata; isi berkas tidak diubah dan tidak dibuka saat scan.
- Pembersihan hanya memindahkan ke Recycle Bin lewat `MoveFileExW`; jurnal dan restore
  memvalidasi path sebelum memulihkan item.
- Detail model keamanan dan cara melaporkan kerentanan ada di [SECURITY.md](SECURITY.md).
  Jangan membuka issue publik untuk masalah keamanan.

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

## Struktur

```
crates/disk-core      model arena, mesin scan, agregasi, query (OS-agnostic)
crates/disk-platform  volume enumeration + pembaca direktori cepat + Recycle Bin (Windows)
crates/disk-clean     rule engine, apply/restore + jurnal, duplikat BLAKE3, insight
crates/disk-report    ekspor JSON/CSV schema v1
crates/disk-cli       binary `disktool` (volumes, scan, bench, clean, dupes, large, old)
apps/desktop          Tauri v2 + React/TypeScript
xtask                 generator fixture deterministik
assets/branding       logo, wordmark, banner, social preview
docs/BRANDING.md      panduan brand dan warna
```

Aturan dependensi: `desktop → core + platform + report + clean`,
`cli → core + platform + report + clean`, dan `disk-core` tidak pernah bergantung pada
`disk-platform` maupun Tauri. `disk-clean` hanya bergantung pada `disk-core` plus
`blake3`/`rayon`/`serde`, sehingga tetap bisa dites di Linux.

## Testing

```powershell
cargo test --workspace
cargo clippy --workspace --all-targets -- -D warnings
cd apps/desktop; npm run build
```

Snapshot hasil scan ada di `crates/disk-core/tests/snapshots/scan_golden.json`. Set
`UPDATE_SNAPSHOT=1` saat memang ingin memperbarui snapshot.

## Kontribusi

Kontribusi siapa pun dipersilakan! Baca [CONTRIBUTING.md](CONTRIBUTING.md) dan
[CODE_OF_CONDUCT.md](CODE_OF_CONDUCT.md) terlebih dahulu, lalu buka issue atau pull request.
Untuk perubahan besar, diskusikan dulu lewat issue.

## Roadmap

1. **Fase 1b** — allocated size, dedupe hardlink, kolom tambahan di UI.
2. **Fase 2** — selesai: cleanup engine (dry-run, Recycle Bin, log undo), deteksi duplikat
   `blake3`, file besar/tua, panel pembersihan di desktop.
3. **Fase 3** — health disk (`Get-PhysicalDisk`, `Get-StorageReliabilityCounter`),
   riwayat suhu/wear, peta partisi read-only.
4. **Fase 4** — mode `$MFT` opsional untuk kecepatan ekstrem (butuh admin).

## Lisensi

[MIT](LICENSE) © 2026 DiskTool contributors. Kode dan aset di repositori ini bebas dipakai,
diubah, dan didistribusikan selama menyertakan lisensi dan pemberitahuan hak cipta.

## Branding

Logo, palet warna, tipografi, dan aturan penggunaan aset ada di
[docs/BRANDING.md](docs/BRANDING.md). Sumber vektor ada di [`assets/branding/`](assets/branding).
