package dev.h82.note.android

import android.annotation.SuppressLint
import android.content.Context
import android.net.ConnectivityManager
import android.net.Network
import android.net.NetworkCapabilities
import android.net.NetworkRequest
import android.net.wifi.WifiNetworkSpecifier
import dev.h82.note.NoteException
import java.util.concurrent.CompletableFuture
import java.util.concurrent.ExecutionException
import java.util.concurrent.TimeUnit
import java.util.concurrent.TimeoutException

@SuppressLint("MissingPermission")
internal class NoteWifi(private val context: Context) {
    private val manager = context.getSystemService(ConnectivityManager::class.java)
    private var active: Join? = null
    private var restoreFailed = false

    private inner class Join(val previous: Network?) : ConnectivityManager.NetworkCallback() {
        val ready = CompletableFuture<Unit>()
        var bound: Network? = null

        override fun onAvailable(network: Network) {
            synchronized(routeLock) {
                if (active !== this || bound != null) return
                if (runCatching { manager.bindProcessToNetwork(network) }.getOrDefault(false)) {
                    bound = network
                    ready.complete(Unit)
                } else {
                    releaseRouteLocked(this)
                }
            }
        }

        override fun onUnavailable() = synchronized(routeLock) { releaseRouteLocked(this) }
        override fun onLost(network: Network) {
            synchronized(routeLock) {
                if (bound == network) releaseRouteLocked(this)
            }
        }
    }

    fun join(ssid: String, password: String) {
        if (!AndroidTransport.hasPermissions(context, AndroidTransport.wifiPermissions)) {
            throw NoteException.Permission()
        }
        val request = try {
            val specifier = WifiNetworkSpecifier.Builder().setSsid(ssid)
            if (password.isNotEmpty()) specifier.setWpa2Passphrase(password)
            NetworkRequest.Builder()
                .addTransportType(NetworkCapabilities.TRANSPORT_WIFI)
                .removeCapability(NetworkCapabilities.NET_CAPABILITY_INTERNET)
                .setNetworkSpecifier(specifier.build())
                .build()
        } catch (_: IllegalArgumentException) {
            throw NoteException.InvalidInput()
        }
        val join = synchronized(routeLock) {
            if (holder != null) throw NoteException.Busy()
            val next = Join(manager.boundNetworkForProcess)
            active = next
            holder = this
            try {
                manager.requestNetwork(request, next, 30_000)
            } catch (_: SecurityException) {
                releaseRouteLocked(next)
                throw NoteException.Permission()
            } catch (_: RuntimeException) {
                releaseRouteLocked(next)
                throw networkError()
            }
            next
        }
        try {
            join.ready.get(31, TimeUnit.SECONDS)
            synchronized(routeLock) {
                if (active !== join) throw networkError()
            }
        } catch (_: ExecutionException) {
            throw networkError()
        } catch (_: TimeoutException) {
            synchronized(routeLock) { releaseRouteLocked(join) }
            throw networkError()
        } catch (_: InterruptedException) {
            synchronized(routeLock) { releaseRouteLocked(join) }
            Thread.currentThread().interrupt()
            throw NoteException.Cancelled()
        }
    }

    fun cancelPendingJoin() {
        synchronized(routeLock) {
            active?.takeIf { it.bound == null }?.let(::releaseRouteLocked)
        }
    }

    fun leave() {
        synchronized(routeLock) {
            active?.let(::releaseRouteLocked)
            if (restoreFailed) {
                restoreFailed = false
                throw NoteException.Network()
            }
        }
    }

    private fun releaseRouteLocked(join: Join) {
        if (active !== join) return
        active = null
        val target = join.bound
        val current = manager.boundNetworkForProcess
        if (target != null && (current == target || current == null)) {
            if (!runCatching { manager.bindProcessToNetwork(join.previous) }.getOrDefault(false)) {
                restoreFailed = true
                runCatching { manager.bindProcessToNetwork(null) }
            }
        }
        runCatching { manager.unregisterNetworkCallback(join) }
        holder = null
        join.ready.completeExceptionally(networkError())
    }

    companion object {
        private val routeLock = Any()
        private var holder: NoteWifi? = null
        private fun networkError() = NoteException.Network()
    }
}
