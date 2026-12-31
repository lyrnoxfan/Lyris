package org.lyris.client

import android.net.ConnectivityManager
import android.net.LinkProperties
import android.net.Network
import android.net.NetworkCapabilities
import android.net.NetworkRequest
import android.os.Build
import kotlinx.coroutines.CancellationException
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Job
import kotlinx.coroutines.delay
import kotlinx.coroutines.launch

internal fun vpnConflictRequest(): NetworkRequest {
    val request = NetworkRequest.Builder()
    if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.R) {
        request.clearCapabilities()
    } else {
        // Android 10 has no public clearCapabilities(). Remove all three
        // defaults so restricted and untrusted VPNs also trigger the guard.
        request.removeCapability(NetworkCapabilities.NET_CAPABILITY_NOT_VPN)
            .removeCapability(NetworkCapabilities.NET_CAPABILITY_TRUSTED)
            .removeCapability(NetworkCapabilities.NET_CAPABILITY_NOT_RESTRICTED)
    }
    return request.addTransportType(NetworkCapabilities.TRANSPORT_VPN).build()
}

internal fun LinkProperties.signature() = LinkSignature(
    interfaceName, mtu, linkAddresses.map { it.toString() }.toSet(),
    dnsServers.mapNotNull { it.hostAddress }, isPrivateDnsActive, privateDnsServerName,
)

// The callbacks and pending reset belong to one core only. Never dispatch a
// background startForegroundService() call to stop interception on a VPN conflict.
internal class SessionNetworks(
    private val cm: ConnectivityManager,
    private val scope: CoroutineScope,
    private val transparent: Boolean,
    private val reset: suspend () -> Unit,
    private val alert: () -> Unit,
) {
    private val initial = cm.activeNetwork
    private val handoff = Handoff(initial?.networkHandle, initial?.let { cm.getLinkProperties(it)?.signature() })
    @Volatile var conflict = false
        private set
    @Volatile private var closed = false
    private var primaryRegistered = false
    private var vpnRegistered = false
    private var change: Job? = null

    @Synchronized private fun changed(connected: Boolean = true) {
        if (closed) return
        change?.cancel()
        if (!connected) return
        change = scope.launch {
            delay(350)
            if (closed || conflict) return@launch
            try {
                reset()
                Engine.log("network")
            } catch (e: CancellationException) {
                throw e
            } catch (_: Exception) {
                Engine.log("network", true)
            }
        }
    }

    private fun vpnDetected() {
        if (!closed && transparent && !conflict) {
            conflict = true
            alert()
        }
    }

    // The platform serializes these callbacks on the connectivity thread.
    private val primary = object : ConnectivityManager.NetworkCallback() {
        override fun onAvailable(network: Network) {
            if (handoff.available(network.networkHandle)) changed()
        }

        override fun onLinkPropertiesChanged(network: Network, link: LinkProperties) {
            if (handoff.properties(network.networkHandle, link.signature())) changed()
        }

        override fun onCapabilitiesChanged(network: Network, caps: NetworkCapabilities) {
            if (caps.hasTransport(NetworkCapabilities.TRANSPORT_VPN)) vpnDetected()
            val online = caps.hasCapability(NetworkCapabilities.NET_CAPABILITY_VALIDATED) &&
                caps.hasCapability(NetworkCapabilities.NET_CAPABILITY_NOT_SUSPENDED)
            if (handoff.validation(network.networkHandle, online)) changed()
        }

        override fun onLost(network: Network) {
            if (handoff.lost(network.networkHandle)) changed(false)
        }
    }

    private val vpn = object : ConnectivityManager.NetworkCallback() {
        override fun onAvailable(network: Network) = vpnDetected()
    }

    fun register() {
        if (transparent) {
            cm.registerNetworkCallback(vpnConflictRequest(), vpn)
            vpnRegistered = true
        }
        cm.registerDefaultNetworkCallback(primary)
        primaryRegistered = true
    }

    fun close() {
        synchronized(this) {
            closed = true
            change?.cancel()
        }
        if (primaryRegistered) runCatching { cm.unregisterNetworkCallback(primary) }
        if (vpnRegistered) runCatching { cm.unregisterNetworkCallback(vpn) }
    }
}
