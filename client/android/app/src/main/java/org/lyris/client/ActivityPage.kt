package org.lyris.client

import android.net.ConnectivityManager
import android.net.NetworkCapabilities
import android.os.Build
import androidx.activity.compose.rememberLauncherForActivityResult
import androidx.activity.result.contract.ActivityResultContracts
import androidx.compose.foundation.layout.*
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.lazy.items
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.automirrored.rounded.*
import androidx.compose.material.icons.rounded.*
import androidx.compose.material3.*
import androidx.compose.runtime.*
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.unit.dp
import androidx.lifecycle.compose.collectAsStateWithLifecycle
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.launch
import kotlinx.coroutines.withContext
import org.json.JSONArray
import org.json.JSONObject
import java.text.DateFormat
import java.util.Date

@Composable fun ActivityPage(state: EngineState, show: (String) -> Unit) {
    var filter by remember { mutableStateOf("") }
    val data = state.stats
    val ctx = androidx.compose.ui.platform.LocalContext.current
    val uids = data.links.mapNotNull { it.uid }.toSet()
    val apps by produceState<Map<Int, String>>(emptyMap(), uids) {
        value = withContext(Dispatchers.IO) {
            val pm = ctx.packageManager
            uids.associateWith { uid ->
                runCatching {
                    val pkg = pm.getPackagesForUid(uid)?.singleOrNull() ?: error("ambiguous")
                    pm.getApplicationLabel(pm.getApplicationInfo(pkg, 0)).toString()
                }.getOrDefault("UID $uid")
            }
        }
    }
    LazyColumn(Modifier.fillMaxSize(), contentPadding = PaddingValues(bottom = 24.dp)) {
        item {
            Heading(t("连接", "Activity")) {
                IconButton(onClick = { show("logs") }) { Icon(Icons.AutoMirrored.Rounded.ListAlt, t("事件日志", "Session log")) }
            }
            Subhead(t("本次会话", "This session"))
            Row(Modifier.padding(top = 10.dp)) {
                Metric(t("下载", "Download"), if (state.running) bytes(data.rx) else "—", colors.primary)
                Metric(t("上传", "Upload"), if (state.running) bytes(data.tx) else "—", uploadColor)
                Metric(t("活动连接", "Active"), if (state.running) data.active.toString() else "—")
            }
            Graph(data.history)
            Option(Icons.Rounded.MonitorHeart, t("内核与诊断", "Core and diagnostics"),
                if (state.running) "FEC · ${data.recovered}" else label(state.phase.name)) { show("diagnostics") }
            HorizontalDivider()
            Subhead(t("实时连接", "Live connections"))
            if (data.active > data.links.size) {
                Hint(t("仅展示前 ${data.links.size} 个连接", "Showing the first ${data.links.size} connections"))
            }
            if (data.links.isNotEmpty() || filter.isNotBlank()) OutlinedTextField(filter, { filter = it },
                modifier = Modifier.fillMaxWidth(), singleLine = true, label = { Text(t("目标或出站", "Target or outbound")) })
            if (data.links.isEmpty()) {
                Hint(if (state.running) t("当前没有活动连接。", "No active connections.")
                else t("启动代理后可在这里查看目标、协议与出站。", "Start the proxy to see live destinations, protocols and outbounds."))
            }
        }
        items(data.links.filter { link ->
            link.target.contains(filter, true) || link.outbound.contains(filter, true) ||
                link.peer?.contains(filter, true) == true || link.uid?.let { apps[it]?.contains(filter, true) } == true
        }) { link ->
            val route = listOfNotNull(link.network.uppercase(), link.inbound,
                link.peer ?: link.outbound, link.rule?.let { "#${it + 1}" }).joinToString(" · ")
            val owner = link.uid?.let { apps[it] ?: "UID $it" }
            val totals = listOfNotNull(owner, link.ageMs?.let { "${it / 1000}s" },
                link.rx?.let { "↓ ${bytes(it)}" }, link.tx?.let { "↑ ${bytes(it)}" }).joinToString(" · ")
            val rates = link.speed?.let { "↓ ${bytes(it.down)}/s · ↑ ${bytes(it.up)}/s" }
            Option(Icons.Rounded.SwapVert, link.target, listOfNotNull(route, totals.takeIf { it.isNotBlank() }, rates).joinToString("\n"))
            HorizontalDivider()
        }
    }
}

private fun report(p: Profile, state: EngineState, events: List<Event>): String {
    val stat = state.stats
    // No package list, node names, hosts, account identifier, IPs, raw CLI output or private configuration.
    return JSONObject().put("android_api", Build.VERSION.SDK_INT).put("core", stat.version)
        .put("mode", p.mode).put("preset", p.preset).put("phase", state.phase.name)
        .put("transparent", stat.transparent).put("uptime", stat.uptime)
        .put("active", stat.active).put("lost_packets", stat.lost).put("recovered", stat.recovered)
        .put("rtt_ms", stat.rtt).put("rss_kib", stat.rss)
        .put("queue_drops", stat.queueDrops).put("send_drops", stat.sendDrops)
        .put("events", JSONArray(events.map {
            JSONObject().put("time", it.time).put("code", it.code).put("error", it.error)
        })).toString(2)
}

@Composable private fun Export(data: String, title: String) {
    val ctx = androidx.compose.ui.platform.LocalContext.current
    val scope = androidx.compose.runtime.rememberCoroutineScope()
    val save = rememberLauncherForActivityResult(ActivityResultContracts.CreateDocument("application/json")) { uri ->
        if (uri != null) scope.launch {
            val success = withContext(Dispatchers.IO) {
                runCatching {
                    require(uri.scheme == "content")
                    requireNotNull(ctx.contentResolver.openOutputStream(uri, "wt")).use { it.write(data.toByteArray()) }
                }.isSuccess
            }
            Engine.log("export", !success)
        }
    }
    FilledTonalButton(onClick = { save.launch("lyris-diagnostic.json") }) {
        Icon(Icons.Rounded.FileDownload, null, Modifier.size(18.dp))
        Spacer(Modifier.width(8.dp))
        Text(title)
    }
}

@Composable fun Diagnostics(p: Profile, model: AppModel, state: EngineState, dismiss: () -> Unit) {
    val events by Engine.events.collectAsStateWithLifecycle()
    val stat = state.stats
    val cm = model.ctx.getSystemService(ConnectivityManager::class.java)
    val active = cm.activeNetwork
    val caps = active?.let { cm.getNetworkCapabilities(it) }
    val link = active?.let { cm.getLinkProperties(it) }
    val dash = "—"
    Panel(t("内核与诊断", "Core and diagnostics"), dismiss) {
        Text("Lyris ${stat.version} · " + label(state.phase.name))
        if (state.problem.isNotEmpty()) Hint(label(state.problem), true)
        Row {
            Metric("CPU", stat.cpuPct?.let { "$it%" } ?: dash)
            Metric("RSS", if (stat.rss > 0) bytes(stat.rss * 1024) else dash)
            Metric(t("连接", "Active"), if (state.running) stat.active.toString() else dash)
        }
        Row {
            Metric("RTT", if (stat.rtt > 0) "${stat.rtt} ms" else dash)
            Metric(t("QUIC 丢包", "QUIC loss"), if (state.running) stat.lost.toString() else dash)
            Metric(t("FEC 恢复", "Repaired"), if (state.running) stat.recovered.toString() else dash)
        }
        if (stat.sendDrops != null || stat.queueDrops != null) Row {
            Metric(t("发送丢弃", "Send drops"), stat.sendDrops?.toString() ?: dash)
            Metric(t("队列丢弃", "Queue drops"), stat.queueDrops?.toString() ?: dash)
        }
        HorizontalDivider()
        val type = when {
            caps?.hasTransport(NetworkCapabilities.TRANSPORT_VPN) == true -> "VPN"
            caps?.hasTransport(NetworkCapabilities.TRANSPORT_WIFI) == true -> "Wi-Fi"
            caps?.hasTransport(NetworkCapabilities.TRANSPORT_CELLULAR) == true -> t("移动数据", "Cellular")
            caps?.hasTransport(NetworkCapabilities.TRANSPORT_ETHERNET) == true -> t("以太网", "Ethernet")
            else -> dash
        }
        Text("Android ${Build.VERSION.RELEASE} · SDK ${Build.VERSION.SDK_INT}")
        Hint("$type · MTU ${link?.mtu?.takeIf { it > 0 } ?: dash}")
        Hint(t("系统私人 DNS", "Private DNS") + " · " +
            if (link?.isPrivateDnsActive == true) t("开启", "Active") else t("未激活", "Inactive"))
        Hint("Root · TPROXY · " + if (stat.transparent) t("运行中", "Active") else t("未验证", "Unverified"))
        Hint(t("当前预设", "Profile") + " · " + label(p.preset))
        Hint(t("导出不包含目标、应用列表、节点名称或凭据。", "Exports omit destinations, apps, node names and credentials."))
        Export(report(p, state, events), t("导出诊断报告", "Export report"))
    }
}

@Composable fun Logs(model: AppModel, dismiss: () -> Unit) {
    val events by Engine.events.collectAsStateWithLifecycle()
    var errors by remember { mutableStateOf(false) }
    var search by remember { mutableStateOf("") }
    val filtered = events.filter { (!errors || it.error) && it.code.contains(search, true) }
    val p by model.config.collectAsStateWithLifecycle()
    val state by Engine.state.collectAsStateWithLifecycle()
    Panel(t("事件日志", "Session log"), dismiss) {
        Hint(t("仅在内存中保存最近 100 条状态事件。", "The last 100 status events are held in memory."))
        OutlinedTextField(search, { search = it }, Modifier.fillMaxWidth(), singleLine = true,
            label = { Text(t("搜索事件代码", "Filter event codes")) })
        Row(verticalAlignment = Alignment.CenterVertically) {
            FilterChip(errors, { errors = !errors }, { Text(t("仅错误", "Errors")) })
            Spacer(Modifier.width(10.dp))
            TextButton(onClick = { Engine.events.value = emptyList() }) { Text(t("清空", "Clear")) }
        }
        if (filtered.isEmpty()) Hint(t("暂无事件", "No events"))
        filtered.forEach {
            val time = DateFormat.getTimeInstance().format(Date(it.time))
            Hint("$time · ${it.code} · ${label(it.code)}", it.error)
        }
        p?.let { Export(report(it, state, filtered), t("导出筛选结果", "Export filtered events")) }
    }
}
