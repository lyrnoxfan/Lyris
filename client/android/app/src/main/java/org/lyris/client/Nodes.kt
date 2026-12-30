package org.lyris.client

import android.content.ClipData
import android.content.ClipDescription
import android.content.ClipboardManager
import android.os.Build
import android.os.PersistableBundle
import androidx.activity.compose.rememberLauncherForActivityResult
import androidx.activity.result.contract.ActivityResultContracts
import androidx.compose.foundation.Image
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

@Composable fun Nodes(p: Profile, model: AppModel, busy: Boolean, show: (String) -> Unit) {
    var edit by remember { mutableStateOf<Node?>(null) }
    var share by remember { mutableStateOf<Node?>(null) }
    var remove by remember { mutableStateOf(emptySet<String>()) }
    var check by remember { mutableStateOf(emptySet<String>()) }
    var filter by remember { mutableStateOf("") }
    val probes by model.probes.collectAsStateWithLifecycle()
    val shown = p.nodes.filter { it.name.contains(filter, true) || it.group.contains(filter, true) }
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
                                model.probes.update { it + (node.name to elapsed) }
                            }
                        }
                    }
                }
            } finally {
                checking = false
            }
        }
    }
    LazyColumn(Modifier.fillMaxSize(), contentPadding = PaddingValues(bottom = 24.dp)) {
        item {
            Heading(t("节点", "Nodes")) {
                IconButton(onClick = { show("subscription") }) {
                    Icon(Icons.Rounded.RssFeed, t("订阅", "Subscription"))
                }
                FilledIconButton(onClick = { show("import") }) { Icon(Icons.Rounded.Add, t("添加", "Add")) }
            }
        }
        if (p.nodes.isEmpty()) item {
            Spacer(Modifier.height(72.dp))
            Column(Modifier.fillMaxWidth().padding(horizontal = 16.dp),
                horizontalAlignment = Alignment.CenterHorizontally, verticalArrangement = Arrangement.spacedBy(14.dp)) {
                Surface(shape = RoundedCornerShape(30.dp), color = colors.primaryContainer) {
                    Icon(Icons.Rounded.Public, null, Modifier.padding(22.dp).size(44.dp), tint = colors.primary)
                }
                Text(t("添加一个可信节点", "Add a trusted node"), style = MaterialTheme.typography.titleLarge)
                Text(t("导入管理员提供的一次性邀请、节点链接或配置文件。", "Use a one-time invitation, a node link or a client file from your server administrator."),
                    textAlign = TextAlign.Center, color = colors.onSurfaceVariant)
                Button(onClick = { show("import") }) { Text(t("导入节点", "Import node")) }
            }
        } else {
            item {
                Hint(t("首选节点不可用时，将按列表顺序尝试其他节点。", "If the preferred node is unavailable, the others are tried in order."))
                Spacer(Modifier.height(12.dp))
                OutlinedTextField(filter, { filter = it }, Modifier.fillMaxWidth(),
                    placeholder = { Text(t("搜索节点或分组", "Search nodes or groups")) }, singleLine = true,
                    leadingIcon = { Icon(Icons.Rounded.Search, null) }, shape = RoundedCornerShape(20.dp))
                Row(verticalAlignment = Alignment.CenterVertically) {
                    TextButton(onClick = { probe() }, enabled = !checking && shown.isNotEmpty() && !busy) {
                        Text(if (checking) t("测试中", "Testing…") else t("测试连接", "Probe"))
                    }
                    Spacer(Modifier.weight(1f))
                    if (check.isNotEmpty()) {
                        TextButton(onClick = { check = emptySet() }) { Text(t("取消选择", "Clear")) }
                        IconButton(onClick = { remove = check }) {
                            Icon(Icons.Rounded.Delete, t("删除所选", "Delete selected"))
                        }
                    } else TextButton(onClick = { check = shown.map { it.name }.toSet() }) {
                        Text(t("全选", "Select all"))
                    }
                }
            }
            items(shown, key = { it.name }) { n ->
                val selected = n === p.nodes.firstOrNull()
                val probe = probes[n.name]?.let { if (it >= 0) "$it ms" else t("失败", "Failed") }
                Option(if (selected) Icons.Rounded.CheckCircle else Icons.Rounded.Dns, n.name,
                    listOfNotNull(n.group.takeIf { it.isNotEmpty() }, n.address, label(n.transport), probe)
                        .joinToString(" · "), selected, trailing = {
                        if (check.isNotEmpty()) Checkbox(n.name in check, null)
                        else IconButton(onClick = { edit = n }) { Icon(Icons.Rounded.MoreVert, t("编辑", "Edit")) }
                    }) {
                    if (check.isNotEmpty()) check = if (n.name in check) check - n.name else check + n.name
                    else if (!selected) model.save { it.selected(n) }
                }
                HorizontalDivider()
            }
        }
    }
    edit?.let { n ->
        var name by remember { mutableStateOf(n.name) }
        var address by remember { mutableStateOf(n.address) }
        var group by remember { mutableStateOf(n.group) }
        var transport by remember { mutableStateOf(n.transport) }
        Panel(t("编辑节点", "Edit node"), { edit = null }, onApply = {
            model.save { it.copy(nodes = it.nodes.map { v ->
                if (v.name == n.name) n.edited(name.trim(), address.trim(), transport, group.trim()) else v
            }) }
            edit = null
        }) {
            OutlinedTextField(name, { name = it }, label = { Text(t("名称", "Name")) }, singleLine = true)
            OutlinedTextField(group, { if (it.length <= 64) group = it }, label = { Text(t("分组", "Group")) }, singleLine = true)
            OutlinedTextField(address, { address = it }, label = { Text(t("地址和端口", "Host and port")) }, singleLine = true)
            Choices(listOf("quic", "tcp", "auto"), transport) { transport = it }
            Hint(t("更换地址不会更改证书验证使用的服务名称。", "Changing the address preserves the verified TLS name."))
            Option(Icons.Rounded.QrCode, t("分享凭据", "Share credentials")) { edit = null; share = n }
            Option(Icons.Rounded.DeleteOutline, t("删除节点", "Remove node")) { edit = null; remove = setOf(n.name) }
        }
    }
    if (remove.isNotEmpty()) Panel(t("删除节点", "Delete nodes"), { remove = emptySet() },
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

@Composable fun ImportPanel(p: Profile, model: AppModel, subscription: Boolean, saving: Boolean, dismiss: () -> Unit) {
    var value by remember { mutableStateOf(if (subscription) p.subscription else "") }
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
                else parseNodes(input).take(3).joinToString("\n") { it.name + "  " + it.address }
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
                val clip = model.ctx.getSystemService(ClipboardManager::class.java).primaryClip
                val text = clip?.takeIf { it.itemCount > 0 }?.getItemAt(0)?.text?.toString()
                if (text != null && text.length <= MAX_CONFIG) value = text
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
        if (!preview.isNullOrBlank()) Text(preview)
        else if (value.isNotBlank() && prepared?.first == value) Hint(t("无法识别此格式", "Unrecognized format"), true)
        Hint(t("仅导入节点。将替换同名凭据。邀请需要连接上方服务器。", "Only nodes are imported. Matching credentials are replaced. Invitations contact the server shown above."))
        Row(verticalAlignment = Alignment.CenterVertically) {
            Checkbox(accepted, { accepted = it })
            Text(t("我信任此来源", "I trust this source"))
        }
    }
}
