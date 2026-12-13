# R5 — Keputusan Extended Display (Riset & PoC)

Status: **R5a selesai** (riset + PoC + keputusan). Jalur Extend yang dipilih
adalah layar virtual murni wireless di macOS; integrasinya tetap eksperimental
karena memakai API privat. Windows belum (terblokir host).

## Ringkasan keputusan

| Platform | Keputusan | Dasar |
|---|---|---|
| **macOS** | **GO untuk prototipe virtual display; tetap eksperimental** | `CGVirtualDisplay` adalah API privat; probe runtime tidak menjamin ABI stabil |
| **Windows** | **GO via driver IddCx Rust sendiri** (belum diimplementasi) | kontrol lifecycle penuh; signing sebagai gerbang rilis |

## Referensi implementasi pure-wireless

- [BetterDisplay](https://betterdisplay.pro/guide/technical-reference/virtual-screen/)
  membuat software display tanpa panel fisik. Dokumentasinya memisahkan
  definisi layar, koneksi ke macOS, dan penyajian kontennya.
- [MacVirtualDisplay](https://github.com/Joowonoil/MacVirtualDisplay#safe-display-layout-restore)
  memakai layar virtual untuk alur remote; README menyebut aplikasi ini
  proprietary dan tidak menerbitkan source, serta menyimpan/memulihkan layout.
- [MultiScreenVisonPro](https://github.com/quebulm/MultiScreenVisonPro#current-status)
  adalah PoC Vision Pro yang terbatas, lag, dan pengembangannya dihentikan.
- [Agent Screen](https://github.com/Fanzzzd/agent-screen#known-limits)
  memakai `CGVirtualDisplay` dan SkyLight; proyek ini menyatakan update macOS
  dapat memerlukan patch dan distribusi Mac App Store tidak didukung.
- [OpenDisplay](https://github.com/peetzweg/opendisplay#how-it-works) memakai
  alur yang dekat dengan WDT: virtual display → ScreenCaptureKit → VideoToolbox;
  README-nya juga menyebut `CGVirtualDisplay` dapat rusak setelah update macOS.
- [vdisplay](https://github.com/pacifistazero/vdisplay) memakai API yang sama,
  dengan perhatian pada identitas layar yang konsisten serta simpan/pulihkan
  layout monitor.
- [go-macos/virtualdisplay](https://pkg.go.dev/github.com/go-macos/virtualdisplay)
  mendokumentasikan pengukuran pada macOS 26.6.2: mode yang diubah setelah
  display dibuat dapat membuat pelepasan object tidak menghapus display sampai
  proses pemilik keluar; penghapusan normal juga asynchronous. Ini laporan
  pihak ketiga dan belum diverifikasi ulang pada host WDT macOS 27.2.1.

Kesimpulannya, repo-repo ini membuktikan layar virtual tanpa perangkat tambahan
bisa dibuat dan di-stream, tetapi tidak menyediakan API publik yang menjamin
stabilitas lintas versi macOS. WDT mempertahankan label eksperimental sampai
matriks versi, sleep/wake, perubahan layar, pemulihan layout, dan sesi berulang
tervalidasi.

## Riset REA lanjutan — 2026-12-13

REA/Ghidra menganalisis `CoreDisplay` dari shared cache macOS 27.2.1 arm64.
Export `CDVirtualDisplayCreate`, `CDVirtualDisplayApplySettings`, dan
`CDVirtualDisplayDestroy` serta class `VirtualDisplayClient` terlihat.
Dekompilasi menunjukkan create/apply melewati client proxy dan RPC internal; hasil
dekompilasi ini menjelaskan jalur internal, bukan kontrak API publik atau bukti
runtime bahwa semua versi berperilaku sama. Evidence bundle disimpan di
`/tmp/wdt-rea-coredisplay-evidence-20261213.json`.

Temuan praktis: WDT kini memberi identitas monitor berbeda untuk setiap
`width×height@refresh`, lalu menunggu sampai dua detik setelah melepas object
untuk memeriksa apakah CoreGraphics masih melaporkan display aktif. Jika masih
aktif, sesi mengirim error yang menyarankan menutup WDT agar macOS dapat
membersihkan display. Ini mitigasi terbatas; tidak membuktikan pemulihan tanpa
restart setelah mode display berubah.

`MacVirtualDisplay` merilis produk 1.4.0 dan mendeklarasikan macOS 14+ Apple
Silicon, tetapi repository publik hanya berisi dokumentasi dan aset—source
aplikasinya privat. `Agent Screen` menyebut rilis 0.1.x masih early development
dan menggunakan API privat. `MultiScreenVisonPro` sendiri menyebut statusnya
proof of concept dan pengembangan dihentikan. Ketiganya tidak mengubah syarat
WDT: label Extended tetap eksperimental sampai matriks OS dan lifecycle WDT
diuji langsung.

Minimum OS global WDT tidak dinaikkan. Syarat macOS 14+ milik MacVirtualDisplay
dan macOS 15+ milik Agent Screen adalah keputusan produk mereka, bukan bukti
kompatibilitas WDT. Minimum khusus Extended baru ditetapkan setelah versi OS
terendah lolos uji langsung.

## R5b macOS — virtual display otomatis (eksperimental)

Modul: `core/src/vdisplay/` (`mod.rs` + `macos.rs`).
- `capability()` — cek kelas, selector, ABI encoding, dan export CoreDisplay
  tanpa membuat display; preflight ini tidak membuktikan perilaku runtime.
- `VirtualDisplay::create(w,h,hz)` memakai identitas per mode;
  `close()` menunggu paling lama dua detik dan melaporkan jika display masih
  aktif setelah object dilepas.
- Guard main display: restore langsung bila display virtual merebut slot main,
  plus observer `NSApplicationDidChangeScreenParameters` (best-effort, main queue).
- Integrasi: `CaptureTarget::{Display,Virtual}` di `sender_session`; pipeline
  membuat display virtual di thread capture dan melepasnya saat Stop.
- Tidak memerlukan monitor, HDMI, atau dongle tambahan.
- Capability UI: `virtual_display` berasal dari probe runtime; opsi virtual
  terpisah diberi label **Eksperimental**.

### Bukti
- `cargo run -p wdt-core --example virtual_display_probe` → **SEMUA PASS**
  (displayID dibuat, terlihat CG+WDT+SCK, 5 frame 1920×1080, lepas bersih).
- E2E device (MiTV): `WDT_EXTENDED=1920x1080` → macOS menampilkan 2 display
  (built-in 3024×1964 + virtual 1920×1080); TV menampilkan **desktop display
  virtual** (menu bar, 16:9 penuh); audio ~96 kbps; `Stop` → display virtual
  dilepas (kembali 1 display, tanpa yatim).

### Limitasi jujur
- **Konten statis → fps rendah**: ScreenCaptureKit hanya mengirim frame saat ada
  perubahan, jadi display virtual yang kosong ~5–9 fps (bukan bug; konten yang
  bergerak tetap ~29 fps di mirror). Untuk merekam layar diam, tidak ada
  perubahan berarti memang tidak ada frame baru.
- Observer hot-plug **best-effort** (main queue); kegagalan tidak fatal.
- API privat: bisa berubah pada major release macOS → preflight ABI + pesan
  error dan cleanup timeout. Fitur default dipilih eksplisit user.
- Belum diuji: sleep/wake dan perpindahan kabel/display saat Extended aktif.

---

## Bagian 1 — macOS (riset & PoC)

### 1.1 Tidak ada API publik (terverifikasi)

Dicek langsung terhadap SDK terpasang (`xcrun --show-sdk-path`, macOS 27):

```
CoreGraphics headers publik : TIDAK ADA API virtual display
ScreenCaptureKit headers    : TIDAK ADA API "membuat" display (hanya capture)
DriverKit                   : TIDAK ADA display family untuk pihak ketiga
```

Konsensus ekosistem (pencarian GitHub "virtual display mac": 83 repo) juga
menunjukkan hal sama: **semua** proyek bermakna memakai kelas privat
`CGVirtualDisplay` (BetterDisplay 33,8k★, FluffyDisplay, Crisp 1,9k★,
MacVirtualDisplay, node-mac-virtual-display, dll). Tidak ada jalur publik yang
terlewat.

### 1.2 PoC dijalankan — HASIL: SEMUA PASS

`core/examples/virtual_display_probe.rs` membuat display 1920×1080@60 via
`CGVirtualDisplayDescriptor` → `CGVirtualDisplay` → `applySettings`, lalu
memverifikasi berurutan. Hasil pada host uji:

```
main display sebelum : 1
LANGKAH 1 PASS: display dibuat, displayID=5
LANGKAH 2 PASS: terlihat oleh CG + WDT            (active_displays=true wdt_available=true)
LANGKAH 3 PASS: terlihat oleh ScreenCaptureKit    (interop kritis — LOLOS)
LANGKAH 4 PASS: 5 frame tertangkap                (1920x1080, 8.294.400 byte/frame)
LANGKAH 5 PASS: dilepas bersih                    (hilang_dari_daftar=true main_display_sama=true)
== HASIL: SEMUA PASS — GO untuk Extended macOS (eksperimental) ==
```

Poin penting: **laporan interop** bahwa display virtual tak muncul di
`SCShareableContent` (issue opendisplay #142, macOS 15.7) **tidak tereproduksi**
di host ini — SCK melihat display virtual dan pipeline capture WDT yang ada
langsung menangkap frame darinya. Pelepasan bersih (tidak ada display yatim;
main display tidak berubah).

Catatan lanjutan (13 Desember 2026): issue OpenDisplay #142 ternyata memuat
lebih dari satu jalur kegagalan. Regresi versi 1.15.0 pada Mac M4 Pro/macOS
26.5.2 dilaporkan pulih pada 1.16.1 setelah perubahan mempertahankan virtual
display dan memasang ulang capture (#210, #157). Perbaikan terpisah #250
memperketat pemeriksaan `CGDisplayIsInMirrorSet`: hasil `-1` untuk ID yang
tidak dikenal tidak boleh dianggap sama dengan “sedang mirror”. PR #143 juga
menambahkan jalur fallback `CGDisplayStream` bila ScreenCaptureKit tidak
menemukan display. Jadi hasil PoC WDT di atas hanya membuktikan host dan sesi
tersebut; ia belum menutup semua kasus SCK, ID display, atau mirror state.

SDK macOS 27.2 menyediakan `CGGetOnlineDisplayList`, `CGDisplayIsOnline`, dan
`CGDisplayIsInMirrorSet`. WDT kini memeriksa membership online lewat daftar
CoreGraphics, active-list lewat `CGDisplay::active_displays()`, dan status
mirror mentah (`0` = tidak mirrored, `1` = mirrored, nilai lain = unknown).
Validasi create menunggu sekitar dua detik untuk state online/aktif, sementara
enumerasi ScreenCaptureKit mencoba ulang hingga sepuluh kali bila ID belum
muncul. Error framework/izin tetap langsung dikembalikan. Jalur capture macOS
memiliki slot frame per SCStream dan menunggu maksimal satu interval frame;
tidak adanya frame baru tidak lagi
dicatat sebagai error tiap frame, sehingga desktop statis tidak memenuhi log
dengan timeout palsu dan stop tetap diperiksa berkala.

Sesi virtual saat ini dibatasi ke satu TV karena setiap pipeline membuat display
virtual sendiri. Mirror fisik boleh memilih beberapa TV; tiap SCStream memakai
slot terisolasi agar receiver tidak berebut frame.

Fallback `CGDisplayStream` tidak ditambahkan: SDK macOS 27 menandainya obsolete
sejak macOS 14/15. Jalur kompatibilitas baru perlu dasar uji lintas versi dan
gerbang availability, bukan dipasang otomatis dari satu PR pihak ketiga.

### 1.3 Risiko & mitigasi

| Risiko | Tingkat | Mitigasi |
|---|---|---|
| API privat berubah di major release macOS | Sedang | Isolasi di satu modul (`vdisplay/macos`), preflight ABI/runtime symbols, error saat gagal, toggle eksperimental default OFF; preflight tidak menguji perilaku |
| Display virtual sempat jadi **main display** / masuk mirror set | Sedang | Referensi MIT menangani ini via `CGConfigureDisplayOrigin` + observer `NSApplicationDidChangeScreenParameters`; PoC sudah memverifikasi main display tetap (langkah 5) — R5b wajib port logika guard |
| Symbol privat tak resolve di bawah hardened runtime | Rendah | `objc_getClass` runtime lookup; probe melaporkan jelas bila gagal (bukan crash) |
| Distribusi (App Store) | Tidak relevan | WDT didistribusikan langsung (Tauri), bukan App Store |

### 1.4 Catatan lisensi (penting)

- Referensi API shape: **node-mac-virtual-display (MIT)** — boleh dirujuk/diadaptasi.
- **rustscreen: lisensi belum final (all rights reserved)** — kode TIDAK disalin;
  hanya dipakai sebagai bukti kelayakan.
- Binding kita ditulis sendiri via `objc2` `msg_send` ke kelas privat; tidak ada
  kode pihak ketiga yang di-vendor.

---

## Bagian 2 — Windows

### 2.1 Strategi driver

Perbandingan IDD (dari README proyek terkait):

| Proyek | IddCx | Signed | Controller | Bahasa |
|---|---|---|---|---|
| `virtual-display-rs` | 1.5 | ❌ | ✅ | Rust |
| `RustDeskIddDriver` | 1.2 | ❌ | 🆗 | Rust |
| `Virtual-Display-Driver (HDR)` | 1.10 | ✅ | ❌ | C++ |
| `parsec-vdd` | 1.5 | ✅ | ✅ | proprietary |

Kebutuhan inti (blueprint R5): "virtual display wajib dilepas tanpa
meninggalkan konfigurasi rusak" + persist per-TV ⇒ butuh **plug/unplug + set
mode programatik**. Hanya opsi yang punya *controller* (virtual-display-rs,
parsec-vdd). Tidak memakai driver proprietary pihak ketiga ⇒ **basis:
`virtual-display-rs`** (Rust, IddCx 1.5, controller), di-fork/diadaptasi.

### 2.2 Fase & gerbang

1. **R5b-dev**: fork/adapt driver, instal dengan **test-signing** di host
   Windows; validasi lifecycle (create/remove, modes, capture oleh pipeline WDT,
   cleanup saat Stop/crash/sleep-wake/device-change).
2. **Gerbang rilis user**: Extended Windows baru diaktifkan setelah
   **attestation signing** (EV cert + Hardware Dev Center). Sebelum itu,
   capability = "butuh mode pengembang" (opsi disabled untuk user normal).
3. **Opsional (terpisah)**: deteksi driver signed yang sudah terpasang di mesin
   user sebagai backend kompatibilitas. Tidak memblokir R5b.

**Beban/ops yang harus disadari:** EV code-signing cert (~biaya tahunan) +
proses attestation Microsoft. Karena itu dipisah sebagai gerbang rilis.

### 2.3 Runbook validasi (dijalankan saat host Windows tersedia)

> Tidak ada host Windows di lingkungan pengembangan saat R5a. Semua item di
> bawah berstatus **belum dijalankan**.

Sekaligus menutup utang validasi **R4 Windows**:

1. `bcdedit /set testsigning on` + reboot; verifikasi watermark test mode.
2. `pnputil /add-driver <inf> /install` — driver virtual display muncul.
3. `cargo check --target x86_64-pc-windows-msvc` (sudah hijau dari macOS) →
   `cargo test --workspace` di Windows (build + unit asli).
4. **R4 audio WASAPI**: jalankan sender, putar audio sistem, verifikasi
   `sent_ms == packets×20` dan capture menghasilkan sampel.
5. **R4 encoder MF**: `capture_encode_test` → ffmpeg decode; soak
   `pipeline_soak` (RSS datar? — perbaikan reuse buffer Windows belum
   divalidasi runtime).
6. **R5 driver**: create/remove virtual display via IOCTL; muncul di
   `available_displays()`; capture; cleanup setelah crash/Stop; sleep/wake.

---

## Langkah berikutnya

1. Extended macOS tetap eksperimental sampai diuji pada versi OS minimum yang
   didukung, serta melewati sleep/wake, hot-plug, perubahan mode, Stop/Start
   berulang, dan pemulihan layout.
2. R5b Windows tetap menunggu host Windows/WDK untuk implementasi dan signing.
3. Riset adaptive bitrate WDT perlu mengalirkan metrik receiver ke sender dan
   mengubah rate encoder secara dinamis; saat ini metrik WebRTC Android hanya
   dipakai untuk overlay dan encoder sender memakai quality/cap statis. Uji
   jaringan campuran dari T6 juga belum lengkap.
4. R6 (polish) tetap dapat dikerjakan paralel tanpa host Windows.
