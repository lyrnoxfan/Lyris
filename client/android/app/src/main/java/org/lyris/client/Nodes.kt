package org.lyris.client

import androidx.compose.animation.animateColorAsState
import androidx.compose.foundation.selection.selectable
import androidx.compose.foundation.selection.selectableGroup
import androidx.compose.foundation.selection.toggleable
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.platform.testTag
import androidx.compose.ui.draw.clip
import android.content.ClipData
import android.content.ClipDescription
import android.content.ClipboardManager
import android.os.Build
import android.os.PersistableBundle
import androidx.activity.compose.BackHandler
import androidx.activity.compose.rememberLauncherForActivityResult
import androidx.activity.result.contract.ActivityResultContracts
import androidx.compose.foundation.Image
import androidx.compose.foundation.ExperimentalFoundationApi
import androidx.compose.foundation.background
import androidx.compose.foundation.clickable
import androidx.compose.foundation.combinedClickable
import androidx.compose.foundation.lazy.LazyRow
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.text.BasicTextField
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.SolidColor
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.sp
import androidx.compose.foundation.layout.*
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.lazy.items
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.rounded.*
import androidx.compose.material3.*
import androidx.compose.runtime.*
import androidx.compose.runtime.saveable.rememberSaveable
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.graphics.asImageBitmap
import androidx.compose.foundation.text.KeyboardOptions
import androidx.compose.ui.text.input.KeyboardType
import androidx.compose.ui.text.input.PasswordVisualTransformation
import androidx.compose.ui.text.input.VisualTransformation
import androidx.compose.ui.text.style.TextAlign
import androidx.compose.ui.unit.dp
import androidx.lifecycle.compose.collectAsStateWithLifecycle
import kotlinx.coroutines.*
import kotlinx.coroutines.flow.update

import androidx.compose.foundation.BorderStroke
import androidx.compose.foundation.border
import androidx.compose.ui.graphics.lerp

@Composable internal fun SearchLine(text: String, prompt: String, change: (String) -> Unit) {
    Surface(
        modifier = Modifier.fillMaxWidth().lift(3),
        shape = CircleShape,
        color = colors.surfaceContainerLow,
        border = cardBorder(),
    ) {
        BasicTextField(
            text, { change(it.take(256)) },
            modifier = Modifier.fillMaxWidth().heightIn(min = 48.dp),
            textStyle = MaterialTheme.typography.bodyLarge.copy(color = colors.onSurface, fontSize = 15.sp),
            singleLine = true, cursorBrush = SolidColor(colors.primary), decorationBox = { field ->
                Row(Modifier.padding(start = 17.dp, end = 6.dp), verticalAlignment = Alignment.CenterVertically) {
                    Icon(Ink.search, prompt, Modifier.size(18.dp), tint = colors.onSurfaceVariant)
                    Spacer(Modifier.width(10.dp))
                    Box(Modifier.weight(1f)) {
                        if (text.isEmpty()) Text(prompt, maxLines = 1, color = colors.onSurfaceVariant,
                            fontSize = 14.5.sp, overflow = TextOverflow.Ellipsis)
                        field()
                    }
                    if (text.isNotEmpty()) IconButton(onClick = { change("") }) {
                        Icon(Icons.Rounded.Clear, t("清空", "Clear"), Modifier.size(18.dp), tint = colors.onSurfaceVariant)
                    }
                }
            },
        )
    }
}

private const val CHAINS = "\u0000"

@Composable private fun Groups(p: Profile, groups: Map<String, Int>, current: String?, choose: (String?) -> Unit) {
    val tabs = buildList {
        add(Triple(null, t("全部", "All"), p.nodes.size + p.chains.size))
        if (p.chains.isNotEmpty()) add(Triple(CHAINS, t("链路", "Chains"), p.chains.size))
        if (groups.size > 1 || groups.keys.any { it.isNotBlank() }) groups.forEach { (name, count) ->
            add(Triple(name, name.ifBlank { t("默认", "Default") }, count))
        }
    }
    if (tabs.size < 2) return
    BoxWithConstraints(Modifier.fillMaxWidth().padding(top = 10.dp, bottom = 2.dp)) {
        val spacing = 8.dp
        val cell = if (tabs.size <= 3 && (maxWidth - spacing * (tabs.size - 1)) / tabs.size >= 92.dp) {
            (maxWidth - spacing * (tabs.size - 1)) / tabs.size
        } else 120.dp
        LazyRow(Modifier.selectableGroup(), horizontalArrangement = Arrangement.spacedBy(spacing)) {
            items(tabs) { (key, name, n) ->
                val active = current == key
                val background by animateColorAsState(
                    if (active) colors.primaryContainer else colors.surfaceContainerLow, label = "group",
                )
                val borderColor by animateColorAsState(
                    if (active) colors.primary.copy(alpha = 0.4f) else colors.outlineVariant.copy(alpha = 0.85f),
                    label = "group-border",
                )
                Row(
                    Modifier.width(cell).heightIn(min = 42.dp).clip(CircleShape)
                        .background(background, CircleShape)
                        .border(1.dp, borderColor, CircleShape)
                        .selectable(active, role = Role.Tab) { choose(key) }
                        .padding(horizontal = 10.dp, vertical = 6.dp),
                    horizontalArrangement = Arrangement.Center, verticalAlignment = Alignment.CenterVertically,
                ) {
                    val tint = if (active) colors.primary else colors.onSurfaceVariant
                    Text(name, Modifier.weight(1f, fill = false), color = tint, fontSize = 13.5.sp,
                        fontWeight = if (active) FontWeight.SemiBold else FontWeight.Medium,
                        maxLines = 1, overflow = TextOverflow.Ellipsis)
                    Text(" ($n)", color = tint.copy(alpha = if (active) 0.9f else 0.75f), fontSize = 12.5.sp)
                }
            }
        }
    }
}

@OptIn(ExperimentalFoundationApi::class)
@Composable private fun ProxyRow(
    title: String, secondary: String, tag: String, selected: Boolean,
    isChain: Boolean = false, groupLabel: String = "", timing: ProbeTiming? = null,
    picking: Boolean = false, checked: Boolean = false, longPress: (() -> Unit)? = null,
    click: () -> Unit, copy: () -> Unit, edit: () -> Unit, delete: () -> Unit,
) {
    val cardColor = when {
        selected -> lerp(colors.surfaceContainerLow, colors.primary, if (isDarkSurface) 0.14f else 0.055f)
        checked -> lerp(colors.surfaceContainerLow, colors.primary, if (isDarkSurface) 0.10f else 0.04f)
        else -> colors.surfaceContainerLow
    }
    Surface(
        modifier = Modifier.fillMaxWidth().clip(RoundedCornerShape(20.dp))
            .combinedClickable(onClick = click, onLongClick = longPress),
        shape = RoundedCornerShape(20.dp),
        color = cardColor,
        border = cardBorder(selected || checked),
    ) {
        Column(Modifier.fillMaxWidth().padding(start = 15.dp, end = 6.dp, top = 13.dp, bottom = 5.dp)) {
            Row(verticalAlignment = Alignment.CenterVertically, modifier = Modifier.padding(end = 9.dp),
                horizontalArrangement = Arrangement.spacedBy(7.dp)) {
                Text(title, fontWeight = FontWeight.SemiBold, fontSize = 16.5.sp, lineHeight = 22.sp,
                    maxLines = 1, overflow = TextOverflow.Ellipsis, modifier = Modifier.weight(1f, fill = false))
                if (selected) {
                    Icon(Icons.Rounded.CheckCircle, t("已选中", "Selected"), Modifier.size(17.dp), tint = colors.primary)
                }
                val probeMs = timing?.rttMs
                if (probeMs != null) {
                    val (probeText, probeColor) = when {
                        probeMs < 0 -> t("失败", "Failed") to colors.error
                        probeMs < 120 -> "$probeMs ms" to goodColor
                        probeMs < 300 -> "$probeMs ms" to warnColor
                        else -> "$probeMs ms" to colors.error
                    }
                    BadgePill(probeText, probeColor, probeColor.copy(alpha = if (isDarkSurface) 0.18f else 0.11f))
                }
            }
            Spacer(Modifier.height(2.dp))
            if (timing != null && timing.setupMs >= 0) {
                val spread = if (timing.samples > 1) " · ${timing.minMs}–${timing.maxMs} ms" else ""
                Text(t("建连", "Setup") + " ${timing.setupMs} ms · HTTPS ×${timing.samples}$spread",
                    color = colors.onSurfaceVariant, fontSize = 12.sp)
            }
            Text(secondary, color = colors.onSurfaceVariant, fontSize = 13.5.sp, lineHeight = 19.sp,
                maxLines = 2, overflow = TextOverflow.Ellipsis, modifier = Modifier.padding(end = 9.dp))
            Spacer(Modifier.height(5.dp))
            Row(Modifier.fillMaxWidth(), verticalAlignment = Alignment.CenterVertically) {
                Row(horizontalArrangement = Arrangement.spacedBy(6.dp), verticalAlignment = Alignment.CenterVertically) {
                    val tagColor = if (isChain || tag == "QUIC") colors.primary else colors.onSurfaceVariant
                    val tagBg = if (isChain || tag == "QUIC") colors.primaryContainer else colors.surfaceContainerHigh
                    BadgePill(tag, tagColor, tagBg, icon = if (isChain) Ink.link else null)
                    if (groupLabel.isNotEmpty()) {
                        BadgePill(groupLabel, colors.onSurfaceVariant, colors.surfaceContainerHigh)
                    }
                }
                Spacer(Modifier.weight(1f))
                if (picking) Box(Modifier.size(44.dp), contentAlignment = Alignment.Center) { Checkbox(checked, null) }
                else {
                    val iconTint = colors.onSurfaceVariant
                    IconButton(onClick = copy, modifier = Modifier.size(40.dp)) {
                        Icon(Ink.copy, t("复制 $title", "Copy $title"), Modifier.size(18.dp), tint = iconTint)
                    }
                    IconButton(onClick = edit, modifier = Modifier.size(40.dp)) {
                        Icon(Ink.edit, t("编辑 $title", "Edit $title"), Modifier.size(18.dp), tint = iconTint)
                    }
                    IconButton(onClick = delete, modifier = Modifier.size(40.dp)) {
                        Icon(Ink.delete, t("删除 $title", "Delete $title"), Modifier.size(18.dp), tint = iconTint)
                    }
                }
            }
        }
    }
}

@Composable private fun QuickControls(
    state: EngineState, busy: Boolean, checking: Boolean, canTest: Boolean, probe: () -> Unit, toggle: () -> Unit,
    quality: () -> Unit,
) {
    val action = when {
        state.problem == "recover" -> t("紧急恢复", "Emergency recovery")
        state.running -> t("停止", "Stop")
        state.phase == Phase.STARTING -> t("取消", "Cancel")
        else -> t("启动", "Start")
    }
    val powerBg = if (state.running || state.problem == "recover") colors.error else colors.primary
    val powerFg = if (state.running || state.problem == "recover") colors.onError else colors.onPrimary
    Surface(
        modifier = Modifier.lift(10),
        shape = CircleShape,
        color = colors.surfaceContainerLow,
        border = cardBorder(),
    ) {
        Row(Modifier.padding(start = 6.dp, end = 6.dp, top = 5.dp, bottom = 5.dp),
            verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(4.dp)) {
            if (state.running) {
                IconButton(onClick = quality, modifier = Modifier.size(48.dp)) {
                    Icon(Icons.Rounded.MonitorHeart, t("连接质量", "Connection quality"), Modifier.size(22.dp), tint = colors.primary)
                }
            }
            IconButton(onClick = probe, enabled = !checking && canTest && !busy, modifier = Modifier.size(48.dp),
                colors = IconButtonDefaults.iconButtonColors(contentColor = colors.primary)) {
                if (checking) CircularProgressIndicator(Modifier.size(19.dp), strokeWidth = 2.dp)
                else Icon(Ink.speed, t("测试所列节点", "Probe listed nodes"), Modifier.size(22.dp))
            }
            Box(Modifier.width(1.dp).height(22.dp).background(colors.outlineVariant))
            Spacer(Modifier.width(2.dp))
            FilledIconButton(
                onClick = toggle,
                modifier = Modifier.size(48.dp),
                enabled = !busy && state.phase != Phase.STOPPING,
                shape = CircleShape,
                colors = IconButtonDefaults.filledIconButtonColors(containerColor = powerBg, contentColor = powerFg),
            ) {
                if (state.busy) CircularProgressIndicator(Modifier.size(20.dp), strokeWidth = 2.dp, color = powerFg)
                else Icon(if (state.running) Icons.Rounded.Stop else Ink.power, action, Modifier.size(22.dp))
            }
        }
    }
}

@Composable fun Nodes(
    p: Profile, model: AppModel, state: EngineState, busy: Boolean, toggle: () -> Unit,
    status: () -> Unit, show: (String) -> Unit, buildChain: (List<String>) -> Unit,
) {
    var edit by remember { mutableStateOf<Node?>(null) }
    var share by remember { mutableStateOf<Node?>(null) }
    var chainShare by remember { mutableStateOf<NodeChain?>(null) }
    var deleteChain by remember { mutableStateOf<NodeChain?>(null) }
    var switchTo by remember { mutableStateOf<Node?>(null) }
    var resumeChain by remember { mutableStateOf<NodeChain?>(null) }
    var remove by remember { mutableStateOf(emptySet<String>()) }
    // Kotlin's plus/minus preserve insertion order. The chain editor starts
    // with the first node the user chose as entry, including across searches.
    var check by remember(p.nodes) { mutableStateOf(emptySet<String>()) }
    var filter by remember { mutableStateOf("") }
    var group by remember { mutableStateOf<String?>(null) }
    var more by remember { mutableStateOf(false) }
    val probes by model.probes.collectAsStateWithLifecycle()
    val groups = remember(p.nodes) { p.nodes.groupingBy { it.group }.eachCount() }
    val activeGroup = when {
        group == null -> null
        group == CHAINS -> if (p.chains.isNotEmpty()) CHAINS else null
        group in groups -> group
        else -> null
    }
    LaunchedEffect(activeGroup) { if (group != activeGroup) group = activeGroup }
    val shown = remember(p.nodes, filter, activeGroup) {
        p.nodes.filter { (activeGroup == null || activeGroup == it.group) &&
            (it.name.contains(filter, true) || it.address.contains(filter, true) || it.group.contains(filter, true)) }
    }
    val chains = remember(p.chains, filter, activeGroup, check.isNotEmpty()) {
        if (check.isNotEmpty()) emptyList() else p.chains.filter { (activeGroup == null || activeGroup == CHAINS) &&
            (it.name.contains(filter, true) || it.path.contains(filter, true)) }
    }
    val scope = rememberCoroutineScope()
    var checking by remember { mutableStateOf(false) }
    fun probe() {
        checking = true
        scope.launch {
            try {
                val targets = if (check.isEmpty()) shown else p.nodes.filter { it.name in check }
                val names = targets.map { it.name }.toSet()
                model.probes.update { it - names }
                // All three workers inherit the Compose main dispatcher. Claim
                // the next node before suspending so slow nodes never hold a batch.
                val generation = model.probeGeneration
                val pending = targets.iterator()
                coroutineScope {
                    repeat(minOf(3, targets.size)) {
                        launch {
                            while (generation == model.probeGeneration && pending.hasNext()) {
                                ensureActive()
                                val node = pending.next()
                                val elapsed = runCatching { model.native.probe(node, p) }.getOrDefault(ProbeTiming(-1L, -1L))
                                ensureActive()
                                val current = model.config.value
                                if (generation == model.probeGeneration && current != null && current.preset == p.preset && current.custom == p.custom &&
                                    current.nodes.any { it.sameConfig(node) }) {
                                    model.probes.update { it + (node.name to elapsed) }
                                }
                            }
                        }
                    }
                }
            } finally {
                checking = false
            }
        }
    }
    fun selectOne(n: Node) {
        if (check.isNotEmpty()) check = if (n.name in check) check - n.name else check + n.name
        else if (p.chain != null || p.mode == "direct") switchTo = n
        else if (p.nodes.firstOrNull() !== n) model.save { it.selected(n) }
    }
    BackHandler(enabled = check.isNotEmpty() && remove.isEmpty()) { check = emptySet() }
    val empty = p.nodes.isEmpty() && p.mode != "direct" && !state.running && state.problem.isBlank()
    BoxWithConstraints(Modifier.fillMaxSize()) {
        val compact = maxHeight < 520.dp
        val controlsVisible = !empty && check.isEmpty()
        // Keep the scroll viewport above the controls, including at intermediate
        // scroll offsets. End padding alone only protects the final row.
        Column(Modifier.fillMaxSize().padding(bottom = if (controlsVisible) 74.dp else 0.dp)) {
            Row(Modifier.fillMaxWidth().padding(top = if (compact) 2.dp else 10.dp),
                verticalAlignment = Alignment.CenterVertically) {
                if (compact) Text(t("代理节点", "Proxy nodes"), fontSize = 21.sp, fontWeight = FontWeight.SemiBold,
                    modifier = Modifier.weight(1f), maxLines = 1, overflow = TextOverflow.Ellipsis)
                else Box(Modifier.weight(1f), contentAlignment = Alignment.CenterStart) {
                    val dotColor = when {
                        state.problem.isNotBlank() -> colors.error
                        state.running -> goodColor
                        else -> colors.outline.copy(alpha = .55f)
                    }
                    Surface(
                        modifier = Modifier.heightIn(min = 38.dp).clip(CircleShape).clickable(onClick = status),
                        shape = CircleShape,
                        color = colors.surfaceContainerLow,
                        border = cardBorder(state.running),
                    ) {
                        Row(Modifier.padding(start = 10.dp, end = 10.dp, top = 7.dp, bottom = 7.dp),
                            verticalAlignment = Alignment.CenterVertically) {
                            StatusDot(dotColor, active = state.running || state.problem.isNotBlank(), size = 7.dp)
                            Spacer(Modifier.width(5.dp))
                            val mode = if (p.root) "Root" else if (p.vpn) "VPN" else label("local_mode")
                            val route = if (p.mode == "direct") " · " + label("direct") else ""
                            Text(label(state.phase.name) + " · " + mode + route, fontSize = 12.5.sp, fontWeight = FontWeight.Medium,
                                color = colors.onSurfaceVariant, maxLines = 1, overflow = TextOverflow.Ellipsis,
                                modifier = Modifier.weight(1f, fill = false))
                            Spacer(Modifier.width(2.dp))
                            Icon(Icons.Rounded.ChevronRight, t("查看状态", "View status"),
                                Modifier.size(16.dp), tint = colors.onSurfaceVariant)
                        }
                    }
                }
                if (check.isEmpty()) Box {
                    RoundAction(Ink.add, t("添加节点", "Add node"), active = more) { more = true }
                    LyrisMenu(more, { more = false }) {
                        val sources = listOf(
                            Triple("paste", Icons.Rounded.ContentPaste, t("从剪贴板导入", "Import from clipboard")),
                            Triple("file", Icons.Rounded.FolderOpen, t("从文件导入", "Import from file")),
                            Triple("qr", Icons.Rounded.QrCode, t("从图片识别二维码", "Read QR from image")),
                            Triple("import", Ink.edit, t("输入链接或 JSON", "Enter link or JSON")),
                        )
                        for ((id, icon, text) in sources) {
                            LyrisMenuItem(icon, text) { more = false; show(id) }
                        }
                        LyrisMenuDivider()
                        LyrisMenuItem(
                            Icons.Rounded.Refresh,
                            if (p.subscription.isBlank()) t("添加订阅", "Add subscription") else t("更新订阅", "Update subscription"),
                        ) { more = false; show("subscription") }
                        if (p.nodes.size >= 2) {
                            LyrisMenuItem(
                                Ink.link,
                                if (p.chains.isEmpty()) t("新建链路", "New chain") else t("链式代理", "Proxy chains"),
                                accent = true,
                            ) {
                                more = false
                                if (p.chains.isEmpty()) buildChain(listOf("", "")) else show("chains")
                            }
                        }
                    }
                }
            }
            if (!compact) Text(t("代理节点", "Proxy nodes"),
                modifier = Modifier.padding(start = 4.dp, top = 8.dp, bottom = 14.dp),
                fontSize = 30.sp, lineHeight = 38.sp, letterSpacing = (-0.6).sp, fontWeight = FontWeight.SemiBold)
            if (state.problem.isNotBlank()) {
                Surface(
                    modifier = Modifier.fillMaxWidth().padding(bottom = 10.dp),
                    shape = RoundedCornerShape(14.dp),
                    color = colors.errorContainer.copy(alpha = if (isDarkSurface) 0.45f else 0.7f),
                    border = BorderStroke(1.dp, colors.error.copy(alpha = 0.3f)),
                ) {
                    Row(Modifier.padding(horizontal = 13.dp, vertical = 10.dp),
                        verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(8.dp)) {
                        Icon(Icons.Rounded.ErrorOutline, null, Modifier.size(18.dp), tint = colors.error)
                        Hint(label(state.problem), true)
                    }
                }
            }
            if (p.nodes.isNotEmpty() || filter.isNotBlank()) {
                SearchLine(filter, t("搜索节点", "Search nodes")) { filter = it }
                if (check.isEmpty()) Groups(p, groups, activeGroup) { group = it }
            }
            if (check.isNotEmpty()) Surface(
                modifier = Modifier.fillMaxWidth().padding(top = 10.dp),
                shape = RoundedCornerShape(16.dp),
                color = colors.primaryContainer,
                border = cardBorder(true),
            ) {
                Row(Modifier.padding(horizontal = 4.dp, vertical = 2.dp), verticalAlignment = Alignment.CenterVertically) {
                    IconButton(onClick = { check = emptySet() }) {
                        Icon(Icons.Rounded.Close, t("取消选择", "Clear selection"), tint = colors.primary)
                    }
                    Text("${check.size}", fontWeight = FontWeight.SemiBold, color = colors.primary)
                    Spacer(Modifier.weight(1f))
                    TextButton(onClick = { check = shown.map { it.name }.toSet() }) { Text(t("全选", "Select all")) }
                    if (check.size in 2..4 && p.chains.size < 64) {
                        IconButton(onClick = { buildChain(check.toList()) }, enabled = !busy) {
                            Icon(Ink.link, t("按选择顺序新建链路", "Chain in selection order"),
                                Modifier.size(20.dp), tint = colors.primary)
                        }
                    }
                    IconButton(onClick = ::probe, enabled = !checking && !busy) {
                        Icon(Ink.speed, t("测试所选节点", "Probe selected nodes"), Modifier.size(20.dp), tint = colors.primary)
                    }
                    IconButton(onClick = { remove = check }) {
                        Icon(Icons.Rounded.Delete, t("删除所选", "Delete selected"), Modifier.size(20.dp), tint = colors.error)
                    }
                }
            }
            LazyColumn(
                Modifier.weight(1f).testTag("node-list"),
                contentPadding = PaddingValues(top = 10.dp, bottom = 10.dp),
                verticalArrangement = Arrangement.spacedBy(10.dp),
            ) {
                if (p.nodes.isEmpty()) {
                    item {
                        Column(Modifier.fillMaxWidth().padding(horizontal = 16.dp, vertical = if (compact) 16.dp else 54.dp),
                            horizontalAlignment = Alignment.CenterHorizontally) {
                            PaperPlane()
                            Spacer(Modifier.height(22.dp))
                            Text(t("添加第一个节点", "Add your first node"), fontSize = 21.sp, fontWeight = FontWeight.SemiBold)
                            Spacer(Modifier.height(8.dp))
                            Text(t("粘贴邀请或节点链接，也可以从文件导入",
                                "Paste a link or invitation, or import a file."),
                                textAlign = TextAlign.Center, color = colors.onSurfaceVariant, fontSize = 14.sp, lineHeight = 21.sp)
                            Spacer(Modifier.height(24.dp))
                            Button(onClick = { show("paste") }, shape = CircleShape,
                                modifier = Modifier.heightIn(min = 48.dp)) {
                                Icon(Icons.Rounded.ContentPaste, null, Modifier.size(18.dp))
                                Spacer(Modifier.width(9.dp))
                                Text(t("从剪贴板导入", "Import from clipboard"), fontWeight = FontWeight.Medium)
                            }
                            Spacer(Modifier.height(4.dp))
                            TextButton(onClick = { more = true }) { Text(t("其他导入方式", "More import options")) }
                        }
                    }
                } else if (shown.isEmpty() && chains.isEmpty()) item {
                    SectionCard {
                        Column(Modifier.fillMaxWidth().padding(24.dp), horizontalAlignment = Alignment.CenterHorizontally,
                            verticalArrangement = Arrangement.spacedBy(6.dp)) {
                            Icon(Ink.search, null, Modifier.size(24.dp), tint = colors.onSurfaceVariant)
                            Hint(t("没有匹配的节点", "No matching nodes"))
                        }
                    }
                }
                items(chains, key = { "chain/" + it.name }) { chain ->
                    val active = p.mode != "direct" && p.activeChain == chain.name
                    ProxyRow(chain.name, chain.path, "Chain", active, isChain = true,
                        click = {
                            when {
                                p.mode == "direct" -> resumeChain = chain
                                active -> show("chains")
                                else -> model.save { it.activate(chain.name) }
                            }
                        }, copy = { chainShare = chain }, edit = { show("chain_edit:" + p.chains.indexOf(chain)) },
                        delete = { deleteChain = chain })
                }
                items(shown, key = { "node/" + it.name }) { n ->
                    val selected = p.mode != "direct" && p.chain == null && n === p.nodes.firstOrNull()
                    ProxyRow(n.name, n.address, if (n.transport == "quic") "UDP · QUIC" else label(n.transport), selected,
                        groupLabel = if (activeGroup == null && groups.size > 1) n.group else "",
                        timing = probes[n.name],
                        picking = check.isNotEmpty(), checked = n.name in check,
                        longPress = { check = check + n.name }, click = { selectOne(n) },
                        copy = { share = n }, edit = { edit = n }, delete = { remove = setOf(n.name) })
                }
            }
        }
        if (controlsVisible) Box(Modifier.align(Alignment.BottomEnd).padding(end = 4.dp, bottom = 7.dp)
            .testTag("node-controls")) {
            QuickControls(state, busy, checking, shown.isNotEmpty(), ::probe, toggle) { show("diagnostics") }
        }
    }
    resumeChain?.let { chain ->
        Panel(t("切换到全局代理", "Switch to Proxy"), { resumeChain = null }, t("切换", "Switch"), {
            model.save(completed = { resumeChain = null }) { it.activate(chain.name) }
        }) {
            Hint(t("退出全局直连并使用以下链路。", "Leave Direct mode and use this chain."))
            Text(chain.path)
        }
    }
    switchTo?.let { n ->
        val direct = p.mode == "direct"
        val title = if (direct) t("切换到全局代理", "Switch to Proxy") else t("切换到单节点", "Use one node")
        Panel(title, { switchTo = null }, t("切换", "Switch"), {
            model.save(completed = { switchTo = null }) { it.useSingleNode(n) }
        }) {
            if (direct) Hint(t("退出全局直连，改用 ${n.name}。", "Leave Direct mode and use ${n.name}."))
            else Hint(t("停用当前链路并首选 ${n.name}。", "Disable this chain and prefer ${n.name}."))
            Hint(t("若它不可用，将尝试其他单节点。", "Other individual nodes may be tried if it fails."))
        }
    }
    deleteChain?.let { chain ->
        if (p.activeChain == chain.name) Panel(t("链路正在使用", "Active chain"), { deleteChain = null }) {
            Hint(t("请先在链式代理中停用这条链路。", "Disable this chain in Proxy chains first."))
            TextButton(onClick = { deleteChain = null; show("chains") }) {
                Text(t("管理链路", "Manage chains"))
            }
        } else Panel(t("删除链路", "Delete chain"), { deleteChain = null }, t("删除", "Delete"), {
            model.save(completed = { deleteChain = null }) { it.copy(chains = it.chains - chain) }
        }) { Text(chain.path) }
    }
    chainShare?.let { chain ->
        Panel(t("复制链路顺序", "Copy chain path"), { chainShare = null }, t("复制", "Copy"), {
            model.ctx.getSystemService(ClipboardManager::class.java).setPrimaryClip(
                ClipData.newPlainText("Lyris", chain.path))
            model.message("已复制到剪贴板", "Copied to clipboard")
            chainShare = null
        }) {
            Text(chain.path)
            Hint(t("仅复制节点名称和顺序，不包含节点凭据。", "Copies the ordered node names. Credentials stay on this device."))
        }
    }
    edit?.let { n ->
        var name by remember { mutableStateOf(n.name) }
        var address by remember { mutableStateOf(n.address) }
        var groupName by remember { mutableStateOf(n.group) }
        var tls by remember { mutableStateOf(n.serverName) }
        var transport by remember(n.name) { mutableStateOf(n.transport) }
        val candidate = remember(n, name, address, groupName, tls, transport, p) {
            runCatching {
                p.edited(n.name, n.edited(name.trim(), address.trim(), transport, groupName.trim(), tls.trim()))
            }.getOrNull()
        }
        Panel(t("编辑节点", "Edit node"), { edit = null }, onApply = {
            model.save(completed = { edit = null }) {
                it.edited(n.name, n.edited(name.trim(), address.trim(), transport, groupName.trim(), tls.trim()))
            }
        }, enabled = candidate != null && !busy) {
            OutlinedTextField(name, { name = it }, Modifier.fillMaxWidth(), label = { Text(t("名称", "Name")) }, singleLine = true)
            OutlinedTextField(groupName, { if (it.length <= 64) groupName = it }, Modifier.fillMaxWidth(), label = { Text(t("分组", "Group")) }, singleLine = true)
            OutlinedTextField(address, { address = it }, Modifier.fillMaxWidth(), label = { Text(t("地址和端口", "Host and port")) }, singleLine = true)
            OutlinedTextField(tls, { tls = it }, Modifier.fillMaxWidth(), label = { Text(t("TLS 验证名称", "TLS server name")) }, singleLine = true)
            Subhead(t("传输方式", "Transport"))
            val web = transport in listOf("h2", "h3", "https")
            Toggle(Icons.Rounded.Lock, "HTTPS · v2", t("仅用于已启用 HTTPS 的服务器", "Requires an HTTPS-enabled server"), web) {
                transport = if (it) "h2" else "tcp"
            }
            Choices(if (web) listOf("h2", "h3", "https") else listOf("tcp", "quic", "auto"), transport,
                caption = { if (it == "quic") "UDP · QUIC" else label(it) }) { transport = it }
            Hint(when (transport) {
                "h2" -> t("TCP · 复用安全连接", "TCP · Multiplexed HTTPS")
                "h3" -> t("UDP · HTTP/3，失败后回退 HTTP/2", "UDP · HTTP/3, falling back to HTTP/2 on failure")
                "https" -> t("优先 HTTP/3，失败后回退 HTTP/2", "Prefer HTTP/3, falling back to HTTP/2 on failure")
                "tcp" -> t("TLS 1.3 · TCP 隧道，适合 UDP 受限的网络", "TLS 1.3 over TCP for networks with restricted UDP")
                "quic" -> t("QUIC 使用 UDP，支持多路复用", "QUIC multiplexes streams over UDP")
                else -> t("先尝试 QUIC，连接超时后再用 TCP", "Try QUIC first, then TCP on timeout")
            })
            if (candidate == null) {
                Hint(t("请检查名称（不可重复或保留名）、地址端口和 TLS 名称。", "Check name uniqueness, host:port format and TLS server name."), true)
            } else {
                Hint(t("地址格式为主机名或 IP 加端口，IPv6 请加方括号。TLS 名称必须与服务证书匹配。", "Enter host:port or [IPv6]:port. The TLS name must match the server certificate."))
            }
            Option(Icons.Rounded.QrCode, t("分享凭据", "Share credentials")) { edit = null; share = n }
            Option(Icons.Rounded.DeleteOutline, t("删除节点", "Remove node")) { edit = null; remove = setOf(n.name) }
        }
    }
    val linked = p.chains.filter { chain -> chain.hops.any { it in remove } }
    if (remove.isNotEmpty() && linked.isNotEmpty()) Panel(t("节点仍在链路中", "Node in a chain"), { remove = emptySet() }) {
        Hint(t("请先编辑或删除以下链路。", "Edit or delete these chains first."))
        Text(linked.joinToString(" · ") { it.name })
    } else if (remove.isNotEmpty()) Panel(t("删除节点", "Delete nodes"), { remove = emptySet() },
        t("删除", "Delete"), {
            val deleting = remove
            model.save(completed = { remove = emptySet(); check = emptySet() }) {
                it.copy(nodes = it.nodes.filterNot { n -> n.name in deleting })
            }
        }) {
        Text(remove.joinToString(" · "))
        Hint(t("删除最后一个节点将停止代理。", "Deleting the last node stops the proxy."))
    }
    share?.let { SharePanel(it, model) { share = null } }
}

@Composable private fun SharePanel(node: Node, model: AppModel, dismiss: () -> Unit) {
    var consent by remember { mutableStateOf(false) }
    Panel(t("分享客户端凭据", "Share client credentials"), dismiss,
        if (consent) t("复制链接", "Copy link") else t("显示二维码", "Show QR"), {
            if (!consent) consent = true
            else {
                val clip = ClipData.newPlainText("Lyris", node.uri)
                if (Build.VERSION.SDK_INT >= 33) clip.description.extras = PersistableBundle().apply {
                    putBoolean(ClipDescription.EXTRA_IS_SENSITIVE, true)
                }
                model.ctx.getSystemService(ClipboardManager::class.java).setPrimaryClip(clip)
                model.message("已复制到剪贴板", "Copied to clipboard")
                dismiss()
            }
        }) {
        Hint(t("含设备的客户端私钥。持有人能使用此身份。优先由服务端签发独立邀请，切勿发给陌生人。",
            "Contains the client private key. Anyone with it can use this identity. Prefer a separate invitation from the server."), true)
        if (consent) {
            val image by produceState<android.graphics.Bitmap?>(null, node) {
                value = withContext(Dispatchers.Default) { runCatching { qr(node.uri) }.getOrNull() }
            }
            image?.let { Image(it.asImageBitmap(), t("节点二维码", "Node QR code"), Modifier.fillMaxWidth()) }
                ?: Hint(t("二维码不可用时可复制链接", "If the QR is too large, use Copy link"))
        }
    }
}

@Composable fun ImportPanel(p: Profile, model: AppModel, source: String, saving: Boolean, dismiss: () -> Unit) {
    val subscription = source == "subscription"
    var value by remember { mutableStateOf(if (subscription) p.subscription else "") }
    var group by remember { mutableStateOf("") }
    var accepted by remember { mutableStateOf(false) }
    val file = rememberLauncherForActivityResult(ActivityResultContracts.OpenDocument()) { uri ->
        if (uri != null) model.read(uri) { value = it; accepted = false }
        else if (source == "file") dismiss()
    }
    val image = rememberLauncherForActivityResult(ActivityResultContracts.GetContent()) { uri ->
        if (uri != null) model.read(uri, true) { value = it; accepted = false }
        else if (source == "qr") dismiss()
    }
    fun openPicker(imageFile: Boolean) {
        try {
            if (imageFile) image.launch("image/*")
            else file.launch(arrayOf("application/json", "text/*", "application/octet-stream"))
        } catch (_: android.content.ActivityNotFoundException) {
            model.message("没有可用的文件选择器", "No file picker available")
        } catch (_: SecurityException) {
            model.message("系统拒绝访问文件", "File access denied")
        }
    }
    // Never re-read the clipboard or launch another picker after rotation.
    // No imported data or trust decision is persisted in saved instance state.
    var requested by rememberSaveable(source) { mutableStateOf(false) }
    LaunchedEffect(source) {
        if (!requested) {
            requested = true
            when (source) {
                "paste" -> value = model.paste().orEmpty()
                "file" -> openPicker(false)
                "qr" -> openPicker(true)
            }
        }
    }
    val input = value
    val prepared by produceState<Pair<String, String?>?>(null, input, subscription) {
        this.value = input to withContext(Dispatchers.Default) {
            runCatching {
                if (subscription) {
                    val uri = java.net.URI(input)
                    require(input.length <= 4096 && uri.scheme == "https" && uri.userInfo == null && uri.fragment == null)
                    uri.host
                } else if (isInvitation(input.trim())) invitationAddress(input.trim())
                else {
                    val list = parseNodes(input)
                    list.joinToString("\n") { it.name + "  " + it.address }
                }
            }.getOrNull()
        }
    }
    // A stale preview must never authorize a changed invitation or subscription.
    val preview = prepared?.takeIf { it.first == input }?.second
    Panel(if (subscription) t("HTTPS 订阅", "HTTPS subscription") else t("导入节点", "Import nodes"),
        dismiss, if (subscription) t("更新", "Update") else t("导入", "Import"),
        { model.importNodes(value, group, subscription, dismiss) },
        !saving && accepted && !preview.isNullOrEmpty()) {
        if (subscription) Hint(t("仅手动拉取，服务器会看到你的网络地址。", "Updates only on request. Your address is visible to the server."))
        OutlinedTextField(value, { if (it.length <= MAX_CONFIG) value = it; accepted = false },
            Modifier.fillMaxWidth(), singleLine = true, keyboardOptions = KeyboardOptions(keyboardType = KeyboardType.Password, autoCorrectEnabled = false),
            visualTransformation = PasswordVisualTransformation(),
            label = { Text(if (subscription) "HTTPS URL" else "lyris:// · JSON") })
        Row {
            IconButton(onClick = {
                model.paste()?.let { value = it }
                accepted = false
            }) { Icon(Icons.Rounded.ContentPaste, t("粘贴", "Paste")) }
            if (!subscription && source == "import") {
                IconButton(onClick = { openPicker(false) }) {
                    Icon(Icons.Rounded.FolderOpen, t("打开文件", "Open file"))
                }
                IconButton(onClick = { openPicker(true) }) {
                    Icon(Icons.Rounded.QrCode, t("从图片识别二维码", "Read QR from image"))
                }
            } else if (subscription && p.subscription.isNotBlank()) {
                TextButton(onClick = { model.save(false, completed = dismiss) { it.copy(subscription = "") } }) {
                    Text(t("忘记网址", "Forget URL"))
                }
            }
        }
        OutlinedTextField(group, { if (it.length <= 64) group = it }, Modifier.fillMaxWidth(),
            label = { Text(t("分组（可选）", "Group (optional)")) }, singleLine = true)
        if (!preview.isNullOrBlank()) {
            if (!subscription && !isInvitation(input.trim())) {
                val count = preview.count { it == '\n' } + 1
                Subhead(t("将导入 $count 个节点", "$count nodes to import"))
            }
            Text(preview)
        }
        else if (value.isNotBlank() && prepared?.first == value) Hint(t("无法识别此格式", "Unrecognized format"), true)
        Hint(t("仅导入节点。同名凭据会被替换，留空可保留原分组。",
            "Imports nodes only. Matching credentials are replaced. Leave the group blank to keep existing groups."))
        if (!subscription && isInvitation(input.trim())) {
            Hint(t("确认后将连接上方服务器领取凭据。", "Confirmation contacts the server above to enroll."))
        }
        Row(Modifier.fillMaxWidth().toggleable(accepted, role = Role.Checkbox) { accepted = it },
            verticalAlignment = Alignment.CenterVertically) {
            Checkbox(accepted, null, Modifier.size(48.dp))
            Text(t("我信任此来源", "I trust this source"))
        }
    }
}
