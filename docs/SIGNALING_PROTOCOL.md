# WDT Signaling Protocol — v1

Kontrak signaling antara **sender app** (laptop, embed server) dan
**receiver app** (Android TV). Dokumen ini adalah referensi implementasi
(T5 Kotlin) — single source of truth kode ada di
`core/src/signaling/protocol.rs`; keduanya harus sinkron.

- Transport: WebSocket, endpoint `ws://<sender-ip>:8420/ws`
  - **Peringatan keamanan:** v1 memakai `ws://` tanpa enkripsi di LAN
    tepercaya. Token pairing, SDP, dan ICE dapat disadap oleh pihak lain di
    segmen jaringan yang sama; media tetap terenkripsi DTLS/SRTP. Jangan pakai
    di jaringan publik/tidak tepercaya. Lihat `SECURITY.md`.
- Encoding: JSON text frame, satu pesan per frame
- Discriminator: field `"type"` (camelCase untuk semua field)
- Versi protokol: `proto: 1`

## Peran & topologi

| Peran | Dari mana | Token | Jumlah |
|---|---|---|---|
| `sender` | loopback saja (127.0.0.1/::1) | wajib secret per-run `senderToken` di query WS | maks 1 |
| `receiver` | LAN mana pun | **wajib** token pairing 6-digit (hello) | beberapa aktif |

- Token 6-digit numeric dibuat ulang setiap sender app dibuka. Token tidak
  dipersist, sehingga kode dari launch sebelumnya tidak dapat dipakai lagi.
- Receiver dengan `deviceId` yang sama ditolak (`error unexpected`, "deviceId sudah terdaftar") alih-alih menggantikan koneksi lama; receiver lain tetap terhubung bersamaan.
- Semua pesan selain `hello` sebelum handshake → `error unexpected`.
- Upgrade WebSocket dengan header `Origin` (halaman browser) ditolak; hanya klien native yang diizinkan.

## Pesan client → server

### `hello` — handshake
```json
{"type":"hello","role":"receiver","proto":1,"token":"123456","deviceId":"8e71…","deviceName":"TV Ruang Keluarga","caps":{"audio":true}}
{"type":"hello","role":"sender","proto":1}
```
| Field | Tipe | Wajib | Catatan |
|---|---|---|---|
| `role` | `"sender" \| "receiver"` | ya | |
| `proto` | number | ya | selain 1 → `protoMismatch` |
| `token` | string | receiver: ya; sender: tidak | 6 digit |
| `deviceId` | string | tidak | identity instalasi receiver yang stabil |
| `deviceName` | string | tidak | nama perangkat yang dapat diubah user |
| `caps` | object | tidak | kemampuan receiver; **absen = receiver lama** |

`caps` (v1, aditif — tidak bump `proto`):
| Field | Tipe | Arti |
|---|---|---|
| `audio` | bool | receiver dapat memutar Opus (AudioTrack + audio focus) |

Receiver lama tidak mengirim `caps` → sender memakai offer **video-only**
(tanpa regresi). Sender lama mengabaikan `caps` (serde default) — aman dua arah.

### `sessionConfig` — konfigurasi audio sesi (sender → receiver)
```json
{"type":"sessionConfig","receiverId":"tv-living","audio":{"enabled":true,"route":"tv","channels":2,"sampleRate":48000,"codec":"opus"}}
```
Sender menyertakan `receiverId` ketika ada beberapa TV. Field ini opsional
untuk kompatibilitas protokol lama; bila absen, server hanya merelay jika
tepat satu receiver aktif.
| Field | Tipe | Arti |
|---|---|---|
| `audio.enabled` | bool | audio media aktif (route TV/Both). **Receiver tidak boleh mengambil audio focus bila false.** |
| `audio.route` | `"laptop" \| "tv" \| "both" \| "muted"` | route dipilih user |
| `audio.channels` | number | 2 |
| `audio.sampleRate` | number | 48000 |
| `audio.codec` | string | `"opus"` |

Dikirim sender **setelah offer** dan **setiap route berubah** (live switching
tanpa renegosiasi). m=audio selalu dinegosiasikan bila `caps.audio=true`,
sehingga mengganti TV↔Laptop hanya mengaktifkan/menonaktifkan pengiriman
sample — video tidak pernah terputus. Receiver lama mem-parse ini sebagai
tipe tak dikenal dan mengabaikannya.

### `offer` — SDP offer (hanya sender)
```json
{"type":"offer","receiverId":"tv-living","sdp":"v=0\r\n..."}
```

### `answer` — SDP answer (hanya receiver)
```json
{"type":"answer","sdp":"v=0\r\n..."}
```

### `ice` — trickle ICE (dua arah)
```json
{"type":"ice","receiverId":"tv-living","candidate":{"candidate":"candidate:1 udp 2130706431 192.168.1.5 50000 typ host","sdpMid":"0","sdpMLineIndex":0}}
```
`receiverId` disertakan oleh sender; untuk pesan dari receiver, server
menambahkan ID receiver berdasarkan koneksi WebSocket.

### `setRemoteInputEnabled` dan `remoteInput` — opt-in keyboard
Sender mengirim status opt-in, default `false` setiap sesi sender:
```json
{"type":"setRemoteInputEnabled","enabled":true}
```
Receiver mengirim tombol saat statusnya aktif:
```json
{"type":"remoteInput","key":"arrowUp","pressed":true}
```
Key yang diizinkan: `arrowUp`, `arrowDown`, `arrowLeft`, `arrowRight`,
`enter`, `escape`, `backspace`, `tab`, `space`. Sender memprosesnya hanya
untuk TV yang sedang streaming. Implementasi sekarang hanya mem-post tombol
keyboard ke macOS setelah izin sistem diberikan; mouse belum termasuk.
Tombol Android TV Back dan Menu tetap ditangani lokal oleh receiver.

### `bye` — tutup sesi sopan
```json
{"type":"bye","receiverId":"tv-living","reason":"mirror-stop"}
```
Sender mengisi `receiverId` untuk menghentikan atau mengakhiri satu TV.

## Pesan server → client

### `helloOk`
```json
{"type":"helloOk","proto":1,"server":"wdt/0.1.0"}
```

### `receiverJoined` — receiver baru masuk (ke sender)
```json
{"type":"receiverJoined","deviceId":"8e71…","deviceName":"TV Ruang Keluarga","caps":{"audio":true}}
```
Dikirim ke sender setiap receiver berhasil hello. Dipakai UI sender
untuk menampilkan TV yang siap. Sender sebaiknya menunggu pesan ini
sebelum mengirim `offer` (offer tanpa receiver aktif ditolak
`unexpected`). `deviceName` dan `caps` diteruskan apa adanya dari hello;
field yang absen menandakan receiver versi lama.

### `receiverLeft` — satu receiver terputus
```json
{"type":"receiverLeft","deviceId":"tv-living","reason":"peerDisconnected"}
```
Sender membuang peer TV tersebut tanpa mengakhiri TV lain.

### `remoteInputState` dan `remoteInput` — status dan tombol remote
Server meneruskan status opt-in kepada setiap receiver, lalu mengirim key
receiver ke sender hanya saat status aktif:
```json
{"type":"remoteInputState","enabled":true}
{"type":"remoteInput","receiverId":"tv-living","key":"arrowUp","pressed":true}
```

### `offer` / `answer` / `ice` / `sessionConfig` — relay per receiver
Server menyertakan `receiverId` pada pesan jawaban dan relay lain untuk
memisahkan PeerConnection. Receiver tidak perlu menyertakannya pada `answer`
atau ICE keluar; koneksi WebSocket menentukan ID sumbernya. Extra fields dan
pesan fitur yang tidak dikenal aman diabaikan receiver lama. Protokol tetap
v1 karena perubahan ini aditif.

### `error`
```json
{"type":"error","code":"badToken","message":"token tidak cocok"}
```
| `code` | Arti | Koneksi ditutup? |
|---|---|---|
| `badToken` | token salah/absen | ya |
| `senderTaken` | slot sender sudah dipakai | ya |
| `senderBusy` | error legacy karena receiver lain sudah aktif; server multi-receiver tidak lagi mengirim kode ini | — |
| `protoMismatch` | `proto` berbeda | ya |
| `unexpected` | pesan tidak valid untuk state/role | tidak selalu |
| `internalError` | kesalahan server | ya |

### `bye` — lawan disconnect / akhir mirror
```json
{"type":"bye","receiverId":"tv-living","reason":"peerDisconnected"}
```
`reason` umum:
| `reason` | Arti | Respons receiver yang diharapkan |
|---|---|---|
| `mirror-stop` | sender berhenti mirroring (tombol Stop) — **sesi signaling tetap hidup** | buang peer, re-arm; JANGAN tutup WS (offer berikutnya langsung diproses) |
| `replaced` | koneksi baru dari instalasi receiver yang sama menggantikan socket lama | buang peer lama dan proses koneksi baru |
| `peerDisconnected` | lawan benar-benar putus | kembali ke layar scan |
| `user-stop` | shutdown sesi (warisan; kini `mirror-stop` untuk Stop mirroring) | kembali ke layar scan |

## Routing audio (R4)

| Route | Media audio ke TV | Output lokal OS |
|---|---|---|
| `laptop` | tidak | tidak diubah |
| `tv` | ya | tidak diubah (local mute tidak dijamin API publik) |
| `both` | ya | tidak diubah |
| `muted` | tidak | tidak diubah |

- Sumber konten = **audio sistem sender** (bukan mikrofon).
- Codec: **Opus 48 kHz stereo**, paket 20 ms. RTP timestamp dihitung
  webrtc-rs dari akumulasi durasi sample → monotonik tanpa drift.
- Negosiasi: `m=audio` disertakan sejak offer bila `caps.audio=true`;
  route hanya mengatur pengiriman sample (`sessionConfig.audio.enabled`).
- Kompatibilitas: receiver lama (tanpa `caps`) → offer video-only,
  perilaku R3 tidak berubah. Tidak ada bump `proto`.

## Flow normal (happy path)

```
Sender(loopback)                Server                   Receiver(LAN)
      |-- hello{sender} -------->|                            |
      |<------------- helloOk ---|                            |
      |                          |<------ hello{token} -------|
      |                          |--- helloOk --------------->|  (token divalidasi)
      |-- offer{sdp} ----------->|--- offer{sdp} ------------>|
      |<-------------------------|<------ answer{sdp} --------|
      |-- ice{cand} ------------>|--- ice{cand} ------------->|
      |<-------------------------|<------ ice{cand} ----------|
      |        ... WebRTC P2P terbentuk (DTLS/SRTP) ...       |
```

Catatan: sender selalu offerer (sesuai T3). Trickle ICE: kirim
kandidat segera setelah answer di-set; kandidat sebelum answer di antre
oleh kedua sisi.

## mDNS (discovery otomatis)

- Service type: `_wdt._tcp.local.`
- Instance name: `WDT <displayName>` (dinormalisasi agar valid untuk mDNS)
- TXT record:

| Key | Contoh | Arti |
|---|---|---|
| `proto` | `1` | versi protokol signaling |
| `ver` | `0.1.0` | versi sender app |
| `id` | `9b4f…` | identity instalasi sender yang stabil |
| `name` | `Laptop Pandu` | nama sender yang dapat diubah user |

- Port ada di record SRV; IP di record A/AAAA. Receiver Android memakai
  NSD API dengan bentuk service type **tanpa domain**: `_wdt._tcp`
  (`NsdManager.discoverServices("_wdt._tcp", PROTOCOL_DNS_SD)`); bentuk
  `_wdt._tcp.local.` adalah notasi DNS-SD penuh yang dipakai advertiser
  (`mdns-sd` di Rust). Keduanya merujuk service yang sama.
- Token pairing **tidak** di-advertise di TXT record
  supaya tidak bocor ke seluruh LAN; receiver tetap harus memasukkannya
  (dari layar sender atau QR).

## Fallback manual (mDNS diblokir)

Receiver menyediakan form input `ip:port:token` (atau scan QR berisi
string yang sama). Format pairing: `192.168.1.5:8420:123456`.
