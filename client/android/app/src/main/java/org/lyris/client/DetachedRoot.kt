package org.lyris.client

import android.content.Context
import android.os.SystemClock
import kotlinx.coroutines.*
import kotlinx.coroutines.sync.Mutex
import kotlinx.coroutines.sync.withLock

internal class RecoveryNeeded : Exception()
internal class RootStartFailure(val code: String) : Exception()

internal fun rootFailure(stage: String): String = when (stage) {
    "guard_lock", "guard_core", "guard_socket", "guard_policy", "guard_rules",
    "guard_ip_rule", "guard_table", "guard_mark", "guard_tunnel", "guard_journal",
    "guard_bpf", "guard_bridge", "guard_link", "guard_check", "guard_ipv6", "recover" -> stage
    else -> "guard"
}

// No Java service, app heartbeat or held su stream is required after handover.
// Only a visible activity, explicit command, or listening tile contacts the UDS.
internal object DetachedRoot {
    private val lock = Mutex()

    private suspend fun sample(reader: StatusReader, demand: Sampling, old: Reading = Reading()): Reading? {
        return try {
            old.next(reader.fetch(demand), SystemClock.elapsedRealtime()).takeIf { it.transparent }
        } catch (e: CancellationException) {
            throw e
        } catch (_: Exception) {
            null
        }
    }

    suspend fun start(ctx: Context, profile: Profile): Reading = lock.withLock {
        require(profile.root && !profile.vpn)
        val native = Native(ctx)
        val reader = StatusReader(native::control)
        if (native.control.exists()) {
            sample(reader, Sampling.SUMMARY)?.let { existing ->
                if (existing.rootDriver == "bpf2socks") return@withLock existing
                // Never reuse a pre-upgrade TPROXY/Root TUN daemon. Stop it
                // through its own control socket before starting bpf2socks.
                if (!clearFailedSockets(native)) throw RecoveryNeeded()
            }
        }
        // The launcher acknowledges verified bpf2socks setup. Never hold an
        // uncancellable 45-second lease while su is prompting.
        var submitted = false
        var ready = false
        try {
            try {
                native.daemon(profile)
            } catch (e: CancellationException) {
                throw e
            }
            submitted = true
            val result = withTimeoutOrNull(2_000L) {
                var reading: Reading? = null
                while (reading == null) {
                    if (!native.control.exists()) throw RootStartFailure("guard_core")
                    reading = sample(reader, Sampling.SUMMARY)
                    if (reading == null) delay(40)
                }
                reading
            } ?: throw RootStartFailure("guard_core")
            currentCoroutineContext().ensureActive()
            ready = true
            result
        } finally {
            if (!ready && (submitted || native.control.exists() || native.guard.exists())) {
                withContext(NonCancellable) {
                    // Best-effort cleanup must not replace the original start error.
                    clearFailedSockets(native)
                }
            }
        }
    }

    private suspend fun clearFailedSockets(native: Native): Boolean = withContext(NonCancellable) {
        if (!native.control.exists() && !native.guard.exists()) return@withContext true
        withTimeoutOrNull(3_000L) {
            if (native.control.exists()) stopNative(native)
            while (native.control.exists() || native.guard.exists()) delay(50)
        }
        !native.control.exists() && !native.guard.exists()
    }

    private suspend fun stopNative(native: Native): Boolean {
        return try {
            if (!native.control("stop").optBoolean("ok")) return false
            withTimeoutOrNull(5_000L) {
                while (native.control.exists() || native.guard.exists()) delay(50)
                true
            } == true
        } catch (e: CancellationException) {
            throw e
        } catch (_: Exception) {
            false
        }
    }

    suspend fun replace(ctx: Context, next: Profile): Boolean = lock.withLock {
        if (!Engine.state.value.detached || !Engine.state.value.running) return@withLock false
        try {
            Native(ctx).replace(next)
        } catch (e: CancellationException) {
            throw e
        } catch (_: Exception) {
            false
        }
    }

    suspend fun stop(ctx: Context): Boolean = lock.withLock { stopNative(Native(ctx)) }

    // Probe only the fixed private daemon socket. Local and VPN children always
    // use separate random session directories and cannot be mistaken for root.
    suspend fun discover(ctx: Context) = withContext(Dispatchers.IO) {
        val native = Native(ctx)
        val before = Engine.state.value
        if (before.busy || before.problem == "recover" || (before.running && !before.detached)) return@withContext
        if (!native.control.exists() && !before.detached) return@withContext
        val stats = sample(StatusReader(native::control), Sampling.SUMMARY)
        if (stats?.transparent == true && stats.rootDriver != "bpf2socks") {
            stopNative(native)
            return@withContext
        }
        val next = rootDiscovery(before, stats)
        if (next != before) Engine.state.compareAndSet(before, next)
    }

    // Reopening the UI must never start a new proxy or install a second
    // network monitor. Only ProxyService observes a confirmed live core.
    suspend fun observe(ctx: Context) = withContext(Dispatchers.IO) {
        if (!Engine.state.value.detached) discover(ctx)
        if (needsRootAttach(Engine.state.value, Engine.rootServiceActive)) {
            Engine.action(ctx, "attach")
        }
    }

    suspend fun attach(ctx: Context): Reading = lock.withLock {
        sample(StatusReader(Native(ctx)::control), Sampling.SUMMARY) ?: throw RecoveryNeeded()
    }
}

internal fun needsRootAttach(state: EngineState, monitoring: Boolean) =
    state.detached && state.running && state.stats.transparent && !monitoring

internal fun rootDiscovery(before: EngineState, reading: Reading?): EngineState = when {
    before.busy || before.problem == "recover" || before.running && !before.detached -> before
    reading?.transparent == true -> EngineState(Phase.RUNNING, reading, detached = true)
    before.detached -> EngineState(Phase.ERROR, problem = "recover")
    else -> before
}
