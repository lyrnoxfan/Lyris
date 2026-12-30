package org.lyris.client

import android.Manifest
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
import androidx.compose.material.icons.automirrored.rounded.*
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

@Composable fun Client(p: Profile, model: AppModel, state: EngineState, saving: Boolean) {
    val ctx = LocalContext.current
    val pages = listOf(
        t("首页", "Home") to Icons.Rounded.Home,
        t("节点", "Nodes") to Icons.Rounded.Public,
        t("路由", "Routing") to Icons.AutoMirrored.Rounded.AltRoute,
        t("连接", "Activity") to Icons.Rounded.GraphicEq,
        t("设置", "Settings") to Icons.Rounded.Settings,
    )
    var page by rememberSaveable { mutableIntStateOf(0) }
    var sheet by rememberSaveable { mutableStateOf("") }
    val snack = remember { SnackbarHostState() }
    val notify = rememberLauncherForActivityResult(ActivityResultContracts.RequestPermission()) {
        Engine.action(ctx, "start")
    }
    LaunchedEffect(model) {
        model.messages.collect {
            snack.currentSnackbarData?.dismiss()
            snack.showSnackbar(it)
        }
    }
    BackHandler(enabled = page != 0 && sheet.isBlank()) { page = 0 }
    fun toggle() {
        if (state.running || state.phase == Phase.STARTING) Engine.action(ctx, "stop")
        else if (p.mode != "direct" && p.nodes.isEmpty()) sheet = "import"
        else if (Build.VERSION.SDK_INT >= 33) notify.launch(Manifest.permission.POST_NOTIFICATIONS)
        else Engine.action(ctx, "start")
    }

    BoxWithConstraints(Modifier.fillMaxSize()) {
        val rail = maxWidth >= 720.dp
        Scaffold(
            snackbarHost = { SnackbarHost(snack) },
            bottomBar = {
                if (!rail) Column {
                    HorizontalDivider(color = colors.outlineVariant.copy(alpha = .55f))
                    NavigationBar(tonalElevation = 0.dp) {
                        pages.forEachIndexed { i, (title, icon) ->
                            NavigationBarItem(page == i, { page = i },
                                icon = { Icon(icon, null) }, label = { Text(title, maxLines = 1) })
                        }
                    }
                }
            },
        ) { insets ->
            Row(Modifier.fillMaxSize().padding(insets).consumeWindowInsets(insets)) {
                if (rail) NavigationRail(windowInsets = WindowInsets(0)) {
                    Spacer(Modifier.height(6.dp))
                    pages.forEachIndexed { i, (title, icon) ->
                        NavigationRailItem(page == i, { page = i }, icon = { Icon(icon, null) },
                            label = { Text(title) })
                    }
                }
                Box(Modifier.weight(1f).fillMaxHeight(), contentAlignment = Alignment.TopCenter) {
                    AnimatedContent(page, transitionSpec = { fadeIn() togetherWith fadeOut() },
                        label = "page", modifier = Modifier.widthIn(max = 720.dp).fillMaxSize()
                            .padding(horizontal = 22.dp)) { current ->
                        when (current) {
                            0 -> Home(p, state, saving, ::toggle, { page = it }, { sheet = it })
                            1 -> Nodes(p, model, saving, { sheet = it })
                            2 -> Routes(p, model, { sheet = it })
                            3 -> ActivityPage(state, { sheet = it })
                            4 -> Settings(p, model, state, { sheet = it })
                        }
                    }
                    if (saving) LinearProgressIndicator(Modifier.fillMaxWidth())
                }
            }
        }
    }
    val dismiss = { sheet = "" }
    when (sheet) {
        "import", "subscription" -> ImportPanel(p, model, sheet == "subscription", saving, dismiss)
        "apps" -> AppsPanel(p, model, dismiss)
        "dns" -> DnsPanel(p, model, dismiss)
        "rule" -> RulePanel(p, model, dismiss)
        "route" -> TracePanel(p, model, dismiss)
        "diagnostics" -> Diagnostics(p, model, state, dismiss)
        "logs" -> Logs(model, dismiss)
        "restore", "backup" -> BackupPanel(model, sheet == "restore", dismiss)
        "preset", "appearance", "limits", "rules", "upstreams" -> Editor(sheet, p, model, dismiss)
        "root" -> Panel("Root · TPROXY", dismiss, t("启用", "Enable"), {
            model.save { it.copy(root = true) }
            dismiss()
        }) {
            Hint(t("下次启动会请求 KernelSU 权限，建立独立的 IPv4 和 IPv6 规则以转发 TCP、UDP 与 DNS。关闭后由守护进程撤销。",
                "Starting requests KernelSU permission and installs dedicated IPv4 and IPv6 rules for TCP, UDP and DNS. The guard removes them on stop."))
            Hint(t("透明模式关闭本机 SOCKS5、HTTP 和 DNS 入口。UDP 的 UID 分流需要读取内核连接表。",
                "Transparent mode disables local SOCKS5, HTTP and DNS listeners. UDP routing by UID requires kernel connection table access."))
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

@Composable private fun Home(
    p: Profile, state: EngineState, saving: Boolean, toggle: () -> Unit,
    go: (Int) -> Unit, show: (String) -> Unit,
) {
    val stats = state.stats
    val running = state.running
    val current = p.nodes.firstOrNull()
    val empty = current == null && p.mode != "direct"
    val action = when {
        state.phase == Phase.STARTING -> t("取消", "Cancel")
        state.phase == Phase.STOPPING -> t("停止中", "Stopping")
        running -> t("停止", "Stop")
        empty -> t("导入节点", "Add node")
        else -> t("启动", "Start")
    }
    Column(Modifier.fillMaxSize().verticalScroll(rememberScrollState()).padding(bottom = 18.dp)) {
        Row(Modifier.fillMaxWidth().padding(vertical = 12.dp), verticalAlignment = Alignment.CenterVertically) {
            Icon(painterResource(R.drawable.mark), null, Modifier.size(27.dp), tint = colors.primary)
            Spacer(Modifier.width(9.dp))
            Text("Lyris", fontSize = 27.sp, letterSpacing = (-1).sp, fontWeight = FontWeight.Bold,
                modifier = Modifier.weight(1f))
            IconButton(onClick = { show("diagnostics") }) {
                Icon(Icons.Rounded.MonitorHeart, t("内核与诊断", "Core and diagnostics"), tint = colors.primary)
            }
        }
        Surface(shape = RoundedCornerShape(32.dp), color = colors.primaryContainer,
            modifier = Modifier.fillMaxWidth()) {
            Column(Modifier.padding(22.dp)) {
                Row(verticalAlignment = Alignment.CenterVertically) {
                    Box(Modifier.size(8.dp).background(if (running) colors.primary else colors.outline, CircleShape))
                    Spacer(Modifier.width(9.dp))
                    Text(if (p.root) "Root · TPROXY" else t("本地代理", "Local proxy"),
                        style = MaterialTheme.typography.labelLarge)
                    Spacer(Modifier.weight(1f))
                    Text(if (running) duration(stats.uptime) else label(p.preset), fontSize = 13.sp)
                }
                Spacer(Modifier.height(22.dp))
                Row(Modifier.fillMaxWidth(), verticalAlignment = Alignment.CenterVertically) {
                    Column(Modifier.weight(1f)) {
                        Text(if (state.phase == Phase.OFF && empty) t("开始使用", "Get started") else label(state.phase.name),
                            fontSize = 30.sp, lineHeight = 35.sp, fontWeight = FontWeight.SemiBold, letterSpacing = (-.9).sp)
                        Spacer(Modifier.height(6.dp))
                        Text(when {
                            empty -> t("添加你的首个节点", "Import your first node")
                            p.root -> "TCP · UDP · DNS"
                            else -> "127.0.0.1:${p.localPort}"
                        }, color = colors.onSurfaceVariant, fontSize = 14.sp)
                    }
                    Spacer(Modifier.width(8.dp))
                    Surface(modifier = Modifier.size(94.dp).semantics { contentDescription = action }
                        .clickable(enabled = !saving && state.phase != Phase.STOPPING,
                            role = Role.Button, onClick = toggle),
                        shape = CircleShape, color = colors.primary, contentColor = colors.onPrimary) {
                        Column(verticalArrangement = Arrangement.Center,
                            horizontalAlignment = Alignment.CenterHorizontally) {
                            if (state.busy) CircularProgressIndicator(Modifier.size(22.dp), color = colors.onPrimary)
                            else Icon(if (empty) Icons.Rounded.Add else Icons.Rounded.PowerSettingsNew,
                                null, Modifier.size(32.dp))
                            Text(action, fontSize = 13.sp, fontWeight = FontWeight.SemiBold)
                        }
                    }
                }
                if (state.problem.isNotBlank()) {
                    Spacer(Modifier.height(16.dp))
                    Hint(label(state.problem), true)
                }
                Spacer(Modifier.height(19.dp))
                HorizontalDivider(color = colors.onPrimaryContainer.copy(alpha = .13f))
                Row(Modifier.fillMaxWidth().padding(top = 14.dp)) {
                    Metric(t("连接数", "Active"), if (running) stats.active.toString() else "—")
                    Metric(t("往返延迟", "RTT"), if (stats.rtt > 0) "${stats.rtt} ms" else "—")
                    Metric(t("累计流量", "Total"), if (running) bytes(stats.rx + stats.tx) else "—")
                }
            }
        }
        Spacer(Modifier.height(12.dp))
        Option(Icons.Rounded.Public, t("当前节点", "Selected node"),
            if (p.mode == "direct") label("direct") else current?.name ?: t("尚未添加", "No node yet")) { go(1) }
        HorizontalDivider(color = colors.outlineVariant)
        Option(Icons.AutoMirrored.Rounded.AltRoute, t("路由方式", "Routing"), label(p.mode)) { go(2) }
        HorizontalDivider(color = colors.outlineVariant)
        Row(Modifier.fillMaxWidth().padding(top = 22.dp), verticalAlignment = Alignment.Top) {
            val last = stats.history.lastOrNull()
            Metric(t("下载", "Download"), last?.let { bytes(it.down) + "/s" } ?: "—", colors.primary)
            Metric(t("上传", "Upload"), last?.let { bytes(it.up) + "/s" } ?: "—", uploadColor)
            IconButton(onClick = { go(3) }) {
                Icon(Icons.AutoMirrored.Rounded.ArrowForward, t("查看连接", "View activity"))
            }
        }
        Graph(stats.history)
    }
}

@Composable fun RowScope.Metric(title: String, value: String, series: Color? = null) {
    Column(Modifier.weight(1f), verticalArrangement = Arrangement.spacedBy(5.dp)) {
        Row(verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(6.dp)) {
            if (series != null) Box(Modifier.size(8.dp).background(series, CircleShape))
            Text(title, fontSize = 13.sp, color = colors.onSurfaceVariant)
        }
        Text(value, fontSize = 16.sp, lineHeight = 20.sp, fontWeight = FontWeight.SemiBold,
            maxLines = 2, overflow = TextOverflow.Ellipsis)
    }
}

@Composable fun Graph(points: List<Sample>) {
    val down = colors.primary
    val up = uploadColor
    val grid = colors.outlineVariant
    Box(Modifier.fillMaxWidth().height(96.dp).padding(vertical = 12.dp), contentAlignment = Alignment.Center) {
        Canvas(Modifier.fillMaxSize()) {
            val ticks = PathEffect.dashPathEffect(floatArrayOf(2.dp.toPx(), 4.dp.toPx()), 0f)
            (0..3).forEach {
                val y = it * size.height / 3
                drawLine(grid, Offset(0f, y), Offset(size.width, y), strokeWidth = 1.dp.toPx(),
                    pathEffect = if (it in 1..2) ticks else null)
            }
            val maximum = (points.maxOfOrNull { maxOf(it.up, it.down) } ?: 0).coerceAtLeast(1)
            listOf(down, up).forEachIndexed { i, color ->
                val path = Path()
                points.forEachIndexed { index, sample ->
                    val x = size.width * (60 - points.size + index) / 59
                    val y = size.height * (1f - (if (i == 0) sample.down else sample.up).toFloat() / maximum)
                    if (index > 0) path.lineTo(x, y) else path.moveTo(x, y)
                }
                drawPath(path, color, style = Stroke(width = 2.dp.toPx(), cap = StrokeCap.Round))
            }
        }
        if (points.size < 2) {
            Surface(color = colors.background, shape = CircleShape) {
                Text(t("等待流量采样", "Waiting for samples"), modifier = Modifier.padding(8.dp),
                    fontSize = 12.sp, color = colors.onSurfaceVariant)
            }
        }
    }
}
