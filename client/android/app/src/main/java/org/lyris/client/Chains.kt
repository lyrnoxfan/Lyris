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
        else -> t("链式代理", "Proxy chain")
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
                    IconButton(onClick = { commit(true) }, enabled = valid && !saving) {
                        Icon(Icons.Rounded.Check, t("保存并启用", "Save and use"), tint = if (valid) colors.primary else colors.onSurfaceVariant)
                    }
                } else if (saved != null && saved.name != active?.name && picker < 0) {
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
                    val ctx = androidx.compose.ui.platform.LocalContext.current
                    Column(Modifier.weight(1f).verticalScroll(rememberScrollState()),
                        verticalArrangement = Arrangement.spacedBy(8.dp)) {
                        Spacer(Modifier.height(2.dp))
                        Subhead(t("配置项", "General"))
                        Surface(shape = RoundedCornerShape(18.dp), color = colors.surfaceContainerLow,
                            border = cardBorder(), modifier = Modifier.fillMaxWidth()) {
                            TextField(name, { if (it.length <= 64) name = it }, Modifier.fillMaxWidth(),
                                shape = RoundedCornerShape(18.dp), singleLine = true,
                                colors = TextFieldDefaults.colors(
                                    unfocusedContainerColor = androidx.compose.ui.graphics.Color.Transparent,
                                    focusedContainerColor = androidx.compose.ui.graphics.Color.Transparent,
                                    focusedIndicatorColor = androidx.compose.ui.graphics.Color.Transparent,
                                    unfocusedIndicatorColor = androidx.compose.ui.graphics.Color.Transparent),
                                placeholder = { Text(t("别名", "Alias")) })
                        }
                        if (!distinctEndpoints) {
                            Hint(t("部分成员指向同一端点，请更换后再保存。", "Replace duplicate endpoints before saving."), true)
                        }
                        if (name.trim() != saved?.name && p.chains.any { it.name == name.trim() }) {
                            Hint(t("名称已存在", "Name already in use"), true)
                        }
                        if (p.nodes.size < 2) Hint(t("请先导入两个不同的节点。", "Import two different nodes first."))
                        Spacer(Modifier.height(6.dp))
                        Subhead(t("代理链成员", "Chain members"))
                        hops.forEachIndexed { index, hop ->
                            val member = p.nodes.firstOrNull { it.name == hop }
                            Row(Modifier.fillMaxWidth().padding(vertical = 4.dp),
                                verticalAlignment = Alignment.CenterVertically) {
                                Text(t("成员 ${index + 1}", "Member ${index + 1}"),
                                    fontWeight = FontWeight.Medium, fontSize = 15.sp)
                                Spacer(Modifier.width(10.dp))
                                Row(Modifier.weight(1f).clickable { picker = index },
                                    verticalAlignment = Alignment.CenterVertically,
                                    horizontalArrangement = Arrangement.End) {
                                    Column(Modifier.weight(1f, fill = false), horizontalAlignment = Alignment.End) {
                                        Text(member?.name ?: t("请选择成员", "Choose member"),
                                            fontSize = 15.sp, maxLines = 1, overflow = TextOverflow.Ellipsis,
                                            color = if (member == null) colors.onSurfaceVariant else colors.onSurface)
                                        if (member != null) {
                                            Text(member.address, fontSize = 11.5.sp, maxLines = 1,
                                                overflow = TextOverflow.Ellipsis, color = colors.onSurfaceVariant)
                                        }
                                    }
                                    Icon(Ink.down, null, Modifier.padding(start = 4.dp).size(16.dp),
                                        tint = colors.onSurfaceVariant)
                                }
                                IconButton(onClick = {
                                    hops = hops.filterIndexed { i, _ -> i != index }
                                }, enabled = hops.size > 2, modifier = Modifier.size(40.dp),
                                    colors = IconButtonDefaults.iconButtonColors(contentColor = colors.onSurfaceVariant)) {
                                    Icon(Ink.delete, t("移除成员 ${index + 1}", "Remove member ${index + 1}"), Modifier.size(20.dp))
                                }
                            }
                        }
                        Spacer(Modifier.height(6.dp))
                        Box(Modifier.fillMaxWidth(), contentAlignment = Alignment.Center) {
                            FilledTonalButton(onClick = {
                                hops = hops.toMutableList().apply { add("") }
                            }, enabled = hops.size < 4, shape = CircleShape) {
                                Text(t("添加成员", "Add member"))
                            }
                        }
                        Spacer(Modifier.height(6.dp))
                        Box(Modifier.padding(horizontal = 4.dp)) {
                            Hint(t("流量按顺序经过以上成员，任一跳失败即停止，不回退到直连。",
                                "Traffic follows these members in order; a failed hop stops the request without direct fallback."))
                        }
                        Row(Modifier.fillMaxWidth().padding(top = 8.dp, bottom = 12.dp),
                            horizontalArrangement = Arrangement.spacedBy(12.dp)) {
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
