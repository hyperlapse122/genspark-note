package dev.h82.note.android

import android.annotation.SuppressLint
import android.bluetooth.BluetoothDevice
import android.bluetooth.BluetoothGatt
import android.bluetooth.BluetoothGattCallback
import android.bluetooth.BluetoothGattCharacteristic
import android.bluetooth.BluetoothGattDescriptor
import android.bluetooth.BluetoothProfile
import android.bluetooth.BluetoothStatusCodes
import android.content.Context
import android.os.Build
import android.os.Handler
import android.os.Looper
import dev.h82.note.NoteException
import java.util.UUID
import java.util.concurrent.ArrayBlockingQueue
import java.util.concurrent.CompletableFuture
import java.util.concurrent.ExecutionException
import java.util.concurrent.TimeUnit
import java.util.concurrent.TimeoutException

@SuppressLint("MissingPermission")
@Suppress("DEPRECATION", "OVERRIDE_DEPRECATION")
internal class NoteGatt(private val context: Context) : BluetoothGattCallback() {
    private val handler = Handler(Looper.getMainLooper())
    private val lock = Any()
    private val ready = CompletableFuture<UInt>()
    private val incoming = ArrayBlockingQueue<ByteArray>(1024)
    private val closedPacket = ByteArray(0)
    private var gatt: BluetoothGatt? = null
    private var command: BluetoothGattCharacteristic? = null
    private var pendingWrite: CompletableFuture<Unit>? = null
    private var reading: BluetoothGattCharacteristic? = null
    private var maxWrite = 20
    private var closed = false
    private var discovering = false

    @Volatile var battery: UByte? = null
        private set
    @Volatile var info: String? = null
        private set

    fun open(device: BluetoothDevice): UInt {
        synchronized(lock) {
            if (closed) throw disconnected()
            gatt = device.connectGatt(
                context, false, this, BluetoothDevice.TRANSPORT_LE, BluetoothDevice.PHY_LE_1M_MASK, handler,
            ) ?: throw disconnected()
        }
        return ready.await(15)
    }

    fun send(data: ByteArray) {
        val sent = synchronized(lock) {
            val link = gatt ?: throw disconnected()
            val characteristic = command ?: throw disconnected()
            if (data.isEmpty() || data.size > maxWrite) {
                throw NoteException.Incompatible()
            }
            if (pendingWrite != null) throw NoteException.Busy()
            val completion = CompletableFuture<Unit>()
            pendingWrite = completion
            try {
                val started = if (Build.VERSION.SDK_INT >= 33) {
                    link.writeCharacteristic(characteristic, data, characteristic.writeType) ==
                        BluetoothStatusCodes.SUCCESS
                } else {
                    characteristic.value = data
                    link.writeCharacteristic(characteristic)
                }
                if (!started) throw disconnected()
            } catch (problem: Exception) {
                close()
                throw problem
            }
            completion
        }
        try {
            sent.await(5)
        } catch (problem: Exception) {
            close()
            throw problem
        }
    }

    fun receive(timeoutMs: UInt): ByteArray? {
        val next = try {
            incoming.poll(timeoutMs.toLong(), TimeUnit.MILLISECONDS)
        } catch (_: InterruptedException) {
            Thread.currentThread().interrupt()
            throw NoteException.Cancelled()
        }
        if (next === closedPacket) {
            incoming.offer(closedPacket)
            throw disconnected()
        }
        return next
    }

    fun close(reason: NoteException = disconnected()) {
        synchronized(lock) {
            if (closed) return
            closed = true
            ready.completeExceptionally(reason)
            pendingWrite?.completeExceptionally(reason)
            pendingWrite = null
            incoming.clear()
            incoming.offer(closedPacket)
            val link = gatt
            gatt = null
            runCatching { link?.disconnect() }
            runCatching { link?.close() }
        }
    }

    override fun onConnectionStateChange(link: BluetoothGatt, status: Int, state: Int) = handle(link) {
        if (status != BluetoothGatt.GATT_SUCCESS || state == BluetoothProfile.STATE_DISCONNECTED) {
            close()
        } else if (state == BluetoothProfile.STATE_CONNECTED && !link.requestMtu(512)) {
            discover(link)
        }
    }

    override fun onMtuChanged(link: BluetoothGatt, mtu: Int, status: Int) = handle(link) {
        if (command == null) {
            if (status == BluetoothGatt.GATT_SUCCESS) maxWrite = (mtu - 3).coerceIn(20, 512)
            discover(link)
        }
    }

    private fun discover(link: BluetoothGatt) {
        if (discovering) return
        discovering = true
        if (!link.discoverServices()) close(NoteException.NoReply())
    }

    override fun onServicesDiscovered(link: BluetoothGatt, status: Int) = handle(link) {
        if (status != BluetoothGatt.GATT_SUCCESS) {
            close(NoteException.NoReply())
            return@handle
        }
        val service = link.getService(SERVICE)
        val write = service?.getCharacteristic(COMMAND)
        val notify = service?.getCharacteristic(NOTIFY)
        val descriptor = notify?.getDescriptor(CCCD)
        if (maxWrite < 44 || write == null || descriptor == null ||
            write.properties and BluetoothGattCharacteristic.PROPERTY_WRITE_NO_RESPONSE == 0 ||
            notify.properties and BluetoothGattCharacteristic.PROPERTY_NOTIFY == 0) {
            close(NoteException.Incompatible())
            return@handle
        }
        command = write
        write.writeType = BluetoothGattCharacteristic.WRITE_TYPE_NO_RESPONSE
        val value = BluetoothGattDescriptor.ENABLE_NOTIFICATION_VALUE
        val subscribed = link.setCharacteristicNotification(notify, true) &&
            if (Build.VERSION.SDK_INT >= 33) {
                link.writeDescriptor(descriptor, value) == BluetoothStatusCodes.SUCCESS
            } else {
                descriptor.value = value
                link.writeDescriptor(descriptor)
            }
        if (!subscribed) close(NoteException.NoReply())
    }

    override fun onDescriptorWrite(link: BluetoothGatt, descriptor: BluetoothGattDescriptor, status: Int) =
        handle(link) {
            if (descriptor.uuid != CCCD || descriptor.characteristic.uuid != NOTIFY) return@handle
            if (status == BluetoothGatt.GATT_SUCCESS) {
                val battery = link.getService(BATTERY_SERVICE)?.getCharacteristic(BATTERY)
                if (!read(link, battery)) readInfo(link)
            } else {
                close(NoteException.NoReply())
            }
        }

    private fun read(link: BluetoothGatt, characteristic: BluetoothGattCharacteristic?): Boolean {
        if (characteristic == null || characteristic.properties and BluetoothGattCharacteristic.PROPERTY_READ == 0 ||
            !link.readCharacteristic(characteristic)) return false
        reading = characteristic
        return true
    }

    private fun readInfo(link: BluetoothGatt) {
        if (!read(link, link.getService(SERVICE)?.getCharacteristic(INFO))) ready.complete(maxWrite.toUInt())
    }

    override fun onCharacteristicRead(
        link: BluetoothGatt, characteristic: BluetoothGattCharacteristic, value: ByteArray, status: Int,
    ) = handle(link) {
        if (reading !== characteristic) return@handle
        reading = null
        when (characteristic.uuid) {
            BATTERY -> {
                if (status == BluetoothGatt.GATT_SUCCESS) {
                    battery = value.firstOrNull()?.toUByte()?.takeIf { it <= 100u }
                }
                readInfo(link)
            }
            INFO -> {
                if (status == BluetoothGatt.GATT_SUCCESS) info = value.toString(Charsets.UTF_8)
                ready.complete(maxWrite.toUInt())
            }
        }
    }

    override fun onCharacteristicRead(
        link: BluetoothGatt, characteristic: BluetoothGattCharacteristic, status: Int,
    ) {
        if (Build.VERSION.SDK_INT < 33) onCharacteristicRead(link, characteristic, characteristic.value ?: ByteArray(0), status)
    }

    override fun onCharacteristicWrite(
        link: BluetoothGatt, characteristic: BluetoothGattCharacteristic, status: Int,
    ) = handle(link) {
        if (characteristic.uuid != COMMAND) return@handle
        if (status == BluetoothGatt.GATT_SUCCESS) {
            val completion = pendingWrite
            pendingWrite = null
            completion?.complete(Unit)
        } else {
            close(disconnected())
        }
    }

    override fun onCharacteristicChanged(
        link: BluetoothGatt, characteristic: BluetoothGattCharacteristic, value: ByteArray,
    ) = handle(link) {
        if (characteristic.uuid == NOTIFY && !incoming.offer(value.copyOf())) {
            close(NoteException.Io())
        }
    }

    override fun onCharacteristicChanged(link: BluetoothGatt, characteristic: BluetoothGattCharacteristic) {
        if (Build.VERSION.SDK_INT < 33) {
            val value = characteristic.value ?: return
            onCharacteristicChanged(link, characteristic, value)
        }
    }

    private inline fun handle(link: BluetoothGatt, action: () -> Unit) {
        synchronized(lock) {
            if (link !== gatt || closed) return
            try {
                action()
            } catch (_: SecurityException) {
                close(NoteException.Permission())
            } catch (_: IllegalStateException) {
                close(disconnected())
            }
        }
    }

    private fun <T> CompletableFuture<T>.await(seconds: Long): T = try {
        get(seconds, TimeUnit.SECONDS)
    } catch (failure: ExecutionException) {
        throw failure.cause as? NoteException ?: disconnected()
    } catch (_: TimeoutException) {
        throw NoteException.NoReply()
    }

    companion object {
        private val SERVICE = UUID.fromString("06068d0c-6b97-11ef-b864-0240ac120002")
        private val COMMAND = UUID.fromString("06068d1c-6b97-11ef-b864-0241ac120002")
        private val NOTIFY = UUID.fromString("06068d2c-6b97-11ef-b864-0242ac120002")
        private val INFO = UUID.fromString("06068d3c-6b97-11ef-b864-0243ac120002")
        private val CCCD = UUID.fromString("00002902-0000-1000-8000-00805f9b34fb")
        private val BATTERY_SERVICE = UUID.fromString("0000180f-0000-1000-8000-00805f9b34fb")
        private val BATTERY = UUID.fromString("00002a19-0000-1000-8000-00805f9b34fb")

        private fun disconnected() = NoteException.Disconnected()
    }
}
