# Checklist manual alpha (±15 menit)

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
| 13b | Di folder uji: hapus sebuah file ke Trash, buat file bernama sama di tempat asalnya, lalu **Restore** dari Trash | Muncul pilihan **Keep Both**; hasilnya `nama 2.ext` di tempat asal | ☐ |
| 13c | Di folder uji: Ask tentang PDF/DOCX yang belum di-Extract | Di bawah jawaban: "N documents need text extraction"; **Extract now** lalu **Ask again** memakai teksnya | ☐ |
| 14 | Sign out | Kembali ke tampilan langkah 1; buka ulang app → harus login lagi | ☐ |
| 15 | ⋯ → **Settings…** | Bagian Backup: "Last backup: never" dan banner pengingat (belum pernah backup) | ☐ |
| 16 | **Back Up…** → simpan ke folder di Mac ini | Peringatan merah "does not protect your data if this Mac is lost…"; tombol Back Up mati sampai password 2× cocok, lolos aturan, dan centang "I understand…" | ☐ |
| 17 | Isi password, centang, **Back Up** | Progress 2 langkah; selesai: "Backup saved as …"; banner hilang, "Last backup: today". Buka Finder: file `.arxbackup` ada. Kalau vault berisi link ke luar vault (misalnya `.venv`): backup tetap jalan dan muncul "N links pointing outside the vault were skipped…" | ☐ |
| 17b | **Verify Backup…** → pilih file tadi → password salah, lalu benar | Salah: "Verify failed: The password does not open this backup."; benar: "Backup OK: every file matches its manifest. Nothing was changed." dengan tanggal, jumlah file yang dicek, ukuran, versi, format, model pencarian. Vault tidak berubah dan tidak diminta sign in lagi | ☐ |
| 18 | Buat file baru `qa-setelah-backup.txt` di folder uji | File terlihat | ☐ |
| 19 | **Restore…** → pilih file tadi → password salah, lalu benar | Salah: "The password does not open this backup."; benar: ringkasan (tanggal, jumlah file, ukuran, versi) | ☐ |
| 20 | Centang persetujuan → **Replace Vault** | Progress 4 langkah; di langkah "Replacing the vault" tombol Cancel dan × mati; lalu jendela kembali ke Sign in | ☐ |
| 21 | Sign in lagi | `qa-setelah-backup.txt` tidak ada (vault = isi backup); Settings → Earlier vaults menampilkan vault lama dengan tanggal dan ukuran | ☐ |
| 21b | (Kalau ada akun yang dibuat setelah backup dan pernah memakai Ask) | Setelah login muncul tawaran "Clean up the search index after the restore?" dengan jumlah dokumen; Settings → **Clean up search index…** menunjukkan jumlah yang sama sebelum menghapus | ☐ |
| 22 | **Delete…** pada vault lama | Konfirmasi menyebut "permanently" dan "cannot be undone"; setelah dihapus daftar kosong | ☐ |

**Bersihkan:** pindahkan folder `QA-<tanggal>` ke Trash dan hapus file `.arxbackup` uji. Akun uji boleh tetap ada.

**Catatan backup:** langkah 15–22 mengganti vault yang sedang dipakai. Jalankan di vault uji, atau backup dulu ke disk lain sebelum mulai.

**Catat:** tanggal, versi macOS, commit (`git rev-parse --short HEAD`), dan nomor langkah yang gagal beserta pesan yang tampil.
