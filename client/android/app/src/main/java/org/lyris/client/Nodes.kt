package org.lyris.client

import androidx.compose.animation.animateColorAsState
import androidx.compose.foundation.selection.selectable
import androidx.compose.foundation.selection.selectableGroup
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

@Composable internal fun SearchLine(text: String, prompt: String, change: (String) -> Unit) {
    BasicTextField(text, { change(it.take(256)) }, modifier = Modifier.fillMaxWidth()
        .lift(5).background(colors.surfaceContainerLow).heightIn(min = 50.dp),
        textStyle = MaterialTheme.typography.bodyLarge.copy(color = colors.onSurface),
        singleLine = true, cursorBrush = SolidColor(colors.primary), decorationBox = { field ->
            Row(Modifier.padding(start = 19.dp, end = 6.dp), verticalAlignment = Alignment.CenterVertically) {
                Icon(Ink.search, prompt, Modifier.size(19.dp), tint = colors.onSurfaceVariant)
                Spacer(Modifier.width(11.dp))
                Box(Modifier.weight(1f)) {
                    if (text.isEmpty()) Text(prompt, maxLines = 1, color = colors.onSurfaceVariant,
                        fontSize = 15.sp, overflow = TextOverflow.Ellipsis)
                    field()
                }
                if (text.isNotEmpty()) IconButton(onClick = { change("") }) {
                    Icon(Icons.Rounded.Clear, t("清空", "Clear"), Modifier.size(19.dp))
                }
            }
        })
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
    BoxWithConstraints(Modifier.fillMaxWidth().padding(top = 10.dp)) {
        val cell = if (tabs.size <= 3 && maxWidth / tabs.size >= 96.dp) maxWidth / tabs.size else 126.dp
        LazyRow(Modifier.selectableGroup()) {
            items(tabs) { (key, name, n) ->
                val active = current == key
                val background by animateColorAsState(if (active) colors.primaryContainer else Color.Transparent,
                    label = "group")
                Row(Modifier.width(cell).heightIn(min = 48.dp).clip(CircleShape)
                    .selectable(active, role = Role.Tab) { choose(key) }.padding(vertical = 3.dp)
                    .background(background, CircleShape).padding(horizontal = 9.dp),
                    horizontalArrangement = Arrangement.Center, verticalAlignment = Alignment.CenterVertically) {
                    val tint = if (active) colors.primary else colors.onSurfaceVariant
                    Text(name, Modifier.weight(1f, fill = false), color = tint, fontSize = 14.sp,
                        fontWeight = if (active) FontWeight.Medium else FontWeight.Normal,
                        maxLines = 1, overflow = TextOverflow.Ellipsis)
                    Text(" ($n)", color = tint, fontSize = 13.sp)
                }
            }
        }
    }
}

@OptIn(ExperimentalFoundationApi::class)
@Composable private fun ProxyRow(
    title: String, secondary: String, tag: String, selected: Boolean, probe: String? = null,
    picking: Boolean = false, checked: Boolean = false, longPress: (() -> Unit)? = null,
    click: () -> Unit, copy: () -> Unit, edit: () -> Unit, delete: () -> Unit,
) {
    Column(Modifier.fillMaxWidth().clip(RoundedCornerShape(20.dp))
        .combinedClickable(onClick = click, onLongClick = longPress)
        .padding(start = 13.dp, end = 2.dp, top = 13.dp, bottom = 3.dp)) {
        Row(verticalAlignment = Alignment.CenterVertically, modifier = Modifier.padding(end = 11.dp),
            horizontalArrangement = Arrangement.spacedBy(7.dp)) {
            Text(title, fontWeight = FontWeight.SemiBold, fontSize = 18.sp, lineHeight = 25.sp,
                maxLines = 1, overflow = TextOverflow.Ellipsis, modifier = Modifier.weight(1f, fill = false))
            if (selected) {
                Icon(Icons.Rounded.CheckCircle, t("已选中", "Selected"), Modifier.size(16.dp), tint = colors.primary)
            }
            if (probe != null) {
                Spacer(Modifier.width(3.dp))
                Text(probe, fontSize = 13.sp, color = if (probe.endsWith("ms")) colors.primary else colors.error)
            }
        }
        Text(secondary, color = colors.onSurfaceVariant, fontSize = 14.sp, lineHeight = 20.sp,
            maxLines = 2, overflow = TextOverflow.Ellipsis, modifier = Modifier.padding(end = 10.dp))
        Row(Modifier.fillMaxWidth(), verticalAlignment = Alignment.CenterVertically) {
            Text(tag, color = colors.primary, fontSize = 12.sp, lineHeight = 15.sp,
                modifier = Modifier.background(colors.primaryContainer, RoundedCornerShape(7.dp))
                    .padding(horizontal = 8.dp, vertical = 4.dp))
            Spacer(Modifier.weight(1f))
            if (picking) Box(Modifier.size(48.dp), contentAlignment = Alignment.Center) { Checkbox(checked, null) }
            else {
                IconButton(onClick = copy) { Icon(Ink.copy, t("复制 $title", "Copy $title"), Modifier.size(20.dp)) }
                IconButton(onClick = edit) { Icon(Ink.edit, t("编辑 $title", "Edit $title"), Modifier.size(20.dp)) }
                IconButton(onClick = delete) { Icon(Ink.delete, t("删除 $title", "Delete $title"), Modifier.size(20.dp)) }
            }
        }
    }
}

@Composable private fun QuickControls(
    state: EngineState, busy: Boolean, checking: Boolean, canTest: Boolean, probe: () -> Unit, toggle: () -> Unit,
) {
    val action = when {
        state.problem == "recover" -> t("紧急恢复", "Emergency recovery")
        state.running -> t("停止", "Stop")
        state.phase == Phase.STARTING -> t("取消", "Cancel")
        else -> t("启动", "Start")
    }
    Row(Modifier.lift(12).background(colors.surfaceContainerLow).padding(horizontal = 6.dp, vertical = 4.dp),
        verticalAlignment = Alignment.CenterVertically) {
        IconButton(onClick = probe, enabled = !checking && canTest && !busy, modifier = Modifier.width(62.dp).height(56.dp),
            colors = IconButtonDefaults.iconButtonColors(contentColor = colors.primary)) {
            if (checking) CircularProgressIndicator(Modifier.size(20.dp), strokeWidth = 2.dp)
            else Icon(Ink.speed, t("测试所列节点", "Probe listed nodes"), Modifier.size(24.dp))
        }
        Box(Modifier.width(1.dp).height(22.dp).background(colors.outlineVariant))
        IconButton(onClick = toggle, modifier = Modifier.width(62.dp).height(56.dp), enabled = !busy && state.phase != Phase.STOPPING,
            colors = IconButtonDefaults.iconButtonColors(contentColor = if (state.running) colors.error else colors.primary)) {
            if (state.busy) CircularProgressIndicator(Modifier.size(22.dp), strokeWidth = 2.dp)
            else Icon(if (state.running) Icons.Rounded.Stop else Ink.power, action, Modifier.size(25.dp))
        }
    }
}

@Composable fun Nodes(
    p: Profile, model: AppModel, state: EngineState, busy: Boolean, toggle: () -> Unit,
    overview: () -> Unit, show: (String) -> Unit,
) {
    var edit by remember { mutableStateOf<Node?>(null) }
    var share by remember { mutableStateOf<Node?>(null) }
    var chainShare by remember { mutableStateOf<NodeChain?>(null) }
    var deleteChain by remember { mutableStateOf<NodeChain?>(null) }
    var switchTo by remember { mutableStateOf<Node?>(null) }
    var remove by remember { mutableStateOf(emptySet<String>()) }
    var check by remember(p.nodes) { mutableStateOf(emptySet<String>()) }
    var filter by remember { mutableStateOf("") }
    var group by remember(p.nodes, p.chains) { mutableStateOf<String?>(null) }
    var more by remember { mutableStateOf(false) }
    val probes by model.probes.collectAsStateWithLifecycle()
    val groups = remember(p.nodes) { p.nodes.groupingBy { it.group }.eachCount() }
    val shown = remember(p.nodes, filter, group) {
        p.nodes.filter { (group == null || group == it.group) &&
            (it.name.contains(filter, true) || it.address.contains(filter, true) || it.group.contains(filter, true)) }
    }
    val chains = remember(p.chains, filter, group, check.isNotEmpty()) {
        if (check.isNotEmpty()) emptyList() else p.chains.filter { (group == null || group == "\u0000") &&
            (it.name.contains(filter, true) || it.path.contains(filter, true)) }
    }
    val scope = rememberCoroutineScope()
    var checking by remember { mutableStateOf(false) }
    fun probe() {
        checking = true
        scope.launch {
            try {
                val targets = if (check.isEmpty()) shown else p.nodes.filter { it.name in check }
                targets.chunked(3).forEach { batch ->
                    coroutineScope {
                        batch.forEach { node ->
                            launch {
                                val elapsed = runCatching { model.native.probe(node) }.getOrDefault(-1L)
                                ensureActive()
                                if (model.config.value?.nodes?.contains(node) == true) {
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
        else if (p.chain != null) switchTo = n
        else if (p.nodes.firstOrNull() !== n) model.save { it.selected(n) }
    }
    BackHandler(enabled = check.isNotEmpty() && remove.isEmpty()) { check = emptySet() }
    val empty = p.nodes.isEmpty() && p.mode != "direct" && !state.running && state.problem.isBlank()
    BoxWithConstraints(Modifier.fillMaxSize()) {
        val compact = maxHeight < 520.dp
        val controlsVisible = !empty && check.isEmpty()
        // Keep the scroll viewport above the controls, including at intermediate
        // scroll offsets. End padding alone only protects the final row.
        Column(Modifier.fillMaxSize().padding(bottom = if (controlsVisible) 76.dp else 0.dp)) {
            Row(Modifier.fillMaxWidth().padding(top = if (compact) 0.dp else 10.dp),
                verticalAlignment = Alignment.CenterVertically) {
                if (compact) Text(t("代理节点", "Proxy nodes"), fontSize = 21.sp, modifier = Modifier.weight(1f),
                    maxLines = 1, overflow = TextOverflow.Ellipsis)
                else Row(Modifier.weight(1f).heightIn(min = 48.dp).clip(CircleShape).clickable(onClick = overview)
                    .padding(start = 12.dp), verticalAlignment = Alignment.CenterVertically) {
                    Box(Modifier.size(7.dp).background(when {
                        state.problem.isNotBlank() -> colors.error
                        state.running -> colors.primary
                        else -> colors.outline.copy(alpha = .55f)
                    }, CircleShape))
                    Spacer(Modifier.width(8.dp))
                    val mode = if (p.root) "Root" else if (p.vpn) "VPN" else label("local_mode")
                    Text(label(state.phase.name) + "  ·  " + mode, fontSize = 13.sp,
                        color = colors.onSurfaceVariant, maxLines = 1, overflow = TextOverflow.Ellipsis,
                        modifier = Modifier.weight(1f, fill = false))
                    Icon(Icons.Rounded.ChevronRight, t("查看概览", "View overview"),
                        Modifier.size(16.dp), tint = colors.onSurfaceVariant)
                }
                RoundAction(Ink.add, t("添加节点", "Add node")) { show("import") }
                Spacer(Modifier.width(5.dp))
                Box {
                    RoundAction(Icons.Rounded.MoreVert, t("更多", "More")) { more = true }
                    DropdownMenu(more, { more = false }) {
                        for ((id, text) in listOf(
                            "paste" to t("从剪贴板导入", "Import from clipboard"),
                            "chains" to t("管理代理链", "Manage chains"),
                            "subscription" to t("更新订阅", "Update subscription"),
                            "diagnostics" to t("内核与诊断", "Core and diagnostics"),
                        )) {
                            DropdownMenuItem(text = { Text(text) }, leadingIcon = {
                                Icon(when (id) {
                                    "paste" -> Icons.Rounded.ContentPaste
                                    "chains" -> Ink.link
                                    "subscription" -> Icons.Rounded.Refresh
                                    else -> Ink.activity
                                }, null, Modifier.size(21.dp))
                            }, onClick = { more = false; show(id) })
                        }
                    }
                }
            }
            if (!compact) Text(t("代理节点", "Proxy nodes"), modifier = Modifier.padding(start = 12.dp, top = 2.dp, bottom = 15.dp),
                fontSize = 32.sp, lineHeight = 43.sp, letterSpacing = 0.sp, fontWeight = FontWeight.Normal)
            if (state.problem.isNotBlank()) {
                Hint(label(state.problem), true)
                Spacer(Modifier.height(8.dp))
            }
            if (p.nodes.isNotEmpty() || filter.isNotBlank()) {
                SearchLine(filter, t("搜索节点", "Search nodes")) { filter = it }
                if (check.isEmpty()) Groups(p, groups, group) { group = it }
            }
            if (check.isNotEmpty()) Row(verticalAlignment = Alignment.CenterVertically) {
                IconButton(onClick = { check = emptySet() }) {
                    Icon(Icons.Rounded.Close, t("取消选择", "Clear selection"))
                }
                Text("${check.size}")
                Spacer(Modifier.weight(1f))
                TextButton(onClick = { check = shown.map { it.name }.toSet() }) { Text(t("全选", "Select all")) }
                IconButton(onClick = ::probe, enabled = !checking && !busy) {
                    Icon(Ink.speed, t("测试所选节点", "Probe selected nodes"))
                }
                IconButton(onClick = { remove = check }) { Icon(Icons.Rounded.Delete, t("删除所选", "Delete selected")) }
            }
            LazyColumn(Modifier.weight(1f).testTag("node-list"),
                contentPadding = PaddingValues(top = 8.dp, bottom = 10.dp)) {
                if (p.nodes.isEmpty()) {
                    item {
                        Column(Modifier.fillMaxWidth().padding(horizontal = 16.dp, vertical = if (compact) 16.dp else 58.dp),
                            horizontalAlignment = Alignment.CenterHorizontally) {
                            PaperPlane()
                            Spacer(Modifier.height(20.dp))
                            Text(t("添加第一个节点", "Add your first node"), fontSize = 21.sp, fontWeight = FontWeight.Medium)
                            Spacer(Modifier.height(9.dp))
                            Text(t("粘贴邀请或节点链接，也可以从文件导入",
                                "Paste a link or invitation, or import a file."),
                                textAlign = TextAlign.Center, color = colors.onSurfaceVariant, fontSize = 14.sp, lineHeight = 21.sp)
                            Spacer(Modifier.height(24.dp))
                            Button(onClick = { show("paste") }, modifier = Modifier.heightIn(min = 48.dp)) {
                                Icon(Icons.Rounded.ContentPaste, null, Modifier.size(18.dp))
                                Spacer(Modifier.width(9.dp))
                                Text(t("从剪贴板导入", "Import from clipboard"))
                            }
                            TextButton(onClick = { show("import") }) { Text(t("其他导入方式", "More import options")) }
                        }
                    }
                } else if (shown.isEmpty() && chains.isEmpty()) item {
                    Hint(t("没有匹配的节点", "No matching nodes"))
                }
                items(chains, key = { "chain/" + it.name }) { chain ->
                    val active = p.activeChain == chain.name
                    ProxyRow(chain.name, chain.path, "Chain", active,
                        click = {
                            if (!active) model.save { it.activate(chain.name) }
                            else show("chains")
                        }, copy = { chainShare = chain }, edit = { show("chain_edit:" + p.chains.indexOf(chain)) },
                        delete = { deleteChain = chain })
                }
                items(shown, key = { "node/" + it.name }) { n ->
                    val selected = p.chain == null && n === p.nodes.firstOrNull()
                    val probe = probes[n.name]?.let { if (it >= 0) "$it ms" else t("失败", "Failed") }
                    ProxyRow(n.name, n.address, label(n.transport), selected, probe,
                        picking = check.isNotEmpty(), checked = n.name in check,
                        longPress = { check = check + n.name }, click = { selectOne(n) },
                        copy = { share = n }, edit = { edit = n }, delete = { remove = setOf(n.name) })
                }
            }
        }
        if (controlsVisible) Box(Modifier.align(Alignment.BottomEnd).padding(end = 6.dp, bottom = 7.dp)
            .testTag("node-controls")) {
            QuickControls(state, busy, checking, shown.isNotEmpty(), ::probe, toggle)
        }
    }
    switchTo?.let { n ->
        Panel(t("切换到单节点", "Use one node"), { switchTo = null }, t("切换", "Switch"), {
            model.save { it.activate(null).selected(n) }
            switchTo = null
        }) {
            Hint(t("停用当前链路并首选 ${n.name}。若它不可用，将尝试其他单节点。",
                "Disable the active chain and prefer ${n.name}. The other individual nodes may be tried if it fails."))
        }
    }
    deleteChain?.let { chain ->
        if (p.activeChain == chain.name) Panel(t("链路正在使用", "Active chain"), { deleteChain = null }) {
            Hint(t("请先在链式代理中停用这条链路。", "Disable this chain in Proxy chains first."))
        } else Panel(t("删除链路", "Delete chain"), { deleteChain = null }, t("删除", "Delete"), {
            model.save { it.copy(chains = it.chains - chain) }
            deleteChain = null
        }) { Text(chain.path) }
    }
    chainShare?.let { chain ->
        Panel(t("复制链路顺序", "Copy chain path"), { chainShare = null }, t("复制", "Copy"), {
            model.ctx.getSystemService(ClipboardManager::class.java).setPrimaryClip(
                ClipData.newPlainText("Lyris", chain.path))
            chainShare = null
        }) {
            Text(chain.path)
            Hint(t("仅复制节点名称和顺序，不包含节点凭据。", "Copies the ordered node names. Credentials stay on this device."))
        }
    }
    edit?.let { n ->
        var name by remember { mutableStateOf(n.name) }
        var address by remember { mutableStateOf(n.address) }
        var group by remember { mutableStateOf(n.group) }
        var tls by remember { mutableStateOf(n.serverName) }
        var transport by remember { mutableStateOf(n.transport) }
        Panel(t("编辑节点", "Edit node"), { edit = null }, onApply = {
            model.save(completed = { edit = null }) {
                it.edited(n.name, n.edited(name.trim(), address.trim(), transport, group.trim(), tls.trim()))
            }
        }) {
            OutlinedTextField(name, { name = it }, label = { Text(t("名称", "Name")) }, singleLine = true)
            OutlinedTextField(group, { if (it.length <= 64) group = it }, label = { Text(t("分组", "Group")) }, singleLine = true)
            OutlinedTextField(address, { address = it }, label = { Text(t("地址和端口", "Host and port")) }, singleLine = true)
            OutlinedTextField(tls, { tls = it }, label = { Text(t("TLS 验证名称", "TLS server name")) }, singleLine = true)
            Choices(listOf("quic", "tcp", "auto"), transport) { transport = it }
            Hint(t("地址格式为主机名或 IP 加端口，IPv6 请加方括号。TLS 名称必须与服务证书匹配。", "Enter host:port or [IPv6]:port. The TLS name must match the server certificate."))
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
            model.save { it.copy(nodes = it.nodes.filterNot { n -> n.name in deleting }) }
            remove = emptySet()
            check = emptySet()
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

@Composable fun ImportPanel(p: Profile, model: AppModel, subscription: Boolean, saving: Boolean, dismiss: () -> Unit, paste: Boolean = false) {
    var value by remember { mutableStateOf(if (subscription) p.subscription else "") }
    LaunchedEffect(paste) { if (paste) value = model.paste().orEmpty() }
    var group by remember { mutableStateOf("") }
    var accepted by remember { mutableStateOf(false) }
    val file = rememberLauncherForActivityResult(ActivityResultContracts.OpenDocument()) { uri ->
        if (uri != null) model.read(uri) { value = it; accepted = false }
    }
    val image = rememberLauncherForActivityResult(ActivityResultContracts.GetContent()) { uri ->
        if (uri != null) model.read(uri, true) { value = it; accepted = false }
    }
    val input = value
    val prepared by produceState<Pair<String, String?>?>(null, input, subscription) {
        this.value = input to withContext(Dispatchers.Default) {
            runCatching {
                if (subscription) {
                    val uri = java.net.URI(input)
                    require(input.length <= 4096 && uri.scheme == "https" && uri.userInfo == null && uri.fragment == null)
                    uri.host
                } else if (input.trim().startsWith(INVITE_URI)) invitationAddress(input.trim())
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
            if (!subscription) {
                IconButton(onClick = { file.launch(arrayOf("application/json", "text/*", "application/octet-stream")) }) {
                    Icon(Icons.Rounded.FolderOpen, t("打开文件", "Open file"))
                }
                IconButton(onClick = { image.launch("image/*") }) {
                    Icon(Icons.Rounded.QrCode, t("从图片识别二维码", "Read QR from image"))
                }
            } else if (p.subscription.isNotBlank()) {
                TextButton(onClick = { model.save(false) { it.copy(subscription = "") }; dismiss() }) {
                    Text(t("忘记网址", "Forget URL"))
                }
            }
        }
        OutlinedTextField(group, { if (it.length <= 64) group = it }, Modifier.fillMaxWidth(),
            label = { Text(t("分组（可选）", "Group (optional)")) }, singleLine = true)
        if (!preview.isNullOrBlank()) {
            if (!subscription && !input.trim().startsWith(INVITE_URI)) {
                val count = preview.count { it == '\n' } + 1
                Subhead(t("将导入 $count 个节点", "$count nodes to import"))
            }
            Text(preview)
        }
        else if (value.isNotBlank() && prepared?.first == value) Hint(t("无法识别此格式", "Unrecognized format"), true)
        Hint(t("仅导入节点。将替换同名凭据。邀请需要连接上方服务器。", "Only nodes are imported. Matching credentials are replaced. Invitations contact the server shown above."))
        Row(verticalAlignment = Alignment.CenterVertically) {
            Checkbox(accepted, { accepted = it })
            Text(t("我信任此来源", "I trust this source"))
        }
    }
}
