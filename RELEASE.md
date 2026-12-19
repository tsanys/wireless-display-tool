# Rilis (R9)

Panduan membuat rilis GitHub berisi tiga artefak:

| Artefak | Platform | Format | Job CI |
|---|---|---|---|
| `wdt-sender-<tag>-macos-universal.dmg` | macOS (arm64 + x86_64) | Tauri `.dmg` | `macos` |
| `wdt-sender-<tag>-windows-x64-setup.exe` | Windows x64 | Tauri NSIS | `windows` |
| `wdt-receiver-<tag>-android.apk` | Android TV | Gradle `assembleDebug` | `android` |

> **Status signing: UNSIGNED / adhoc.** Artefak awal belum ditandatangani
> (macOS tanpa notarization, Windows tanpa sertifikat, Android memakai debug
> keystore). Lihat bagian *Signing* di bawah untuk konsekuensinya.

## Cara membuat rilis

Workflow: `.github/workflows/release.yml`.

### Opsi A — tag (jalur normal)

```bash
git tag v0.1.0
git push origin v0.1.0
```

Workflow berjalan untuk tag `v*`, membangun ketiga artefak, lalu membuat
GitHub Release bertajuk `Wireless Display Tool v0.1.0` dengan catatan rilis
otomatis (`--generate-notes`) dan file `SHA256SUMS` untuk memeriksa integritas
unduhan.

### Opsi B — manual (publish / unggah ulang)

Jalankan `Release` via **Actions → Release → Run workflow** dan isi tag yang
sudah ada serta sudah dipush (mis. `v0.1.3`). Workflow membangun tepat commit
tag itu, terlepas dari branch yang dipilih saat menjalankan workflow. Ini
**bukan dry run**: setelah build selesai, job publish akan membuat atau
memperbarui GitHub Release. Jika Release dengan tag tersebut sudah ada,
artefak akan diunggah ulang (`--clobber`). Jangan gunakan tag versi baru untuk
sekadar menguji build.

Untuk menguji build tanpa publish, workflow perlu memiliki input `dry_run` dan
menonaktifkan job publish saat input tersebut aktif.

## Konsekuensi artefak unsigned

- **macOS**: Gatekeeper memblokir aplikasi tanpa notarization dan
  menampilkannya sebagai unidentified developer. Jangan sarankan pengguna
  melewati Gatekeeper atau menghapus atribut karantina
  (`xattr -dr com.apple.quarantine`); minta mereka menunggu rilis
  ber-signing/notarized atau build dari source. Untuk menghilangkan peringatan
  perlu Apple Developer ID + notarization (`APPLE_CERTIFICATE`, `APPLE_ID`,
  `APPLE_TEAM_ID`, `APPLE_PASSWORD`).
- **Windows**: SmartScreen menampilkan peringatan "Windows protected your PC"
  untuk artefak tanpa sertifikat. Jangan sarankan pengguna menekan
  *Run anyway* secara buta; verifikasi hash + build provenance dulu atau build
  dari source. Untuk menghilangkannya perlu sertifikat code-signing
  (`tauri.conf.json` → `bundle.windows.certificateThumbprint` atau secrets di
  CI).
- **Android**: APK ditandatangani **debug keystore** sehingga dapat dipasang
  langsung (sideload), tetapi tidak untuk Play Store dan tidak dapat
  di-`update` dengan build ber-keystore rilis. Untuk rilis produksi perlu
  keystore + `signingConfigs` di `receiver-app/app/build.gradle.kts` dan secret
  CI (`ANDROID_KEYSTORE_BASE64`, `ANDROID_KEYSTORE_PASSWORD`, dll).

Setiap job build melampirkan **build provenance attestation** GitHub
(`actions/attest-build-provenance`) untuk artefak yang dihasilkan. Attestation
membuktikan artefak dibuat oleh workflow rilis resmi dari commit tag tertentu,
tetapi tidak menggantikan code signing/notarization untuk identitas publisher.

## Menyiapkan signing (nanti)

1. **macOS**: buat Developer ID Application cert, ekspor `.p12`, tambahkan
   sebagai secret GitHub; Tauri menandatangani otomatis bila env
   `APPLE_CERTIFICATE`/`APPLE_SIGNING_IDENTITY` tersedia, lalu notarize via
   `APPLE_ID`/`APPLE_PASSWORD`/`APPLE_TEAM_ID`.
2. **Windows**: beli sertifikat EV/OV, simpan di runner (atau gunakan
   `tauri-apps/tauri-action` dengan secret PFX), set thumbprint.
3. **Android**: `keytool -genkeypair` → keystore; simpan base64 di secret;
   tambahkan `signingConfigs.release` + `buildTypes.release.signingConfig`.

Setelah signing aktif, perbarui tabel di atas dan hapus catatan unsigned.

## Versi

Samakan versi aplikasi sebelum tag:

- `sender-app/package.json` dan `sender-app/package-lock.json` → `version`
- `sender-app/src-tauri/tauri.conf.json` → `version`
- `sender-app/src-tauri/Cargo.toml` dan `core/Cargo.toml` → package `version`
  (dipakai metadata diagnostics, mDNS, dan signaling)
- `receiver-app/app/build.gradle.kts` → `versionName` dan naikkan `versionCode`

## Verifikasi manual artefak

Di macOS atau Linux, setelah mengunduh semua file release ke folder yang sama,
jalankan:

```bash
shasum -a 256 -c SHA256SUMS
```

Lalu verifikasi build provenance dengan GitHub CLI (`gh`):

```bash
gh attestation verify wdt-sender-<tag>-macos-universal.dmg \
  --repo tsanys/wireless-display-tool
gh attestation verify wdt-sender-<tag>-windows-x64-setup.exe \
  --repo tsanys/wireless-display-tool
gh attestation verify wdt-receiver-<tag>-android.apk \
  --repo tsanys/wireless-display-tool
```

`SHA256SUMS` mendeteksi file rusak/berubah dibanding manifest, sedangkan
attestation memverifikasi artefak dibangun oleh workflow rilis resmi pada repo
ini. Keduanya **tidak** menggantikan code signing atau notarization; sampai
signing aktif, jangan sarankan pengguna menonaktifkan Gatekeeper/SmartScreen.

- **.dmg**: buka di macOS, pastikan aplikasi berjalan dan dapat menemukan TV
  (butuh izin Screen Recording + Local Network).
- **.exe**: jalankan installer di Windows, pastikan shortcut dibuat dan app
  terbuka (butuh Windows Media Foundation untuk capture).
- **.apk**: `adb install -r wdt-receiver-<tag>-android.apk` di Android TV,
  pastikan app terbuka dan menampilkan layar setup.
