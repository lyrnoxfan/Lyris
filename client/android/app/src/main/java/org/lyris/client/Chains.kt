package org.lyris.client

import androidx.activity.compose.BackHandler
import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.ui.unit.sp
import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.*
import androidx.compose.foundation.verticalScroll
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.lazy.items
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.automirrored.rounded.ArrowBack
import androidx.compose.material.icons.rounded.*
import androidx.compose.material3.*
import androidx.compose.runtime.*
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp

@Composable internal fun ChainManager(
    p: Profile, model: AppModel, saving: Boolean, snack: SnackbarHostState, initial: NodeChain?,
    draft: List<String>?, close: () -> Unit,
) {
    var editor by remember { mutableStateOf(if (draft != null) "" else initial?.name) }
    var picker by remember { mutableIntStateOf(-1) }
    var inserting by remember { mutableStateOf(false) }
    var name by remember { mutableStateOf(initial?.name.orEmpty()) }
    var hops by remember { mutableStateOf(draft ?: initial?.hops ?: listOf("", "")) }
    var deleting by remember { mutableStateOf<String?>(null) }
    val saved = p.chains.firstOrNull { it.name == editor }
    val active = p.chain
    val editorScroll = key(editor) { rememberScrollState() }
    var discard by remember { mutableStateOf(false) }
    val changed = name != saved?.name.orEmpty() || hops != (saved?.hops ?: draft ?: listOf("", ""))
    fun edit(item: NodeChain?) {
        name = item?.name ?: ""
        hops = item?.hops ?: listOf("", "")
        editor = name
    }
    fun finishEdit() {
        if (draft != null || initial != null) close() else editor = null
    }
    fun back() {
        when {
            picker >= 0 -> {
                inserting = false
                picker = -1
            }
            saving -> return
            editor != null && changed -> discard = true
            editor != null -> finishEdit()
            else -> close()
        }
    }
    BackHandler(onBack = ::back)
    val title = when {
        picker >= 0 -> t("选择节点", "Select node")
        editor == null -> t("链式代理", "Proxy chains")
        saved == null -> t("新建链路", "New chain")
        else -> t("编辑链路", "Edit chain")
    }
    val distinctEndpoints = remember(hops, p.nodes) {
        val members = hops.mapNotNull { hop -> p.nodes.find { it.name == hop } }
        members.indices.none { i -> members.take(i).any { it.sameEndpoint(members[i]) } }
    }
    val ready = distinctEndpoints && hops.all { hop -> p.nodes.any { it.name == hop } }
    val valid = ready && safeLabel(name.trim()) && (saved != null || p.chains.size < 64) &&
        (saved?.name == name.trim() || p.chains.none { it.name == name.trim() })
    fun commit(use: Boolean) {
        val previous = saved?.name
        val newName = name.trim()
        val members = hops.toList()
        model.save(completed = ::finishEdit) { it.saveChain(previous, NodeChain(newName, members), use) }
    }
    Scaffold(snackbarHost = { NoticeHost(snack) }) { insets ->
        Column(Modifier.padding(insets).consumeWindowInsets(insets).imePadding()
            .widthIn(max = 720.dp).fillMaxSize().padding(horizontal = 18.dp)) {
            Row(verticalAlignment = Alignment.CenterVertically, modifier = Modifier.padding(vertical = 10.dp)) {
                IconButton(onClick = ::back) { Icon(Icons.AutoMirrored.Rounded.ArrowBack, t("返回", "Back")) }
                Spacer(Modifier.width(4.dp))
                Text(title, fontSize = 22.sp, fontWeight = FontWeight.SemiBold, letterSpacing = (-0.4).sp,
                    modifier = Modifier.weight(1f))
                if (editor != null && picker < 0) {
                    val ctx = androidx.compose.ui.platform.LocalContext.current
                    IconButton(onClick = {
                        val text = name.trim() + "\n" + hops.filter { it.isNotBlank() }.joinToString(" → ")
                        runCatching {
                            ctx.getSystemService(android.content.ClipboardManager::class.java)
                                .setPrimaryClip(android.content.ClipData.newPlainText("chain", text))
                        }
                        model.message("已复制链路", "Chain copied")
                    }) { Icon(Icons.Rounded.ContentCopy, t("复制链路", "Copy chain")) }
                }
                if (saved != null && saved.name != active?.name && picker < 0) {
                    IconButton(onClick = { deleting = saved.name }) {
                        Icon(Ink.delete, t("删除链路", "Delete chain"), tint = colors.error)
                    }
                }
            }
            if (saving) LinearProgressIndicator(Modifier.fillMaxWidth())
            when {
                picker >= 0 -> {
                    var search by remember { mutableStateOf("") }
                    val slot = picker
                    val path = if (inserting) hops.toMutableList().apply { add(slot, "") } else hops
                    val occupied = path.filterIndexed { index, _ -> index != slot }
                    val selected = p.nodes.filter { it.name in occupied }
                    val matches = p.nodes.filter { it.name.contains(search, true) ||
                        it.group.contains(search, true) || it.address.contains(search, true) }
                    Subhead("${slot + 1} / ${path.size}    ${hopLabel(slot, path.size)}")
                    SearchLine(search, t("搜索节点、地址或分组", "Search names, addresses or groups")) { search = it }
                    Spacer(Modifier.height(10.dp))
                    Box(Modifier.padding(horizontal = 6.dp)) {
                        Hint(t("已用节点及同一端点不可重复选择。", "Each endpoint can appear only once."))
                    }
                    Spacer(Modifier.height(10.dp))
                    LazyColumn(Modifier.weight(1f), verticalArrangement = Arrangement.spacedBy(10.dp),
                        contentPadding = PaddingValues(bottom = 20.dp)) {
                        if (matches.isEmpty()) item { Hint(t("没有匹配的节点", "No matching nodes")) }
                        items(matches,
                            key = { it.name }) { candidate ->
                            val taken = selected.any { it.sameEndpoint(candidate) }
                            val chosen = candidate.name == path[slot]
                            SectionCard(
                                shape = RoundedCornerShape(18.dp),
                                highlighted = chosen,
                                color = if (taken) colors.surfaceContainerHigh.copy(alpha = 0.55f) else colors.surfaceContainerLow,
                            ) {
                                Option(if (taken) Icons.Rounded.Lock else Icons.Rounded.Dns,
                                    candidate.name, listOfNotNull(candidate.group.takeIf { it.isNotBlank() },
                                        hopTransport(candidate, slot), candidate.address, if (taken) t("已使用", "In use") else null).joinToString(" · "),
                                    selected = chosen, inCard = true, onClick = if (taken) null else {
                                        {
                                            hops = path.toMutableList().apply { this[slot] = candidate.name }
                                            inserting = false
                                            picker = -1
                                        }
                                    })
                            }
                        }
                    }
                }
                editor != null -> {
                    Column(Modifier.weight(1f).verticalScroll(editorScroll),
                        verticalArrangement = Arrangement.spacedBy(12.dp)) {
                        OutlinedTextField(name, { if (it.length <= 64) name = it },
                            modifier = Modifier.fillMaxWidth(), singleLine = true,
                            shape = RoundedCornerShape(18.dp),
                            label = { Text(t("链路名称", "Chain name")) },
                            placeholder = { Text(t("例如：日常浏览", "e.g. Everyday browsing")) },
                            leadingIcon = { Icon(Ink.link, null) })
                        if (name.trim() != saved?.name && p.chains.any { it.name == name.trim() }) {
                            Hint(t("名称已存在", "Name already in use"), true)
                        }
                        if (saved == null && p.chains.size >= 64) {
                            Hint(t("已达到 64 条链路上限。", "The limit is 64 chains."), true)
                        }
                        if (p.nodes.size < 2) Hint(t("请先导入两个不同的节点。", "Import two different nodes first."))
                        Row(Modifier.fillMaxWidth(), verticalAlignment = Alignment.CenterVertically) {
                            Text(t("转发顺序", "Route"), fontWeight = FontWeight.SemiBold,
                                modifier = Modifier.weight(1f).padding(start = 4.dp))
                            BadgePill(t("${hops.size} 跳", "${hops.size} hops"))
                            TextButton(onClick = { hops = hops.reversed() }, enabled = hops.any { it.isNotEmpty() }) {
                                Icon(Icons.Rounded.SwapVert, null, Modifier.size(18.dp))
                                Text(t("反转", "Reverse"))
                            }
                        }
                        SectionCard {
                            Column(Modifier.padding(horizontal = 8.dp, vertical = 6.dp)) {
                                ChainPath(p, hops, choose = { picker = it }, update = { hops = it })
                                if (hops.size < 4) {
                                    InsetDivider(12.dp)
                                    TextButton(onClick = {
                                        inserting = true
                                        picker = hops.lastIndex
                                    }, modifier = Modifier.fillMaxWidth(),
                                        enabled = hops.none { it.isBlank() } && p.nodes.any { node ->
                                            p.nodes.none { it.name in hops && it.sameEndpoint(node) }
                                        }) {
                                        Icon(Icons.Rounded.Add, null, Modifier.size(20.dp))
                                        Text(t("插入中继节点", "Insert relay"))
                                    }
                                }
                            }
                        }
                        if (!distinctEndpoints) {
                            Hint(t("同一端点不能重复使用，请更换节点。", "Choose a different endpoint for each hop."), true)
                        }
                        Hint(t("点按节点可替换，使用右侧菜单调整顺序。任一跳失败时，代理请求会停止。",
                            "Tap a node to replace it. Use its menu to reorder. A failed hop stops the proxied request."))
                        Spacer(Modifier.height(4.dp))
                    }
                    Row(Modifier.fillMaxWidth().padding(vertical = 12.dp),
                        horizontalArrangement = Arrangement.spacedBy(12.dp)) {
                        if (saved == null || active?.name != saved.name) {
                            OutlinedButton(onClick = { commit(false) }, enabled = valid && !saving,
                                modifier = Modifier.weight(1f).heightIn(min = 50.dp)) {
                                Text(t("仅保存", "Save"))
                            }
                        }
                        Button(onClick = { commit(true) }, enabled = valid && !saving,
                            modifier = Modifier.weight(1.6f).heightIn(min = 50.dp)) {
                            Text(if (saved != null && active?.name == saved.name) t("应用更改", "Apply changes")
                                else t("保存并启用", "Save and use"))
                        }
                    }
                }
                else -> {
                    LazyColumn(Modifier.weight(1f), contentPadding = PaddingValues(top = 4.dp, bottom = 24.dp),
                        verticalArrangement = Arrangement.spacedBy(10.dp)) {
                        item {
                            SectionCard(
                                shape = RoundedCornerShape(24.dp),
                                highlighted = active != null,
                                color = if (active != null) androidx.compose.ui.graphics.lerp(
                                    colors.surfaceContainerLow, colors.primary, if (isDarkSurface) 0.14f else 0.055f,
                                ) else colors.surfaceContainerLow,
                            ) {
                                Column(Modifier.fillMaxWidth().padding(20.dp), verticalArrangement = Arrangement.spacedBy(10.dp)) {
                                    Row(verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(8.dp)) {
                                        Text(if (active == null) t("链式代理未启用", "No active chain")
                                            else active.name, style = MaterialTheme.typography.titleLarge, fontWeight = FontWeight.SemiBold,
                                            modifier = Modifier.weight(1f))
                                        if (active != null) {
                                            BadgePill(t("${active.hops.size} 跳", "${active.hops.size} hops"),
                                                colors.primary, colors.primaryContainer)
                                        }
                                    }
                                    if (active != null) {
                                        ChainPath(p, active.hops)
                                        FilledTonalButton(onClick = { model.save { it.activate(null) } }, enabled = !saving,
                                            shape = CircleShape) {
                                            Text(t("停用链路", "Disable chain"))
                                        }
                                    } else Hint(t("从已有节点选择 2 至 4 跳，按入口到出口排序。",
                                        "Choose two to four existing nodes, ordered from entry to exit."))
                                }
                            }
                            if (p.nodes.size < 2) {
                                Spacer(Modifier.height(10.dp))
                                Box(Modifier.padding(horizontal = 6.dp)) {
                                    Hint(t("请先导入两个不同的节点。", "Import two different nodes first."))
                                }
                            }
                            if (p.chains.isNotEmpty()) Subhead(t("已保存的链路", "Saved chains"))
                        }
                        items(p.chains, key = { it.name }) { item ->
                            val isActive = item.name == active?.name
                            SectionCard(shape = RoundedCornerShape(18.dp), highlighted = isActive) {
                                Option(Ink.link, item.name, item.path, selected = isActive, inCard = true,
                                    trailing = {
                                        if (isActive) Icon(Icons.Rounded.CheckCircle, t("已启用", "Active"),
                                            Modifier.size(21.dp), tint = colors.primary)
                                        else FilledTonalButton(onClick = { model.save { it.activate(item.name) } },
                                            enabled = !saving, shape = CircleShape,
                                            contentPadding = PaddingValues(horizontal = 14.dp, vertical = 6.dp)) {
                                            Text(t("启用", "Use"), fontSize = 13.sp)
                                        }
                                    }) { edit(item) }
                            }
                        }
                    }
                    Button(onClick = { edit(null) }, enabled = p.nodes.size >= 2 && p.chains.size < 64 && !saving,
                        shape = CircleShape, modifier = Modifier.fillMaxWidth().padding(vertical = 12.dp).heightIn(min = 50.dp)) {
                        Icon(Icons.Rounded.Add, null)
                        Spacer(Modifier.width(6.dp))
                        Text(t("新建链路", "New chain"))
                    }
                }
            }
        }
    }
    if (discard) Panel(t("放弃更改？", "Discard changes?"), { discard = false },
        t("放弃", "Discard"), {
            discard = false
            finishEdit()
        }) {
        Hint(t("返回后，未保存的名称和节点顺序将丢失。", "Going back will discard the unsaved name and hop order."))
    }
    deleting?.let { deletingName ->
        Panel(t("删除链路", "Delete chain"), { deleting = null }, t("删除", "Delete"), {
            model.save(completed = { deleting = null; finishEdit() }) {
                it.copy(chains = it.chains.filterNot { chain -> chain.name == deletingName })
            }
        }) { Text(deletingName) }
    }
}

@Composable private fun hopLabel(index: Int, size: Int) = when (index) {
    0 -> t("入口", "Entry")
    size - 1 -> t("出口", "Exit")
    else -> t("中继", "Relay")
}

@Composable private fun hopTransport(node: Node, index: Int): String = when {
    index == 0 -> label(node.transport)
    node.transport in listOf("https", "h3", "h2") -> "HTTPS · H2"
    else -> "TCP · TLS"
}

@Composable private fun ChainPath(
    p: Profile, hops: List<String>,
    choose: ((Int) -> Unit)? = null, update: ((List<String>) -> Unit)? = null,
) {
    hops.forEachIndexed { index, name ->
        val node = p.nodes.find { it.name == name }
        val role = hopLabel(index, hops.size)
        val accent = if (node == null) colors.outline else colors.primary
        Row(Modifier.fillMaxWidth().height(IntrinsicSize.Min), verticalAlignment = Alignment.CenterVertically) {
            Box(Modifier.width(44.dp).fillMaxHeight(), contentAlignment = Alignment.Center) {
                Column(Modifier.fillMaxHeight().width(2.dp)) {
                    val line = colors.primary.copy(alpha = .26f)
                    Spacer(Modifier.weight(1f).fillMaxWidth().background(if (index > 0) line else androidx.compose.ui.graphics.Color.Transparent))
                    Spacer(Modifier.height(30.dp))
                    Spacer(Modifier.weight(1f).fillMaxWidth().background(if (index < hops.lastIndex) line else androidx.compose.ui.graphics.Color.Transparent))
                }
                val filled = node != null && (index == 0 || index == hops.lastIndex)
                Box(Modifier.size(30.dp).background(if (filled) accent else colors.surfaceContainerLow, CircleShape)
                    .border(1.dp, accent, CircleShape), contentAlignment = Alignment.Center) {
                    Text("${index + 1}", fontWeight = FontWeight.SemiBold, fontSize = 13.sp,
                        color = if (filled) colors.onPrimary else accent)
                }
            }
            Column(Modifier.weight(1f).then(if (choose == null) Modifier else Modifier.clickable { choose(index) })
                .padding(horizontal = 8.dp, vertical = 13.dp), verticalArrangement = Arrangement.spacedBy(3.dp)) {
                Text(if (node == null) role else "$role  ·  ${hopTransport(node, index)}",
                    style = MaterialTheme.typography.labelMedium, color = accent,
                    maxLines = 1, overflow = TextOverflow.Ellipsis)
                Text(node?.name ?: t("选择节点", "Choose a node"),
                    fontWeight = FontWeight.SemiBold, fontSize = 16.sp,
                    color = if (node == null) colors.primary else colors.onSurface,
                    maxLines = 1, overflow = TextOverflow.Ellipsis)
                if (node != null && choose != null) Text(node.address, style = MaterialTheme.typography.bodySmall,
                    color = colors.onSurfaceVariant, maxLines = 1, overflow = TextOverflow.Ellipsis)
            }
            if (choose != null && update != null) Box {
                var menu by remember(hops) { mutableStateOf(false) }
                IconButton(onClick = { menu = true }) {
                    Icon(Icons.Rounded.MoreVert, t("第 ${index + 1} 跳操作", "Hop ${index + 1} options"),
                        tint = colors.onSurfaceVariant)
                }
                LyrisMenu(menu, { menu = false }) {
                    LyrisMenuItem(Ink.edit, t("选择节点", "Choose node")) { menu = false; choose(index) }
                    if (index > 0) LyrisMenuItem(Icons.Rounded.KeyboardArrowUp, t("上移", "Move up")) {
                        menu = false
                        update(hops.moveHop(index, index - 1))
                    }
                    if (index < hops.lastIndex) LyrisMenuItem(Icons.Rounded.KeyboardArrowDown, t("下移", "Move down")) {
                        menu = false
                        update(hops.moveHop(index, index + 1))
                    }
                    if (hops.size > 2) LyrisMenuItem(Ink.delete, t("移除", "Remove")) {
                        menu = false
                        update(hops.filterIndexed { i, _ -> i != index })
                    }
                }
            }
        }
    }
}
