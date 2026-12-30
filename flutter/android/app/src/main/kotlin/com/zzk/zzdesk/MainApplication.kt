package com.zzk.zzdesk

import android.app.Application
import android.content.Context
import android.net.ConnectivityManager
import android.net.LinkProperties
import android.os.Build
import android.os.ParcelFileDescriptor
import java.net.Inet4Address
import java.net.Inet6Address
import java.security.MessageDigest
import android.util.Log
import ffi.FFI

class MainApplication : Application() {
    internal val documentStorage by lazy { DocumentStorage(this) }

    @androidx.annotation.Keep
    fun rustDocumentStorage(request: String): String = documentStorage.request(request)

    // Experimental QUIC candidate sockets only. Never bind the process or
    // change the existing TCP/WebRTC/relay network. fromFd duplicates the fd.
    @androidx.annotation.Keep
    fun rustQuicNetwork(request: String): String {
        if (Build.VERSION.SDK_INT < Build.VERSION_CODES.M || request.length > 512) return ""
        return try {
            val cm = getSystemService(Context.CONNECTIVITY_SERVICE) as? ConnectivityManager
                ?: return ""
            val network = cm.activeNetwork ?: return ""
            val handle = network.networkHandle
            if (handle == 0L) return ""
            val parts = request.split('|', limit = 3)
            when (parts[0]) {
                "snapshot" -> {
                    if (parts.size != 1) return ""
                    val lp = cm.getLinkProperties(network) ?: return ""
                    val hash = quicEpochHash(lp)
                    if (cm.activeNetwork != network) "" else "$handle|$hash"
                }
                "bind" -> {
                    if (parts.size != 3 || parts[1].toLongOrNull() != handle) return ""
                    val fd = parts[2].toIntOrNull()?.takeIf { it >= 0 } ?: return ""
                    ParcelFileDescriptor.fromFd(fd).use { duplicate ->
                        network.bindSocket(duplicate.fileDescriptor)
                    }
                    if (cm.activeNetwork == network) "Y" else ""
                }
                "resolve" -> {
                    if (parts.size != 3 || parts[1].toLongOrNull() != handle) return ""
                    val host = parts[2].takeIf { it.isNotBlank() && it.length <= 253 } ?: return ""
                    val addresses = network.getAllByName(host)
                        .filterIsInstance<Inet4Address>()
                        .mapNotNull { it.hostAddress }.distinct().take(4)
                    if (cm.activeNetwork == network) addresses.joinToString(",") else ""
                }
                "scope-links", "scope-bind", "scope-resolve4", "scope-resolve6" -> {
                    if (parts.size < 2) return ""
                    val expected = parts[1]
                    val lp = cm.getLinkProperties(network) ?: return ""
                    if (expected != "$handle,${quicEpochHash(lp)}" || cm.activeNetwork != network)
                        return ""
                    val result = when (parts[0]) {
                        "scope-links" -> {
                            if (parts.size != 2) return ""
                            "L|" + lp.linkAddresses.filter {
                                val ip = it.address
                                !ip.isAnyLocalAddress && !ip.isLoopbackAddress &&
                                !ip.isLinkLocalAddress && !ip.isMulticastAddress
                            }.mapNotNull {
                                it.address.hostAddress?.substringBefore('%')?.let { ip ->
                                    "$ip/${it.prefixLength}"
                                }
                            }.distinct().joinToString(",")
                        }
                        "scope-bind" -> {
                            if (parts.size != 3) return ""
                            val fd = parts[2].toIntOrNull()?.takeIf { it >= 0 } ?: return ""
                            // Bind this live duplicated socket only, before the ICE agent sends.
                            ParcelFileDescriptor.fromFd(fd).use { duplicate ->
                                network.bindSocket(duplicate.fileDescriptor)
                            }
                            "Y"
                        }
                        else -> {
                            if (parts.size != 3) return ""
                            val host = parts[2].takeIf {
                                it.isNotBlank() && it.length <= 253 &&
                                !it.contains('|') && !it.any(Char::isWhitespace)
                            } ?: return ""
                            val ipv4 = parts[0] == "scope-resolve4"
                            network.getAllByName(host)
                                .filter { if (ipv4) it is Inet4Address else it is Inet6Address }
                                .mapNotNull { it.hostAddress?.substringBefore('%') }
                                .distinct().take(4).joinToString(",")
                        }
                    }
                    val after = cm.getLinkProperties(network) ?: return ""
                    if (cm.activeNetwork == network &&
                        expected == "$handle,${quicEpochHash(after)}") result else ""
                }
                else -> ""
            }
        } catch (_: Exception) {
            // API/permission/network races are normal during a change. Fail
            // the experimental candidate rather than affect other connections.
            ""
        }
    }

    // Same fingerprint as the legacy snapshot operation. Only local equality
    // is used. Link data and network identity are never logged or persisted here.
    private fun quicEpochHash(lp: LinkProperties): String {
        val link = buildString {
            append(lp.interfaceName.orEmpty()).append('|')
            lp.linkAddresses.map { it.toString() }.sorted().forEach { append(it).append('|') }
            lp.routes.map { it.toString() }.sorted().forEach { append(it).append('|') }
            lp.dnsServers.mapNotNull { it.hostAddress }.sorted().forEach { append(it).append('|') }
        }
        return MessageDigest.getInstance("SHA-256")
            .digest(link.toByteArray(Charsets.UTF_8))
            .joinToString("") { "%02x".format(it.toInt() and 0xff) }
    }

    companion object {
        private const val TAG = "MainApplication"
    }

    override fun onCreate() {
        super.onCreate()
        Log.d(TAG, "App start")
        FFI.onAppStart(applicationContext)
    }
}
