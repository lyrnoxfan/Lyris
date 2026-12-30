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
    p: Profile, model: AppModel, saving: Boolean, snack: SnackbarHostState, initial: NodeChain?,
    draft: List<String>?, close: () -> Unit,
) {
    var editor by remember { mutableStateOf(if (draft != null) "" else initial?.name) }
    var picker by remember { mutableIntStateOf(-1) }
    var name by remember { mutableStateOf(initial?.name.orEmpty()) }
    var hops by remember { mutableStateOf(draft ?: initial?.hops ?: listOf("", "")) }
    var deleting by remember { mutableStateOf<String?>(null) }
    val saved = p.chains.firstOrNull { it.name == editor }
    val active = p.chain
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
            picker >= 0 -> picker = -1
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
    val valid = distinctEndpoints && name.isNotBlank() &&
        (saved?.name == name.trim() || p.chains.none { it.name == name.trim() }) && hops.none { it.isBlank() }
    fun commit(use: Boolean) {
        val previous = saved?.name
        val newName = name.trim()
        val members = hops.toList()
        model.save(completed = ::finishEdit) { it.saveChain(previous, NodeChain(newName, members), use) }
    }
    Scaffold(snackbarHost = { SnackbarHost(snack) }) { insets ->
        Column(Modifier.padding(insets).consumeWindowInsets(insets).imePadding()
            .widthIn(max = 720.dp).fillMaxSize().padding(horizontal = 18.dp)) {
            Row(verticalAlignment = Alignment.CenterVertically, modifier = Modifier.padding(vertical = 10.dp)) {
                IconButton(onClick = ::back) { Icon(Icons.AutoMirrored.Rounded.ArrowBack, t("返回", "Back")) }
                Spacer(Modifier.width(4.dp))
                Text(title, fontSize = 22.sp, fontWeight = FontWeight.SemiBold, letterSpacing = (-0.4).sp,
                    modifier = Modifier.weight(1f))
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
                    val selected = p.nodes.filter { it.name in hops.filterIndexed { index, _ -> index != picker } }
                    Subhead(hopLabel(picker, hops.size))
                    SearchLine(search, t("搜索节点或分组", "Search nodes or groups")) { search = it }
                    Spacer(Modifier.height(10.dp))
                    Box(Modifier.padding(horizontal = 6.dp)) {
                        Hint(t("已用节点及同一端点不可重复选择。", "Each endpoint can appear only once."))
                    }
                    Spacer(Modifier.height(10.dp))
                    LazyColumn(Modifier.weight(1f), verticalArrangement = Arrangement.spacedBy(10.dp),
                        contentPadding = PaddingValues(bottom = 20.dp)) {
                        items(p.nodes.filter { it.name.contains(search, true) || it.group.contains(search, true) },
                            key = { it.name }) { candidate ->
                            val taken = selected.any { it.sameEndpoint(candidate) }
                            val chosen = candidate.name == hops[picker]
                            SectionCard(
                                shape = RoundedCornerShape(18.dp),
                                highlighted = chosen,
                                color = if (taken) colors.surfaceContainerHigh.copy(alpha = 0.55f) else colors.surfaceContainerLow,
                            ) {
                                Option(if (taken) Icons.Rounded.Lock else Icons.Rounded.Dns,
                                    candidate.name, listOfNotNull(candidate.group.takeIf { it.isNotBlank() },
                                        candidate.address, if (taken) t("已使用", "In use") else null).joinToString(" · "),
                                    selected = chosen, inCard = true, onClick = if (taken) null else {
                                        {
                                            hops = hops.toMutableList().apply { this[picker] = candidate.name }
                                            picker = -1
                                        }
                                    })
                            }
                        }
                    }
                }
                editor != null -> {
                    LazyColumn(Modifier.weight(1f), contentPadding = PaddingValues(top = 4.dp, bottom = 16.dp)) {
                        item {
                            Surface(
                                shape = RoundedCornerShape(18.dp),
                                color = colors.surfaceContainerLow,
                                border = cardBorder(),
                                modifier = Modifier.fillMaxWidth(),
                            ) {
                                TextField(name, { if (it.length <= 64) name = it }, Modifier.fillMaxWidth(),
                                    shape = RoundedCornerShape(18.dp), singleLine = true,
                                    colors = TextFieldDefaults.colors(
                                        unfocusedContainerColor = androidx.compose.ui.graphics.Color.Transparent,
                                        focusedContainerColor = androidx.compose.ui.graphics.Color.Transparent,
                                        focusedIndicatorColor = androidx.compose.ui.graphics.Color.Transparent,
                                        unfocusedIndicatorColor = androidx.compose.ui.graphics.Color.Transparent),
                                    label = { Text(t("链路名称", "Chain name")) })
                            }
                            if (!distinctEndpoints) {
                                Hint(t("部分节点指向同一端点，请更换后再保存。", "Replace duplicate endpoints before saving."), true)
                            }
                            if (name.trim() != saved?.name && p.chains.any { it.name == name.trim() }) {
                                Spacer(Modifier.height(6.dp))
                                Hint(t("名称已存在", "Name already in use"), true)
                            }
                            Spacer(Modifier.height(14.dp))
                        }
                        items(hops.size) { index ->
                            val member = p.nodes.firstOrNull { it.name == hops[index] }
                            val dotTint = when {
                                index == hops.lastIndex -> goodColor
                                index == 0 -> colors.primary
                                else -> colors.primary.copy(alpha = 0.78f)
                            }
                            Row(Modifier.fillMaxWidth().height(IntrinsicSize.Min), verticalAlignment = Alignment.CenterVertically) {
                                Box(Modifier.width(26.dp).fillMaxHeight(), contentAlignment = Alignment.Center) {
                                    if (index > 0) Box(Modifier.align(Alignment.TopCenter).width(2.dp)
                                        .fillMaxHeight(.5f).background(colors.primary.copy(alpha = .32f)))
                                    if (index < hops.lastIndex) Box(Modifier.align(Alignment.BottomCenter).width(2.dp)
                                        .fillMaxHeight(.5f).background(colors.primary.copy(alpha = .32f)))
                                    Box(Modifier.size(16.dp).background(colors.surfaceContainerLow, CircleShape)
                                        .border(2.dp, dotTint, CircleShape), contentAlignment = Alignment.Center) {
                                        if (member != null) Box(Modifier.size(7.dp).background(dotTint, CircleShape))
                                    }
                                }
                                Spacer(Modifier.width(8.dp))
                                SectionCard(
                                    modifier = Modifier.weight(1f).padding(vertical = 5.dp),
                                    shape = RoundedCornerShape(18.dp),
                                    highlighted = member != null && index == 0,
                                ) {
                                    Row(Modifier.fillMaxWidth().padding(start = 14.dp, end = 4.dp, top = 12.dp, bottom = 12.dp),
                                        verticalAlignment = Alignment.CenterVertically) {
                                        Column(Modifier.weight(1f).clickable { picker = index }) {
                                            Row(verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(6.dp)) {
                                                BadgePill(hopLabel(index, hops.size), dotTint,
                                                    dotTint.copy(alpha = if (isDarkSurface) 0.18f else 0.11f))
                                                if (member != null) {
                                                    BadgePill(if (index == 0) label(member.transport) else "TLS/TCP",
                                                        colors.onSurfaceVariant, colors.surfaceContainerHigh)
                                                }
                                            }
                                            Spacer(Modifier.height(6.dp))
                                            Row(verticalAlignment = Alignment.CenterVertically) {
                                                Text(member?.name ?: t("选择节点", "Choose a node"), fontSize = 16.sp,
                                                    fontWeight = FontWeight.SemiBold, modifier = Modifier.weight(1f, fill = false),
                                                    maxLines = 2, overflow = TextOverflow.Ellipsis)
                                                Icon(Ink.down, null, Modifier.padding(start = 5.dp).size(14.dp),
                                                    tint = colors.onSurfaceVariant)
                                            }
                                            if (member != null) {
                                                Spacer(Modifier.height(2.dp))
                                                Text(member.address, fontSize = 12.5.sp, color = colors.onSurfaceVariant,
                                                    maxLines = 1, overflow = TextOverflow.Ellipsis)
                                            }
                                        }
                                        IconButton(onClick = { hops = hops.moveHop(index, index - 1) }, enabled = index > 0,
                                            modifier = Modifier.size(36.dp),
                                            colors = IconButtonDefaults.iconButtonColors(contentColor = colors.onSurfaceVariant)) {
                                            Icon(Ink.up, t("上移第 ${index + 1} 跳", "Move hop ${index + 1} up"), Modifier.size(18.dp))
                                        }
                                        IconButton(onClick = { hops = hops.moveHop(index, index + 1) }, enabled = index < hops.lastIndex,
                                            modifier = Modifier.size(36.dp),
                                            colors = IconButtonDefaults.iconButtonColors(contentColor = colors.onSurfaceVariant)) {
                                            Icon(Ink.down, t("下移第 ${index + 1} 跳", "Move hop ${index + 1} down"), Modifier.size(18.dp))
                                        }
                                        if (hops.size > 2) IconButton(onClick = {
                                            hops = hops.filterIndexed { i, _ -> index != i }
                                        }, modifier = Modifier.size(36.dp),
                                            colors = IconButtonDefaults.iconButtonColors(contentColor = colors.onSurfaceVariant)) {
                                            Icon(Ink.delete, t("移除第 ${index + 1} 跳", "Remove hop ${index + 1}"), Modifier.size(18.dp))
                                        }
                                    }
                                }
                            }
                        }
                        item {
                            Spacer(Modifier.height(10.dp))
                            if (hops.size < 4) FilledTonalButton(onClick = {
                                hops = hops.toMutableList().apply { add(lastIndex, "") }
                            }, shape = CircleShape) {
                                Icon(Ink.add, null, Modifier.size(15.dp))
                                Spacer(Modifier.width(6.dp))
                                Text(t("添加中继", "Add relay"))
                            }
                            Spacer(Modifier.height(16.dp))
                            Box(Modifier.padding(horizontal = 4.dp)) {
                                Hint(t("默认代理和 DNS 按顺序经过以上节点。任一跳失败即停止，不回退到直连。",
                                    "Proxy traffic and DNS follow this route by default. A failed hop stops the request without direct fallback."))
                            }
                            var details by remember { mutableStateOf(false) }
                            TextButton(onClick = { details = !details }) {
                                Text(t("转发要求与例外", "Requirements and exceptions"))
                                Icon(if (details) Ink.up else Ink.down, null, Modifier.padding(start = 6.dp).size(15.dp))
                            }
                            if (details) Box(Modifier.padding(horizontal = 4.dp)) {
                                Hint(t("首跳使用节点传输设置，其后均用 TLS/TCP。中间服务器须可访问下一跳且未配置 next。指定节点的规则仍单独生效。",
                                    "Entry uses its configured transport. Later hops use TLS/TCP. Each intermediate server must reach the next hop and have no next setting. Named rules still apply."))
                            }
                            if (p.mode == "direct") {
                                Spacer(Modifier.height(8.dp))
                                Box(Modifier.padding(horizontal = 4.dp)) {
                                    Hint(t("启用链路会切换到全局代理。", "Activation switches Direct to Proxy."))
                                }
                            }
                        }
                    }
                    Row(Modifier.fillMaxWidth().padding(vertical = 12.dp), horizontalArrangement = Arrangement.spacedBy(12.dp)) {
                        if (saved == null || active?.name != saved.name) {
                            OutlinedButton(onClick = { commit(false) }, enabled = valid && !saving, shape = CircleShape,
                                border = cardBorder(), modifier = Modifier.weight(1f).heightIn(min = 50.dp)) {
                                Text(t("仅保存", "Save"))
                            }
                        }
                        Button(onClick = { commit(true) }, enabled = valid && !saving, shape = CircleShape,
                            modifier = Modifier.weight(1.5f).heightIn(min = 50.dp)) {
                            Text(t("保存并启用", "Save and use"))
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
                                        Text(active.path, color = colors.onSurfaceVariant, fontSize = 14.5.sp)
                                        if (p.mode == "direct") Hint(t("全局直连时链路暂停", "Inactive while in Direct mode"))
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
