package org.lyris.client

import android.content.ClipData
import android.content.ClipDescription
import android.content.ClipboardManager
import android.os.Build
import android.os.PersistableBundle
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

@Composable private fun GroupPill(label: String, count: Int, active: Boolean, click: () -> Unit) {
    Surface(onClick = click, shape = CircleShape,
        color = if (active) colors.primaryContainer else colors.surfaceContainerHigh,
        contentColor = if (active) colors.primary else colors.onSurfaceVariant) {
        Row(Modifier.padding(horizontal = 15.dp, vertical = 9.dp),
            verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(6.dp)) {
            Text(label, style = MaterialTheme.typography.labelLarge, maxLines = 1, overflow = TextOverflow.Ellipsis)
            Text("$count", style = MaterialTheme.typography.labelMedium)
        }
    }
}

@OptIn(ExperimentalFoundationApi::class)
@Composable private fun ProxyRow(
    title: String, secondary: String, tag: String, selected: Boolean, probe: String? = null,
    picking: Boolean = false, checked: Boolean = false, longPress: (() -> Unit)? = null,
    click: () -> Unit, copy: () -> Unit, edit: () -> Unit, delete: () -> Unit,
) {
    val indicator = if (selected) colors.primary else Color.Transparent
    Row(Modifier.fillMaxWidth().combinedClickable(onClick = click, onLongClick = longPress)
        .padding(vertical = 14.dp), verticalAlignment = Alignment.CenterVertically) {
        Box(Modifier.width(4.dp).height(52.dp).background(indicator, CircleShape))
        Spacer(Modifier.width(10.dp))
        Column(Modifier.weight(1f), verticalArrangement = Arrangement.spacedBy(4.dp)) {
            Row(verticalAlignment = Alignment.CenterVertically) {
                Text(title, fontWeight = FontWeight.SemiBold, fontSize = 17.sp,
                    color = if (selected) colors.primary else colors.onSurface,
                    maxLines = 1, overflow = TextOverflow.Ellipsis, modifier = Modifier.weight(1f, fill = false))
                if (selected) {
                    Spacer(Modifier.width(6.dp))
                    Icon(Icons.Rounded.CheckCircle, t("已选中", "Selected"), Modifier.size(15.dp), tint = colors.primary)
                }
            }
            Text(secondary, color = colors.onSurfaceVariant, style = MaterialTheme.typography.bodySmall,
                maxLines = 2, overflow = TextOverflow.Ellipsis)
            Row(verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(8.dp)) {
                Text(tag, color = colors.primary, fontWeight = FontWeight.SemiBold,
                    style = MaterialTheme.typography.labelSmall,
                    modifier = Modifier.background(colors.primaryContainer, RoundedCornerShape(5.dp))
                        .padding(horizontal = 7.dp, vertical = 2.dp))
                if (probe != null) Text(probe, style = MaterialTheme.typography.labelMedium,
                    color = if (probe.endsWith("ms")) colors.primary else colors.error)
            }
        }
        if (picking) Checkbox(checked, null)
        else {
            IconButton(onClick = copy) {
                Icon(Icons.Rounded.ContentCopy, t("复制 $title", "Copy $title"), Modifier.size(19.dp), tint = colors.onSurfaceVariant)
            }
            IconButton(onClick = edit) {
                Icon(Icons.Rounded.Edit, t("编辑 $title", "Edit $title"), Modifier.size(20.dp), tint = colors.onSurfaceVariant)
            }
            IconButton(onClick = delete) {
                Icon(Icons.Rounded.DeleteOutline, t("删除 $title", "Delete $title"), Modifier.size(21.dp), tint = colors.onSurfaceVariant)
            }
        }
    }
    HorizontalDivider(color = colors.outlineVariant.copy(alpha = .7f))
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
    val chains = remember(p.chains, filter, group) {
        p.chains.filter { (group == null || group == "\u0000") &&
            (it.name.contains(filter, true) || it.path.contains(filter, true)) }
    }
    val scope = rememberCoroutineScope()
    var checking by remember { mutableStateOf(false) }
    fun probe() {
        checking = true
        scope.launch {
            try {
                shown.filter { it.name in check || check.isEmpty() }.chunked(3).forEach { batch ->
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
    Column(Modifier.fillMaxSize()) {
        Heading(t("代理节点", "Proxy nodes")) {
            FilledIconButton(onClick = { show("import") }) { Icon(Icons.Rounded.Add, t("添加节点", "Add node")) }
            Box {
                FilledTonalIconButton(onClick = { more = true }, colors = IconButtonDefaults.filledTonalIconButtonColors(
                    containerColor = colors.surfaceContainerHigh, contentColor = colors.onSurface)) {
                    Icon(Icons.Rounded.MoreHoriz, t("更多", "More"))
                }
                DropdownMenu(more, { more = false }) {
                    for ((id, text) in listOf(
                        "paste" to t("从剪贴板导入", "Import from clipboard"),
                        "subscription" to t("更新订阅", "Update subscription"),
                        "chains" to t("管理代理链", "Manage chains"),
                        "diagnostics" to t("内核与诊断", "Core and diagnostics"),
                    )) {
                        DropdownMenuItem(text = { Text(text) }, onClick = { more = false; show(id) })
                    }
                }
            }
        }
        val prompt = t("搜索节点、分组或地址", "Search nodes, groups or hosts")
        BasicTextField(filter, { filter = it.take(256) }, modifier = Modifier.fillMaxWidth()
            .background(colors.surfaceContainerHigh, CircleShape).heightIn(min = 48.dp),
            textStyle = MaterialTheme.typography.bodyLarge.copy(color = colors.onSurface),
            singleLine = true, cursorBrush = SolidColor(colors.primary), decorationBox = { field ->
                Row(Modifier.padding(start = 16.dp), verticalAlignment = Alignment.CenterVertically) {
                    Icon(Icons.Rounded.Search, prompt, Modifier.size(21.dp), tint = colors.onSurfaceVariant)
                    Spacer(Modifier.width(10.dp))
                    Box(Modifier.weight(1f)) {
                        if (filter.isEmpty()) Text(prompt, maxLines = 1, color = colors.onSurfaceVariant, overflow = TextOverflow.Ellipsis)
                        field()
                    }
                    if (filter.isNotEmpty()) IconButton(onClick = { filter = "" }) {
                        Icon(Icons.Rounded.Clear, t("清空", "Clear"))
                    }
                }
            })
        LazyRow(horizontalArrangement = Arrangement.spacedBy(8.dp), verticalAlignment = Alignment.CenterVertically,
            contentPadding = PaddingValues(vertical = 6.dp)) {
            item { GroupPill(t("全部", "All"), p.nodes.size + p.chains.size, group == null) { group = null } }
            if (p.chains.isNotEmpty()) item {
                GroupPill(t("链路", "Chains"), p.chains.size, group == "\u0000") { group = "\u0000" }
            }
            if (groups.size > 1 || groups.keys.any { it.isNotBlank() }) {
                groups.forEach { (key, n) ->
                    item { GroupPill(key.ifBlank { t("未分组", "Ungrouped") }, n, key == group) { group = key } }
                }
            }
            item {
                TextButton(onClick = { show("chains") }) {
                    Icon(Icons.Rounded.Link, null, Modifier.size(18.dp))
                    Spacer(Modifier.width(6.dp))
                    Text(t("链式代理", "Proxy chains"))
                }
            }
        }
        if (check.isNotEmpty()) Row(verticalAlignment = Alignment.CenterVertically) {
            TextButton(onClick = { check = emptySet() }) { Text(t("取消选择", "Clear")) }
            Text("${check.size}")
            Spacer(Modifier.weight(1f))
            TextButton(onClick = { check = shown.map { it.name }.toSet() }) { Text(t("全选", "Select all")) }
            IconButton(onClick = { remove = check }) { Icon(Icons.Rounded.Delete, t("删除所选", "Delete selected")) }
        }
        LazyColumn(Modifier.weight(1f), contentPadding = PaddingValues(bottom = 20.dp)) {
            if (p.nodes.isEmpty()) {
                item {
                    Column(Modifier.fillMaxWidth().padding(horizontal = 20.dp, vertical = 56.dp),
                        horizontalAlignment = Alignment.CenterHorizontally, verticalArrangement = Arrangement.spacedBy(14.dp)) {
                        Surface(shape = CircleShape, color = colors.primaryContainer) {
                            Icon(Icons.Rounded.Public, null, Modifier.padding(19.dp).size(34.dp), tint = colors.primary)
                        }
                        Text(t("添加一个可信节点", "Add a trusted node"), style = MaterialTheme.typography.titleLarge)
                        Text(t("粘贴一次性邀请、节点链接，或导入二维码图片和客户端配置。",
                            "Use an invitation, a node link, a QR image or a client file."),
                            textAlign = TextAlign.Center, color = colors.onSurfaceVariant)
                        FilledTonalButton(onClick = { show("paste") }) {
                            Icon(Icons.Rounded.ContentPaste, null, Modifier.size(18.dp))
                            Spacer(Modifier.width(8.dp))
                            Text(t("从剪贴板导入", "Import from clipboard"))
                        }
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
        Row(Modifier.fillMaxWidth().padding(vertical = 12.dp), verticalAlignment = Alignment.CenterVertically,
            horizontalArrangement = Arrangement.spacedBy(12.dp)) {
            Column(Modifier.weight(1f).clickable(onClick = overview).padding(vertical = 4.dp)) {
                Text(label(state.phase.name), fontWeight = FontWeight.SemiBold,
                    color = if (state.problem.isNotBlank()) colors.error else colors.onSurface)
                Text(if (state.problem.isNotBlank()) label(state.problem) else
                    (if (p.root) "Root · TPROXY" else if (p.vpn) "VPN" else label("local_mode")) + " · " + label(p.mode),
                    color = colors.onSurfaceVariant, style = MaterialTheme.typography.bodySmall)
            }
            FilledTonalIconButton(onClick = { probe() },
                enabled = !checking && shown.isNotEmpty() && !busy, modifier = Modifier.size(48.dp)) {
                if (checking) CircularProgressIndicator(Modifier.size(20.dp), strokeWidth = 2.dp)
                else Icon(Icons.Rounded.Speed, t("测试所列节点", "Probe listed nodes"))
            }
            val action = when {
                state.problem == "recover" -> t("紧急恢复", "Emergency recovery")
                state.running -> t("停止", "Stop")
                state.phase == Phase.STARTING -> t("取消", "Cancel")
                else -> t("启动", "Start")
            }
            FilledIconButton(onClick = toggle, modifier = Modifier.size(62.dp),
                enabled = !busy && state.phase != Phase.STOPPING,
                colors = IconButtonDefaults.filledIconButtonColors(containerColor = if (state.running) colors.error else colors.primary)) {
                if (state.busy) CircularProgressIndicator(Modifier.size(24.dp), color = colors.onPrimary)
                else Icon(if (state.running) Icons.Rounded.Stop else Icons.Rounded.PowerSettingsNew,
                    action, Modifier.size(31.dp))
            }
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
