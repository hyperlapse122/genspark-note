package expo.modules.devicenote

import android.Manifest
import android.annotation.SuppressLint
import android.bluetooth.BluetoothAdapter
import android.bluetooth.BluetoothDevice
import android.bluetooth.BluetoothGatt
import android.bluetooth.BluetoothGattCallback
import android.bluetooth.BluetoothGattCharacteristic
import android.bluetooth.BluetoothGattDescriptor
import android.bluetooth.BluetoothManager
import android.bluetooth.BluetoothProfile
import android.bluetooth.BluetoothStatusCodes
import android.bluetooth.le.ScanCallback
import android.bluetooth.le.ScanResult
import android.content.BroadcastReceiver
import android.content.Context
import android.content.Intent
import android.content.IntentFilter
import android.content.pm.PackageManager
import android.net.Uri
import android.os.Build
import android.os.Handler
import android.os.Looper
import android.os.SystemClock
import android.util.AtomicFile
import android.util.Base64
import expo.modules.devicenote.NoteProtocol.Handshake
import java.io.File
import java.util.UUID
import kotlin.math.abs
import org.json.JSONObject

@SuppressLint("MissingPermission")
@Suppress("DEPRECATION")
internal class NoteBle(private val context: Context, private val emit: (String, Map<String, Any>) -> Unit) {
  companion object {
    val permissions: Array<String>
      get() = if (Build.VERSION.SDK_INT >= 31) {
        arrayOf(Manifest.permission.BLUETOOTH_SCAN, Manifest.permission.BLUETOOTH_CONNECT)
      } else {
        arrayOf(Manifest.permission.ACCESS_FINE_LOCATION)
      }
  }

  private val main = Handler(Looper.getMainLooper())
  private val adapter = context.getSystemService(BluetoothManager::class.java)?.adapter
  private var owner: String? = null
  private var ownerId: String? = null
  private var switchingOwner = false
  private val directory: File?
    get() = owner?.let { File(context.filesDir, "note-recordings/$it") }
  private val devices = mutableMapOf<String, Pair<BluetoothDevice, NoteProtocol.Advertisement>>()
  private val stream = NoteStream()
  private val writes = ArrayDeque<ByteArray>()
  private var scan: ScanCallback? = null
  private var gatt: BluetoothGatt? = null
  private var selected: String? = null
  private var command: BluetoothGattCharacteristic? = null
  private var pendingWrite = false
  private var pendingBatteryRead = false
  private var readingBattery = false
  private var hasStandardBattery = false
  private var maxWrite = 20
  private var connection = "disconnected"
  private var handshakeState = Handshake.AUTHENTICATING
  private var recording = "idle"
  private var quality = 2
  private var origin = "app"
  private var battery: Int? = null
  private var error: String? = null
  private class Storage(val id: String, val formatting: Boolean, var deleteName: String?) {
    var formatSent = false
    var payloadBytes = 0

    fun accept(bytes: ByteArray, prefix: String) {
      if (payloadBytes > 0) {
        payloadBytes = (payloadBytes - bytes.size).coerceAtLeast(0)
      } else {
        val header = NoteProtocol.storagePacket.find(prefix) ?: return
        val size = header.groupValues[1].toIntOrNull() ?: return
        payloadBytes = (size - (bytes.size - header.value.length)).coerceAtLeast(0)
      }
    }
  }

  private var storage: Storage? = null
  private var importWriter: NoteAudioWriter? = null
  private var writer: NoteAudioWriter? = null
  private var capture: JSONObject? = null
  private var captureReason: String? = null
  private var recordingToken: String? = null
  private var pendingControl: Int? = null
  private var durationIncludesUnknownPauses = false
  private var startIntentAt: Long? = null
  private val controlTimeout = Runnable {
    val action = pendingControl
    pendingControl = null
    if (action == 0) finishRecording("controlUncertain")
    else if (action != null) reportInterruption("controlUncertain")
    publish()
  }
  private var lastStop: Long? = null
  private var destroyed = false
  private val timeout = Runnable { failConnection("The Note did not respond.") }
  private val batteryTimeout = Runnable {
    if (readingBattery) failConnection("Could not read the Note battery.")
  }
  private var pendingStart: NoteProtocol.StartRequest? = null
  private val retryStart = Runnable {
    if (recording == "starting" && !pendingWrite && !readingBattery && writes.isEmpty()) {
      pendingStart?.let { send(it.command) }
    }
  }
  private val startTimeout = Runnable {
    if (recording == "starting") {
      finishRecording("controlUncertain")
      error = "The Note sent no audio."
      publish()
    }
  }
  private val radio = object : BroadcastReceiver() {
    override fun onReceive(context: Context, intent: Intent) {
      refreshBluetooth()
    }
  }

  init {
    val filter = IntentFilter(BluetoothAdapter.ACTION_STATE_CHANGED)
    if (Build.VERSION.SDK_INT >= 33) context.registerReceiver(radio, filter, Context.RECEIVER_EXPORTED)
    else context.registerReceiver(radio, filter)
  }

  private fun bluetooth(): String {
    if (adapter == null || !context.packageManager.hasSystemFeature(PackageManager.FEATURE_BLUETOOTH_LE)) {
      return "unsupported"
    }
    if (permissions.any { context.checkSelfPermission(it) != PackageManager.PERMISSION_GRANTED }) return "denied"
    return if (adapter.isEnabled) "available" else "off"
  }

  fun state(): Map<String, Any> = buildMap {
    put("bluetooth", bluetooth())
    put("scanning", scan != null)
    put("connection", connection)
    put("recording", recording)
    selected?.let { put("deviceId", it) }
    ownerId?.let { put("ownerId", it) }
    capture?.let { put("noteFile", captureFile(it)) }
    battery?.let { put("batteryPercent", it) }
    error?.let { put("error", it) }
  }

  private fun publish() {
    if (!destroyed && !switchingOwner) emit("onStateChange", state())
  }

  fun refreshBluetooth(): String {
    val status = bluetooth()
    if (status != "available") {
      selected = null
      stopScan()
      closeGatt()
    }
    publish()
    return status
  }

  fun setOwner(id: String?) {
    val next = id?.let {
      require(it.toByteArray().size in 1..180) { "Invalid Note recording owner." }
      Base64.encodeToString(it.toByteArray(), Base64.URL_SAFE or Base64.NO_PADDING or Base64.NO_WRAP)
    }
    if (next == owner) return
    switchingOwner = true
    stopScan()
    disconnect()
    switchingOwner = false
    devices.clear()
    error = null
    owner = next
    ownerId = id
    publish()
  }

  fun startScan() {
    check(owner != null) { "Sign in before scanning for a Note." }
    check(bluetooth() == "available") { "Bluetooth is unavailable or permission was denied." }
    if (scan != null) return
    val scanner = checkNotNull(adapter?.bluetoothLeScanner)
    error = null
    val callback = object : ScanCallback() {
      override fun onScanResult(callbackType: Int, result: ScanResult) {
        main.post {
          if (scan !== this) return@post
          val record = result.scanRecord ?: return@post
          val name = record.deviceName ?: return@post
          val ad = NoteProtocol.advertisement(record.bytes, name) ?: return@post
          val id = result.device.address
          devices[id] = result.device to ad
          emit("onDeviceFound", mapOf("id" to id, "name" to name, "serial" to ad.address, "bound" to ad.bound, "rssi" to result.rssi))
        }
      }

      override fun onScanFailed(errorCode: Int) {
        main.post {
          if (scan !== this) return@post
          scan = null
          error = "Note scan failed ($errorCode)."
          publish()
        }
      }
    }
    scanner.startScan(callback)
    scan = callback
    main.postDelayed({ if (scan === callback) stopScan() }, 20_000)
    publish()
  }

  fun stopScan() {
    val callback = scan ?: return
    scan = null
    runCatching { adapter?.bluetoothLeScanner?.stopScan(callback) }
    publish()
  }

  fun connect(id: String) {
    check(owner != null) { "Sign in before connecting to a Note." }
    check(NoteProtocol.credentialsAvailable()) { "Note credentials are missing from this build." }
    check(bluetooth() == "available") { "Bluetooth is unavailable or permission was denied." }
    check(id in devices) { "Scan for this Note before connecting." }
    if (selected == id && gatt != null) return
    check(selected == null || selected == id) { "Disconnect the current Note first." }
    stopScan()
    error = null
    selected = id
    open()
  }

  private fun open() {
    val device = devices[selected]?.first ?: return
    if (destroyed || gatt != null || bluetooth() != "available") return
    connection = "connecting"
    publish()
    try {
      gatt = device.connectGatt(context, false, callback, BluetoothDevice.TRANSPORT_LE)
      check(gatt != null) { "Could not start the Note connection." }
      armTimeout()
    } catch (_: Exception) {
      failConnection("Could not start the Note connection.")
    }
  }

  fun disconnect() {
    selected = null
    if (origin == "app") stopRecording()
    closeGatt()
    publish()
  }

  fun destroy() {
    main.post {
      destroyed = true
      stopScan()
      disconnect()
      context.unregisterReceiver(radio)
    }
  }

  private fun closeGatt() {
    main.removeCallbacks(timeout)
    main.removeCallbacks(writeTimeout)
    main.removeCallbacks(batteryTimeout)
    val previous = gatt
    gatt = null
    interruptStorage("The link to the Note was lost.", canWrite = false)
    runCatching { previous?.disconnect() }
    runCatching { previous?.close() }
    connection = "disconnected"
    handshakeState = Handshake.AUTHENTICATING
    command = null
    battery = null
    maxWrite = 20
    pendingWrite = false
    pendingBatteryRead = false
    readingBattery = false
    hasStandardBattery = false
    writes.clear()
    capture?.put("disconnectedAt", System.currentTimeMillis())?.put("pausedAtDisconnect", recording == "paused")
    finishRecording(if (pendingControl == null) "connectionLost" else "controlUncertain")
  }

  private fun failConnection(message: String) {
    error = message
    selected = null
    closeGatt()
    publish()
  }

  private fun armTimeout() {
    main.removeCallbacks(timeout)
    main.postDelayed(timeout, 15_000)
  }

  private fun deliver(link: BluetoothGatt, action: () -> Unit) {
    main.post {
      if (link !== gatt) return@post
      try {
        action()
      } catch (problem: Exception) {
        failConnection(problem.message ?: "The Bluetooth operation failed.")
      }
    }
  }

  private val callback = object : BluetoothGattCallback() {
    override fun onConnectionStateChange(link: BluetoothGatt, status: Int, newState: Int) = deliver(link) {
      if (status == BluetoothGatt.GATT_SUCCESS && newState == BluetoothProfile.STATE_CONNECTED) {
        if (!link.requestMtu(512)) discover(link)
      } else if (status != BluetoothGatt.GATT_SUCCESS || newState == BluetoothProfile.STATE_DISCONNECTED) {
        failConnection("The Note disconnected ($status).")
      }
    }

    override fun onMtuChanged(link: BluetoothGatt, mtu: Int, status: Int) = deliver(link) {
      if (status == BluetoothGatt.GATT_SUCCESS) maxWrite = mtu - 3
      if (connection == "connecting" && command == null) discover(link)
    }

    override fun onServicesDiscovered(link: BluetoothGatt, status: Int) = deliver(link) {
      check(status == BluetoothGatt.GATT_SUCCESS) { "Could not discover Note services." }
      val service = checkNotNull(link.getService(NoteProtocol.service)) { "This device is missing the Note service." }
      val write = checkNotNull(service.getCharacteristic(NoteProtocol.command))
      check(write.properties and BluetoothGattCharacteristic.PROPERTY_WRITE_NO_RESPONSE != 0) {
        "This Note is missing the write-without-response characteristic."
      }
      command = write
      val notify = checkNotNull(service.getCharacteristic(NoteProtocol.notify))
      val descriptor = checkNotNull(notify.getDescriptor(NoteProtocol.cccd))
      val value = BluetoothGattDescriptor.ENABLE_NOTIFICATION_VALUE
      check(link.setCharacteristicNotification(notify, true)) { "Could not enable Note notifications." }
      val started = if (Build.VERSION.SDK_INT >= 33) {
        link.writeDescriptor(descriptor, value) == BluetoothStatusCodes.SUCCESS
      } else {
        descriptor.value = value
        link.writeDescriptor(descriptor)
      }
      check(started) { "Could not subscribe to Note audio." }
      armTimeout()
    }

    override fun onDescriptorWrite(link: BluetoothGatt, descriptor: BluetoothGattDescriptor, status: Int) = deliver(link) {
      if (descriptor.characteristic.uuid != NoteProtocol.notify) return@deliver
      check(status == BluetoothGatt.GATT_SUCCESS) { "The Note rejected the notification subscription." }
      handshake()
    }

    override fun onCharacteristicWrite(link: BluetoothGatt, characteristic: BluetoothGattCharacteristic, status: Int) =
      deliver(link) {
        if (characteristic.uuid != NoteProtocol.command) return@deliver
        check(status == BluetoothGatt.GATT_SUCCESS) { "The Note write failed ($status)." }
        pendingWrite = false
        main.removeCallbacks(writeTimeout)
        flushWrites()
      }

    override fun onCharacteristicRead(
      link: BluetoothGatt, characteristic: BluetoothGattCharacteristic, value: ByteArray, status: Int
    ) = deliver(link) {
      if (characteristic.uuid != NoteProtocol.battery) return@deliver
      main.removeCallbacks(batteryTimeout)
      readingBattery = false
      val level = value.firstOrNull()?.toInt()?.and(255)
      if (status == BluetoothGatt.GATT_SUCCESS && level in 1..100) {
        battery = level
        hasStandardBattery = true
        publish()
      }
      flushWrites()
    }

    override fun onCharacteristicRead(link: BluetoothGatt, characteristic: BluetoothGattCharacteristic, status: Int) {
      if (Build.VERSION.SDK_INT < 33) {
        onCharacteristicRead(link, characteristic, characteristic.value?.copyOf() ?: ByteArray(0), status)
      }
    }

    override fun onCharacteristicChanged(link: BluetoothGatt, characteristic: BluetoothGattCharacteristic, value: ByteArray) {
      if (characteristic.uuid == NoteProtocol.notify) deliver(link) { notification(value) }
    }

    override fun onCharacteristicChanged(link: BluetoothGatt, characteristic: BluetoothGattCharacteristic) {
      if (Build.VERSION.SDK_INT < 33) {
        val value = characteristic.value?.copyOf() ?: return
        onCharacteristicChanged(link, characteristic, value)
      }
    }
  }

  private fun discover(link: BluetoothGatt) {
    check(link.discoverServices()) { "Could not start Note service discovery." }
    armTimeout()
  }

  private fun handshake() {
    check(maxWrite >= 44) { "The negotiated Bluetooth MTU is too small for Note authentication." }
    val ad = checkNotNull(devices[selected]?.second)
    if (ad.sku == "602") writes.addLast(NoteProtocol.frame("switch"))
    writes.addLast(NoteProtocol.auth())
    if (ad.sku == "602" || ad.supports(27)) writes.addLast(NoteProtocol.algorithmKey())
    if (ad.sku == "602" || ad.supports(25)) writes.addLast(NoteProtocol.frame("rtc", System.currentTimeMillis() / 1000))
    writes.addLast(NoteProtocol.frame("ostype", 0))
    writes.addLast(NoteProtocol.frame("battery"))
    flushWrites()
    armTimeout()
  }

  private fun send(bytes: ByteArray, urgent: Boolean = false) {
    if (urgent) writes.addFirst(bytes) else writes.addLast(bytes)
    try {
      flushWrites()
    } catch (problem: Exception) {
      failConnection(problem.message ?: "Could not send the Note command.")
    }
  }

  private fun flushWrites() {
    if (pendingWrite || readingBattery) return
    val link = gatt ?: return
    if (writes.isEmpty()) {
      if (pendingBatteryRead) {
        pendingBatteryRead = false
        val characteristic = link.getService(NoteProtocol.batteryService)?.getCharacteristic(NoteProtocol.battery)
        readingBattery = characteristic != null && link.readCharacteristic(characteristic)
        if (readingBattery) main.postDelayed(batteryTimeout, 5_000)
      }
      return
    }
    val write = command ?: return
    val bytes = writes.removeFirst()
    check(bytes.size <= maxWrite) { "The Note command exceeds the Bluetooth MTU." }
    val kind = BluetoothGattCharacteristic.WRITE_TYPE_NO_RESPONSE
    pendingWrite = if (Build.VERSION.SDK_INT >= 33) {
      link.writeCharacteristic(write, bytes, kind) == BluetoothStatusCodes.SUCCESS
    } else {
      write.writeType = kind
      write.value = bytes
      link.writeCharacteristic(write)
    }
    check(pendingWrite) { "Could not send the Note command." }
    main.removeCallbacks(writeTimeout)
    main.postDelayed(writeTimeout, 5_000)
  }

  private val writeTimeout = Runnable {
    if (pendingWrite) failConnection("The Note command did not complete.")
  }

  fun startRecording(quality: Int) {
    check(connection == "ready" && recording == "idle") { "Connect to an idle Note before recording." }
    require(quality in 0..2) { "Unsupported Note recording quality." }
    check(storage?.formatting != true) { "The Note is formatting its storage." }
    interruptStorage("The Note started recording.")
    check(connection == "ready") { "The Note connection was lost." }
    this.quality = quality
    origin = "app"
    startIntentAt = System.currentTimeMillis()
    recording = "starting"
    error = null
    val request = NoteProtocol.StartRequest(quality)
    pendingStart = request
    for (delay in request.retryDelays) main.postDelayed(retryStart, delay)
    main.postDelayed(startTimeout, NoteProtocol.START_TIMEOUT_MS)
    send(request.command)
    publish()
  }

  private fun cancelPendingStart() {
    main.removeCallbacks(retryStart)
    pendingStart?.let { writes.remove(it.command) }
    pendingStart = null
  }

  fun togglePause() {
    if (connection != "ready" || gatt == null || pendingControl == 0) return
    val pausing = when (recording) {
      "recording" -> true
      "paused" -> false
      else -> return
    }
    val action = if (pausing) 2 else 3
    if (capture != null) awaitControl(action)
    send(NoteProtocol.frame("record", action, quality, 1))
    if (gatt == null) return
    recording = if (pausing) "paused" else "recording"
    if (pausing) durationIncludesUnknownPauses = true
    publish()
  }

  private fun allowsOfflineStop(records: List<JSONObject>) = NoteProtocol.allowsOfflineStop(
    records.map { it.optString("interruptionReason") to it.optLong("disconnectedAt") }
  )

  fun stopInterrupted(owner: String, id: String) {
    check(owner == ownerId && selected != null) { "The Note recording owner or device changed." }
    val records = directory?.listFiles().orEmpty().filter { it.extension == "note" }.mapNotNull { file ->
      readCapture(file)?.takeIf { it.optString("id") == id }?.let { file to it }
    }
    val (file, first) = records.first { (_, record) -> record.optLong("disconnectedAt") > 0 }
    check(allowsOfflineStop(records.map { it.second }) && records.all { (_, record) ->
      record.optString("ownerId") == owner && record.optString("deviceId") == selected && !record.has("endedAt") &&
        record.getString("name") == first.getString("name") && record.getLong("startedAt") == first.getLong("startedAt")
    }) { "The interrupted recording changed." }
    check(writeMarker(file, first.put("stoppedOffline", true).toString()))
    if (capture?.optString("id") == id) {
      capture?.put("stoppedOffline", true)
      stopRecording()
    }
  }

  fun stopRecording() {
    if (recording == "idle" || pendingControl == 0) return
    val identified = capture != null
    if (identified) awaitControl(0)
    send(NoteProtocol.frame("record", 0, quality, 1), urgent = true)
    if (!identified) finishRecording()
    publish()
  }

  fun beginStorage(id: String, formatting: Boolean, ownerId: String?, deviceId: String?, deleteName: String?) {
    check((ownerId == null || ownerId == this.ownerId) && (deviceId == null || deviceId == selected)) {
      "The Note recording owner or device changed."
    }
    check(!destroyed && owner != null && connection == "ready" && recording == "idle" && storage == null) {
      "Connect to an idle Note with no storage operation in progress."
    }
    require(deleteName == null || (ownerId != null && deviceId != null))
    storage = Storage(id, formatting, deleteName)
  }

  private fun requireStorage(id: String): Storage {
    return checkNotNull(storage?.takeIf { it.id == id }) { "The Note storage operation is no longer available." }
  }

  fun supportsWifiTransfer(): Boolean {
    val advertisement = devices[selected]?.second ?: return false
    return advertisement.supports(30) && advertisement.supports(22)
  }

  fun manageNote(id: String, account: String, device: String, action: String) {
    val active = requireStorage(id)
    val ad = checkNotNull(devices[device]?.second)
    check(account.isNotBlank() && account == ownerId && device == selected && connection == "ready")
    check(ad.sku == "602" && ad.protocolVersion == 24 && ad.bound && recording == "idle")
    check(!active.formatting && !active.formatSent && active.deleteName == null)
    val command = when (action) {
      "reset" -> NoteProtocol.frame("default")
      "unbind" -> NoteProtocol.frame("unbound", 1)
      else -> error("Unknown Note action")
    }
    active.formatSent = true
    send(command)
  }

  fun sendStorage(id: String, command: String) {
    val active = requireStorage(id)
    val bytes = command.toByteArray(Charsets.US_ASCII)
    require(bytes.size <= maxWrite) { "The Note command exceeds the Bluetooth MTU." }
    if (active.formatting) {
      require(!active.formatSent && command == "*APP#format#") { "Invalid Note format command." }
      active.formatSent = true
    } else if (command.startsWith("*APP#delfile#")) {
      val target = NoteProtocol.deleteFile.matchEntire(command)?.groupValues?.get(1)
      require(target != null && target == active.deleteName && recording == "idle")
      active.deleteName = null
    } else {
      require(NoteProtocol.storageRead.matches(command)) { "Invalid Note storage command." }
      if (command == "*APP#wifi#1#") {
        require(supportsWifiTransfer()) {
          "This Note cannot send over Wi-Fi."
        }
      }
    }
    active.payloadBytes = 0
    send(bytes)
  }

  fun endStorage(id: String, failed: Boolean, canWrite: Boolean = true) {
    val active = storage?.takeIf { it.id == id } ?: return
    storage = null
    importWriter?.let {
      runCatching { it.abandon() }
      it.file.delete()
    }
    importWriter = null
    if (failed) {
      writes.removeAll { bytes ->
        val command = bytes.toString(Charsets.US_ASCII)
        NoteProtocol.storageRead.matches(command) || command in setOf("*APP#format#", "*APP#default#", "*APP#unbound#1#") || NoteProtocol.deleteFile.matches(command)
      }
      if (canWrite && !active.formatting) send(NoteProtocol.frame("filecmd", 0), urgent = true)
    }
  }

  private fun interruptStorage(message: String, canWrite: Boolean = true) {
    val id = storage?.id ?: return
    endStorage(id, failed = true, canWrite = canWrite)
    emit("onStorageFrame", mapOf("id" to id, "error" to message))
  }

  fun appendStored(id: String, bytes: List<Int>, frameSize: Int, name: String, received: Int, total: Int) {
    check(!requireStorage(id).formatting) { "No Note import is active." }
    require((frameSize == 40 || frameSize == 80) && bytes.size % frameSize == 0) { "Invalid Opus frame size." }
    if (importWriter == null && bytes.isNotEmpty()) {
      val directory = File(context.cacheDir, "note-imports/${checkNotNull(owner)}")
      importWriter = NoteAudioWriter(directory, "device", 2, extension = "importing")
    }
    for (offset in bytes.indices.step(frameSize)) {
      val frame = ByteArray(frameSize) { bytes[offset + it].toByte() }
      importWriter?.append(frame)
    }
    emit("storageProgress", mapOf("name" to name, "received" to received, "total" to total))
  }

  fun finishStored(id: String): Map<String, Any> {
    requireStorage(id)
    val writer = checkNotNull(importWriter) { "The Note import has no audio." }
    val result = checkNotNull(payload(writer.finish()))
    importWriter = null
    return result.filterKeys { it != "origin" }
  }

  private fun notification(bytes: ByteArray) {
    val prefix = bytes.take(12).toByteArray().toString(Charsets.US_ASCII)
    storage?.let { active ->
      val header = String(bytes, 0, minOf(bytes.size, 80), Charsets.US_ASCII)
      val deviceIntent = bytes.size <= 80 && NoteProtocol.storageDeviceIntent.matches(header)
      val liveStream = active.payloadBytes == 0 && prefix.startsWith("*DEV#stream#") &&
        (lastStop?.let { SystemClock.elapsedRealtime() - it >= 2000 } ?: true)
      val activeRecording = active.payloadBytes == 0 && (header.startsWith("*DEV#record#1#") || header.startsWith("*DEV#record#3#"))
      if (deviceIntent || liveStream || activeRecording) {
        interruptStorage("The Note started recording.")
      } else {
        active.accept(bytes, header)
        emit("onStorageFrame", mapOf("id" to active.id, "bytes" to bytes.map { it.toInt() and 0xff }))
        return
      }
    }
    if (prefix.startsWith("*DEV#stream#") || !prefix.startsWith("*DEV#")) {
      val frames = try {
        if (prefix.startsWith("*DEV#stream#") && stream.isAssembling) reportInterruption("transportLoss")
        stream.accept(bytes, prefix.startsWith("*DEV#stream#"))
      } catch (problem: Exception) {
        reportInterruption("transportLoss")
        error = problem.message ?: "Invalid Note stream."
        publish()
        return
      }
      if (frames.isNotEmpty()) receiveAudio(frames)
      return
    }
    val fields = bytes.toString(Charsets.US_ASCII).split('#')
    when (fields.getOrNull(1)) {
      "appkey", "bound" -> handleHandshake(fields)
      "record" -> recordAcknowledgement(fields)
      "battery" -> {
        val level = fields.getOrNull(2)?.toIntOrNull()
        if (!hasStandardBattery && level in 1..100) {
          battery = level
          publish()
        }
      }
      "devrec" -> deviceIntent(fields)
    }
  }

  private fun handleHandshake(fields: List<String>) {
    val id = selected ?: return
    val (device, ad) = devices[id] ?: return
    val next = handshakeState.receive(fields, ad.bound)
    if (next == handshakeState) return
    handshakeState = next
    when (next) {
      Handshake.AUTHENTICATING -> return
      Handshake.REJECTED -> {
        val action = if (fields[1] == "appkey") "authentication" else "binding"
        failConnection("The Note rejected $action.")
      }
      Handshake.BINDING -> {
        armTimeout()
        send(NoteProtocol.frame("bound", 1))
      }
      Handshake.READY -> {
        if (!ad.bound) {
          devices[id] = device to ad.copy(bound = true)
        }
        main.removeCallbacks(timeout)
        connection = "ready"
        error = null
        pendingBatteryRead = true
        flushWrites()
        publish()
      }
    }
  }

  private fun deviceIntent(fields: List<String>) {
    val action = fields.getOrNull(2)?.toIntOrNull() ?: return
    val mode = fields.getOrNull(3)?.toIntOrNull() ?: return
    if (action !in 0..3) return
    send(NoteProtocol.frame("record", action, mode, 1), urgent = true)
    if (gatt == null) return
    when (action) {
      0 -> {
        if (pendingControl != null && pendingControl != 0) reportInterruption("controlUncertain")
        confirmStop()
        finishRecording()
      }
      1 -> if (recording == "idle") {
        origin = "device"
        startIntentAt = System.currentTimeMillis()
        quality = mode.takeIf { it in 0..2 } ?: 2
        recording = "starting"
        main.postDelayed(startTimeout, NoteProtocol.START_TIMEOUT_MS)
      }
      2 -> if (recording == "recording") {
        durationIncludesUnknownPauses = true
        recording = "paused"
      }
      3 -> if (recording == "paused") recording = "recording"
    }
    publish()
  }

  private fun recordAcknowledgement(fields: List<String>) {
    val action = fields.getOrNull(2)?.toIntOrNull()?.takeIf { it in 0..3 } ?: return
    val file = NoteProtocol.recordingFile(fields)
    if (file != null && capture == null && NoteProtocol.identifiesLiveRecording(action)) {
      val estimate = System.currentTimeMillis() - file.elapsed
      val continuing = action == 3 || (startIntentAt?.let { estimate < it - 1_000 } ?: true)
      durationIncludesUnknownPauses = durationIncludesUnknownPauses || continuing
      if (recording == "idle") {
        if (lastStop?.let { SystemClock.elapsedRealtime() - it < 2000 } == true) return
        origin = "device"
        quality = fields.getOrNull(3)?.toIntOrNull()?.takeIf { it in 0..2 } ?: 2
        recording = "starting"
        main.postDelayed(startTimeout, NoteProtocol.START_TIMEOUT_MS)
      }
      if (origin == "app") identifyRecording(file, estimate, continuing)
    }
    if (action == 1) cancelPendingStart()
    if (action == pendingControl && (file == null || file.name == capture?.optString("name"))) {
      main.removeCallbacks(controlTimeout)
      pendingControl = null
    }
    if (action == 0 && recording != "idle" && (origin == "device" || file == null || file.name == capture?.optString("name"))) {
      if (pendingControl != null || capture != null && file == null) reportInterruption("controlUncertain")
      confirmStop(if (durationIncludesUnknownPauses) null else file?.elapsed)
      finishRecording()
    }
    publish()
  }

  private fun awaitControl(action: Int) {
    if (pendingControl != null) reportInterruption("controlUncertain")
    main.removeCallbacks(controlTimeout)
    pendingControl = action
    main.postDelayed(controlTimeout, 3_000)
  }

  private fun captureFile(data: JSONObject): Map<String, Any> = buildMap {
    put("id", data.getString("id"))
    put("ownerId", data.getString("ownerId"))
    put("deviceId", data.getString("deviceId"))
    put("name", data.getString("name"))
    put("sn", data.getInt("sn"))
    put("startedAt", data.getLong("startedAt"))
    if (data.has("endedAt")) put("endedAt", data.getLong("endedAt"))
    if (data.has("durationMs")) put("durationMs", data.getLong("durationMs"))
  }

  private fun marker(directory: File, token: String, origin: String) = File(directory, "$token.$origin.note")

  private fun readCapture(file: File): JSONObject? = runCatching {
    JSONObject(AtomicFile(file).readFully().toString(Charsets.UTF_8))
  }.getOrNull()

  private fun saveCapture() {
    val data = capture ?: return
    val token = recordingToken ?: return
    val directory = directory ?: return
    if (!writeMarker(marker(directory, token, origin), data.toString())) {
      error = "Could not save the Note recovery information."
    }
  }

  private fun writeMarker(file: File, contents: String): Boolean {
    val atomic = AtomicFile(file)
    return runCatching {
      val output = atomic.startWrite()
      try {
        output.write(contents.toByteArray(Charsets.UTF_8))
        atomic.finishWrite(output)
      } catch (problem: Exception) {
        atomic.failWrite(output)
        throw problem
      }
    }.isSuccess
  }

  private fun saveLiveStatus(reason: String?) {
    val token = recordingToken ?: return
    val directory = directory ?: return
    writeMarker(File(directory, "$token.$origin.status"), reason.orEmpty())
  }

  private fun identifyRecording(file: NoteProtocol.RecordingFile, estimate: Long, continuing: Boolean) {
    val directory = directory ?: return
    val owner = ownerId ?: return
    val device = selected ?: return
    if (recordingToken == null) recordingToken = UUID.randomUUID().toString()
    val records = if (continuing) directory.listFiles().orEmpty()
      .filter { it.extension == "note" }.mapNotNull(::readCapture) else emptyList()
    val closed = records.filter { it.has("endedAt") }.map { it.getString("id") }.toSet()
    val matches = records.filter {
      it.optString("deviceId") == device && it.optString("name") == file.name &&
        it.optString("ownerId") == owner && it.has("interruptionReason") && it.optString("id") !in closed &&
        abs(it.getLong("startedAt") - estimate) <= 5000
    }
    val previous = matches.distinctBy { it.getString("id") }.singleOrNull()
    if (continuing) {
      captureReason = when {
        previous == null || matches.any { it.optString("interruptionReason") == "unknownOwner" } -> "unknownOwner"
        matches.any { it.optString("interruptionReason") == "controlUncertain" } -> "controlUncertain"
        else -> captureReason ?: previous.getString("interruptionReason")
      }
    }
    capture = JSONObject()
      .put("id", previous?.getString("id") ?: UUID.randomUUID().toString())
      .put("ownerId", owner).put("deviceId", device).put("name", file.name)
      .put("sn", file.serial).put("startedAt", previous?.getLong("startedAt") ?: estimate)
      .put("interruptionReason", captureReason ?: "connectionLost")
    val stop = previous != null && captureReason != "unknownOwner" && captureReason != "controlUncertain" &&
      matches.any { it.optBoolean("stoppedOffline") } && allowsOfflineStop(matches)
    capture?.put("stoppedOffline", stop)
    saveCapture()
    if (stop) stopRecording()
  }

  private fun reportInterruption(reason: String) {
    if (captureReason == "unknownOwner") return
    if (captureReason != null && (reason != "controlUncertain" || captureReason == reason)) return
    captureReason = reason
    val data = capture ?: return
    data.put("interruptionReason", reason)
    saveCapture()
    if (!destroyed && !switchingOwner) {
      emit("onRecordingInterrupted", mapOf("file" to captureFile(data), "reason" to reason))
    }
  }

  private fun confirmStop(durationMs: Long? = null) {
    if (captureReason == "controlUncertain" || captureReason == "unknownOwner") return
    val data = capture ?: return
    data.put("endedAt", System.currentTimeMillis())
    if (durationMs != null && durationMs > 0) data.put("durationMs", durationMs)
    saveCapture()
  }

  private fun receiveAudio(frames: List<ByteArray>) {
    val directory = directory ?: return
    if (recording == "paused" || capture?.optBoolean("stoppedOffline") == true) return
    if (recording == "idle") {
      if (lastStop?.let { SystemClock.elapsedRealtime() - it < 2000 } == true) return
      origin = "device"
      quality = 2
    }
    try {
      if (recording != "recording") {
        cancelPendingStart()
        main.removeCallbacks(startTimeout)
        recording = "recording"
        if (origin == "device") { publish(); return }
        val token = recordingToken ?: UUID.randomUUID().toString().also { recordingToken = it }
        writer = NoteAudioWriter(directory, origin, quality, token = token)
        saveLiveStatus(captureReason ?: "connectionLost")
        publish()
      }
      for (frame in frames) writer?.append(frame)
    } catch (_: Exception) {
      runCatching { writer?.abandon() }
      writer = null
      finishRecording("transportLoss")
      error = "Could not save Note audio."
      publish()
    }
  }

  private fun finishRecording(interrupted: String? = null) {
    cancelPendingStart()
    main.removeCallbacks(startTimeout)
    main.removeCallbacks(controlTimeout)
    pendingControl = null
    durationIncludesUnknownPauses = false
    startIntentAt = null
    if (interrupted != null && recording != "idle") reportInterruption(interrupted)
    if (interrupted == "connectionLost") lastStop = null
    else if (recording != "idle") lastStop = SystemClock.elapsedRealtime()
    recording = "idle"
    stream.reset()
    val completed = writer
    writer = null
    val output = try {
      completed?.finish()
    } catch (_: Exception) {
      error = "Could not finalize the Note recording."
      reportInterruption("transportLoss")
      null
    }
    val outputDuration = output?.nameWithoutExtension?.substringAfterLast('.')?.toLongOrNull() ?: 0
    if (outputDuration <= 0 && capture != null) reportInterruption("transportLoss")
    val data = capture
    if (captureReason == null) data?.remove("interruptionReason")
    saveCapture()
    saveLiveStatus(captureReason)
    val pending = if (data != null) directory?.let { dir ->
      recordingToken?.let { token -> capturePayload(marker(dir, token, origin), data) }
    } else null
    val result = output?.let(::payload) ?: pending
    capture = null
    captureReason = null
    recordingToken = null
    if (result != null && !destroyed && !switchingOwner) emit("onRecording", result)
  }

  fun listRecordings(ownerId: String?): List<Map<String, Any>> {
    check(ownerId == null || ownerId == this.ownerId) { "The Note recording owner changed." }
    val files = directory?.listFiles().orEmpty()
    val outputs = files.mapNotNull { file ->
      if (file.extension != "partial") file
      else if (file == writer?.file) null
      else runCatching { NoteAudioWriter.recover(file) }.getOrNull()
    }
    val completed = outputs.mapNotNull { file -> payload(file)?.let { payloadMarker(file).name to it } }.toMap()
    val active = "$recordingToken.$origin.note"
    return completed.values.toList() + files.mapNotNull { file ->
      if (file.extension != "note" || file.name == active || file.name in completed) return@mapNotNull null
      readCapture(file)?.let { capturePayload(file, it) }
    }
  }

  private fun payloadMarker(file: File) =
    File(file.parentFile, "${file.nameWithoutExtension.substringBeforeLast('.')}.note")

  private fun capturePayload(file: File, data: JSONObject): Map<String, Any>? {
    if (!data.has("interruptionReason")) return null
    val payload = mutableMapOf<String, Any>(
      "uri" to Uri.fromFile(file).toString(), "durationMs" to 0, "origin" to file.nameWithoutExtension.substringAfterLast('.'),
    )
    addCapture(data, payload)
    return payload
  }

  private fun addCapture(data: JSONObject, payload: MutableMap<String, Any>) {
    payload["noteFile"] = captureFile(data)
    if (data.has("disconnectedAt")) payload["disconnectedAt"] = data.getLong("disconnectedAt")
    payload["pausedAtDisconnect"] = data.optBoolean("pausedAtDisconnect")
    payload["stoppedOffline"] = data.optBoolean("stoppedOffline")
    if (data.has("interruptionReason")) {
      payload["interrupted"] = true
      payload["interruptionReason"] = data.getString("interruptionReason")
    }
  }

  private fun payload(file: File): Map<String, Any>? {
    val parts = file.name.split('.')
    if (parts.size != 4 || parts[3] != "opus") return null
    val durationMs = parts[2].toLongOrNull()?.takeIf { it > 0 } ?: return null
    return mutableMapOf<String, Any>("uri" to Uri.fromFile(file).toString(), "durationMs" to durationMs, "origin" to parts[1]).also { output ->
      val capture = readCapture(payloadMarker(file))
      if (capture != null) addCapture(capture, output)
      else {
        val status = AtomicFile(File(file.parentFile, "${parts[0]}.${parts[1]}.status"))
        val reason = runCatching { status.readFully().toString(Charsets.UTF_8) }.getOrNull()
        if (!reason.isNullOrEmpty()) {
          output["interrupted"] = true
          output["interruptionReason"] = reason
        }
      }
    }
  }
}
