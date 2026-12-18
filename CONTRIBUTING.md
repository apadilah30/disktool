# Berkontribusi ke DiskTool

Terima kasih sudah tertarik membantu! Proyek ini kecil, jadi issue dan pull request yang
fokus dan jelas sangat dihargai.

## Sebelum mulai

- Cari dulu issue yang sudah ada; kalau belum ada, buka issue baru dengan template yang
  tersedia.
- Untuk perubahan besar (aturan baru, perubahan format ekspor, perubahan perilaku restore),
  diskusikan dulu lewat issue agar arahnya sepakat.

## Prasyarat

- Windows 10/11 dengan Rust stable (MSVC), Node 22+, dan WebView2.
- Crate headless (`disk-core`, `disk-clean`, `disk-platform`, `disk-report`, `disk-cli`,
  `xtask`) juga bisa dibangun dan dites di Linux.

## Menjalankan dan menguji

```powershell
# Semua test workspace
cargo test --workspace

# Lint (wajib bersih)
cargo fmt --all -- --check
cargo clippy --workspace --all-targets -- -D warnings

# Frontend desktop
cd apps/desktop
npm ci
npm run build
```

Di Linux, `disktool-app` (Tauri) dikecualikan:

```bash
cargo test --workspace --exclude disktool-app
cargo clippy --workspace --exclude disktool-app --all-targets -- -D warnings
```

## Aturan main kode

- **Keselamatan dulu:** jangan pernah menambah jalur yang menghapus permanen. Semua
  pembersihan harus lewat `TrashSink` (Recycle Bin di Windows) dan tercatat di jurnal.
- Reparse point, placeholder cloud (`RECALL_ON_ACCESS`), dan entri `ERROR` tidak boleh
  disentuh; root pemindaian tidak pernah diusulkan.
- Aturan baru wajib punya kriteria (glob/nama/ekstensi/induk); jangan melonggarkan
  `deny_unknown_fields` pada JSON aturan.
- `disk-core` tidak boleh bergantung pada `disk-platform` atau Tauri.
- Bahasa: label UI dan pesan error library dalam bahasa Indonesia; output CLI dalam bahasa
  Inggris; nama simbol dan commit dalam bahasa Inggris.
- Sertakan test untuk perilaku baru atau perbaikan bug. Test yang menyentuh filesystem
  sebaiknya memakai direktori sementara dan tidak bergantung pada isi komputer pengembang.

## Gaya commit dan pull request

- Commit kecil dan fokus, dengan pesan bergaya Conventional Commits, mis.
  `feat(clean): ...`, `fix(desktop): ...`, `docs: ...`, `test(core): ...`.
- Jangan commit rahasia: `.env`, token, kunci, sertifikat, atau path pribadi. `.gitignore`
  sudah mencakup pola umum, tetapi tetap periksa `git diff --cached` sebelum commit.
- Isi checklist di template pull request dan jelaskan cara menguji perubahan.

## Melaporkan bug

Buka issue dengan template bug report. Sertakan versi DiskTool, versi Windows, langkah
reproduksi, dan pesan error. Jangan menempel data pribadi atau path sensitif; sensor bagian
yang tidak perlu.

## Masalah keamanan

Jangan buka issue publik. Ikuti [SECURITY.md](SECURITY.md).

## Kode etik

Dengan berpartisipasi, kamu setuju untuk mematuhi [CODE_OF_CONDUCT.md](CODE_OF_CONDUCT.md).
