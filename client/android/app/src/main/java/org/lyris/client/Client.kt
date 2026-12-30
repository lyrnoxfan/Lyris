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
val uploadColor: Color @Composable get() = if (colors.background.luminance() > .5f) Color(0xff995120)
    else Color(0xffefbe7d)

private fun duration(s: Long) =
    String.format(Locale.ROOT, "%02d:%02d:%02d", s / 3600, (s / 60) % 60, s % 60)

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
            Page.STATUS, Page.CONNECTIONS -> t("状态", "Status") to Ink.activity
            Page.SETTINGS -> t("设置", "Settings") to Ink.settings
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
        val observer = model.observeRoot(mode, p.preset == "power")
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
        else if (p.mode != "direct" && p.nodes.isEmpty()) sheet = "import"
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
                            Page.NODES -> Nodes(p, model, state, saving, ::toggle, { page = Page.STATUS },
                                { sheet = it }, { draft = it })
                            Page.ROUTING -> Routes(p, model) { sheet = it }
                            Page.STATUS -> StatusPage(p, state, saving, ::toggle, { page = it }, { sheet = it })
                            Page.CONNECTIONS -> Connections(state) { page = Page.STATUS }
                            Page.SETTINGS -> Settings(p, model, state) { sheet = it }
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
        "notices" -> RuleNotices(dismiss)
        "dns" -> DnsPanel(p, model, dismiss)
        "rule" -> RulePanel(p, model, dismiss)
        "route" -> TracePanel(p, model, dismiss)
        "diagnostics" -> Diagnostics(p, model, state, dismiss)
        "logs" -> Logs(model, dismiss)
        "restore", "backup" -> BackupPanel(model, sheet == "restore", dismiss)
        "preset", "appearance", "limits", "rules", "upstreams" -> Editor(sheet, p, model, dismiss)
        "driver", "sharing" -> RootOptions(sheet, p, model, state, dismiss)
        "root" -> Panel("Root · ${p.rootDriver}", dismiss, t("启用", "Enable"), {
            model.save(completed = dismiss) { it.copy(root = true, vpn = false) }
        }) {
            Hint(t("启动时会请求 KernelSU 权限。守护进程独立接管 IPv4、IPv6 的 TCP、UDP 和 DNS。退出应用后仍会运行，请回到首页或使用磁贴停止。",
                "KernelSU grants the daemon access to intercept TCP, UDP and DNS over IPv4 and IPv6. It continues after the app closes. Stop from Home or the tile."))
            Hint(t("透明模式关闭本机 SOCKS5、HTTP 和 DNS 入口。",
                "Transparent mode disables local SOCKS5, HTTP and DNS listeners."))
            Hint(t("请先关闭其他 VPN。若授权失效或网络异常，在设置中使用紧急恢复。", "Disconnect other VPNs first. Use emergency recovery in Settings if access is lost or networking fails."))
        }
        "recover" -> Panel(t("紧急恢复", "Emergency recovery"), dismiss, t("恢复", "Recover"), {
            model.recover()
            dismiss()
        }, enabled = !state.running && !state.busy && !saving) {
            Hint(t("仅在服务停止后使用。将请求 Root 权限，撤销属于本应用的接管规则。", "Use only when stopped. Requests root to remove this app's interception rules."))
        }
    }
}

@Composable private fun StatusPage(
    p: Profile, state: EngineState, saving: Boolean, toggle: () -> Unit,
    go: (Page) -> Unit, show: (String) -> Unit,
) {
    val stats = state.stats
    val running = state.running
    val current = p.nodes.firstOrNull()
    val empty = current == null && p.mode != "direct"
    val action = when {
        state.problem == "recover" -> t("恢复", "Recover")
        state.phase == Phase.STARTING -> t("取消", "Cancel")
        state.phase == Phase.STOPPING -> t("停止中", "Stopping")
        running -> t("停止", "Stop")
        empty -> t("导入节点", "Add node")
        else -> t("启动", "Start")
    }
    val heroTint = androidx.compose.ui.graphics.Brush.linearGradient(
        listOf(
            colors.surfaceContainerLow,
            androidx.compose.ui.graphics.lerp(
                colors.surfaceContainerLow,
                if (state.problem.isNotBlank()) colors.error else colors.primary,
                if (running) (if (isDarkSurface) 0.18f else 0.085f) else (if (isDarkSurface) 0.08f else 0.035f),
            ),
        ),
    )
    Column(Modifier.fillMaxSize().verticalScroll(rememberScrollState()).padding(bottom = 22.dp)) {
        Row(Modifier.fillMaxWidth().padding(top = 14.dp, bottom = 14.dp), verticalAlignment = Alignment.CenterVertically) {
            Box(
                Modifier.size(38.dp).background(colors.primaryContainer, RoundedCornerShape(12.dp)),
                contentAlignment = Alignment.Center,
            ) {
                Icon(painterResource(R.drawable.mark), null, Modifier.size(22.dp), tint = colors.primary)
            }
            Spacer(Modifier.width(10.dp))
            Text("Lyris", fontSize = 25.sp, letterSpacing = (-0.8).sp, fontWeight = FontWeight.Bold,
                modifier = Modifier.weight(1f))
        }
        Surface(
            shape = RoundedCornerShape(28.dp),
            color = colors.surfaceContainerLow,
            border = cardBorder(running),
            modifier = Modifier.fillMaxWidth(),
        ) {
            Column(Modifier.background(heroTint).padding(20.dp)) {
                Row(verticalAlignment = Alignment.CenterVertically) {
                    val dotColor = when {
                        state.problem.isNotBlank() -> colors.error
                        running -> goodColor
                        else -> colors.outline.copy(alpha = 0.65f)
                    }
                    Row(
                        Modifier.background(colors.surfaceContainerHigh.copy(alpha = 0.72f), CircleShape)
                            .padding(start = 7.dp, end = 11.dp, top = 4.dp, bottom = 4.dp),
                        verticalAlignment = Alignment.CenterVertically,
                    ) {
                        StatusDot(dotColor, active = running || state.problem.isNotBlank(), size = 7.dp)
                        Spacer(Modifier.width(5.dp))
                        Text(if (p.root) "Root · ${p.rootDriver}" else if (p.vpn) "VPN" else t("本地代理", "Local proxy"),
                            fontSize = 12.5.sp, fontWeight = FontWeight.SemiBold, color = colors.onSurface)
                    }
                    Spacer(Modifier.weight(1f))
                    BadgePill(
                        if (running) duration(stats.uptime) else label(p.preset),
                        color = if (running) colors.primary else colors.onSurfaceVariant,
                        container = if (running) colors.primaryContainer else colors.surfaceContainerHigh,
                    )
                }
                Spacer(Modifier.height(20.dp))
                Row(Modifier.fillMaxWidth(), verticalAlignment = Alignment.CenterVertically) {
                    Column(Modifier.weight(1f)) {
                        Text(if (state.phase == Phase.OFF && empty) t("开始使用", "Get started") else label(state.phase.name),
                            fontSize = 28.sp, lineHeight = 34.sp, fontWeight = FontWeight.SemiBold, letterSpacing = (-0.5).sp)
                        Spacer(Modifier.height(5.dp))
                        Text(when {
                            empty -> t("添加你的首个节点", "Import your first node")
                            p.root -> t("独立守护进程", "Independent daemon")
                            p.vpn -> "TCP · UDP · DNS"
                            else -> "127.0.0.1:${p.localPort}"
                        }, color = colors.onSurfaceVariant, fontSize = 13.5.sp)
                    }
                    Spacer(Modifier.width(10.dp))
                    val btnColor = if (running || state.problem == "recover") colors.error else colors.primary
                    val btnContent = if (running || state.problem == "recover") colors.onError else colors.onPrimary
                    Box(
                        Modifier.size(72.dp).background(btnColor.copy(alpha = if (running) 0.16f else 0.10f), CircleShape),
                        contentAlignment = Alignment.Center,
                    ) {
                        Surface(
                            modifier = Modifier.size(60.dp).semantics { contentDescription = action }
                                .clickable(enabled = !saving && state.phase != Phase.STOPPING,
                                    role = Role.Button, onClick = toggle),
                            shape = CircleShape, color = btnColor, contentColor = btnContent,
                        ) {
                            Box(contentAlignment = Alignment.Center) {
                                if (state.busy) CircularProgressIndicator(Modifier.size(22.dp), strokeWidth = 2.2.dp, color = btnContent)
                                else Icon(when {
                                    state.problem == "recover" -> Icons.Rounded.HealthAndSafety
                                    running -> Icons.Rounded.Stop
                                    empty -> Ink.add
                                    else -> Ink.power
                                }, null, Modifier.size(26.dp))
                            }
                        }
                    }
                }
                if (state.problem.isNotBlank()) {
                    Spacer(Modifier.height(14.dp))
                    Hint(label(state.problem), true)
                }
                if (running) {
                    Spacer(Modifier.height(18.dp))
                    Row(
                        Modifier.fillMaxWidth()
                            .background(colors.surfaceContainerHigh.copy(alpha = if (isDarkSurface) 0.55f else 0.65f), RoundedCornerShape(18.dp))
                            .padding(horizontal = 14.dp, vertical = 12.dp),
                    ) {
                        Metric(t("连接数", "Active"), stats.active.toString())
                        Metric(t("往返延迟", "RTT"), if (stats.rtt > 0) "${stats.rtt} ms" else "—")
                        Metric(t("累计流量", "Total"), bytes(stats.rx + stats.tx))
                    }
                }
            }
        }
        Spacer(Modifier.height(14.dp))
        if (running) {
            SectionCard {
                Column(Modifier.padding(horizontal = 16.dp, vertical = 14.dp)) {
                    Row(Modifier.fillMaxWidth()) {
                        val last = stats.history.lastOrNull()
                        Metric(t("下载", "Download"), last?.let { bytes(it.down) + "/s" } ?: "—", colors.primary)
                        Metric(t("上传", "Upload"), last?.let { bytes(it.up) + "/s" } ?: "—", uploadColor)
                    }
                    Graph(stats.history)
                }
            }
            Spacer(Modifier.height(14.dp))
        }
        SectionCard {
            val chain = p.chain
            if (!empty && p.mode != "direct") {
                if (chain != null) {
                    Option(Ink.link, chain.name, chain.path, inCard = true) { show("chains") }
                } else {
                    Option(Ink.globe, t("首选节点", "Preferred node"), current?.name.orEmpty(),
                        inCard = true) { go(Page.NODES) }
                }
                InsetDivider()
            }
            Option(Ink.routes, t("路由方式", "Routing"), label(p.mode), inCard = true) { go(Page.ROUTING) }
        }
        Spacer(Modifier.height(14.dp))
        SectionCard {
            if (running) {
                Option(Ink.activity, t("实时连接", "Live connections"), inCard = true) { go(Page.CONNECTIONS) }
                InsetDivider()
            }
            Option(Ink.log, t("事件日志", "Session log"), inCard = true) { show("logs") }
            InsetDivider()
            Option(Icons.Rounded.MonitorHeart, t("内核与诊断", "Core and diagnostics"),
                inCard = true) { show("diagnostics") }
        }
    }
}

@Composable fun RowScope.Metric(title: String, value: String, series: Color? = null) {
    Column(Modifier.weight(1f), verticalArrangement = Arrangement.spacedBy(4.dp)) {
        Row(verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(6.dp)) {
            if (series != null) Box(Modifier.size(7.dp).background(series, CircleShape))
            Text(title, fontSize = 12.sp, color = colors.onSurfaceVariant, fontWeight = FontWeight.Medium)
        }
        Text(value, fontSize = 15.5.sp, lineHeight = 20.sp, fontWeight = FontWeight.SemiBold,
            maxLines = 2, overflow = TextOverflow.Ellipsis)
    }
}

@Composable fun Graph(points: List<Sample>) {
    val down = colors.primary
    val up = uploadColor
    val grid = colors.outlineVariant.copy(alpha = 0.75f)
    Box(Modifier.fillMaxWidth().height(104.dp).padding(vertical = 10.dp), contentAlignment = Alignment.Center) {
        Canvas(Modifier.fillMaxSize()) {
            val ticks = PathEffect.dashPathEffect(floatArrayOf(3.dp.toPx(), 4.dp.toPx()), 0f)
            (0..3).forEach {
                val y = it * size.height / 3
                drawLine(grid, Offset(0f, y), Offset(size.width, y), strokeWidth = 1.dp.toPx(),
                    pathEffect = if (it in 1..2) ticks else null)
            }
            if (points.size >= 2) {
                val maximum = (points.maxOfOrNull { maxOf(it.up, it.down) } ?: 0).coerceAtLeast(1)
                listOf(down, up).forEachIndexed { i, color ->
                    val coords = points.mapIndexed { index, sample ->
                        val x = size.width * (60 - points.size + index) / 59f
                        val y = size.height * (1f - (if (i == 0) sample.down else sample.up).toFloat() / maximum)
                        Offset(x, y)
                    }
                    val strokePath = Path().apply {
                        moveTo(coords.first().x, coords.first().y)
                        for (idx in 1 until coords.size) {
                            val prev = coords[idx - 1]
                            val curr = coords[idx]
                            val midX = (prev.x + curr.x) / 2f
                            cubicTo(midX, prev.y, midX, curr.y, curr.x, curr.y)
                        }
                    }
                    val fillPath = Path().apply {
                        addPath(strokePath)
                        lineTo(coords.last().x, size.height)
                        lineTo(coords.first().x, size.height)
                        close()
                    }
                    drawPath(
                        fillPath,
                        brush = androidx.compose.ui.graphics.Brush.verticalGradient(
                            listOf(color.copy(alpha = 0.20f), Color.Transparent),
                            startY = 0f, endY = size.height,
                        ),
                    )
                    drawPath(strokePath, color, style = Stroke(width = 2.2.dp.toPx(), cap = StrokeCap.Round))
                }
            }
        }
        if (points.size < 2) {
            Surface(
                color = colors.surfaceContainerHigh,
                shape = CircleShape,
                border = cardBorder(),
            ) {
                Text(t("等待流量采样", "Waiting for samples"),
                    modifier = Modifier.padding(horizontal = 12.dp, vertical = 5.dp),
                    fontSize = 11.5.sp, fontWeight = FontWeight.Medium, color = colors.onSurfaceVariant)
            }
        }
    }
}
