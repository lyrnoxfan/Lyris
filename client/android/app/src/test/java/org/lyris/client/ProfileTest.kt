package org.lyris.client

import org.json.JSONArray
import org.json.JSONObject
import org.junit.Assert.*
import org.junit.Test
import java.io.File
import java.security.SecureRandom
import java.util.Base64

class ProfileTest {
    @Test fun interceptedModesUseDomainDnsForSplitRouting() {
        val p = Profile(nodes = listOf(node("entry")), root = true)
        fun config(profile: Profile) = JSONObject(profile.runtime(File("/private")))
        // Root and VPN interception both need FakeIP answers so the router can
        // match the original hostname against the China domain list.
        for (profile in listOf(
            p, p.copy(mode = "mainland"),
            p.copy(root = false, vpn = true), p.copy(root = false, vpn = true, mode = "mainland"),
        )) {
            val dns = config(profile).getJSONObject("dns")
            val fake = dns.getJSONObject("fake_ip")
            assertEquals(5, fake.getInt("ttl"))
            assertEquals(32768, fake.getInt("capacity"))
            assertEquals(60, fake.getInt("grace"))
            assertEquals("ipv4_only", dns.getString("strategy"))
            val server = dns.getJSONArray("servers").getJSONObject(0)
            assertEquals("udp://8.8.8.8", server.getString("address"))
            assertEquals("proxy", server.getString("via"))
        }
        // Local listeners carry hostnames themselves and use real answers.
        val local = config(p.copy(root = false, vpn = false)).getJSONObject("dns")
        assertFalse(local.has("fake_ip"))
        assertEquals("udp://8.8.8.8", local.getJSONArray("servers").getJSONObject(0).getString("address"))
        // Host DNS entries are answered before FakeIP and travel in the DNS config.
        val hosted = config(p.copy(hosts = """{"a.com":["1.1.1.1"]}""")).getJSONObject("dns")
        assertTrue(hosted.has("fake_ip"))
        assertEquals("1.1.1.1", hosted.getJSONObject("hosts").getJSONArray("a.com").getString(0))
        assertFalse(config(p).getJSONObject("dns").has("hosts"))
        // Custom IP or DoT keeps FakeIP in intercepted modes.
        val custom = config(p.copy(dns = dnsFromInput("223.5.5.5")!!)).getJSONObject("dns")
        assertEquals("udp://223.5.5.5", custom.getJSONArray("servers").getJSONObject(0).getString("address"))
        assertTrue(custom.has("fake_ip"))
        val dot = config(p.copy(dns = dnsFromInput("dns.google") { "8.8.8.8" }!!)).getJSONObject("dns")
            .getJSONArray("servers").getJSONObject(0)
        assertEquals("tls://dns.google", dot.getString("address"))
        assertEquals("8.8.8.8", dot.getString("bootstrap"))
        assertEquals("proxy", dot.getString("via"))
        // Removed modes fold into rule split when an older profile is loaded.
        for (legacy in listOf("rules", "direct")) {
            val raw = JSONObject(Profile(nodes = listOf(node("entry"))).serialize().decodeToString())
                .put("mode", legacy).toString().toByteArray()
            assertEquals("mainland", Profile.deserialize(raw).mode)
        }
        assertEquals(listOf("proxy", "mainland"), MODES)
    }

    @Test fun rootAlwaysUsesBpf2socksWithoutDriverChoices() {
        assertEquals(listOf("vpn_mode", "root_mode"), networkModes)
        val p = Profile(root = true)
        assertEquals(listOf("--lan"), Profile.deserialize(p.serialize()).guardArgs())
        assertEquals(emptyList<String>(), p.copy(lan = false).guardArgs())
        assertEquals("bpf2socks", p.rootDriver)
        assertEquals("Root · bpf2socks", p.rootLabel)
        assertFalse(p.canApplyToRoot(p.copy(root = false, vpn = true)))
        assertTrue(Profile.deserialize(Profile(vpn = false).serialize()).vpn)
        for (stage in listOf(
            "guard_lock", "guard_core", "guard_socket", "guard_policy", "guard_rules",
            "guard_ip_rule", "guard_table", "guard_mark", "guard_tunnel", "guard_journal",
            "guard_bpf", "guard_bridge", "guard_link", "guard_check", "guard_ipv6", "recover",
        )) {
            assertEquals(stage, rootFailure(stage))
        }
        assertEquals("Root · bpf2socks", Profile(root = true).rootLabel)
        assertEquals(6, ProxyService.ROOT_HEARTBEAT_MAX_MISS)
    }

    @Test fun rootUpdatesKeepTheExistingLeaseOnlyWhenCompatible() {
        val root = Profile(root = true)
        assertTrue(root.canApplyToRoot(root.copy(mode = "mainland", preset = "latency")))
        assertFalse(root.canApplyToRoot(root.copy(lan = !root.lan)))
        assertFalse(root.canApplyToRoot(root.copy(limits = 64)))
        assertFalse(root.canApplyToRoot(root.copy(root = false, vpn = true)))
    }

    @Test fun compactImportOnlyPreviewsValidatedHosts() {
        val token = Base64.getUrlEncoder().withoutPadding().encodeToString(ByteArray(32))
        val path = "/$token/$token"
        val web = WEB_URI + "proxy.example.org:443" + path
        assertTrue(isInvitation(web))
        assertEquals("proxy.example.org:443", invitationAddress(web))
        assertTrue(runCatching { invitationAddress(web + "?token") }.isFailure)
        for (addr in listOf("127.0.0.1:4433", "[2001:db8::1]:4433", "proxy.example.org:4433")) {
            val uri = SHORT_URI + addr + path
            assertTrue(isInvitation(uri))
            assertEquals(addr, invitationAddress(uri))
            assertTrue(runCatching { parseNodes(uri) }.isFailure)
        }
        for (value in listOf("a@host:4433$path", "host:0$path", "host:4433$path/", "host:4433/$token/x",
            "host:4433$path#fragment", "host:4433/$token/$token=")) {
            assertTrue(runCatching { invitationAddress(SHORT_URI + value) }.isFailure)
        }
        assertEquals("guard_rules", rootFailure("guard_rules"))
        assertEquals("guard", rootFailure("untrusted diagnostic"))
    }

    private fun key(): String {
        val bytes = ByteArray(48).also(SecureRandom()::nextBytes)
        return Base64.getUrlEncoder().withoutPadding().encodeToString(bytes)
    }

    private fun node(name: String) = Node(JSONObject().put("name", name)
        .put("addr", "[2001:db8::1]:4433").put("server_name", "test.example")
        .put("cert", key()).put("ca", key()).put("key", key()).toString())

    @Test fun transportIsSavedAndAppliedIndependentlyPerNode() {
        val first = node("one")
        val second = node("two")
        val profile = Profile(nodes = listOf(first, second))
        for (choice in listOf("tcp", "quic", "auto")) {
            val changed = profile.edited(first.name, first.edited(first.name, first.address, choice, ""))
            val saved = Profile.deserialize(changed.serialize())
            val nodes = JSONObject(saved.runtime(File("/private"))).getJSONArray("nodes")
            assertEquals(choice, nodes.getJSONObject(0).getString("transport"))
            assertEquals("quic", saved.nodes.last().transport)
            assertEquals(choice, parseNodes(saved.nodes.first().uri).single().transport)
        }
    }

    @Test fun addingAnExceptionPreservesEveryRoutingPolicy() {
        for (mode in MODES) {
            val before = Profile(mode = mode, nodes = listOf(node("entry")))
            val after = before.saveRule("suffix", "example.org", "direct").saveRule("port", "853", "block")
            val config = JSONObject(after.runtime(File("/private")))
            assertEquals(mode, config.getString("mode"))
            assertEquals("example.org", config.getJSONArray("rules").getJSONObject(0).getString("suffix"))
            assertEquals(853, config.getJSONArray("rules").getJSONObject(1).get("port"))
            assertEquals(mode == "mainland" || mode == "rules", before.needsRestart(after))
        }
    }

    @Test fun editingASingleConditionKeepsItsPositionAndNeverFlattensAdvancedRules() {
        val p = Profile(mode = "mainland", rules = """[
            {"name":"first","suffix":"example.org","outbound":"direct"},
            {"port":[80,90],"outbound":"block"},
            {"domain":"api.example","network":"tcp","outbound":"proxy"},
            {"any":[{"suffix":"example.net"}],"outbound":"direct"}
        ]""")
        val edited = p.saveRule("port", "443", "proxy", 0)
        val list = JSONArray(edited.rules)
        assertEquals(4, list.length())
        assertEquals("first", list.getJSONObject(0).getString("name"))
        assertFalse(list.getJSONObject(0).has("suffix"))
        assertEquals("port", list.getJSONObject(0).simpleKind())
        assertEquals("mainland", edited.mode)
        for (index in 1..3) {
            assertNull(list.getJSONObject(index).simpleKind())
            assertEquals(JSONArray(p.rules).get(index).toString(), list.get(index).toString())
            assertTrue(runCatching { p.saveRule("port", "443", "proxy", index) }.isFailure)
        }
    }

    @Test fun onlyEffectiveSessionChangesCauseRestarts() {
        val entry = node("entry")
        val exit = node("exit").edited("exit", "exit.example:443", "tcp", "Lab")
        val p = Profile(nodes = listOf(entry, exit), vpn = true)
        val chain = NodeChain("Work", listOf("entry", "exit"))
        val saved = p.saveChain(null, chain, false)
        val active = saved.activate(chain.name)
        val regroup = entry.edited(entry.name, entry.address, entry.transport, "New")
        assertFalse(p.needsRestart(p.edited(entry.name, regroup)))
        assertFalse(p.needsRestart(Profile.deserialize(p.serialize())))
        assertFalse(p.needsRestart(saved))
        assertFalse(saved.needsRestart(p))
        assertFalse(active.needsRestart(active.saveChain(chain.name, chain.copy(name = "New"), true)))
        assertTrue(active.needsRestart(active.saveChain(chain.name, chain.copy(hops = chain.hops.reversed()), true)))
        assertTrue(saved.needsRestart(active))
        assertTrue(active.needsRestart(saved))
        assertTrue(p.needsRestart(p.selected(exit)))
        val switched = active.useSingleNode(exit)
        assertNull(switched.chain)
        assertEquals("proxy", switched.mode)
        assertSame(exit, switched.nodes.first())
        assertEquals("mainland", active.copy(mode = "mainland").useSingleNode(exit).mode)
        assertTrue(runCatching { active.useSingleNode(node("unknown")) }.isFailure)
        assertTrue(p.needsRestart(p.copy(nodes = emptyList())))
        assertTrue(p.needsRestart(p.copy(vpn = false, root = true)))
        assertTrue(p.needsRestart(p.copy(dns = """{"strategy":"ipv4_first"}""")))
        assertTrue(p.needsRestart(p.copy(mode = "mainland")))
        val probes = mapOf("entry" to 10L)
        assertEquals(probes, retainProbes(p.nodes, listOf(regroup), probes))
        for (field in listOf("cert", "ca", "key")) {
            val rotated = Node(entry.fields().put(field, key()).toString())
            assertTrue(p.needsRestart(p.edited(entry.name, rotated)))
            assertTrue(retainProbes(p.nodes, listOf(rotated), probes).isEmpty())
        }
    }

    @Test fun refreshingCredentialsPreservesLocalGroupsAndNodeOrder() {
        val a = Node(node("a").fields().toString(), "Group A")
        val b = node("b")
        val profile = Profile(nodes = listOf(a, b))
        assertEquals(profile, profile.merged(parseNodes(a.uri)))
        val fresh = node("a")
        val updated = profile.merged(listOf(node("new1"), fresh, node("new2")))
        assertEquals(listOf("a", "b", "new1", "new2"), updated.nodes.map { it.name })
        assertEquals("Group A", updated.nodes.first().group)
        assertEquals(fresh.uri, updated.nodes.first().uri)
        val moved = profile.merged(listOf(Node(fresh.fields().toString(), "Group B")))
        assertEquals("Group B", moved.nodes.first().group)
        assertTrue(profile.needsRestart(moved))
    }

    @Test fun importsAndSelectiveSerialization() {
        val n = node("one")
        val p = Profile().merged(parseNodes(n.uri + "\n" + node("two").uri))
        assertEquals(listOf("one", "two"), p.nodes.map { it.name })
        val restored = Profile.deserialize(p.serialize())
        assertEquals(n.uri, restored.nodes.first().uri)
        assertEquals("two", restored.selected(restored.nodes.last()).nodes[0].name)
        val config = JSONObject(restored.copy(root = true, vpn = false).runtime(File("/data/user/0/org.lyris.client/no_backup")))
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

    @Test fun vpnModeDoesNotEnterRootOrExposeControlSettingsFromImports() {
        val p = Profile(nodes = listOf(node("test")), vpn = true, startOnBoot = true)
        val saved = Profile.deserialize(p.serialize())
        assertTrue(saved.vpn)
        assertFalse(saved.root)
        val config = JSONObject(saved.runtime(File("/private/session")))
        assertFalse(config.getBoolean("transparent"))
        assertFalse(config.has("guard") || config.has("vpn") || config.has("packages"))
        assertEquals("/private/session/control.sock", config.getString("control"))
        assertTrue(runCatching { p.copy(root = true) }.isFailure)
        val password = key()
        val restored = Vault.restore(Vault.backup(p, password), password)
        assertFalse(restored.vpn || restored.root || restored.startOnBoot)
    }

    @Test fun legacyRestrictedProfilesNeverExpandCaptureSilently() {
        val old = JSONObject(Profile(nodes = listOf(node("test")), root = true, startOnBoot = true)
            .serialize().decodeToString())
        for (mode in listOf("include", "exclude")) {
            old.put("appMode", mode).put("packages", JSONArray().put("org.example"))
            val restored = Profile.deserialize(old.toString().toByteArray())
            assertTrue(restored.reviewRequired)
            assertFalse(restored.root || restored.vpn || restored.startOnBoot)
            assertTrue(runCatching { restored.runtime(File("/private")) }.isFailure)
            assertTrue(Profile.deserialize(restored.serialize()).reviewRequired)
        }
        old.put("appMode", "all")
        assertTrue(Profile.deserialize(old.toString().toByteArray()).root)
        old.put("rules", """[{"all":[{"uid":12000}],"outbound":"proxy"}]""")
        assertTrue(Profile.deserialize(old.toString().toByteArray()).reviewRequired)
        val current = JSONObject(Profile().serialize().decodeToString())
        assertFalse(current.has("appMode") || current.has("packages"))
        assertTrue(runCatching { Profile(vpn = true, root = true) }.isFailure)
    }

    @Test fun chainsAreOrderedAndNeverBecomeImplicitFailover() {
        val paris = node("Paris").edited("Paris", "entry.example:443", "quic", "Lab")
        val berlin = node("Berlin").edited("Berlin", "relay.example:443", "tcp", "Lab")
        val oslo = node("Oslo").edited("Oslo", "exit.example:443", "quic", "Lab")
        val initial = Profile(nodes = listOf(paris, berlin, oslo))
        val hops = NodeChain("North", listOf("Paris", "Berlin", "Oslo"))
        val saved = initial.saveChain(null, hops, false)
        assertNull(saved.chain)
        val p = saved.activate("North")
        assertEquals("proxy", p.mode)
        val runtime = JSONObject(p.runtime(File("/private")))
        assertEquals(3, runtime.getJSONArray("chain").length())
        assertEquals("Berlin", runtime.getJSONArray("chain").get(1))
        assertFalse(runtime.has("chains"))
        assertEquals(hops, Profile.deserialize(p.serialize()).chain)
        val changed = p.edited("Oslo", oslo.edited("Nord", "end.example:443", "auto", "", "end.example"))
        assertEquals("Nord", changed.chain?.hops?.last())
        val order = hops.hops.moveHop(2, 0)
        assertEquals(listOf("Oslo", "Paris", "Berlin"), order)
        val reordered = p.saveChain("North", NodeChain("West", order), false)
        assertEquals("West", reordered.activeChain)
        assertTrue(runCatching { p.selected(oslo) }.isFailure)
        assertTrue(runCatching { p.copy(nodes = listOf(paris, oslo)) }.isFailure)
        assertTrue(runCatching { p.copy(chains = emptyList()) }.isFailure)
        assertTrue(runCatching { NodeChain("repeat", listOf("Paris", "Paris")) }.isFailure)
        assertTrue(runCatching { NodeChain("short", listOf("Paris")) }.isFailure)
        assertTrue(runCatching { NodeChain("long", listOf("a", "b", "c", "d", "e")) }.isFailure)
        assertTrue(runCatching { p.edited("Berlin", berlin.edited("Berlin", "ENTRY.example:443", "quic", "")) }.isFailure)
        assertTrue(runCatching { p.saveChain(null, NodeChain("Unknown", listOf("Oslo", "Rome")), false) }.isFailure)
        val off = p.activate(null)
        assertEquals(0, JSONObject(off.runtime(File("/private"))).getJSONArray("chain").length())
        assertEquals(hops, off.chains.single())
        assertEquals("mainland", JSONObject(p.copy(mode = "mainland").runtime(File("/private"))).getString("mode"))
    }

    @Test fun dnsChoicesRoundTripAndPreserveCustomJson() {
        assertEquals("dns_auto", dnsChoice(""))
        assertEquals("dns_auto", dnsChoice(AUTO_DNS))
        assertEquals("dns_custom", dnsChoice("""{"servers":[{"tag":"default","address":"system"}]}"""))
        val ip = dnsFromInput("223.5.5.5")!!
        assertEquals("dns_custom", dnsChoice(ip))
        assertEquals("223.5.5.5", dnsCustomText(ip))
        assertEquals(ip, dnsFromInput(dnsCustomText(ip)))
        val dot = dnsFromInput("dns.google") { "8.8.8.8" }!!
        assertEquals("dns_custom", dnsChoice(dot))
        assertEquals("dns.google", dnsCustomText(dot))
        assertEquals(dot, dnsFromInput(dnsCustomText(dot)) { "8.8.8.8" })
        assertNotNull(dnsFromInput("2400:3200::1"))
        assertNull(dnsFromInput("not a host"))
        assertNull(dnsFromInput("dns.google") { null })
        // Legacy JSON configurations remain editable and unchanged.
        val legacy = """{"servers":[{"tag":"default","address":"https://dns.google/dns-query","bootstrap":"8.8.8.8","via":"proxy"}]}"""
        assertEquals("dns_custom", dnsChoice(legacy))
        assertEquals(legacy, dnsCustomText(legacy))
        assertEquals(JSONObject(legacy).toString(), dnsFromInput(legacy))
    }

    @Test fun hostDnsEntriesRoundTripAndRejectInvalidInput() {
        assertEquals(listOf("a.com" to "1.1.1.1", "b.com" to "2001:db8::2"), hostRows("""{"a.com":["1.1.1.1"],"b.com":["2001:db8::2"]}"""))
        val rows = listOf("A.com." to " 1.1.1.1 ", "a.com" to "1.1.1.1, 2.2.2.2", "b.com" to "2.2.2.2", "" to "")
        assertEquals("""{"a.com":["1.1.1.1","2.2.2.2"],"b.com":["2.2.2.2"]}""", hostsJson(rows))
        assertEquals(listOf("a.com" to "1.1.1.1, 2.2.2.2"), hostRows("""{"a.com":["1.1.1.1","2.2.2.2"]}"""))
        assertNull(hostsJson(listOf("a.com" to "1.1.1.1, bad")))
        assertNull(hostsJson(listOf("a.com" to "1.1.1.1, 2.2.2.2, 3.3.3.3, 4.4.4.4, 5.5.5.5, 6.6.6.6, 7.7.7.7, 8.8.8.8, 9.9.9.9")))
        assertNull(hostsJson(listOf("a.com" to "")))
        assertNull(hostsJson(listOf("bad host" to "1.1.1.1")))
        assertNull(hostsJson(listOf("a.com" to "1.1.1")))
        assertNull(hostsJson(listOf("a.com" to "999.1.1.1")))
        assertNull(hostsJson(listOf("" to "1.1.1.1")))
        assertTrue(isIpAddress("2400:3200::1"))
        assertFalse(isIpAddress("dns.google"))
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
            .put("network", "tcp").put("outbound", "proxy")
            .put("peer", "preferred").put("rule", JSONObject.NULL).put("inbound", "tproxy")
            .put("age_ms", 5600).put("tx", counter).put("rx", counter * 2)
        val j = JSONObject().put("uptime", 42).put("tx", 1000).put("rx", 2000)
            .put("active", 2).put("rtt_ms", 3).put("lost_packets", 1).put("recovered", 2)
            .put("fec_sent", 21).put("fec_skipped", 2).put("quic_fallbacks", 1)
            .put("queue_drops", 3).put("send_drops", 4).put("cpu_ms", 200).put("transparent", true)
        j.put("connections", JSONArray().put(link(0, 100)).put(link(1, 15)))
        val first = Reading().next(j, 1000)
        assertNull(first.links.first().speed)
        j.put("connections", JSONArray().put(link(1, 25)).put(link(2, 1000)))
        val next = first.next(j.put("cpu_ms", 400), 3000)
        assertEquals(Sample(5, 10), next.links.first().speed)
        assertNull(next.links[1].speed)
        assertNull(next.links.first().rule)
        assertEquals("preferred", next.links.first().peer)
        assertEquals(5600L, next.links.first().ageMs)
        assertEquals(10L, next.cpuPct)
        assertEquals(3L, next.queueDrops)
        assertEquals(4L, next.sendDrops)
        assertEquals(21L, next.fecSent)
        assertEquals(2L, next.fecSkipped)
        assertEquals(1L, next.quicFallbacks)
        assertNull(next.next(j.put("cpu_ms", JSONObject.NULL), 4000).cpuPct)
        assertNull(next.next(j, 10_000).links.first().speed)
    }

    @Test fun statsUseMeasuredElapsedTime() {
        val j = JSONObject().put("uptime", 42).put("tx", 1000).put("rx", 2000)
            .put("active", 0).put("rtt_ms", 3).put("lost_packets", 1).put("recovered", 2)
            .put("connections", JSONArray()).put("transparent", true)
        val first = Reading().next(j, 1000)
        assertTrue(first.history.isEmpty())
        assertNull(first.rootDnsSent)
        assertNull(first.rootTcpDns)
        assertNull(first.webHeaderTimeouts)
        j.put("network_resets", 3).put("root_dns_sent", 4).put("root_tcp_opened", 2).put("root_tcp_failures", 1)
            .put("root_tcp_dns", 6).put("root_tcp_blocked", 7)
            .put("root_udp_refused", 8).put("root_udp_timeout", 9)
            .put("root_tcp_exit_timeout", 10).put("root_tcp_local_timeout", 11)
            .put("root_tcp_other", 12).put("root_udp_exit_timeout", 13)
            .put("root_udp_local_timeout", 14).put("root_udp_other", 15)
            .put("root_udp_dns", 16).put("root_udp_blocked", 17)
            .put("web_session_timeouts", 18).put("web_header_timeouts", 19).put("web_reply_timeouts", 20)
        val next = first.next(j.put("tx", 4000).put("rx", 9000), 3000)
        assertEquals(3L, next.networkResets)
        assertEquals(18L, next.webSessionTimeouts)
        assertEquals(19L, next.webHeaderTimeouts)
        assertEquals(20L, next.webReplyTimeouts)
        assertEquals(4L, next.rootDnsSent)
        assertEquals(2L, next.rootTcpOpened)
        assertEquals(1L, next.rootTcpFailures)
        assertEquals(6L, next.rootTcpDns)
        assertEquals(7L, next.rootTcpBlocked)
        assertEquals(8L, next.rootUdpRefused)
        assertEquals(9L, next.rootUdpTimeout)
        assertEquals(10L, next.rootTcpExitTimeout)
        assertEquals(11L, next.rootTcpLocalTimeout)
        assertEquals(12L, next.rootTcpOther)
        assertEquals(13L, next.rootUdpExitTimeout)
        assertEquals(14L, next.rootUdpLocalTimeout)
        assertEquals(15L, next.rootUdpOther)
        assertEquals(16L, next.rootUdpDns)
        assertEquals(17L, next.rootUdpBlocked)
        assertEquals(Sample(1500, 3500), next.history.last())
        assertTrue(next.next(j, 9500).history.isEmpty())
        assertEquals("1.0 KiB", bytes(1024))
    }

    @Test fun probeRetentionAndEditorValidatorsWorkAsExpected() {
        val alpha = node("alpha").edited("alpha", "a.example:443", "quic", "g")
        val beta = node("beta").edited("beta", "b.example:443", "tcp", "g")
        val probes = mapOf("alpha" to 42L, "beta" to 180L)
        // Reordering on selection preserves all probe readings.
        assertEquals(probes, retainProbes(listOf(alpha, beta), listOf(beta, alpha), probes))
        // Changing address or transport invalidates only that node's probe.
        val betaMoved = beta.edited("beta", "b2.example:443", "tcp", "g")
        assertEquals(mapOf("alpha" to 42L), retainProbes(listOf(alpha, beta), listOf(alpha, betaMoved), probes))
        // Removing a node drops its probe.
        assertEquals(mapOf("beta" to 180L), retainProbes(listOf(alpha, beta), listOf(beta), probes))

        val rules = """[{"suffix":"a.example","outbound":"direct"},{"port":443,"outbound":"proxy"}]"""
        val swapped = JSONArray(reorderRulesJson(rules, 1, 0))
        assertEquals(443, swapped.getJSONObject(0).getInt("port"))
        assertEquals("a.example", swapped.getJSONObject(1).getString("suffix"))


    }
}
