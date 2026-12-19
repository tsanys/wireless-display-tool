//! Embedded signaling server (axum WebSocket).
//!
//! Menangani pairing token + relay SDP/ICE antara sender (WAJIB loopback)
//! dan beberapa receiver LAN ber-token. Lihat
//! `docs/SIGNALING_PROTOCOL.md` untuk kontrak pesan.

use std::collections::HashMap;
use std::net::{IpAddr, SocketAddr};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex as StdMutex};
use std::time::{Duration, Instant};

use axum::Router;
use axum::extract::ws::{Message, WebSocket, WebSocketUpgrade};
use axum::extract::{ConnectInfo, Query, State};
use axum::http::{HeaderMap, StatusCode, header};
use axum::response::IntoResponse;
use axum::routing::get;
use futures_util::{SinkExt, StreamExt};
use subtle::ConstantTimeEq;
use tokio::net::TcpListener;
use tokio::sync::mpsc;

use super::protocol::{
    ClientMsg, ErrorCode, PROTO_VERSION, ReceiverCaps, Role, ServerMsg, WS_PATH, server_ident,
};

/// Kapasitas antrean keluar per-koneksi. Penuh = peer tidak membaca → putus.
const OUTBOX_CAPACITY: usize = 64;
/// Batas ukuran frame/pesan WS (SDP offer/answer muat di 64 KiB).
const MAX_WS_FRAME_SIZE: usize = 64 * 1024;
/// Batas koneksi pra-handshake (belum hello) per alamat IP.
const MAX_PENDING_PER_IP: usize = 8;
/// Batas waktu menerima `hello` setelah koneksi dibuka.
const HELLO_TIMEOUT: Duration = Duration::from_secs(5);
/// Batas panjang field identitas receiver dari `hello`.
const MAX_DEVICE_ID_LEN: usize = 64;
const MAX_DEVICE_NAME_LEN: usize = 64;
/// Throttle pairing receiver per-IP.
const AUTH_VERIFY_DELAY: Duration = Duration::from_millis(50);
const AUTH_FAILURE_BASE_DELAY: Duration = Duration::from_millis(100);
const AUTH_FAILURE_MAX_DELAY: Duration = Duration::from_secs(2);
const AUTH_MAX_FAILURES: u32 = 5;
const AUTH_BAN_DURATION: Duration = Duration::from_secs(30);

/// Pesan untuk task penulis WS: kirim JSON atau tutup dengan handshake.
enum OutBox {
    Msg(ServerMsg),
    Close,
}

/// Kanal keluar per-koneksi dengan penanda backpressure.
#[derive(Clone)]
struct PeerTx {
    tx: mpsc::Sender<OutBox>,
    overflow: Arc<AtomicBool>,
}

impl PeerTx {
    fn new(tx: mpsc::Sender<OutBox>, overflow: Arc<AtomicBool>) -> Self {
        Self { tx, overflow }
    }

    /// Coba antrekan pesan tanpa memblokir. Antrean penuh menandai koneksi
    /// untuk diputus (peer lambat/tidak membaca).
    fn try_send(&self, item: OutBox) -> bool {
        match self.tx.try_send(item) {
            Ok(()) => true,
            Err(mpsc::error::TrySendError::Full(_)) => {
                self.overflow.store(true, Ordering::Relaxed);
                false
            }
            Err(mpsc::error::TrySendError::Closed(_)) => false,
        }
    }

    fn same_channel(&self, other: &Self) -> bool {
        self.tx.same_channel(&other.tx)
    }

    fn is_overflowed(&self) -> bool {
        self.overflow.load(Ordering::Relaxed)
    }
}

#[derive(Clone)]
struct ReceiverSlot {
    id: String,
    device_name: Option<String>,
    caps: Option<ReceiverCaps>,
    tx: PeerTx,
}

#[derive(Default)]
struct Slots {
    sender: Option<PeerTx>,
    receivers: HashMap<String, ReceiverSlot>,
    remote_input_enabled: bool,
}

#[derive(Default)]
struct AuthAttempt {
    failures: u32,
    banned_until: Option<Instant>,
}

struct SharedState {
    slots: tokio::sync::Mutex<Slots>,
    /// Token pairing 6-digit aktif untuk sesi server ini.
    token: String,
    /// Secret per-run hanya untuk klien sender native (loopback).
    sender_token: String,
    /// Throttle percobaan token receiver per-IP.
    auth: StdMutex<HashMap<IpAddr, AuthAttempt>>,
    /// Jumlah koneksi pra-hello per-IP.
    pending: Arc<StdMutex<HashMap<IpAddr, usize>>>,
}

impl SharedState {
    fn with_token(token: Option<String>) -> Self {
        Self {
            slots: tokio::sync::Mutex::new(Slots::default()),
            token: token.unwrap_or_else(|| format!("{:06}", fastrand::u32(0..1_000_000))),
            sender_token: format!("{:016x}{:016x}", fastrand::u64(..), fastrand::u64(..)),
            auth: StdMutex::new(HashMap::new()),
            pending: Arc::new(StdMutex::new(HashMap::new())),
        }
    }

    fn ban_remaining(&self, ip: IpAddr) -> Option<Duration> {
        let now = Instant::now();
        let mut auth = self.auth.lock().unwrap_or_else(|e| e.into_inner());
        let attempt = auth.get_mut(&ip)?;
        match attempt.banned_until {
            Some(until) if until > now => Some(until - now),
            Some(_) => {
                attempt.banned_until = None;
                attempt.failures = 0;
                None
            }
            None => None,
        }
    }

    fn record_auth_failure(&self, ip: IpAddr) -> Duration {
        let now = Instant::now();
        let mut auth = self.auth.lock().unwrap_or_else(|e| e.into_inner());
        if auth.len() > 4096 {
            auth.retain(|_, entry| entry.banned_until.is_some_and(|until| until > now));
        }
        let attempt = auth.entry(ip).or_default();
        if attempt.banned_until.is_some_and(|until| until <= now) {
            attempt.banned_until = None;
            attempt.failures = 0;
        }
        attempt.failures = attempt.failures.saturating_add(1);
        if attempt.failures >= AUTH_MAX_FAILURES {
            let extra = attempt.failures - AUTH_MAX_FAILURES;
            let multiplier = 1u32 << extra.min(4);
            attempt.banned_until = Some(now + AUTH_BAN_DURATION * multiplier);
        }
        let shift = attempt.failures.saturating_sub(1).min(5);
        AUTH_FAILURE_BASE_DELAY
            .saturating_mul(1u32 << shift)
            .min(AUTH_FAILURE_MAX_DELAY)
    }

    fn clear_auth_failures(&self, ip: IpAddr) {
        self.auth
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .remove(&ip);
    }
}

/// Penjaga hitungan koneksi pra-handshake; di-drop saat koneksi selesai
/// (atau bila upgrade dibatalkan).
struct PendingGuard {
    pending: Arc<StdMutex<HashMap<IpAddr, usize>>>,
    ip: IpAddr,
}

impl Drop for PendingGuard {
    fn drop(&mut self) {
        let mut pending = self.pending.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(count) = pending.get_mut(&self.ip) {
            *count = count.saturating_sub(1);
            if *count == 0 {
                pending.remove(&self.ip);
            }
        }
    }
}

fn constant_time_eq(a: &str, b: &str) -> bool {
    a.len() == b.len() && bool::from(a.as_bytes().ct_eq(b.as_bytes()))
}

/// Bersihkan field identitas receiver: buang karakter kontrol, batasi panjang.
fn sanitize_device_field(raw: &str, max_chars: usize) -> Option<String> {
    let cleaned: String = raw
        .chars()
        .filter(|c| !c.is_control())
        .take(max_chars)
        .collect();
    let trimmed = cleaned.trim();
    if trimmed.is_empty() {
        None
    } else {
        Some(trimmed.to_string())
    }
}

/// Handle server yang sedang berjalan.
pub struct SignalingServer {
    /// Address yang di-bind (port ephemeral akurat kalau minta port 0).
    pub local_addr: SocketAddr,
    /// Token pairing aktif.
    pub token: String,
    /// Secret per-run untuk klien sender native (query `senderToken`).
    pub sender_token: String,
    shutdown: mpsc::Sender<()>,
}

impl SignalingServer {
    /// Hentikan server (task axum berakhir; koneksi WS ditutup OS).
    pub async fn stop(&self) {
        let _ = self.shutdown.send(()).await;
    }
}

static CONN_ID: AtomicU64 = AtomicU64::new(1);

/// Spawn signaling server di `addr` (pakai port 0 untuk ephemeral).
///
/// Token di-generate acak per start. Untuk token yang stabil lintas restart
/// (agar TV tidak perlu ketik ulang), pakai [`spawn_with_token`].
pub async fn spawn(bind_addr: SocketAddr) -> std::io::Result<SignalingServer> {
    spawn_with_token(bind_addr, None).await
}

/// Spawn signaling server dengan token pairing tertentu.
///
/// `Some(token)` dipakai apa adanya (dipersist caller, mis. app-data);
/// `None` menghasilkan token acak 6-digit.
pub async fn spawn_with_token(
    bind_addr: SocketAddr,
    token: Option<String>,
) -> std::io::Result<SignalingServer> {
    let state = Arc::new(SharedState::with_token(token));
    let token = state.token.clone();
    let sender_token = state.sender_token.clone();

    let app = Router::new()
        .route(WS_PATH, get(ws_upgrade))
        .with_state(state);

    let listener = TcpListener::bind(bind_addr).await?;
    let local_addr = listener.local_addr()?;

    let (shutdown_tx, mut shutdown_rx) = mpsc::channel::<()>(1);
    tokio::spawn(async move {
        axum::serve(
            listener,
            app.into_make_service_with_connect_info::<SocketAddr>(),
        )
        .with_graceful_shutdown(async move {
            let _ = shutdown_rx.recv().await;
        })
        .await
        .ok();
    });

    Ok(SignalingServer {
        local_addr,
        token,
        sender_token,
        shutdown: shutdown_tx,
    })
}

async fn ws_upgrade(
    State(state): State<Arc<SharedState>>,
    ConnectInfo(peer_addr): ConnectInfo<SocketAddr>,
    headers: HeaderMap,
    Query(query): Query<HashMap<String, String>>,
    ws: WebSocketUpgrade,
) -> impl IntoResponse {
    // Browser selalu mengirim Origin pada WebSocket. Backend native (sender
    // loopback & receiver Android) tidak mengirimnya; tolak halaman web.
    if headers.contains_key(header::ORIGIN) {
        return (StatusCode::FORBIDDEN, "origin browser tidak diizinkan").into_response();
    }
    let host_ok = headers
        .get(header::HOST)
        .and_then(|value| value.to_str().ok())
        .is_some_and(|host| {
            !host.is_empty() && !host.chars().any(|c| c.is_control() || c.is_whitespace())
        });
    if !host_ok {
        return (StatusCode::BAD_REQUEST, "host tidak valid").into_response();
    }

    {
        let mut pending = state.pending.lock().unwrap_or_else(|e| e.into_inner());
        let count = pending.entry(peer_addr.ip()).or_insert(0);
        if *count >= MAX_PENDING_PER_IP {
            return (StatusCode::TOO_MANY_REQUESTS, "terlalu banyak koneksi").into_response();
        }
        *count += 1;
    }
    let guard = PendingGuard {
        pending: state.pending.clone(),
        ip: peer_addr.ip(),
    };
    let sender_auth = query.get("senderToken").cloned();

    tracing::debug!(%peer_addr, "WS connect");
    ws.max_message_size(MAX_WS_FRAME_SIZE)
        .max_frame_size(MAX_WS_FRAME_SIZE)
        .on_upgrade(move |socket| async move {
            let _guard = guard;
            handle_socket(state, peer_addr, socket, sender_auth).await;
        })
}

fn resolve_receiver_id(
    receivers: &HashMap<String, ReceiverSlot>,
    requested: Option<&str>,
) -> Option<String> {
    match requested {
        Some(id) if receivers.contains_key(id) => Some(id.to_string()),
        Some(_) => None,
        None if receivers.len() == 1 => receivers.keys().next().cloned(),
        None => None,
    }
}

/// Kirim error lalu tutup slot — helper sinkron (non-blocking).
fn send_error(tx: &PeerTx, code: ErrorCode, message: &str) {
    let _ = tx.try_send(OutBox::Msg(ServerMsg::Error {
        code,
        message: message.to_string(),
    }));
}

/// Kirim pesan biasa.
fn send_msg(tx: &PeerTx, msg: ServerMsg) {
    let _ = tx.try_send(OutBox::Msg(msg));
}

/// Tutup koneksi dengan WS close handshake yang benar.
fn send_close(tx: &PeerTx) {
    let _ = tx.try_send(OutBox::Close);
}

async fn handle_socket(
    state: Arc<SharedState>,
    peer_addr: SocketAddr,
    socket: WebSocket,
    sender_auth: Option<String>,
) {
    let conn_id = CONN_ID.fetch_add(1, Ordering::Relaxed);
    let (mut ws_sink, mut ws_stream) = socket.split();

    // Kanal penulis terbatas: peer yang tidak membaca diputus, bukan
    // dibiarkan menumpuk memori tanpa batas.
    let (raw_tx, mut out_rx) = mpsc::channel::<OutBox>(OUTBOX_CAPACITY);
    let out_tx = PeerTx::new(raw_tx, Arc::new(AtomicBool::new(false)));

    // Role dikunci saat hello; sebelum itu pesan ditolak.
    let mut role: Option<Role> = None;
    let mut receiver_id: Option<String> = None;
    let mut notify_remote_input: Option<bool> = None;
    let mut reset_remote_input: Vec<PeerTx> = Vec::new();
    // Receiver yang sudah ada dikirim setelah helloOk bila sender datang belakangan.
    let mut notify_joined: Vec<ReceiverSlot> = Vec::new();

    // Task penulis: ServerMsg -> WS text frame; Close -> close handshake.
    let writer = tokio::spawn(async move {
        while let Some(item) = out_rx.recv().await {
            match item {
                OutBox::Msg(msg) => {
                    let Ok(json) = serde_json::to_string(&msg) else {
                        continue;
                    };
                    if ws_sink.send(Message::Text(json.into())).await.is_err() {
                        break;
                    }
                }
                OutBox::Close => {
                    let _ = ws_sink.send(Message::Close(None)).await;
                    break;
                }
            }
        }
    });

    loop {
        if out_tx.is_overflowed() {
            break;
        }
        let next = if role.is_none() {
            match tokio::time::timeout(HELLO_TIMEOUT, ws_stream.next()).await {
                Ok(item) => item,
                Err(_) => {
                    send_error(&out_tx, ErrorCode::Unexpected, "timeout menunggu hello");
                    send_close(&out_tx);
                    break;
                }
            }
        } else {
            ws_stream.next().await
        };
        let Some(Ok(frame)) = next else {
            break;
        };
        match frame {
            Message::Text(text) => {
                let Ok(msg) = serde_json::from_str::<ClientMsg>(text.as_str()) else {
                    send_error(&out_tx, ErrorCode::Unexpected, "JSON tidak valid");
                    continue;
                };
                match msg {
                    ClientMsg::Hello {
                        role: wanted,
                        proto,
                        token,
                        device_id,
                        device_name,
                        caps,
                    } => {
                        if role.is_some() {
                            send_error(&out_tx, ErrorCode::Unexpected, "hello dua kali");
                            continue;
                        }
                        if proto != PROTO_VERSION {
                            send_error(
                                &out_tx,
                                ErrorCode::ProtoMismatch,
                                &format!("server proto {PROTO_VERSION}, client {proto}"),
                            );
                            continue;
                        }
                        match wanted {
                            Role::Sender => {
                                // Sender harus dari loopback DAN membawa secret
                                // per-run yang diberikan server ke proses native.
                                let authorized = peer_addr.ip().is_loopback()
                                    && sender_auth.as_deref().is_some_and(|presented| {
                                        constant_time_eq(presented, &state.sender_token)
                                    });
                                if !authorized {
                                    send_error(
                                        &out_tx,
                                        ErrorCode::BadToken,
                                        "sender butuh kredensial loopback yang valid",
                                    );
                                    send_close(&out_tx);
                                    break;
                                }
                                let mut slots = state.slots.lock().await;
                                if slots.sender.is_some() {
                                    send_error(
                                        &out_tx,
                                        ErrorCode::SenderTaken,
                                        "slot sender sudah terisi",
                                    );
                                    send_close(&out_tx);
                                    break;
                                }
                                slots.sender = Some(out_tx.clone());
                                slots.remote_input_enabled = false;
                                reset_remote_input =
                                    slots.receivers.values().map(|rx| rx.tx.clone()).collect();
                                // Kirim semua receiver setelah helloOk: sender
                                // memakai daftar ini untuk memilih tujuan streaming.
                                notify_joined = slots.receivers.values().cloned().collect();
                                role = Some(Role::Sender);
                            }
                            Role::Receiver => {
                                let ip = peer_addr.ip();
                                if let Some(remaining) = state.ban_remaining(ip) {
                                    tracing::warn!(
                                        %ip,
                                        remaining_ms = remaining.as_millis() as u64,
                                        "pairing sementara dibanned"
                                    );
                                    send_error(
                                        &out_tx,
                                        ErrorCode::BadToken,
                                        "terlalu banyak percobaan token; coba lagi nanti",
                                    );
                                    send_close(&out_tx);
                                    break;
                                }
                                // Delay konstan kecil di jalur verifikasi.
                                tokio::time::sleep(AUTH_VERIFY_DELAY).await;
                                let token = token.unwrap_or_default();
                                if !constant_time_eq(&token, &state.token) {
                                    let delay = state.record_auth_failure(ip);
                                    tokio::time::sleep(delay).await;
                                    send_error(&out_tx, ErrorCode::BadToken, "token pairing salah");
                                    send_close(&out_tx);
                                    break;
                                }
                                state.clear_auth_failures(ip);

                                let id = match device_id {
                                    None => format!("receiver-{conn_id}"),
                                    Some(raw) => {
                                        match sanitize_device_field(&raw, MAX_DEVICE_ID_LEN) {
                                            Some(id) => id,
                                            None => {
                                                send_error(
                                                    &out_tx,
                                                    ErrorCode::Unexpected,
                                                    "deviceId tidak valid",
                                                );
                                                send_close(&out_tx);
                                                break;
                                            }
                                        }
                                    }
                                };
                                let device_name = device_name.and_then(|name| {
                                    sanitize_device_field(&name, MAX_DEVICE_NAME_LEN)
                                });
                                let slot = ReceiverSlot {
                                    id: id.clone(),
                                    device_name,
                                    caps,
                                    tx: out_tx.clone(),
                                };
                                let mut slots = state.slots.lock().await;
                                // Jangan biarkan identitas yang sama menimpa
                                // koneksi lain yang masih hidup (eviction).
                                if slots.receivers.contains_key(&id) {
                                    send_error(
                                        &out_tx,
                                        ErrorCode::Unexpected,
                                        "deviceId sudah terdaftar",
                                    );
                                    send_close(&out_tx);
                                    break;
                                }
                                slots.receivers.insert(id.clone(), slot.clone());
                                if let Some(tx) = &slots.sender {
                                    send_msg(
                                        tx,
                                        ServerMsg::ReceiverJoined {
                                            device_id: Some(id.clone()),
                                            device_name: slot.device_name.clone(),
                                            caps: slot.caps,
                                        },
                                    );
                                }
                                notify_remote_input = Some(slots.remote_input_enabled);
                                receiver_id = Some(id);
                                role = Some(Role::Receiver);
                            }
                        }
                        send_msg(
                            &out_tx,
                            ServerMsg::HelloOk {
                                proto: PROTO_VERSION,
                                server: server_ident(),
                            },
                        );
                        if let Some(enabled) = notify_remote_input.take() {
                            // The receiver requires helloOk first during its
                            // handshake; feature state follows on the same WS.
                            send_msg(&out_tx, ServerMsg::RemoteInputState { enabled });
                        }
                        for receiver in reset_remote_input.drain(..) {
                            send_msg(&receiver, ServerMsg::RemoteInputState { enabled: false });
                        }
                        // Kirim receiverJoined SETELAH helloOk (urutan penting).
                        for receiver in notify_joined.drain(..) {
                            send_msg(
                                &out_tx,
                                ServerMsg::ReceiverJoined {
                                    device_id: Some(receiver.id),
                                    device_name: receiver.device_name,
                                    caps: receiver.caps,
                                },
                            );
                        }
                    }
                    ClientMsg::Offer {
                        receiver_id: requested_id,
                        sdp,
                    } => {
                        if role != Some(Role::Sender) {
                            send_error(&out_tx, ErrorCode::Unexpected, "offer hanya dari sender");
                            continue;
                        }
                        let slots = state.slots.lock().await;
                        let id = resolve_receiver_id(&slots.receivers, requested_id.as_deref());
                        match id.and_then(|id| slots.receivers.get(&id)) {
                            Some(receiver) => send_msg(
                                &receiver.tx,
                                ServerMsg::Offer {
                                    receiver_id: Some(receiver.id.clone()),
                                    sdp,
                                },
                            ),
                            None => send_error(
                                &out_tx,
                                ErrorCode::Unexpected,
                                "receiver tujuan tidak terhubung",
                            ),
                        }
                    }
                    ClientMsg::Answer { sdp } => {
                        if role != Some(Role::Receiver) {
                            send_error(
                                &out_tx,
                                ErrorCode::Unexpected,
                                "answer hanya dari receiver",
                            );
                            continue;
                        }
                        let slots = state.slots.lock().await;
                        match &slots.sender {
                            Some(tx) => {
                                if let Some(id) = receiver_id.clone() {
                                    send_msg(
                                        tx,
                                        ServerMsg::Answer {
                                            receiver_id: Some(id),
                                            sdp,
                                        },
                                    );
                                }
                            }
                            None => {
                                send_error(&out_tx, ErrorCode::Unexpected, "sender belum terhubung")
                            }
                        }
                    }
                    ClientMsg::Ice {
                        receiver_id: requested_id,
                        candidate,
                    } => {
                        let my_role = match role {
                            Some(r) => r,
                            None => {
                                send_error(&out_tx, ErrorCode::Unexpected, "hello dulu");
                                continue;
                            }
                        };
                        let slots = state.slots.lock().await;
                        match my_role {
                            Role::Sender => {
                                let id =
                                    resolve_receiver_id(&slots.receivers, requested_id.as_deref());
                                if let Some(receiver) = id.and_then(|id| slots.receivers.get(&id)) {
                                    send_msg(
                                        &receiver.tx,
                                        ServerMsg::Ice {
                                            receiver_id: Some(receiver.id.clone()),
                                            candidate,
                                        },
                                    );
                                }
                            }
                            Role::Receiver => {
                                if let (Some(tx), Some(id)) = (&slots.sender, receiver_id.clone()) {
                                    send_msg(
                                        tx,
                                        ServerMsg::Ice {
                                            receiver_id: Some(id),
                                            candidate,
                                        },
                                    );
                                }
                            }
                        }
                    }
                    ClientMsg::SessionConfig {
                        receiver_id: requested_id,
                        audio,
                    } => {
                        // Hanya sender yang boleh mengatur sesi; relay ke receiver.
                        if role != Some(Role::Sender) {
                            send_error(
                                &out_tx,
                                ErrorCode::Unexpected,
                                "sessionConfig hanya dari sender",
                            );
                            continue;
                        }
                        let slots = state.slots.lock().await;
                        let id = resolve_receiver_id(&slots.receivers, requested_id.as_deref());
                        match id.and_then(|id| slots.receivers.get(&id)) {
                            Some(receiver) => send_msg(
                                &receiver.tx,
                                ServerMsg::SessionConfig {
                                    receiver_id: Some(receiver.id.clone()),
                                    audio,
                                },
                            ),
                            None => send_error(
                                &out_tx,
                                ErrorCode::Unexpected,
                                "receiver tujuan tidak terhubung",
                            ),
                        }
                    }
                    ClientMsg::SetRemoteInputEnabled { enabled } => {
                        if role != Some(Role::Sender) {
                            send_error(
                                &out_tx,
                                ErrorCode::Unexpected,
                                "remote input hanya dapat diatur sender",
                            );
                            continue;
                        }
                        let mut slots = state.slots.lock().await;
                        slots.remote_input_enabled = enabled;
                        for receiver in slots.receivers.values() {
                            send_msg(&receiver.tx, ServerMsg::RemoteInputState { enabled });
                        }
                    }
                    ClientMsg::RemoteInput { key, pressed } => {
                        if role != Some(Role::Receiver) {
                            send_error(
                                &out_tx,
                                ErrorCode::Unexpected,
                                "remote input hanya dari receiver",
                            );
                            continue;
                        }
                        let slots = state.slots.lock().await;
                        if slots.remote_input_enabled
                            && let (Some(tx), Some(id)) = (&slots.sender, receiver_id.clone())
                        {
                            send_msg(
                                tx,
                                ServerMsg::RemoteInput {
                                    receiver_id: id,
                                    key,
                                    pressed,
                                },
                            );
                        }
                    }
                    ClientMsg::Bye {
                        receiver_id: requested_id,
                        reason,
                    } => {
                        // Forward bye ke lawan TANPA menutup koneksi pengirim.
                        // Penutupan sesi tetap lewat WS close (siapa pun yang
                        // putus). Tanpa ini, bye "mirror-stop" dari sender
                        // malah mematikan sesi WS sender sendiri (bug C1:
                        // "sesi sender mati" setelah Stop → Start).
                        let slots = state.slots.lock().await;
                        let reason = reason.unwrap_or_else(|| "peerBye".to_string());
                        match role {
                            Some(Role::Sender) => {
                                let id =
                                    resolve_receiver_id(&slots.receivers, requested_id.as_deref());
                                if let Some(receiver) = id.and_then(|id| slots.receivers.get(&id)) {
                                    send_msg(
                                        &receiver.tx,
                                        ServerMsg::Bye {
                                            receiver_id: Some(receiver.id.clone()),
                                            reason,
                                        },
                                    );
                                }
                            }
                            Some(Role::Receiver) => {
                                if let (Some(tx), Some(id)) = (&slots.sender, receiver_id.clone()) {
                                    send_msg(
                                        tx,
                                        ServerMsg::Bye {
                                            receiver_id: Some(id),
                                            reason,
                                        },
                                    );
                                }
                            }
                            None => send_error(&out_tx, ErrorCode::Unexpected, "hello dulu"),
                        }
                    }
                }
            }
            Message::Ping(data) => {
                // Balas pong lewat task penulis tidak bisa (butuh binary frame);
                // kirim langsung dari sini tidak bisa karena sink di writer.
                // Solusi: kanal ping via out? Sederhana: ping kecil abaikan —
                // tungstenite client jarang ping. Untuk T3 cukup; heart-beat
                // proper menyusul di T4 (butuh un-split socket).
                let _ = data;
            }
            Message::Close(_) => break,
            _ => {}
        }
    }

    // Cleanup slot milik koneksi ini + kabari lawan.
    let mut slots = state.slots.lock().await;
    match role {
        Some(Role::Sender) => {
            let still_mine = slots
                .sender
                .as_ref()
                .is_some_and(|tx| tx.same_channel(&out_tx));
            if still_mine {
                slots.sender = None;
                slots.remote_input_enabled = false;
                for receiver in slots.receivers.values() {
                    send_msg(&receiver.tx, ServerMsg::RemoteInputState { enabled: false });
                    send_msg(
                        &receiver.tx,
                        ServerMsg::Bye {
                            receiver_id: Some(receiver.id.clone()),
                            reason: "peerDisconnected".to_string(),
                        },
                    );
                }
            }
        }
        Some(Role::Receiver) => {
            if let Some(id) = receiver_id {
                let still_mine = slots
                    .receivers
                    .get(&id)
                    .is_some_and(|receiver| receiver.tx.same_channel(&out_tx));
                if still_mine {
                    slots.receivers.remove(&id);
                    if let Some(tx) = &slots.sender {
                        send_msg(
                            tx,
                            ServerMsg::ReceiverLeft {
                                device_id: id,
                                reason: "peerDisconnected".to_string(),
                            },
                        );
                    }
                }
            }
        }
        None => {}
    }
    drop(slots);
    // Matikan penulis dengan anggun: tutup kanal agar antrean (termasuk
    // error + close handshake) terkirim dulu; abort hanya sebagai fallback.
    drop(out_tx);
    let mut writer = writer;
    let _ = tokio::time::timeout(Duration::from_secs(2), &mut writer).await;
    if !writer.is_finished() {
        writer.abort();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use futures_util::{SinkExt, StreamExt};
    use tokio_tungstenite::tungstenite::Message as WsMessage;

    type TestWs = tokio_tungstenite::WebSocketStream<
        tokio_tungstenite::MaybeTlsStream<tokio::net::TcpStream>,
    >;

    async fn connect(addr: SocketAddr) -> TestWs {
        let (ws, _) = tokio_tungstenite::connect_async(format!("ws://{addr}{WS_PATH}"))
            .await
            .expect("connect WS");
        ws
    }

    async fn connect_sender(addr: SocketAddr, sender_token: &str) -> TestWs {
        let (ws, _) = tokio_tungstenite::connect_async(format!(
            "ws://{addr}{WS_PATH}?senderToken={sender_token}"
        ))
        .await
        .expect("connect sender WS");
        ws
    }

    async fn send_json<S: serde::Serialize>(ws: &mut TestWs, v: &S) {
        ws.send(WsMessage::Text(serde_json::to_string(v).unwrap().into()))
            .await
            .unwrap();
    }

    async fn next_server_msg<R: serde::de::DeserializeOwned>(ws: &mut TestWs) -> R {
        loop {
            let msg = ws.next().await.unwrap().unwrap();
            if let WsMessage::Text(t) = msg {
                return serde_json::from_str(t.as_str()).unwrap();
            }
        }
    }

    #[tokio::test]
    async fn sender_connecting_after_receiver_is_notified() {
        // Regresi: sender yang connect belakangan harus tetap dapat
        // receiverJoined, kalau tidak ia tak akan pernah mengirim offer.
        let server = spawn(SocketAddr::from(([127, 0, 0, 1], 0))).await.unwrap();
        let addr = server.local_addr;

        // Receiver connect lebih dulu (belum ada sender).
        let mut receiver = connect(addr).await;
        send_json(
            &mut receiver,
            &ClientMsg::Hello {
                role: Role::Receiver,
                proto: PROTO_VERSION,
                token: Some(server.token.clone()),
                device_id: Some("early-tv".into()),
                device_name: Some("TV Awal".into()),
                caps: None,
            },
        )
        .await;
        let ok: ServerMsg = next_server_msg(&mut receiver).await;
        assert!(matches!(ok, ServerMsg::HelloOk { .. }));
        let remote_state: ServerMsg = next_server_msg(&mut receiver).await;
        assert!(matches!(
            remote_state,
            ServerMsg::RemoteInputState { enabled: false }
        ));

        // Sender baru connect setelahnya.
        let mut sender = connect_sender(addr, &server.sender_token).await;
        send_json(
            &mut sender,
            &ClientMsg::Hello {
                role: Role::Sender,
                proto: PROTO_VERSION,
                token: None,
                device_id: None,
                device_name: None,
                caps: None,
            },
        )
        .await;
        let ok: ServerMsg = next_server_msg(&mut sender).await;
        assert!(matches!(ok, ServerMsg::HelloOk { .. }));

        // Harus langsung dapat receiverJoined (bukan menunggu event lain).
        let joined: ServerMsg = next_server_msg(&mut sender).await;
        assert!(matches!(
            joined,
            ServerMsg::ReceiverJoined { ref device_id, .. }
            if device_id.as_deref() == Some("early-tv")
        ));

        server.stop().await;
    }

    #[tokio::test]
    async fn hello_relay_and_errors() {
        let server = spawn(SocketAddr::from(([127, 0, 0, 1], 0))).await.unwrap();
        let addr = server.local_addr;

        // --- sender hello (loopback) -> helloOk
        let mut sender = connect_sender(addr, &server.sender_token).await;
        send_json(
            &mut sender,
            &ClientMsg::Hello {
                role: Role::Sender,
                proto: PROTO_VERSION,
                token: None,
                device_id: None,
                device_name: None,
                caps: None,
            },
        )
        .await;
        let ok: ServerMsg = next_server_msg(&mut sender).await;
        assert!(matches!(ok, ServerMsg::HelloOk { proto: 1, .. }));

        // --- receiver hello token salah -> error badToken
        let mut bad = connect(addr).await;
        send_json(
            &mut bad,
            &ClientMsg::Hello {
                role: Role::Receiver,
                proto: PROTO_VERSION,
                token: Some("000000".to_string()),
                device_id: None,
                device_name: None,
                caps: None,
            },
        )
        .await;
        let err: ServerMsg = next_server_msg(&mut bad).await;
        assert!(matches!(
            err,
            ServerMsg::Error {
                code: ErrorCode::BadToken,
                ..
            }
        ));

        // --- receiver hello token benar -> helloOk
        let mut receiver = connect(addr).await;
        send_json(
            &mut receiver,
            &ClientMsg::Hello {
                role: Role::Receiver,
                proto: PROTO_VERSION,
                token: Some(server.token.clone()),
                device_id: Some("test-tv".into()),
                device_name: Some("TV Test".into()),
                caps: None,
            },
        )
        .await;
        let ok: ServerMsg = next_server_msg(&mut receiver).await;
        assert!(matches!(ok, ServerMsg::HelloOk { .. }));
        let _: ServerMsg = next_server_msg(&mut receiver).await; // remoteInputState

        // Sender mendapat notifikasi receiverJoined.
        let joined: ServerMsg = next_server_msg(&mut sender).await;
        assert!(matches!(
            joined,
            ServerMsg::ReceiverJoined { ref device_id, .. }
            if device_id.as_deref() == Some("test-tv")
        ));

        // --- receiver kedua (token sama) bergabung tanpa mengganti receiver pertama.
        let mut second = connect(addr).await;
        send_json(
            &mut second,
            &ClientMsg::Hello {
                role: Role::Receiver,
                proto: PROTO_VERSION,
                token: Some(server.token.clone()),
                device_id: Some("test-tv-2".into()),
                device_name: Some("TV Test 2".into()),
                caps: None,
            },
        )
        .await;
        let ok2: ServerMsg = next_server_msg(&mut second).await;
        assert!(matches!(ok2, ServerMsg::HelloOk { .. }));
        let remote_state: ServerMsg = next_server_msg(&mut second).await;
        assert!(matches!(
            remote_state,
            ServerMsg::RemoteInputState { enabled: false }
        ));
        // Sender diberi tahu receiver baru masuk.
        let joined2: ServerMsg = next_server_msg(&mut sender).await;
        assert!(matches!(
            joined2,
            ServerMsg::ReceiverJoined { ref device_id, .. }
            if device_id.as_deref() == Some("test-tv-2")
        ));
        // --- sender menargetkan offer ke TV pertama dan kedua secara terpisah
        send_json(
            &mut sender,
            &ClientMsg::Offer {
                receiver_id: Some("test-tv".to_string()),
                sdp: "v=0 OFFER-TEST".to_string(),
            },
        )
        .await;
        let off: ServerMsg = next_server_msg(&mut receiver).await;
        assert!(matches!(off, ServerMsg::Offer { ref sdp, .. } if sdp == "v=0 OFFER-TEST"));
        send_json(
            &mut sender,
            &ClientMsg::Offer {
                receiver_id: Some("test-tv-2".to_string()),
                sdp: "v=0 OFFER-2".to_string(),
            },
        )
        .await;
        let off2: ServerMsg = next_server_msg(&mut second).await;
        assert!(matches!(off2, ServerMsg::Offer { ref sdp, .. } if sdp == "v=0 OFFER-2"));

        // --- answer dari receiver sampai ke sender
        send_json(
            &mut receiver,
            &ClientMsg::Answer {
                sdp: "v=0 ANSWER-TEST".to_string(),
            },
        )
        .await;
        let ans: ServerMsg = next_server_msg(&mut sender).await;
        assert!(
            matches!(ans, ServerMsg::Answer { ref sdp, receiver_id: Some(ref id) } if sdp == "v=0 ANSWER-TEST" && id == "test-tv")
        );

        // --- ice dua arah
        let cand = super::super::protocol::IceCandidate {
            candidate: "candidate:1 udp 1 10.0.0.1 9999 typ host".into(),
            sdp_mid: "0".into(),
            sdp_mline_index: 0,
        };
        send_json(
            &mut sender,
            &ClientMsg::Ice {
                receiver_id: Some("test-tv".to_string()),
                candidate: cand.clone(),
            },
        )
        .await;
        let ice: ServerMsg = next_server_msg(&mut receiver).await;
        assert!(matches!(ice, ServerMsg::Ice { .. }));

        // --- offer sebelum receiver (role salah) ditolak
        send_json(
            &mut receiver,
            &ClientMsg::Offer {
                receiver_id: None,
                sdp: "v=0 X".to_string(),
            },
        )
        .await;
        let err: ServerMsg = next_server_msg(&mut receiver).await;
        assert!(matches!(
            err,
            ServerMsg::Error {
                code: ErrorCode::Unexpected,
                ..
            }
        ));

        // --- receiver disconnect hanya menghapus receiver itu
        drop(receiver);
        let left: ServerMsg = next_server_msg(&mut sender).await;
        assert!(matches!(
            left,
            ServerMsg::ReceiverLeft { ref device_id, ref reason }
                if device_id == "test-tv" && reason == "peerDisconnected"
        ));

        server.stop().await;
    }

    /// caps receiver diteruskan ke sender lewat receiverJoined.
    #[tokio::test]
    async fn receiver_caps_are_relayed_to_sender() {
        use super::super::protocol::AudioRoute;
        let server = spawn(SocketAddr::from(([127, 0, 0, 1], 0))).await.unwrap();
        let addr = server.local_addr;

        let mut sender = connect_sender(addr, &server.sender_token).await;
        send_json(
            &mut sender,
            &ClientMsg::Hello {
                role: Role::Sender,
                proto: PROTO_VERSION,
                token: None,
                device_id: None,
                device_name: None,
                caps: None,
            },
        )
        .await;
        let _: ServerMsg = next_server_msg(&mut sender).await; // helloOk

        let mut receiver = connect(addr).await;
        send_json(
            &mut receiver,
            &ClientMsg::Hello {
                role: Role::Receiver,
                proto: PROTO_VERSION,
                token: Some(server.token.clone()),
                device_id: Some("tv-audio".into()),
                device_name: Some("TV Audio".into()),
                caps: Some(ReceiverCaps { audio: true }),
            },
        )
        .await;
        let ok: ServerMsg = next_server_msg(&mut receiver).await;
        assert!(matches!(ok, ServerMsg::HelloOk { .. }));
        let _: ServerMsg = next_server_msg(&mut receiver).await; // remoteInputState

        let joined: ServerMsg = next_server_msg(&mut sender).await;
        match joined {
            ServerMsg::ReceiverJoined {
                device_id,
                device_name,
                caps,
            } => {
                assert_eq!(device_id.as_deref(), Some("tv-audio"));
                assert_eq!(device_name.as_deref(), Some("TV Audio"));
                assert_eq!(caps, Some(ReceiverCaps { audio: true }));
            }
            other => panic!("harus receiverJoined: {other:?}"),
        }

        // sessionConfig dari sender sampai ke receiver.
        let cfg = super::super::protocol::AudioSessionConfig::for_route(AudioRoute::Both);
        send_json(
            &mut sender,
            &ClientMsg::SessionConfig {
                receiver_id: None,
                audio: cfg.clone(),
            },
        )
        .await;
        let relayed: ServerMsg = next_server_msg(&mut receiver).await;
        match relayed {
            ServerMsg::SessionConfig { audio, .. } => assert_eq!(audio, cfg),
            other => panic!("harus sessionConfig: {other:?}"),
        }

        // Receiver TIDAK boleh mengirim sessionConfig.
        send_json(
            &mut receiver,
            &ClientMsg::SessionConfig {
                receiver_id: None,
                audio: super::super::protocol::AudioSessionConfig::for_route(AudioRoute::Muted),
            },
        )
        .await;
        let err: ServerMsg = next_server_msg(&mut receiver).await;
        assert!(matches!(
            err,
            ServerMsg::Error {
                code: ErrorCode::Unexpected,
                ..
            }
        ));

        server.stop().await;
    }

    /// Receiver lama (tanpa caps) tetap bekerja: receiverJoined tanpa caps.
    #[tokio::test]
    async fn legacy_receiver_without_caps_still_joins() {
        let server = spawn(SocketAddr::from(([127, 0, 0, 1], 0))).await.unwrap();
        let addr = server.local_addr;

        let mut sender = connect_sender(addr, &server.sender_token).await;
        send_json(
            &mut sender,
            &ClientMsg::Hello {
                role: Role::Sender,
                proto: PROTO_VERSION,
                token: None,
                device_id: None,
                device_name: None,
                caps: None,
            },
        )
        .await;
        let _: ServerMsg = next_server_msg(&mut sender).await;

        // Hello receiver lama (tanpa caps) — JSON mentah agar jelas absen.
        let hello = format!(
            r#"{{"type":"hello","role":"receiver","proto":1,"token":"{}","deviceId":"old-tv"}}"#,
            server.token
        );
        let mut receiver = connect(addr).await;
        receiver.send(WsMessage::Text(hello.into())).await.unwrap();
        let ok: ServerMsg = next_server_msg(&mut receiver).await;
        assert!(matches!(ok, ServerMsg::HelloOk { .. }));
        let _: ServerMsg = next_server_msg(&mut receiver).await; // remoteInputState

        let joined: ServerMsg = next_server_msg(&mut sender).await;
        match joined {
            ServerMsg::ReceiverJoined {
                device_id, caps, ..
            } => {
                assert_eq!(device_id.as_deref(), Some("old-tv"));
                assert_eq!(caps, None, "receiver lama tidak punya caps");
            }
            other => panic!("harus receiverJoined: {other:?}"),
        }

        server.stop().await;
    }

    #[tokio::test]
    async fn remote_input_is_relayed_only_after_sender_opt_in() {
        let server = spawn(SocketAddr::from(([127, 0, 0, 1], 0))).await.unwrap();
        let addr = server.local_addr;

        let mut sender = connect_sender(addr, &server.sender_token).await;
        send_json(
            &mut sender,
            &ClientMsg::Hello {
                role: Role::Sender,
                proto: PROTO_VERSION,
                token: None,
                device_id: None,
                device_name: None,
                caps: None,
            },
        )
        .await;
        let _: ServerMsg = next_server_msg(&mut sender).await;

        let mut receiver = connect(addr).await;
        send_json(
            &mut receiver,
            &ClientMsg::Hello {
                role: Role::Receiver,
                proto: PROTO_VERSION,
                token: Some(server.token.clone()),
                device_id: Some("remote-tv".into()),
                device_name: Some("Remote TV".into()),
                caps: None,
            },
        )
        .await;
        let _: ServerMsg = next_server_msg(&mut receiver).await;
        assert!(matches!(
            next_server_msg::<ServerMsg>(&mut receiver).await,
            ServerMsg::RemoteInputState { enabled: false }
        ));
        let _: ServerMsg = next_server_msg(&mut sender).await; // receiverJoined

        send_json(
            &mut receiver,
            &ClientMsg::RemoteInput {
                key: super::super::protocol::RemoteKey::ArrowUp,
                pressed: true,
            },
        )
        .await;
        assert!(
            tokio::time::timeout(
                std::time::Duration::from_millis(100),
                next_server_msg::<ServerMsg>(&mut sender),
            )
            .await
            .is_err()
        );

        send_json(
            &mut sender,
            &ClientMsg::SetRemoteInputEnabled { enabled: true },
        )
        .await;
        assert!(matches!(
            next_server_msg::<ServerMsg>(&mut receiver).await,
            ServerMsg::RemoteInputState { enabled: true }
        ));
        send_json(
            &mut receiver,
            &ClientMsg::RemoteInput {
                key: super::super::protocol::RemoteKey::ArrowUp,
                pressed: true,
            },
        )
        .await;
        assert!(matches!(
            tokio::time::timeout(
                std::time::Duration::from_secs(1),
                next_server_msg::<ServerMsg>(&mut sender),
            )
            .await
            .unwrap(),
            ServerMsg::RemoteInput {
                receiver_id,
                key: super::super::protocol::RemoteKey::ArrowUp,
                pressed: true,
            } if receiver_id == "remote-tv"
        ));

        send_json(
            &mut sender,
            &ClientMsg::SetRemoteInputEnabled { enabled: false },
        )
        .await;
        assert!(matches!(
            next_server_msg::<ServerMsg>(&mut receiver).await,
            ServerMsg::RemoteInputState { enabled: false }
        ));
        send_json(
            &mut receiver,
            &ClientMsg::RemoteInput {
                key: super::super::protocol::RemoteKey::ArrowUp,
                pressed: false,
            },
        )
        .await;
        assert!(
            tokio::time::timeout(
                std::time::Duration::from_millis(100),
                next_server_msg::<ServerMsg>(&mut sender),
            )
            .await
            .is_err()
        );

        server.stop().await;
    }
}
