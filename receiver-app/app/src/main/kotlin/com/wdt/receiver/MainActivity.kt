package com.wdt.receiver

import android.app.Activity
import android.app.AlertDialog
import android.content.Context
import android.os.Build
import android.os.Bundle
import android.util.Log
import android.view.Gravity
import android.view.KeyEvent
import android.view.View
import android.view.WindowManager
import android.view.inputmethod.EditorInfo
import android.view.inputmethod.InputMethodManager
import android.widget.Button
import android.widget.CheckBox
import android.widget.EditText
import android.widget.FrameLayout
import android.widget.LinearLayout
import android.widget.ScrollView
import android.widget.TextView
import android.widget.Toast
import com.wdt.receiver.device.DeviceCapability
import com.wdt.receiver.discovery.NsdDiscovery
import com.wdt.receiver.discovery.SenderInfo
import com.wdt.receiver.pairing.ManualPairing
import com.wdt.receiver.pairing.PairingResult
import com.wdt.receiver.signaling.IceCandidateDto
import com.wdt.receiver.signaling.SignalingClient
import com.wdt.receiver.webrtc.PeerState
import org.webrtc.RendererCommon
import com.wdt.receiver.webrtc.ReceiverPeerConnection
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.SupervisorJob
import kotlinx.coroutines.cancel
import kotlinx.coroutines.launch
import java.util.UUID

/**
 * State UI receiver.
 */
private enum class UiState {
    SCANNING,
    CONNECTING,
    CONNECTED,
    ERROR,
}

/**
 * Activity utama receiver Android TV.
 *
 * Alur: scanning (NSD + fallback manual) → connect → connecting →
 * connected (video fullscreen) → error/disconnected.
 *
 * Semua callback WebRTC/NSD/OkHttp sudah di-dispatch ke main thread oleh
 * masing-masing komponen, jadi UI update di sini aman.
 */
class MainActivity : Activity() {

    private companion object {
        const val TAG = "WdtMain"
        const val SESSION_PANEL_TIMEOUT_MS = 4_000L
        const val LOW_LATENCY_PREF = "low_latency"
        const val IDENTITY_PREFS = "receiver_identity"
        const val IDENTITY_ID = "installation_id"
        const val IDENTITY_NAME = "display_name"
    }

    private data class ReceiverIdentity(val id: String, val name: String)

    private val scope = CoroutineScope(SupervisorJob() + Dispatchers.Main.immediate)
    private val uiHandler = android.os.Handler(android.os.Looper.getMainLooper())

    private lateinit var statusText: TextView
    private lateinit var setupStatusText: TextView
    private lateinit var setupHeadline: TextView
    private lateinit var setupDescription: TextView
    private lateinit var sessionBadge: TextView
    private lateinit var tierText: TextView
    private lateinit var senderText: TextView
    private lateinit var audioText: TextView
    private lateinit var remoteInputText: TextView
    private lateinit var statsText: TextView
    private lateinit var discoveryLabel: TextView
    private lateinit var senderList: LinearLayout
    private lateinit var tokenInput: EditText
    private lateinit var manualInput: EditText
    private lateinit var btnConnectManual: Button
    private lateinit var btnRetry: Button
    private lateinit var btnManualToggle: Button
    private lateinit var chkLowLatency: CheckBox
    private lateinit var btnDisconnect: Button
    private lateinit var btnHideSession: Button
    private lateinit var btnConnectSelected: Button
    private lateinit var btnChangeSender: Button
    private lateinit var btnSaveReceiverName: Button
    private lateinit var manualSection: View
    private lateinit var pairingSection: View
    private lateinit var setupContent: LinearLayout
    private lateinit var setupIntro: LinearLayout
    private lateinit var connectionPanel: ScrollView
    private lateinit var selectedSenderText: TextView
    private lateinit var receiverNameInput: EditText
    private lateinit var panelSetup: View
    private lateinit var sessionPanel: View
    private lateinit var videoRenderer: org.webrtc.SurfaceViewRenderer

    private lateinit var capability: DeviceCapability
    private var discovery: NsdDiscovery? = null

    private var signaling: SignalingClient? = null
    private var peer: ReceiverPeerConnection? = null

    private var state: UiState = UiState.SCANNING
    private var connectedSenderLabel: String? = null
    private var selectedSender: SenderInfo? = null
    private var discoveredSenders: List<SenderInfo> = emptyList()
    private lateinit var receiverIdentity: ReceiverIdentity
    private var videoShown = false
    /** Status audio sesi (dari SessionConfig) untuk panel sesi. */
    private var audioActive = false
    private var audioRouteLabel = ""
    private var remoteInputEnabled = false

    private val hideSessionPanel = object : Runnable {
        override fun run() {
            hidePlaybackPanel()
        }
    }

    /** Guard: offer hanya diproses sekali per sesi. */
    private var offerHandled = false

    /**
     * Epoch peer: callback dari peer yang sudah diganti (re-arm/offer baru)
     * harus DIABAIKAN; peer lama yang CLOSED/FAILED bisa memicu teardown
     * dan menutup signaling yang masih kita butuhkan.
     */
    private var peerEpoch = 0

    override fun onCreate(savedInstanceState: Bundle?) {
        super.onCreate(savedInstanceState)
        window.setSoftInputMode(
            WindowManager.LayoutParams.SOFT_INPUT_STATE_ALWAYS_HIDDEN or
                WindowManager.LayoutParams.SOFT_INPUT_ADJUST_NOTHING,
        )
        setContentView(R.layout.activity_main)

        statusText = findViewById(R.id.status_text)
        setupStatusText = findViewById(R.id.setup_status_text)
        setupHeadline = findViewById(R.id.setup_headline)
        setupDescription = findViewById(R.id.setup_description)
        sessionBadge = findViewById(R.id.session_badge)
        tierText = findViewById(R.id.tier_text)
        senderText = findViewById(R.id.sender_text)
        audioText = findViewById(R.id.audio_text)
        remoteInputText = findViewById(R.id.remote_input_text)
        statsText = findViewById(R.id.stats_text)
        discoveryLabel = findViewById(R.id.discovery_label)
        senderList = findViewById(R.id.sender_list)
        tokenInput = findViewById(R.id.token_input)
        manualInput = findViewById(R.id.manual_input)
        btnConnectManual = findViewById(R.id.btn_connect_manual)
        btnRetry = findViewById(R.id.btn_retry)
        btnManualToggle = findViewById(R.id.btn_manual_toggle)
        chkLowLatency = findViewById(R.id.chk_low_latency)
        btnDisconnect = findViewById(R.id.btn_disconnect)
        btnHideSession = findViewById(R.id.btn_hide_session)
        btnConnectSelected = findViewById(R.id.btn_connect_selected)
        btnChangeSender = findViewById(R.id.btn_change_sender)
        btnSaveReceiverName = findViewById(R.id.btn_save_receiver_name)
        manualSection = findViewById(R.id.manual_section)
        pairingSection = findViewById(R.id.pairing_section)
        setupContent = findViewById(R.id.setup_content)
        setupIntro = findViewById(R.id.setup_intro)
        connectionPanel = findViewById(R.id.connection_panel)
        selectedSenderText = findViewById(R.id.selected_sender_text)
        receiverNameInput = findViewById(R.id.receiver_name_input)
        panelSetup = findViewById(R.id.panel_setup)
        sessionPanel = findViewById(R.id.session_panel)
        videoRenderer = findViewById(R.id.video_renderer)
        configureSetupLayout()
        configureSessionPanel()

        findViewById<TextView>(R.id.title_text).text = getString(R.string.app_title)
        findViewById<TextView>(R.id.manual_label).text = getString(R.string.manual_label)
        btnConnectManual.text = getString(R.string.btn_connect)
        btnRetry.text = getString(R.string.btn_retry)
        chkLowLatency.text = getString(R.string.low_latency_label)
        audioRouteLabel = getString(R.string.audio_route_laptop)
        receiverIdentity = loadReceiverIdentity()
        receiverNameInput.setText(receiverIdentity.name)

        // Trial WebRTC hanya dapat diterapkan sebelum factory pertama dibuat.
        val prefs = getPreferences(Context.MODE_PRIVATE)
        chkLowLatency.isChecked = prefs.getBoolean(LOW_LATENCY_PREF, false)
        chkLowLatency.setOnCheckedChangeListener { _, isChecked ->
            prefs.edit().putBoolean(LOW_LATENCY_PREF, isChecked).apply()
            if (ReceiverPeerConnection.isFactoryInitialized() || peer != null || signaling != null || state != UiState.SCANNING) {
                chkLowLatency.isChecked = !isChecked
                showTransientError(getString(R.string.low_latency_restart))
            }
        }

        // --- Capability detection (tier device) ---
        scope.launch {
            capability = DeviceCapability.detect(this@MainActivity)
            tierText.text = getString(R.string.tier_fmt, capability.summary())
        }

        // --- NSD discovery ---
        discovery = NsdDiscovery(
            context = this,
            onSendersChanged = { senders -> renderSenders(senders) },
            onError = { message -> showTransientError(message) },
        )

        btnRetry.setOnClickListener { backToScanning() }
        btnConnectSelected.setOnClickListener { connectSelectedSender() }
        btnChangeSender.setOnClickListener { clearSenderSelection(requestFocus = true) }
        btnSaveReceiverName.setOnClickListener { saveReceiverName() }
        btnConnectManual.setOnClickListener { connectManual() }
        btnManualToggle.setOnClickListener {
            val opening = manualSection.visibility != View.VISIBLE
            manualSection.visibility = if (opening) View.VISIBLE else View.GONE
            btnManualToggle.text = getString(
                if (opening) R.string.btn_manual_hide else R.string.btn_manual_show,
            )
            if (opening) manualInput.requestFocus()
        }
        btnDisconnect.setOnClickListener { confirmDisconnect() }
        btnHideSession.setOnClickListener { hidePlaybackPanel() }
        manualInput.setOnEditorActionListener { _, actionId, _ ->
            if (actionId == EditorInfo.IME_ACTION_DONE) {
                closeKeyboard(manualInput)
                connectManual()
                true
            } else {
                false
            }
        }
        manualInput.setOnKeyListener { _, keyCode, event ->
            if (event.action == KeyEvent.ACTION_DOWN && keyCode == KeyEvent.KEYCODE_DPAD_DOWN) {
                btnConnectManual.requestFocus()
                true
            } else {
                false
            }
        }
        tokenInput.setOnEditorActionListener { _, actionId, _ ->
            if (actionId == EditorInfo.IME_ACTION_DONE) {
                closeKeyboard(tokenInput)
                connectSelectedSender()
                true
            } else {
                false
            }
        }
        tokenInput.showSoftInputOnFocus = false
        manualInput.showSoftInputOnFocus = false
        tokenInput.setOnClickListener { openKeyboard(tokenInput) }
        manualInput.setOnClickListener { openKeyboard(manualInput) }
        tokenInput.setOnFocusChangeListener { _, hasFocus ->
            if (!hasFocus) tokenInput.showSoftInputOnFocus = false
            applyFocusScale(tokenInput, hasFocus)
        }
        manualInput.setOnFocusChangeListener { _, hasFocus ->
            if (!hasFocus) manualInput.showSoftInputOnFocus = false
            applyFocusScale(manualInput, hasFocus)
        }
        listOf(
            btnConnectManual,
            btnRetry,
            btnManualToggle,
            btnDisconnect,
            btnHideSession,
            btnConnectSelected,
            btnChangeSender,
            btnSaveReceiverName,
            chkLowLatency,
        ).forEach(::installDpadFocus)
        tokenInput.setOnKeyListener { _, keyCode, event ->
            if (event.action == KeyEvent.ACTION_DOWN && keyCode == KeyEvent.KEYCODE_DPAD_DOWN) {
                btnConnectSelected.requestFocus()
                true
            } else {
                false
            }
        }

        setStatus(UiState.SCANNING, getString(R.string.discovery_searching))
        discoveryLabel.text = getString(R.string.discovery_searching)
        senderList.post {
            val keyboard = getSystemService(Context.INPUT_METHOD_SERVICE) as InputMethodManager
            keyboard.hideSoftInputFromWindow(tokenInput.windowToken, 0)
            btnRetry.requestFocus()
        }
    }

    override fun onResume() {
        super.onResume()
        if (state == UiState.SCANNING) restartDiscovery()
    }

    override fun onPause() {
        discovery?.stop()
        super.onPause()
    }

    override fun dispatchKeyEvent(event: KeyEvent): Boolean {
        if (
            remoteInputEnabled &&
            videoShown &&
            sessionPanel.visibility != View.VISIBLE &&
            panelSetup.visibility != View.VISIBLE &&
            (event.action == KeyEvent.ACTION_DOWN || event.action == KeyEvent.ACTION_UP)
        ) {
            val remoteKey = remoteKeyFor(event.keyCode)
            if (remoteKey != null) {
                signaling?.sendRemoteKey(remoteKey, event.action == KeyEvent.ACTION_DOWN)
                return true
            }
        }
        if (
            event.action == KeyEvent.ACTION_DOWN &&
            sessionPanel.visibility == View.VISIBLE &&
            event.keyCode != KeyEvent.KEYCODE_BACK
        ) {
            uiHandler.removeCallbacks(hideSessionPanel)
            uiHandler.postDelayed(hideSessionPanel, SESSION_PANEL_TIMEOUT_MS)
        }
        if (event.action == KeyEvent.ACTION_DOWN && event.keyCode == KeyEvent.KEYCODE_DPAD_DOWN) {
            when (currentFocus) {
                tokenInput -> {
                    btnConnectSelected.requestFocus()
                    return true
                }
                manualInput -> {
                    btnConnectManual.requestFocus()
                    return true
                }
            }
        }
        val revealKey = event.keyCode == KeyEvent.KEYCODE_DPAD_CENTER ||
            event.keyCode == KeyEvent.KEYCODE_ENTER ||
            event.keyCode == KeyEvent.KEYCODE_MENU
        if (
            event.action == KeyEvent.ACTION_DOWN &&
            revealKey &&
            panelSetup.visibility != View.VISIBLE &&
            sessionPanel.visibility != View.VISIBLE
        ) {
            showPlaybackPanel(autoHide = true)
            return true
        }
        return super.dispatchKeyEvent(event)
    }

    /** Keep TV Back/Menu local; forward only common navigation keys to macOS. */
    private fun remoteKeyFor(keyCode: Int): String? = when (keyCode) {
        KeyEvent.KEYCODE_DPAD_UP -> "arrowUp"
        KeyEvent.KEYCODE_DPAD_DOWN -> "arrowDown"
        KeyEvent.KEYCODE_DPAD_LEFT -> "arrowLeft"
        KeyEvent.KEYCODE_DPAD_RIGHT -> "arrowRight"
        KeyEvent.KEYCODE_DPAD_CENTER, KeyEvent.KEYCODE_ENTER -> "enter"
        KeyEvent.KEYCODE_ESCAPE -> "escape"
        KeyEvent.KEYCODE_DEL -> "backspace"
        KeyEvent.KEYCODE_TAB -> "tab"
        KeyEvent.KEYCODE_SPACE -> "space"
        else -> null
    }

    @Deprecated("Android TV still routes remote Back through this callback")
    override fun onBackPressed() {
        if (sessionPanel.visibility == View.VISIBLE && panelSetup.visibility != View.VISIBLE) {
            hidePlaybackPanel()
        } else if (pairingSection.visibility == View.VISIBLE && signaling == null) {
            clearSenderSelection(requestFocus = true)
        } else if (peer != null || signaling != null || state == UiState.CONNECTED || state == UiState.CONNECTING) {
            confirmDisconnect()
        } else {
            super.onBackPressed()
        }
    }

    override fun onDestroy() {
        uiHandler.removeCallbacks(hideSessionPanel)
        teardownSession(closeSignaling = true)
        discovery?.stop()
        discovery = null
        scope.cancel()
        super.onDestroy()
    }

    // ---------- Discovery & pairing ----------

    private fun restartDiscovery() {
        discovery?.stop()
        senderList.removeAllViews()
        discoveryLabel.text = getString(R.string.discovery_searching)
        discovery?.start()
    }

    private fun renderSenders(senders: List<SenderInfo>) {
        if (state != UiState.SCANNING && state != UiState.ERROR) return
        discoveredSenders = senders.sortedBy { it.displayName.lowercase() }
        val selectedKey = selectedSender?.stableKey()
        if (selectedKey != null) {
            val previous = selectedSender
            val refreshed = discoveredSenders.firstOrNull { it.stableKey() == selectedKey }
            if (refreshed == null) {
                val lostName = previous?.displayName.orEmpty()
                clearSenderSelection(requestFocus = false)
                discoveryLabel.text = getString(R.string.selected_sender_lost_fmt, lostName)
            } else if (previous != null &&
                (refreshed.host != previous.host || refreshed.port != previous.port)
            ) {
                val lostName = previous.displayName
                clearSenderSelection(requestFocus = false)
                discoveryLabel.text = getString(R.string.selected_sender_changed_fmt, lostName)
            } else {
                selectedSender = refreshed
                selectedSenderText.text = getString(
                    R.string.selected_sender_fmt,
                    refreshed.displayName,
                    refreshed.endpoint(),
                )
                return
            }
        }
        senderList.removeAllViews()
        if (discoveredSenders.isEmpty()) {
            discoveryLabel.text = getString(R.string.discovery_empty)
            return
        }
        discoveryLabel.text = getString(R.string.discovery_found)
        for (sender in discoveredSenders) {
            val label = sender.displayName
            val btn = Button(this).apply {
                text = getString(R.string.sender_available_fmt, label, sender.endpoint())
                isAllCaps = false
                maxLines = 2
                ellipsize = android.text.TextUtils.TruncateAt.END
                gravity = Gravity.START or Gravity.CENTER_VERTICAL
                textSize = 24f
                setTextColor(resources.getColorStateList(R.color.selector_secondary_text))
                setBackgroundResource(R.drawable.selector_device_button)
                installDpadFocus(this)
                minHeight = dp(96)
                setPadding(dp(20), dp(14), dp(20), dp(14))
                setLineSpacing(dp(2).toFloat(), 1f)
                layoutParams = LinearLayout.LayoutParams(
                    LinearLayout.LayoutParams.MATCH_PARENT,
                    LinearLayout.LayoutParams.WRAP_CONTENT,
                ).apply { bottomMargin = dp(10) }
                setOnClickListener { selectSender(sender) }
            }
            senderList.addView(btn)
        }
        senderList.getChildAt(0)?.requestFocus()
    }

    private fun SenderInfo.stableKey(): String = deviceId ?: instanceName

    private fun SenderInfo.endpoint(): String = "$host:$port"

    private fun selectSender(sender: SenderInfo) {
        selectedSender = sender
        senderList.visibility = View.GONE
        btnRetry.visibility = View.GONE
        pairingSection.visibility = View.VISIBLE
        selectedSenderText.text = getString(
            R.string.selected_sender_fmt,
            sender.displayName,
            sender.endpoint(),
        )
        discoveryLabel.text = getString(R.string.token_hint)
        tokenInput.text?.clear()
        tokenInput.requestFocus()
    }

    private fun clearSenderSelection(requestFocus: Boolean) {
        selectedSender = null
        pairingSection.visibility = View.GONE
        senderList.visibility = View.VISIBLE
        btnRetry.visibility = View.VISIBLE
        tokenInput.text?.clear()
        if (discoveredSenders.isEmpty()) {
            discoveryLabel.text = getString(R.string.discovery_empty)
        } else {
            discoveryLabel.text = getString(R.string.discovery_found)
        }
        if (requestFocus) (senderList.getChildAt(0) ?: btnRetry).requestFocus()
    }

    private fun connectSelectedSender() {
        val sender = selectedSender ?: run {
            clearSenderSelection(requestFocus = true)
            return
        }
        val current = discoveredSenders.firstOrNull { it.stableKey() == sender.stableKey() }
        if (current == null || current.host != sender.host || current.port != sender.port) {
            val lostName = sender.displayName
            clearSenderSelection(requestFocus = false)
            discoveryLabel.text = getString(R.string.selected_sender_changed_fmt, lostName)
            return
        }
        selectedSender = current
        val token = ManualPairing.parseTokenOnly(tokenInput.text?.toString().orEmpty())
        if (token == null) {
            discoveryLabel.text = getString(R.string.pairing_token_prompt_fmt, current.displayName)
            tokenInput.requestFocus()
            return
        }
        connectTo(current.host, current.port, token, current.displayName)
    }

    private fun connectManual() {
        when (val result = ManualPairing.parse(manualInput.text?.toString().orEmpty())) {
            is PairingResult.Failure -> {
                discoveryLabel.text = getString(R.string.manual_invalid)
                showTransientError(result.reason)
                manualInput.requestFocus()
            }
            is PairingResult.Success -> connectTo(
                host = result.info.host,
                port = result.info.port,
                token = result.info.token,
                label = "${result.info.host}:${result.info.port}",
            )
        }
    }

    // ---------- Session ----------

    private fun connectTo(host: String, port: Int, token: String, label: String) {
        teardownSession(closeSignaling = true)
        offerHandled = false
        videoShown = false
        connectedSenderLabel = label

        senderText.text = getString(R.string.sender_fmt, label)
        setStatus(UiState.CONNECTING, getString(R.string.status_contacting_fmt, label))
        panelSetup.visibility = View.VISIBLE
        sessionPanel.visibility = View.GONE
        discovery?.stop()

        // WebRTC peer (renderer sudah siap di layout).
        peer = buildPeer()

        // Signaling client.
        signaling = SignalingClient(
            onOpen = { setStatus(UiState.CONNECTING, getString(R.string.status_signaling_open)) },
            onHelloOk = { server ->
                setStatus(UiState.CONNECTING, getString(R.string.status_pairing_ok_fmt, server))
            },
            onOffer = { sdp -> handleOffer(sdp) },
            onIce = { candidate ->
                Log.i(TAG, "ICE dari sender <- ${candidate.candidate}")
                peer?.addIceCandidate(candidate)
            },
            onSessionConfig = { audio -> onSessionConfig(audio) },
            onRemoteInputState = { enabled ->
                remoteInputEnabled = enabled
                remoteInputText.visibility = if (enabled && videoShown) View.VISIBLE else View.GONE
            },
            onError = { code, message -> onSignalingError(code, message) },
            onClosed = { reason -> onRemoteClosed(reason) },
        ).also {
            it.connect(
                host = host,
                port = port,
                token = token,
                deviceId = receiverIdentity.id,
                deviceName = receiverIdentity.name,
            )
        }
    }

    /// Bangun ReceiverPeerConnection baru dengan callback lengkap.
    /// Dipakai saat connect awal maupun saat re-arm (offer berikutnya
    /// setelah mirror-stop / Start ulang dari sender).
    private fun buildPeer(): ReceiverPeerConnection {
        val epoch = ++peerEpoch
        fun current() = epoch == peerEpoch
        val lowLatency = getPreferences(Context.MODE_PRIVATE).getBoolean(LOW_LATENCY_PREF, false)
        Log.i(TAG, "peer lowLatency=$lowLatency")
        val p = ReceiverPeerConnection(
            context = this,
            lowLatency = lowLatency,
            onIceCandidate = { candidate: IceCandidateDto ->
                if (current()) {
                    Log.i(TAG, "ICE lokal -> ${candidate.candidate}")
                    signaling?.sendIce(candidate)
                }
            },
            onStateChange = { peerState -> if (current()) onPeerState(peerState) },
            onError = { message -> if (current()) onSessionError(message) },
            onFirstFrame = { if (current()) onVideoFrame() },
        )
        p.attachRenderer(videoRenderer)
        // Letterbox: jangan rentangkan (stretch) konten 16:10 ke panel 16:9 —
        // memperbaiki keluhan "gambar buram/gepeng".
        videoRenderer.setScalingType(RendererCommon.ScalingType.SCALE_ASPECT_FIT)
        p.start()
        p.startStatsLoop { st ->
            Log.i(TAG, "stats: $st")
            statsText.text = getString(
                R.string.stats_fmt,
                st.decodedFps,
                st.framesDecoded,
                st.packetsLost,
                st.bitrateKbps,
                st.jitterBufferMs,
                st.rttMs,
            )
            renderAudioStatus(st.audioKbps)
        }
        return p
    }

    /** Terapkan konfigurasi audio dari sender (SessionConfig). */
    private fun onSessionConfig(audio: com.wdt.receiver.signaling.AudioSessionConfigDto) {
        Log.i(
            TAG,
            "sessionConfig: enabled=${audio.enabled} route=${audio.route} " +
                "${audio.sampleRate}Hz/${audio.channels}ch ${audio.codec}",
        )
        audioActive = audio.enabled
        audioRouteLabel = when (audio.route) {
            "tv" -> getString(R.string.audio_route_tv)
            "both" -> getString(R.string.audio_route_both)
            "muted" -> getString(R.string.audio_route_muted)
            else -> getString(R.string.audio_route_laptop)
        }
        peer?.setAudioEnabled(audio.enabled)
        renderAudioStatus(0.0)
    }

    /** Perbarui baris audio di panel sesi (lokasi + bitrate bila aktif). */
    private fun renderAudioStatus(audioKbps: Double) {
        if (!audioActive) {
            audioText.text = getString(R.string.audio_status_off_fmt, audioRouteLabel)
            return
        }
        val rate = if (audioKbps > 0) " · %.0f kbps".format(audioKbps) else ""
        audioText.text = getString(R.string.audio_status_fmt, audioRouteLabel, rate)
    }

    private fun handleOffer(sdp: String) {
        // Offer bisa datang berulang (Start ulang dari sender setelah Stop):
        // tutup peer lama, buat peer baru, proses offer di atasnya.
        peerEpoch++ // invalidate callback peer lama sebelum dibuang
        peer?.let { old ->
            old.stopStatsLoop()
            old.close()
        }
        val p = buildPeer()
        peer = p
        offerHandled = true
        setStatus(UiState.CONNECTING, getString(R.string.status_offer_received))
        p.setRemoteOffer(
            sdp = sdp,
            onAnswerReady = { answer ->
                signaling?.sendAnswer(answer)
                setStatus(UiState.CONNECTING, getString(R.string.status_answer_sent))
            },
            onFailure = { error -> onSessionError(error) },
        )
    }

    private fun onPeerState(peerState: PeerState) {
        Log.i(TAG, "peerState=$peerState")
        when (peerState) {
            PeerState.CONNECTED -> {
                setStatus(UiState.CONNECTED, getString(R.string.status_connected_waiting_video))
            }
            PeerState.CONNECTING -> setStatus(UiState.CONNECTING, getString(R.string.status_connecting_peer))
            PeerState.DISCONNECTED -> setStatus(
                UiState.CONNECTING,
                getString(R.string.status_peer_recovering),
            )
            PeerState.FAILED -> onSessionError(getString(R.string.err_webrtc_failed))
            PeerState.CLOSED -> Unit
            PeerState.IDLE -> Unit
        }
    }

    private fun onVideoFrame() {
        if (videoShown) return
        videoShown = true
        remoteInputText.visibility = if (remoteInputEnabled) View.VISIBLE else View.GONE
        setStatus(UiState.CONNECTED, getString(R.string.status_video_shown))
        videoRenderer.visibility = View.VISIBLE
        panelSetup.visibility = View.GONE
        sessionPanel.clearFocus()
        showPlaybackPanel(autoHide = true)
    }

    private fun onSignalingError(code: String, message: String) {
        Log.i(TAG, "signalingError code=$code message=$message")
        val human = when (code) {
            "badToken" -> getString(R.string.err_bad_token)
            "senderBusy" -> getString(R.string.err_sender_busy)
            "protoMismatch" -> getString(R.string.err_proto_mismatch)
            "networkError" -> getString(R.string.err_network)
            else -> getString(R.string.err_generic)
        }
        onSessionError(human)
    }

    private fun onRemoteClosed(reason: String) {
        Log.i(TAG, "remoteClosed reason=$reason")
        if (state == UiState.ERROR) return
        if (reason == "mirror-stop") {
            // Sender berhenti mirror tapi sesi WS tetap hidup: buang peer,
            // re-arm untuk offer berikutnya (Start ulang tanpa Connect lagi).
            peerEpoch++ // callback peer lama diabaikan
            peer?.let { old ->
                old.stopStatsLoop()
                old.close()
            }
            peer = null
            offerHandled = false
            videoShown = false
            remoteInputText.visibility = View.GONE
            audioActive = false
            audioText.text = ""
            statsText.text = ""
            setStatus(UiState.CONNECTED, getString(R.string.status_mirror_stopped), paused = true)
            sessionPanel.clearFocus()
            showPlaybackPanel(autoHide = true)
            return
        }
        Toast.makeText(this, getString(R.string.session_ended_fmt, reason), Toast.LENGTH_SHORT).show()
        backToScanning()
    }

    private fun onSessionError(message: String) {
        Log.w(TAG, "sessionError: $message")
        setStatus(UiState.ERROR, message)
        Toast.makeText(this, message, Toast.LENGTH_LONG).show()
        teardownSession(closeSignaling = true)
        panelSetup.visibility = View.VISIBLE
        sessionPanel.visibility = View.GONE
        discoveryLabel.text = getString(R.string.discovery_retry_hint)
        if (selectedSender != null) {
            pairingSection.visibility = View.VISIBLE
            senderList.visibility = View.GONE
            btnRetry.visibility = View.GONE
            discovery?.start()
            tokenInput.selectAll()
            tokenInput.requestFocus()
        } else {
            btnRetry.requestFocus()
        }
    }

    private fun backToScanning() {
        teardownSession(closeSignaling = true)
        connectedSenderLabel = null
        clearSenderSelection(requestFocus = false)
        videoRenderer.visibility = View.VISIBLE
        panelSetup.visibility = View.VISIBLE
        sessionPanel.visibility = View.GONE
        setStatus(UiState.SCANNING, getString(R.string.discovery_searching))
        restartDiscovery()
    }

    private fun teardownSession(closeSignaling: Boolean) {
        Log.i(TAG, "teardownSession closeSignaling=$closeSignaling state=$state")
        peerEpoch++
        uiHandler.removeCallbacks(hideSessionPanel)
        peer?.stopStatsLoop()
        statsText.text = ""
        audioText.text = ""
        remoteInputEnabled = false
        remoteInputText.visibility = View.GONE
        audioActive = false
        peer?.close()
        peer = null
        if (closeSignaling) signaling?.close("receiver-stop") else signaling?.shutdown()
        signaling = null
        offerHandled = false
        videoShown = false
    }

    private fun showPlaybackPanel(autoHide: Boolean) {
        uiHandler.removeCallbacks(hideSessionPanel)
        sessionPanel.visibility = View.VISIBLE
        if (autoHide) uiHandler.postDelayed(hideSessionPanel, SESSION_PANEL_TIMEOUT_MS)
    }

    private fun hidePlaybackPanel() {
        uiHandler.removeCallbacks(hideSessionPanel)
        sessionPanel.clearFocus()
        sessionPanel.visibility = View.GONE
    }

    private fun openKeyboard(input: EditText) {
        input.showSoftInputOnFocus = true
        input.requestFocus()
        uiHandler.post {
            val keyboard = getSystemService(Context.INPUT_METHOD_SERVICE) as InputMethodManager
            keyboard.showSoftInput(input, InputMethodManager.SHOW_IMPLICIT)
        }
    }

    private fun closeKeyboard(input: EditText) {
        val keyboard = getSystemService(Context.INPUT_METHOD_SERVICE) as InputMethodManager
        keyboard.hideSoftInputFromWindow(input.windowToken, 0)
        input.showSoftInputOnFocus = false
    }

    private fun confirmDisconnect() {
        uiHandler.removeCallbacks(hideSessionPanel)
        val dialog = AlertDialog.Builder(this)
            .setTitle(R.string.dialog_disconnect_title)
            .setMessage(R.string.dialog_disconnect_message)
            .setNegativeButton(R.string.dialog_keep_sharing) { dialog, _ ->
                dialog.dismiss()
                if (videoShown) showPlaybackPanel(autoHide = true)
            }
            .setPositiveButton(R.string.dialog_disconnect_confirm) { _, _ -> backToScanning() }
            .create()
        dialog.setOnShowListener {
            dialog.getButton(AlertDialog.BUTTON_NEGATIVE).requestFocus()
        }
        dialog.show()
    }

    private fun showTransientError(message: String) {
        Toast.makeText(this, message, Toast.LENGTH_SHORT).show()
    }

    private fun loadReceiverIdentity(): ReceiverIdentity {
        val prefs = getSharedPreferences(IDENTITY_PREFS, Context.MODE_PRIVATE)
        val id = prefs.getString(IDENTITY_ID, null)?.takeIf { it.isNotBlank() }
            ?: UUID.randomUUID().toString()
        val defaultName = getString(R.string.device_label_fmt, Build.MODEL ?: "Android TV")
        val name = prefs.getString(IDENTITY_NAME, null)?.trim()?.takeIf { it.length >= 2 }
            ?: defaultName.take(32)
        prefs.edit().putString(IDENTITY_ID, id).putString(IDENTITY_NAME, name).apply()
        return ReceiverIdentity(id = id, name = name)
    }

    private fun saveReceiverName() {
        val name = receiverNameInput.text?.toString().orEmpty()
            .trim()
            .replace(Regex("\\s+"), " ")
            .take(32)
        if (name.length < 2) {
            showTransientError(getString(R.string.receiver_name_invalid))
            receiverNameInput.requestFocus()
            return
        }
        receiverIdentity = receiverIdentity.copy(name = name)
        getSharedPreferences(IDENTITY_PREFS, Context.MODE_PRIVATE)
            .edit()
            .putString(IDENTITY_NAME, name)
            .apply()
        showTransientError(getString(R.string.receiver_name_saved))
        btnSaveReceiverName.requestFocus()
    }

    private fun configureSetupLayout() {
        val widthDp = resources.configuration.screenWidthDp
        val heightDp = resources.configuration.screenHeightDp
        val stacked = widthDp < 960

        setupContent.orientation = if (stacked) LinearLayout.VERTICAL else LinearLayout.HORIZONTAL
        setupContent.gravity = if (stacked) Gravity.TOP else Gravity.CENTER_VERTICAL

        val introParams = setupIntro.layoutParams as LinearLayout.LayoutParams
        if (stacked) {
            introParams.width = LinearLayout.LayoutParams.MATCH_PARENT
            introParams.height = LinearLayout.LayoutParams.WRAP_CONTENT
            introParams.weight = 0f
            introParams.marginEnd = 0
            introParams.bottomMargin = dp(if (heightDp < 540) 12 else 20)
            setupHeadline.textSize = if (widthDp < 520) 34f else 36f
            setupDescription.textSize = 24f
        } else {
            introParams.width = 0
            introParams.height = LinearLayout.LayoutParams.WRAP_CONTENT
            introParams.weight = 1f
            introParams.marginEnd = dp(48)
            introParams.bottomMargin = 0
            setupHeadline.textSize = 44f
            setupDescription.textSize = 24f
        }
        setupIntro.layoutParams = introParams

        val connectionParams = connectionPanel.layoutParams as LinearLayout.LayoutParams
        if (stacked) {
            connectionParams.width = LinearLayout.LayoutParams.MATCH_PARENT
            connectionParams.height = 0
            connectionParams.weight = 1f
        } else {
            connectionParams.width = dp(480)
            connectionParams.height = LinearLayout.LayoutParams.MATCH_PARENT
            connectionParams.weight = 0f
        }
        connectionPanel.layoutParams = connectionParams
        val panelInset = when {
            widthDp < 520 -> dp(18)
            widthDp < 960 -> dp(28)
            else -> dp(40)
        }
        val verticalInset = if (heightDp < 540) dp(18) else dp(30)
        panelSetup.setPadding(panelInset, verticalInset, panelInset, verticalInset)
        connectionPanel.setPadding(dp(if (stacked) 18 else 24), dp(20), dp(if (stacked) 18 else 24), dp(20))
        setupStatusText.maxWidth = dp(if (widthDp < 520) 210 else 300)
        setupStatusText.maxLines = 2
        setupStatusText.textSize = 24f
    }

    private fun configureSessionPanel() {
        val widthDp = resources.configuration.screenWidthDp
        val heightDp = resources.configuration.screenHeightDp
        val margin = dp(if (widthDp < 520) 16 else 32)
        val availableWidth = resources.displayMetrics.widthPixels - margin * 2
        val maxWidth = dp(if (widthDp < 520) 520 else 620)
        val params = sessionPanel.layoutParams as FrameLayout.LayoutParams
        params.width = minOf(maxWidth, availableWidth)
        params.marginStart = margin
        params.marginEnd = margin
        params.bottomMargin = dp(if (heightDp < 540) 18 else 32)
        sessionPanel.layoutParams = params
        if (widthDp < 520) sessionPanel.setPadding(dp(18), dp(18), dp(18), dp(18))
    }

    private fun dp(value: Int): Int = (value * resources.displayMetrics.density).toInt()

    private fun installDpadFocus(view: View) {
        view.setOnFocusChangeListener { focusedView, hasFocus ->
            applyFocusScale(focusedView, hasFocus)
        }
    }

    private fun applyFocusScale(view: View, hasFocus: Boolean) {
        val scale = if (hasFocus) 1.03f else 1f
        view.scaleX = scale
        view.scaleY = scale
    }

    private fun setStatus(newState: UiState, message: String, paused: Boolean = false) {
        // Pertahanan: WebRTC/OkHttp bisa memanggil callback dari thread lain.
        // Menyentuh View dari non-main thread memicu
        // CalledFromWrongThreadException (dan pernah membuat proses abort
        // lewat batas JNI). Selalu pindah ke main thread dulu.
        if (android.os.Looper.myLooper() != android.os.Looper.getMainLooper()) {
            uiHandler.post { setStatus(newState, message, paused) }
            return
        }
        Log.i(TAG, "state=$newState message=$message")
        state = newState
        val friendly = when (newState) {
            UiState.SCANNING -> getString(R.string.status_ready)
            UiState.CONNECTING -> getString(R.string.status_connecting)
            UiState.CONNECTED -> when {
                paused -> getString(R.string.status_paused)
                videoShown -> getString(R.string.status_sharing)
                else -> getString(R.string.status_connected_waiting_screen)
            }
            UiState.ERROR -> getString(R.string.status_needs_check)
        }
        statusText.text = getString(R.string.status_fmt, friendly)
        setupStatusText.text = friendly
        sessionBadge.visibility = View.GONE
        val statusBackground = when (newState) {
            UiState.CONNECTED -> R.drawable.bg_status_connected
            UiState.ERROR -> R.drawable.bg_status_error
            UiState.CONNECTING -> R.drawable.bg_status_connecting
            UiState.SCANNING -> R.drawable.bg_status_ready
        }
        statusText.setTextColor(resources.getColor(R.color.text_primary))
        setupStatusText.setTextColor(resources.getColor(R.color.text_primary))
        setupStatusText.setBackgroundResource(statusBackground)
        setupDescription.setTextColor(
            resources.getColor(if (newState == UiState.ERROR) R.color.text_primary else R.color.text_secondary),
        )
        when (newState) {
            UiState.SCANNING -> {
                setupHeadline.text = getString(R.string.setup_headline_ready)
                setupDescription.text = getString(R.string.setup_desc_ready)
            }
            UiState.CONNECTING -> {
                setupHeadline.text = getString(R.string.setup_headline_connecting)
                setupDescription.text = getString(R.string.setup_desc_connecting)
            }
            UiState.CONNECTED -> {
                setupHeadline.text = getString(R.string.setup_headline_connected)
                setupDescription.text = getString(R.string.setup_desc_connected)
            }
            UiState.ERROR -> {
                setupHeadline.text = getString(R.string.setup_headline_error)
                setupDescription.text = message
            }
        }
        if (connectedSenderLabel == null) senderText.text = getString(R.string.sender_none)
    }
}
