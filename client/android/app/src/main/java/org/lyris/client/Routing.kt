package org.lyris.client

import androidx.compose.ui.draw.clip
import androidx.compose.foundation.border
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
            for (mode in listOf("proxy", "mainland")) {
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
                    Icon(if (mode == "proxy") Ink.nodes else Ink.globe, null, Modifier.size(21.dp),
                        if (active) colors.primary else colors.onSurfaceVariant)
                    Column(Modifier.weight(1f), verticalArrangement = Arrangement.spacedBy(3.dp)) {
                        Text(label(mode), fontSize = 15.sp, fontWeight = FontWeight.SemiBold)
                        Text(when (mode) {
                            "proxy" -> t("所有接管的流量都走所选节点", "Send all captured traffic through the selected proxy")
                            else -> t("国内网站和 IP 直连，其他走代理；自定义规则优先",
                                "China sites and IPs direct, others proxied. Custom rules come first.")
                        }, fontSize = 13.sp, lineHeight = 18.sp, color = colors.onSurfaceVariant)
                    }
                    RadioButton(selected = active, onClick = null)
                }
            }
        }
    }
}

@Composable fun Routes(p: Profile, model: AppModel, state: EngineState, show: (String) -> Unit) {
    val rules = remember(p.rules) { JSONArray(p.rules) }
    var expanded by rememberSaveable { mutableStateOf(false) }
    Column(Modifier.fillMaxSize().verticalScroll(rememberScrollState()).padding(bottom = 24.dp)) {
        Heading(t("路由", "Routing"))
        Subhead(t("分流方式", "Routing mode"))
        TrafficModes(p.mode) { mode -> model.save { it.copy(mode = mode) } }
        if (p.mode == "mainland") {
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
        Subhead(t("接管方式", "Network mode"))
        SectionCard {
            Column(Modifier.fillMaxWidth().padding(horizontal = 15.dp, vertical = 14.dp),
                verticalArrangement = Arrangement.spacedBy(10.dp)) {
                val mode = if (p.root) "root_mode" else "vpn_mode"
                val activeBg = if (isDarkSurface) colors.primaryContainer else colors.surfaceContainerLow
                Row(
                    Modifier.fillMaxWidth().selectableGroup()
                        .background(colors.surfaceContainerHigh, CircleShape)
                        .padding(4.dp),
                    horizontalArrangement = Arrangement.spacedBy(4.dp),
                ) {
                    for (option in networkModes) {
                        val active = mode == option
                        Box(
                            Modifier.weight(1f).heightIn(min = 38.dp).clip(CircleShape)
                                .background(if (active) activeBg else androidx.compose.ui.graphics.Color.Transparent)
                                .then(if (active) Modifier.border(1.dp, colors.primary.copy(alpha = 0.4f), CircleShape) else Modifier)
                                .selectable(active, role = Role.RadioButton) {
                                    when {
                                        mode == option -> Unit
                                        state.running || state.busy -> model.message("切换前请先停止代理", "Stop the current session before switching")
                                        option == "root_mode" -> model.save { it.copy(root = true, vpn = false) }
                                        else -> model.save { it.copy(root = false, vpn = true) }
                                    }
                                },
                            contentAlignment = Alignment.Center,
                        ) {
                            Text(
                                label(option), fontSize = 13.5.sp,
                                fontWeight = if (active) FontWeight.SemiBold else FontWeight.Medium,
                                color = if (active) colors.primary else colors.onSurfaceVariant,
                            )
                        }
                    }
                }
                Hint(when {
                    p.root -> t("Root · bpf2socks，退出应用后独立运行", "Root · bpf2socks stays active after closing the app")
                    else -> t("启动时请求 VPN 权限，关闭其他 VPN 后使用", "Requests VPN permission on start. Disconnect other VPNs first.")
                })
            }
        }
        Subhead(t("连接设置", "Connection"))
        SectionCard {
            Option(Ink.globe, t("域名解析", "DNS"), when (dnsChoice(p.dns)) {
                "dns_auto" -> if (p.mode == "mainland") t("自动 · 223.5.5.5 直连", "Auto · 223.5.5.5 direct")
                    else t("自动 · 223.5.5.5 经代理", "Auto · 223.5.5.5 via proxy")
                else -> t("自定义 DNS", "Custom DNS")
            }, inCard = true) { show("dns") }
            InsetDivider()
            val hostCount = remember(p.hosts) { hostRows(p.hosts).size }
            Option(Ink.edit, t("Host DNS", "Host DNS"),
                if (hostCount == 0) t("未设置", "Not set") else t("已设置 $hostCount 条", "$hostCount entries"),
                inCard = true) { show("hosts") }
            if (p.root) {
                InsetDivider()
                Toggle(Icons.Rounded.Lan, t("跳过局域网", "Bypass LAN"),
                    t("直接访问路由器等本地设备", "Reach devices on your local network directly"), p.lan, inCard = true) { v ->
                    model.save { it.copy(lan = v) }
                }
            }
        }
    }
}

@Composable internal fun rulePriority(mode: String): String = when (mode) {
    "mainland" -> t("从上到下优先匹配；未命中时国内直连、国外走代理",
        "First match wins; otherwise China direct and foreign proxy")
    else -> t("全局代理下不生效，切换到规则分流后生效", "Unused by global proxy. Switch to rule split to apply.")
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

// Only an empty setting follows mode changes. Preserve explicit resolver profiles.
internal fun dnsChoice(dns: String) = if (dns.isBlank()) "dns_auto" else "dns_custom"

internal fun dnsCustomText(dns: String): String {
    if (dns.isBlank()) return ""
    val j = runCatching { JSONObject(dns) }.getOrNull() ?: return ""
    val servers = j.optJSONArray("servers") ?: return dns
    if (servers.length() != 1) return dns
    val server = servers.getJSONObject(0)
    val address = server.optString("address")
    return when {
        address.startsWith("udp://") && server.optString("via").isBlank() -> address.removePrefix("udp://")
        address.startsWith("tls://") -> address.removePrefix("tls://")
        address.startsWith("https://") -> address
        else -> dns
    }
}

private fun isIpLiteral(value: String): Boolean {
    val host = value.trim().removePrefix("[").removeSuffix("]")
    val v4 = host.matches(Regex("""\d{1,3}(\.\d{1,3}){3}""")) && host.split('.').all { it.toInt() in 0..255 }
    val v6 = ':' in host && host.matches(Regex("""[0-9a-fA-F:.]+""")) && host.count { it == ':' } >= 2
    return v4 || v6
}

internal fun dnsFromInput(
    text: String,
    resolve: (String) -> String? = { host ->
        runCatching {
            val all = java.net.InetAddress.getAllByName(host)
            (all.firstOrNull { it is java.net.Inet4Address } ?: all.firstOrNull())?.hostAddress
        }.getOrNull()
    },
): String? {
    val value = text.trim()
    if (value.isEmpty()) return null
    if (value.startsWith("{")) return runCatching {
        val j = JSONObject(boundedJson(value))
        require(j.getJSONArray("servers").length() >= 1)
        j.toString()
    }.getOrNull()
    if (isIpLiteral(value)) {
        val endpoint = if (':' in value) "udp://[${value.removePrefix("[").removeSuffix("]")}]" else "udp://$value"
        return JSONObject().put("servers", JSONArray().put(JSONObject().put("tag", "default").put("address", endpoint))).toString()
    }
    if ("://" in value) {
        // Accept a pasted resolver URL: DoT or DoH (optionally with an IP).
        val uri = runCatching { java.net.URI(value) }.getOrNull() ?: return null
        val scheme = uri.scheme?.lowercase() ?: return null
        if (scheme !in setOf("tls", "https", "udp", "tcp") || uri.userInfo != null || uri.fragment != null) return null
        val host = (uri.host ?: return null).trim('[', ']')
        if (scheme != "https" && (uri.path.orEmpty().isNotEmpty() && uri.path != "/" || uri.query != null)) return null
        val server = JSONObject().put("tag", "default").put("address", value)
        if (!isIpLiteral(host)) {
            if (scheme != "tls" && scheme != "https") return null
            server.put("bootstrap", resolve(host) ?: return null).put("via", "proxy")
        } else if (scheme == "tls" || scheme == "https") {
            server.put("via", "proxy")
        }
        return JSONObject().put("servers", JSONArray().put(server)).toString()
    }
    if (!value.matches(Regex("""[0-9A-Za-z]([0-9A-Za-z.-]{0,251}[0-9A-Za-z])?""")) || '.' !in value) return null
    val bootstrap = resolve(value) ?: return null
    return JSONObject().put("servers", JSONArray().put(JSONObject().put("tag", "default")
        .put("address", "tls://$value").put("bootstrap", bootstrap).put("via", "proxy"))).toString()
}

@Composable fun DnsPanel(p: Profile, model: AppModel, state: EngineState, dismiss: () -> Unit) {
    var choice by remember { mutableStateOf(dnsChoice(p.dns)) }
    var text by remember { mutableStateOf(dnsCustomText(p.dns)) }
    // Never enable Apply with a result from the previous input.
    val input = text
    val checked = key(choice, input) {
        produceState<String?>(if (choice == "dns_auto") p.automaticDns else null) {
            if (choice != "dns_auto") {
                kotlinx.coroutines.delay(400)
                value = withContext(Dispatchers.IO) { dnsFromInput(input).orEmpty() }
            }
        }.value
    }
    val prepared = checked?.takeIf { it.isNotEmpty() }
    Panel(t("域名解析", "DNS"), dismiss, onApply = {
        val selected = if (choice == "dns_auto") "" else requireNotNull(prepared)
        model.save(completed = dismiss) { it.copy(dns = selected) }
    }, enabled = prepared != null) {
        Choices(listOf("dns_auto", "dns_custom"), choice) { choice = it }
        when (choice) {
            "dns_auto" -> if (p.mode == "mainland") {
                Hint(t("直连域名由本机向阿里 DNS（223.5.5.5）明文查询。代理连接的目标域名由出口解析。其他需要上游查询的记录也会直连。",
                    "Direct destinations and other upstream queries use unencrypted AliDNS (223.5.5.5) locally. The exit resolves proxied destinations."))
            } else {
                Hint(t("本机需要上游解析时，经代理查询阿里 DNS（223.5.5.5）。代理连接的目标域名由出口解析。",
                    "Local upstream queries use AliDNS (223.5.5.5) via the proxy. The exit resolves proxied destinations."))
            }
            else -> {
                OutlinedTextField(text, { if (it.length <= 253) text = it }, Modifier.fillMaxWidth(),
                    singleLine = true, label = { Text(t("IP、域名或解析器 URL", "IP, hostname or resolver URL")) },
                    placeholder = { Text("223.5.5.5 / dns.google") })
                Hint(t("普通 DNS（IP、UDP、TCP）直接查询。DoT 和 DoH 经代理查询，解析器域名先由系统解析。",
                    "Plain DNS (IP, UDP, TCP) connects directly. DoT and DoH use the proxy after system lookup of the resolver hostname."))
                if (text.isNotBlank() && checked == "") {
                    Hint(t("无法识别该地址或无法解析服务器域名。", "Unrecognized address or the resolver hostname cannot be resolved."), true)
                }
            }
        }
        val stats = state.stats
        if (state.running && stats.dnsAttempts != null) {
            if (stats.transparent && stats.rootDnsQueries != null) {
                val sent = stats.rootDnsSent ?: "—"
                val failures = stats.rootDnsFailures ?: "—"
                val resets = stats.networkResets ?: "—"
                Hint(t("Root UDP DNS · 收到 ${stats.rootDnsQueries}，已回传 $sent，失败响应 $failures · 网络重置 $resets",
                    "Root UDP DNS · ${stats.rootDnsQueries} received, $sent sent, $failures error replies · Network resets $resets"))
            }
            if (stats.transparent && stats.slowDirect != null && stats.slowProxy != null) {
                Hint(t("Root TCP 建连 ≥ 500 毫秒 · 直连 ${stats.slowDirect} 次，代理 ${stats.slowProxy} 次",
                    "Root TCP setup ≥ 500 ms · ${stats.slowDirect} direct, ${stats.slowProxy} proxied"))
            }
            val timeouts = stats.dnsTimeouts ?: "—"
            Hint(t("上游 DNS · 请求 ${stats.dnsAttempts}，失败 ${stats.dnsFailures}，其中超时 $timeouts",
                "Upstream DNS · ${stats.dnsAttempts} attempts, ${stats.dnsFailures} failures including $timeouts timeouts"))
            stats.dnsSlowSuccesses?.let { count ->
                Hint(t("耗时 ≥ 200 毫秒的成功解析 · $count 次", "Successful DNS replies taking ≥ 200 ms · $count"))
            }
            Hint(t("FakeIP 未命中 ${stats.fakeipMisses} · HTTPS 会话超时 ${stats.webSessionTimeouts} · H3 回退 ${stats.h3Fallbacks}",
                "FakeIP misses ${stats.fakeipMisses} · HTTPS session timeouts ${stats.webSessionTimeouts} · H3 fallbacks ${stats.h3Fallbacks}"))
        }
    }
}

internal fun hostRows(json: String): List<Pair<String, String>> = runCatching {
    val obj = JSONObject(json)
    obj.keys().asSequence().map { domain ->
        val ips = obj.optJSONArray(domain)
        domain to if (ips != null) (0 until ips.length()).joinToString(", ") { ips.optString(it) }
        else obj.optString(domain)
    }.toList()
}.getOrDefault(emptyList())

internal fun isHostName(value: String): Boolean =
    value.length in 1..253 &&
        value.matches(Regex("""[0-9A-Za-z]([0-9A-Za-z._-]{0,251}[0-9A-Za-z])?""")) &&
        !value.contains("..")

internal fun isIpAddress(value: String): Boolean = isIpLiteral(value)

internal fun hostsJson(rows: List<Pair<String, String>>): String? {
    val map = sortedMapOf<String, MutableList<String>>()
    for ((domainRaw, ipRaw) in rows) {
        val domain = domainRaw.trim().trimEnd('.').lowercase()
        val parts = ipRaw.split(',', ';', ' ', '\t').map { it.trim() }.filter { it.isNotEmpty() }
        if (domain.isEmpty() && parts.isEmpty()) continue
        if (!isHostName(domain) || parts.isEmpty()) return null
        val list = map.getOrPut(domain) { mutableListOf() }
        for (ip in parts) {
            if (!isIpAddress(ip) || list.size >= 8) return null
            if (ip !in list) list.add(ip)
        }
    }
    val out = JSONObject()
    for ((domain, ips) in map) out.put(domain, JSONArray(ips))
    return out.toString()
}

@Composable fun HostDnsPanel(p: Profile, model: AppModel, dismiss: () -> Unit) {
    var rows by remember { mutableStateOf(hostRows(p.hosts).ifEmpty { listOf("" to "") }) }
    val prepared = remember(rows) { hostsJson(rows) }
    Panel(t("Host DNS", "Host DNS"), dismiss, onApply = {
        model.save(completed = dismiss) { it.copy(hosts = requireNotNull(prepared)) }
    }, enabled = prepared != null) {
        Hint(t("为指定域名固定 IP（例如 a.com → 1.1.1.1），优先于自动解析与 FakeIP。多个 IP 用逗号分隔。",
            "Pin a hostname to an IP (for example a.com -> 1.1.1.1). Takes precedence over DNS and FakeIP. Separate multiple IPs with commas."))
        Column(verticalArrangement = Arrangement.spacedBy(8.dp)) {
            rows.forEachIndexed { index, (domain, ip) ->
                Row(verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(6.dp)) {
                    OutlinedTextField(domain, {
                        if (it.length <= 253) rows = rows.toMutableList().also { list -> list[index] = it.trim() to ip }
                    }, Modifier.weight(1.25f), singleLine = true, label = { Text(t("域名", "Hostname")) })
                    OutlinedTextField(ip, {
                        if (it.length <= 128) rows = rows.toMutableList().also { list -> list[index] = domain to it.trim() }
                    }, Modifier.weight(1f), singleLine = true, label = { Text("IP") },
                        placeholder = { Text("1.1.1.1, 2.2.2.2") })
                    IconButton(onClick = {
                        rows = if (rows.size == 1) listOf("" to "") else rows.filterIndexed { i, _ -> i != index }
                    }) {
                        Icon(Ink.delete, t("删除第 ${index + 1} 条", "Remove entry ${index + 1}"), tint = colors.onSurfaceVariant)
                    }
                }
            }
            FilledTonalButton(onClick = { rows = rows + ("" to "") }, enabled = rows.size < 64, shape = CircleShape) {
                Text(t("添加记录", "Add entry"))
            }
        }
        if (prepared == null) Hint(t("域名或 IP 格式不正确。", "Invalid hostname or IP address."), true)
    }
}

@Composable fun JsonField(value: String, update: (String) -> Unit, title: String) {
    OutlinedTextField(value, { if (it.length <= MAX_CONFIG) update(it) },
        Modifier.fillMaxWidth(), minLines = 4, maxLines = 12, label = { Text(title) },
        textStyle = MaterialTheme.typography.bodySmall.copy(fontFamily = FontFamily.Monospace))
}
