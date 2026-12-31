package org.lyris.client

import androidx.compose.foundation.layout.*
import androidx.compose.foundation.background
import androidx.compose.foundation.clickable
import androidx.compose.foundation.selection.selectable
import androidx.compose.foundation.selection.selectableGroup
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.ui.Alignment
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.unit.sp
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.verticalScroll
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.automirrored.rounded.*
import androidx.compose.material.icons.rounded.*
import androidx.compose.material3.*
import androidx.compose.runtime.*
import androidx.compose.runtime.saveable.rememberSaveable
import androidx.compose.ui.Modifier
import androidx.compose.ui.text.font.FontFamily
import androidx.compose.ui.unit.dp
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.withContext
import org.json.JSONArray
import org.json.JSONObject

import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.text.KeyboardOptions
import androidx.compose.ui.text.input.KeyboardType
import androidx.compose.ui.text.style.TextOverflow

internal fun reorderRulesJson(rulesJson: String, from: Int, to: Int): String {
    val array = JSONArray(rulesJson)
    val list = List(array.length()) { array.getJSONObject(it) }
    val moved = list.moveHop(from, to)
    return JSONArray().apply { moved.forEach(::put) }.toString()
}

@Composable private fun TrafficModes(current: String, choose: (String) -> Unit) {
    SectionCard {
        Column(Modifier.fillMaxWidth().selectableGroup()) {
            for (mode in listOf("proxy", "mainland", "rules", "direct")) {
                val active = mode == current
                if (mode != "proxy") InsetDivider()
                Row(
                    Modifier.fillMaxWidth()
                        .background(if (active) colors.primaryContainer.copy(alpha = 0.48f) else colors.surfaceContainerLow)
                        .selectable(active, role = Role.RadioButton) { if (!active) choose(mode) }
                        .padding(horizontal = 16.dp, vertical = 13.dp),
                    verticalAlignment = Alignment.CenterVertically,
                    horizontalArrangement = Arrangement.spacedBy(12.dp),
                ) {
                    Icon(when (mode) {
                        "proxy" -> Ink.nodes
                        "mainland" -> Ink.globe
                        "rules" -> Ink.routes
                        else -> Ink.direct
                    }, null, Modifier.size(21.dp), if (active) colors.primary else colors.onSurfaceVariant)
                    Column(Modifier.weight(1f), verticalArrangement = Arrangement.spacedBy(3.dp)) {
                        Text(label(mode), fontSize = 15.sp, fontWeight = FontWeight.SemiBold)
                        Text(when (mode) {
                            "proxy" -> t("所有接管的流量都走所选节点", "Send captured traffic through the selected proxy")
                            "mainland" -> t("大陆网站直连，其他网站走代理", "Connect directly in mainland China and proxy other sites")
                            "rules" -> t("按自定义规则分流，其余走代理", "Use your rules and proxy unmatched traffic")
                            else -> t("不经过代理节点", "Connect without a proxy")
                        }, fontSize = 13.sp, lineHeight = 18.sp, color = colors.onSurfaceVariant)
                    }
                    RadioButton(selected = active, onClick = null)
                }
            }
        }
    }
}

@Composable fun Routes(p: Profile, model: AppModel, show: (String) -> Unit) {
    val rules = remember(p.rules) { JSONArray(p.rules) }
    var advanced by rememberSaveable { mutableStateOf(false) }
    var expanded by rememberSaveable { mutableStateOf(false) }
    Column(Modifier.fillMaxSize().verticalScroll(rememberScrollState()).padding(bottom = 24.dp)) {
        Heading(t("路由", "Routing"))
        Subhead(t("哪些流量走代理？", "Choose what to proxy"))
        TrafficModes(p.mode) { mode -> model.save { it.copy(mode = mode) } }
        if (p.mode == "mainland" || p.mode == "rules") {
            Spacer(Modifier.height(12.dp))
            SectionCard {
                Option(Ink.routes, t("自定义规则", "Custom rules") + " · ${rules.length()}",
                    rulePriority(p.mode), inCard = true, trailing = {
                        Icon(if (expanded) Icons.Rounded.ExpandLess else Icons.Rounded.ExpandMore,
                            t("展开或收起规则", "Toggle rules"))
                    }) { expanded = !expanded }
            }
            if (expanded) RuleList(p, rules, model, show)
        }
        Subhead(t("连接设置", "Connection"))
        SectionCard {
            Option(Ink.globe, t("域名解析", "DNS"), when {
                p.dns.isNotBlank() -> t("自定义 DNS", "Custom DNS")
                p.rootDomainDns -> t("自动 · 节点解析域名", "Auto · Resolve at the exit")
                p.mode == "direct" -> t("自动 · 系统 DNS", "Auto · System DNS")
                else -> t("自动 · 通过代理查询", "Auto · Via proxy")
            }, inCard = true) { show("dns") }
            InsetDivider()
            Option(Ink.search, t("连接诊断", "Connection diagnostics"),
                t("检查域名解析和路由选择", "Check DNS and routing"), inCard = true) { show("route") }
        }
        Spacer(Modifier.height(12.dp))
        SectionCard {
            Option(Icons.Rounded.Tune, t("高级设置", "Advanced"), inCard = true, trailing = {
                Icon(if (advanced) Icons.Rounded.ExpandLess else Icons.Rounded.ExpandMore,
                    t("展开或收起高级设置", "Toggle advanced settings"))
            }) { advanced = !advanced }
            if (advanced) {
                if (p.root) {
                    InsetDivider()
                    Toggle(Icons.Rounded.Lan, t("跳过局域网", "Bypass LAN"),
                        t("直接访问路由器等本地设备", "Reach devices on your local network directly"), p.lan, inCard = true) { v ->
                        model.save { it.copy(lan = v) }
                    }
                }
                if (p.mode == "proxy" || p.mode == "direct") {
                    InsetDivider()
                    Option(Ink.routes, t("自定义规则", "Custom rules") + " · ${rules.length()}",
                        rulePriority(p.mode), inCard = true, trailing = {
                            Icon(if (expanded) Icons.Rounded.ExpandLess else Icons.Rounded.ExpandMore,
                                t("展开或收起规则", "Toggle rules"))
                        }) { expanded = !expanded }
                }
                InsetDivider()
                Option(Icons.AutoMirrored.Rounded.AltRoute, t("其他出站", "Other outbounds"),
                    "HTTP CONNECT · SOCKS5", inCard = true) { show("upstreams") }
                InsetDivider()
                Option(Ink.globe, t("离线规则与许可证", "Offline rules and licenses"), inCard = true) { show("notices") }
            }
        }
        if (advanced && expanded && (p.mode == "proxy" || p.mode == "direct")) RuleList(p, rules, model, show)
    }
}

@Composable internal fun rulePriority(mode: String): String = when (mode) {
    "mainland" -> t("优先匹配，未命中时按大陆直连处理", "Checked before the mainland policy")
    "rules" -> t("从上到下匹配，未命中时走代理", "First match wins. Otherwise use the proxy.")
    else -> t("全局模式下暂停，编辑后仍保留当前模式", "Paused in global modes. Edits keep this mode.")
}

private val kinds = listOf("suffix", "domain", "keyword", "ip", "cidr", "port", "network")
private val destinations = listOf("proxy", "direct", "block")

// Refuse lossy form conversion. Ranges, groups, multiple conditions and
// unknown fields stay available in the full JSON editor.
internal fun JSONObject.simpleKind(): String? {
    val kind = keys().asSequence().filter { it != "name" && it != "outbound" }.singleOrNull() ?: return null
    return when (kind) {
        "port" -> kind.takeIf { get(kind) is Int }
        "network" -> kind.takeIf { optString(kind) in listOf("tcp", "udp") }
        else -> kind.takeIf { it in kinds && get(it) is String }
    }
}

@Composable private fun outboundLabel(out: String) = when (out) {
    "proxy" -> t("代理", "Proxy")
    "direct" -> t("直连", "Direct")
    "block" -> t("拦截", "Block")
    else -> out
}

@Composable private fun ruleText(r: JSONObject): String {
    val kind = r.simpleKind()
    val condition = if (kind == null) {
        val conditions = r.keys().asSequence().filter { it != "name" && it != "outbound" }.toList()
        if (conditions.isEmpty()) t("其余所有流量", "All remaining traffic")
        else t("高级规则", "Advanced rule") + " · " + conditions.joinToString(" + ")
    } else {
        val value = if (kind == "network") label(r.getString(kind)) else r.get(kind).toString()
        label(kind) + " · " + value
    }
    return listOf(r.optString("name"), condition).filter { it.isNotBlank() }.joinToString(" · ")
}

@Composable private fun RuleList(p: Profile, rules: JSONArray, model: AppModel, show: (String) -> Unit) {
    var deleting by remember(rules) { mutableStateOf<Int?>(null) }
    var editing by remember(rules) { mutableStateOf<Int?>(null) }
    editing?.let { RulePanel(p, model, { editing = null }, it) }
    deleting?.let { index ->
        Panel(t("删除规则", "Remove rule"), { deleting = null }, t("删除", "Delete"), {
            model.save(completed = { deleting = null }) { current ->
                require(current.rules == p.rules)
                current.copy(rules = JSONArray(current.rules).apply { remove(index) }.toString())
            }
        }) {
            val rule = rules.getJSONObject(index)
            Text(ruleText(rule) + " → " + outboundLabel(rule.getString("outbound")))
        }
    }
    Spacer(Modifier.height(10.dp))
    Row(verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(8.dp)) {
        FilledTonalButton(onClick = { show("rule") }, shape = CircleShape) {
            Icon(Ink.add, null, Modifier.size(16.dp))
            Spacer(Modifier.width(6.dp))
            Text(t("添加规则", "Add rule"))
        }
        OutlinedButton(
            onClick = { show("rules") }, shape = CircleShape, border = cardBorder(),
            colors = ButtonDefaults.outlinedButtonColors(contentColor = colors.primary),
        ) {
            Text(t("编辑 JSON", "Edit JSON"))
        }
    }
    if (rules.length() > 0) {
        Spacer(Modifier.height(10.dp))
        SectionCard {
            val previewCount = rules.length().coerceAtMost(30)
            repeat(previewCount) { i ->
                val r = rules.getJSONObject(i)
                val out = r.getString("outbound")
                val outColor = when (out) {
                    "direct" -> goodColor
                    "block" -> colors.error
                    else -> colors.primary
                }
                Row(Modifier.fillMaxWidth().padding(start = 15.dp, end = 6.dp, top = 11.dp, bottom = 11.dp),
                    verticalAlignment = Alignment.CenterVertically) {
                    val simple = r.simpleKind() != null
                    val action = if (simple) t("编辑规则 ${i + 1}", "Edit rule ${i + 1}") else t("编辑 JSON", "Edit JSON")
                    Column(Modifier.weight(1f).clickable(role = Role.Button, onClickLabel = action) {
                        if (simple) editing = i else show("rules")
                    }, verticalArrangement = Arrangement.spacedBy(4.dp)) {
                        Row(horizontalArrangement = Arrangement.spacedBy(6.dp), verticalAlignment = Alignment.CenterVertically) {
                            BadgePill("#${i + 1}", colors.onSurfaceVariant, colors.surfaceContainerHigh)
                            BadgePill(outboundLabel(out), outColor, outColor.copy(alpha = if (isDarkSurface) 0.18f else 0.11f))
                        }
                        Hint(ruleText(r))
                    }
                    if (rules.length() > 1) {
                        IconButton(onClick = {
                            model.save { it.copy(rules = reorderRulesJson(it.rules, i, i - 1)) }
                        }, enabled = i > 0, modifier = Modifier.size(36.dp)) {
                            Icon(Ink.up, t("上移规则 ${i + 1}", "Move rule ${i + 1} up"), Modifier.size(17.dp))
                        }
                        IconButton(onClick = {
                            model.save { it.copy(rules = reorderRulesJson(it.rules, i, i + 1)) }
                        }, enabled = i < rules.length() - 1, modifier = Modifier.size(36.dp)) {
                            Icon(Ink.down, t("下移规则 ${i + 1}", "Move rule ${i + 1} down"), Modifier.size(17.dp))
                        }
                    }
                    IconButton(onClick = { deleting = i }, modifier = Modifier.size(36.dp)) {
                        Icon(Ink.delete, t("删除规则 ${i + 1}", "Remove rule ${i + 1}"), Modifier.size(17.dp),
                            tint = colors.onSurfaceVariant)
                    }
                }
                if (i < previewCount - 1) InsetDivider(start = 15.dp)
            }
        }
    }
    if (rules.length() > 30) {
        Spacer(Modifier.height(6.dp))
        Box(Modifier.padding(horizontal = 6.dp)) {
            Hint(t("仅预览前 30 条。完整列表请打开 JSON。", "Previewing 30 rules. Open JSON for the full list."))
        }
    }
}

internal fun Profile.saveRule(kind: String, value: String, target: String, index: Int? = null): Profile {
    require(kind in kinds)
    val list = JSONArray(rules)
    val test: Any = if (kind == "port") value.toInt() else value.trim()
    val rule = JSONObject().put(kind, test).put("outbound", target)
    if (index == null) list.put(rule) else {
        val prior = list.getJSONObject(index)
        require(prior.simpleKind() != null)
        if (prior.has("name")) rule.put("name", prior.get("name"))
        list.put(index, rule)
    }
    return copy(rules = list.toString())
}

@Composable fun RulePanel(p: Profile, model: AppModel, dismiss: () -> Unit, index: Int? = null) {
    val original = remember { index?.let { JSONArray(p.rules).getJSONObject(it) } }
    var kind by remember { mutableStateOf(original?.simpleKind() ?: "suffix") }
    var value by remember { mutableStateOf(original?.get(kind)?.toString().orEmpty()) }
    var target by remember { mutableStateOf(original?.getString("outbound") ?: "proxy") }
    val named = remember(p.nodes, p.upstreams) {
        p.nodes.map { it.name } + JSONObject(p.upstreams).keys().asSequence().toList()
    }
    var expanded by remember { mutableStateOf(false) }
    val valid = when (kind) {
        "port" -> value.toIntOrNull() in 1..65535
        "network" -> value in listOf("tcp", "udp")
        else -> value.isNotBlank()
    }
    val title = if (index == null) t("添加路由规则", "Add routing rule") else t("编辑路由规则", "Edit routing rule")
    Panel(title, dismiss, onApply = {
        model.save(completed = dismiss) {
            require(it.rules == p.rules)
            it.saveRule(kind, value, target, index)
        }
    }, enabled = valid) {
        Hint(rulePriority(p.mode))
        Choices(kinds, kind) {
            if (it != kind) {
                kind = it
                value = if (it == "network") "tcp" else ""
            }
        }
        if (kind == "network") {
            Choices(listOf("tcp", "udp"), value.ifBlank { "tcp" }) { value = it }
        } else {
            val placeholder = when (kind) {
                "suffix" -> "example.org"
                "domain" -> "api.example.org"
                "keyword" -> "cdn"
                "ip" -> "192.0.2.1"
                "cidr" -> "192.0.2.0/24"
                "port" -> "443"
                else -> ""
            }
            OutlinedTextField(
                value, { value = if (kind == "port") it.filter(Char::isDigit).take(5) else it },
                Modifier.fillMaxWidth(),
                label = { Text(label(kind)) },
                placeholder = { Text(placeholder) },
                keyboardOptions = KeyboardOptions(
                    keyboardType = if (kind == "port") KeyboardType.Number else KeyboardType.Uri,
                    autoCorrectEnabled = false,
                ),
                singleLine = true,
            )
            if (kind == "port" && value.isNotEmpty() && value.toIntOrNull() !in 1..65535) {
                Hint(t("端口范围 1–65535。", "Port must be between 1 and 65535."), true)
            }
        }
        Subhead(t("出站", "Outbound"))
        Choices(destinations, target, caption = { outboundLabel(it) }) {
            target = it
            expanded = false
        }
        if (named.isNotEmpty()) {
            val selection = if (target in destinations) t("指定节点或其他出站", "Use a named outbound") else target
            Option(Ink.nodes, selection, trailing = {
                Icon(if (expanded) Icons.Rounded.ExpandLess else Icons.Rounded.ExpandMore, null)
            }) { expanded = !expanded }
            if (expanded) {
                var search by remember { mutableStateOf("") }
                if (named.size > 6) SearchLine(search, t("搜索出站", "Find outbound")) { search = it }
                val matches = named.filter { it.contains(search, ignoreCase = true) }
                if (matches.isEmpty()) Hint(t("没有匹配的出站", "No matching outbounds"))
                Choices(matches, target, caption = { it }) {
                    target = it
                    expanded = false
                }
            }
        }
    }
}

internal fun dnsForm(
    resolver: String, host: String, bootstrap: String, strategy: String, fake: Boolean, advanced: String,
    viaProxy: Boolean = false,
): String {
    val config = if (resolver == "custom") JSONObject(boundedJson(advanced)) else {
        val endpoint = when (resolver) {
            "dns_system" -> "system"
            "dns_proxy" -> "lyris://proxy"
            "doh" -> host.trim().also { require(it.startsWith("https://")) }
            "dot" -> host.trim().let { if ("://" in it) it else "tls://$it" }
                .also { require(it.startsWith("tls://")) }
            else -> error("Unsupported resolver")
        }
        val server = JSONObject().put("tag", "default").put("address", endpoint)
        if (resolver == "doh" || resolver == "dot") {
            val url = java.net.URI(endpoint)
            require(!url.host.isNullOrBlank() && url.userInfo == null && url.fragment == null)
            require(bootstrap.isNotBlank() || url.host.matches(Regex("[0-9.]+")) || ':' in url.host)
            if (bootstrap.isNotBlank()) server.put("bootstrap", bootstrap.trim())
            if (viaProxy) server.put("via", "proxy")
        }
        JSONObject().put("servers", JSONArray().put(server))
    }
    config.put("strategy", strategy)
    if (fake && config.optJSONObject("fake_ip") == null) config.put("fake_ip", JSONObject())
    if (!fake) config.remove("fake_ip")
    return config.toString()
}

@Composable fun DnsPanel(p: Profile, model: AppModel, dismiss: () -> Unit) {
    val defaults = if (p.mode == "direct") """{"servers":[{"tag":"default","address":"system"}]}"""
        else """{"servers":[{"tag":"default","address":"lyris://proxy"}]}"""
    val initial = remember { JSONObject(p.dns.ifBlank { defaults }) }
    val first = initial.optJSONArray("servers")?.optJSONObject(0)
    val address = first?.optString("address").orEmpty()
    val simple = first?.optString("tag") == "default" && initial.getJSONArray("servers").length() == 1 &&
        initial.keys().asSequence().all { it == "strategy" || it == "servers" || it == "fake_ip" } &&
        first.keys().asSequence().all { it == "tag" || it == "address" || it == "bootstrap" || it == "via" } &&
        (initial.optJSONObject("fake_ip")?.length() ?: 0) == 0
    var resolver by remember {
        mutableStateOf(when {
            p.dns.isBlank() -> "dns_auto"
            !simple -> "custom"
            address == "system" -> "dns_system"
            address == "lyris://proxy" -> "dns_proxy"
            address.startsWith("https://") -> "doh"
            address.startsWith("tls://") -> "dot"
            else -> "custom"
        })
    }
    var host by remember { mutableStateOf(if (resolver == "doh" || resolver == "dot") address else "") }
    var bootstrap by remember { mutableStateOf(first?.optString("bootstrap").orEmpty()) }
    var viaProxy by remember {
        mutableStateOf(
            if (resolver == "doh" || resolver == "dot") first?.optString("via") == "proxy"
            else p.mode != "direct" && p.nodes.isNotEmpty()
        )
    }
    var mode by remember { mutableStateOf(initial.optString("strategy", "auto")) }
    var fake by remember { mutableStateOf(initial.optJSONObject("fake_ip") != null) }
    var edit by remember { mutableStateOf(JSONObject(initial.toString()).apply { remove("strategy") }.toString(2)) }
    val prepared = remember(resolver, host, bootstrap, mode, fake, edit, viaProxy) {
        if (resolver == "dns_auto") ""
        else runCatching { dnsForm(resolver, host, bootstrap, mode, fake, edit, viaProxy && p.nodes.isNotEmpty()) }.getOrNull()
    }
    Panel(t("DNS 配置", "DNS settings"), dismiss, onApply = {
        model.save(completed = dismiss) { it.copy(dns = requireNotNull(prepared)) }
    }, enabled = prepared != null) {
        Subhead(t("解析服务", "Resolver"))
        Choices(listOf("dns_auto", "dns_proxy", "dns_system", "doh", "dot", "custom"), resolver) { next ->
            if (next != resolver) {
                if (next == "custom" && !prepared.isNullOrEmpty() && simple) {
                    edit = JSONObject(prepared).apply { remove("strategy") }.toString(2)
                }
                if (next != "custom") {
                    host = ""
                    bootstrap = ""
                    viaProxy = p.mode != "direct" && p.nodes.isNotEmpty()
                }
                resolver = next
            }
        }
        when (resolver) {
            "dns_auto" -> if (p.root && p.mode == "proxy" && p.sharing.isEmpty()) {
                Hint(t("Root 全局代理使用临时地址（FakeIP），连接时由节点解析域名。选择“代理”可改用真实地址。",
                    "Root proxy mode uses temporary addresses (FakeIP). The exit resolves names on connection. Choose Proxy for real addresses."))
            } else Hint(t("全局直连使用系统 DNS，其余模式通过代理解析。",
                "Direct uses system DNS. Other modes use the proxy."))
            "dns_proxy" -> Hint(p.chain?.path ?: t("使用代理出站解析", "Resolve through the proxy"))
            "dns_system" -> Hint(t("系统解析可能暴露查询域名。", "The system resolver may see your queries."))
            "doh", "dot" -> {
                OutlinedTextField(host, { host = it.trim() }, Modifier.fillMaxWidth(), singleLine = true,
                    label = { Text(if (resolver == "doh") "HTTPS URL" else t("TLS 主机", "TLS host")) },
                    placeholder = { Text(if (resolver == "doh") "https://dns.google/dns-query" else "dns.google") })
                OutlinedTextField(bootstrap, { bootstrap = it.trim() }, Modifier.fillMaxWidth(), singleLine = true,
                    label = { Text(t("引导 IP", "Bootstrap IP")) },
                    placeholder = { Text("8.8.8.8") })
                if (p.nodes.isNotEmpty()) {
                    Toggle(
                        Icons.Rounded.Public,
                        t("通过代理连接", "Connect via proxy"),
                        t("经代理隧道访问海外 DNS（如 Google / Cloudflare DNS）。",
                            "Tunnel DNS queries through the proxy node (recommended for Google / Cloudflare DNS)."),
                        viaProxy,
                    ) { viaProxy = it }
                }
                Hint(if (viaProxy && p.nodes.isNotEmpty()) {
                    t("经当前代理隧道加密连接。域名地址必须填写引导 IP（或直接填 IP）。",
                        "Encrypted over the active proxy tunnel. A hostname requires a bootstrap IP (or use an IP directly).")
                } else {
                    t("直连加密解析器。域名地址必须填写引导 IP。", "Connects directly with TLS. A resolver hostname requires a bootstrap IP.")
                })
            }
            else -> {
                JsonField(edit, { edit = it }, t("解析器与规则", "Resolvers and rules"))
                Hint(t("可设置 system、lyris://proxy、udp://、tcp://、tls:// 和 https://（支持 via:\"proxy\" 走代理）。",
                    "Supports system, lyris://proxy, udp://, tcp://, tls:// and https:// (add via:\"proxy\" to tunnel)."))
            }
        }
        if (!simple && resolver != "custom") {
            Hint(t("保存将替换原有的自定义解析规则。", "Saving replaces your custom resolver rules."), true)
        }
        if (resolver != "dns_auto") {
            Subhead(t("地址策略", "Address policy"))
            Choices(listOf("auto", "ipv4_first", "ipv6_first", "ipv4_only", "ipv6_only"), mode) { mode = it }
            Toggle(Icons.Rounded.Link, "FakeIP", t("仅对内核接管的 DNS 生效。", "Only for DNS handled by Lyris."), fake) { fake = it }
        }
        if (p.root || p.vpn) Hint(t("私人 DNS 或应用内 DoH 可能绕过 53 端口。", "Private DNS and app-level DoH may bypass port 53."))
    }
}

@Composable fun RuleNotices(dismiss: () -> Unit) {
    val assets = androidx.compose.ui.platform.LocalContext.current.assets
    val notices by produceState<List<String>>(emptyList(), assets) {
        value = withContext(Dispatchers.IO) {
            assets.list("rules/mainland").orEmpty().filter {
                it == "README.md" || it == "pins.json" || it.matches(Regex("LICENSE-[A-Za-z0-9.-]+\\.txt"))
            }.sortedBy { if (it == "README.md") "" else it }
        }
    }
    var selection by remember { mutableStateOf<String?>(null) }
    val body by produceState("", selection) {
        value = withContext(Dispatchers.IO) {
            val source = selection
            if (source == null || source !in notices) "" else runCatching {
                assets.open("rules/mainland/$source").use { it.bounded().decodeToString() }
            }.getOrDefault("")
        }
    }
    Panel(t("离线规则与许可证", "Offline rules and licenses"), dismiss) {
        if (selection == null) notices.forEach { name ->
            TextButton(onClick = { selection = name }) { Text(name) }
        } else {
            TextButton(onClick = { selection = null }) { Text(t("返回列表", "Back to list")) }
            Text(body, style = MaterialTheme.typography.bodySmall)
        }
    }
}

@Composable fun JsonField(value: String, update: (String) -> Unit, title: String) {
    OutlinedTextField(value, { if (it.length <= MAX_CONFIG) update(it) },
        Modifier.fillMaxWidth(), minLines = 4, maxLines = 12, label = { Text(title) },
        textStyle = MaterialTheme.typography.bodySmall.copy(fontFamily = FontFamily.Monospace))
}

@Composable fun TracePanel(p: Profile, model: AppModel, dismiss: () -> Unit) {
    var host by remember { mutableStateOf("cp.cloudflare.com") }
    var port by remember { mutableStateOf("443") }
    var network by remember { mutableStateOf("tcp") }
    var advanced by remember { mutableStateOf(false) }
    var details by remember { mutableStateOf(false) }
    var result by remember(host, port, network) { mutableStateOf<JSONObject?>(null) }
    var waiting by remember { mutableStateOf(false) }
    val portNumber = port.toIntOrNull()
    Panel(t("连接诊断", "Connection diagnostics"), dismiss) {
        OutlinedTextField(host, { host = it.trim() }, singleLine = true, modifier = Modifier.fillMaxWidth(),
            enabled = !waiting, label = { Text(t("域名或 IP", "Domain or IP")) })
        TextButton(onClick = { advanced = !advanced }) {
            Text(if (advanced) t("收起端口和协议", "Hide port and protocol") else "$network · $port")
        }
        if (advanced) {
            OutlinedTextField(port, { port = it.filter(Char::isDigit).take(5) }, singleLine = true,
                enabled = !waiting, modifier = Modifier.fillMaxWidth(),
                keyboardOptions = KeyboardOptions(keyboardType = KeyboardType.Number),
                label = { Text(t("端口", "Port")) })
            Choices(listOf("tcp", "udp"), network) { if (!waiting) network = it }
        }
        Row(horizontalArrangement = Arrangement.spacedBy(10.dp)) {
            Button(onClick = {
                model.perform {
                    waiting = true
                    result = null
                    try { result = model.native.dns(p, host) }
                    catch (e: kotlinx.coroutines.CancellationException) { throw e }
                    catch (_: Exception) { result = JSONObject().put("failed", true) }
                    finally { waiting = false }
                }
            }, enabled = !waiting && host.isNotBlank(), shape = CircleShape) { Text(t("查询 DNS", "Test DNS")) }
            FilledTonalButton(onClick = {
                model.perform {
                    waiting = true
                    result = null
                    try { result = model.native.route(p, host, requireNotNull(portNumber), network) }
                    finally { waiting = false }
                }
            }, enabled = !waiting && host.isNotBlank() && portNumber in 1..65535, shape = CircleShape) {
                Text(t("查看路由", "Check route"))
            }
        }
        if (waiting) LinearProgressIndicator(Modifier.fillMaxWidth())
        val report = result
        when {
            report == null -> Hint(t("DNS 查询会联网。查看路由只检查当前规则。", "DNS uses the network. Routing checks local rules only."))
            report.optBoolean("failed") -> Hint(t("查询失败。请检查节点连接和 DNS 设置。", "Lookup failed. Check your proxy and DNS settings."), true)
            report.has("answers") -> {
                val answers = report.getJSONArray("answers")
                Text(t("解析成功", "Resolved"), fontWeight = FontWeight.SemiBold)
                Text((0 until answers.length()).joinToString("\n") { answers.getString(it) }, fontFamily = FontFamily.Monospace)
                Hint(t("这是配置的解析器返回的地址。应用流量是否被接管，请查看状态页。", "These addresses come from your resolver. Check Status for traffic capture."))
            }
            else -> Text(t("流量去向", "Outbound") + " · " + outboundLabel(report.optString("outbound")),
                fontWeight = FontWeight.SemiBold)
        }
        if (report != null && !report.optBoolean("failed")) {
            TextButton(onClick = { details = !details }) {
                Text(if (details) t("收起详情", "Hide details") else t("技术详情", "Technical details"))
            }
            if (details) Text(report.toString(2), style = MaterialTheme.typography.bodySmall, fontFamily = FontFamily.Monospace)
        }
    }
}
