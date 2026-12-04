// Copyright 2026 Tutitoos
// SPDX-License-Identifier: Apache-2.0
package one.atenea.spike

import android.content.Context
import android.net.ConnectivityManager
import android.net.NetworkCapabilities
import java.net.InetAddress

/** Las redes locales del teléfono (Wi-Fi, datos), sin la VPN: el núcleo cede ante ellas (`Session.setLocalPrefixes`). */
object LocalNetworks {
    fun prefixes(context: Context): List<String> {
        val manager = context.getSystemService(ConnectivityManager::class.java)
        return manager.allNetworks
            .filter { manager.getNetworkCapabilities(it)?.hasTransport(NetworkCapabilities.TRANSPORT_VPN) == false }
            .flatMap { manager.getLinkProperties(it)?.linkAddresses.orEmpty() }
            .filter { !it.address.isLoopbackAddress && !it.address.isLinkLocalAddress }
            .map { network(it.address, it.prefixLength) }
            .distinct()
    }

    /** `192.168.1.37` con longitud 24 es la red `192.168.1.0/24`. */
    private fun network(address: InetAddress, length: Int): String {
        val bytes = address.address.copyOf()
        for (i in bytes.indices) {
            val keep = (length - i * 8).coerceIn(0, 8)
            bytes[i] = (bytes[i].toInt() and (0xff shl (8 - keep))).toByte()
        }
        // `getHostAddress` de IPv6 puede traer un ámbito (`%wlan0`): el núcleo solo entiende la dirección.
        val text = InetAddress.getByAddress(bytes).hostAddress.orEmpty().substringBefore('%')
        return "$text/$length"
    }
}
