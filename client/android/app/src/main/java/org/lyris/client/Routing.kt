package org.lyris.client

import androidx.compose.foundation.layout.*
import androidx.compose.foundation.background
import androidx.compose.foundation.clickable
import androidx.compose.foundation.selection.selectable
import androidx.compose.foundation.selection.selectableGroup
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.ui.Alignment
import androidx.compose.ui.draw.clip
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

import androidx.compose.foundation.border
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
    Column(Modifier.fillMaxWidth().selectableGroup().padding(vertical = 4.dp),
        verticalArrangement = Arrangement.spacedBy(10.dp)) {
        for (modes in MODES.chunked(2)) {
            Row(horizontalArrangement = Arrangement.spacedBy(10.dp)) {
                for (mode in modes) {
                    val active = mode == current
                    val tint = if (active) colors.primary else colors.onSurface
                    Surface(
                        modifier = Modifier.weight(1f).clip(RoundedCornerShape(20.dp))
                            .selectable(active, role = Role.RadioButton) { if (!active) choose(mode) },
                        shape = RoundedCornerShape(20.dp),
                        color = if (active) colors.primaryContainer else colors.surfaceContainerLow,
                        border = cardBorder(active),
                    ) {
                        Row(Modifier.heightIn(min = 60.dp).padding(horizontal = 13.dp, vertical = 12.dp),
                            verticalAlignment = Alignment.CenterVertically) {
                            Box(
                                Modifier.size(34.dp).background(
                                    if (active) colors.primary.copy(alpha = if (isDarkSurface) 0.24f else 0.14f)
                                    else colors.surfaceContainerHigh,
                                    RoundedCornerShape(10.dp),
                                ),
                                contentAlignment = Alignment.Center,
                            ) {
                                Icon(when (mode) {
                                    "proxy" -> Ink.nodes
                                    "rules" -> Ink.routes
                                    "mainland" -> Ink.globe
                                    else -> Ink.direct
                                }, null, Modifier.size(18.dp), tint)
                            }
                            Spacer(Modifier.width(10.dp))
                            Text(label(mode), color = tint,
                                fontWeight = if (active) FontWeight.SemiBold else FontWeight.Medium,
                                fontSize = 14.sp, lineHeight = 18.sp, maxLines = 2, overflow = TextOverflow.Ellipsis)
                        }
                    }
                }
            }
        }
    }
}

@Composable fun Routes(p: Profile, model: AppModel, show: (String) -> Unit) {
    val rules = remember(p.rules) { JSONArray(p.rules) }
    var expanded by rememberSaveable(p.mode) { mutableStateOf(p.mode == "rules") }
    Column(Modifier.fillMaxSize().verticalScroll(rememberScrollState()).padding(bottom = 24.dp)) {
        Heading(t("路由", "Routing"))
        Subhead(t("流量处理", "Traffic mode"))
        TrafficModes(p.mode) { mode -> model.save { it.copy(mode = mode) } }
        Spacer(Modifier.height(6.dp))
        Box(Modifier.padding(horizontal = 6.dp)) {
            Hint(when (p.mode) {
                "mainland" -> t("中国大陆直连，其他流量走代理。", "Mainland China goes direct. Other traffic uses the proxy.")
                "rules" -> t("自上而下首次匹配。未命中时使用代理。", "First match wins. Unmatched traffic uses the proxy.")
                "direct" -> t("访问目标时不经过代理节点。", "Connect to destinations without a proxy node.")
                else -> if (p.chain == null) t("默认通过首选节点转发。", "Send traffic through the preferred node.")
                    else p.chain!!.path
            })
        }
        if (p.mode == "mainland") TextButton(onClick = { show("notices") }) {
            Text(t("离线规则与许可证", "Offline rules and licenses"))
        }
        Subhead(t("网络", "Network"))
        SectionCard {
            if (p.root) {
                Toggle(Icons.Rounded.Lan, t("跳过局域网", "Bypass LAN"),
                    t("Root 接管时保留私有网络访问", "Preserve access to private networks in root mode"), p.lan, inCard = true) { v ->
                    model.save { it.copy(lan = v) }
                }
                InsetDivider()
            }
            Option(Ink.globe, "DNS", if (p.dns.isBlank()) {
                if (p.mode == "direct") t("自动 · 系统", "Auto · System") else t("自动 · 通过代理查询", "Auto · Via proxy")
            } else label("custom"), selected = p.dns.isNotBlank(), inCard = true) { show("dns") }
            InsetDivider()
            Option(Ink.search, t("路由与 DNS 诊断", "Route and DNS diagnostics"),
                inCard = true) { show("route") }
        }
        Spacer(Modifier.height(14.dp))
        SectionCard {
            Option(Ink.routes, t("自定义规则", "Custom rules") + " · ${rules.length()}",
                rulePriority(p.mode), inCard = true, trailing = {
                    Icon(if (expanded) Icons.Rounded.ExpandLess else Icons.Rounded.ExpandMore,
                        t(if (expanded) "收起规则" else "展开规则", if (expanded) "Collapse rules" else "Expand rules"),
                        tint = colors.onSurfaceVariant)
                }) { expanded = !expanded }
            if (expanded) {
                InsetDivider()
                Option(Icons.AutoMirrored.Rounded.AltRoute, t("其他出站", "Other outbounds"),
                    "HTTP CONNECT · SOCKS5", inCard = true) { show("upstreams") }
            }
        }
        if (expanded) RuleList(p, rules, model, show)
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
    resolver: String, address: String, bootstrap: String, strategy: String, fake: Boolean, advanced: String,
): String {
    val config = if (resolver == "custom") JSONObject(boundedJson(advanced)) else {
        val endpoint = when (resolver) {
            "dns_system" -> "system"
            "dns_proxy" -> "lyris://proxy"
            "doh" -> address.trim().also { require(it.startsWith("https://")) }
            "dot" -> address.trim().let { if ("://" in it) it else "tls://$it" }
                .also { require(it.startsWith("tls://")) }
            else -> error("Unsupported resolver")
        }
        val server = JSONObject().put("tag", "default").put("address", endpoint)
        if (resolver == "doh" || resolver == "dot") {
            val url = java.net.URI(endpoint)
            require(!url.host.isNullOrBlank() && url.userInfo == null && url.fragment == null)
            require(bootstrap.isNotBlank() || url.host.matches(Regex("[0-9.]+")) || ':' in url.host)
            if (bootstrap.isNotBlank()) server.put("bootstrap", bootstrap.trim())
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
        first.keys().asSequence().all { it == "tag" || it == "address" || it == "bootstrap" } &&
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
    var mode by remember { mutableStateOf(initial.optString("strategy", "auto")) }
    var fake by remember { mutableStateOf(initial.optJSONObject("fake_ip") != null) }
    var edit by remember { mutableStateOf(JSONObject(initial.toString()).apply { remove("strategy") }.toString(2)) }
    val prepared = remember(resolver, host, bootstrap, mode, fake, edit) {
        if (resolver == "dns_auto") ""
        else runCatching { dnsForm(resolver, host, bootstrap, mode, fake, edit) }.getOrNull()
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
                }
                resolver = next
            }
        }
        when (resolver) {
            "dns_auto" -> Hint(t("跟随路由模式。全局直连使用系统 DNS，其余模式通过代理解析。",
                "Use system DNS in Direct mode and proxy DNS in all other modes."))
            "dns_proxy" -> Hint(p.chain?.path ?: t("使用代理出站解析", "Resolve through the proxy"))
            "dns_system" -> Hint(t("系统解析可能暴露查询域名。", "The system resolver may see your queries."))
            "doh", "dot" -> {
                OutlinedTextField(host, { host = it.trim() }, Modifier.fillMaxWidth(), singleLine = true,
                    label = { Text(if (resolver == "doh") "HTTPS URL" else t("TLS 主机", "TLS host")) },
                    placeholder = { Text(if (resolver == "doh") "https://resolver.example/dns-query" else "resolver.example") })
                OutlinedTextField(bootstrap, { bootstrap = it.trim() }, Modifier.fillMaxWidth(), singleLine = true,
                    label = { Text(t("引导 IP", "Bootstrap IP")) })
                Hint(t("直连加密解析器。域名地址必须填写引导 IP。", "Connects directly with TLS. A resolver hostname requires a bootstrap IP."))
            }
            else -> {
                JsonField(edit, { edit = it }, t("解析器与规则", "Resolvers and rules"))
                Hint(t("可设置 system、lyris://proxy、udp://、tcp://、tls:// 和 https://。",
                    "Supports system, lyris://proxy, udp://, tcp://, tls:// and https://."))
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
    var host by remember { mutableStateOf("") }
    var port by remember { mutableStateOf("443") }
    var network by remember { mutableStateOf("tcp") }
    var result by remember { mutableStateOf("") }
    val portNumber = port.toIntOrNull()
    Panel(t("路由与 DNS 诊断", "Route and DNS diagnostics"), dismiss) {
        OutlinedTextField(host, { host = it.trim(); result = "" }, singleLine = true, modifier = Modifier.fillMaxWidth(),
            label = { Text(t("域名或 IP", "Domain or IP")) })
        OutlinedTextField(port, { port = it.filter(Char::isDigit).take(5); result = "" }, singleLine = true, modifier = Modifier.fillMaxWidth(),
            keyboardOptions = KeyboardOptions(keyboardType = KeyboardType.Number),
            label = { Text(t("端口", "Port")) })
        Choices(listOf("tcp", "udp"), network) { network = it; result = "" }
        Row(horizontalArrangement = Arrangement.spacedBy(10.dp)) {
            Button(onClick = {
                model.perform { result = model.native.route(p, host, requireNotNull(portNumber), network).toString(2) }
            }, enabled = host.isNotBlank() && portNumber in 1..65535, shape = CircleShape) { Text(t("匹配", "Match")) }
            FilledTonalButton(onClick = {
                model.perform { result = model.native.dns(p, host).toString(2) }
            }, enabled = host.isNotBlank(), shape = CircleShape) { Text(t("查询 DNS", "DNS query")) }
        }
        if (result.isBlank()) Hint(t("匹配不发送流量。查询 DNS 将实际联网。", "Match works offline. DNS query contacts your resolver."))
        else Box(
            Modifier.fillMaxWidth().background(colors.surfaceContainerHigh, RoundedCornerShape(14.dp))
                .border(1.dp, colors.outlineVariant, RoundedCornerShape(14.dp)).padding(12.dp),
        ) {
            Text(result, style = MaterialTheme.typography.bodySmall, fontFamily = FontFamily.Monospace)
        }
    }
}
