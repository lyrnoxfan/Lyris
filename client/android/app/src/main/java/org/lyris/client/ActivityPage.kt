package org.lyris.client

import android.net.ConnectivityManager
import android.net.NetworkCapabilities
import android.os.Build
import android.os.SystemClock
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
import androidx.compose.runtime.saveable.rememberSaveable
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

import androidx.compose.foundation.background
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.sp

@Composable internal fun Connections(state: EngineState, show: (String) -> Unit, back: () -> Unit) {
    var filter by remember { mutableStateOf("") }
    val data = state.stats
    val matches = data.links.filter { link ->
        link.target.contains(filter, true) || link.outbound.contains(filter, true) ||
            link.peer?.contains(filter, true) == true
    }
    LazyColumn(
        Modifier.fillMaxSize(),
        contentPadding = PaddingValues(bottom = 24.dp),
        verticalArrangement = Arrangement.spacedBy(10.dp),
    ) {
        item {
            Row(Modifier.fillMaxWidth().padding(vertical = 12.dp), verticalAlignment = Alignment.CenterVertically) {
                IconButton(onClick = back) {
                    Icon(Icons.AutoMirrored.Rounded.ArrowBack, t("返回", "Back"))
                }
                Text(t("实时连接", "Live connections"), fontSize = 22.sp, fontWeight = FontWeight.SemiBold)
            }
            if (state.running) {
                SectionCard {
                    Row(Modifier.fillMaxWidth().padding(16.dp)) {
                        Metric(t("下载", "Download"), bytes(data.rx), colors.primary)
                        Metric(t("上传", "Upload"), bytes(data.tx), uploadColor)
                        Metric(t("活动连接", "Active"), data.active.toString())
                    }
                }
                Spacer(Modifier.height(10.dp))
                QualityCard(data, show)
                Spacer(Modifier.height(12.dp))
            }
            if (data.active > data.links.size) {
                Box(Modifier.padding(start = 6.dp, bottom = 6.dp)) {
                    Hint(t("仅展示前 ${data.links.size} 个连接", "Showing the first ${data.links.size} connections"))
                }
            }
            if (data.links.isNotEmpty() || filter.isNotBlank()) {
                SearchLine(filter, t("筛选目标或出站", "Filter target or outbound")) { filter = it }
                Spacer(Modifier.height(6.dp))
            }
            if (matches.isEmpty()) {
                SectionCard {
                    Row(Modifier.fillMaxWidth().padding(18.dp), verticalAlignment = Alignment.CenterVertically,
                        horizontalArrangement = Arrangement.spacedBy(14.dp)) {
                        Box(
                            Modifier.size(40.dp).background(colors.surfaceContainerHigh, RoundedCornerShape(12.dp)),
                            contentAlignment = Alignment.Center,
                        ) {
                            Icon(Ink.activity, null, Modifier.size(20.dp), tint = colors.onSurfaceVariant)
                        }
                        Column(Modifier.weight(1f), verticalArrangement = Arrangement.spacedBy(2.dp)) {
                            Hint(if (data.links.isNotEmpty()) t("没有匹配的连接。", "No matching connections.")
                            else if (state.running) t("当前没有活动连接。", "No active connections.")
                            else t("启动代理后可在这里查看目标、协议与出站。", "Start the proxy to see live destinations, protocols and outbounds."))
                        }
                    }
                }
            }
        }
        items(matches) { link ->
            val targetOut = link.peer ?: link.outbound
            val outColor = when (link.outbound) {
                "direct" -> goodColor
                "block" -> colors.error
                else -> colors.primary
            }
            val totals = listOfNotNull(link.ageMs?.let { "${it / 1000}s" },
                link.rx?.let { "↓ ${bytes(it)}" }, link.tx?.let { "↑ ${bytes(it)}" }).joinToString(" · ")
            val rates = link.speed?.let { "↓ ${bytes(it.down)}/s · ↑ ${bytes(it.up)}/s" }
            SectionCard(shape = RoundedCornerShape(18.dp)) {
                Column(Modifier.padding(14.dp), verticalArrangement = Arrangement.spacedBy(6.dp)) {
                    Text(link.target, fontWeight = FontWeight.SemiBold, fontSize = 15.sp,
                        maxLines = 1, overflow = TextOverflow.Ellipsis)
                    Row(horizontalArrangement = Arrangement.spacedBy(6.dp), verticalAlignment = Alignment.CenterVertically) {
                        BadgePill(link.network.uppercase(), colors.onSurfaceVariant, colors.surfaceContainerHigh)
                        BadgePill(targetOut, outColor, outColor.copy(alpha = if (isDarkSurface) 0.18f else 0.11f))
                        link.inbound?.let { BadgePill(it, colors.onSurfaceVariant, colors.surfaceContainerHigh) }
                        link.rule?.let { BadgePill("#${it + 1}", colors.onSurfaceVariant, colors.surfaceContainerHigh) }
                    }
                    if (totals.isNotBlank() || rates != null) {
                        Hint(listOfNotNull(totals.takeIf { it.isNotBlank() }, rates).joinToString("  ·  "))
                    }
                }
            }
        }
    }
}

internal fun report(p: Profile, state: EngineState, events: List<Event>, now: Long = SystemClock.elapsedRealtime()): String {
    val stat = state.stats
    // No package list, node names, hosts, account identifier, IPs, raw CLI output or private configuration.
    return JSONObject().put("android_api", Build.VERSION.SDK_INT).put("core", stat.version)
        .put("mode", p.mode).put("preset", p.preset).put("phase", state.phase.name)
        .put("capture", if (p.root) p.rootDriver else if (p.vpn) "vpn" else "local")
        .put("transport", (p.chain?.let { c -> p.nodes.find { it.name == c.hops.first() } } ?: p.nodes.firstOrNull())?.transport)
        .put("quic_sent", stat.quicSent).put("quic_cwnd", stat.quicCwnd)
        .put("quic_mtu", stat.quicMtu).put("quic_min_rtt", stat.quicMinRtt)
        .put("transparent", stat.transparent).put("uptime", stat.uptime)
        .put("active", stat.active).put("lost_packets", stat.lost).put("recovered", stat.recovered)
        .put("rtt_ms", stat.rtt).put("rss_kib", stat.rss)
        .put("fec_sent", stat.fecSent).put("fec_skipped", stat.fecSkipped)
        .put("web_session_timeouts", stat.webSessionTimeouts)
        .put("web_header_timeouts", stat.webHeaderTimeouts)
        .put("web_reply_timeouts", stat.webReplyTimeouts)
        .put("quic_fallbacks", stat.quicFallbacks).put("h3_fallbacks", stat.h3Fallbacks)
        .put("tx_bytes", stat.tx).put("rx_bytes", stat.rx).put("cpu_ms", stat.cpuMs)
        .put("root_tcp_opened", stat.rootTcpOpened).put("root_tcp_failures", stat.rootTcpFailures)
        .put("network_resets", stat.networkResets)
        .put("root_driver", if (p.root) p.rootDriver else null)
        .put("root_dns_sent", stat.rootDnsSent)
        .put("root_sessions", stat.rootSessions).put("root_dns_queries", stat.rootDnsQueries)
        .put("root_dns_failures", stat.rootDnsFailures)
        .put("root_tcp_refused", stat.rootTcpRefused).put("root_tcp_timeout", stat.rootTcpTimeout)
        .put("root_tcp_dns", stat.rootTcpDns).put("root_tcp_blocked", stat.rootTcpBlocked)
        .put("root_udp_refused", stat.rootUdpRefused).put("root_udp_timeout", stat.rootUdpTimeout)
        .put("root_tcp_exit_timeout", stat.rootTcpExitTimeout)
        .put("root_tcp_local_timeout", stat.rootTcpLocalTimeout).put("root_tcp_other", stat.rootTcpOther)
        .put("root_udp_exit_timeout", stat.rootUdpExitTimeout)
        .put("root_udp_local_timeout", stat.rootUdpLocalTimeout).put("root_udp_other", stat.rootUdpOther)
        .put("root_udp_dns", stat.rootUdpDns).put("root_udp_blocked", stat.rootUdpBlocked)
        .put("root_udp_opened", stat.rootUdpOpened).put("root_udp_failures", stat.rootUdpFailures)
        .put("root_uid_rejected", stat.rootUidRejected)
        .put("bridge_loop_rejections", stat.bridgeLoopRejections)
        .put("fakeip_misses", stat.fakeipMisses)
        .put("queue_drops", stat.queueDrops).put("send_drops", stat.sendDrops)
        .put("quality", stat.quality?.export(now))
        .put("events", JSONArray(events.map {
            JSONObject().put("time", it.time).put("code", it.code).put("error", it.error)
        })).toString(2)
}

@Composable private fun Export(title: String, snapshot: () -> String) {
    val ctx = androidx.compose.ui.platform.LocalContext.current
    val scope = androidx.compose.runtime.rememberCoroutineScope()
    var pending by rememberSaveable { mutableStateOf<String?>(null) }
    val save = rememberLauncherForActivityResult(ActivityResultContracts.CreateDocument("application/json")) { uri ->
        val data = pending
        pending = null
        if (uri != null && data != null) scope.launch {
            val success = withContext(Dispatchers.IO) {
                runCatching {
                    require(uri.scheme == "content")
                    requireNotNull(ctx.contentResolver.openOutputStream(uri, "wt")).use { it.write(data.toByteArray()) }
                }.isSuccess
            }
            Engine.log("export", !success)
        }
    }
    FilledTonalButton(onClick = {
        pending = snapshot()
        save.launch("lyris-diagnostic.json")
    }) {
        Icon(Icons.Rounded.FileDownload, null, Modifier.size(18.dp))
        Spacer(Modifier.width(8.dp))
        Text(title)
    }
}

@Composable internal fun Diagnostics(p: Profile, model: AppModel, state: EngineState, show: (String) -> Unit, dismiss: () -> Unit) {
    val events by Engine.events.collectAsStateWithLifecycle()
    val stat = state.stats
    val cm = model.ctx.getSystemService(ConnectivityManager::class.java)
    val active = cm.activeNetwork
    val caps = active?.let { cm.getNetworkCapabilities(it) }
    val link = active?.let { cm.getLinkProperties(it) }
    val dash = "—"
    Panel(t("内核与诊断", "Core and diagnostics"), dismiss) {
        Row(verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(8.dp)) {
            StatusDot(if (state.problem.isNotBlank()) colors.error else if (state.running) goodColor else colors.outline,
                active = state.running || state.problem.isNotBlank())
            Text("Lyris ${stat.version} · " + label(state.phase.name), fontWeight = FontWeight.Medium)
        }
        if (state.problem.isNotEmpty()) Hint(label(state.problem), true)
        if (state.running) QualityCard(stat, show, expandedInitially = true)
        Column(
            Modifier.fillMaxWidth().background(colors.surfaceContainerHigh.copy(alpha = 0.6f), RoundedCornerShape(16.dp))
                .padding(14.dp),
            verticalArrangement = Arrangement.spacedBy(12.dp),
        ) {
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
            if (stat.fecSent != null || stat.fecSkipped != null || stat.quicFallbacks != null) Row {
                Metric(t("纠错发送", "FEC sent"), stat.fecSent?.toString() ?: dash)
                Metric(t("纠错跳过", "FEC skipped"), stat.fecSkipped?.toString() ?: dash)
                Metric(t("QUIC 回落", "Fallbacks"), stat.quicFallbacks?.toString() ?: dash)
            }
        }
        val type = when {
            caps?.hasTransport(NetworkCapabilities.TRANSPORT_VPN) == true -> "VPN"
            caps?.hasTransport(NetworkCapabilities.TRANSPORT_WIFI) == true -> "Wi-Fi"
            caps?.hasTransport(NetworkCapabilities.TRANSPORT_CELLULAR) == true -> t("移动数据", "Cellular")
            caps?.hasTransport(NetworkCapabilities.TRANSPORT_ETHERNET) == true -> t("以太网", "Ethernet")
            else -> dash
        }
        Column(
            Modifier.fillMaxWidth().background(colors.surfaceContainerHigh.copy(alpha = 0.4f), RoundedCornerShape(16.dp))
                .padding(14.dp),
            verticalArrangement = Arrangement.spacedBy(4.dp),
        ) {
            Text("Android ${Build.VERSION.RELEASE} · SDK ${Build.VERSION.SDK_INT}", fontWeight = FontWeight.Medium, fontSize = 14.sp)
            Hint("$type · MTU ${link?.mtu?.takeIf { it > 0 } ?: dash}")
            Hint(t("系统私人 DNS", "Private DNS") + " · " +
                if (link?.isPrivateDnsActive == true) t("开启", "Active") else t("未激活", "Inactive"))
            if (p.root) Hint("${p.rootLabel} · " + if (stat.transparent) t("运行中", "Active") else t("未验证", "Unverified"))
            if (p.root && stat.rootSessions != null) {
                Hint(t("累计接管会话", "Intercepted sessions") + " · " + stat.rootSessions)
                Hint(t("UDP DNS 查询 / 失败", "UDP DNS queries / failures") +
                    " · " + (stat.rootDnsQueries ?: dash) + " / " + (stat.rootDnsFailures ?: dash))
                Hint(t("TCP 出站成功 / 失败", "TCP opens / failures") +
                    " · " + (stat.rootTcpOpened ?: dash) + " / " + (stat.rootTcpFailures ?: dash))
                Hint(t("TCP 被拒 / 超时", "TCP refused / timed out") +
                    " · " + (stat.rootTcpRefused ?: dash) + " / " + (stat.rootTcpTimeout ?: dash))
                Hint(t("TCP 出口拨号超时 / 本地建流超时 / 其他", "TCP exit dial timeout / local setup timeout / other") +
                    " · " + (stat.rootTcpExitTimeout ?: dash) + " / " +
                    (stat.rootTcpLocalTimeout ?: dash) + " / " + (stat.rootTcpOther ?: dash))
                Hint(t("UDP 出站成功 / 失败", "UDP opens / failures") +
                    " · " + (stat.rootUdpOpened ?: dash) + " / " + (stat.rootUdpFailures ?: dash))
                Hint(t("UDP 出口超时 / 本地超时 / DNS / 策略拦截 / 其他", "UDP exit timeout / local timeout / DNS / policy / other") +
                    " · " + (stat.rootUdpExitTimeout ?: dash) + " / " +
                    (stat.rootUdpLocalTimeout ?: dash) + " / " +
                    (stat.rootUdpDns ?: dash) + " / " + (stat.rootUdpBlocked ?: dash) + " / " +
                    (stat.rootUdpOther ?: dash))
                Hint(t("自环拦截 / 身份缺失", "Loop / identity rejections") +
                    " · " + (stat.bridgeLoopRejections ?: dash) + " / " + (stat.rootUidRejected ?: dash))
                Hint(t("失效合成地址", "Stale synthetic addresses") + " · " + (stat.fakeipMisses ?: dash))
            }
            stat.networkResets?.let { Hint(t("网络重置次数", "Network resets") + " · " + it) }
            Hint(t("当前预设", "Profile") + " · " + label(p.preset))
        }
        Hint(t("导出不包含目标、应用列表、节点名称或凭据。", "Exports omit destinations, apps, node names and credentials."))
        Export(t("导出诊断报告", "Export report")) { report(p, state, events) }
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
            Row(Modifier.fillMaxWidth().padding(vertical = 2.dp), verticalAlignment = Alignment.CenterVertically,
                horizontalArrangement = Arrangement.spacedBy(8.dp)) {
                StatusDot(if (it.error) colors.error else colors.primary, size = 6.dp)
                Hint("$time · ${it.code} · ${label(it.code)}", it.error)
            }
        }
        p?.let { Export(t("导出筛选结果", "Export filtered events")) { report(it, state, filtered) } }
    }
}
