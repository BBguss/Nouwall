<div align="center">

<img src="docs/assets/banner_1280×640px_2.png" alt="nouwall">

# nouwall

**Live wallpaper untuk Windows yang paham kemampuan hardware, ditulis dengan Rust.**

Shader, video, gambar, dan halaman web di belakang ikon desktop, dengan peringatan
ketika wallpaper melebihi kemampuan perangkat Anda.

[![CI](https://github.com/BBguss/Nouwall/actions/workflows/ci.yml/badge.svg)](https://github.com/BBguss/Nouwall/actions/workflows/ci.yml)
[![Release](https://img.shields.io/github/v/release/BBguss/Nouwall?include_prereleases&sort=semver)](https://github.com/BBguss/Nouwall/releases)
[![License: MIT OR Apache-2.0](https://img.shields.io/badge/license-MIT%20OR%20Apache--2.0-blue)](#lisensi)
[![Platform: Windows 10 | 11](https://img.shields.io/badge/platform-Windows%2010%20%7C%2011-0078D6)](#kebutuhan-sistem)

[English](README.md) · Bahasa Indonesia

</div>

<p align="center">
  <img src="docs/assets/screenshots/library-id.png" alt="Library dengan pratinjau langsung" width="860">
</p>

## Fitur

- **Empat jenis wallpaper, satu engine kecil**
  - **Shader:** GLSL gaya Shadertoy atau WGSL, dirender dengan Direct3D 11.
  - **Video:** `.mp4`, `.mkv`, `.webm`, `.mov`, dan lainnya, di-decode hardware lewat Media Foundation.
  - **Gambar:** `.png`, `.jpg`, dan `.webp`, satu gambar atau slideshow dari sebuah folder, bisa dengan gerakan geser atau zoom pelan.
  - **Web:** file HTML, folder dengan `index.html`, atau URL apa pun, ditampilkan lewat WebView2.
- **Mengenali hardware Anda.**
  - Memeriksa GPU, decoder video hardware, setiap monitor, dan status daya.
  - Menempatkan perangkat di tier `low`, `mid`, atau `high`.
  - Memberi peringatan sebelum wallpaper melampaui kemampuan tier itu.
- **Hemat baterai dan ramah game.**
  - Berhenti saat ada aplikasi layar penuh, sesi terkunci, atau layar mati.
  - Jeda saat jendela dimaksimalkan atau saat memakai baterai bisa diaktifkan.
  - Governor frame time menurunkan kualitas saat frame terlambat.
- **Pratinjau langsung.** Lihat wallpaper sebelum dipasang. Atur tampilan, ukuran, posisi, warna, kecepatan, dan resolusi render per wallpaper.
- **Playlist dan aturan.** Ganti wallpaper berkala, pada jam tertentu, atau mengikuti mode terang dan gelap Windows. Jeda, bisukan, atau ganti wallpaper selama program pilihan Anda berjalan.
- **Mudah dibagikan.** Ekspor wallpaper sebagai `.zip`, dan impor dengan menjatuhkannya ke jendela pengaturan.
- **Enak untuk bereksperimen.** Shader bisa punya parameter, membaca gambar, dan bereaksi pada suara. Shader yang sedang Anda edit dimuat ulang di desktop tiap kali disimpan.
- **Multi-monitor.** Wallpaper berbeda di tiap monitor, sama di semua monitor, atau satu yang membentang di semuanya.
- **Bahasa Inggris dan Indonesia.** Mengikuti bahasa tampilan Windows, atau pilih di Pengaturan.
- **Tray dan CLI.** Ganti dan jeda dari ikon tray, atau otomatisasi lewat `nouwallctl`.

## Kebutuhan sistem

- Windows 10 atau 11, 64-bit
- GPU dengan Direct3D 11
- **WebView2 runtime** untuk wallpaper web dan jendela pengaturan. Sudah ada di Windows 11, dan di Windows 10 terpasang bersama Edge.
- **Media Foundation** untuk video. Di Windows 10 edisi N, pasang Media Feature Pack.

## Instalasi

1. Unduh `nouwall-<versi>-windows-x64.zip` dari [Releases](https://github.com/BBguss/Nouwall/releases).
2. Ekstrak di mana saja, lalu jalankan `nouwall.exe`.
3. Ikon tray muncul. Saat pertama kali dijalankan, jendela pengaturan langsung terbuka. Ada sepuluh contoh wallpaper di library.

Agar nouwall jalan otomatis, aktifkan **Pengaturan › Umum › Mulai bersama Windows**.

> Rilis belum ditandatangani (code signing), jadi SmartScreen bisa memberi
> peringatan saat pertama kali dijalankan. Pilih **More info › Run anyway**,
> atau build sendiri dari source.

### Memperbarui dari 0.1.0

Keluar dari nouwall lewat tray, ekstrak zip yang baru, lalu jalankan `nouwall.exe` di dalamnya. Pengaturan dan library ada di `%APPDATA%\nouwall` dan langsung dipakai. Sebelum 0.2.0 pertama kali menulis `config.toml`, berkas milik 0.1.0 disimpan sebagai `config-0.1.0.toml` di folder yang sama.

Anda bisa kembali ke 0.1.0, tetapi versi itu tidak mengenal hal baru di 0.2.0:

- Saat berikutnya menyimpan pengaturan, playlist, jadwal, aturan aplikasi, dan hotkey hilang dari `config.toml`. Bila Anda mengubah penempatan sebuah wallpaper di sana, tag, warna, dan parameter wallpaper itu hilang. Salin dulu folder `%APPDATA%\nouwall` bila ingin menyimpannya.
- Gambar dan slideshow tidak ditampilkan. Berkasnya tetap ada.
- **Mulai bersama Windows** menjalankan salinan 0.2.0 yang terakhir dipakai. Di 0.1.0, matikan lalu nyalakan lagi agar versi itu yang dijalankan.

## Tier hardware

Saat dimulai, nouwall memetakan GPU ke sebuah tier lewat [`profiles.toml`](crates/nouwall-core/profiles.toml):

| Tier | Video hingga | FPS shader | Skala render | Beban shader maks. |
|------|--------------|-----------:|-------------:|-------------------:|
| low  | 1920×1080 @ 30 | 30 | 75%  | 2 |
| mid  | 2560×1440 @ 60 | 60 | 100% | 3 |
| high | 3840×2160 @ 60 | 144 | 100% | 5 |

Shader berjalan hingga 60 fps kecuali batasnya Anda naikkan di **Pengaturan**, dan tidak pernah lebih cepat dari monitor.

Ini yang terjadi ketika wallpaper melampaui batas tersebut, misalnya video 4K HEVC di Intel HD 620:

- nouwall menjelaskan alasannya, misalnya *"Perangkat Anda mungkin tidak mendukung 4K dengan lancar"*, lalu meminta konfirmasi.
- Peringatan tidak pernah mengunci Anda. Konfirmasi di dialog, pakai `--force` di `nouwallctl`, atau matikan peringatan di Pengaturan.

Tier GPU Anda keliru? [Kirim laporan hardware](https://github.com/BBguss/Nouwall/issues/new?template=hardware_report.yml).

## Baris perintah

```text
nouwallctl status [--json]           isi tiap monitor, dan alasan bila dijeda
nouwallctl probe [--json]            hardware, tier, dan kemampuan decode
nouwallctl settings [library|playlists|monitors|hardware|settings|about]
nouwallctl settings library <id>     buka jendela pengaturan dengan wallpaper ini terpilih
nouwallctl pause | resume | toggle | reload | quit

nouwallctl list [--search TEKS] [--tag TAG] [--kind JENIS] [--favourites] [--sort URUTAN] [--reverse] [--json]
nouwallctl apply <id> [--monitor N] [--force]
nouwallctl import <file|folder>      tambah video, shader, gambar, halaman web, folder wallpaper, atau .zip hasil ekspor
nouwallctl slideshow <folder> [--seconds N] [--shuffle] [--subfolders]
nouwallctl export <id> [file.zip]    simpan wallpaper sebagai .zip untuk dibagikan
nouwallctl tag <id> [tag ...]        ganti tag sebuah wallpaper
nouwallctl favourite <id> [on|off]
nouwallctl params <id>               parameter sebuah shader
nouwallctl set <id> nama=nilai ...   ubah parameter (nama= mengembalikan nilai bawaan)

nouwallctl playlist [list]
nouwallctl playlist set <nama> <id> ... [--every MENIT] [--fade DETIK] [--shuffle]
nouwallctl playlist apply <playlist> [--monitor N]
nouwallctl playlist remove <playlist>
nouwallctl next | previous [--monitor N]

nouwallctl still save | restore      pakai frame saat ini sebagai wallpaper Windows, atau kembalikan yang lama
nouwallctl paths                     lokasi config, library, dan log
nouwallctl capture [folder]          simpan jendela wallpaper sebagai BMP (diagnostik)
```

## Konfigurasi

Config, profil GPU pengguna, dan library ada di `%APPDATA%\nouwall\`. Log dan data
WebView2 ada di `%LOCALAPPDATA%\nouwall\`. Bahasa diatur lewat
`language = "auto" | "en" | "id"` dan tampilan jendela pengaturan lewat
`appearance = "dark" | "light" | "auto"`, keduanya di bagian `[general]` pada
`config.toml`, atau lewat jendela pengaturan.

nouwall sendiri hanya terhubung ke internet bila `check_updates = true` (default mati):
sekali sehari menanyakan nomor rilis terbaru ke GitHub, tanpa data tentang Anda atau
perangkat Anda, dan tidak mengunduh apa pun. Wallpaper web memuat apa yang dibutuhkan
halamannya.

Playlist, jadwal, aturan aplikasi, dan hotkey adalah bagian dari `config.toml` yang sama:

```toml
[[playlist]]
id = "tenang"
name = "Tenang"
items = ["silk", "dunes", "bokeh"]
order = "shuffle"          # sequence | shuffle
interval_minutes = 30      # 0 = hanya diganti manual
fade_seconds = 1.0         # lama transisi, 0 = tanpa transisi, paling lama 10

[[schedule]]               # aturan pertama yang cocok dipakai
from = "20:00"             # boleh melewati tengah malam
to = "06:00"
playlist = "tenang"        # atau wallpaper = "starfield"

[[app_rule]]
program = "obs64.exe"
action = "mute"            # pause | mute | switch
when = "running"           # running | focused

[hotkeys]
enabled = true
```

Semua pilihannya ada di [README bahasa Inggris](README.md#playlists-schedule-app-rules-and-hotkeys).

Format `wallpaper.toml`, panduan membuat shader GLSL/WGSL, dan cara build dari source
dijelaskan di [README bahasa Inggris](README.md#making-wallpapers).

## Kontribusi

Laporan bug, profil GPU, wallpaper, terjemahan, dan kode semuanya diterima.
Baca [CONTRIBUTING.md](CONTRIBUTING.md) dan [Code of Conduct](CODE_OF_CONDUCT.md).

## Lisensi

Dilisensikan di bawah [MIT](LICENSE-MIT) atau [Apache-2.0](LICENSE-APACHE), sesuai pilihan Anda.
