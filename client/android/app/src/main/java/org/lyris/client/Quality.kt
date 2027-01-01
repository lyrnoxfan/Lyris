package org.lyris.client

import org.json.JSONObject

internal const val SAMPLE_EXPIRY_MS = 5_000L
private const val WINDOW_MS = 10_000L

// This list is also the export allowlist. Never retain the source JSON or the
// connections array in the sampling window.
internal enum class Counter(val key: String) {
    REFUSALS("flow_refusals"), QUEUE("queue_drops"), SEND("send_drops"),
    HITS("dns_hits"), ATTEMPTS("dns_upstream_attempts"), FAILURES("dns_failures"),
    TUN_IN("tun_in_packets"), TUN_OUT("tun_out_packets"), REJECTED("tun_rejected"),
    BRIDGE_DROPS("bridge_queue_drops"), BRIDGE_REFUSALS("bridge_flow_refusals"),
}

internal enum class Pressure { LIMIT, BRIDGE, TUN, DROPS, DNS }

// optLong silently converts fractional numbers, numeric strings and overflows.
private fun JSONObject.count(key: String): Long? = when (val n = opt(key)) {
    is Int -> n.toLong()
    is Long -> n
    else -> null
}?.takeIf { it >= 0 }

private data class Snapshot(val at: Long, val counts: Map<Counter, Long>)

class ConnectionQuality private constructor(
    internal val used: Long?, internal val limit: Long?, internal val ipv6: Boolean?,
    private val window: List<Snapshot>,
) {
    private val latest = window.last()
    internal val durationMs = latest.at - window.first().at
    internal val totals = latest.counts
    internal val delta = if (durationMs == 0L) emptyMap() else totals.mapValues { (key, value) ->
        value - window.first().counts.getValue(key)
    }
    internal val load = if (used != null && limit != null && limit > 0L) used.toDouble() / limit else null
    internal val hasTun = Counter.TUN_IN in totals || Counter.TUN_OUT in totals || Counter.REJECTED in totals
    internal val hasBridge = ipv6 != null || Counter.BRIDGE_DROPS in totals || Counter.BRIDGE_REFUSALS in totals
    internal val hasDns = Counter.HITS in totals || Counter.ATTEMPTS in totals || Counter.FAILURES in totals
    internal val pressures = buildList {
        fun increased(c: Counter) = (delta[c] ?: 0L) > 0L
        if ((load ?: 0.0) >= 0.9 || increased(Counter.REFUSALS)) add(Pressure.LIMIT)
        if (increased(Counter.BRIDGE_DROPS) || increased(Counter.BRIDGE_REFUSALS)) add(Pressure.BRIDGE)
        if (increased(Counter.REJECTED)) add(Pressure.TUN)
        if (increased(Counter.QUEUE) || increased(Counter.SEND)) add(Pressure.DROPS)
        if (increased(Counter.FAILURES)) add(Pressure.DNS)
    }

    internal fun export(now: Long): JSONObject = JSONObject().apply {
        put("flow_used", used)
        put("flow_limit", limit)
        put("bridge_ipv6", ipv6)
        for ((metric, value) in totals) put(metric.key, value)
        val age = now - latest.at
        if (age >= 0L) put("sample_age_ms", age)
        if (age in 0..SAMPLE_EXPIRY_MS && delta.isNotEmpty()) {
            put("recent", JSONObject().apply {
                put("duration_ms", durationMs)
                for ((metric, value) in delta) put(metric.key, value)
            })
        }
    }

    internal companion object {
        fun read(j: JSONObject, time: Long, previous: ConnectionQuality?): ConnectionQuality {
            val root = j.getBoolean("transparent")
            val counts = buildMap {
                for (metric in Counter.entries) {
                    when (metric) {
                        Counter.TUN_IN, Counter.TUN_OUT, Counter.REJECTED -> if (root) continue
                        Counter.BRIDGE_DROPS, Counter.BRIDGE_REFUSALS -> if (!root) continue
                        else -> Unit
                    }
                    j.count(metric.key)?.let { put(metric, it) }
                }
            }
            val last = previous?.latest
            // Two consecutive readings must cover the same counters. This also
            // establishes a fresh baseline when the first bridge report arrives.
            val history = if (last != null && time - last.at in 1..SAMPLE_EXPIRY_MS &&
                counts.keys == last.counts.keys && counts.all { (k, n) -> n >= last.counts.getValue(k) }) {
                previous.window.takeLast(15).dropWhile { time - it.at > WINDOW_MS }
            } else emptyList()
            return ConnectionQuality(j.count("flow_used"), j.count("flow_limit"),
                if (root) j.opt("bridge_ipv6") as? Boolean else null, history + Snapshot(time, counts))
        }
    }
}
