package org.lyris.client

import android.Manifest
import android.app.Activity
import android.net.VpnService
import androidx.lifecycle.compose.LifecycleResumeEffect
import android.os.Build
import androidx.activity.compose.BackHandler
import androidx.activity.compose.rememberLauncherForActivityResult
import androidx.activity.result.contract.ActivityResultContracts
import androidx.compose.animation.AnimatedContent
import androidx.compose.animation.fadeIn
import androidx.compose.animation.fadeOut
import androidx.compose.animation.togetherWith
import androidx.compose.foundation.Canvas
import androidx.compose.foundation.background
import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.*
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.verticalScroll
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.rounded.*
import androidx.compose.material3.*
import androidx.compose.runtime.*
import androidx.compose.runtime.saveable.rememberSaveable
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.graphics.Path
import androidx.compose.ui.graphics.PathEffect
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.luminance
import androidx.compose.ui.graphics.StrokeCap
import androidx.compose.ui.graphics.drawscope.Stroke
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.res.painterResource
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import java.util.Locale
import kotlinx.coroutines.flow.collectLatest
import org.json.JSONArray

fun bytes(n: Long): String {
    val size = n.coerceAtLeast(0)
    return when {
        size < 1024 -> "$size B"
        size < 1_048_576 -> String.format(Locale.ROOT, "%.1f KiB", size / 1024.0)
        size < 1_073_741_824 -> String.format(Locale.ROOT, "%.1f MiB", size / 1_048_576.0)
        else -> String.format(Locale.ROOT, "%.2f GiB", size / 1_073_741_824.0)
    }
}

@Composable internal fun NoticeHost(snack: SnackbarHostState) {
    SnackbarHost(snack) { notice ->
        Snackbar(
            modifier = Modifier.padding(horizontal = 14.dp, vertical = 8.dp),
            shape = RoundedCornerShape(18.dp),
            containerColor = colors.surfaceContainerHigh,
            contentColor = colors.onSurface,
            dismissAction = {
                IconButton(onClick = { notice.dismiss() }) {
                    Icon(Icons.Rounded.Close, t("关闭提示", "Dismiss message"), tint = colors.onSurfaceVariant)
                }
            },
        ) { Text(notice.visuals.message) }
    }
}

@Composable fun Client(p: Profile, model: AppModel, state: EngineState, saving: Boolean) {
    val ctx = LocalContext.current
    val tabs = Page.entries.filter { it.tab == it }
    val pages = tabs.map {
        when (it) {
            Page.NODES -> t("节点", "Nodes") to Ink.nodes
            Page.ROUTING -> t("路由", "Routing") to Ink.routes
            Page.SETTINGS -> t("设置", "Settings") to Ink.settings
            else -> t("节点", "Nodes") to Ink.nodes
        }
    }
    var page by rememberSaveable { mutableStateOf(Page.NODES) }
    val activeTab = tabs.indexOf(page.tab)
    var draft by remember { mutableStateOf<List<String>?>(null) }
    var sheet by rememberSaveable { mutableStateOf("") }
    val snack = remember { SnackbarHostState() }
    val mode = if (draft == null) samplingFor(page, sheet) else Sampling.PAUSED
    LifecycleResumeEffect(mode, state.detached, p.preset) {
        val token = Any()
        Engine.observe(token, mode)
        val observer = model.observeRoot()
        onPauseOrDispose {
            observer.cancel()
            Engine.observe(token, Sampling.PAUSED)
        }
    }
    val notify = rememberLauncherForActivityResult(ActivityResultContracts.RequestPermission()) {
        Engine.action(ctx, "start")
    }
    fun startWithNotification() {
        if (Build.VERSION.SDK_INT >= 33) notify.launch(Manifest.permission.POST_NOTIFICATIONS)
        else Engine.action(ctx, "start")
    }
    val consent = rememberLauncherForActivityResult(ActivityResultContracts.StartActivityForResult()) {
        if (it.resultCode == Activity.RESULT_OK && p.vpn && VpnService.prepare(ctx) == null) startWithNotification()
        else model.message("未授予 VPN 权限", "VPN permission was not granted")
    }
    LaunchedEffect(model) {
        model.messages.collectLatest {
            snack.showSnackbar(it, withDismissAction = true, duration = SnackbarDuration.Short)
        }
    }
    BackHandler(enabled = page != Page.NODES && sheet.isBlank()) { page = page.back }
    fun toggle() {
        if (state.problem == "recover") sheet = "recover"
        else if (state.running || state.phase == Phase.STARTING) Engine.action(ctx, "stop")
        else if (p.nodes.isEmpty()) sheet = "import"
        else {
            val request = if (p.vpn) VpnService.prepare(ctx) else null
            if (request != null) consent.launch(request) else startWithNotification()
        }
    }
    if (p.reviewRequired && !state.running) {
        val activity = androidx.activity.compose.LocalActivity.current
        Panel(t("旧版配置需要确认", "Review your old profile"), { activity?.finish() }, t("仅本地模式", "Local only"), {
            model.save(false) {
                it.copy(reviewRequired = false, rules = if (hasRetiredConditions(JSONArray(it.rules))) "[]" else it.rules,
                    mode = if (hasRetiredConditions(JSONArray(it.rules))) "proxy" else it.mode)
            }
        }, enabled = !saving) {
            Hint(t("旧版配置限制了接管范围。已关闭 Root、VPN 和开机启动。继续将保留节点，清除含旧条件的规则列表，仅使用本地代理。",
                "Your old profile restricted interception. Root, VPN and auto-start are off. Continue to keep nodes in local mode and clear any rule list containing retired conditions."))
        }
        return
    }
    if (draft != null || sheet == "chains" || sheet.startsWith("chain_edit:")) {
        val item = sheet.substringAfter(':').toIntOrNull()?.let { p.chains.getOrNull(it) }
        ChainManager(p, model, saving, snack, item, draft) {
            sheet = ""
            draft = null
        }
        return
    }

    BoxWithConstraints(Modifier.fillMaxSize()) {
        val rail = maxWidth >= 720.dp
        Scaffold(
            snackbarHost = { NoticeHost(snack) },
            bottomBar = {
                if (!rail) Dock(pages, activeTab) { page = tabs[it] }
            },
        ) { insets ->
            Row(Modifier.fillMaxSize().padding(insets).consumeWindowInsets(insets)) {
                if (rail) NavigationRail(windowInsets = WindowInsets(0)) {
                    Spacer(Modifier.height(6.dp))
                    pages.forEachIndexed { i, (title, icon) ->
                        NavigationRailItem(activeTab == i, { page = tabs[i] }, icon = { Icon(icon, null) },
                            label = { Text(title) })
                    }
                }
                Box(Modifier.weight(1f).fillMaxHeight(), contentAlignment = Alignment.TopCenter) {
                    AnimatedContent(page, transitionSpec = { fadeIn() togetherWith fadeOut() },
                        label = "page", modifier = Modifier.widthIn(max = 720.dp).fillMaxSize()
                            .padding(horizontal = if (page == Page.NODES) 16.dp else 18.dp)) { current ->
                        when (current) {
                            Page.NODES -> Nodes(p, model, state, saving, ::toggle, { sheet = it }, { draft = it })
                            Page.ROUTING -> Routes(p, model) { sheet = it }
                            Page.SETTINGS -> Settings(p, model, state) { sheet = it }
                            else -> Nodes(p, model, state, saving, ::toggle, { sheet = it }, { draft = it })
                        }
                    }
                    if (saving) LinearProgressIndicator(Modifier.fillMaxWidth())
                }
            }
        }
    }
    val dismiss = { sheet = "" }
    when (sheet) {
        "import", "subscription", "paste", "file", "qr" -> ImportPanel(p, model, sheet, saving, dismiss)
        "dns" -> DnsPanel(p, model, dismiss)
        "rule" -> RulePanel(p, model, dismiss)
        "route" -> TracePanel(p, model, dismiss)
        "restore", "backup" -> BackupPanel(model, sheet == "restore", dismiss)
        "preset", "appearance", "limits", "rules" -> Editor(sheet, p, model, dismiss)
        "recover" -> Panel(t("紧急恢复", "Emergency recovery"), dismiss, t("恢复", "Recover"), {
            model.recover()
            dismiss()
        }, enabled = !state.running && !state.busy && !saving) {
            Hint(t("仅在服务停止后使用。将请求 Root 权限，撤销属于本应用的接管规则。", "Use only when stopped. Requests root to remove this app's interception rules."))
        }
    }
}
