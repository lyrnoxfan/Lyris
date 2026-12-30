package org.lyris.client

import androidx.activity.compose.BackHandler
import androidx.compose.foundation.background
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
                Text(title, style = MaterialTheme.typography.headlineSmall, fontWeight = FontWeight.SemiBold,
                    modifier = Modifier.weight(1f))
                if (saved != null && saved.name != active?.name && picker < 0) {
                    IconButton(onClick = { deleting = saved.name }) {
                        Icon(Icons.Rounded.DeleteOutline, t("删除链路", "Delete chain"))
                    }
                }
            }
            if (saving) LinearProgressIndicator(Modifier.fillMaxWidth())
            when {
                picker >= 0 -> {
                    var search by remember { mutableStateOf("") }
                    val selected = p.nodes.filter { it.name in hops.filterIndexed { index, _ -> index != picker } }
                    Subhead(hopLabel(picker, hops.size))
                    OutlinedTextField(search, { search = it }, Modifier.fillMaxWidth(), singleLine = true,
                        leadingIcon = { Icon(Icons.Rounded.Search, null) },
                        placeholder = { Text(t("搜索节点或分组", "Search nodes or groups")) })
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
                            OutlinedTextField(name, { if (it.length <= 64) name = it }, Modifier.fillMaxWidth(),
                                singleLine = true, label = { Text(t("链路名称", "Chain name")) })
                            if (name.trim() != saved?.name && p.chains.any { it.name == name.trim() }) {
                                Hint(t("名称已存在", "Name already in use"), true)
                            }
                            Subhead(t("入口 → 出口", "Entry → Exit"))
                        }
                        items(hops.size) { index ->
                            val member = p.nodes.firstOrNull { it.name == hops[index] }
                            Row(Modifier.fillMaxWidth(), verticalAlignment = Alignment.CenterVertically) {
                                Row(Modifier.weight(1f).clickable { picker = index }.padding(vertical = 14.dp),
                                    verticalAlignment = Alignment.CenterVertically,
                                    horizontalArrangement = Arrangement.spacedBy(12.dp)) {
                                    Box(Modifier.size(34.dp).background(colors.primaryContainer, CircleShape),
                                        contentAlignment = Alignment.Center) {
                                        Text("${index + 1}", fontWeight = FontWeight.SemiBold)
                                    }
                                    Column(Modifier.weight(1f)) {
                                        Text(hopLabel(index, hops.size), style = MaterialTheme.typography.labelMedium,
                                            color = colors.primary)
                                        Text(member?.name ?: t("选择节点", "Choose a node"), fontWeight = FontWeight.Medium,
                                            maxLines = 2, overflow = TextOverflow.Ellipsis)
                                        member?.let {
                                            Hint(if (index == 0) label(it.transport) else "TLS · TCP")
                                        }
                                    }
                                    Icon(Icons.Rounded.ExpandMore, null, tint = colors.onSurfaceVariant)
                                }
                                IconButton(onClick = { hops = hops.moveHop(index, index - 1) }, enabled = index > 0) {
                                    Icon(Icons.Rounded.ArrowUpward, t("上移第 ${index + 1} 跳", "Move hop ${index + 1} up"))
                                }
                                IconButton(onClick = { hops = hops.moveHop(index, index + 1) }, enabled = index < hops.lastIndex) {
                                    Icon(Icons.Rounded.ArrowDownward, t("下移第 ${index + 1} 跳", "Move hop ${index + 1} down"))
                                }
                                if (hops.size > 2) IconButton(onClick = {
                                    hops = hops.filterIndexed { i, _ -> index != i }
                                }) { Icon(Icons.Rounded.RemoveCircleOutline, t("移除第 ${index + 1} 跳", "Remove hop ${index + 1}")) }
                            }
                            HorizontalDivider()
                        }
                        item {
                            if (hops.size < 4) TextButton(onClick = {
                                hops = hops.toMutableList().apply { add(lastIndex, "") }
                            }) {
                                Icon(Icons.Rounded.Add, null, Modifier.size(18.dp))
                                Text(t("添加中继", "Add relay"))
                            }
                            Spacer(Modifier.height(10.dp))
                            Hint(t("每个中间节点都要能连接下一跳，且不得配置服务端 next。首跳使用节点传输设置，后续跳使用 TLS/TCP。",
                                "Each intermediate server must reach the next hop and have no server-side next. The entry uses its configured transport. Later hops use TLS/TCP."))
                            Spacer(Modifier.height(10.dp))
                            Hint(t("代理和默认代理 DNS 使用整条链路。指定节点的规则仍单独生效。任一跳失败时不会自动改为单节点或直连。",
                                "Proxy traffic and default proxy DNS follow this path. Named rules still apply. Failure at any hop stops the request without single-node or direct fallback."))
                            if (p.mode == "direct") {
                                Spacer(Modifier.height(8.dp))
                                Hint(t("启用链路会切换到全局代理。", "Activation switches Direct to Proxy."))
                            }
                        }
                    }
                    Row(Modifier.fillMaxWidth().padding(vertical = 12.dp), horizontalArrangement = Arrangement.spacedBy(12.dp)) {
                        if (saved == null || active?.name != saved.name) {
                            OutlinedButton(onClick = { commit(false) }, enabled = valid && !saving, modifier = Modifier.weight(1f)) {
                                Text(t("仅保存", "Save"))
                            }
                        }
                        Button(onClick = { commit(true) }, enabled = valid && !saving, modifier = Modifier.weight(1.5f)) {
                            Text(t("保存并启用", "Save and use"))
                        }
                    }
                }
                else -> {
                    LazyColumn(Modifier.weight(1f), contentPadding = PaddingValues(bottom = 24.dp)) {
                        item {
                            Surface(color = colors.primaryContainer, shape = RoundedCornerShape(24.dp)) {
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
                            Option(Icons.Rounded.Link, item.name, item.path, selected = item.name == active?.name,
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
