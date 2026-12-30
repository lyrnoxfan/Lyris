package org.lyris.client

import android.content.Context
import android.net.ConnectivityManager
import android.os.SystemClock
import kotlinx.coroutines.*
import android.os.FileObserver
import kotlinx.coroutines.sync.Mutex
import kotlinx.coroutines.sync.withLock

internal class RecoveryNeeded : Exception()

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
            sample(reader, Sampling.SUMMARY)?.let { return@withLock it }
        }
        var submitted = false
        var ready = false
        try {
            withContext(NonCancellable) {
                native.daemon(profile)
                submitted = true
            }
            val result = withTimeoutOrNull(45_000) {
                var stats: Reading? = null
                var pause = 120L
                while (stats == null) {
                    if (native.control.exists()) stats = sample(reader, Sampling.SUMMARY)
                    if (stats == null) {
                        delay(pause)
                        pause = (pause * 3 / 2).coerceAtMost(600L)
                    }
                }
                stats
            } ?: error("handover")
            currentCoroutineContext().ensureActive()
            ready = true
            result
        } finally {
            if (!ready && submitted) {
                withContext(NonCancellable) {
                    // The launcher may have exited before its child opened the socket.
                    val ok = withTimeoutOrNull(15_000) {
                        while (!native.control.exists()) delay(150)
                        stopNative(native)
                    }
                    if (ok != true) throw RecoveryNeeded()
                }
            }
        }
    }

    private suspend fun stopNative(native: Native): Boolean {
        return try {
            if (!native.control("stop").optBoolean("ok")) return false
            withTimeoutOrNull(15_000L) {
                while (native.control.exists() || native.guard.exists()) delay(150)
                true
            } == true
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
        val next = rootDiscovery(before, stats)
        if (next != before) Engine.state.compareAndSet(before, next)
    }

    suspend fun observe(ctx: Context, mode: Sampling, power: Boolean) = withContext(Dispatchers.IO) {
        if (!Engine.state.value.detached) {
            discover(ctx)
            return@withContext
        }
        val native = Native(ctx)
        val reader = StatusReader(native::control)
        val networks = SessionNetworks(ctx.getSystemService(ConnectivityManager::class.java), this, true,
            reset = { check(native.control("network").optBoolean("ok")) },
            alert = {
                if (Engine.state.value.detached) {
                    Engine.log("vpn", true)
                    Engine.action(ctx, "stop")
                }
            })
        val removed = CompletableDeferred<Unit>()
        val watcher = if (mode == Sampling.PAUSED) object : FileObserver(native.control.parentFile!!, FileObserver.DELETE or FileObserver.MOVED_FROM) {
            override fun onEvent(event: Int, path: String?) {
                if (path == native.control.name) removed.complete(Unit)
            }
        } else null
        try {
            networks.register()
            watcher?.startWatching()
            val interval = mode.delayMs(power)
            var missed = 0
            while (isActive && Engine.state.value.detached) {
                val current = Engine.state.value
                // On a non-statistics screen, revalidate once on resume, then wait
                // for a socket removal event rather than running a polling loop.
                val value = sample(reader, if (interval == null) Sampling.SUMMARY else mode, current.stats)
                if (value != null) {
                    missed = 0
                    if (interval == null) {
                        if (removed.isCompleted) return@withContext
                        removed.await()
                        continue
                    }
                    if (Engine.sampling.current == mode) {
                        Engine.state.compareAndSet(current, current.copy(stats = value))
                    }
                } else if (++missed >= 3) {
                    Engine.state.compareAndSet(current, EngineState(Phase.ERROR, problem = "recover"))
                    Engine.log("recover", true)
                    break
                }
                delay(interval ?: 400L)
            }
        } catch (e: CancellationException) {
            throw e
        } catch (_: Exception) {
            Engine.log("network", true)
        } finally {
            watcher?.stopWatching()
            networks.close()
        }
    }
}

internal fun rootDiscovery(before: EngineState, reading: Reading?): EngineState = when {
    before.busy || before.problem == "recover" || before.running && !before.detached -> before
    reading?.transparent == true -> EngineState(Phase.RUNNING, reading, detached = true)
    before.detached -> EngineState(Phase.ERROR, problem = "recover")
    else -> before
}
