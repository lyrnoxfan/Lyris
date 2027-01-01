package org.lyris.client

import org.json.JSONArray
import org.json.JSONObject
import org.junit.Assert.*
import org.junit.Test

class ConnectionQualityTest {
    private fun status() = JSONObject().put("uptime", 42).put("tx", 1200).put("rx", 3400)
        .put("active", 2).put("rtt_ms", 8).put("lost_packets", 2).put("recovered", 1)
        .put("transparent", false).put("connections", JSONArray())

    private fun sample() = status().put("flow_limit", 100).put("flow_used", 42)
        .put("send_drops", 2).put("queue_drops", 4).put("flow_refusals", 6)
        .put("dns_hits", 21).put("dns_upstream_attempts", 8).put("dns_failures", 4)
        .put("network_resets", 1)

    @Test fun oldCoresAndInvalidFieldsDoNotSynthesizeZeroes() {
        val legacy = Reading().next(status().put("queue_drops", 3), 1000).quality!!
        assertFalse(legacy.hasDns || legacy.hasBridge || legacy.hasTun)
        assertNull(legacy.load)
        assertTrue(legacy.pressures.isEmpty())
        assertEquals(mapOf(Counter.QUEUE to 3L), legacy.totals)
        val bad = status().put("dns_hits", "12").put("dns_upstream_attempts", JSONObject.NULL)
            .put("dns_failures", -1).put("flow_used", 0.5).put("flow_limit", 0)
            .put("tun_rejected", false).put("bridge_ipv6", "true").put("transparent", true)
        val q = Reading().next(bad, 1000).quality!!
        assertNull(q.used)
        assertNull(q.ipv6)
        assertTrue(q.totals.isEmpty())
        assertNull(Reading().next(bad.put("flow_used", 1), 2000).quality!!.load)
    }

    @Test fun cumulativeFailuresAreQuietAndNewFailuresExpire() {
        val j = sample()
        val first = Reading().next(j, 1000)
        val initial = requireNotNull(first.quality)
        assertTrue(initial.delta.isEmpty())
        assertTrue(initial.pressures.isEmpty())
        val quiet = first.next(j, 2000)
        val idle = requireNotNull(quiet.quality)
        assertEquals(0L, idle.delta[Counter.FAILURES])
        assertTrue(idle.pressures.isEmpty())
        j.put("dns_hits", 23).put("dns_upstream_attempts", 11).put("dns_failures", 5)
        val fail = quiet.next(j, 3200)
        val q = fail.quality!!
        assertEquals(2200L, q.durationMs)
        assertEquals(2L, q.delta[Counter.HITS])
        assertEquals(3L, q.delta[Counter.ATTEMPTS])
        assertEquals(1L, q.delta[Counter.FAILURES])
        assertEquals(listOf(Pressure.DNS), q.pressures)
        val later = fail.next(j, 7200).next(j, 11200).next(j, 13200).quality!!
        assertEquals(10000L, later.durationMs)
        assertTrue(later.pressures.isEmpty())
    }

    @Test fun onlyCurrentOccupancyAndNewDropOrRefusalCountsSignalPressure() {
        val j = sample().put("flow_used", 90)
        val first = Reading().next(j, 1000)
        assertEquals(listOf(Pressure.LIMIT), first.quality!!.pressures)
        val quiet = first.next(j.put("flow_used", 89), 2000)
        assertTrue(quiet.quality!!.pressures.isEmpty())
        val q = quiet.next(j.put("flow_refusals", 8).put("queue_drops", 6).put("send_drops", 3), 3000).quality!!
        assertEquals(listOf(Pressure.LIMIT, Pressure.DROPS), q.pressures)
        assertEquals(2L, q.delta[Counter.REFUSALS])
        assertEquals(2L, q.delta[Counter.QUEUE])
        assertEquals(1L, q.delta[Counter.SEND])
    }

    @Test fun discontinuitiesDiscardTheWindow() {
        val first = Reading().next(sample(), 1000)
        val j = sample().put("dns_failures", 8)
        for (time in listOf(900L, 1000L, 6001L)) {
            assertTrue(first.next(j, time).quality!!.delta.isEmpty())
        }
        for ((key, value) in listOf("network_resets" to 2, "uptime" to 1, "tx" to 0, "rx" to 0,
            "transparent" to true, "dns_hits" to 1, "dns_hits" to JSONObject.NULL)) {
            val q = first.next(JSONObject(j.toString()).put(key, value), 2000).quality!!
            assertTrue(key, q.pressures.isEmpty())
            assertTrue(key, q.delta.isEmpty())
        }
    }

    @Test fun bridgeRequiresAReportAndDoesNotMixWithVpn() {
        val root = sample().put("transparent", true).put("tun_rejected", 9)
        val first = Reading().next(root, 1000)
        val initial = requireNotNull(first.quality)
        assertFalse(initial.hasBridge || initial.hasTun)
        root.put("bridge_ipv6", false).put("bridge_queue_drops", 43).put("bridge_flow_refusals", 5)
        val baseline = first.next(root, 2000)
        val bridge = requireNotNull(baseline.quality)
        assertEquals(false, bridge.ipv6)
        assertTrue(bridge.hasBridge)
        assertTrue(bridge.pressures.isEmpty())
        val issue = baseline.next(root.put("bridge_queue_drops", 44), 3000)
        assertEquals(listOf(Pressure.BRIDGE), issue.quality!!.pressures)
        val vpn = root.put("transparent", false).put("tun_in_packets", 12).put("tun_out_packets", 4)
        val fresh = issue.next(vpn, 4000)
        val tun = requireNotNull(fresh.quality)
        assertFalse(tun.hasBridge)
        assertTrue(tun.hasTun)
        val q = fresh.next(vpn.put("tun_rejected", 10).put("tun_in_packets", 14), 5000).quality!!
        assertEquals(listOf(Pressure.TUN), q.pressures)
        assertEquals(2L, q.delta[Counter.TUN_IN])
        assertEquals(0L, q.delta[Counter.TUN_OUT])
    }

    @Test fun exportIncludesOnlyKnownMetricsAndOmitsStaleDeltas() {
        val j = sample().put("transparent", true).put("bridge_ipv6", false)
            .put("dns_hosts", "sensitive-domain").put("bridge_token", "sensitive-key")
            .put("connections", JSONArray().put(JSONObject().put("target", "sensitive-target")
                .put("peer", "sensitive-peer").put("network", "tcp").put("outbound", "proxy")))
        val reading = Reading().next(j, 1000).next(j.put("dns_hits", 24), 3000)
        val state = EngineState(Phase.RUNNING, reading)
        val profile = Profile(root = true, subscription = "https://sensitive-sub.example/")
        val text = report(profile, state, emptyList(), 3200)
        assertFalse(text.contains("sensitive"))
        val q = JSONObject(text).getJSONObject("quality")
        assertFalse(q.getBoolean("bridge_ipv6"))
        assertEquals(24L, q.getLong("dns_hits"))
        assertEquals(200L, q.getLong("sample_age_ms"))
        assertEquals(3L, q.getJSONObject("recent").getLong("dns_hits"))
        assertEquals(2000L, q.getJSONObject("recent").getLong("duration_ms"))
        assertFalse(JSONObject(report(profile, state, emptyList(), 9000)).getJSONObject("quality").has("recent"))
    }
}
