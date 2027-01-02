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
import kotlinx.coroutines.*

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
    isChain: Boolean = false, groupLabel: String = "",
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
        Row(Modifier.fillMaxWidth().padding(start = 14.dp, end = 4.dp, top = 12.dp, bottom = 12.dp),
            verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(10.dp)) {
            if (picking) Checkbox(checked, null)
            else Box(Modifier.size(36.dp).background(
                if (selected) colors.primary else colors.surfaceContainerHigh, RoundedCornerShape(12.dp)),
                contentAlignment = Alignment.Center) {
                Icon(when {
                    selected -> Icons.Rounded.Check
                    isChain -> Ink.link
                    else -> Icons.Rounded.Dns
                }, if (selected) t("已选中", "Selected") else null, Modifier.size(19.dp),
                    tint = if (selected) colors.onPrimary else colors.onSurfaceVariant)
            }
            Column(Modifier.weight(1f), verticalArrangement = Arrangement.spacedBy(3.dp)) {
                Text(title, fontWeight = FontWeight.SemiBold, fontSize = 16.sp,
                    maxLines = 1, overflow = TextOverflow.Ellipsis)
                Text(secondary, color = colors.onSurfaceVariant, fontSize = 12.5.sp, lineHeight = 17.sp,
                    maxLines = if (isChain) 2 else 1, overflow = TextOverflow.Ellipsis)
                if (groupLabel.isNotBlank()) Text(groupLabel, color = colors.onSurfaceVariant,
                    style = MaterialTheme.typography.labelSmall, maxLines = 1, overflow = TextOverflow.Ellipsis)
            }
            if (!picking) {
                BadgePill(tag, if (selected) colors.primary else colors.onSurfaceVariant,
                    if (selected) colors.primaryContainer else colors.surfaceContainerHigh)
                Box {
                    var expanded by remember { mutableStateOf(false) }
                    IconButton(onClick = { expanded = true }) {
                        Icon(Icons.Rounded.MoreVert, t("管理 $title", "Manage $title"), tint = colors.onSurfaceVariant)
                    }
                    LyrisMenu(expanded, { expanded = false }) {
                        LyrisMenuItem(Ink.edit, t("编辑", "Edit")) { expanded = false; edit() }
                        LyrisMenuItem(Ink.copy, t("复制", "Copy")) { expanded = false; copy() }
                        LyrisMenuDivider()
                        LyrisMenuItem(Ink.delete, t("删除", "Delete")) { expanded = false; delete() }
                    }
                }
            }
        }
    }
}

@Composable private fun ActiveTest(p: Profile, model: AppModel, busy: Boolean) {
    val chain = p.chain
    val node = p.nodes.firstOrNull() ?: return
    val scope = rememberCoroutineScope()
    var checking by remember { mutableStateOf(false) }
    var result by remember { mutableStateOf<Long?>(null) }
    val elapsed = result
    val caption = when {
        checking -> t("测试中", "Testing")
        elapsed == null -> if (chain == null) t("测延迟", "Latency") else t("测链路", "Test chain")
        elapsed < 0 -> t("重试", "Retry")
        else -> "$elapsed ms"
    }
    FilledTonalButton(onClick = {
        checking = true
        scope.launch {
            try {
                if (chain == null) {
                    result = model.native.probe(node, p).rttMs
                } else {
                    val report = model.native.probeChain(chain.hops, p)
                    result = if (report.status == "ok") report.setupMs else -1L
                    if (report.status != "ok") {
                        val stage = report.stage
                        val link = chain.hops.drop(stage - 1).take(2).joinToString(" → ")
                        val reason = when (report.status) {
                            "timeout" -> "连接超时"
                            "refused" -> "转发被拒绝"
                            else -> "测试失败"
                        }
                        model.message("第 ${stage} 跳$reason · $link", "Hop $stage failed · $link")
                    }
                }
            } catch (e: CancellationException) {
                throw e
            } catch (_: Exception) {
                result = -1L
                model.message("当前连接测试失败", "Connection test failed")
            } finally {
                checking = false
            }
        }
    }, enabled = !checking && !busy, modifier = Modifier.testTag("active-test"),
        contentPadding = PaddingValues(horizontal = 12.dp, vertical = 7.dp)) {
        if (checking) CircularProgressIndicator(Modifier.size(15.dp), strokeWidth = 2.dp)
        else Icon(Ink.speed, if (chain == null) t("当前节点延迟", "Node latency") else t("链路建连耗时", "Chain setup time"),
            Modifier.size(17.dp))
        Spacer(Modifier.width(5.dp))
        Text(caption, fontSize = 13.sp, maxLines = 1)
    }
}

@Composable private fun ConnectionCard(
    p: Profile, model: AppModel, state: EngineState, busy: Boolean, toggle: () -> Unit,
) {
    val recovery = state.problem == "recover"
    val action = when {
        recovery -> t("紧急恢复", "Recover")
        state.running -> t("断开", "Disconnect")
        state.phase == Phase.STARTING -> t("取消", "Cancel")
        else -> t("连接", "Connect")
    }
    val color by animateColorAsState(when {
        recovery -> colors.error
        state.running -> goodColor
        else -> colors.primary
    }, label = "power")
    val name = if (recovery) action else p.chain?.name ?: p.nodes.firstOrNull()?.name ?: action
    Surface(Modifier.fillMaxWidth().testTag("node-controls"), shape = RoundedCornerShape(24.dp),
        color = lerp(colors.surfaceContainerLow, color, if (isDarkSurface) .13f else .065f),
        border = BorderStroke(1.dp, color.copy(alpha = .22f))) {
        Row(Modifier.padding(horizontal = 15.dp, vertical = 13.dp),
            verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(10.dp)) {
            Column(Modifier.weight(1f), verticalArrangement = Arrangement.spacedBy(5.dp)) {
                Row(verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(6.dp)) {
                    StatusDot(if (state.running) color else colors.outline, active = state.running)
                    val mode = if (p.root) "Root" else if (p.vpn) "VPN" else label("local_mode")
                    Text(label(state.phase.name) + " · " + mode, style = MaterialTheme.typography.labelMedium,
                        color = if (state.running) color else colors.onSurfaceVariant, maxLines = 1)
                }
                Text(name, fontWeight = FontWeight.SemiBold, fontSize = 17.sp, maxLines = 1,
                    overflow = TextOverflow.Ellipsis)
            }
            if (state.running && !recovery && p.nodes.isNotEmpty()) {
                key(p.nodes, p.chain, p.preset, p.custom, model.probeGeneration) {
                    ActiveTest(p, model, busy)
                }
            }
            FilledIconButton(onClick = toggle, enabled = !busy && state.phase != Phase.STOPPING,
                modifier = Modifier.size(54.dp).testTag("power"), shape = CircleShape,
                colors = IconButtonDefaults.filledIconButtonColors(containerColor = color,
                    contentColor = if (state.running && !recovery) colors.surfaceContainerLow else if (recovery) colors.onError else colors.onPrimary)) {
                if (state.busy) CircularProgressIndicator(Modifier.size(24.dp), strokeWidth = 2.dp)
                else Icon(if (recovery) Icons.Rounded.RestartAlt else Ink.power, action, Modifier.size(27.dp))
            }
        }
    }
}

@Composable fun Nodes(
    p: Profile, model: AppModel, state: EngineState, busy: Boolean, toggle: () -> Unit,
    show: (String) -> Unit, buildChain: (List<String>) -> Unit,
) {
    var edit by remember { mutableStateOf<Node?>(null) }
    var share by remember { mutableStateOf<Node?>(null) }
    var chainShare by remember { mutableStateOf<NodeChain?>(null) }
    var deleteChain by remember { mutableStateOf<NodeChain?>(null) }
    var switchTo by remember { mutableStateOf<Node?>(null) }
    var remove by remember { mutableStateOf(emptySet<String>()) }
    // Kotlin's plus/minus preserve insertion order. The chain editor starts
    // with the first node the user chose as entry, including across searches.
    var check by remember(p.nodes) { mutableStateOf(emptySet<String>()) }
    var filter by remember { mutableStateOf("") }
    var group by remember { mutableStateOf<String?>(null) }
    var more by remember { mutableStateOf(false) }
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
    fun selectOne(n: Node) {
        if (check.isNotEmpty()) check = if (n.name in check) check - n.name else check + n.name
        else if (p.chain != null) switchTo = n
        else if (p.nodes.firstOrNull() !== n) model.save { it.selected(n) }
    }
    BackHandler(enabled = check.isNotEmpty() && remove.isEmpty()) { check = emptySet() }
    val empty = p.nodes.isEmpty() && !state.running && state.problem.isBlank()
    BoxWithConstraints(Modifier.fillMaxSize()) {
        val compact = maxHeight < 520.dp
        val controlsVisible = !empty && check.isEmpty() && !(compact && androidx.compose.foundation.layout.WindowInsets.ime.getBottom(androidx.compose.ui.platform.LocalDensity.current) > 0)
        Column(Modifier.fillMaxSize()) {
            Row(Modifier.fillMaxWidth().padding(top = if (compact) 0.dp else 8.dp, bottom = 8.dp),
                verticalAlignment = Alignment.CenterVertically) {
                Text(t("代理节点", "Proxy nodes"), fontSize = if (compact) 21.sp else 27.sp,
                    fontWeight = FontWeight.SemiBold, letterSpacing = (-0.5).sp,
                    modifier = Modifier.weight(1f).padding(start = 4.dp), maxLines = 1, overflow = TextOverflow.Ellipsis)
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
                        LyrisMenuItem(
                            Ink.link,
                            t("添加链式代理", "Add chain proxy"),
                            accent = true,
                        ) {
                            more = false
                            buildChain(listOf("", ""))
                        }
                        if (p.chains.isNotEmpty()) {
                            LyrisMenuItem(Icons.Rounded.AccountTree, t("管理链路", "Manage chains")) {
                                more = false
                                show("chains")
                            }
                        }
                    }
                }
            }
            if (controlsVisible) {
                ConnectionCard(p, model, state, busy, toggle)
                Spacer(Modifier.height(12.dp))
            }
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
                Spacer(Modifier.height(10.dp))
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
                    IconButton(onClick = { remove = check }) {
                        Icon(Icons.Rounded.Delete, t("删除所选", "Delete selected"), Modifier.size(20.dp), tint = colors.error)
                    }
                }
            }
            val list = androidx.compose.foundation.lazy.rememberLazyListState()
            LaunchedEffect(activeGroup, filter, p.activeChain, p.nodes.firstOrNull()?.name) { list.scrollToItem(0) }
            LazyColumn(
                Modifier.weight(1f).testTag("node-list"), state = list,
                contentPadding = PaddingValues(top = 2.dp, bottom = 14.dp),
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
                    val active = p.activeChain == chain.name
                    ProxyRow(chain.name, chain.path, t("${chain.hops.size} 跳", "${chain.hops.size} hops"), active, isChain = true,
                        click = {
                            if (active) show("chains") else model.save { it.activate(chain.name) }
                        }, copy = { chainShare = chain }, edit = { show("chain_edit:" + p.chains.indexOf(chain)) },
                        delete = { deleteChain = chain })
                }
                items(shown, key = { "node/" + it.name }) { n ->
                    val selected = p.chain == null && n === p.nodes.firstOrNull()
                    ProxyRow(n.name, n.address, if (n.transport == "quic") "UDP · QUIC" else label(n.transport), selected,
                        groupLabel = if (activeGroup == null && groups.size > 1) n.group else "",
                        picking = check.isNotEmpty(), checked = n.name in check,
                        longPress = { check = check + n.name }, click = { selectOne(n) },
                        copy = { share = n }, edit = { edit = n }, delete = { remove = setOf(n.name) })
                }
            }
        }
    }
    switchTo?.let { n ->
        Panel(t("切换到单节点", "Use one node"), { switchTo = null }, t("切换", "Switch"), {
            model.save(completed = { switchTo = null }) { it.useSingleNode(n) }
        }) {
            Hint(t("停用当前链路并首选 ${n.name}。", "Disable this chain and prefer ${n.name}."))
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
    val file = rememberLauncherForActivityResult(ActivityResultContracts.OpenDocument()) { uri ->
        if (uri != null) model.read(uri) { value = it }
        else if (source == "file") dismiss()
    }
    val image = rememberLauncherForActivityResult(ActivityResultContracts.GetContent()) { uri ->
        if (uri != null) model.read(uri, true) { value = it }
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
        !saving && !preview.isNullOrEmpty()) {
        if (subscription) Hint(t("仅手动拉取，服务器会看到你的网络地址。", "Updates only on request. Your address is visible to the server."))
        OutlinedTextField(value, { if (it.length <= MAX_CONFIG) value = it },
            Modifier.fillMaxWidth(), singleLine = true, keyboardOptions = KeyboardOptions(keyboardType = KeyboardType.Password, autoCorrectEnabled = false),
            visualTransformation = PasswordVisualTransformation(),
            label = { Text(if (subscription) "HTTPS URL" else "lyris:// · JSON") })
        Row {
            IconButton(onClick = {
                model.paste()?.let { value = it }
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
    }
}
