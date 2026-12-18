# Brand DiskTool

Panduan singkat identitas visual dan suara DiskTool. Semua aset sumber ada di
[`assets/branding/`](../assets/branding).

## Identitas

- **Nama:** DiskTool (satu kata, huruf D dan T kapital).
- **Tagline:** *Pemindai & pembersih ruang disk — cepat, lokal, offline.*
- **Bahasa:** antarmuka dan dokumentasi pengguna berbahasa Indonesia; output CLI berbahasa
  Inggris; nama perintah dan kode tetap bahasa Inggris.
- **Nilai:** jujur soal angka, tidak menakut-nakuti, mengutamakan keselamatan data
  (Recycle Bin + jurnal yang bisa di-undo), dan tidak pernah mengirim data ke mana pun.

## Logo

Logo adalah piringan disk yang sekaligus terbaca sebagai pengukur ruang:

- **Cincin cyan** (`#22d3ee`) adalah drive.
- **Sektor cyan** yang mengisi sekitar dua pertiga piringan adalah ruang yang terpakai;
  sisanya (`#1b2f55`) adalah ruang kosong.
- **Hub gelap dengan titik cyan** adalah poros disk.

| Aset | File | Penggunaan |
| --- | --- | --- |
| Ikon aplikasi | `assets/branding/logo.svg` | Ikon toko/OS, ikon jendela; sumber `tauri icon` |
| Mark transparan | `assets/branding/logo-mark.svg` | Di atas latar gelap atau di dalam UI (versi 48 px ada di `App.tsx`) |
| Wordmark gelap | `assets/branding/logo-wordmark-dark.svg` | Lockup horizontal untuk latar gelap |
| Wordmark terang | `assets/branding/logo-wordmark-light.svg` | Lockup horizontal untuk latar terang |
| Banner README | `assets/branding/banner.svg` | Header README (1280×360) |
| Social preview | `assets/branding/social-preview.svg` / `.png` | Gambar 1280×640 untuk metadata repo |
| Favicon | `apps/desktop/public/favicon.svg` | Ikon tab / HTML |

### Aturan pakai

- Jangan meregangkan, memutar, mengubah warna, atau menambah efek pada logo.
- Beri ruang kosong minimal 25% dari tinggi mark di sekeliling logo.
- Ukuran mark minimum 24 px; wordmark minimum lebar 160 px.
- Gunakan varian gelap di latar gelap dan varian terang di latar terang; jangan menaruh
  wordmark gelap di atas latar terang.
- Ikon aplikasi dihasilkan ulang dengan:

  ```powershell
  npx --prefix apps/desktop tauri icon assets/branding/logo.svg -o apps/desktop/src-tauri/icons
  ```

  Hapus folder `android/` dan `ios/` yang ikut dihasilkan karena proyek ini hanya menarget
  desktop Windows.

## Warna

| Nama | Hex | Penggunaan |
| --- | --- | --- |
| Ink | `#0b1220` | Latar utama aplikasi |
| Deep | `#0f1a2e` | Latar sekunder / kartu dalam |
| Panel | `#111c31` | Permukaan kartu |
| Panel 2 | `#16233c` | Permukaan terangkat / hover |
| Border | `#223252` | Garis pemisah |
| Text | `#e6edf7` | Teks utama |
| Muted | `#8ea0bd` | Teks sekunder |
| Accent | `#22d3ee` | Aksi utama, sorotan, tautan |
| Accent bright | `#67e8f9` | Gradien & detail terang |
| Free wedge | `#1b2f55` | Bagian ruang kosong pada logo |
| Warning | `#f59e0b` | Peringatan, kegagalan sebagian |
| Danger | `#f87171` | Kesalahan, penghapusan (selalu lewat Recycle Bin) |

## Tipografi

- UI: `Segoe UI`, lalu `system-ui`, `-apple-system`, `Helvetica Neue`, `Arial`.
- Path, hash, ID batch, dan kode: `ui-monospace`, `Consolas`, monospace.
- Wordmark memakai bobot 800 dengan letter-spacing rapat; tagline memakai bobot 500.

## Suara

- Langsung dan jelas: sebut angka dalam satuan yang mudah dibaca (KiB/MiB/GiB).
- Tidak menghakimi pengguna dan tidak memakai kata-kata yang menakut-nakuti.
- Selalu ingatkan bahwa pembersihan memindahkan item ke Recycle Bin dan bisa dipulihkan.
- Jangan menjanjikan angka penghematan yang belum dihitung; sebut batasannya.
