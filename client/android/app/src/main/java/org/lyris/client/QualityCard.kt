package org.lyris.client

import android.os.SystemClock
import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.*
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.rounded.*
import androidx.compose.material3.*
import androidx.compose.runtime.*
import androidx.compose.runtime.saveable.rememberSaveable
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import kotlinx.coroutines.delay
import java.util.Locale

@Composable private fun ConnectionQuality.headline(): String = when (pressures.firstOrNull()) {
    Pressure.LIMIT -> t("连接名额紧张", "Connection pressure")
    Pressure.BRIDGE -> t("Root 桥接有丢弃或拒接", "Root bridge drops or refusals")
    Pressure.TUN -> t("TUN 有拒收", "TUN rejections")
    Pressure.DROPS -> t("本机有丢弃", "Local drops")
    Pressure.DNS -> t("DNS 上游尝试有失败", "DNS upstream attempt failed")
    null -> when {
        !hasDns && !hasTun && !hasBridge && load == null -> t("指标有限", "Limited metrics")
        durationMs == 0L -> t("正在取样", "Sampling…")
        else -> t("本机未见压力", "No local pressure detected")
    }
}

/** A shortcut on Status, an expandable summary in Connections and full details in Diagnostics. */
@Composable internal fun QualityCard(
    data: Reading, show: (String) -> Unit, shortcut: Boolean = false, expandedInitially: Boolean = false,
) {
    var expanded by rememberSaveable { mutableStateOf(expandedInitially) }
    val q = data.quality
    val expires = data.at + SAMPLE_EXPIRY_MS
    var stale by remember(data.at) { mutableStateOf(SystemClock.elapsedRealtime() >= expires) }
    LaunchedEffect(data.at) {
        delay(expires - SystemClock.elapsedRealtime())
        stale = true
    }
    val warning = !stale && !q?.pressures.isNullOrEmpty()
    val tint = if (warning) warnColor else colors.primary
    val summary = when {
        stale || q == null -> t("等待新样本", "Waiting for an update")
        else -> q.headline() + (q.load?.let { " · ${q.used}/${q.limit}" } ?: "")
    }
    SectionCard {
        Row(Modifier.fillMaxWidth().clickable(role = Role.Button,
            onClickLabel = when {
                shortcut -> t("打开诊断", "Open diagnostics")
                expanded -> t("收起指标", "Hide metrics")
                else -> t("展开指标", "Show metrics")
            },
        ) { if (shortcut) show("diagnostics") else expanded = !expanded }.padding(14.dp),
            verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(10.dp)) {
            Icon(Icons.Rounded.MonitorHeart, null, Modifier.size(22.dp), tint = tint)
            Column(Modifier.weight(1f)) {
                Text(t("连接质量", "Connection quality"), fontWeight = FontWeight.SemiBold, fontSize = 15.sp)
                Text(summary, fontSize = 13.sp, lineHeight = 18.sp, color = if (warning) tint else colors.onSurfaceVariant)
            }
            Icon(when {
                shortcut -> Icons.Rounded.ChevronRight
                expanded -> Icons.Rounded.ExpandLess
                else -> Icons.Rounded.ExpandMore
            }, null, Modifier.size(20.dp), tint = colors.onSurfaceVariant)
        }
        if (expanded && q != null && !stale) {
            InsetDivider(14.dp)
            Column(Modifier.fillMaxWidth().padding(horizontal = 14.dp, vertical = 12.dp),
                verticalArrangement = Arrangement.spacedBy(8.dp)) {
                QualityDetails(q, data.transparent, show)
            }
        }
    }
}

@Composable private fun QualityDetails(q: ConnectionQuality, root: Boolean, show: (String) -> Unit) {
    var totals by rememberSaveable { mutableStateOf(false) }
    val values = if (totals) q.totals else q.delta
    fun value(key: Counter) = values[key]?.toString() ?: "—"
    val load = q.load
    if (load != null) {
        LinearProgressIndicator(progress = { load.toFloat().coerceIn(0f, 1f) }, modifier = Modifier.fillMaxWidth(),
            color = if (load >= 0.9) warnColor else colors.primary)
        Hint(t("当前常规连接占用，DNS 另有预留。", "Regular slots in use now. DNS has a separate reserve."))
    }
    if (q.totals.isEmpty() && load == null && !q.hasBridge) {
        Hint(t("内核未上报质量指标，请更新内核后重连。", "No quality data. Update the core and reconnect."))
        return
    }
    for (issue in q.pressures) {
        Text(when (issue) {
            Pressure.LIMIT -> t("暂停部分并行任务，再检查连接上限。", "Pause parallel tasks and check the connection limit.")
            Pressure.BRIDGE -> t("降低并发，观察 Root 桥接丢弃是否继续增加。", "Reduce concurrency and check whether bridge drops continue.")
            Pressure.TUN -> t("暂停大流量任务，观察 VPN 的拒收计数。", "Pause heavy transfers and watch VPN rejections.")
            Pressure.DROPS -> t("降低发送速率，再观察本机丢弃。", "Slow ongoing transfers and recheck local drops.")
            Pressure.DNS -> t("重试可能成功。查询受影响的域名以核实解析结果。", "Retries may succeed. Test the affected domain to verify resolution.")
        }, color = warnColor, style = MaterialTheme.typography.bodySmall)
    }
    if (Pressure.LIMIT in q.pressures) {
        TextButton(onClick = { show("limits") }) { Text(t("查看连接上限", "Check connection limit")) }
    }
    if (q.totals.isNotEmpty()) {
        val seconds = String.format(Locale.ROOT, "%.1f", q.durationMs / 1000.0)
        Choices(listOf("recent", "total"), if (totals) "total" else "recent", caption = {
            when {
                it == "total" -> t("累计", "Totals")
                q.durationMs == 0L -> t("取样中", "Sampling…")
                else -> t("近 $seconds 秒", "Last $seconds s")
            }
        }) { totals = it == "total" }
    }
    if (Counter.REFUSALS in q.totals || Counter.QUEUE in q.totals || Counter.SEND in q.totals) {
        Row(Modifier.fillMaxWidth()) {
            Metric(t("连接拒接", "Refusals"), value(Counter.REFUSALS))
            Metric(t("队列丢弃", "Queue drops"), value(Counter.QUEUE))
            Metric(t("发送丢弃", "Send drops"), value(Counter.SEND))
        }
    }
    if (q.hasDns) {
        Text("DNS", style = MaterialTheme.typography.titleSmall)
        Row(Modifier.fillMaxWidth()) {
            Metric(t("缓存或合并", "Cache / merged"), value(Counter.HITS))
            Metric(t("上游尝试", "Attempts"), value(Counter.ATTEMPTS))
            Metric(t("尝试失败", "Failed tries"), value(Counter.FAILURES))
        }
    } else Hint(t("内核未上报 DNS 指标。", "DNS metrics unavailable from this core."))
    if (q.hasTun) {
        Text("VPN · TUN", style = MaterialTheme.typography.titleSmall)
        Row(Modifier.fillMaxWidth()) {
            Metric(t("入包", "In"), value(Counter.TUN_IN))
            Metric(t("出包", "Out"), value(Counter.TUN_OUT))
            Metric(t("拒收", "Rejected"), value(Counter.REJECTED))
        }
    }
    if (q.hasBridge) {
        Text(t("Root 桥接", "Root bridge") + when (q.ipv6) {
            true -> " · IPv4 + IPv6"
            false -> t(" · 仅 IPv4", " · IPv4 only")
            null -> ""
        }, style = MaterialTheme.typography.titleSmall)
        Row(Modifier.fillMaxWidth()) {
            Metric(t("队列丢弃", "Queue drops"), value(Counter.BRIDGE_DROPS))
            Metric(t("连接拒接", "Refusals"), value(Counter.BRIDGE_REFUSALS))
        }
    } else if (root) Hint(t("暂无 Root 桥接报告。", "No Root bridge report yet."))
    TextButton(onClick = { show("route") }) { Text(t("检查 DNS 和路由", "Check DNS and routing")) }
}
