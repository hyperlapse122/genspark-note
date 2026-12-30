package dev.h82.note.testing

import dev.h82.note.NoteException
import dev.h82.note.ScanResult
import dev.h82.note.Transport
import dev.h82.note.bridge.Bridge
import dev.h82.note.bridge.BridgeException

/** Public credentials for the software test recorder. */
object TestKeys {
    const val APP_KEY = "0123456789abcdef"
    const val AUTH_KEY_HEX = "000102030405060708090a0b0c0d0e0f"
}

/** Test-only transport for a host recorder. Close it after closing the consuming session. */
class BridgeTransport(url: String, token: String) : Transport, AutoCloseable {
    private val bridge = transportCall { Bridge(url, token) }

    override fun scan(timeoutMs: UInt): List<ScanResult> = transportCall {
        bridge.scan(timeoutMs).map { ScanResult(it.handle, it.name, it.manufacturer, it.rssi) }
    }

    override fun connect(handle: String): UInt = transportCall { bridge.connect(handle) }
    override fun write(data: ByteArray) = transportCall { bridge.write(data) }
    override fun receive(timeoutMs: UInt): ByteArray? = transportCall { bridge.receive(timeoutMs) }
    override fun battery(): UByte? = bridge.battery()
    override fun info(): String? = bridge.info()
    override fun disconnect() = bridge.disconnect()
    override fun joinWifi(ssid: String, password: String) = transportCall { bridge.joinWifi(ssid, password) }
    override fun leaveWifi() = transportCall { bridge.leaveWifi() }
    override fun close() {
        try {
            bridge.disconnect()
        } finally {
            bridge.close()
        }
    }

    fun control(json: String): String = transportCall { bridge.control(json) }
    fun status(): String = transportCall { bridge.status() }
    fun events(since: ULong): String = transportCall { bridge.events(since) }

    companion object {
        private inline fun <T> transportCall(action: () -> T): T = try {
            action()
        } catch (error: BridgeException) {
            // Bridge errors must cross the FFI callback as NoteException instances.
            throw when (error) {
                is BridgeException.Connection -> NoteException.Disconnected()
            }
        }
    }
}
