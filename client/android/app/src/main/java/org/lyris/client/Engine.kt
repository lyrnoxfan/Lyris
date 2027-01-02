package org.lyris.client

import android.app.Notification
import android.app.NotificationChannel
import android.app.NotificationManager
import android.app.PendingIntent
import android.net.VpnService
import android.os.ParcelFileDescriptor
import android.content.BroadcastReceiver
import android.content.ComponentName
import android.content.Context
import android.content.Intent
import android.content.pm.ServiceInfo
import android.net.ConnectivityManager
import android.net.LocalSocket
import android.net.LocalSocketAddress
import android.net.NetworkCapabilities
import android.os.Build
import android.os.Process
import android.os.SystemClock
import android.service.quicksettings.Tile
import android.service.quicksettings.TileService
import androidx.core.app.NotificationCompat
import androidx.core.content.ContextCompat
import kotlinx.coroutines.*
import kotlinx.coroutines.channels.Channel
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.update
import kotlinx.coroutines.sync.Mutex
import kotlinx.coroutines.sync.withLock
import org.json.JSONArray
import org.json.JSONObject
import java.io.File
import java.util.concurrent.TimeUnit

internal const val SAMPLE_EXPIRY_MS = 5_000L
enum class Phase { OFF, STARTING, RUNNING, STOPPING, ERROR }
data class Link(
    val id: Long?, val target: String, val network: String, val outbound: String, val rule: Int?,
    val inbound: String?, val peer: String?, val ageMs: Long?,
    val tx: Long?, val rx: Long?, val speed: Sample?,
)
private fun JSONObject.counter(key: String) = optLong(key, -1L).takeIf { it >= 0L }
private fun JSONObject.valueOrNull(key: String) = (opt(key) as? String)?.takeIf { it.isNotBlank() }
data class Sample(val up: Long, val down: Long)
data class Reading(
    val uptime: Long = 0, val tx: Long = 0, val rx: Long = 0,
    val active: Int = 0, val rtt: Long = 0, val lost: Long = 0, val recovered: Long = 0,
    val transparent: Boolean = false, val links: List<Link> = emptyList(),
    val history: List<Sample> = emptyList(), val at: Long = 0,
    val rss: Long = 0, val cpuMs: Long? = null, val version: String = "", val cpuPct: Long? = null,
    val sendDrops: Long? = null, val queueDrops: Long? = null,
    val quicFallbacks: Long? = null, val fecSent: Long? = null, val fecSkipped: Long? = null,
    val rootSessions: Long? = null, val rootDnsQueries: Long? = null, val rootDnsFailures: Long? = null,
    val rootDnsSent: Long? = null, val rootTcpOpened: Long? = null, val rootTcpFailures: Long? = null,
    val networkResets: Long? = null,
    val quicSent: Long? = null, val quicCwnd: Long? = null, val quicMtu: Long? = null, val quicMinRtt: Long? = null,
    val rootTcpRefused: Long? = null, val rootTcpTimeout: Long? = null,
    val rootUdpOpened: Long? = null, val rootUdpFailures: Long? = null,
    val rootUidRejected: Long? = null, val bridgeLoopRejections: Long? = null,
    val fakeipMisses: Long? = null,
    val rootDriver: String? = null,
    val h3Fallbacks: Long? = null,
    val rootTcpDns: Long? = null, val rootTcpBlocked: Long? = null,
    val rootUdpRefused: Long? = null, val rootUdpTimeout: Long? = null,
    val rootTcpExitTimeout: Long? = null, val rootTcpLocalTimeout: Long? = null,
    val rootTcpOther: Long? = null,
    val rootUdpExitTimeout: Long? = null, val rootUdpLocalTimeout: Long? = null,
    val rootUdpDns: Long? = null, val rootUdpBlocked: Long? = null,
    val rootUdpOther: Long? = null,
    val webSessionTimeouts: Long? = null, val webHeaderTimeouts: Long? = null, val webReplyTimeouts: Long? = null,
    val dnsAttempts: Long? = null, val dnsFailures: Long? = null, val dnsTimeouts: Long? = null,
    val dnsSlowSuccesses: Long? = null,
    val slowDirect: Long? = null, val slowProxy: Long? = null,
) {
    fun next(j: JSONObject, time: Long): Reading {
        val sent = j.getLong("tx")
        val received = j.getLong("rx")
        val elapsed = (time - at).coerceAtLeast(1)
        val cpu = j.counter("cpu_ms")
        val sample = Sample((sent - tx).coerceAtLeast(0) * 1000 / elapsed,
            (received - rx).coerceAtLeast(0) * 1000 / elapsed)
        val a = j.getJSONArray("connections")
        require(a.length() <= 512)
        val newUptime = j.getLong("uptime")
        val root = j.getBoolean("transparent")
        val resets = j.counter("network_resets")
        val continuous = at != 0L && time - at in 1..SAMPLE_EXPIRY_MS && newUptime >= uptime &&
            sent >= tx && received >= rx && root == transparent
        val old = if (continuous) links.associateBy { it.id } else emptyMap()
        return Reading(newUptime, sent, received, j.getInt("active"),
            j.getLong("rtt_ms"), j.getLong("lost_packets"), j.getLong("recovered"),
            root, List(a.length()) {
                val c = a.getJSONObject(it)
                val id = c.counter("id")
                val last = if (id == null) null else old[id]
                val tx = c.counter("tx")
                val rx = c.counter("rx")
                val speed = if (tx != null && rx != null && last?.tx != null && last.rx != null) {
                    Sample((tx - last.tx).coerceAtLeast(0) * 1000 / elapsed,
                        (rx - last.rx).coerceAtLeast(0) * 1000 / elapsed)
                } else null
                Link(id, c.getString("target"), c.getString("network"), c.getString("outbound"),
                    c.optInt("rule", -1).takeIf { v -> v >= 0 }, c.valueOrNull("inbound"),
                    c.valueOrNull("peer"),
                    c.counter("age_ms"), tx, rx, speed)
            }, if (!continuous) emptyList() else (history + sample).takeLast(60), time,
            j.optLong("rss_kib", 0), cpu, j.optString("version", ""),
            if (continuous && cpu != null && cpuMs != null) {
                (cpu - cpuMs).coerceAtLeast(0) * 100 / elapsed
            } else null, j.counter("send_drops"), j.counter("queue_drops"),
            j.counter("quic_fallbacks"), j.counter("fec_sent"), j.counter("fec_skipped"),
            j.counter("root_sessions"), j.counter("root_dns_queries"), j.counter("root_dns_failures"),
            j.counter("root_dns_sent"), j.counter("root_tcp_opened"), j.counter("root_tcp_failures"),
            resets,
            j.counter("quic_sent"), j.counter("quic_cwnd"), j.counter("quic_mtu"), j.counter("quic_min_rtt"),
             j.counter("root_tcp_refused"), j.counter("root_tcp_timeout"),
            j.counter("root_udp_opened"), j.counter("root_udp_failures"),
            j.counter("root_uid_rejected"), j.counter("bridge_loop_rejections"),
            j.counter("fakeip_misses"),
            j.valueOrNull("root_driver"),
             j.counter("h3_fallbacks"), j.counter("root_tcp_dns"), j.counter("root_tcp_blocked"),
             j.counter("root_udp_refused"), j.counter("root_udp_timeout"),
             j.counter("root_tcp_exit_timeout"), j.counter("root_tcp_local_timeout"),
             j.counter("root_tcp_other"), j.counter("root_udp_exit_timeout"),
             j.counter("root_udp_local_timeout"), j.counter("root_udp_dns"),
             j.counter("root_udp_blocked"), j.counter("root_udp_other"),
             j.counter("web_session_timeouts"), j.counter("web_header_timeouts"), j.counter("web_reply_timeouts"),
            j.counter("dns_upstream_attempts"), j.counter("dns_failures"), j.counter("dns_timeouts"),
            j.counter("dns_slow_successes"), j.counter("root_tcp_slow_direct"), j.counter("root_tcp_slow_proxy"))
    }
}

data class EngineState(val phase: Phase = Phase.OFF, val stats: Reading = Reading(), val problem: String = "", val detached: Boolean = false) {
    val busy get() = phase == Phase.STARTING || phase == Phase.STOPPING
    val running get() = phase == Phase.RUNNING
}

// Only whitelisted event codes are retained. CLI stdout may contain credentials.
data class Event(val time: Long, val code: String, val error: Boolean)
object Engine {
    val state = MutableStateFlow(EngineState())
    val events = MutableStateFlow(emptyList<Event>())
    val resumed = Channel<Unit>(Channel.CONFLATED)
    internal val sampling = ScreenDemand { resumed.trySend(Unit) }
    @Volatile internal var rootServiceActive = false

    internal fun observe(token: Any, demand: Sampling) {
        sampling.update(token, demand)
        if (sampling.current != Sampling.CONNECTIONS) {
            state.update { current ->
                if (current.stats.links.isEmpty()) current
                else current.copy(stats = current.stats.copy(links = emptyList()))
            }
        }
    }

    fun log(code: String, error: Boolean = false) {
        events.update { (listOf(Event(System.currentTimeMillis(), code, error)) + it).take(100) }
    }

    fun action(ctx: Context, action: String) {
        if (state.value.problem == "recover") return
        runCatching {
            ContextCompat.startForegroundService(ctx, Intent(ctx, ProxyService::class.java).setAction(action))
        }.onFailure {
            log("foreground", true)
            if (state.value.phase == Phase.OFF) state.value = EngineState(Phase.ERROR, problem = "foreground")
        }
    }
}

private fun shellWord(value: String) = "'" + value.replace("'", "'\\''") + "'"

internal data class ChainProbe(val status: String, val stage: Int, val setupMs: Long)

data class ProbeTiming(
    val rttMs: Long, val setupMs: Long, val samples: Int = 0,
    val minMs: Long = 0, val maxMs: Long = 0,
)

class Native(private val ctx: Context, private val dir: File = ctx.noBackupFilesDir) {
    val binary get() = File(ctx.applicationInfo.nativeLibraryDir, "liblyris.so")
    val control get() = File(dir, "control.sock")
    val guard get() = File(dir, "guard.sock")
    private val uid = Process.myUid()

    private fun launch(args: List<String>, privileged: Boolean, capture: Boolean): java.lang.Process {
        require(binary.canExecute())
        val argv = listOf(binary.absolutePath) + args
        val command = if (privileged) listOf("su", "-c", "exec " + argv.joinToString(" ", transform = ::shellWord)) else argv
        return ProcessBuilder(command).directory(ctx.noBackupFilesDir)
            .redirectError(ProcessBuilder.Redirect.to(File("/dev/null")))
            .apply { if (!capture) redirectOutput(ProcessBuilder.Redirect.to(File("/dev/null"))) }
            .start()
    }

    private fun runtime(profile: Profile): String {
        if (profile.mode == "mainland") OfflineRules.install(ctx)
        return profile.runtime(dir)
    }

    fun client(profile: Profile): java.lang.Process {
        require(!profile.root)
        val input = runtime(profile)
        val proc = launch(listOf(if (profile.vpn) "vpn" else "client", "-"), false, false)
        try {
            proc.outputStream.use { it.write(input.toByteArray()) }
            return proc
        } catch (e: Exception) {
            proc.destroyForcibly()
            throw e
        }
    }

    suspend fun daemon(profile: Profile) {
        require(profile.root && dir == ctx.noBackupFilesDir)
        android.system.Os.chmod(dir.absolutePath, 0x1c0) // private 0700
        val cm = ctx.getSystemService(ConnectivityManager::class.java)
        // Snapshot before granting root. A live VPN callback covers later changes.
        // Our own VPN network may linger briefly after stopping; ignore it.
        @Suppress("DEPRECATION")
        if (cm.allNetworks.any { network ->
                val caps = cm.getNetworkCapabilities(network) ?: return@any false
                caps.hasTransport(NetworkCapabilities.TRANSPORT_VPN) && !caps.isOwnLyrisVpn()
            }) {
            throw RootStartFailure("vpn")
        }
        val args = listOf("daemon", guard.absolutePath, "$uid") + profile.guardArgs()
        invoke(args,
            runtime(profile), privileged = true, seconds = 20)
    }

    private suspend fun invoke(
        args: List<String>, input: String? = null, privileged: Boolean = false, seconds: Long = 5,
    ): String = withContext(Dispatchers.IO) {
        val proc = launch(args, privileged, true)
        // A root permission dialog may block readers. Include stdin pipe
        // backpressure in the deadline, even for a profile larger than a pipe.
        val writer = async { proc.outputStream.use { if (input != null) it.write(input.toByteArray()) } }
        val output = async { proc.inputStream.use { it.bounded() } }
        try {
            if (!runInterruptible { proc.waitFor(seconds, TimeUnit.SECONDS) }) {
                if (privileged && args.first() == "daemon") throw RootStartFailure("guard_timeout")
                error("core timeout")
            }
            val response = output.await().decodeToString(throwOnInvalidSequence = true).trim()
            if (proc.exitValue() != 0 && privileged && args.first() == "daemon") {
                val code = rootFailure(response)
                if (code == "recover") throw RecoveryNeeded()
                throw RootStartFailure(code)
            }
            check(proc.exitValue() == 0)
            writer.await()
            response
        } finally {
            if (proc.isAlive) proc.destroyForcibly()
        }
    }

    suspend fun checkConfig(profile: Profile) = invoke(listOf("check", "-"), runtime(profile))
    internal suspend fun probeChain(hops: List<String>, profile: Profile): ChainProbe {
        // Only the selected identities go to the temporary process, via stdin.
        val members = hops.map { name -> profile.nodes.single { it.name == name }.fields() }
        val payload = JSONObject().put("nodes", JSONArray(members)).put("chain", JSONArray(hops))
            .put("preset", profile.preset).put("listen", "127.0.0.1:${profile.localPort}")
        if (profile.preset == "custom") payload.put("custom", JSONObject(profile.custom))
        val result = JSONObject(invoke(listOf("probe-chain", "-"), payload.toString(), seconds = 23))
        val stage = result.getInt("stage")
        require(stage in 1..hops.size)
        return ChainProbe(result.getString("status"), stage, result.getLong("setup_ms"))
    }

    suspend fun probe(node: Node, profile: Profile): ProbeTiming {
        val payload = JSONObject().put("node", node.fields()).put("preset", profile.preset)
        if (profile.preset == "custom") payload.put("custom", JSONObject(profile.custom))
        val args = listOf("probe", "-", "--cloudflare", "--with-settings")
        val result = JSONObject(invoke(args, payload.toString(), seconds = 20))
        return ProbeTiming(result.getLong("rtt_ms"), result.getLong("setup_ms"),
            result.getInt("samples"), result.getLong("min_ms"), result.getLong("max_ms"))
    }

    suspend fun route(profile: Profile, host: String, port: Int, network: String): JSONObject =
        withContext(Dispatchers.IO) {
            require(host.length in 1..253 && !host.startsWith('-') && port in 1..65535)
            val args = mutableListOf("route", "-", host, "$port", network)
            if (profile.root || profile.vpn) {
                args += listOf("--inbound", if (profile.root) "tproxy" else "vpn")
            }
            JSONObject(invoke(args, runtime(profile)))
        }

    suspend fun dns(profile: Profile, host: String): JSONObject = withContext(Dispatchers.IO) {
        require(host.length in 1..253 && !host.startsWith('-'))
        JSONObject(invoke(listOf("dns", "-", host), runtime(profile), seconds = 15))
    }

    suspend fun control(cmd: String): JSONObject {
        require(cmd == "status" || cmd == "summary" || cmd == "stop" || cmd == "network")
        return request(cmd, null)
    }
    suspend fun replace(profile: Profile): Boolean = withContext(Dispatchers.IO) {
        require(profile.root && dir == ctx.noBackupFilesDir)
        request("apply", runtime(profile).toByteArray()).optBoolean("ok")
    }
    private suspend fun request(cmd: String, body: ByteArray?): JSONObject = withContext(Dispatchers.IO) {
        LocalSocket().use { socket ->
            socket.connect(LocalSocketAddress(control.absolutePath, LocalSocketAddress.Namespace.FILESYSTEM))
            check(socket.peerCredentials.uid == uid)
            socket.soTimeout = 3000
            socket.outputStream.write((cmd + "\n").toByteArray())
            if (body != null) {
                require(body.size in 1..MAX_CONFIG)
                java.io.DataOutputStream(socket.outputStream).apply {
                    writeInt(body.size)
                    write(body)
                    flush()
                }
            }
            JSONObject(socket.inputStream.controlLine())
        }
    }
    suspend fun enroll(uri: String): Node {
        invitationAddress(uri)
        return Node(invoke(listOf("enroll", "-"), uri, seconds = 30))
    }
    suspend fun recover() = invoke(listOf("recover", uid.toString()), privileged = true, seconds = 35)
}

class ProxyService : VpnService() {
    companion object {
        // At the 1 s / 2 s summary sampling intervals, six misses tolerate
        // roughly 6-12 s of transient CPU overload before intervening.
        internal const val ROOT_HEARTBEAT_MAX_MISS = 6
    }

    private val scope = CoroutineScope(SupervisorJob() + Dispatchers.IO)
    private val cm by lazy { getSystemService(ConnectivityManager::class.java) }
    private val lock = Mutex()
    @Volatile private var session: Job? = null
    @Volatile private var lastRequest = 0
    @Volatile private var sessionRequest = 0
    @Volatile private var recoveryRequired = false
    private var zh = false

    @Volatile private var vpnActive = false

    override fun onRevoke() {
        if (vpnActive) {
            Engine.log("vpn_permission", true)
            session?.cancel()
            stopSelf()
        }
    }

    override fun onCreate() {
        super.onCreate()
        getSystemService(NotificationManager::class.java)
            .createNotificationChannel(NotificationChannel("session", "Lyris", NotificationManager.IMPORTANCE_LOW))
    }

    private fun notification(message: String): Notification {
        val flags = PendingIntent.FLAG_IMMUTABLE or PendingIntent.FLAG_UPDATE_CURRENT
        val launch = PendingIntent.getActivity(this, 0, Intent(this, MainActivity::class.java), flags)
        val stop = PendingIntent.getService(this, 1, Intent(this, ProxyService::class.java).setAction("stop"), flags)
        return NotificationCompat.Builder(this, "session").setSmallIcon(R.drawable.mark)
            .setContentTitle("Lyris").setContentText(message)
            .setOngoing(true).setOnlyAlertOnce(true).setContentIntent(launch)
            .setVisibility(NotificationCompat.VISIBILITY_PRIVATE)
            .addAction(0, if (zh) "停止" else "Stop", stop).build()
    }

    private fun publish(phase: Phase, error: String = "", first: Reading = Reading(), detached: Boolean = false) {
        Engine.state.value = EngineState(phase, first, error, detached)
        Engine.log(error.ifEmpty { phase.name }, error.isNotEmpty())
        runCatching { TileService.requestListeningState(this, ComponentName(this, LyrisTile::class.java)) }
    }

    override fun onStartCommand(intent: Intent?, flags: Int, startId: Int): Int {
        val action = intent?.action ?: "stop"
        if (action == "attach" && session?.isActive == true) {
            sessionRequest = startId
            return START_NOT_STICKY
        }
        if (action == "start" && session?.isActive == true) {
            sessionRequest = startId
            if (Engine.state.value.running) {
                lastRequest = startId
                return START_NOT_STICKY
            }
        }
        lastRequest = startId
        val note = notification("Lyris · …")
        if (Build.VERSION.SDK_INT >= 34) startForeground(70, note, ServiceInfo.FOREGROUND_SERVICE_TYPE_SPECIAL_USE)
        else startForeground(70, note)
        scope.launch {
            lock.withLock {
                if (startId != lastRequest) return@withLock
                if (Engine.state.value.problem == "recover") {
                    stopSelfResult(startId)
                    return@withLock
                }
                if (action == "stop" || action == "restart") {
                    val detached = Engine.state.value.detached
                    publish(Phase.STOPPING)
                    session?.cancelAndJoin()
                    session = null
                    if (detached && !DetachedRoot.stop(this@ProxyService)) recoveryRequired = true
                    if (startId != lastRequest) return@withLock
                    if (recoveryRequired) {
                        publish(Phase.ERROR, "recover")
                        stopSelfResult(startId)
                        return@withLock
                    }
                }
                if (action == "stop") {
                    publish(Phase.OFF)
                    stopSelfResult(startId)
                } else if (session?.isActive != true) {
                    session?.join()
                    if (startId != lastRequest) return@withLock
                    sessionRequest = startId
                    if (action == "attach" && !needsRootAttach(Engine.state.value, Engine.rootServiceActive)) {
                        stopSelfResult(startId)
                        return@withLock
                    }
                    session = scope.launch { runSession(action == "attach") }
                }
            }
        }
        return START_NOT_STICKY
    }

    // Local and Android VPN sessions own a child, its sockets and callbacks.
    // A late callback can only address the old session, never the next one.
    private suspend fun runSession(attachOnly: Boolean) {
        if (!attachOnly) publish(Phase.STARTING)
        var problem = "vault"
        var failure = false
        var files: SessionFiles? = null
        var native: Native? = null
        var core: java.lang.Process? = null
        var tunnel: ParcelFileDescriptor? = null
        var monitor: SessionNetworks? = null
        val watchers = mutableListOf<Job>()
        try {
            val profile = Vault.load(this)
            zh = profile.isChinese()
            problem = "config"
            require(!profile.reviewRequired)
            require(profile.nodes.isNotEmpty())
            if (attachOnly && !profile.root) throw RecoveryNeeded()
            if (profile.root) {
                problem = "guard"
                val first = if (attachOnly) DetachedRoot.attach(this) else DetachedRoot.start(this, profile)
                publish(Phase.RUNNING, first = first, detached = true)
                // Keep the Foreground Service alive while Root mode is active.
                // Because `lyris client` runs as our app UID, stopping the FGS
                // lets Android 14-17 BpfNetMaps / App Freezer block our sockets
                // as soon as the user switches to a browser or another app.
                val rootNative = Native(this)
                val rootStatus = StatusReader(rootNative::control)
                val networks = SessionNetworks(cm, scope, true,
                    reset = { check(rootNative.control("network").optBoolean("ok")) },
                    alert = { Engine.resumed.trySend(Unit) })
                monitor = networks
                val watcher = object : android.os.FileObserver(
                    rootNative.control.parentFile!!,
                    android.os.FileObserver.DELETE or android.os.FileObserver.MOVED_FROM,
                ) {
                    override fun onEvent(event: Int, path: String?) {
                        if (path == rootNative.control.name) {
                            Engine.resumed.trySend(Unit)
                        }
                    }
                }
                try {
                    Engine.rootServiceActive = true
                    networks.register()
                    watcher.startWatching()
                    getSystemService(NotificationManager::class.java)
                        .notify(70, notification(profile.rootLabel))
                    var miss = 0
                    problem = "exit"
                    while (currentCoroutineContext().isActive && Engine.state.value.detached) {
                        val interval = Engine.sampling.current.delayMs(profile.preset == "power")
                        if (interval == null) Engine.resumed.receive()
                        else withTimeoutOrNull(interval) { Engine.resumed.receive() }
                        if (networks.conflict) {
                            problem = "vpn"
                            DetachedRoot.stop(this)
                            error("VPN conflict")
                        }
                        if (!rootNative.control.exists()) {
                            if (cleanupLostRoot(rootNative)) {
                                problem = "exit"
                                error("root control lost; daemon cleaned")
                            }
                            problem = "recover"
                            recoveryRequired = true
                            error("root control vanished")
                        }
                        val mode = Engine.sampling.current
                        if (mode == Sampling.PAUSED) continue
                        val stats = rootStatus.reading(Engine.state.value.stats, mode)
                            ?.takeIf { it.transparent }
                        if (stats == null) {
                            if (++miss >= ROOT_HEARTBEAT_MAX_MISS) {
                                if (cleanupLostRoot(rootNative)) {
                                    problem = "exit"
                                    error("root heartbeat lost; daemon cleaned")
                                }
                                problem = "recover"
                                recoveryRequired = true
                                error("root heartbeat lost")
                            }
                        } else {
                            miss = 0
                            if (Engine.sampling.current == mode) {
                                Engine.state.update {
                                    if (it.running && it.detached) it.copy(stats = stats) else it
                                }
                            }
                        }
                    }
                } finally {
                    Engine.rootServiceActive = false
                    watcher.stopWatching()
                }
                return
            }
            if (profile.vpn) {
                problem = "vpn_permission"
                check(VpnService.prepare(this) == null)
                vpnActive = true
            }
            problem = "core"
            files = SessionFiles(noBackupFilesDir)
            val child = Native(this, files.dir)
            native = child
            val status = StatusReader(child::control)
            val networks = SessionNetworks(cm, scope, profile.root,
                reset = { check(child.control("network").optBoolean("ok")) },
                alert = { Engine.resumed.trySend(Unit) })
            monitor = networks
            currentCoroutineContext().ensureActive()
            core = child.client(profile)
            if (profile.vpn) {
                problem = "vpn_tunnel"
                tunnel = attachTunnel(files.dir)
            }
            val first = withTimeoutOrNull(12_000L) {
                var stats: Reading? = null
                var pause = 100L
                while (stats == null) {
                    check(core.isAlive)
                    if (child.control.exists()) {
                        stats = status.reading(Reading(), Sampling.SUMMARY)
                    }
                    if (stats == null) {
                        delay(pause)
                        pause = (pause * 3 / 2).coerceAtMost(500L)
                    }
                }
                stats
            } ?: error("startup")
            networks.register()
            publish(Phase.RUNNING, first = first)
            val label = if (profile.vpn) "VPN · Lyris" else "SOCKS5 + HTTP · 127.0.0.1:${profile.localPort}"
            getSystemService(NotificationManager::class.java).notify(70, notification(label))
            // Child exit and VPN conflicts wake the supervisor even without a
            // visible UI. Suspending in receive() has no periodic wakeup.
            watchers += scope.launch {
                runInterruptible { core.waitFor() }
                Engine.resumed.trySend(Unit)
            }
            var miss = 0
            problem = "exit"
            while (currentCoroutineContext().isActive) {
                val interval = Engine.sampling.current.delayMs(profile.preset == "power")
                if (interval == null) Engine.resumed.receive()
                else withTimeoutOrNull(interval) { Engine.resumed.receive() }
                if (networks.conflict) {
                    problem = "vpn"
                    error("VPN conflict")
                }
                check(core.isAlive)
                val mode = Engine.sampling.current
                if (mode == Sampling.PAUSED) continue
                val stats = status.reading(Engine.state.value.stats, mode)
                if (stats == null) {
                    check(++miss < 3)
                } else {
                    miss = 0
                    // A screen may have been hidden while a large response was in flight.
                    if (Engine.sampling.current == mode) {
                        Engine.state.update { if (it.running) it.copy(stats = stats) else it }
                    }
                }
            }
        } catch (e: RootStartFailure) {
            problem = e.code
            failure = true
        } catch (_: RecoveryNeeded) {
            recoveryRequired = true
            failure = true
        } catch (_: TimeoutCancellationException) {
            failure = true
        } catch (e: CancellationException) {
            throw e
        } catch (_: Exception) {
            failure = true
        } finally {
            withContext(NonCancellable) {
                monitor?.close()
                watchers.forEach { it.cancel() }
                val clean = if (native == null && core == null) true
                    else runCatching { cleanup(native, core) }.getOrDefault(false)
                runCatching { tunnel?.close() }
                vpnActive = false
                if (core?.isAlive != true) runCatching { files?.removeAfterExit() }
                if (failure || !clean) {
                    publish(Phase.ERROR, if (recoveryRequired) "recover" else problem)
                    stopSelfResult(sessionRequest)
                }
            }
        }
    }

    private suspend fun StatusReader.reading(last: Reading, mode: Sampling): Reading? = try {
        last.next(fetch(mode), SystemClock.elapsedRealtime())
    } catch (e: CancellationException) {
        throw e
    } catch (_: Exception) {
        null
    }

    private suspend fun cleanupLostRoot(native: Native): Boolean = withContext(NonCancellable) {
        val stopped = runCatching { DetachedRoot.stop(this@ProxyService) }.getOrDefault(false)
        stopped && !native.control.exists() && !native.guard.exists()
    }

    private suspend fun cleanup(
        native: Native?, core: java.lang.Process?,
    ): Boolean {
        if (core != null && core.isAlive) {
            runCatching { native?.control("stop") }
            if (!core.waitFor(2, TimeUnit.SECONDS)) core.destroy()
            if (!core.waitFor(2, TimeUnit.SECONDS)) {
                core.destroyForcibly()
                core.waitFor(2, TimeUnit.SECONDS)
            }
        }
        return core?.isAlive != true
    }

    override fun onDestroy() {
        scope.cancel()
        Engine.state.update { if (it.phase == Phase.ERROR || it.detached) it else EngineState() }
        super.onDestroy()
    }
}

class LyrisTile : TileService() {
    private val ui = CoroutineScope(SupervisorJob() + Dispatchers.Main.immediate)
    private var listening: Job? = null

    override fun onStartListening() {
        super.onStartListening()
        listening?.cancel()
        listening = ui.launch {
            DetachedRoot.discover(this@LyrisTile)
            refresh()
        }
    }
    private fun refresh() {
        qsTile?.apply {
            state = if (Engine.state.value.running) Tile.STATE_ACTIVE else Tile.STATE_INACTIVE
            updateTile()
        }
    }
    override fun onStopListening() {
        listening?.cancel()
        super.onStopListening()
    }
    override fun onDestroy() {
        ui.cancel()
        super.onDestroy()
    }
    override fun onClick() {
        super.onClick()
        if (isLocked) unlockAndRun { toggle() } else toggle()
    }
    private fun toggle() {
        ui.launch {
            DetachedRoot.discover(this@LyrisTile)
            if (!Engine.state.value.busy) Engine.action(this@LyrisTile, if (Engine.state.value.running) "stop" else "start")
        }
    }
}

class BootReceiver : BroadcastReceiver() {
    override fun onReceive(context: Context, intent: Intent) {
        if (intent.action != Intent.ACTION_BOOT_COMPLETED) return
        val pending = goAsync()
        CoroutineScope(Dispatchers.IO).launch {
            try {
                if (runCatching { Vault.load(context).startOnBoot }.getOrDefault(false)) Engine.action(context, "start")
            } finally {
                pending.finish()
            }
        }
    }
}
