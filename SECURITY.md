# Kebijakan Keamanan

## Versi yang didukung

Perbaikan keamanan diberikan untuk versi terbaru di branch `main` dan rilis `0.1.x`.

## Melaporkan kerentanan

Jangan buka issue publik untuk masalah keamanan. Gunakan salah satu jalur privat berikut:

1. [GitHub Security Advisories](https://github.com/apadilah30/disktool/security/advisories/new)
   (disarankan — laporan tetap privat sampai perbaikan siap).
2. Email ke `aguspadilah30@gmail.com` dengan subjek `[disktool security]`.

Sertakan versi DiskTool, versi Windows, langkah reproduksi, dan dampaknya. Kami berusaha
membalas dalam beberapa hari kerja dan akan mencantumkan nama kamu di rilis perbaikan bila
diinginkan.

## Model keamanan

DiskTool dirancang lokal dan offline:

- Tidak ada telemetri, akun, atau koneksi jaringan dari aplikasi.
- Pemindaian hanya membaca metadata direktori dan berkas; isi berkas tidak diubah.
- Pembersihan **tidak pernah menghapus permanen**. Item dipindahkan ke Recycle Bin Windows
  (`$Recycle.Bin`) beserta metadata `$I`, dan setiap batch dicatat di jurnal lokal
  `%LOCALAPPDATA%\disktool\journal.jsonl`.
- Recycle Bin memakai `MoveFileExW`; restore memvalidasi prefix `$R`, menolak menimpa item
  yang sudah ada di tujuan, dan membuat folder induk bila perlu.
- Reparse point/junction, placeholder cloud (`RECALL_ON_ACCESS`), dan entri yang gagal
  dibaca (`ERROR`) selalu dilewati; root pemindaian tidak pernah diusulkan; aturan tanpa
  kriteria ditolak; JSON aturan menolak field tak dikenal.

## Dalam cakupan

- Cara apa pun untuk menghapus berkas secara permanen atau memindahkan berkas di luar
  item yang lolos aturan pembersihan.
- Restore yang menimpa berkas lain, menulis di luar path asli, atau keluar dari
  `$Recycle.Bin` tanpa validasi.
- Melewati penjagaan reparse point, placeholder cloud, atau entri `ERROR`.
- Panic/DoS pada input aturan kustom atau jurnal yang rusak, atau penulisan jurnal yang
  membuat restore berikutnya tidak aman.
- Kebocoran data pengguna lewat jaringan atau berkas di luar jurnal lokal.

## Di luar cakupan

- Peringatan SmartScreen / tanda tangan kode pada build yang tidak ditandatangani.
- Serangan yang membutuhkan hak admin atau akses tulis lokal ke berkas jurnal pengguna
  (mis. seseorang yang sudah bisa menulis ke `%LOCALAPPDATA%`).
- Kehilangan data akibat mengosongkan Recycle Bin Windows secara manual setelah pembersihan.
