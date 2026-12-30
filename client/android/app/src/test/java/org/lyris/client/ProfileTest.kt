package org.lyris.client

import org.json.JSONArray
import org.json.JSONObject
import org.junit.Assert.*
import org.junit.Test
import java.io.File
import java.security.SecureRandom
import java.util.Base64

class ProfileTest {
    private fun key(): String {
        val bytes = ByteArray(48).also(SecureRandom()::nextBytes)
        return Base64.getUrlEncoder().withoutPadding().encodeToString(bytes)
    }

    private fun node(name: String) = Node(JSONObject().put("name", name)
        .put("addr", "[2001:db8::1]:4433").put("server_name", "test.example")
        .put("cert", key()).put("ca", key()).put("key", key()).toString())

    @Test fun importsAndSelectiveSerialization() {
        val n = node("one")
        val p = Profile().merged(parseNodes(n.uri + "\n" + node("two").uri))
        assertEquals(listOf("one", "two"), p.nodes.map { it.name })
        val restored = Profile.deserialize(p.serialize())
        assertEquals(n.uri, restored.nodes.first().uri)
        assertEquals("two", restored.selected(restored.nodes.last()).nodes[0].name)
        val config = JSONObject(restored.copy(root = true).runtime(File("/data/user/0/org.lyris.client/no_backup")))
        assertEquals("127.0.0.1:1080", config.getString("listen"))
        assertEquals("/data/user/0/org.lyris.client/no_backup/guard.sock", config.getString("guard"))
        assertEquals(2, config.getJSONArray("nodes").length())
        assertFalse(config.has("subscription"))
        assertFalse(config.has("startOnBoot"))
        assertFalse(restored.toString().contains(n.fields().getString("key")))
        val malicious = JSONObject().put("nodes", config.getJSONArray("nodes")).put("root", true)
            .put("listen", "0.0.0.0:1080").put("post_install", "command")
        val clean = Profile(nodes = parseNodes(malicious.toString()))
        assertFalse(clean.root)
        assertFalse(clean.runtime(File("/private")).contains("command"))
    }

    @Test fun rejectsAmbiguousAndOversizedImports() {
        val n = node("test")
        assertTrue(runCatching { parseNodes(n.uri + "\n" + n.uri) }.isFailure)
        assertTrue(runCatching { Node(n.fields().put("shell", "command").toString()) }.isFailure)
        assertTrue(runCatching { parseNodes("vless://unsupported") }.isFailure)
        assertTrue(runCatching { ByteArray(17).inputStream().bounded(16) }.isFailure)
        assertTrue(runCatching { boundedJson("[".repeat(33) + "]".repeat(33)) }.isFailure)
        assertTrue(runCatching { Profile(localPort = 1053) }.isFailure)
        assertTrue(runCatching { Profile(rules = "[{}]") }.isFailure)
        assertTrue(runCatching { Profile().runtime(File("/private")) }.isFailure)
        assertTrue(runCatching { node("block") }.isFailure)
    }

    @Test fun uidRulesCannotBecomeGlobalByAccident() {
        val p = Profile(appMode = "include", root = true)
        assertTrue(runCatching { p.guardArgs(emptySet(), 10123) }.isFailure)
        assertTrue(runCatching { p.guardArgs(setOf(10123), 10123) }.isFailure)
        assertEquals(listOf("--include", "10002,10003", "--lan"),
            p.guardArgs(setOf(10003, 10002), 10123))
        assertEquals(listOf("--exclude", "10005"), p.copy(lan = false, appMode = "exclude")
            .guardArgs(setOf(10005), 10123))
    }

    @Test fun backupAuthenticatedAndPrivilegesReset() {
        val p = Profile(nodes = listOf(node("phone")), root = true, startOnBoot = true)
        val password = key()
        val out = Vault.backup(p, password)
        val restored = Vault.restore(out, password)
        assertFalse(restored.root)
        assertFalse(restored.startOnBoot)
        assertEquals(p.nodes.first().uri, restored.nodes.first().uri)
        assertFalse(out.decodeToString().contains(p.nodes.first().fields().getString("key")))
        out[out.lastIndex] = (out.last().toInt() xor 1).toByte()
        assertTrue(runCatching { Vault.restore(out, password) }.isFailure)
        assertTrue(runCatching { Vault.backup(p, "short") }.isFailure)
    }

    @Test fun malformedInvitationsDoNotTriggerNetworkCalls() {
        val random = kotlin.random.Random(45)
        repeat(350) {
            val invalid = Base64.getUrlEncoder().withoutPadding().encodeToString(random.nextBytes(random.nextInt(0, 500)))
            assertTrue(runCatching { invitationAddress(INVITE_URI + invalid) }.isFailure)
            assertTrue(runCatching { parseNodes(NODE_URI + invalid) }.isFailure)
        }
        val token = Base64.getUrlEncoder().withoutPadding().encodeToString(random.nextBytes(32))
        val json = JSONObject().put("token", token).put("addr", "127.0.0.1:4433")
        val encoded = Base64.getUrlEncoder().withoutPadding().encodeToString(json.toString().toByteArray())
        assertEquals("127.0.0.1:4433", invitationAddress(INVITE_URI + encoded))
    }

    @Test fun connectionRatesSurviveReorderingWithoutCrossingIds() {
        fun link(id: Int, counter: Int) = JSONObject().put("id", id).put("target", "test.example:443")
            .put("network", "tcp").put("outbound", "proxy").put("uid", 10004)
            .put("peer", "preferred").put("rule", JSONObject.NULL).put("inbound", "tproxy")
            .put("age_ms", 5600).put("tx", counter).put("rx", counter * 2)
        val j = JSONObject().put("uptime", 42).put("tx", 1000).put("rx", 2000)
            .put("active", 2).put("rtt_ms", 3).put("lost_packets", 1).put("recovered", 2)
            .put("queue_drops", 3).put("send_drops", 4).put("cpu_ms", 200).put("transparent", true)
        j.put("connections", JSONArray().put(link(0, 100)).put(link(1, 15)))
        val first = Reading().next(j, 1000)
        assertNull(first.links.first().speed)
        j.put("connections", JSONArray().put(link(1, 25)).put(link(2, 1000)))
        val next = first.next(j.put("cpu_ms", 400), 3000)
        assertEquals(Sample(5, 10), next.links.first().speed)
        assertNull(next.links[1].speed)
        assertNull(next.links.first().rule)
        assertEquals(10004, next.links.first().uid)
        assertEquals("preferred", next.links.first().peer)
        assertEquals(5600L, next.links.first().ageMs)
        assertEquals(10L, next.cpuPct)
        assertEquals(3L, next.queueDrops)
        assertEquals(4L, next.sendDrops)
        assertNull(next.next(j.put("cpu_ms", JSONObject.NULL), 4000).cpuPct)
        assertNull(next.next(j, 10_000).links.first().speed)
    }

    @Test fun statsUseMeasuredElapsedTime() {
        val j = JSONObject().put("uptime", 42).put("tx", 1000).put("rx", 2000)
            .put("active", 0).put("rtt_ms", 3).put("lost_packets", 1).put("recovered", 2)
            .put("connections", JSONArray()).put("transparent", true)
        val first = Reading().next(j, 1000)
        assertTrue(first.history.isEmpty())
        val next = first.next(j.put("tx", 4000).put("rx", 9000), 3000)
        assertEquals(Sample(1500, 3500), next.history.last())
        assertTrue(next.next(j, 9500).history.isEmpty())
        assertEquals("1.0 KiB", bytes(1024))
    }
}
