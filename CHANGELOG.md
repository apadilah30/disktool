# Changelog

Semua perubahan penting proyek ini dicatat di file ini.

Format mengikuti [Keep a Changelog](https://keepachangelog.com/id/1.1.0/) dan proyek ini
memakai [Semantic Versioning](https://semver.org/lang/id/).

## [Unreleased]

## [0.1.0] - 2026-12-18

Rilis publik pertama DiskTool.

### Added

- **Pemindaian cepat & hemat memori**: mesin pemindaian paralel (rayon) dengan hasil
  deterministik, arena `Vec<Entry>` + indeks, pembaca direktori Windows
  `FindFirstFileExW` + `FIND_FIRST_EX_LARGE_FETCH`, dukungan path panjang `\\?\`, dan
  laporan progres langsung.
- **Query & ekspor**: halaman anak folder, N terbesar (berkas/folder), breadcrumb, cache
  path, ekspor JSON (schema v1) dan CSV.
- **CLI `disktool`**: `volumes`, `scan`, `bench`, `clean`, `dupes`, `large`, `old`.
- **Rule engine pembersihan** (`disk-clean`): 9 aturan bawaan, rule pack JSON kustom
  (`--rules`/`--rule`), validasi ketat, dry-run `clean plan`.
- **Recycle Bin**: `clean apply` memindahkan item ke Recycle Bin Windows lengkap dengan
  metadata `$I`; tidak pernah menghapus permanen. Fallback non-Windows memakai folder
  karantina.
- **Jurnal audit & restore**: jurnal append-only JSONL per batch di
  `%LOCALAPPDATA%\disktool\journal.jsonl`, `clean log`, `clean restore` per batch atau
  per item, rollback bila pencatatan gagal.
- **Deteksi duplikat BLAKE3**: bucket ukuran → hash sebagian → hash penuh, laporan
  `dupes` dan kartu duplikat di desktop.
- **Insight berkas besar & tua**: perintah `large` dan `old`.
- **Aplikasi desktop Tauri v2 + React**: pemilih volume, progres, treemap squarified
  interaktif, daftar terbesar, detail item, ekspor, serta panel **Pembersihan** dengan
  checklist per aturan, modal konfirmasi, ringkasan hasil, riwayat batch yang bisa
  dipulihkan, dan pencarian duplikat.
- **Branding & identitas**: logo vektor, wordmark, banner README, social preview 1280×640,
  favicon, ikon aplikasi semua ukuran, dan panduan brand di `docs/BRANDING.md`.
- **Dokumentasi komunitas**: README, CONTRIBUTING, CODE_OF_CONDUCT, SECURITY, CHANGELOG,
  template issue/PR, CI (Linux + Windows), dan workflow rilis bertag `v*`.
- **Lisensi MIT** untuk seluruh kode dan aset.

### Fixed

- Urutan entri hasil pemindaian kini diurutkan di scanner sehingga identik lintas platform
  dan filesystem (test snapshot emas lulus di Windows dan Linux).
- Test snapshot emas tidak lagi sensitif terhadap line ending CRLF saat checkout di Windows.
- Symlink ke folder pada pembaca `std` diklasifikasikan sebagai direktori reparse (tidak
  diikuti, ukuran 0) sehingga hasilnya konsisten dengan Windows.

[Unreleased]: https://github.com/apadilah30/disktool/compare/v0.1.0...HEAD
[0.1.0]: https://github.com/apadilah30/disktool/releases/tag/v0.1.0
