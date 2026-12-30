package org.lyris.client

import org.json.JSONObject
import java.io.ByteArrayOutputStream
import java.io.InputStream
import java.io.File
import java.nio.file.Files

internal enum class Sampling {
    PAUSED, SUMMARY, CONNECTIONS;

    fun delayMs(powerSaving: Boolean): Long? = when {
        this == PAUSED -> null
        powerSaving -> 2000L
        else -> 1000L
    }
}

internal enum class Page {
    NODES, ROUTING, STATUS, SETTINGS, CONNECTIONS;

    val tab get() = if (this == CONNECTIONS) STATUS else this
    val back get() = if (this == CONNECTIONS) STATUS else NODES
}

internal fun samplingFor(page: Page, sheet: String): Sampling = when {
    sheet == "diagnostics" -> Sampling.SUMMARY
    sheet.isNotEmpty() -> Sampling.PAUSED
    page == Page.CONNECTIONS -> Sampling.CONNECTIONS
    page == Page.STATUS -> Sampling.SUMMARY
    else -> Sampling.PAUSED
}

// A multi-window activity losing focus must not disable another active view.
internal class ScreenDemand(private val changed: () -> Unit) {
    private val observers = mutableMapOf<Any, Sampling>()
    @Volatile var current = Sampling.PAUSED
        private set

    @Synchronized fun update(token: Any, demand: Sampling) {
        if (demand == Sampling.PAUSED) observers.remove(token)
        else observers[token] = demand
        val next = observers.values.maxOrNull() ?: Sampling.PAUSED
        if (current != next) {
            current = next
            changed()
        }
    }
}

internal class StatusReader(private val query: suspend (String) -> JSONObject) {
    private var summarySupported = true

    suspend fun fetch(mode: Sampling): JSONObject {
        require(mode != Sampling.PAUSED)
        if (mode == Sampling.SUMMARY && summarySupported) {
            val result = query("summary")
            if (!result.has("error")) return result
            // 0.1 only accepts status. Negotiate once per child, never on a timeout.
            check(result.optString("error") == "rejected")
            summarySupported = false
        }
        val result = query("status")
        check(!result.has("error"))
        if (mode != Sampling.CONNECTIONS) result.put("connections", org.json.JSONArray())
        return result
    }
}

// One response per UID-authenticated Unix connection. The core always ends a
// complete line with LF. Never expose a truncated or oversized status frame.
internal fun InputStream.controlLine(limit: Int = MAX_CONFIG): String {
    val data = ByteArrayOutputStream(512)
    val chunk = ByteArray(4096)
    while (true) {
        val count = read(chunk)
        require(count > 0)
        val end = chunk[count - 1] == 10.toByte()
        val size = if (end) count - 1 else count
        require(size <= limit - data.size())
        data.write(chunk, 0, size)
        if (end) {
            require(data.size() > 0)
            val result = data.toByteArray().decodeToString(throwOnInvalidSequence = true)
            require('\n' !in result)
            return result
        }
    }
}

// A delayed stop or a stale socket from a previous crash must never address a
// new session. Each instance owns exactly these two files under app-private data.
internal class SessionFiles(base: File) {
    val dir = Files.createTempDirectory(base.toPath(), "run-").toFile()
    fun removeAfterExit() {
        File(dir, "control.sock").delete()
        File(dir, "guard.sock").delete()
        File(dir, "tun.sock").delete()
        dir.delete()
    }
}

internal data class LinkSignature(
    val iface: String?, val mtu: Int, val addresses: Set<String>, val resolvers: List<String>,
    val privateDns: Boolean, val privateServer: String?,
)

// Android may send delayed callbacks for the previous network after a handoff.
// A DNS order change is meaningful. Reordering the same interface addresses is not.
internal class Handoff(private var handle: Long?, private var link: LinkSignature? = null) {
    private var usable: Boolean? = null

    fun available(next: Long): Boolean {
        if (handle == next) return false
        handle = next
        link = null
        usable = null
        return true
    }

    fun lost(id: Long): Boolean {
        if (handle != id) return false
        handle = null
        link = null
        usable = null
        return true
    }

    fun properties(id: Long, update: LinkSignature): Boolean {
        if (handle != id) return false
        val old = link
        link = update
        return old != null && old != update
    }

    fun validation(id: Long, online: Boolean): Boolean {
        if (handle != id) return false
        val old = usable
        usable = online
        return old == false && online
    }
}
