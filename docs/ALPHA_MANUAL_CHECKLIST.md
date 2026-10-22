# Checklist manual alpha (±10 menit)

Hanya hal yang tidak bisa diuji otomatis: jendela app, login asli, Keychain macOS, dialog file, dan PDF. Sisanya dicakup `npm run test:all`.

**Sebelum mulai:** Postgres (`vfs-postgres`), Ollama (`qwen3:4b`, `nomic-embed-text`), dan API `:8000` menyala; `npm run tauri dev`. Pakai akun uji dan folder uji, misalnya `QA-<tanggal>`; jangan pakai folder berisi data asli.

| # | Langkah | Yang harus terlihat | ✓ |
|---|---|---|---|
| 1 | Buka app dalam keadaan keluar (signed out) | Sidebar This Mac hanya menampilkan ARXSHIP Vault, Documents, Downloads; isi Drive tidak terlihat | ☐ |
| 2 | Register akun uji baru | Recovery key tampil **sekali**; simpan, lalu tutup | ☐ |
| 3 | Sign in dengan akun itu | Drive terbuka. Kalau macOS menanyakan akses Keychain, pilih *Allow* (sesi disimpan di Keychain) | ☐ |
| 4 | Buat folder `QA-<tanggal>`, import PDF kecil lewat dialog Import (lalu satu lagi lewat drag-and-drop) | Kedua file muncul; nama bentrok diberi nama unik, tidak menimpa | ☐ |
| 5 | Cari nama PDF itu | File ditemukan di folder uji | ☐ |
| 6 | Pilih PDF → Inspector → **Extract Text** → Ask "Apa isi dokumen ini?" | Jawaban menyebut isi PDF; sumber = file itu saja | ☐ |
| 7 | Ask: "Ganti nama file ini menjadi `qa-renamed.pdf`" → **Reject** | Nama file di Drive tidak berubah | ☐ |
| 8 | Ask lagi → **Accept** | Status: *Accepted in the agent workspace.* Drive masih nama lama | ☐ |
| 9 | Inspector → bagian Agent Workspace | *Workspace changes pending review*; diff/ringkasan menyebut Renamed | ☐ |
| 10 | **Merge into Primary** → konfirmasi **Merge** | File di Drive kini `qa-renamed.pdf` | ☐ |
| 11 | Version History file itu | Terbuka dengan nama baru; versi import ditandai *current*; tidak ada versi baru karena rename | ☐ |
| 12 | Tutup app sepenuhnya, buka lagi | Masih masuk tanpa mengetik password (sesi dari Keychain) | ☐ |
| 13 | Hentikan Ollama (`ollama stop` / tutup app Ollama), Ask sekali | Pesan jelas *Start Ollama Local…*, app tidak hang; nyalakan Ollama lagi | ☐ |
| 14 | Sign out | Kembali ke tampilan langkah 1; buka ulang app → harus login lagi | ☐ |

**Bersihkan:** pindahkan folder `QA-<tanggal>` ke Trash. Akun uji boleh tetap ada.

**Catat:** tanggal, versi macOS, commit (`git rev-parse --short HEAD`), dan nomor langkah yang gagal beserta pesan yang tampil.
