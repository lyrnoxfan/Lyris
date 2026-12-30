package org.lyris.client

import androidx.activity.compose.BackHandler
import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.ui.unit.sp
import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.*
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
    p: Profile, model: AppModel, saving: Boolean, snack: SnackbarHostState, initial: NodeChain?, close: () -> Unit,
) {
    var editor by remember { mutableStateOf<String?>(null) }
    var picker by remember { mutableIntStateOf(-1) }
    var name by remember { mutableStateOf("") }
    var hops by remember { mutableStateOf(listOf("", "")) }
    var deleting by remember { mutableStateOf<String?>(null) }
    val saved = p.chains.firstOrNull { it.name == editor }
    val active = p.chain
    fun edit(item: NodeChain?) {
        name = item?.name ?: ""
        hops = item?.hops ?: listOf("", "")
        editor = name
    }
    LaunchedEffect(Unit) { initial?.let(::edit) }
    fun back() {
        when {
            picker >= 0 -> picker = -1
            editor != null -> editor = null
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
    val valid = name.isNotBlank() && (saved?.name == name.trim() || p.chains.none { it.name == name.trim() }) &&
        hops.none { it.isBlank() } && hops.distinct().size == hops.size
    fun commit(use: Boolean) {
        val previous = saved?.name
        val newName = name.trim()
        val members = hops.toList()
        model.save(completed = { editor = null }) { it.saveChain(previous, NodeChain(newName, members), use) }
    }
    Scaffold(snackbarHost = { SnackbarHost(snack) }) { insets ->
        Column(Modifier.padding(insets).consumeWindowInsets(insets).imePadding()
            .widthIn(max = 720.dp).fillMaxSize().padding(horizontal = 18.dp)) {
            Row(verticalAlignment = Alignment.CenterVertically, modifier = Modifier.padding(vertical = 10.dp)) {
                IconButton(onClick = ::back) { Icon(Icons.AutoMirrored.Rounded.ArrowBack, t("返回", "Back")) }
                Text(title, fontSize = 22.sp, fontWeight = FontWeight.Normal,
                    modifier = Modifier.weight(1f))
                if (saved != null && saved.name != active?.name && picker < 0) {
                    IconButton(onClick = { deleting = saved.name }) {
                        Icon(Ink.delete, t("删除链路", "Delete chain"))
                    }
                }
            }
            if (saving) LinearProgressIndicator(Modifier.fillMaxWidth())
            when {
                picker >= 0 -> {
                    var search by remember { mutableStateOf("") }
                    val selected = p.nodes.filter { it.name in hops.filterIndexed { index, _ -> index != picker } }
                    Subhead(hopLabel(picker, hops.size))
                    SearchLine(search, t("搜索节点或分组", "Search nodes or groups")) { search = it }
                    Spacer(Modifier.height(12.dp))
                    Hint(t("已用节点及同一端点不可重复选择。", "Each endpoint can appear only once."))
                    LazyColumn(Modifier.weight(1f)) {
                        items(p.nodes.filter { it.name.contains(search, true) || it.group.contains(search, true) },
                            key = { it.name }) { candidate ->
                            val taken = selected.any { it.sameEndpoint(candidate) }
                            val chosen = candidate.name == hops[picker]
                            Option(if (taken) Icons.Rounded.Lock else Icons.Rounded.Dns,
                                candidate.name, listOfNotNull(candidate.group.takeIf { it.isNotBlank() },
                                    candidate.address, if (taken) t("已使用", "In use") else null).joinToString(" · "),
                                selected = chosen, onClick = if (taken) null else {
                                    {
                                        hops = hops.toMutableList().apply { this[picker] = candidate.name }
                                        picker = -1
                                    }
                                })
                            HorizontalDivider()
                        }
                    }
                }
                editor != null -> {
                    LazyColumn(Modifier.weight(1f), contentPadding = PaddingValues(bottom = 16.dp)) {
                        item {
                            TextField(name, { if (it.length <= 64) name = it }, Modifier.fillMaxWidth(),
                                shape = RoundedCornerShape(19.dp), singleLine = true,
                                colors = TextFieldDefaults.colors(
                                    unfocusedContainerColor = colors.surfaceContainerLow,
                                    focusedContainerColor = colors.surfaceContainerLow,
                                    focusedIndicatorColor = androidx.compose.ui.graphics.Color.Transparent,
                                    unfocusedIndicatorColor = androidx.compose.ui.graphics.Color.Transparent),
                                label = { Text(t("链路名称", "Chain name")) })
                            if (name.trim() != saved?.name && p.chains.any { it.name == name.trim() }) {
                                Hint(t("名称已存在", "Name already in use"), true)
                            }
                            Spacer(Modifier.height(12.dp))
                        }
                        items(hops.size) { index ->
                            val member = p.nodes.firstOrNull { it.name == hops[index] }
                            Row(Modifier.fillMaxWidth().height(IntrinsicSize.Min), verticalAlignment = Alignment.CenterVertically) {
                                Box(Modifier.width(24.dp).fillMaxHeight(), contentAlignment = Alignment.Center) {
                                    if (index > 0) Box(Modifier.align(Alignment.TopCenter).width(2.dp)
                                        .fillMaxHeight(.5f).background(colors.primary.copy(alpha = .32f)))
                                    if (index < hops.lastIndex) Box(Modifier.align(Alignment.BottomCenter).width(2.dp)
                                        .fillMaxHeight(.5f).background(colors.primary.copy(alpha = .32f)))
                                    Box(Modifier.size(14.dp).background(colors.surfaceContainerLow, CircleShape)
                                        .border(2.dp, colors.primary, CircleShape), contentAlignment = Alignment.Center) {
                                        if (member != null) Box(Modifier.size(6.dp).background(colors.primary, CircleShape))
                                    }
                                }
                                Column(Modifier.weight(1f).clickable { picker = index }.padding(start = 9.dp, top = 19.dp, bottom = 19.dp)) {
                                    Row(verticalAlignment = Alignment.CenterVertically) {
                                        Text(hopLabel(index, hops.size), fontSize = 12.sp, color = colors.primary)
                                        if (member != null) Text("  ·  " + if (index == 0) label(member.transport) else "TLS/TCP",
                                            fontSize = 12.sp, color = colors.onSurfaceVariant)
                                    }
                                    Spacer(Modifier.height(5.dp))
                                    Row(verticalAlignment = Alignment.CenterVertically) {
                                        Text(member?.name ?: t("选择节点", "Choose a node"), fontSize = 17.sp,
                                            fontWeight = FontWeight.Medium, modifier = Modifier.weight(1f, fill = false),
                                            maxLines = 2, overflow = TextOverflow.Ellipsis)
                                        Icon(Ink.down, null, Modifier.padding(start = 6.dp).size(15.dp),
                                            tint = colors.onSurfaceVariant)
                                    }
                                }
                                IconButton(onClick = { hops = hops.moveHop(index, index - 1) }, enabled = index > 0) {
                                    Icon(Ink.up, t("上移第 ${index + 1} 跳", "Move hop ${index + 1} up"), Modifier.size(19.dp))
                                }
                                IconButton(onClick = { hops = hops.moveHop(index, index + 1) }, enabled = index < hops.lastIndex) {
                                    Icon(Ink.down, t("下移第 ${index + 1} 跳", "Move hop ${index + 1} down"), Modifier.size(19.dp))
                                }
                                if (hops.size > 2) IconButton(onClick = {
                                    hops = hops.filterIndexed { i, _ -> index != i }
                                }) { Icon(Ink.delete, t("移除第 ${index + 1} 跳", "Remove hop ${index + 1}"), Modifier.size(19.dp)) }
                            }
                        }
                        item {
                            if (hops.size < 4) FilledTonalButton(onClick = {
                                hops = hops.toMutableList().apply { add(lastIndex, "") }
                            }) {
                                Icon(Ink.add, null, Modifier.size(15.dp))
                                Spacer(Modifier.width(6.dp))
                                Text(t("添加中继", "Add relay"))
                            }
                            Spacer(Modifier.height(20.dp))
                            Hint(t("默认代理和 DNS 按顺序经过以上节点。任一跳失败即停止，不回退到直连。",
                                "Proxy traffic and DNS follow this route by default. A failed hop stops the request without direct fallback."))
                            var details by remember { mutableStateOf(false) }
                            TextButton(onClick = { details = !details }) {
                                Text(t("转发要求与例外", "Requirements and exceptions"))
                                Icon(if (details) Ink.up else Ink.down, null, Modifier.padding(start = 6.dp).size(15.dp))
                            }
                            if (details) Hint(t("首跳使用节点传输设置，其后均用 TLS/TCP。中间服务器须可访问下一跳且未配置 next。指定节点的规则仍单独生效。",
                                "Entry uses its configured transport. Later hops use TLS/TCP. Each intermediate server must reach the next hop and have no next setting. Named rules still apply."))
                            if (p.mode == "direct") {
                                Spacer(Modifier.height(8.dp))
                                Hint(t("启用链路会切换到全局代理。", "Activation switches Direct to Proxy."))
                            }
                        }
                    }
                    Row(Modifier.fillMaxWidth().padding(vertical = 12.dp), horizontalArrangement = Arrangement.spacedBy(12.dp)) {
                        if (saved == null || active?.name != saved.name) {
                            OutlinedButton(onClick = { commit(false) }, enabled = valid && !saving, modifier = Modifier.weight(1f).heightIn(min = 50.dp)) {
                                Text(t("仅保存", "Save"))
                            }
                        }
                        Button(onClick = { commit(true) }, enabled = valid && !saving, modifier = Modifier.weight(1.5f).heightIn(min = 50.dp)) {
                            Text(t("保存并启用", "Save and use"))
                        }
                    }
                }
                else -> {
                    LazyColumn(Modifier.weight(1f), contentPadding = PaddingValues(bottom = 24.dp)) {
                        item {
                            Surface(color = colors.surfaceContainerLow, shape = RoundedCornerShape(24.dp)) {
                                Column(Modifier.fillMaxWidth().padding(20.dp), verticalArrangement = Arrangement.spacedBy(8.dp)) {
                                    Text(if (active == null) t("链式代理未启用", "No active chain")
                                        else active.name, style = MaterialTheme.typography.titleLarge, fontWeight = FontWeight.SemiBold)
                                    if (active != null) {
                                        Text(active.path)
                                        if (p.mode == "direct") Hint(t("全局直连时链路暂停", "Inactive while in Direct mode"))
                                        TextButton(onClick = { model.save { it.activate(null) } }, enabled = !saving) {
                                            Text(t("停用链路", "Disable chain"))
                                        }
                                    } else Hint(t("从已有节点选择 2 至 4 跳，按入口到出口排序。",
                                        "Choose two to four existing nodes, ordered from entry to exit."))
                                }
                            }
                            if (p.nodes.size < 2) {
                                Spacer(Modifier.height(14.dp))
                                Hint(t("请先导入两个不同的节点。", "Import two different nodes first."))
                            }
                            if (p.chains.isNotEmpty()) Subhead(t("已保存的链路", "Saved chains"))
                        }
                        items(p.chains, key = { it.name }) { item ->
                            Option(Ink.link, item.name, item.path, selected = item.name == active?.name,
                                trailing = {
                                    if (item.name == active?.name) Icon(Icons.Rounded.CheckCircle, t("已启用", "Active"), tint = colors.primary)
                                    else TextButton(onClick = { model.save { it.activate(item.name) } }, enabled = !saving) {
                                        Text(t("启用", "Use"))
                                    }
                                }) { edit(item) }
                            HorizontalDivider()
                        }
                    }
                    Button(onClick = { edit(null) }, enabled = p.nodes.size >= 2 && p.chains.size < 64 && !saving,
                        modifier = Modifier.fillMaxWidth().padding(vertical = 12.dp)) {
                        Icon(Icons.Rounded.Add, null)
                        Text(t("新建链路", "New chain"))
                    }
                }
            }
        }
    }
    deleting?.let { deletingName ->
        Panel(t("删除链路", "Delete chain"), { deleting = null }, t("删除", "Delete"), {
            model.save(completed = { editor = null; deleting = null }) {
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
