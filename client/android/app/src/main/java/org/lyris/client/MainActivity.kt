package org.lyris.client

import android.app.Application
import android.content.Intent
import android.graphics.Bitmap
import android.graphics.ImageDecoder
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
                SideEffect {
                    val bars = if (dark) SystemBarStyle.dark(0) else SystemBarStyle.light(0, 0)
                    enableEdgeToEdge(bars, bars)
                }
                if (value == null) Loading(locked)
                else Client(options, model, state, saving)
            }
        }
    }

    override fun onStart() {
        super.onStart()
        Engine.visible = true
    }

    override fun onStop() {
        Engine.visible = false
        super.onStop()
    }
}

fun Profile.isChinese() = language == "zh" || (language == "system" && Locale.getDefault().language == "zh")

class AppModel(app: Application) : AndroidViewModel(app) {
    val config = MutableStateFlow<Profile?>(null)
    val locked = MutableStateFlow(false)
    val busy = MutableStateFlow(false)
    private val notices = Channel<String>(Channel.BUFFERED)
    val messages = notices.receiveAsFlow()
    val ctx get() = getApplication<Application>()
    val native = Native(app)
    val probes = MutableStateFlow<Map<String, Long>>(emptyMap())

    init {
        viewModelScope.launch {
            runCatching { withContext(Dispatchers.IO) { Vault.load(ctx) } }
                .onSuccess { config.value = it }
                .onFailure { locked.value = true }
        }
    }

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
        if (network) check(!Engine.state.value.busy)
        withContext(Dispatchers.IO) {
            if (network) {
                val check = when {
                    profile.nodes.isEmpty() && profile.mode != "direct" -> profile.copy(mode = "direct")
                    else -> profile
                }
                native.checkConfig(check)
            }
            Vault.save(ctx, profile)
        }
        config.value = profile
        if (network && Engine.state.value.running) {
            Engine.action(ctx, if (profile.mode != "direct" && profile.nodes.isEmpty()) "stop" else "restart")
        }
    }

    fun save(network: Boolean = true, update: (Profile) -> Profile) {
        perform("配置无效或无法安全保存", "Invalid configuration or secure storage error") {
            val profile = update(checkNotNull(config.value))
            commit(profile, network)
            message("已保存", "Saved")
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

    fun importNodes(text: String, group: String, subscription: Boolean, success: () -> Unit) =
        perform("导入失败，检查格式、节点重名或邀请有效期", "Check format, duplicate names and invitation expiry") {
            val data = text.trim()
            val nodes = withContext(Dispatchers.IO) {
                when {
                    subscription -> fetchNodes(data)
                    data.startsWith(INVITE_URI) -> listOf(native.enroll(data))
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
        commit(p, true)
        message("已恢复，Root 和开机启动已关闭", "Restored with root and auto-start off")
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

fun packages(app: Application): List<Pair<String, String>> {
    val pm = app.packageManager
    return pm.queryIntentActivities(Intent(Intent.ACTION_MAIN).addCategory(Intent.CATEGORY_LAUNCHER), 0)
        .map { it.activityInfo.packageName to it.loadLabel(pm).toString() }
        .filterNot { it.first == app.packageName }.distinctBy { it.first }.sortedBy { it.second.lowercase() }
}
