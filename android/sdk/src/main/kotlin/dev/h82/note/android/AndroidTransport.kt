package dev.h82.note.android

import android.Manifest
import android.annotation.SuppressLint
import android.bluetooth.BluetoothAdapter
import android.bluetooth.BluetoothDevice
import android.bluetooth.BluetoothManager
import android.bluetooth.le.ScanCallback
import android.bluetooth.le.ScanFilter
import android.bluetooth.le.ScanResult as AndroidScanResult
import android.bluetooth.le.ScanSettings
import android.content.Context
import android.content.pm.PackageManager
import android.os.Build
import dev.h82.note.NoteException
import dev.h82.note.ScanResult
import dev.h82.note.Transport
import dev.h82.note.parseDevice
import java.util.concurrent.ConcurrentHashMap
import java.util.concurrent.CountDownLatch
import java.util.concurrent.TimeUnit
import java.util.concurrent.atomic.AtomicBoolean
import java.util.concurrent.atomic.AtomicReference

/** Android BLE and temporary Wi-Fi routing for one Note session. Call SDK operations on a worker. */
@SuppressLint("MissingPermission")
class AndroidTransport(context: Context) : Transport {
    private val app = context.applicationContext
    private val bluetooth = app.getSystemService(BluetoothManager::class.java)
    private val wifi = NoteWifi(app)
    private val scanning = AtomicBoolean()
    private val active = AtomicReference<NoteGatt?>()

    override fun scan(timeoutMs: UInt): List<ScanResult> = bluetoothAccess {
        val scanner = adapter().bluetoothLeScanner
            ?: throw NoteException.Disconnected()
        if (!scanning.compareAndSet(false, true)) throw NoteException.Busy()
        val found = ConcurrentHashMap<String, ScanResult>()
        val failure = AtomicReference<NoteException?>()
        val done = CountDownLatch(1)
        val callback = object : ScanCallback() {
            override fun onScanResult(callbackType: Int, result: AndroidScanResult) {
                val record = result.scanRecord ?: return
                val name = record.deviceName ?: return
                val handle = result.device.address
                val manufacturer = record.manufacturerSpecificData
                for (index in 0 until manufacturer.size()) {
                    val company = manufacturer.keyAt(index)
                    val bytes = byteArrayOf(company.toByte(), (company shr 8).toByte()) +
                        manufacturer.valueAt(index)
                    val candidate = ScanResult(handle, name, bytes, result.rssi)
                    try {
                        parseDevice(candidate)
                    } catch (_: NoteException.Incompatible) {
                        continue
                    }
                    found[handle] = candidate
                    return
                }
            }

            override fun onScanFailed(errorCode: Int) {
                failure.set(NoteException.Io())
                done.countDown()
            }
        }
        try {
            val filter = ScanFilter.Builder().setDeviceName("SecondBrain Note").build()
            val settings = ScanSettings.Builder().setScanMode(ScanSettings.SCAN_MODE_LOW_LATENCY).build()
            scanner.startScan(listOf(filter), settings, callback)
            done.await(timeoutMs.toLong(), TimeUnit.MILLISECONDS)
            failure.get()?.let { throw it }
            found.values.sortedByDescending { it.rssi }
        } finally {
            runCatching { scanner.stopScan(callback) }
            scanning.set(false)
        }
    }

    override fun connect(handle: String): UInt = bluetoothAccess {
        if (!BluetoothAdapter.checkBluetoothAddress(handle)) {
            throw NoteException.InvalidInput()
        }
        val device = adapter().getRemoteDevice(handle)
        val link = NoteGatt(app)
        active.getAndSet(link)?.close()
        try {
            link.open(device)
        } catch (problem: Exception) {
            active.compareAndSet(link, null)
            link.close()
            throw problem
        }
    }

    override fun write(data: ByteArray) = bluetoothAccess { link().send(data) }
    override fun receive(timeoutMs: UInt): ByteArray? = link().receive(timeoutMs)
    override fun battery(): UByte? = active.get()?.battery
    override fun info(): String? = active.get()?.info
    override fun disconnect() { active.getAndSet(null)?.close() }
    override fun joinWifi(ssid: String, password: String) = wifi.join(ssid, password)
    override fun leaveWifi() = wifi.leave()

    /** Release a pending Android network request after cancelling a Session operation. */
    fun cancelPendingWifiJoin() = wifi.cancelPendingJoin()

    private fun link() = active.get() ?: throw NoteException.Disconnected()

    private fun adapter(): BluetoothAdapter = bluetooth?.adapter?.takeIf { it.isEnabled }
        ?: throw NoteException.Disconnected()

    private inline fun <T> bluetoothAccess(action: () -> T): T = try {
        if (!hasPermissions(app, bluetoothPermissions)) throw NoteException.Permission()
        action()
    } catch (_: SecurityException) {
        throw NoteException.Permission()
    } catch (_: InterruptedException) {
        Thread.currentThread().interrupt()
        throw NoteException.Cancelled()
    }

    companion object {
        val bluetoothPermissions: Array<String>
            get() = if (Build.VERSION.SDK_INT >= 31) {
                arrayOf(Manifest.permission.BLUETOOTH_SCAN, Manifest.permission.BLUETOOTH_CONNECT)
            } else {
                arrayOf(Manifest.permission.ACCESS_COARSE_LOCATION, Manifest.permission.ACCESS_FINE_LOCATION)
            }

        val wifiPermissions: Array<String>
            get() = if (Build.VERSION.SDK_INT >= 33) {
                arrayOf(Manifest.permission.NEARBY_WIFI_DEVICES)
            } else {
                arrayOf(Manifest.permission.ACCESS_COARSE_LOCATION, Manifest.permission.ACCESS_FINE_LOCATION)
            }

        fun hasPermissions(context: Context, permissions: Array<String>): Boolean =
            permissions.all { context.checkSelfPermission(it) == PackageManager.PERMISSION_GRANTED }
    }
}
