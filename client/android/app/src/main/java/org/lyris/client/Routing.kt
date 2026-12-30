package org.lyris.client

import androidx.compose.foundation.layout.*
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

@Composable fun Routes(p: Profile, model: AppModel, show: (String) -> Unit) {
    val rules = remember(p.rules) { JSONArray(p.rules) }
    Column(Modifier.fillMaxSize().verticalScroll(rememberScrollState()).padding(bottom = 24.dp)) {
        Heading(t("路由", "Routing")) {
            IconButton(onClick = { show("route") }) { Icon(Icons.Rounded.TravelExplore, t("诊断", "Diagnostics")) }
        }
        Subhead(t("流量处理", "Traffic mode"))
        Choices(MODES, p.mode) { mode -> model.save { it.copy(mode = mode) } }
        Hint(when (p.mode) {
            "rules" -> t("自上而下首次匹配。未命中时使用代理。", "First match wins. Unmatched traffic uses the proxy.")
            "direct" -> t("访问目标时不经过代理节点。", "Connect to destinations without a proxy node.")
            else -> t("默认通过首选节点转发。", "Send traffic through the preferred node.")
        })
        Subhead(t("接管范围", "Interception"))
        Option(Icons.Rounded.Apps, t("应用分流", "Per-app access"),
            if (!p.root) t("需要 Root 模式", "Requires root mode")
            else label(p.appMode) + if (p.appMode != "all") " · ${p.packages.size}" else "") { show("apps") }
        if (p.root) Toggle(Icons.Rounded.Lan, t("跳过局域网", "Bypass LAN"),
            t("Root 接管时保留私有网络访问", "Preserve access to private networks in root mode"), p.lan) { v ->
            model.save { it.copy(lan = v) }
        }
        HorizontalDivider()
        Option(Icons.Rounded.Dns, "DNS", if (p.dns.isBlank()) {
            if (p.mode == "direct") label("system") else t("通过代理查询", "Via proxy")
        } else label("custom")) { show("dns") }
        Option(Icons.Rounded.AccountTree, t("其他出站", "Other outbounds"),
            "HTTP CONNECT · SOCKS5") { show("upstreams") }
        Subhead(t("路由规则", "Routing rules") + " · ${rules.length()}")
        Row {
            FilledTonalButton(onClick = { show("rule") }) {
                Icon(Icons.Rounded.Add, null, Modifier.size(18.dp))
                Text(t("添加规则", "Add rule"))
            }
            TextButton(onClick = { show("rules") }) { Text(t("编辑 JSON", "Edit JSON")) }
        }
        repeat(rules.length().coerceAtMost(30)) { i ->
            val r = rules.getJSONObject(i)
            Option(Icons.AutoMirrored.Rounded.AltRoute, "#${i + 1}  " + label(r.getString("outbound")),
                r.optString("name").ifBlank { r.toString().take(86) }, trailing = {
                    IconButton(onClick = { model.save { it.copy(rules = JSONArray(it.rules).apply { remove(i) }.toString()) } }) {
                        Icon(Icons.Rounded.DeleteOutline, t("删除规则", "Remove rule"))
                    }
                })
        }
        if (rules.length() > 30) Hint(t("仅预览前 30 条。完整列表请打开 JSON。", "Previewing 30 rules. Open JSON for the full list."))
        Option(Icons.Rounded.TravelExplore, t("路由与 DNS 诊断", "Route and DNS diagnostics"),
            t("检查实际命中顺序与解析路径", "Check rule selection and resolver path")) { show("route") }
    }
}

@Composable fun AppsPanel(p: Profile, model: AppModel, dismiss: () -> Unit) {
    var selection by remember { mutableStateOf(p.packages) }
    var mode by remember { mutableStateOf(p.appMode) }
    var search by remember { mutableStateOf("") }
    val apps by produceState<List<Pair<String, String>>?>(null) {
        value = withContext(Dispatchers.IO) { packages(model.ctx) }
    }
    Panel(t("应用分流", "Per-app access"), dismiss, onApply = {
        model.save { it.copy(appMode = mode, packages = selection) }
        dismiss()
    }, enabled = mode == "all" || selection.isNotEmpty()) {
        Hint(t("仅 Root 生效。显示本用户可见的启动器应用，共享 UID 的应用一起处理。",
            "Root only. Shows visible launcher apps for this user. Apps sharing a UID are handled together."))
        Hint(t("UDP 的 UID 路由要求守护进程能读取内核连接表。", "UDP routing by UID needs access to the kernel connection table."))
        Choices(listOf("all", "include", "exclude"), mode) { mode = it }
        if (mode != "all") {
            OutlinedTextField(search, { search = it }, Modifier.fillMaxWidth(), singleLine = true,
                label = { Text(t("搜索应用", "Search apps") + " · ${selection.size}") })
            val installed = apps
            if (installed == null) LinearProgressIndicator()
            else {
                val candidates = installed + (selection - installed.map { it.first }.toSet()).map { it to it }
                candidates.filter { it.first.contains(search, true) || it.second.contains(search, true) }
                    .forEach { (id, name) ->
                        Option(Icons.Rounded.Android, name, id, trailing = { Checkbox(id in selection, null) }) {
                            selection = if (id in selection) selection - id else selection + id
                        }
                    }
            }
        }
    }
}

@Composable fun RulePanel(p: Profile, model: AppModel, dismiss: () -> Unit) {
    var kind by remember { mutableStateOf("suffix") }
    var value by remember { mutableStateOf("") }
    var target by remember { mutableStateOf("proxy") }
    Panel(t("添加路由规则", "Add routing rule"), dismiss, onApply = {
        model.save {
            val test: Any = if (kind == "port" || kind == "uid") value.toInt() else value.trim()
            val rule = JSONObject().put(kind, test).put("outbound", target)
            it.copy(mode = "rules", rules = JSONArray(it.rules).put(rule).toString())
        }
        dismiss()
    }, enabled = value.isNotBlank()) {
        Hint(t("追加到末尾，并切换到规则分流。", "Append to the list and switch to rules mode."))
        Choices(listOf("suffix", "domain", "keyword", "ip", "cidr", "port", "network", "uid", "package"), kind) {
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

@Composable fun DnsPanel(p: Profile, model: AppModel, dismiss: () -> Unit) {
    val defaults = if (p.mode == "direct") "{}" else
        """{"servers":[{"tag":"exit","address":"lyris://proxy"}]}"""
    val initial = remember { JSONObject(p.dns.ifBlank { defaults }) }
    var mode by remember { mutableStateOf(initial.optString("strategy", "auto")) }
    var fake by remember { mutableStateOf(initial.optJSONObject("fake_ip") != null) }
    var edit by remember { mutableStateOf(initial.apply { remove("strategy") }.toString(2)) }
    Panel(t("解析策略", "DNS strategy"), dismiss, onApply = {
        model.save {
            val dns = JSONObject(boundedJson(edit)).put("strategy", mode)
            if (fake && dns.optJSONObject("fake_ip") == null) dns.put("fake_ip", JSONObject())
            if (!fake) dns.remove("fake_ip")
            it.copy(dns = dns.toString())
        }
        dismiss()
    }) {
        Choices(listOf("auto", "ipv4_first", "ipv6_first", "ipv4_only", "ipv6_only"), mode) { mode = it }
        Toggle(Icons.Rounded.Link, "FakeIP", t("仅对由内核接管的 DNS 查询生效。", "Applies to DNS handled by the core."), fake) { fake = it }
        if (p.root) Hint(t("系统私人 DNS 或应用内 DoH 可能绕过 53 端口。", "Private DNS and app-level DoH may bypass port 53."))
        JsonField(edit, { edit = it }, t("解析器与规则", "Resolvers and rules"))
        Hint(t("支持 system、lyris://proxy、udp://、tcp://、tls:// 和 https://。域名解析器需指定 bootstrap IP。",
            "Supports system, lyris://proxy, udp://, tcp://, tls:// and https://. Named resolvers require a bootstrap IP."))
        TextButton(onClick = { model.save { it.copy(dns = "") }; dismiss() }) {
            Text(t("恢复自动选择", "Restore automatic selection"))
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
    var app by remember { mutableStateOf("") }
    Panel(t("路由与 DNS 诊断", "Route and DNS diagnostics"), dismiss) {
        OutlinedTextField(host, { host = it.trim(); result = "" }, singleLine = true, modifier = Modifier.fillMaxWidth(),
            label = { Text(t("域名或 IP", "Domain or IP")) })
        OutlinedTextField(port, { port = it.filter(Char::isDigit); result = "" }, singleLine = true, modifier = Modifier.fillMaxWidth(),
            label = { Text(t("端口", "Port")) })
        if (p.root) OutlinedTextField(app, { app = it.trim(); result = "" }, singleLine = true, modifier = Modifier.fillMaxWidth(),
            label = { Text(t("应用包名（可选）", "Package (optional)")) })
        Choices(listOf("tcp", "udp"), network) { network = it; result = "" }
        Row(horizontalArrangement = Arrangement.spacedBy(10.dp)) {
            Button(onClick = {
                model.perform { result = model.native.route(p, host, port.toInt(), network, app).toString(2) }
            }, enabled = host.isNotBlank()) { Text(t("匹配", "Match")) }
            FilledTonalButton(onClick = {
                model.perform { result = model.native.dns(p, host).toString(2) }
            }, enabled = host.isNotBlank()) { Text(t("查询 DNS", "DNS query")) }
        }
        if (result.isBlank()) Hint(t("匹配不发送流量。查询 DNS 将实际联网。", "Match works offline. DNS query contacts your resolver."))
        else Text(result, style = MaterialTheme.typography.bodySmall, fontFamily = FontFamily.Monospace)
    }
}
