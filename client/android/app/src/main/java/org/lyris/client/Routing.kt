package org.lyris.client

import androidx.compose.foundation.layout.*
import androidx.compose.foundation.background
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
import androidx.compose.ui.Modifier
import androidx.compose.ui.text.font.FontFamily
import androidx.compose.ui.unit.dp
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.withContext
import org.json.JSONArray
import org.json.JSONObject

@Composable private fun TrafficModes(current: String, choose: (String) -> Unit) {
    Column(Modifier.fillMaxWidth().selectableGroup().padding(vertical = 9.dp),
        verticalArrangement = Arrangement.spacedBy(8.dp)) {
        for (modes in MODES.chunked(2)) {
            Row(horizontalArrangement = Arrangement.spacedBy(8.dp)) {
                for (mode in modes) {
                    val active = mode == current
                    val tint = if (active) colors.primary else colors.onSurface
                    Row(Modifier.weight(1f).clip(RoundedCornerShape(18.dp))
                        .background(if (active) colors.primaryContainer else colors.surfaceContainerLow)
                        .selectable(active, role = Role.RadioButton) { if (!active) choose(mode) }
                        .heightIn(min = 59.dp).padding(horizontal = 15.dp, vertical = 12.dp),
                        verticalAlignment = Alignment.CenterVertically) {
                        Icon(when (mode) {
                            "proxy" -> Ink.nodes
                            "rules" -> Ink.routes
                            "mainland" -> Ink.globe
                            else -> Ink.direct
                        }, null, Modifier.size(20.dp), tint)
                        Spacer(Modifier.width(10.dp))
                        Text(label(mode), color = tint, fontWeight = if (active) FontWeight.Medium else FontWeight.Normal,
                            fontSize = 14.sp, lineHeight = 18.sp)
                    }
                }
            }
        }
    }
}

@Composable fun Routes(p: Profile, model: AppModel, show: (String) -> Unit) {
    val rules = remember(p.rules) { JSONArray(p.rules) }
    Column(Modifier.fillMaxSize().verticalScroll(rememberScrollState()).padding(bottom = 24.dp)) {
        Heading(t("路由", "Routing")) {
            RoundAction(Ink.search, t("诊断", "Diagnostics")) { show("route") }
        }
        Subhead(t("流量处理", "Traffic mode"))
        TrafficModes(p.mode) { mode -> model.save { it.copy(mode = mode) } }
        Hint(when (p.mode) {
            "mainland" -> t("中国大陆直连，其他流量走代理。默认 DNS 经代理查询。", "Mainland China goes direct. Other traffic and default DNS use the proxy.")
            "rules" -> t("自上而下首次匹配。未命中时使用代理。", "First match wins. Unmatched traffic uses the proxy.")
            "direct" -> t("访问目标时不经过代理节点。", "Connect to destinations without a proxy node.")
            else -> if (p.chain == null) t("默认通过首选节点转发。", "Send traffic through the preferred node.")
                else p.chain!!.path
        })
        if (p.mode == "mainland") TextButton(onClick = { show("notices") }) {
            Text(t("离线规则与许可证", "Offline rules and licenses"))
        }
        Subhead(t("网络", "Network"))
        if (p.root) Toggle(Icons.Rounded.Lan, t("跳过局域网", "Bypass LAN"),
            t("Root 接管时保留私有网络访问", "Preserve access to private networks in root mode"), p.lan) { v ->
            model.save { it.copy(lan = v) }
        }
        Option(Ink.globe, "DNS", if (p.dns.isBlank()) {
            if (p.mode == "direct") label("system") else t("通过代理查询", "Via proxy")
        } else label("custom")) { show("dns") }
        Option(Ink.routes, t("其他出站", "Other outbounds"),
            "HTTP CONNECT · SOCKS5") { show("upstreams") }
        Subhead(t("路由规则", "Routing rules") + " · ${rules.length()}")
        Row {
            FilledTonalButton(onClick = { show("rule") }) {
                Icon(Ink.add, null, Modifier.size(16.dp))
                Spacer(Modifier.width(6.dp))
                Text(t("添加规则", "Add rule"))
            }
            TextButton(onClick = { show("rules") }) { Text(t("编辑 JSON", "Edit JSON")) }
        }
        repeat(rules.length().coerceAtMost(30)) { i ->
            val r = rules.getJSONObject(i)
            Option(Icons.AutoMirrored.Rounded.AltRoute, "#${i + 1}  " + label(r.getString("outbound")),
                r.optString("name").ifBlank { r.toString().take(86) }, trailing = {
                    IconButton(onClick = { model.save { it.copy(rules = JSONArray(it.rules).apply { remove(i) }.toString()) } }) {
                        Icon(Ink.delete, t("删除规则", "Remove rule"))
                    }
                })
        }
        if (rules.length() > 30) Hint(t("仅预览前 30 条。完整列表请打开 JSON。", "Previewing 30 rules. Open JSON for the full list."))
        Option(Ink.search, t("路由与 DNS 诊断", "Route and DNS diagnostics"),
            t("检查实际命中顺序与解析路径", "Check rule selection and resolver path")) { show("route") }
    }
}

@Composable fun RulePanel(p: Profile, model: AppModel, dismiss: () -> Unit) {
    var kind by remember { mutableStateOf("suffix") }
    var value by remember { mutableStateOf("") }
    var target by remember { mutableStateOf("proxy") }
    Panel(t("添加路由规则", "Add routing rule"), dismiss, onApply = {
        model.save {
            val test: Any = if (kind == "port") value.toInt() else value.trim()
            val rule = JSONObject().put(kind, test).put("outbound", target)
            it.copy(mode = "rules", rules = JSONArray(it.rules).put(rule).toString())
        }
        dismiss()
    }, enabled = value.isNotBlank()) {
        Hint(t("追加到末尾，并切换到规则分流。", "Append to the list and switch to rules mode."))
        Choices(listOf("suffix", "domain", "keyword", "ip", "cidr", "port", "network"), kind) {
            kind = it
            value = ""
        }
        OutlinedTextField(value, { value = it }, Modifier.fillMaxWidth(),
            label = { Text(kind) }, singleLine = true)
        Subhead(t("出站", "Outbound"))
        Choices(listOf("proxy", "direct", "block") + p.nodes.map { it.name } +
            JSONObject(p.upstreams).keys().asSequence().toList(), target) { target = it }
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
        runCatching { dnsForm(resolver, host, bootstrap, mode, fake, edit) }.getOrNull()
    }
    Panel(t("DNS 配置", "DNS settings"), dismiss, onApply = {
        model.save(completed = dismiss) { it.copy(dns = requireNotNull(prepared)) }
    }, enabled = prepared != null) {
        Subhead(t("解析服务", "Resolver"))
        Choices(listOf("dns_proxy", "dns_system", "doh", "dot", "custom"), resolver) { next ->
            if (next != resolver) {
                if (next == "custom" && prepared != null && simple) {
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
        Subhead(t("地址策略", "Address policy"))
        Choices(listOf("auto", "ipv4_first", "ipv6_first", "ipv4_only", "ipv6_only"), mode) { mode = it }
        Toggle(Icons.Rounded.Link, "FakeIP", t("仅对内核接管的 DNS 生效。", "Only for DNS handled by Lyris."), fake) { fake = it }
        if (p.root || p.vpn) Hint(t("私人 DNS 或应用内 DoH 可能绕过 53 端口。", "Private DNS and app-level DoH may bypass port 53."))
        TextButton(onClick = { model.save(completed = dismiss) { it.copy(dns = "") } }) {
            Text(t("恢复自动选择", "Restore automatic selection"))
        }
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
    Panel(t("路由与 DNS 诊断", "Route and DNS diagnostics"), dismiss) {
        OutlinedTextField(host, { host = it.trim(); result = "" }, singleLine = true, modifier = Modifier.fillMaxWidth(),
            label = { Text(t("域名或 IP", "Domain or IP")) })
        OutlinedTextField(port, { port = it.filter(Char::isDigit); result = "" }, singleLine = true, modifier = Modifier.fillMaxWidth(),
            label = { Text(t("端口", "Port")) })
        Choices(listOf("tcp", "udp"), network) { network = it; result = "" }
        Row(horizontalArrangement = Arrangement.spacedBy(10.dp)) {
            Button(onClick = {
                model.perform { result = model.native.route(p, host, port.toInt(), network).toString(2) }
            }, enabled = host.isNotBlank()) { Text(t("匹配", "Match")) }
            FilledTonalButton(onClick = {
                model.perform { result = model.native.dns(p, host).toString(2) }
            }, enabled = host.isNotBlank()) { Text(t("查询 DNS", "DNS query")) }
        }
        if (result.isBlank()) Hint(t("匹配不发送流量。查询 DNS 将实际联网。", "Match works offline. DNS query contacts your resolver."))
        else Text(result, style = MaterialTheme.typography.bodySmall, fontFamily = FontFamily.Monospace)
    }
}
