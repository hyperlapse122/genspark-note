package expo.modules.devicenote

import android.content.Context
import android.net.ConnectivityManager
import android.net.Network
import android.net.NetworkCapabilities
import android.net.NetworkRequest
import android.net.wifi.WifiNetworkSpecifier
import android.os.Handler
import android.os.Looper
import expo.modules.kotlin.Promise
import java.net.InetSocketAddress
import java.net.Socket
import java.util.concurrent.Executors
import kotlin.concurrent.thread

/** Keeps only the Note's socket on its local network. The process keeps its default network. */
internal class NoteWifi(context: Context, private val emit: (Map<String, Any>) -> Unit) {
  private val manager = context.getSystemService(ConnectivityManager::class.java)
  private val main = Handler(Looper.getMainLooper())
  private val output = Executors.newSingleThreadExecutor { task ->
    Thread(task, "Note Wi-Fi send").apply { isDaemon = true }
  }
  private var active: Transfer? = null

  private class Transfer(val id: String, var join: Promise?) {
    var callback: ConnectivityManager.NetworkCallback? = null
    var network: Network? = null
    var open: Promise? = null
    var socket: Socket? = null
  }

  fun join(id: String, ssid: String, password: String, promise: Promise) {
    check(active == null) { "A Note Wi-Fi transfer is already active." }
    val request = NetworkRequest.Builder()
      .addTransportType(NetworkCapabilities.TRANSPORT_WIFI)
      .removeCapability(NetworkCapabilities.NET_CAPABILITY_INTERNET)
      .setNetworkSpecifier(WifiNetworkSpecifier.Builder().setSsid(ssid).setWpa2Passphrase(password).build())
      .build()
    val transfer = Transfer(id, promise)
    val callback = object : ConnectivityManager.NetworkCallback() {
      override fun onAvailable(network: Network) {
        if (active !== transfer) return
        transfer.network = network
        transfer.join?.resolve(null)
        transfer.join = null
      }

      override fun onUnavailable() = close(transfer)
      override fun onLost(network: Network) = close(transfer)
    }
    transfer.callback = callback
    active = transfer
    try {
      manager.requestNetwork(request, callback, main, 28_000)
    } catch (_: RuntimeException) {
      close(transfer)
    }
  }

  fun open(id: String, host: String, port: Int, promise: Promise) {
    val transfer = checkNotNull(active?.takeIf { it.id == id && it.socket == null })
    val network = checkNotNull(transfer.network)
    val socket = network.socketFactory.createSocket()
    transfer.socket = socket
    transfer.open = promise
    thread(name = "Note Wi-Fi receive", isDaemon = true) {
      try {
        socket.connect(InetSocketAddress(host, port), 4_000)
        main.post {
          if (active === transfer) {
            transfer.open?.resolve(null)
            transfer.open = null
          }
        }
        val buffer = ByteArray(16_384)
        val input = socket.getInputStream()
        while (true) {
          val count = input.read(buffer)
          if (count < 0) break
          val data = List(count) { buffer[it].toInt() and 0xff }
          main.post { if (active === transfer) emit(mapOf("id" to id, "bytes" to data)) }
        }
      } catch (_: Exception) {
      } finally {
        main.post {
          if (active === transfer) {
            if (transfer.open != null) {
              transfer.socket = null
              transfer.open?.reject("NOTE_WIFI", "Could not connect to the Note over Wi-Fi.", null)
              transfer.open = null
              runCatching { socket.close() }
            } else close(transfer)
          }
        }
      }
    }
  }

  fun write(id: String, data: List<Int>, promise: Promise) {
    val socket = checkNotNull(active?.takeIf { it.id == id }?.socket)
    output.execute {
      try {
        socket.getOutputStream().write(ByteArray(data.size) { data[it].toByte() })
        promise.resolve(null)
      } catch (_: Exception) {
        promise.reject("NOTE_WIFI", "Could not write to the Note.", null)
      }
    }
  }

  fun cancelSocketTransfer() {
    val transfer = active ?: return
    val socket = transfer.socket ?: return // The system's AP confirmation can pause the activity.
    if (transfer.open == null) {
      output.execute {
        runCatching {
          val stream = socket.getOutputStream()
          stream.write(NoteProtocol.frame("filecmd", 0))
          stream.write(NoteProtocol.frame("wifi", 0))
        }
      }
      main.postDelayed({ close(transfer) }, 200)
    } else close(transfer)
  }

  fun destroy() {
    main.post {
      close()
      output.shutdown()
    }
  }

  fun close(id: String? = null) {
    active?.takeIf { id == null || it.id == id }?.let(::close)
  }

  private fun close(transfer: Transfer) {
    if (active !== transfer) return
    active = null
    transfer.join?.reject("NOTE_WIFI", "Could not join the Note's Wi-Fi.", null)
    transfer.open?.reject("NOTE_WIFI", "Could not connect to the Note over Wi-Fi.", null)
    runCatching { transfer.socket?.close() }
    transfer.callback?.let { runCatching { manager.unregisterNetworkCallback(it) } }
    emit(mapOf("id" to transfer.id))
  }
}
