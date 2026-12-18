## Ringkasan

<!-- Apa yang diubah dan mengapa? Kaitkan issue jika ada: Closes #123 -->

## Jenis perubahan

- [ ] Perbaikan bug
- [ ] Fitur baru
- [ ] Dokumentasi / branding
- [ ] Refactor / performa
- [ ] Lainnya:

## Checklist

- [ ] `cargo fmt --all -- --check` bersih
- [ ] `cargo test --workspace` lulus
- [ ] `cargo clippy --workspace --all-targets -- -D warnings` bersih
- [ ] Jika menyentuh desktop: `cd apps/desktop; npm run build` lulus
- [ ] Test ditambahkan/diperbarui untuk perilaku yang berubah
- [ ] Tidak ada rahasia, token, path pribadi, atau data pengguna di diff
- [ ] Perubahan pembersihan tetap lewat Recycle Bin + jurnal, tanpa hapus permanen
- [ ] Dokumentasi (`README.md`, `CHANGELOG.md`, dsb.) diperbarui bila perlu

## Cara menguji

<!-- Langkah yang sudah kamu jalankan untuk memverifikasi perubahan ini. -->
