package org.lyris.client

import kotlinx.coroutines.runBlocking
import org.json.JSONObject
import org.junit.Assert.*
import org.junit.Test
import java.io.ByteArrayInputStream
import java.io.File
import java.nio.file.Files
import java.util.zip.ZipEntry
import java.util.zip.ZipOutputStream

class SessionPolicyTest {
    @Test fun samplingIsDrivenOnlyByVisibleConsumers() {
        assertEquals(Page.STATUS, Page.CONNECTIONS.tab)
        assertEquals(Page.STATUS, Page.CONNECTIONS.back)
        assertEquals(Page.NODES, Page.STATUS.back)
        var wakes = 0
        val demand = ScreenDemand { wakes++ }
        val one = Any()
        val two = Any()
        assertNull(demand.current.delayMs(false))
        for (page in listOf(Page.NODES, Page.ROUTING, Page.SETTINGS)) assertEquals(Sampling.PAUSED, samplingFor(page, ""))
        assertEquals(Sampling.PAUSED, samplingFor(Page.CONNECTIONS, "logs"))
        assertEquals(Sampling.SUMMARY, samplingFor(Page.NODES, "diagnostics"))
        demand.update(one, samplingFor(Page.STATUS, ""))
        assertEquals(1000L, demand.current.delayMs(false))
        assertEquals(2000L, demand.current.delayMs(true))
        demand.update(two, samplingFor(Page.CONNECTIONS, ""))
        assertEquals(Sampling.CONNECTIONS, demand.current)
        demand.update(one, Sampling.PAUSED)
        assertEquals(2, wakes)
        demand.update(two, Sampling.PAUSED)
        assertNull(demand.current.delayMs(true))
        assertEquals(3, wakes)
    }

    @Test fun oldCoreRejectsSummaryJustOnce() = runBlocking {
        val requests = mutableListOf<String>()
        val reader = StatusReader { cmd ->
            requests.add(cmd)
            JSONObject(if (cmd == "summary") """{"error":"rejected"}""" else """{"connections":[{"id":1}]}""")
        }
        repeat(3) { assertEquals(0, reader.fetch(Sampling.SUMMARY).getJSONArray("connections").length()) }
        assertEquals(1, reader.fetch(Sampling.CONNECTIONS).getJSONArray("connections").length())
        assertTrue(runCatching { reader.fetch(Sampling.PAUSED) }.isFailure)
        assertEquals(listOf("summary", "status", "status", "status", "status"), requests)
    }

    @Test fun statusLineBoundedAndCompleteAcrossChunkEdges() {
        val text = "界".repeat(4096)
        val bytes = (text + "\n").toByteArray()
        assertEquals(text, ByteArrayInputStream(bytes).controlLine(bytes.size - 1))
        for (malformed in listOf(byteArrayOf(10), "x".toByteArray(), "a\nb\n".toByteArray(),
            byteArrayOf(-1, 10), "abcde\n".toByteArray())) {
            assertTrue(runCatching { ByteArrayInputStream(malformed).controlLine(4) }.isFailure)
        }
    }

    @Test fun handoffIgnoresOldCallbacksAndHandlesSameNetworkWake() {
        val link = LinkSignature("wlan0", 1500, setOf("a", "b"), listOf("resolver"), true, "dns.example")
        val radio = Handoff(7, link)
        assertFalse(radio.available(7))
        assertFalse(radio.properties(7, link.copy(addresses = setOf("b", "a"))))
        assertTrue(radio.properties(7, link.copy(mtu = 1360)))
        assertTrue(radio.available(9))
        assertFalse(radio.lost(7))
        assertFalse(radio.properties(7, link))
        assertFalse(radio.properties(9, link))
        assertFalse(radio.validation(9, false))
        assertTrue(radio.validation(9, true))
        assertFalse(radio.validation(9, true))
        assertTrue(radio.lost(9))
        assertTrue(radio.available(9))
    }

    @Test fun daemonReattachmentRequiresConfirmedTransparentState() {
        val off = EngineState()
        val active = Reading(transparent = true)
        assertEquals(off, rootDiscovery(off, Reading()))
        val live = rootDiscovery(off, active)
        assertTrue(live.running && live.detached)
        assertTrue(needsRootAttach(live, false))
        assertFalse(needsRootAttach(live, true))
        assertFalse(needsRootAttach(live.copy(phase = Phase.STOPPING), false))
        assertFalse(needsRootAttach(live.copy(stats = Reading()), false))
        assertEquals("recover", rootDiscovery(live, null).problem)
        for (phase in listOf(Phase.STARTING, Phase.STOPPING, Phase.RUNNING)) {
            val old = EngineState(phase)
            assertEquals(old, rootDiscovery(old, active))
        }
    }

    @Test fun oldSessionCleanupCannotRemoveNewControlSocket() {
        val root = Files.createTempDirectory("lyris-ipc").toFile()
        try {
            val old = SessionFiles(root)
            val current = SessionFiles(root)
            assertNotEquals(old.dir, current.dir)
            val active = File(current.dir, "control.sock").apply { writeText("active") }
            File(old.dir, "control.sock").writeText("old")
            File(old.dir, "unowned").writeText("keep")
            old.removeAfterExit()
            assertEquals("active", active.readText())
            assertTrue(File(old.dir, "unowned").isFile)
        } finally { root.deleteRecursively() }
    }

    @Test fun indexesUpgradeWithoutRewritingOrFollowingSymlinks() {
        val dir = Files.createTempDirectory("lyris-rules").toFile()
        try {
            val bundle = File(dir, "data.apk")
            fun pack(version: String) {
                ZipOutputStream(bundle.outputStream()).use { zip ->
                    for (item in listOf("domains.idx", "networks.idx", "../untrusted")) {
                        zip.putNextEntry(ZipEntry("assets/rules/mainland/$item"))
                        zip.write(version.toByteArray())
                        zip.closeEntry()
                    }
                }
            }
            pack("one")
            OfflineRules.install(dir, bundle)
            val index = File(dir, "rules/mainland/domains.idx")
            assertEquals("one", index.readText())
            assertFalse(File(dir, "rules/untrusted").exists())
            assertTrue(index.setLastModified(1000))
            OfflineRules.install(dir, bundle)
            assertEquals(1000L, index.lastModified())
            pack("two")
            OfflineRules.install(dir, bundle)
            assertEquals("two", index.readText())
            assertTrue(index.delete())
            val other = File(dir, "other").apply { writeText("untouched") }
            Files.createSymbolicLink(index.toPath(), other.toPath())
            assertTrue(runCatching { OfflineRules.install(dir, bundle) }.isFailure)
            assertEquals("untouched", other.readText())
        } finally { dir.deleteRecursively() }
    }
}
