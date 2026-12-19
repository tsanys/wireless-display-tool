package com.wdt.receiver.discovery

import android.content.Context
import android.net.nsd.NsdManager
import android.net.nsd.NsdServiceInfo
import android.net.wifi.WifiManager
import android.os.Build
import android.os.Handler
import android.os.Looper
import android.os.SystemClock
import android.util.Log

/**
 * Sender WDT yang ditemukan via mDNS/NSD.
 *
 * @property instanceName nama instance mDNS, mis. "WDT MacBook-Pro".
 * @property host alamat IP sender (hostAddress).
 * @property port port signaling server.
 * @property proto TXT `proto` bila ada (versi protokol).
 * @property version TXT `ver` bila ada (versi sender app).
 */
data class SenderInfo(
    val deviceId: String?,
    val displayName: String,
    val instanceName: String,
    val host: String,
    val port: Int,
    val proto: Int?,
    val version: String?,
)

/**
 * NSD discovery untuk menemukan sender WDT di LAN.
 *
 * Service type mengikuti `core/src/signaling/protocol.rs`
 * (`_wdt._tcp.local.`); Android memakai bentuk `_wdt._tcp`.
 *
 * Resolve dilakukan satu per satu (NsdManager tidak mengizinkan resolve
 * bersamaan) lewat antrean internal. MulticastLock diambil selama
 * discovery agar mDNS andal di device TV.
 */
class NsdDiscovery(
    context: Context,
    private val onSendersChanged: (List<SenderInfo>) -> Unit,
    private val onError: (String) -> Unit = {},
) {
    private val appContext = context.applicationContext
    private val main = Handler(Looper.getMainLooper())
    private val nsdManager =
        appContext.getSystemService(Context.NSD_SERVICE) as NsdManager
    private val wifiManager =
        appContext.applicationContext.getSystemService(Context.WIFI_SERVICE) as? WifiManager

    private var multicastLock: WifiManager.MulticastLock? = null
    private var discovering = false

    /** Sender yang sudah ter-resolve, key = stable deviceId bila tersedia. */
    private val resolved = LinkedHashMap<String, SenderInfo>()

    /** Pemetaan nama instance ke key identity untuk menangani service lost. */
    private val resolvedKeyByInstance = LinkedHashMap<String, String>()

    /** instanceName yang menunggu resolve (antrean serial). */
    private val pendingResolve = ArrayDeque<String>()

    /** serviceInfo mentah per instanceName (untuk menandai hilang). */
    private val rawServices = LinkedHashMap<String, NsdServiceInfo>()
    private var resolving = false
    private var resolveScheduled = false
    private var lastResolveStartedMs = 0L
    private val resolveTick = Runnable {
        resolveScheduled = false
        resolveNext()
    }

    private val discoveryListener = object : NsdManager.DiscoveryListener {
        override fun onDiscoveryStarted(serviceType: String) {
            Log.d(TAG, "discovery started: $serviceType")
        }

        override fun onServiceFound(service: NsdServiceInfo) {
            val name = service.serviceName?.takeIf { it.isNotBlank() } ?: return
            if (name.length > MAX_INSTANCE_NAME_CHARS) {
                Log.w(TAG, "nama service terlalu panjang; diabaikan")
                return
            }
            if (!rawServices.containsKey(name) && rawServices.size >= MAX_RAW_SERVICES) {
                Log.w(TAG, "batas service mentah tercapai; $name diabaikan")
                return
            }
            rawServices[name] = service
            if (name !in pendingResolve) {
                if (pendingResolve.size >= MAX_PENDING_RESOLVE) {
                    Log.w(TAG, "antrean resolve penuh; $name diabaikan")
                    return
                }
                pendingResolve.addLast(name)
            }
            resolveNext()
        }

        override fun onServiceLost(service: NsdServiceInfo) {
            val name = service.serviceName ?: return
            rawServices.remove(name)
            pendingResolve.remove(name)
            val key = resolvedKeyByInstance.remove(name) ?: name
            if (resolved.remove(key) != null) {
                publish()
            }
        }

        override fun onDiscoveryStopped(serviceType: String) {
            Log.d(TAG, "discovery stopped: $serviceType")
        }

        override fun onStartDiscoveryFailed(serviceType: String, errorCode: Int) {
            Log.e(TAG, "start discovery failed: $errorCode")
            discovering = false
            releaseLock()
            postError("NSD discovery gagal start (kode $errorCode)")
        }

        override fun onStopDiscoveryFailed(serviceType: String, errorCode: Int) {
            Log.e(TAG, "stop discovery failed: $errorCode")
            runCatching { nsdManager.stopServiceDiscovery(this) }
        }
    }

    private val resolveListener = object : NsdManager.ResolveListener {
        override fun onResolveFailed(serviceInfo: NsdServiceInfo, errorCode: Int) {
            Log.w(TAG, "resolve failed ${serviceInfo.serviceName}: $errorCode")
            resolving = false
            resolveNext()
        }

        override fun onServiceResolved(serviceInfo: NsdServiceInfo) {
            resolving = false
            val name = serviceInfo.serviceName
                ?.takeIf { it.isNotBlank() && it.length <= MAX_INSTANCE_NAME_CHARS }
                ?: run {
                    resolveNext()
                    return
                }
            val host = resolveHostAddress(serviceInfo)?.takeIf {
                it.isNotBlank() && it.length <= MAX_HOST_CHARS &&
                    it.none { c -> Character.isISOControl(c) } && it.none(Char::isWhitespace)
            }
            val port = serviceInfo.port
            if (host == null || port !in 1..65535) {
                resolveNext()
                return
            }
            val deviceId = txtString(serviceInfo, "id")
                ?.trim()
                ?.takeIf {
                    it.isNotEmpty() && it.length <= MAX_DEVICE_ID_CHARS &&
                        it.none { c -> Character.isISOControl(c) }
                }
            val key = deviceId ?: name
            val displayNameFallback = name.removePrefix("WDT ").ifBlank { name }
            val displayName = txtString(serviceInfo, "name")
                ?.filter { c -> !Character.isISOControl(c) }
                ?.trim()
                ?.take(MAX_DISPLAY_NAME_CHARS)
                ?.ifBlank { displayNameFallback }
                ?: displayNameFallback
            val version = txtString(serviceInfo, "ver")
                ?.filter { c -> !Character.isISOControl(c) }
                ?.trim()
                ?.take(MAX_VERSION_CHARS)
                ?.ifBlank { null }
            resolvedKeyByInstance.put(name, key)?.takeIf { it != key }?.let { resolved.remove(it) }
            if (!resolved.containsKey(key) && resolved.size >= MAX_RESOLVED_SENDERS) {
                val oldestKey = resolved.keys.firstOrNull()
                if (oldestKey != null) {
                    resolved.remove(oldestKey)
                    resolvedKeyByInstance.values.removeAll { it == oldestKey }
                }
            }
            resolved.remove(key)
            resolved[key] = SenderInfo(
                deviceId = deviceId,
                displayName = displayName,
                instanceName = name,
                host = host,
                port = port,
                proto = txtString(serviceInfo, "proto")?.trim()?.toIntOrNull()?.takeIf { it > 0 },
                version = version,
            )
            publish()
            resolveNext()
        }
    }

    /** Mulai discovery; idempoten. */
    fun start() {
        if (discovering) return
        acquireLock()
        main.removeCallbacks(resolveTick)
        resolved.clear()
        resolvedKeyByInstance.clear()
        rawServices.clear()
        pendingResolve.clear()
        resolving = false
        resolveScheduled = false
        lastResolveStartedMs = 0L
        runCatching {
            nsdManager.discoverServices(SERVICE_TYPE, NsdManager.PROTOCOL_DNS_SD, discoveryListener)
            discovering = true
        }.onFailure {
            Log.e(TAG, "discoverServices gagal", it)
            releaseLock()
            postError("NSD discovery gagal: ${it.message}")
        }
    }

    /** Hentikan discovery dan lepas lock; idempoten. */
    fun stop() {
        if (discovering) {
            runCatching { nsdManager.stopServiceDiscovery(discoveryListener) }
            discovering = false
        }
        main.removeCallbacks(resolveTick)
        resolveScheduled = false
        releaseLock()
    }

    private fun resolveNext() {
        if (resolving || pendingResolve.isEmpty()) return
        val now = SystemClock.elapsedRealtime()
        val wait = MIN_RESOLVE_INTERVAL_MS - (now - lastResolveStartedMs)
        if (wait > 0) {
            if (!resolveScheduled) {
                resolveScheduled = true
                main.postDelayed(resolveTick, wait)
            }
            return
        }
        var nextName: String? = null
        var service: NsdServiceInfo? = null
        while (pendingResolve.isNotEmpty()) {
            val candidate = pendingResolve.removeFirst()
            val raw = rawServices[candidate] ?: continue
            nextName = candidate
            service = raw
            break
        }
        if (nextName == null || service == null) return
        resolving = true
        lastResolveStartedMs = now
        // resolveService deprecated di API 34 (diganti registerServiceInfoCallback),
        // tapi tetap didukung dan merupakan satu-satunya jalur untuk API < 34
        // (baseline device Android 11 / API 30).
        @Suppress("DEPRECATION")
        runCatching { nsdManager.resolveService(service, resolveListener) }
            .onFailure {
                Log.w(TAG, "resolveService gagal untuk $nextName", it)
                resolving = false
                resolveNext()
            }
    }

    private fun publish() {
        val snapshot = resolved.values.toList()
        main.post { onSendersChanged(snapshot) }
    }

    private fun postError(message: String) {
        main.post { onError(message) }
    }

    private fun acquireLock() {
        val lock = wifiManager
            ?.createMulticastLock("wdt-nsd")
            ?.apply { setReferenceCounted(true) }
        runCatching {
            lock?.acquire()
            multicastLock = lock
        }.onFailure { Log.w(TAG, "multicast lock gagal", it) }
    }

    private fun releaseLock() {
        runCatching {
            multicastLock?.takeIf { it.isHeld }?.release()
        }
        multicastLock = null
    }

    /** Baca TXT record sebagai String. */
    private fun txtString(info: NsdServiceInfo, key: String): String? {
        val bytes = info.attributes?.get(key) ?: return null
        return runCatching { String(bytes, Charsets.UTF_8) }.getOrNull()
    }

    /**
     * Ambil alamat host service.
     *
     * API 34+ memakai `hostAddresses` (menggantikan `host` yang deprecated);
     * API < 34 memakai `host`. Keduanya mengembalikan alamat pertama yang
     * tersedia agar tetap kompatibel dengan device baseline Android 11.
     */
    private fun resolveHostAddress(info: NsdServiceInfo): String? {
        if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.UPSIDE_DOWN_CAKE) {
            info.hostAddresses?.firstOrNull()?.hostAddress?.let { return it }
        }
        @Suppress("DEPRECATION")
        return info.host?.hostAddress
    }

    companion object {
        private const val TAG = "NsdDiscovery"

        /** Sama dengan MDNS_SERVICE_TYPE di core (bentuk Android tanpa domain). */
        const val SERVICE_TYPE = "_wdt._tcp"

        private const val MAX_RAW_SERVICES = 128
        private const val MAX_PENDING_RESOLVE = 64
        private const val MAX_RESOLVED_SENDERS = 64
        private const val MIN_RESOLVE_INTERVAL_MS = 150L
        private const val MAX_INSTANCE_NAME_CHARS = 128
        private const val MAX_DEVICE_ID_CHARS = 64
        private const val MAX_DISPLAY_NAME_CHARS = 64
        private const val MAX_HOST_CHARS = 255
        private const val MAX_VERSION_CHARS = 32
    }
}
