package org.lyris.client

import android.app.Notification
import android.app.NotificationChannel
import android.app.NotificationManager
import android.app.PendingIntent
import android.app.Service
import android.content.BroadcastReceiver
import android.content.ComponentName
import android.content.Context
import android.content.Intent
import android.content.pm.ServiceInfo
import android.net.ConnectivityManager
import android.net.Network
import android.net.LocalSocket
import android.net.LocalSocketAddress
import android.net.NetworkCapabilities
import android.net.LinkProperties
import android.os.Build
import android.os.IBinder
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
import org.json.JSONObject
import java.io.File
import java.util.concurrent.TimeUnit

enum class Phase { OFF, STARTING, RUNNING, STOPPING, ERROR }
data class Link(
    val id: Long?, val target: String, val network: String, val outbound: String, val rule: Int?,
    val inbound: String?, val peer: String?, val uid: Int?, val ageMs: Long?,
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
) {
    fun next(j: JSONObject, time: Long): Reading {
        val sent = j.getLong("tx")
        val received = j.getLong("rx")
        val elapsed = (time - at).coerceAtLeast(1)
        val cpu = j.counter("cpu_ms")
        val sample = Sample((sent - tx).coerceAtLeast(0) * 1000 / elapsed,
            (received - rx).coerceAtLeast(0) * 1000 / elapsed)
        val a = j.getJSONArray("connections")
        val old = if (elapsed <= 5000) links.associateBy { it.id } else emptyMap()
        return Reading(j.getLong("uptime"), sent, received, j.getInt("active"),
            j.getLong("rtt_ms"), j.getLong("lost_packets"), j.getLong("recovered"),
            j.getBoolean("transparent"), List(a.length()) {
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
                    c.valueOrNull("peer"), c.optInt("uid", -1).takeIf { v -> v >= 0 },
                    c.counter("age_ms"), tx, rx, speed)
            }, if (at == 0L || elapsed > 5000) emptyList() else (history + sample).takeLast(60), time,
            j.optLong("rss_kib", 0), cpu, j.optString("version", ""),
            if (at != 0L && elapsed <= 5000 && cpu != null && cpuMs != null) {
                (cpu - cpuMs).coerceAtLeast(0) * 100 / elapsed
            } else null, j.counter("send_drops"), j.counter("queue_drops"))
    }
}

data class EngineState(val phase: Phase = Phase.OFF, val stats: Reading = Reading(), val problem: String = "") {
    val busy get() = phase == Phase.STARTING || phase == Phase.STOPPING
    val running get() = phase == Phase.RUNNING
}

// Only whitelisted event codes are retained. CLI stdout may contain credentials.
data class Event(val time: Long, val code: String, val error: Boolean)
object Engine {
    val state = MutableStateFlow(EngineState())
    val events = MutableStateFlow(emptyList<Event>())
    val resumed = Channel<Unit>(Channel.CONFLATED)
    @Volatile var visible = false
        set(value) {
            field = value
            if (value) resumed.trySend(Unit)
        }
    fun log(code: String, error: Boolean = false) {
        events.update { (listOf(Event(System.currentTimeMillis(), code, error)) + it).take(100) }
    }

    fun action(ctx: Context, action: String) {
        runCatching {
            ContextCompat.startForegroundService(ctx, Intent(ctx, ProxyService::class.java).setAction(action))
        }.onFailure {
            log("foreground", true)
            if (state.value.phase == Phase.OFF) state.value = EngineState(Phase.ERROR, problem = "foreground")
        }
    }
}

private fun shellWord(value: String) = "'" + value.replace("'", "'\\''") + "'"

class Native(private val ctx: Context) {
    val dir: File get() = ctx.noBackupFilesDir
    val binary get() = File(ctx.applicationInfo.nativeLibraryDir, "liblyris.so")
    val control get() = File(dir, "control.sock")
    val guard get() = File(dir, "guard.sock")
    private val uid = Process.myUid()

    private fun launch(args: List<String>, input: String?, privileged: Boolean, capture: Boolean): java.lang.Process {
        require(binary.canExecute())
        val argv = listOf(binary.absolutePath) + args
        val command = if (privileged) listOf("su", "-c", "exec " + argv.joinToString(" ", transform = ::shellWord)) else argv
        val proc = ProcessBuilder(command).directory(dir)
            .redirectError(ProcessBuilder.Redirect.to(File("/dev/null")))
            .apply { if (!capture) redirectOutput(ProcessBuilder.Redirect.to(File("/dev/null"))) }
            .start()
        try {
            proc.outputStream.use { if (input != null) it.write(input.toByteArray()) }
            return proc
        } catch (e: Exception) {
            proc.destroy()
            throw e
        }
    }

    private fun runtime(profile: Profile): String {
        val raw = profile.runtime(dir)
        if (!profile.root || !profile.rules.contains("package")) return raw
        val known = JSONObject()
        val pm = ctx.packageManager
        for ((name, _) in packages(ctx.applicationContext as android.app.Application)) {
            val appUid = runCatching { pm.getPackageUid(name, 0) }.getOrNull() ?: continue
            // Shared UIDs cannot be attributed to a unique package.
            if (pm.getPackagesForUid(appUid)?.singleOrNull() == name) known.put(appUid.toString(), name)
        }
        return JSONObject(raw).put("packages", known).toString().also { require(it.toByteArray().size <= MAX_CONFIG) }
    }

    fun client(profile: Profile) = launch(listOf("client", "-"), runtime(profile), false, false)

    fun guard(profile: Profile): java.lang.Process {
        val cm = ctx.getSystemService(ConnectivityManager::class.java)
        require(cm.allNetworks.none { cm.getNetworkCapabilities(it)?.hasTransport(NetworkCapabilities.TRANSPORT_VPN) == true })
        val ids = if (profile.appMode == "all") emptySet() else profile.packages.map {
            ctx.packageManager.getPackageUid(it, 0)
        }.toSet()
        return launch(listOf("guard", guard.absolutePath, "$uid") + profile.guardArgs(ids, uid), null, true, false)
    }

    private suspend fun invoke(
        args: List<String>, input: String? = null, privileged: Boolean = false, seconds: Long = 5,
    ): String = withContext(Dispatchers.IO) {
        val proc = launch(args, input, privileged, true)
        val output = async { proc.inputStream.use { it.bounded() } }
        try {
            check(proc.waitFor(seconds, TimeUnit.SECONDS) && proc.exitValue() == 0)
            output.await().decodeToString(throwOnInvalidSequence = true).trim()
        } finally {
            if (proc.isAlive) proc.destroyForcibly()
        }
    }

    suspend fun checkConfig(profile: Profile) = invoke(listOf("check", "-"), runtime(profile))
    suspend fun probe(node: Node): Long =
        JSONObject(invoke(listOf("probe", "-"), node.fields().toString(), seconds = 20)).getLong("rtt_ms")

    suspend fun route(profile: Profile, host: String, port: Int, network: String, app: String): JSONObject =
        withContext(Dispatchers.IO) {
            require(host.length in 1..253 && !host.startsWith('-') && port in 1..65535)
            val args = mutableListOf("route", "-", host, "$port", network)
            if (profile.root) {
                args += listOf("--inbound", "tproxy")
                if (app.isNotEmpty()) {
                    val target = ctx.packageManager.getPackageUid(app, 0)
                    args += listOf("--uid", target.toString(), "--package", app)
                }
            }
            JSONObject(invoke(args, runtime(profile)))
        }

    suspend fun dns(profile: Profile, host: String): JSONObject {
        require(host.length in 1..253 && !host.startsWith('-'))
        return JSONObject(invoke(listOf("dns", "-", host), profile.runtime(dir), seconds = 15))
    }

    suspend fun control(cmd: String): String = withContext(Dispatchers.IO) {
        require(cmd == "status" || cmd == "stop" || cmd == "network")
        LocalSocket().use { socket ->
            socket.connect(LocalSocketAddress(control.absolutePath, LocalSocketAddress.Namespace.FILESYSTEM))
            check(socket.peerCredentials.uid == uid)
            socket.soTimeout = 3000
            socket.outputStream.write((cmd + "\n").toByteArray())
            val input = socket.inputStream.buffered()
            val result = java.io.ByteArrayOutputStream()
            while (result.size() <= MAX_CONFIG) {
                val c = input.read()
                if (c == -1 || c == 10) break
                result.write(c)
            }
            require(result.size() in 1..MAX_CONFIG)
            result.toByteArray().decodeToString(throwOnInvalidSequence = true)
        }
    }
    suspend fun enroll(uri: String): Node {
        invitationAddress(uri)
        return Node(invoke(listOf("enroll", "-"), uri, seconds = 30))
    }
    suspend fun recover() = invoke(listOf("recover", uid.toString()), privileged = true, seconds = 35)
}

class ProxyService : Service() {
    private val scope = CoroutineScope(SupervisorJob() + Dispatchers.IO)
    private val native by lazy { Native(this) }
    private val cm by lazy { getSystemService(ConnectivityManager::class.java) }
    private val lock = Mutex()
    @Volatile private var core: java.lang.Process? = null
    @Volatile private var helper: java.lang.Process? = null
    private var session: Job? = null
    @Volatile private var lastRequest = 0
    @Volatile private var sessionRequest = 0
    private var registered = false
    private var zh = false
    @Volatile private var network: Network? = null
    @Volatile private var properties: LinkProperties? = null
    private var change: Job? = null

    private fun notifyNetworkChange() {
        change?.cancel()
        change = scope.launch {
            delay(300)
            if (Engine.state.value.running) {
                runCatching { native.control("network") }
                    .onSuccess { Engine.log("network") }.onFailure { Engine.log("network", true) }
            }
        }
    }

    private val callback = object : ConnectivityManager.NetworkCallback() {
        override fun onAvailable(available: Network) {
            val changed = network != available
            network = available
            if (changed) {
                properties = null
                notifyNetworkChange()
            }
        }
        override fun onLinkPropertiesChanged(current: Network, link: LinkProperties) {
            if (current != network) return
            val old = properties
            properties = link
            if (old != null && (old.mtu != link.mtu || old.linkAddresses != link.linkAddresses ||
                    old.dnsServers != link.dnsServers || old.isPrivateDnsActive != link.isPrivateDnsActive)) {
                notifyNetworkChange()
            }
        }
        override fun onCapabilitiesChanged(current: Network, caps: NetworkCapabilities) {
            if (helper != null && caps.hasTransport(NetworkCapabilities.TRANSPORT_VPN) &&
                Engine.state.value.running) {
                Engine.log("vpn", true)
                Engine.action(this@ProxyService, "stop")
            }
        }
        override fun onLost(lost: Network) {
            if (network == lost) network = null
        }
    }

    override fun onBind(intent: Intent?): IBinder? = null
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

    private fun publish(phase: Phase, error: String = "") {
        Engine.state.value = EngineState(phase, problem = error)
        Engine.log(error.ifEmpty { phase.name }, error.isNotEmpty())
        runCatching { TileService.requestListeningState(this, ComponentName(this, LyrisTile::class.java)) }
    }

    override fun onStartCommand(intent: Intent?, flags: Int, startId: Int): Int {
        val action = intent?.action ?: "stop"
        if (action == "start") {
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
                if (action == "stop" || action == "restart") {
                    publish(Phase.STOPPING)
                    session?.cancelAndJoin()
                    session = null
                    cleanup()
                }
                if (action == "stop") {
                    publish(Phase.OFF)
                    stopSelfResult(startId)
                } else if (session?.isActive != true) {
                    sessionRequest = startId
                    session = scope.launch { runSession() }
                }
            }
        }
        return START_NOT_STICKY
    }

    private suspend fun runSession() {
        publish(Phase.STARTING)
        var problem = "vault"
        var failure = false
        try {
            val profile = Vault.load(this)
            zh = profile.isChinese()
            problem = "config"
            require(profile.mode == "direct" || profile.nodes.isNotEmpty())
            problem = "core"
            core = native.client(profile)
            if (profile.root) {
                problem = "guard"
                withTimeoutOrNull(10_000) {
                    while (!native.guard.exists()) {
                        check(core?.isAlive == true)
                        delay(100)
                    }
                    true
                } ?: error("guard socket")
                helper = native.guard(profile)
            }
            val first = withTimeoutOrNull(if (profile.root) 45_000 else 12_000) {
                var stats: Reading? = null
                while (stats == null) {
                    check(core?.isAlive == true && helper?.isAlive != false)
                    if (native.control.exists()) {
                        stats = runCatching { reading(Reading()) }.getOrNull()
                            ?.takeIf { !profile.root || it.transparent }
                    }
                    if (stats == null) delay(180)
                }
                stats
            } ?: error("startup")
            network = cm.activeNetwork
            properties = network?.let { cm.getLinkProperties(it) }
            cm.registerDefaultNetworkCallback(callback)
            registered = true
            publish(Phase.RUNNING)
            Engine.state.value = EngineState(Phase.RUNNING, first)
            val label = if (profile.root) "Root · TPROXY" else "SOCKS5 + HTTP · 127.0.0.1:${profile.localPort}"
            getSystemService(NotificationManager::class.java).notify(70, notification(label))
            // Waiting for process exit blocks in the OS and needs no periodic
            // health timer while the UI is hidden.
            listOfNotNull(core, helper).forEach { process ->
                scope.launch {
                    process.waitFor()
                    Engine.resumed.trySend(Unit)
                }
            }
            var miss = 0
            problem = "exit"
            while (currentCoroutineContext().isActive) {
                if (Engine.visible) withTimeoutOrNull(1_000L) { Engine.resumed.receive() }
                else Engine.resumed.receive()
                check(core?.isAlive == true && helper?.isAlive != false)
                if (!Engine.visible) continue
                val stats = runCatching { reading(Engine.state.value.stats) }.getOrNull()
                if (stats == null) {
                    check(++miss < 3)
                } else {
                    check(!profile.root || stats.transparent)
                    miss = 0
                    Engine.state.value = EngineState(Phase.RUNNING, stats)
                }
            }
        } catch (e: CancellationException) {
            throw e
        } catch (e: Exception) {
            failure = true
        } finally {
            withContext(NonCancellable) {
                cleanup()
                if (failure) {
                    publish(Phase.ERROR, problem)
                    stopSelfResult(sessionRequest)
                }
            }
        }
    }

    private suspend fun reading(last: Reading) =
        last.next(JSONObject(native.control("status")), SystemClock.elapsedRealtime())

    private suspend fun cleanup() {
        change?.cancel()
        if (registered) {
            runCatching { cm.unregisterNetworkCallback(callback) }
            registered = false
        }
        core?.let { p ->
            if (p.isAlive) {
                runCatching { native.control("stop") }
                if (!p.waitFor(2, TimeUnit.SECONDS)) p.destroy()
                if (!p.waitFor(2, TimeUnit.SECONDS)) p.destroyForcibly()
            }
        }
        core = null
        helper?.let {
            // A guard owns live firewall state. Never SIGKILL it during rollback.
            if (!it.waitFor(10, TimeUnit.SECONDS) || it.exitValue() != 0) Engine.log("recover", true)
        }
        helper = null
    }

    override fun onDestroy() {
        scope.cancel()
        core?.destroy()
        if (Engine.state.value.phase != Phase.ERROR) Engine.state.value = EngineState()
        super.onDestroy()
    }

}

class LyrisTile : TileService() {
    override fun onStartListening() {
        super.onStartListening()
        qsTile?.apply {
            state = if (Engine.state.value.running) Tile.STATE_ACTIVE else Tile.STATE_INACTIVE
            updateTile()
        }
    }
    override fun onClick() {
        super.onClick()
        if (isLocked) unlockAndRun { toggle() } else toggle()
    }
    private fun toggle() {
        if (!Engine.state.value.busy) Engine.action(this, if (Engine.state.value.running) "stop" else "start")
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
