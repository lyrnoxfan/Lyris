package org.lyris.client

import android.net.LocalSocket
import android.net.LocalSocketAddress
import android.net.VpnService
import android.os.ParcelFileDescriptor
import android.os.Process
import java.io.File
import kotlinx.coroutines.delay
import kotlinx.coroutines.withTimeout

// The OS retains ownership of the VPN grant. Only the same app UID may receive
// the temporary descriptor. The Rust child never needs a root or JNI helper.
suspend fun VpnService.attachTunnel(directory: File): ParcelFileDescriptor {
    check(VpnService.prepare(this) == null) { "VPN consent required" }
    val path = File(directory, "tun.sock")
    withTimeout(10_000) { while (!path.exists()) delay(50) }
    return LocalSocket().use { control ->
        control.connect(LocalSocketAddress(path.absolutePath, LocalSocketAddress.Namespace.FILESYSTEM))
        check(control.peerCredentials.uid == Process.myUid())
        control.soTimeout = 5000
        val builder = Builder().setSession(VPN_SESSION).setMtu(16384)
            .addAddress("10.77.0.2", 32).addAddress("fd77:1975::2", 128)
            .addDnsServer("10.77.0.1").addDnsServer("fd77:1975::1")
            .addRoute("0.0.0.0", 0).addRoute("::", 0)
            .setBlocking(false)
            // The controller and native core share a UID. Exclude their sockets
            // from both default routes, including DNS bootstrap traffic.
            .addDisallowedApplication(packageName)
        val tunnel = checkNotNull(builder.establish())
        try {
            control.setFileDescriptorsForSend(arrayOf(tunnel.fileDescriptor))
            control.outputStream.write(1)
            check(control.inputStream.read() == 1)
            tunnel
        } catch (error: Throwable) {
            tunnel.close()
            throw error
        }
    }
}
