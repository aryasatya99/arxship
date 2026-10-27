# Drive Blockchain — brief dan usulan desain

Status 2026-10-27: **desain dan urutan disetujui** (B3 lokal → OTS → B2 → B1 →
drag dari Private → B4), dengan tambahan di bagian "Tambahan saat
persetujuan".

**B3 tahap 1 (rantai lokal) selesai 2026-10-27.** Isinya:
- `src-tauri/src/chain.rs`: blok di `metadata/chain/blocks.jsonl`, teks
  peristiwa di `events.jsonl`.
- Pintunya `write_drive_audit`. Watcher F2 ikut mencatat `external_change`.
- `src-tauri/src/keychain.rs`: helper Keychain bersama.
- More → Audit Chain…, Show Chain…, dan Verify Chain.
- Tes manipulasi: blok diubah (juga dengan hash dihitung ulang), dihapus,
  disisipi, blok terakhir dibuang, peristiwa atau baris audit diubah, dan
  kunci hilang.

**B3 tahap 2 (OpenTimestamps) selesai 2026-10-27.** Isinya:
- `src-tauri/src/ots.rs`: format `.ots` buatan sendiri, identik byte demi
  byte dengan library referensi.
- `src-tauri/src/anchor.rs`: calendar, upgrade, verifikasi dua explorer,
  jadwal, dan Export proof.
- `src-tauri/anchoring.json`: daftar host.

Lihat docs/AUDIT_CHAIN.md.

**B2 (drag keluar) selesai 2026-10-27.** Isinya:
- `src-tauri/src/drag_out.rs`: NSDraggingSource dengan operasi Copy saja,
  pengubah keyboard diabaikan.
- `DriveService::prepare_drag_out`: versi lebih dulu; versi diseret sebagai
  salinan read-only.
- Drop balik ke ARXSHIP tidak dianggap impor.

**Urutan diperbarui (Naufal, 2026-10-27):** B2 → L1 (seed phrase) → B1 →
drag dari Private → B4 → L4 (jaringan node milik sendiri) → L5 (open source
+ reproducible build). Brief di
bawah disalin apa adanya dari Naufal agar tidak hilang lagi. Usulan desainnya
menyusul setelah brief.

## Brief (dari Naufal, 2026-10-27)

Konsep dari sketsa: file dipecah menjadi blok terenkripsi dengan hash +
timestamp yang dirantai, dikunci dengan kunci pribadi, akses aman,
rekonstruksi file, dan distribusi. TANPA blockchain publik buatan sendiri,
tapi dengan kekuatan anti-manipulasi setara Bitcoin lewat penambatan ke
blockchain Bitcoin asli.

**B1. Private Vault folder**
- Isi terenkripsi saat tersimpan, dibuka dengan PIN dan/atau Touch ID
  (LocalAuthentication), kunci di Keychain yang dilindungi biometrik/PIN.
  Terkunci otomatis saat idle/sleep/sign out.
- Isinya tidak ikut Ask/indeks/pencarian kecuali saat terbuka dan diizinkan.
- Dibuka aplikasi luar lewat salinan sementara terdekripsi yang dihapus
  setelah ditutup, dan perubahan dienkripsi ulang sebagai versi.
- Interaksi dengan backup, versi, watcher F2, Launch Set, Trash. Jalur
  pemulihan kalau lupa PIN (recovery key yang sudah ada).

**B2. Drag file keluar** dari Arxship ke aplikasi lain (VS Code, Finder, Mail,
dll.): file asli atau salinan? Perilaku untuk Private Vault dan snapshot versi.

**B3. Rantai audit + kekuatan setara Bitcoin**
- Setiap peristiwa (buat, ubah, rename, hapus, share, restore) menjadi blok
  berisi nomor, timestamp, hash peristiwa, dan hash blok sebelumnya. Hash
  SHA-256 atau BLAKE3, ditandatangani Ed25519 dengan kunci perangkat di
  Keychain.
- Penambatan ke blockchain Bitcoin asli lewat OpenTimestamps: hash kepala
  rantai di-stamp secara berkala (harian dan saat diminta). Simpan bukti .ots,
  lalu upgrade setelah terkonfirmasi. HANYA hash yang dikirim; isi, nama file,
  dan identitas tidak pernah.
- "Chain view" per file dan untuk seluruh vault, tampil sebagai blok berantai
  (nomor, waktu, hash singkat) dengan status "Local only" / "Pending Bitcoin" /
  "Anchored in Bitcoin block #N (tanggal)". "Verify chain" memeriksa tanda
  tangan, rantai hash, dan bukti OTS.
- Offline: rantai lokal tetap jalan, penambatan diantre.
- Evaluasi library OTS untuk Rust/Python (lisensi, maintenance, audit).
  Kebijakan jaringan: hanya ke calendar server OTS yang dikonfigurasi.
- Jelaskan dengan jujur di UI/docs: penambatan membuktikan riwayat tidak
  diubah dan waktunya, tapi TIDAK mencegah orang yang menguasai perangkat
  membaca file yang sedang terbuka (itu tugas enkripsi dan B1).

**B4. Penyimpanan blok terenkripsi (gaya restic/borg)**
- Content-defined chunking, setiap blok dienkripsi (AEAD: XChaCha20-Poly1305
  atau AES-256-GCM) dan dinamai dengan hash-nya. Dedup untuk versi dan backup.
- Rekonstruksi saat dibuka, tetap kompatibel dengan aplikasi luar yang butuh
  file sungguhan di disk.
- Migrasi dari format versi/backup sekarang, kompatibilitas ke belakang,
  performa di MacBook Air, dan garbage collection blok.
- Nanti: distribusi blok terenkripsi ke disk eksternal/perangkat lain/cloud
  storage.
- Jujur soal kompresi: file yang sudah terkompresi (Office, PDF, video) hampir
  tidak mengecil. Penghematan nyata datang dari dedup dan zstd untuk tipe yang
  bisa dikompres.

Untuk tiap fitur: milestone kecil + test, file utama yang berubah, risiko
(terutama kehilangan data dan kunci), dan ukuran. Usulkan urutan pengerjaan.

## Keadaan sekarang (dari kode, 2026-10-27)

- File Drive tersimpan **polos** di `documents/`. FileVault (kalau aktif)
  adalah satu-satunya enkripsi saat diam.
- Versi = blob utuh per versi (`versions/blobs`, klon APFS: tidak makan tempat
  sampai berubah) + record JSON. Backup = satu tar terenkripsi age (scrypt),
  selalu penuh.
- Audit = baris teks `metadata/identity/audit.log`; semua mutasi Finder lewat
  satu pintu (`commands::finder::audited`). Tidak ada hash berantai.
- Drag hanya di dalam app (`src/drag.ts`). Belum ada drag ke luar.
- LocalAuthentication sudah dipakai untuk penyelamatan akun
  (`owner_auth.rs`); recovery key sudah ada (`identity.rs`).
- Crate: `sha2`, `argon2`, `age`, `zeroize` sudah ada; belum ada AEAD,
  Ed25519, BLAKE3, CDC, zstd.

## Usulan desain

### B1. Private Vault

- **Tempat:** area terpisah `private/` di vault, bukan subfolder di
  `documents/`. Dengan begitu watcher, indeks, pencarian, Ask, dan backup
  polos tidak menyentuhnya by construction, bukan karena filter.
- **Kunci:** satu master key acak 256-bit. Kunci itu dibungkus (wrapped)
  tiga kali:
  1. PIN → Argon2id → KEK;
  2. item Keychain dengan SecAccessControl (biometri/kata sandi perangkat)
     untuk Touch ID;
  3. recovery key yang sudah ada.

  Setiap file punya kunci file sendiri, terenkripsi XChaCha20-Poly1305
  (nonce acak 192-bit) dan dibungkus master key. Nama file juga
  dienkripsi.
- **Kunci otomatis:** idle (default 5 menit), sleep/layar terkunci, sign-out,
  keluar app. Kunci di memori di-zeroize.
- **Ask/indeks:** default tidak pernah. Saat terbuka, izin per sesi; hanya ke
  Ollama lokal (Claude diblokir untuk isi Private); embedding/teks hanya di
  memori, tidak disimpan ke Postgres.
- **Aplikasi luar:** salinan terdekripsi di folder sementara 0700 di luar
  vault, diawasi seperti F2. Simpanan dienkripsi ulang sebagai versi. Salinan
  dihapus saat terkunci, saat keluar, dan disapu saat start (sisa crash).
  Jujur: selama terbuka, plaintext ada di disk; blok yang dihapus bisa
  tersisa di SSD, dan FileVault yang menutup celah itu. App memeriksa
  FileVault dan memperingatkan bila mati.
- **Versi/Trash:** versi dan Trash Private tetap terenkripsi di `private/`,
  tidak pernah masuk `versions/` atau Trash umum.
- **Launch Set:** item Private minta buka kunci sekali untuk Open All.
- **Backup:** ciphertext + master key yang terbungkus (PIN dan recovery key)
  ikut backup. Tanpa itu, restore di Mac baru kehilangan semua isi Private.
- **Risiko utama:**
  - Lupa PIN dan kehilangan recovery key berarti data hilang permanen (harus
    dikatakan terang di UI).
  - Bug enkripsi ulang bisa merusak satu-satunya salinan. Mitigasinya:
    tulis-verifikasi-ganti atomik dan tidak menghapus asli sebelum dekripsi
    ulang cocok hash.
  - Keychain berbiometri butuh app yang ditandatangani dengan entitlement;
    build `tauri dev` tidak punya itu. Di dev, gerbangnya LAContext di app
    (lebih lemah), dan hal ini harus dicatat.
- **Milestone:**
  - P1 inti kripto + hierarki kunci (tes: bolak-balik, rusak 1 byte
    ditolak, kunci salah, nonce unik) — M
  - P2 buka/kunci: PIN, Touch ID, idle/sleep/sign-out — M
  - P3 folder Private di UI, pindah masuk/keluar atomik — M
  - P4 buka di app luar + enkripsi ulang sebagai versi — L
  - P5 backup/restore + recovery — M
  - P6 tes pengecualian (Ask, indeks, cari, watcher, Claude) — S
- **File utama:**
  - Baru: `src-tauri/src/private_vault.rs` (+ tes) dan `src/privateVault.ts`
  - Diubah: `storage.rs`, `identity.rs`, `owner_auth.rs`, `watcher.rs`,
    `backup.rs`, `launch_sets.rs`, `commands/mod.rs`, `main.ts`
  - Backend: pengecualian indeks
  - Crate: `chacha20poly1305`
- **Ukuran:** L (±6 milestone).

### B2. Drag keluar

- **File Drive biasa:**
  - Yang diberikan adalah jalur file asli, tetapi operasi drag hanya
    **Copy**. Finder membuat salinan, Mail melampirkan salinan, dan Dock
    Trash menolak (operasi Delete tidak ditawarkan).
  - Editor (VS Code) membuka file asli. Karena itu sebuah versi dibuat dulu
    saat drag dimulai, dan foldernya diawasi F2, sama seperti Open With.
- **Snapshot versi:** tidak pernah jalur blob (aplikasi bisa mengubah toko
  versi). Yang diberikan adalah file promise yang ditulis sebagai salinan
  read-only bernama "nama (versi 2026-10-27 14.03).ext".
- **Private Vault:** hanya saat terbuka, lewat file promise berisi salinan
  terdekripsi, setelah konfirmasi "salinan polos akan keluar dari vault".
  Satu baris audit, tanpa nama file.
- **Trash:** tidak bisa di-drag.
- **Teknis:** `tauri-plugin-drag` (CrabNebula, MIT/Apache) atau
  NSDraggingSession lewat objc2. Mana yang dipakai diputuskan di D1.
- **Risiko:** aplikasi penerima memindahkan atau menghapus asli. Mitigasinya:
  hanya Copy, plus versi sebelum drag.
- **Milestone:** D1 file Drive (Copy-only, versi dulu, audit) — S/M; D2
  snapshot versi — S; D3 Private (setelah B1) — S.
- **File:** `src/drag.ts`, `main.ts`, plugin baru di `lib.rs`,
  `commands/mod.rs`, `watcher.rs`.
- **Ukuran:** S–M.

### B3. Rantai audit + penambatan Bitcoin

- **Blok:**
  - Isi: `{n, waktu UTC, hash peristiwa, hash blok sebelumnya, tanda
    tangan}`, append-only di `metadata/chain/` (segmen JSONL).
  - Rekaman peristiwanya (yang memuat nama file) disimpan terpisah dan
    lokal. Rantai cukup memegang hash-nya.
  - Semua mutasi sudah lewat satu pintu (`audited`), jadi pengaitannya
    kecil.
- **Hash:** **SHA-256**. OTS bekerja dengan digest SHA-256, `sha2` sudah ada,
  dan peristiwanya kecil sehingga kecepatan BLAKE3 tidak berarti di sini.
- **Tanda tangan:** Ed25519 (`ed25519-dalek`), seed di Keychain, kunci publik
  di blok genesis, rotasi lewat blok khusus. Catatan: Secure Enclave hanya
  P-256 (kunci tak bisa diekspor, lebih kuat); bisa dipertimbangkan sebagai
  pengganti.
- **Penambatan OTS:**
  - Harian dan saat diminta: digest kepala rantai dikirim ke calendar yang
    dikonfigurasi. Hasilnya `.ots` pending, lalu di-upgrade setelah
    konfirmasi Bitcoin (beberapa jam).
  - Offline: antre.
  - Yang keluar hanya 32 byte digest; calendar tetap melihat IP dan waktu
    kirim.
- **Verifikasi:**
  - Tanda tangan dan rantai hash diperiksa lokal.
  - Bukti OTS butuh header blok Bitcoin #N. Usulannya: cocokkan ke dua
    penyedia header yang dikonfigurasi, atau node `bitcoind` sendiri (opsi).
    Ini dijelaskan terang.
- **Library:**
  - Rust `opentimestamps` 0.2.0 (MIT/Apache-2.0, rilis terakhir April 2023):
    parse, verifikasi, dan serialisasi saja, tanpa klien calendar. Klien
    HTTP kecil ditulis sendiri dengan `ureq`.
  - Python `opentimestamps` 0.4.5 (LGPL-3, Jan 2023) dan
    `opentimestamps-client` 0.7.2 (LGPL-3, Des 2024).
  - Tidak ada yang saya temukan punya audit independen. Usulannya: inti di
    Rust, vektor uji dari implementasi Python, dan pengecekan silang dengan
    `ots verify` di CI. Versi di-pin, dan kodenya dibaca sebelum dipakai.
- **Chain view:**
  - Seluruh vault dan per file. Per file berarti filter blok berdasarkan id
    file yang stabil saat rename.
  - Status: Local only / Pending Bitcoin / Anchored in Bitcoin block #N
    (tanggal).
  - "Verify chain" menunjuk blok pertama yang rusak dan tidak pernah
    "memperbaiki" diam-diam.
- **Jujur di UI:**
  - Penambatan membuktikan riwayat sebelum stamp tidak diubah, beserta
    waktunya.
  - Pemilik perangkat bisa menulis ulang ekor yang **belum** ditambatkan
    (kunci tanda tangan ada di perangkat yang sama).
  - Penambatan tidak melindungi isi file dari orang yang memegang perangkat;
    itu tugas B1.
- **Milestone:**
  - C1 rantai + tanda tangan + verifikasi lokal — M
  - C2 semua mutasi masuk rantai — S/M
  - C3 chain view + Verify — M
  - C4 stamp/upgrade/antrian OTS + kebijakan jaringan — M
  - C5 verifikasi header Bitcoin — M
- **File:**
  - Baru: `src-tauri/src/chain.rs`, `src-tauri/src/ots.rs`, `src/chainView.ts`
  - Diubah: `commands/mod.rs` (`audited`), `storage.rs`, `backup.rs` (rantai
    ikut backup)
  - Crate: `ed25519-dalek`, `opentimestamps`
- **Risiko:** kehilangan kunci perangkat tidak menghapus riwayat (tanda
  tangan lama tetap terverifikasi dengan kunci publik), tetapi rantai baru
  butuh blok rotasi. Rantai yang rusak ditampilkan, tidak ditimpa.
- **Ukuran:** M–L.

### B4. Penyimpanan blok terenkripsi

- **Format:**
  - FastCDC (`fastcdc` 5.0, MIT), rata-rata blok 1 MiB (256 KiB–4 MiB).
  - Id blok = HMAC/keyed-BLAKE3 dengan rahasia vault, supaya orang tidak bisa
    menebak isi dari hash.
  - zstd sebelum enkripsi, hanya untuk tipe yang bisa dikompres (dilewati
    untuk zip/Office, PDF, JPEG, video).
  - Lalu XChaCha20-Poly1305 (RustCrypto; audit NCC Group 2020).
  - Manifest per versi: daftar id blok + ukuran + SHA-256 isi.
  - Nanti, blok dikumpulkan dalam pack ~16 MB agar tidak jutaan file kecil.
- **Kompatibel dengan aplikasi luar:** file Drive yang sedang dipakai **tetap
  file polos** di `documents/`. Blok dipakai untuk versi, backup, dan
  Private. Membuka versi = rekonstruksi ke salinan sementara. Tidak perlu
  FSKit.
- **Jujur soal hemat:**
  - Office (zip) ditulis ulang utuh setiap kali disimpan, jadi dedup
    antarversinya kecil. PDF dan video hampir tidak mengecil.
  - Hemat nyata ada di: backup inkremental (sekarang selalu penuh), file
    besar yang tidak berubah, file duplikat, dan teks/kode (zstd).
  - Versi sekarang sudah murah di APFS lewat klon.
- **Migrasi:**
  - Pembaca dua format.
  - Versi baru masuk toko blok. Migrasi blob lama opsional di latar,
    dan blob lama dihapus hanya setelah rekonstruksi cocok SHA-256.
  - Backup v2 = repositori blok di disk eksternal (inkremental). Restore v1
    tetap didukung selamanya.
- **GC:** mark-and-sweep dari semua manifest yang hidup (versi, snapshot
  backup, Private) di bawah kunci vault, dengan masa tenggang sebelum
  menghapus; refcount tidak dipercaya.
- **Performa di MacBook Air:** CDC, BLAKE3, dan AEAD masing-masing ≥1 GB/s;
  zstd level 3 sekitar 300–500 MB/s. Hambatannya disk dan zstd. Streaming
  dengan memori terbatas. Diukur di milestone, bukan dijanjikan.
- **Distribusi (nanti):** blok berupa ciphertext yang dialamatkan isi, jadi
  bisa disalin ke disk eksternal atau cloud. Kuncinya tetap dibutuhkan.
- **Risiko terbesar di seluruh rencana:**
  - Bug GC atau migrasi menghapus blok yang masih dipakai.
  - Satu blok rusak memengaruhi banyak versi (dedup memperbesar dampak).
  - Kehilangan kunci repositori berarti semuanya hilang.

  Mitigasinya:
  - `check` penuh dan verifikasi baca-ulang.
  - Migrasi tanpa hapus sampai terverifikasi.
  - Kunci repositori dibungkus passphrase/recovery dan ikut backup.
- **Milestone:**
  - K1 format + chunk/encrypt/rekonstruksi + `check` (tes: bolak-balik,
    dedup, rusak terdeteksi) — M
  - K2 versi baru ke toko blok, baca dua format — M
  - K3 GC + tes "tidak pernah hapus yang hidup" — M
  - K4 backup v2 inkremental + restore v1/v2 — L
  - K5 migrasi blob lama — M
  - K6 pack + distribusi — L
- **File:**
  - Baru: `src-tauri/src/chunk_store.rs` (+ tes)
  - Diubah: `storage.rs` (versi), `backup.rs`
  - Crate: `fastcdc`, `chacha20poly1305`, `blake3`, `zstd`
- **Ukuran:** L–XL.

### Urutan yang diusulkan

1. **B3 C1–C3** (rantai lokal + chain view). Risiko data paling kecil:
   hanya menambah catatan, dan langsung terasa.
2. **B3 C4–C5** (penambatan OTS).
3. **B2 D1–D2** (drag keluar; kecil, berguna setiap hari).
4. **B1** (Private Vault). Inti kriptonya (P1) dipakai ulang oleh B4.
5. **B2 D3** (drag dari Private).
6. **B4** (toko blok), paling akhir karena risiko kehilangan datanya paling
   besar. Dimulai dari backup inkremental, yang hematnya paling nyata.

## Tambahan saat persetujuan (Naufal, 2026-10-27)

- **B1:**
  - Mulai dengan PIN saja; Touch ID menyusul setelah ada code signing.
  - Folder salinan sementara terdekripsi dikecualikan dari Spotlight
    (`.noindex`/metadata), Time Machine (backup exclude), dan iCloud.
  - UI menjelaskan bahwa aplikasi luar bisa menyimpan salinan AutoRecover
    sendiri.
  - Recovery key WAJIB dikonfirmasi (diketik ulang) sebelum Private Vault
    aktif.
- **B3:**
  - Tambah "Export proof": kunci publik + rantai + file .ots + petunjuk
    verifikasi dengan `ots verify`, agar pihak ketiga bisa memverifikasi
    tanpa Arxship.
  - Penambatan juga dipicu otomatis setiap kali backup dibuat.
