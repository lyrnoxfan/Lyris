package org.lyris.client

import android.app.Application
import android.graphics.Bitmap
import android.graphics.ImageDecoder
import android.net.ConnectivityManager
import android.net.Network
import android.net.LinkProperties
import android.net.Uri
import android.os.Bundle
import android.view.WindowManager
import androidx.activity.ComponentActivity
import androidx.activity.SystemBarStyle
import androidx.activity.compose.setContent
import androidx.activity.enableEdgeToEdge
import androidx.activity.viewModels
import androidx.compose.runtime.*
import androidx.lifecycle.AndroidViewModel
import androidx.lifecycle.viewModelScope
import androidx.lifecycle.compose.collectAsStateWithLifecycle
import com.google.zxing.BarcodeFormat
import com.google.zxing.BinaryBitmap
import com.google.zxing.DecodeHintType
import com.google.zxing.RGBLuminanceSource
import com.google.zxing.common.HybridBinarizer
import com.google.zxing.qrcode.QRCodeReader
import com.google.zxing.qrcode.QRCodeWriter
import kotlinx.coroutines.*
import kotlinx.coroutines.channels.Channel
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.receiveAsFlow
import java.nio.ByteBuffer
import java.util.Locale

class MainActivity : ComponentActivity() {
    private val model by viewModels<AppModel>()
    override fun onCreate(savedInstanceState: Bundle?) {
        super.onCreate(savedInstanceState)
        enableEdgeToEdge()
        window.addFlags(WindowManager.LayoutParams.FLAG_SECURE)
        setContent {
            val value by model.config.collectAsStateWithLifecycle()
            val locked by model.locked.collectAsStateWithLifecycle()
            val state by Engine.state.collectAsStateWithLifecycle()
            val saving by model.busy.collectAsStateWithLifecycle()
            val options = value ?: Profile()
            LyrisTheme(options) { dark ->
                LaunchedEffect(dark) {
                    val bars = if (dark) SystemBarStyle.dark(0) else SystemBarStyle.light(0, 0)
                    enableEdgeToEdge(bars, bars)
                }
                if (value == null) Loading(locked)
                else Client(options, model, state, saving)
            }
        }
    }


}

fun Profile.isChinese() = language == "zh" || (language == "system" && Locale.getDefault().language == "zh")

internal fun <T : Any> retainProbes(
    previous: List<Node>, updated: List<Node>, probes: Map<String, T>,
): Map<String, T> {
    if (probes.isEmpty()) return emptyMap()
    val byName = previous.associateBy { it.name }
    return buildMap {
        for (node in updated) {
            val old = byName[node.name] ?: continue
            val value = probes[node.name] ?: continue
            if (old.sameConfig(node)) {
                put(node.name, value)
            }
        }
    }
}

class AppModel(app: Application) : AndroidViewModel(app) {
    val config = MutableStateFlow<Profile?>(null)
    val locked = MutableStateFlow(false)
    val busy = MutableStateFlow(false)
    private val notices = Channel<String>(Channel.CONFLATED)
    val messages = notices.receiveAsFlow()
    val ctx get() = getApplication<Application>()
    val native = Native(app)
    val probes = MutableStateFlow<Map<String, ProbeTiming>>(emptyMap())

    private val connectivity = app.getSystemService(ConnectivityManager::class.java)
    private val probePath = connectivity?.activeNetwork.let { network ->
        Handoff(network?.networkHandle, network?.let { connectivity?.getLinkProperties(it)?.signature() })
    }
    var probeGeneration = 0L
        private set

    private val probeCallback = object : ConnectivityManager.NetworkCallback() {
        override fun onAvailable(network: Network) {
            if (probePath.available(network.networkHandle)) invalidateProbes()
        }
        override fun onLost(network: Network) {
            if (probePath.lost(network.networkHandle)) invalidateProbes()
        }
        override fun onLinkPropertiesChanged(network: Network, link: LinkProperties) {
            if (probePath.properties(network.networkHandle, link.signature())) invalidateProbes()
        }
    }

    private fun invalidateProbes() {
        probeGeneration++
        probes.value = emptyMap()
    }

    override fun onCleared() {
        runCatching { connectivity?.unregisterNetworkCallback(probeCallback) }
        super.onCleared()
    }

    init {
        // Serialize invalidation with the Compose probe workers.
        runCatching {
            connectivity?.registerDefaultNetworkCallback(probeCallback, android.os.Handler(app.mainLooper))
        }
        viewModelScope.launch {
            runCatching { withContext(Dispatchers.IO) { Vault.load(ctx) } }
                .onSuccess { config.value = it }
                .onFailure { locked.value = true }
        }
    }

    internal fun observeRoot(mode: Sampling, power: Boolean) =
        viewModelScope.launch { DetachedRoot.observe(ctx, mode, power) }

    fun message(zh: String, en: String) {
        notices.trySend(if (config.value?.isChinese() == true) zh else en)
    }

    fun perform(
        errZh: String = "操作失败，检查输入与权限",
        errEn: String = "Check the input and permissions",
        action: suspend () -> Unit,
    ) {
        if (!busy.compareAndSet(false, true)) return
        viewModelScope.launch {
            try {
                action()
            } catch (e: CancellationException) {
                throw e
            } catch (_: Exception) {
                message(errZh, errEn)
            } finally {
                busy.value = false
            }
        }
    }

    private suspend fun commit(profile: Profile, network: Boolean) {
        val previous = checkNotNull(config.value)
        if (previous == profile) return
        if (network) check(!Engine.state.value.busy)
        val restart = withContext(Dispatchers.IO) {
            if (network) {
                val check = when {
                    profile.nodes.isEmpty() && profile.mode != "direct" -> profile.copy(mode = "direct")
                    else -> profile
                }
                native.checkConfig(check)
            }
            val changed = network && previous.needsRestart(profile)
            Vault.save(ctx, profile)
            changed
        }
        val previousNodes = previous.nodes
        if (previous.preset != profile.preset || previous.custom != profile.custom) {
            invalidateProbes()
        } else if (previousNodes != profile.nodes) {
            probes.value = retainProbes(previousNodes, profile.nodes, probes.value)
        }
        config.value = profile
        if (restart && Engine.state.value.running) {
            val stop = profile.mode != "direct" && profile.nodes.isEmpty()
            if (!stop && previous.canApplyToRoot(profile) && DetachedRoot.replace(ctx, profile)) return
            if (Engine.state.value.running) Engine.action(ctx, if (stop) "stop" else "restart")
        }
    }

    fun save(network: Boolean = true, completed: (() -> Unit)? = null, update: (Profile) -> Profile) {
        perform("配置无效或无法安全保存", "Invalid configuration or secure storage error") {
            val profile = update(checkNotNull(config.value))
            commit(profile, network)
            completed?.invoke()
        }
    }

    fun read(
        uri: Uri, image: Boolean = false, result: (String) -> Unit,
    ) = perform("无法读取文件或二维码", "Cannot read the file or QR code") {
        val raw = withContext(Dispatchers.IO) {
            require(uri.scheme == "content")
            val bytes = requireNotNull(ctx.contentResolver.openInputStream(uri)).use {
                it.bounded(if (image) 12_000_000 else MAX_CONFIG)
            }
            if (image) decodeQr(bytes) else bytes.decodeToString(throwOnInvalidSequence = true)
        }
        result(raw)
    }

    fun paste(): String? {
        val clip = ctx.getSystemService(android.content.ClipboardManager::class.java).primaryClip
        val text = clip?.takeIf { it.itemCount > 0 }?.getItemAt(0)?.text?.toString()?.trim()
        if (text.isNullOrBlank() || text.length > MAX_CONFIG) {
            message("剪贴板为空或内容过长", "Clipboard empty or too large")
            return null
        }
        return text
    }

    fun importNodes(text: String, group: String, subscription: Boolean, success: () -> Unit) =
        perform("导入失败，检查格式、节点重名或邀请有效期", "Check format, duplicate names and invitation expiry") {
            val data = text.trim()
            val nodes = withContext(Dispatchers.IO) {
                when {
                    subscription -> fetchNodes(data)
                    isInvitation(data) -> listOf(native.enroll(data))
                    else -> parseNodes(data)
                }.map { Node(it.fields().toString(), group.trim()) }
            }
            val p = checkNotNull(config.value)
            commit(p.merged(nodes).copy(subscription = if (subscription) data else p.subscription), true)
            success()
            message("已导入 ${nodes.size} 个节点", "Imported ${nodes.size} nodes")
        }

    fun backup(uri: Uri, password: String) = perform {
        val profile = checkNotNull(config.value)
        withContext(Dispatchers.IO) {
            require(uri.scheme == "content")
            val data = Vault.backup(profile, password)
            requireNotNull(ctx.contentResolver.openOutputStream(uri, "wt")).use { it.write(data) }
        }
        message("已导出加密备份", "Encrypted backup exported")
    }

    fun restore(uri: Uri, password: String) = perform("密码不正确或备份已损坏", "Wrong password or damaged backup") {
        val p = withContext(Dispatchers.IO) {
            require(uri.scheme == "content")
            val data = requireNotNull(ctx.contentResolver.openInputStream(uri)).use { it.bounded(MAX_CONFIG + 48) }
            Vault.restore(data, password)
        }
        if (p.reviewRequired && Engine.state.value.running) {
            message("请先停止当前连接", "Stop the current connection first")
            return@perform
        }
        commit(p, !p.reviewRequired)
        message("已恢复，Root、VPN 和开机启动已关闭", "Restored with root, VPN and auto-start off")
    }

    fun recover() = perform("恢复失败，请检查 Root 权限与系统规则", "Check root access and system rules") {
        check(!Engine.state.value.running && !Engine.state.value.busy)
        native.recover()
        Engine.log("recovered")
        Engine.state.value = EngineState()
        message("已执行网络恢复", "Network recovery completed")
    }
}

fun decodeQr(bytes: ByteArray): String {
    val bitmap = ImageDecoder.decodeBitmap(ImageDecoder.createSource(ByteBuffer.wrap(bytes))) { d, info, _ ->
        val max = maxOf(info.size.width, info.size.height)
        require(max <= 16_384 && info.size.width.toLong() * info.size.height <= 64_000_000)
        d.setTargetSampleSize(((max + 2047) / 2048).coerceAtLeast(1))
        d.allocator = ImageDecoder.ALLOCATOR_SOFTWARE
    }
    val w = bitmap.width
    val h = bitmap.height
    val pixels = IntArray(w * h)
    bitmap.getPixels(pixels, 0, w, 0, 0, w, h)
    bitmap.recycle()
    val source = BinaryBitmap(HybridBinarizer(RGBLuminanceSource(w, h, pixels)))
    return QRCodeReader().decode(source, mapOf(DecodeHintType.TRY_HARDER to true)).text
}

fun qr(text: String): Bitmap {
    val size = 900
    val m = QRCodeWriter().encode(text, BarcodeFormat.QR_CODE, size, size)
    val pixels = IntArray(size * size) { if (m[it % size, it / size]) 0xff102523.toInt() else -1 }
    return Bitmap.createBitmap(pixels, size, size, Bitmap.Config.ARGB_8888)
}
