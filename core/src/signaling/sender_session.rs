//! Sesi sender yang reusable: WS client role `sender` + PeerConnection.
//!
//! Dipakai src-tauri (T4) dan example test client T3 — satu implementasi
//! handshake agar perilaku teruji identik. Berjalan sebagai background
//! task; API berupa command channel masuk dan event channel keluar.

use std::collections::{HashMap, HashSet};
use std::sync::Arc;
use std::time::Duration;

use futures_util::{SinkExt, StreamExt};
use tokio::sync::mpsc;
use tokio_tungstenite::tungstenite::Message;

use tokio::sync::watch;

use super::peer::{PeerEvent, SenderPeer};
use super::protocol::{
    AudioRoute, AudioSessionConfig, ClientMsg, PROTO_VERSION, ReceiverCaps, RemoteKey, Role,
    ServerMsg,
};
use crate::audio as audio_mod;
use crate::audio::pipeline::{self as audio_pipeline, AudioPipelineStats};
use crate::capture::ScreenCapturer;
use crate::encode::{EncoderConfig, H264Tuning};
use crate::stream::{self, PipelineConfig, PipelineStats, TrackSink};

type WsStream =
    tokio_tungstenite::WebSocketStream<tokio_tungstenite::MaybeTlsStream<tokio::net::TcpStream>>;
type WsSink = futures_util::stream::SplitSink<WsStream, Message>;

/// Bentuk sesi sender.
///
/// Jalur video produksi (T4/T6) memakai [`SenderMode::VideoOnly`]: offer
/// hanya berisi m=video, yang terbukti interoperable dengan libwebrtc
/// Android (m=application membuat negosiasi gagal).
/// [`SenderMode::WithCtrl`] menambah DataChannel `ctrl` (dipakai test T3:
/// ping/pong).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SenderMode {
    VideoOnly,
    WithCtrl,
}

fn h264_ab_settings_from_env() -> Result<H264Tuning, String> {
    let profile = std::env::var("WDT_H264_PROFILE").ok();
    let cabac = std::env::var("WDT_H264_CABAC").ok();
    H264Tuning::parse(profile.as_deref(), cabac.as_deref())
}

/// Sumber gambar untuk satu sesi.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CaptureTarget {
    /// Display fisik/aktif yang sudah ada (ID dari `available_displays`).
    Display(String),
    /// Display virtual (Extended) — dibuat saat pipeline mulai, dilepas saat
    /// berhenti. Eksperimental; lihat `crate::vdisplay`.
    Virtual {
        width: u32,
        height: u32,
        refresh_hz: u32,
    },
}

/// Resolusi target stream (diakhiri ke rata-atas genap oleh pipeline).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ResolutionPreset {
    /// 1080p (default; kanvas 1920×1080, TV menampilkan 1:1).
    P1080,
    /// 720p (hemat CPU/jaringan untuk TV low-end).
    P720,
}

impl ResolutionPreset {
    pub fn dimensions(self) -> (u32, u32) {
        match self {
            ResolutionPreset::P1080 => (1920, 1080),
            ResolutionPreset::P720 => (1280, 720),
        }
    }
}

/// Preset kualitas encoder.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum QualityPreset {
    /// Konstanta kualitas 0.9, cap 10 Mbps (perilaku R3–R6).
    Balanced,
    /// Ketajaman teks: kualitas 0.95, cap 18 Mbps (LAN stabil).
    Sharp,
}

impl QualityPreset {
    pub fn quality(self) -> f32 {
        match self {
            QualityPreset::Balanced => 0.9,
            QualityPreset::Sharp => 0.95,
        }
    }

    /// Cap bitrate (bit/s) — menjadi `bitrate_bps` pipeline.
    pub fn bitrate_cap_bps(self) -> u32 {
        match self {
            QualityPreset::Balanced => 10_000_000,
            QualityPreset::Sharp => 18_000_000,
        }
    }
}

/// Pengaturan video user-facing untuk satu sesi.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct VideoSettings {
    pub resolution: ResolutionPreset,
    /// 30 atau 60 fps.
    pub fps: u32,
    pub quality: QualityPreset,
}

impl Default for VideoSettings {
    fn default() -> Self {
        Self {
            resolution: ResolutionPreset::P1080,
            fps: 30,
            quality: QualityPreset::Balanced,
        }
    }
}

/// Perintah ke sesi sender.
#[derive(Debug)]
pub enum SessionCmd {
    /// Buat offer dan kirim ke setiap receiver terpilih. `target` memilih
    /// display fisik atau virtual; `audio_route` menentukan audio; `video`
    /// mengatur resolusi/fps/kualitas pipeline.
    StartOffer {
        /// Receiver IDs returned by receiverJoined. Offers are created for
        /// each selected TV on the same signaling connection.
        receiver_ids: Vec<String>,
        target: CaptureTarget,
        audio_route: AudioRoute,
        video: VideoSettings,
    },
    /// Ubah tujuan suara saat sesi aktif (live switching, tanpa renegosiasi).
    SetAudioRoute(AudioRoute),
    /// Opt-in global untuk meneruskan tombol remote TV ke host.
    SetRemoteInputEnabled(bool),
    /// Kirim teks via DataChannel `ctrl`.
    SendCtrl(String),
    /// Berhenti mirror (pipeline + peer direset, kirim bye) tetapi **sesi WS
    /// tetap hidup** sehingga Start bisa ditekan lagi tanpa restart app.
    StopMirroring,
    /// Tutup seluruh sesi secara sopan (kirim bye lalu keluar).
    Shutdown,
}

/// Event keluar dari sesi sender untuk UI/logging.
#[derive(Debug)]
pub enum SessionEvent {
    /// Hello diterima server.
    HelloOk { server: String },
    /// Receiver baru terhubung (untuk daftar TV di UI).
    ReceiverJoined {
        device_id: Option<String>,
        device_name: Option<String>,
        /// Kemampuan receiver (None = receiver lama tanpa audio).
        caps: Option<super::protocol::ReceiverCaps>,
    },
    /// Satu receiver terputus tanpa mengakhiri sesi TV lain.
    ReceiverDisconnected { device_id: String, reason: String },
    /// Offer terkirim ke receiver.
    OfferSent { device_id: String },
    /// Answer diterima dari receiver.
    AnswerReceived { device_id: String },
    /// PeerConnection Connected.
    PeerConnected { device_id: String },
    /// DataChannel `ctrl` terbuka.
    CtrlOpen,
    /// Pesan teks masuk dari receiver.
    CtrlMessage(String),
    /// Sesi berakhir (Stop, WS putus, atau error fatal).
    Ended { reason: String },
    /// Receiver lawan disconnect (sesi tetap hidup menunggu receiver baru).
    ReceiverLeft { reason: String },
    /// Status opt-in remote input yang diterima server.
    RemoteInputState { enabled: bool },
    /// Tombol dari receiver yang sedang streaming.
    RemoteInput {
        device_id: String,
        key: RemoteKey,
        pressed: bool,
    },
    /// Pipeline mulai: resolusi/fps + PT/SSRC ternegosiasi (untuk diagnosa
    /// interop — PT harus sama dengan yang diiklankan di SDP).
    PipelineStarted {
        device_id: String,
        width: u32,
        height: u32,
        fps: u32,
        ssrc: u32,
        payload_type: u8,
    },
    /// Statistik pipeline (~tiap 2 dtk) untuk UI/logging.
    PipelineStats {
        device_id: String,
        stats: PipelineStats,
    },
    /// Statistik pipeline audio (~tiap 2 dtk).
    AudioStats {
        device_id: String,
        stats: AudioPipelineStats,
    },
    /// Route audio aktif berubah (dikonfirmasi ke UI) — live switching.
    AudioRouteChanged { route: AudioRoute },
    /// Audio bermasalah (non-fatal; video tetap jalan). Mis. izin dicabut,
    /// device berubah, atau receiver tidak mendukung audio.
    AudioDegraded {
        device_id: Option<String>,
        message: String,
    },
    /// Mirroring berhenti (perintah StopMirroring) — sesi WS masih hidup.
    MirroringStopped,
    /// Error fatal sesi.
    Error(String),
}

/// Error pembuatan/koneksi awal sesi.
#[derive(Debug)]
pub struct SessionError(pub String);

impl std::fmt::Display for SessionError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "sender session: {}", self.0)
    }
}

impl std::error::Error for SessionError {}

/// Handle sesi sender yang berjalan di background.
pub struct SenderSession {
    /// Kirim perintah ke task sesi.
    pub cmds: mpsc::UnboundedSender<SessionCmd>,
    /// Terima event dari task sesi (poll oleh pemilik).
    pub events: mpsc::UnboundedReceiver<SessionEvent>,
}

/// Connect sebagai sender ke `url`, handshake hello, lalu jalankan
/// background task. Mengembalikan handle segera setelah helloOk.
pub async fn spawn_sender_session(
    url: &str,
    mode: SenderMode,
) -> Result<SenderSession, SessionError> {
    let h264 = h264_ab_settings_from_env().map_err(SessionError)?;
    let (ws, _) = tokio_tungstenite::connect_async(url)
        .await
        .map_err(|e| SessionError(format!("connect WS gagal: {e}")))?;
    let (mut sink, mut stream) = ws.split();

    send_msg(
        &mut sink,
        &ClientMsg::Hello {
            role: Role::Sender,
            proto: PROTO_VERSION,
            token: None,
            device_id: None,
            device_name: None,
            caps: None,
        },
    )
    .await?;
    let server = tokio::time::timeout(Duration::from_secs(10), async {
        loop {
            match stream.next().await {
                Some(Ok(Message::Text(t))) => match serde_json::from_str::<ServerMsg>(t.as_str()) {
                    Ok(ServerMsg::HelloOk { server, .. }) => return Ok(server),
                    Ok(ServerMsg::Error { code, message }) => {
                        return Err(format!("hello ditolak: {code:?} {message}"));
                    }
                    Ok(_) => continue,
                    Err(e) => return Err(format!("pesan tak terduga: {e}")),
                },
                Some(Ok(_)) => continue,
                Some(Err(e)) => return Err(format!("WS error: {e}")),
                None => return Err("WS tertutup sebelum helloOk".to_string()),
            }
        }
    })
    .await
    .map_err(|_| SessionError("timeout menunggu helloOk".to_string()))?
    .map_err(SessionError)?;

    let (cmd_tx, cmd_rx) = mpsc::unbounded_channel::<SessionCmd>();
    let (ev_tx, ev_rx) = mpsc::unbounded_channel::<SessionEvent>();
    let _ = ev_tx.send(SessionEvent::HelloOk { server });
    tokio::spawn(drive(sink, stream, cmd_rx, ev_tx, mode, h264));

    Ok(SenderSession {
        cmds: cmd_tx,
        events: ev_rx,
    })
}

async fn send_msg(sink: &mut WsSink, msg: &ClientMsg) -> Result<(), SessionError> {
    sink.send(Message::Text(
        serde_json::to_string(msg)
            .map_err(|e| SessionError(format!("encode JSON: {e}")))?
            .into(),
    ))
    .await
    .map_err(|e| SessionError(format!("kirim WS gagal: {e}")))
}

struct ActiveReceiver {
    peer: SenderPeer,
    pipeline: Option<PipelineHandle>,
    audio: Option<AudioPipelineHandle>,
    target: CaptureTarget,
    video: VideoSettings,
    audio_route: AudioRoute,
    caps: Option<ReceiverCaps>,
    connected: bool,
}

async fn drive(
    mut sink: WsSink,
    mut stream: futures_util::stream::SplitStream<WsStream>,
    mut cmds: mpsc::UnboundedReceiver<SessionCmd>,
    events: mpsc::UnboundedSender<SessionEvent>,
    mode: SenderMode,
    h264: H264Tuning,
) {
    let mut peers: HashMap<String, ActiveReceiver> = HashMap::new();
    let mut receiver_caps: HashMap<String, Option<ReceiverCaps>> = HashMap::new();
    let mut remote_input_enabled = false;
    // A key is posted down while at least one streaming TV holds it. This
    // prevents one TV's key-up from releasing a key another TV still holds.
    let mut held_keys: HashMap<RemoteKey, HashSet<String>> = HashMap::new();
    let mut tick = tokio::time::interval(Duration::from_millis(100));

    loop {
        tokio::select! {
            _ = tick.tick() => {
                let ids: Vec<String> = peers.keys().cloned().collect();
                let mut ws_failed = false;
                for id in ids {
                    let Some(active) = peers.get_mut(&id) else { continue };
                    match drain_peer(&mut sink, &id, Some(&mut active.peer), &events).await {
                        Ok(connected) if connected && !active.connected => {
                            active.connected = true;
                            if let Err(e) = maybe_start_pipeline(
                                &id,
                                &mut active.pipeline,
                                Some(&active.peer),
                                Some(&active.target),
                                active.video,
                                &events,
                                h264,
                            ).await {
                                let _ = events.send(SessionEvent::Error(format!("pipeline: {e}")));
                            }
                            start_audio_if_supported(
                                &id,
                                &mut active.audio,
                                Some(&active.peer),
                                active.audio_route,
                                &events,
                            ).await;
                        }
                        Ok(_) => {}
                        Err(()) => { ws_failed = true; break; }
                    }
                }
                if ws_failed { break; }
            }
            cmd = cmds.recv() => {
                match cmd {
                    Some(SessionCmd::StartOffer { receiver_ids, target, audio_route, video }) => {
                        if !peers.is_empty() {
                            let _ = events.send(SessionEvent::Error("offer sudah berjalan".into()));
                            continue;
                        }
                        let mut ids = Vec::new();
                        for id in receiver_ids {
                            if !id.trim().is_empty() && !ids.contains(&id) { ids.push(id); }
                        }
                        if ids.is_empty() {
                            let _ = events.send(SessionEvent::Error("pilih setidaknya satu TV".into()));
                            continue;
                        }
                        let mut pending = Vec::new();
                        let mut failed = false;
                        for id in ids {
                            let caps = receiver_caps.get(&id).copied().flatten();
                            let effective_route = if audio_route.sends_to_tv() && caps.map(|c| c.audio) != Some(true) {
                                let _ = events.send(SessionEvent::AudioDegraded {
                                    device_id: Some(id.clone()),
                                    message: "TV ini belum mendukung audio. Video tetap dikirim.".to_string(),
                                });
                                AudioRoute::Laptop
                            } else { audio_route };
                            let peer = match match mode {
                                SenderMode::VideoOnly if caps.map(|c| c.audio) == Some(true) => SenderPeer::av_with_profile(h264.profile).await,
                                SenderMode::VideoOnly => SenderPeer::video_only_with_profile(h264.profile).await,
                                SenderMode::WithCtrl => SenderPeer::with_ctrl_profile(h264.profile).await,
                            } {
                                Ok(peer) => peer,
                                Err(e) => {
                                    let _ = events.send(SessionEvent::Error(format!("buat peer {id}: {e}")));
                                    failed = true;
                                    break;
                                }
                            };
                            let offer = match peer.create_offer().await {
                                Ok(offer) => offer,
                                Err(e) => {
                                    let _ = events.send(SessionEvent::Error(format!("buat offer {id}: {e}")));
                                    failed = true;
                                    break;
                                }
                            };
                            pending.push((id, peer, offer, caps, effective_route));
                        }
                        if failed { continue; }
                        for (id, peer, offer, caps, route) in pending {
                            peers.insert(id.clone(), ActiveReceiver {
                                peer,
                                pipeline: None,
                                audio: None,
                                target: target.clone(),
                                video,
                                audio_route: route,
                                caps,
                                connected: false,
                            });
                            if send_msg(&mut sink, &ClientMsg::Offer { receiver_id: Some(id.clone()), sdp: offer }).await.is_err() {
                                let _ = events.send(SessionEvent::Ended { reason: "ws-putus".into() });
                                return;
                            }
                            let _ = events.send(SessionEvent::OfferSent { device_id: id.clone() });
                            let _ = send_msg(&mut sink, &ClientMsg::SessionConfig {
                                receiver_id: Some(id),
                                audio: AudioSessionConfig::for_route(route),
                            }).await;
                        }
                    }
                    Some(SessionCmd::SetAudioRoute(route)) => {
                        for (id, active) in &mut peers {
                            if route.sends_to_tv() && active.caps.map(|c| c.audio) != Some(true) {
                                active.audio_route = AudioRoute::Laptop;
                                let _ = events.send(SessionEvent::AudioDegraded {
                                    device_id: Some(id.clone()),
                                    message: "TV ini belum mendukung audio.".to_string(),
                                });
                                continue;
                            }
                            active.audio_route = route;
                            let _ = send_msg(&mut sink, &ClientMsg::SessionConfig {
                                receiver_id: Some(id.clone()),
                                audio: AudioSessionConfig::for_route(route),
                            }).await;
                            start_audio_if_supported(id, &mut active.audio, Some(&active.peer), route, &events).await;
                            if let Some(audio) = &active.audio { let _ = audio.active.send(route.sends_to_tv()); }
                        }
                        let _ = events.send(SessionEvent::AudioRouteChanged { route });
                    }
                    Some(SessionCmd::SetRemoteInputEnabled(enabled)) => {
                        remote_input_enabled = enabled;
                        let _ = send_msg(&mut sink, &ClientMsg::SetRemoteInputEnabled { enabled }).await;
                        if !enabled { release_all_keys(&mut held_keys); }
                        let _ = events.send(SessionEvent::RemoteInputState { enabled });
                    }
                    Some(SessionCmd::SendCtrl(text)) => {
                        if let Some(active) = peers.values().next()
                            && active.peer.send_ctrl(&text).await.is_err()
                        {
                            let _ = events.send(SessionEvent::Error("kirim ctrl gagal".into()));
                        }
                    }
                    Some(SessionCmd::StopMirroring) => {
                        let ids: Vec<String> = peers.keys().cloned().collect();
                        for (id, mut active) in peers.drain() {
                            stop_pipeline(&mut active.pipeline).await;
                            stop_audio_pipeline(&mut active.audio).await;
                            let _ = send_msg(&mut sink, &ClientMsg::Bye {
                                receiver_id: Some(id), reason: Some("mirror-stop".into()),
                            }).await;
                        }
                        for id in ids { release_receiver_keys(&id, &mut held_keys); }
                        let _ = events.send(SessionEvent::MirroringStopped);
                    }
                    Some(SessionCmd::Shutdown) | None => {
                        let ids: Vec<String> = peers.keys().cloned().collect();
                        for (id, mut active) in peers.drain() {
                            stop_pipeline(&mut active.pipeline).await;
                            stop_audio_pipeline(&mut active.audio).await;
                            let _ = send_msg(&mut sink, &ClientMsg::Bye {
                                receiver_id: Some(id), reason: Some("user-stop".into()),
                            }).await;
                        }
                        for id in ids { release_receiver_keys(&id, &mut held_keys); }
                        if remote_input_enabled {
                            let _ = send_msg(&mut sink, &ClientMsg::SetRemoteInputEnabled { enabled: false }).await;
                        }
                        let _ = events.send(SessionEvent::Ended { reason: "user-stop".into() });
                        break;
                    }
                }
            }
            msg = stream.next() => {
                match msg {
                    Some(Ok(Message::Text(t))) => {
                        let parsed: ServerMsg = match serde_json::from_str(t.as_str()) {
                            Ok(m) => m,
                            Err(_) => continue,
                        };
                        match parsed {
                            ServerMsg::ReceiverJoined { device_id, device_name, caps } => {
                                if let Some(id) = device_id.as_ref() { receiver_caps.insert(id.clone(), caps); }
                                let _ = events.send(SessionEvent::ReceiverJoined { device_id, device_name, caps });
                            }
                            ServerMsg::ReceiverLeft { device_id, reason } => {
                                receiver_caps.remove(&device_id);
                                if let Some(mut active) = peers.remove(&device_id) {
                                    stop_pipeline(&mut active.pipeline).await;
                                    stop_audio_pipeline(&mut active.audio).await;
                                }
                                release_receiver_keys(&device_id, &mut held_keys);
                                let _ = events.send(SessionEvent::ReceiverDisconnected { device_id, reason });
                            }
                            ServerMsg::Answer { receiver_id, sdp } => {
                                if let Some(id) = resolve_active_id(&peers, receiver_id.as_deref())
                                    && let Some(active) = peers.get(&id)
                                {
                                    match active.peer.set_answer(&sdp).await {
                                        Ok(()) => { let _ = events.send(SessionEvent::AnswerReceived { device_id: id }); }
                                        Err(e) => { let _ = events.send(SessionEvent::Error(format!("set answer: {e}"))); }
                                    }
                                }
                            }
                            ServerMsg::Ice { receiver_id, candidate } => {
                                if let Some(id) = resolve_active_id(&peers, receiver_id.as_deref())
                                    && let Some(active) = peers.get(&id)
                                    && active.peer.add_ice(&candidate).await.is_err()
                                {
                                    let _ = events.send(SessionEvent::Error(format!("add ice gagal: {id}")));
                                }
                            }
                            ServerMsg::Bye { receiver_id, reason: _ } => {
                                if let Some(id) = resolve_active_id(&peers, receiver_id.as_deref()) {
                                    if let Some(mut active) = peers.remove(&id) {
                                        stop_pipeline(&mut active.pipeline).await;
                                        stop_audio_pipeline(&mut active.audio).await;
                                    }
                                    release_receiver_keys(&id, &mut held_keys);
                                }
                            }
                            ServerMsg::RemoteInputState { enabled } => {
                                remote_input_enabled = enabled;
                                if !enabled { release_all_keys(&mut held_keys); }
                                let _ = events.send(SessionEvent::RemoteInputState { enabled });
                            }
                            ServerMsg::RemoteInput { receiver_id, key, pressed } => {
                                if remote_input_enabled && peers.contains_key(&receiver_id) {
                                    let mut post_state = None;
                                    let owner_changed = if pressed {
                                        let owners = held_keys.entry(key).or_default();
                                        let was_empty = owners.is_empty();
                                        let inserted = owners.insert(receiver_id.clone());
                                        if inserted && was_empty { post_state = Some(true); }
                                        inserted
                                    } else if let Some(owners) = held_keys.get_mut(&key) {
                                        let removed = owners.remove(&receiver_id);
                                        if removed && owners.is_empty() {
                                            held_keys.remove(&key);
                                            post_state = Some(false);
                                        }
                                        removed
                                    } else { false };
                                    if owner_changed {
                                        if let Some(pressed) = post_state
                                            && let Err(error) = crate::remote_input::post_key(key, pressed)
                                        {
                                            let _ = events.send(SessionEvent::Error(format!("remote input: {error}")));
                                        }
                                        let _ = events.send(SessionEvent::RemoteInput { device_id: receiver_id, key, pressed });
                                    }
                                }
                            }
                            ServerMsg::Error { code, message } => {
                                if is_fatal_error(&code) {
                                    let _ = events.send(SessionEvent::Error(format!("{code:?}: {message}")));
                                    break;
                                }
                                tracing::warn!("error server recoverable: {code:?}: {message}");
                                let _ = events.send(SessionEvent::Error(format!("{code:?}: {message}")));
                            }
                            _ => {}
                        }
                    }
                    Some(Ok(Message::Close(_))) | Some(Err(_)) | None => {
                        let _ = events.send(SessionEvent::Ended { reason: "ws-tertutup".into() });
                        break;
                    }
                    _ => {}
                }
            }
        }
    }

    for (id, mut active) in peers.drain() {
        stop_pipeline(&mut active.pipeline).await;
        stop_audio_pipeline(&mut active.audio).await;
        release_receiver_keys(&id, &mut held_keys);
    }
}

fn resolve_active_id(
    peers: &HashMap<String, ActiveReceiver>,
    requested: Option<&str>,
) -> Option<String> {
    match requested {
        Some(id) if peers.contains_key(id) => Some(id.to_owned()),
        Some(_) => None,
        None if peers.len() == 1 => peers.keys().next().cloned(),
        None => None,
    }
}

fn release_receiver_keys(id: &str, held: &mut HashMap<RemoteKey, HashSet<String>>) {
    let mut released = Vec::new();
    for (key, owners) in held.iter_mut() {
        if owners.remove(id) && owners.is_empty() {
            released.push(*key);
        }
    }
    for key in released {
        held.remove(&key);
        let _ = crate::remote_input::post_key(key, false);
    }
}

fn release_all_keys(held: &mut HashMap<RemoteKey, HashSet<String>>) {
    for key in held.keys() {
        let _ = crate::remote_input::post_key(*key, false);
    }
    held.clear();
}

/// Handle pipeline audio yang sedang berjalan (thread dedikasi).
struct AudioPipelineHandle {
    /// Route aktif/tidak (TV/Both vs Laptop/Muted) — live switch.
    active: watch::Sender<bool>,
    stop: watch::Sender<bool>,
    join: std::thread::JoinHandle<()>,
}

/// Mulai pipeline audio bila peer punya audio track (receiver R4).
async fn start_audio_if_supported(
    device_id: &str,
    audio: &mut Option<AudioPipelineHandle>,
    peer: Option<&SenderPeer>,
    route: AudioRoute,
    events: &mpsc::UnboundedSender<SessionEvent>,
) {
    if audio.is_some() {
        return;
    }
    let Some(peer) = peer else { return };
    let Some(track) = peer.audio_track() else {
        return;
    };
    let Some((ssrc, payload_type)) = peer.audio_send_params().await else {
        let _ = events.send(SessionEvent::AudioDegraded {
            device_id: Some(device_id.to_string()),
            message: "Audio belum ternegosiasi dengan TV.".to_string(),
        });
        return;
    };
    match start_audio_pipeline(device_id, track, ssrc, payload_type, route, events) {
        Ok(handle) => *audio = Some(handle),
        Err(e) => {
            let _ = events.send(SessionEvent::AudioDegraded {
                device_id: Some(device_id.to_string()),
                message: format!("Pipeline audio gagal dimulai: {e}"),
            });
        }
    }
}

/// Jalankan pipeline audio di thread dedikasi (capturer native tidak `Send`).
#[cfg(any(target_os = "macos", target_os = "windows"))]
fn start_audio_pipeline(
    device_id: &str,
    track: Arc<webrtc::media_stream::track_local::static_sample::TrackLocalStaticSample>,
    ssrc: rtc::rtp_transceiver::SSRC,
    payload_type: rtc::rtp_transceiver::PayloadType,
    route: AudioRoute,
    events: &mpsc::UnboundedSender<SessionEvent>,
) -> Result<AudioPipelineHandle, String> {
    let device_id = device_id.to_string();
    let sink = TrackSink::new(track, ssrc, payload_type);
    let (active_tx, active_rx) = watch::channel(route.sends_to_tv());
    let (stop_tx, stop_rx) = watch::channel(false);
    let ev = events.clone();

    let join = std::thread::Builder::new()
        .name("wdt-audio".to_string())
        .spawn(move || {
            let rt = match tokio::runtime::Builder::new_current_thread()
                .enable_all()
                .build()
            {
                Ok(rt) => rt,
                Err(e) => {
                    let _ = ev.send(SessionEvent::AudioDegraded {
                        device_id: Some(device_id.clone()),
                        message: format!("runtime audio: {e}"),
                    });
                    return;
                }
            };
            rt.block_on(async move {
                let stats_ev = ev.clone();
                let stats_device_id = device_id.clone();
                let result = audio_pipeline::run(
                    audio_mod::default_capturer,
                    sink,
                    audio_pipeline::AudioPipelineConfig::default(),
                    active_rx,
                    stop_rx,
                    move |st: &AudioPipelineStats| {
                        let _ = stats_ev.send(SessionEvent::AudioStats {
                            device_id: stats_device_id.clone(),
                            stats: st.clone(),
                        });
                    },
                )
                .await;
                match result {
                    Ok(st) => tracing::info!(
                        packets = st.packets_sent,
                        sent_ms = st.sent_ms,
                        errors = st.errors,
                        "audio pipeline selesai"
                    ),
                    Err(e) => {
                        let _ = ev.send(SessionEvent::AudioDegraded {
                            device_id: Some(device_id),
                            message: format!("audio pipeline berhenti: {e}"),
                        });
                    }
                }
            });
        })
        .map_err(|e| format!("spawn thread audio: {e}"))?;

    Ok(AudioPipelineHandle {
        active: active_tx,
        stop: stop_tx,
        join,
    })
}

/// Platform tanpa capture audio sistem: mulai tidak mungkin (stub agar
/// `sender_session` tetap kompilasi lintas platform).
#[cfg(not(any(target_os = "macos", target_os = "windows")))]
fn start_audio_pipeline(
    _device_id: &str,
    _track: Arc<webrtc::media_stream::track_local::static_sample::TrackLocalStaticSample>,
    _ssrc: rtc::rtp_transceiver::SSRC,
    _payload_type: rtc::rtp_transceiver::PayloadType,
    _route: AudioRoute,
    _events: &mpsc::UnboundedSender<SessionEvent>,
) -> Result<AudioPipelineHandle, String> {
    Err("capture audio sistem tidak didukung di platform ini".to_string())
}

/// Hentikan pipeline audio (idempoten) dan tunggu thread berakhir.
async fn stop_audio_pipeline(audio: &mut Option<AudioPipelineHandle>) {
    if let Some(h) = audio.take() {
        let _ = h.stop.send(true);
        let join = h.join;
        let res = tokio::time::timeout(
            Duration::from_secs(5),
            tokio::task::spawn_blocking(move || {
                let _ = join.join();
            }),
        )
        .await;
        if res.is_err() {
            tracing::warn!("audio pipeline lambat berhenti (timeout)");
        }
    }
}

/// Handle pipeline streaming yang sedang berjalan (thread dedikasi).
struct PipelineHandle {
    stop: watch::Sender<bool>,
    join: std::thread::JoinHandle<()>,
}

/// Mulai pipeline capture → encode → track untuk `peer` yang sudah connected.
///
/// Pipeline berjalan di **thread dedikasi**: `ScreenCapturer`/`FrameEncoder`
/// native (VideoToolbox, Media Foundation COM) tidak `Send`, jadi keduanya
/// dibuat dan dipakai di thread itu. Sink sample (`TrackSink`) tetap `Send`
/// sehingga bisa menulis ke track WebRTC dari thread tersebut.
fn start_pipeline(
    device_id: &str,
    peer: &SenderPeer,
    target: &CaptureTarget,
    video: VideoSettings,
    ssrc: rtc::rtp_transceiver::SSRC,
    payload_type: rtc::rtp_transceiver::PayloadType,
    events: &mpsc::UnboundedSender<SessionEvent>,
    h264: H264Tuning,
) -> Result<PipelineHandle, String> {
    let device_id = device_id.to_string();
    let sink = TrackSink::new(peer.video_track(), ssrc, payload_type);
    let (stop_tx, stop_rx) = watch::channel(false);
    let ev = events.clone();
    let target = target.clone();
    let video = video;

    let join = std::thread::Builder::new()
        .name("wdt-stream".to_string())
        .spawn(move || {
            let rt = match tokio::runtime::Builder::new_current_thread()
                .enable_all()
                .build()
            {
                Ok(rt) => rt,
                Err(e) => {
                    let _ = ev.send(SessionEvent::Error(format!("runtime pipeline: {e}")));
                    return;
                }
            };
            // Display virtual (Extended) dibuat di thread ini agar objek ObjC
            // hidup selama pipeline; setelah stream berhenti, close() menunggu
            // konfirmasi pelepasan dari CoreGraphics.
            // (Hanya macOS: tipe `VirtualDisplay` tidak ada di platform lain.)
            #[cfg(target_os = "macos")]
            let mut virtual_display: Option<crate::vdisplay::VirtualDisplay> = None;
            let display_id: String = match &target {
                CaptureTarget::Display(id) => id.clone(),
                CaptureTarget::Virtual {
                    width,
                    height,
                    refresh_hz,
                } => {
                    #[cfg(target_os = "macos")]
                    {
                        match crate::vdisplay::VirtualDisplay::create(*width, *height, *refresh_hz)
                        {
                            Ok(vd) => {
                                let cid = vd.capture_id();
                                virtual_display = Some(vd);
                                cid
                            }
                            Err(e) => {
                                let _ =
                                    ev.send(SessionEvent::Error(format!("layar tambahan: {e}")));
                                return;
                            }
                        }
                    }
                    #[cfg(not(target_os = "macos"))]
                    {
                        let _ = (width, height, refresh_hz);
                        let _ = ev.send(SessionEvent::Error(
                            "Layar tambahan belum tersedia di platform ini".to_string(),
                        ));
                        return;
                    }
                }
            };
            #[cfg(target_os = "macos")]
            let cleanup_events = ev.clone();
            rt.block_on(async move {
                let capturer = match crate::capture::capturer_for_display(&display_id) {
                    Ok(c) => c,
                    Err(e) => {
                        let _ = ev.send(SessionEvent::Error(format!("capturer: {e}")));
                        return;
                    }
                };
                // Q1 (T6): compose ke resolusi target (default 1920x1080 =
                // panel TV umum) sehingga TV menampilkan 1:1 TANPA scaling.
                // Konten laptop (mis. 16:10) di-letterbox proporsional oleh
                // sender. Tidak ada upscale (lihat scale_letterbox_bgra).
                let _ = capturer.display_size();
                let (mut width, mut height) = video.resolution.dimensions();
                // Override target untuk pengujian (mis. A/B latency resolusi):
                //   WDT_TARGET=1280x720 <binary>
                if let Ok(t) = std::env::var("WDT_TARGET")
                    && let Some((w, h)) = t.split_once('x')
                    && let (Ok(w), Ok(h)) = (w.trim().parse::<u32>(), h.trim().parse::<u32>())
                    && w >= 4
                    && h >= 4
                {
                    width = w & !1;
                    height = h & !1;
                    tracing::info!("WDT_TARGET override → {width}x{height}");
                }
                let base = PipelineConfig::hd720p30();
                // Override fps untuk pengujian: WDT_FPS=15 <binary>
                let fps = std::env::var("WDT_FPS")
                    .ok()
                    .and_then(|v| v.trim().parse::<u32>().ok())
                    .filter(|f| *f >= 1 && *f <= 120)
                    .unwrap_or(video.fps.clamp(1, 120));
                let cfg = PipelineConfig {
                    width,
                    height,
                    bitrate_bps: video.quality.bitrate_cap_bps(),
                    fps,
                    ..base
                };
                if cfg.width == 0 || cfg.height == 0 {
                    let _ = ev.send(SessionEvent::Error("ukuran target 0".into()));
                    return;
                }
                let _ = ev.send(SessionEvent::PipelineStarted {
                    device_id: device_id.clone(),
                    width: cfg.width,
                    height: cfg.height,
                    fps: cfg.fps,
                    ssrc,
                    payload_type,
                });

                tracing::info!(
                    profile = ?h264.profile,
                    entropy = ?h264.entropy_mode,
                    "tuning H.264 A/B aktif"
                );
                let encoder = match crate::encode::default_encoder(EncoderConfig {
                    width: cfg.width,
                    height: cfg.height,
                    bitrate_bps: cfg.bitrate_bps,
                    fps: cfg.fps,
                    keyframe_interval: cfg.keyframe_interval,
                    profile: h264.profile,
                    entropy_mode: Some(h264.entropy_mode),
                    // T6: constant quality → teks/desktop lebih tajam.
                    // Preset: Seimbang 0.9 · Tajam (teks) 0.95.
                    quality: Some(video.quality.quality()),
                }) {
                    Ok(e) => e,
                    Err(e) => {
                        let _ = ev.send(SessionEvent::Error(format!("encoder: {e}")));
                        return;
                    }
                };

                let stats_ev = ev.clone();
                match stream::run(capturer, encoder, sink, cfg, stop_rx, move |st| {
                    let _ = stats_ev.send(SessionEvent::PipelineStats {
                        device_id: device_id.clone(),
                        stats: st,
                    });
                })
                .await
                {
                    Ok(st) => tracing::info!(
                        frames = st.frames,
                        skipped = st.skipped,
                        fps = st.fps,
                        "pipeline selesai"
                    ),
                    Err(e) => tracing::warn!("pipeline berhenti: {e}"),
                }
            });
            // Pastikan object ObjC dilepas sebelum thread berakhir, lalu beri
            // macOS waktu untuk menyelesaikan penghapusan display asinkron.
            #[cfg(target_os = "macos")]
            if let Some(vd) = virtual_display.take() {
                let id = vd.display_id();
                if let Err(e) = vd.close() {
                    tracing::warn!(display_id = id, error = %e, "virtual display belum terlepas");
                    let _ =
                        cleanup_events.send(SessionEvent::Error(format!("layar tambahan: {e}")));
                }
            }
        })
        .map_err(|e| format!("spawn thread pipeline: {e}"))?;

    Ok(PipelineHandle {
        stop: stop_tx,
        join,
    })
}

/// Resolusi parameter kirim (async) lalu jalankan pipeline di thread dedikasi.
async fn maybe_start_pipeline(
    device_id: &str,
    pipeline: &mut Option<PipelineHandle>,
    peer: Option<&SenderPeer>,
    target: Option<&CaptureTarget>,
    video: VideoSettings,
    events: &mpsc::UnboundedSender<SessionEvent>,
    h264: H264Tuning,
) -> Result<(), String> {
    let Some(peer) = peer else {
        return Err("peer tidak ada".to_string());
    };
    let target = target.ok_or_else(|| "sumber gambar belum dipilih".to_string())?;
    let (ssrc, payload_type) = peer
        .video_send_params()
        .await
        .ok_or_else(|| "parameter kirim video belum ternegosiasi".to_string())?;
    let handle = start_pipeline(
        device_id,
        peer,
        target,
        video,
        ssrc,
        payload_type,
        events,
        h264,
    )?;
    *pipeline = Some(handle);
    Ok(())
}

/// Hentikan pipeline (idempoten) dan tunggu task berakhir.
async fn stop_pipeline(pipeline: &mut Option<PipelineHandle>) {
    if let Some(h) = pipeline.take() {
        let _ = h.stop.send(true);
        let join = h.join;
        // join() memblokir → jalankan di blocking pool agar tidak menghambat
        // runtime async.
        let res = tokio::time::timeout(
            Duration::from_secs(3),
            tokio::task::spawn_blocking(move || {
                let _ = join.join();
            }),
        )
        .await;
        if res.is_err() {
            tracing::warn!("pipeline lambat berhenti (timeout)");
        }
    }
}

/// Teruskan semua event peer yang tersedia saat ini ke WS/UI.
/// Mengembalikan Err bila WS putus sehingga drive loop berhenti.
/// Mengembalikan `Ok(true)` bila `PeerConnected` terlihat pada pemanggilan ini.
async fn drain_peer(
    sink: &mut WsSink,
    device_id: &str,
    peer: Option<&mut SenderPeer>,
    events: &mpsc::UnboundedSender<SessionEvent>,
) -> Result<bool, ()> {
    let Some(p) = peer else { return Ok(false) };
    let mut connected = false;
    loop {
        match p.next_event(Duration::from_millis(0)).await {
            Ok(PeerEvent::Ice(c)) => {
                if send_msg(
                    sink,
                    &ClientMsg::Ice {
                        receiver_id: Some(device_id.to_string()),
                        candidate: c,
                    },
                )
                .await
                .is_err()
                {
                    let _ = events.send(SessionEvent::Ended {
                        reason: "ws-putus".into(),
                    });
                    return Err(());
                }
            }
            Ok(PeerEvent::Connected) => {
                connected = true;
                let _ = events.send(SessionEvent::PeerConnected {
                    device_id: device_id.to_string(),
                });
            }
            Ok(PeerEvent::CtrlOpen) => {
                let _ = events.send(SessionEvent::CtrlOpen);
            }
            Ok(PeerEvent::CtrlMessage(m)) => {
                let _ = events.send(SessionEvent::CtrlMessage(m));
            }
            Err(_) => break, // tidak ada event saat ini
        }
    }
    Ok(connected)
}

/// Error server yang membuat sesi sender tidak lagi berguna (harus tutup).
/// Selain ini (unexpected/internalError) dianggap recoverable: sesi tetap
/// hidup dan bisa Start ulang.
fn is_fatal_error(code: &super::protocol::ErrorCode) -> bool {
    use super::protocol::ErrorCode;
    matches!(
        code,
        ErrorCode::BadToken | ErrorCode::SenderTaken | ErrorCode::ProtoMismatch
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn video_settings_default_matches_production_path() {
        let settings = VideoSettings::default();
        assert_eq!(settings.resolution, ResolutionPreset::P1080);
        assert_eq!(settings.fps, 30);
        assert_eq!(settings.quality, QualityPreset::Balanced);
        assert_eq!(settings.resolution.dimensions(), (1920, 1080));
        assert_eq!(settings.quality.quality(), 0.9);
        assert_eq!(settings.quality.bitrate_cap_bps(), 10_000_000);
        assert_eq!(QualityPreset::Sharp.quality(), 0.95);
        assert_eq!(QualityPreset::Sharp.bitrate_cap_bps(), 18_000_000);
    }
}
