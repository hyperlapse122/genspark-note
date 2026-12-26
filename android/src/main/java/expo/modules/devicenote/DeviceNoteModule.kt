package expo.modules.devicenote

import android.Manifest
import android.content.pm.PackageManager
import android.os.Build
import androidx.lifecycle.Lifecycle
import androidx.lifecycle.LifecycleOwner
import expo.modules.kotlin.Promise
import expo.modules.kotlin.functions.Queues
import expo.modules.kotlin.modules.Module
import expo.modules.kotlin.modules.ModuleDefinition

class DeviceNoteModule : Module() {
  private var instance: NoteBle? = null
  private val wifiDelegate = lazy {
    NoteWifi(checkNotNull(appContext.reactContext).applicationContext) { sendEvent("onWifiData", it) }
  }

  private val wifi by wifiDelegate

  private val controller: NoteBle
    get() = instance ?: NoteBle(checkNotNull(appContext.reactContext).applicationContext) { event, payload ->
      sendEvent(event, payload)
    }.also { instance = it }

  override fun definition() = ModuleDefinition {
    Name("DeviceNote")
    Events("onStateChange", "onDeviceFound", "onRecording", "onRecordingInterrupted", "onStorageFrame", "storageProgress", "onWifiData")

    AsyncFunction("setOwner") { id: String? -> controller.setOwner(id) }.runOnQueue(Queues.MAIN)
    AsyncFunction("getState") { controller.state() }.runOnQueue(Queues.MAIN)
    AsyncFunction("requestPermissions") { promise: Promise ->
      val permissions = checkNotNull(appContext.permissions) { "Bluetooth permissions are unavailable." }
      permissions.askForPermissions({ promise.resolve(controller.refreshBluetooth()) }, *NoteBle.permissions)
    }.runOnQueue(Queues.MAIN)
    AsyncFunction("startScan") { controller.startScan() }.runOnQueue(Queues.MAIN)
    AsyncFunction("stopScan") { controller.stopScan() }.runOnQueue(Queues.MAIN)
    AsyncFunction("connect") { id: String -> controller.connect(id) }.runOnQueue(Queues.MAIN)
    AsyncFunction("disconnect") { controller.disconnect() }.runOnQueue(Queues.MAIN)
    AsyncFunction("startRecording") { quality: Int -> controller.startRecording(quality) }.runOnQueue(Queues.MAIN)
    AsyncFunction("togglePause") { controller.togglePause() }.runOnQueue(Queues.MAIN)
    AsyncFunction("stopInterrupted") { owner: String, id: String ->
      controller.stopInterrupted(owner, id)
    }.runOnQueue(Queues.MAIN)
    AsyncFunction("stopRecording") { controller.stopRecording() }.runOnQueue(Queues.MAIN)
    AsyncFunction("beginStorage") { id: String, formatting: Boolean, ownerId: String?, deviceId: String?, deleteName: String? ->
      controller.beginStorage(id, formatting, ownerId, deviceId, deleteName)
    }.runOnQueue(Queues.MAIN)
    AsyncFunction("manageNote") { id: String, owner: String, device: String, action: String ->
      controller.manageNote(id, owner, device, action)
    }.runOnQueue(Queues.MAIN)
    AsyncFunction("sendStorage") { id: String, frame: String -> controller.sendStorage(id, frame) }.runOnQueue(Queues.MAIN)
    AsyncFunction("endStorage") { id: String, failed: Boolean -> controller.endStorage(id, failed) }.runOnQueue(Queues.MAIN)
    AsyncFunction("appendStored") { id: String, bytes: List<Int>, frameSize: Int, name: String, received: Int, total: Int ->
      controller.appendStored(id, bytes, frameSize, name, received, total)
    }.runOnQueue(Queues.MAIN)
    AsyncFunction("finishStored") { id: String -> controller.finishStored(id) }.runOnQueue(Queues.MAIN)
    AsyncFunction("listRecordings") { ownerId: String? -> controller.listRecordings(ownerId) }.runOnQueue(Queues.MAIN)

    AsyncFunction("prepareWifi") { promise: Promise ->
      val activity = appContext.currentActivity
      if (activity == null || !activity.hasWindowFocus() || !controller.supportsWifiTransfer()) {
        promise.resolve(false)
      } else {
        val required = buildList {
          add(if (Build.VERSION.SDK_INT >= 33) Manifest.permission.NEARBY_WIFI_DEVICES
            else Manifest.permission.ACCESS_FINE_LOCATION)
          if (Build.VERSION.SDK_INT >= 37) add("android.permission.ACCESS_LOCAL_NETWORK")
        }
        val missing = required.filter { activity.checkSelfPermission(it) != PackageManager.PERMISSION_GRANTED }
        if (missing.isEmpty()) {
          promise.resolve(true)
        } else {
          val permissions = checkNotNull(appContext.permissions)
          permissions.askForPermissions({
            promise.resolve(required.all { activity.checkSelfPermission(it) == PackageManager.PERMISSION_GRANTED })
          }, *missing.toTypedArray())
        }
      }
    }.runOnQueue(Queues.MAIN)
    AsyncFunction("joinWifi") { id: String, ssid: String, password: String, promise: Promise ->
      wifi.join(id, ssid, password, promise)
    }.runOnQueue(Queues.MAIN)
    AsyncFunction("openWifiTcp") { id: String, host: String, port: Int, promise: Promise ->
      val lifecycle = (appContext.currentActivity as? LifecycleOwner)?.lifecycle
      if (lifecycle?.currentState?.isAtLeast(Lifecycle.State.STARTED) == true) {
        wifi.open(id, host, port, promise)
      } else promise.reject("NOTE_WIFI", "The Note transfer needs a foreground activity.", null)
    }.runOnQueue(Queues.MAIN)
    AsyncFunction("writeWifiTcp") { id: String, data: List<Int>, promise: Promise ->
      wifi.write(id, data, promise)
    }.runOnQueue(Queues.MAIN)
    AsyncFunction("closeWifi") { id: String -> wifi.close(id) }.runOnQueue(Queues.MAIN)

    OnActivityEntersBackground {
      if (wifiDelegate.isInitialized()) wifi.cancelSocketTransfer()
    }
    OnDestroy {
      if (wifiDelegate.isInitialized()) wifi.destroy()
      val previous = instance
      previous?.destroy()
      instance = null
    }
  }
}
