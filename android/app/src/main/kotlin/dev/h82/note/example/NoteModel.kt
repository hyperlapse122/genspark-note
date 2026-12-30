package dev.h82.note.example

import android.app.Application
import android.media.MediaPlayer
import androidx.annotation.StringRes
import androidx.lifecycle.AndroidViewModel
import androidx.lifecycle.viewModelScope
import dev.h82.note.Device
import dev.h82.note.Inventory
import dev.h82.note.NoteException
import dev.h82.note.Recording
import dev.h82.note.Session
import dev.h82.note.Snapshot
import dev.h82.note.Transport
import dev.h82.note.android.AndroidTransport
import dev.h82.note.testing.BridgeTransport
import dev.h82.note.testing.TestKeys
import java.io.File
import java.security.MessageDigest
import kotlinx.coroutines.CancellationException
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.Job
import kotlinx.coroutines.NonCancellable
import kotlinx.coroutines.delay
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.asStateFlow
import kotlinx.coroutines.flow.update
import kotlinx.coroutines.isActive
import kotlinx.coroutines.launch
import kotlinx.coroutines.sync.Mutex
import kotlinx.coroutines.sync.withLock
import kotlinx.coroutines.withContext
import org.json.JSONObject

internal enum class Source { DEVICE, LOCAL, MODEL, FIRMWARE;
    val isModel: Boolean get() = this == LOCAL || this == MODEL
}

internal data class LocalRecording(val title: String, val path: String)

internal data class NoteScreenState(
    val source: Source? = null,
    val busy: Boolean = false,
    val downloading: Boolean = false,
    val downloadTotal: ULong = 0u,
    val devices: List<Device>? = null,
    val selected: Device? = null,
    val snapshot: Snapshot? = null,
    val inventory: Inventory? = null,
    val imported: List<LocalRecording> = emptyList(),
    val playing: LocalRecording? = null,
    val issue: Int? = null,
    val message: Int? = null,
)

internal class NoteModel(private val app: Application) : AndroidViewModel(app) {
    private class Connection(val session: Session, val transport: Transport, val directory: File)

    private val mutable = MutableStateFlow(NoteScreenState())
    val state = mutable.asStateFlow()
    private val commands = Mutex()
    private var connection: Connection? = null
    private var events: Job? = null
    private var player: MediaPlayer? = null
    private var foreground = false
    var pendingWifiImport: Recording? = null

    init {
        viewModelScope.launch {
            while (isActive) {
                val target = connection
                var polled = false
                if (foreground && target != null && state.value.snapshot?.connected == true && !state.value.busy) {
                    try {
                        commands.withLock {
                            if (connection === target && !state.value.busy) {
                                val snapshot = withContext(Dispatchers.IO) { target.session.poll(150u) }
                                mutable.update { it.copy(snapshot = snapshot) }
                                polled = true
                            }
                        }
                    } catch (error: NoteException) {
                        val snapshot = withContext(Dispatchers.IO) { target.session.snapshot() }
                        if (connection === target) mutable.update { it.copy(snapshot = snapshot, issue = error.label()) }
                    }
                }
                // One poll reads one message. A recording sends 50 a second, so a pause here would
                // let them pile up until the transport closes the link.
                if (!polled) delay(100)
            }
        }
    }

    fun foreground(value: Boolean) {
        foreground = value
        if (!value) stopPlayback()
    }

    fun issue(@StringRes label: Int) { mutable.update { it.copy(issue = label) } }

    fun permissionsGranted() {
        mutable.update { if (it.issue == R.string.permission_denied) it.copy(issue = null) else it }
    }

    fun open(source: Source, owner: String, keys: DeviceKeys?, rememberKeys: Boolean, host: HostDetails?) {
        if (source == Source.FIRMWARE) {
            issue(R.string.firmware_unavailable)
            return
        }
        if (owner.isBlank()) {
            issue(R.string.owner_required)
            return
        }
        runOperation {
            val directory = directory(source, owner.trim())
            var pending: Connection? = null
            var adopted = false
            val created = try {
                val opened = withContext(Dispatchers.IO) {
                    if (!directory.isDirectory && !directory.mkdirs()) throw NoteException.Io()
                    val credentials = if (source == Source.DEVICE) {
                        keys ?: (if (rememberKeys) DeviceKeyStore.load(directory) else null)
                            ?: throw NoteException.InvalidInput()
                    } else {
                        DeviceKeys(TestKeys.APP_KEY, TestKeys.AUTH_KEY_HEX)
                    }
                    if (!credentials.valid()) throw NoteException.InvalidInput()
                    val transport = when (source) {
                        Source.DEVICE -> AndroidTransport(app)
                        Source.LOCAL -> BridgeTransport("mock://local", "")
                        Source.MODEL -> {
                            val endpoint = requireNotNull(host)
                            BridgeTransport(endpoint.url, endpoint.token)
                        }
                        Source.FIRMWARE -> error("Firmware host unavailable")
                    }
                    try {
                        val session = Session(transport, owner.trim(), directory.absolutePath, credentials.appKey, credentials.authKey)
                        try {
                            if (source == Source.DEVICE) {
                                if (rememberKeys) DeviceKeyStore.save(directory, credentials) else DeviceKeyStore.forget(directory)
                            }
                            session.subscribe()
                            Connection(session, transport, directory).also { pending = it }
                        } catch (problem: Exception) {
                            session.close()
                            throw problem
                        }
                    } catch (problem: Exception) {
                        (transport as? BridgeTransport)?.close()
                        throw problem
                    }
                }
                connection = opened
                adopted = true
                opened
            } finally {
                val unused = pending
                if (!adopted && unused != null) {
                    withContext(Dispatchers.IO + NonCancellable) { close(unused) }
                }
            }
            mutable.value = NoteScreenState(
                source = source,
                busy = true,
                snapshot = withContext(Dispatchers.IO) { created.session.snapshot() },
                imported = withContext(Dispatchers.IO) { imports(created.directory) },
            )
            observe(created)
            if (source == Source.LOCAL) {
                val device = onSession { scan(400u).single() }
                val snapshot = onSession { connect(device, bind = !device.bound) }
                mutable.update { it.copy(selected = device, snapshot = snapshot) }
            }
        }
    }

    fun scan() = runOperation {
        val devices = onSession { scan(3_000u) }
        mutable.update { it.copy(devices = devices) }
    }

    fun connect(device: Device, bind: Boolean) = runOperation {
        val snapshot = onSession { connect(device, bind) }
        mutable.update { it.copy(selected = device, snapshot = snapshot, inventory = null) }
    }

    fun reconnect() = updateSession { reconnect() }

    fun disconnect() = updateSession {
        disconnect()
        snapshot()
    }

    fun record(quality: Int) = updateSession { start(quality.toUByte()) }
    fun pause() = updateSession { pause() }
    fun resume() = updateSession { resume() }
    fun stop() = updateSession { stop() }

    fun files() = runOperation {
        val inventory = onSession { inventory() }
        mutable.update { it.copy(inventory = inventory) }
    }

    fun download(recording: Recording, wifi: Boolean) = runOperation(downloadSize = recording.size) {
        val target = requireNotNull(connection)
        val result = onSession { download(recording, wifi) }
        val ogg = result.oggPath
        if (result.verified && ogg != null) {
            val recordings = withContext(Dispatchers.IO) {
                val file = File(ogg).canonicalFile
                if (!inDirectory(target.directory, file) || !file.isFile) throw NoteException.Io()
                val entry = LocalRecording(recording.name, file.absolutePath)
                val all = (imports(target.directory).filter { it.path != entry.path } + entry)
                writeImports(target.directory, all)
                all
            }
            mutable.update { it.copy(imported = recordings) }
        }
        mutable.update { old ->
            old.copy(
                message = if (result.verified) R.string.import_verified else R.string.import_unverified,
            )
        }
    }

    fun cancel() {
        val current = connection ?: return
        viewModelScope.launch(Dispatchers.IO) {
            current.session.cancel()
            (current.transport as? AndroidTransport)?.cancelPendingWifiJoin()
        }
    }

    fun mock(json: String) = runOperation {
        val bridge = connection?.transport as? BridgeTransport ?: return@runOperation
        val response = withContext(Dispatchers.IO) { JSONObject(bridge.control(json)) }
        if (response.has("error")) issue(R.string.test_command_failed)
    }

    fun changeConnection() = runOperation {
        stopPlayback()
        events?.cancel()
        pendingWifiImport = null
        val current = connection
        connection = null
        mutable.value = NoteScreenState(busy = true)
        if (current != null) withContext(Dispatchers.IO) { close(current) }
    }

    fun play(recording: LocalRecording) {
        if (state.value.playing == recording) {
            stopPlayback()
            return
        }
        stopPlayback()
        val next = MediaPlayer()
        player = next
        try {
            next.setDataSource(recording.path)
            next.setOnPreparedListener { if (player === it) it.start() }
            next.setOnCompletionListener { if (player === it) stopPlayback() }
            next.setOnErrorListener { failed, _, _ ->
                if (player === failed) {
                    stopPlayback()
                    issue(R.string.playback_failed)
                }
                true
            }
            next.prepareAsync()
            mutable.update { it.copy(playing = recording) }
        } catch (_: Exception) {
            stopPlayback()
            issue(R.string.playback_failed)
        }
    }

    private fun stopPlayback() {
        player?.release()
        player = null
        mutable.update { it.copy(playing = null) }
    }

    private fun observe(target: Connection) {
        events = viewModelScope.launch {
            while (isActive && connection === target) {
                val snapshot = withContext(Dispatchers.IO) {
                    target.session.nextEvent(200u)?.let { target.session.snapshot() }
                } ?: continue
                if (connection === target) mutable.update { it.copy(snapshot = snapshot) }
            }
        }
    }

    private fun updateSession(action: Session.() -> Snapshot) = runOperation {
        val snapshot = onSession(action)
        mutable.update { it.copy(snapshot = snapshot) }
    }

    private suspend fun <T> onSession(action: Session.() -> T): T {
        val target = requireNotNull(connection)
        return withContext(Dispatchers.IO) { target.session.action() }
    }

    private fun runOperation(downloadSize: ULong? = null, action: suspend () -> Unit) {
        if (state.value.busy) return
        mutable.update { it.copy(busy = true, issue = null, message = null,
            downloading = downloadSize != null, downloadTotal = downloadSize ?: 0u) }
        viewModelScope.launch {
            try {
                commands.withLock { action() }
            } catch (cancelled: CancellationException) {
                throw cancelled
            } catch (error: NoteException) {
                issue(error.label())
            } catch (_: Exception) {
                issue(R.string.local_failure)
            } finally {
                val current = connection
                val finalSnapshot = withContext(Dispatchers.IO) { current?.session?.snapshot() }
                mutable.update { it.copy(busy = false, downloading = false, snapshot = finalSnapshot) }
            }
        }
    }

    private fun directory(source: Source, owner: String): File {
        val identity = MessageDigest.getInstance("SHA-256")
            .digest(owner.toByteArray(Charsets.UTF_8)).joinToString("") { "%02x".format(it) }
        return File(app.filesDir, "notes/${source.name.lowercase()}/$identity")
    }

    private fun imports(directory: File): List<LocalRecording> =
        app.getSharedPreferences("verified-imports", 0).getStringSet(directory.absolutePath, emptySet()).orEmpty()
            .mapNotNull { encoded ->
                runCatching {
                    val entry = JSONObject(encoded)
                    val file = File(entry.getString("path"))
                    if (inDirectory(directory, file) && file.isFile) LocalRecording(entry.getString("title"), file.path)
                    else null
                }.getOrNull()
            }.sortedBy { it.title }

    private fun writeImports(directory: File, entries: List<LocalRecording>) {
        val encoded = entries.map { JSONObject().put("title", it.title).put("path", it.path).toString() }.toSet()
        check(app.getSharedPreferences("verified-imports", 0).edit().putStringSet(directory.absolutePath, encoded).commit())
    }

    private fun inDirectory(directory: File, file: File): Boolean =
        file.canonicalFile.toPath().startsWith(directory.canonicalFile.toPath())

    private fun close(target: Connection) {
        try {
            target.session.unsubscribe()
            target.session.disconnect()
        } finally {
            target.session.close()
            (target.transport as? BridgeTransport)?.close()
        }
    }

    override fun onCleared() {
        stopPlayback()
        events?.cancel()
        val target = connection ?: return
        connection = null
        CoroutineScope(Dispatchers.IO).launch {
            target.session.cancel()
            (target.transport as? AndroidTransport)?.cancelPendingWifiJoin()
            commands.withLock { close(target) }
        }
    }
}

private fun NoteException.label(): Int = when (this) {
    is NoteException.InvalidInput -> R.string.invalid_input
    is NoteException.Permission -> R.string.permission_denied
    is NoteException.Incompatible -> R.string.incompatible
    is NoteException.RejectedKey -> R.string.rejected_key
    is NoteException.NoReply -> R.string.no_reply
    is NoteException.NoAudio -> R.string.no_audio
    is NoteException.Disconnected -> R.string.link_lost
    is NoteException.Busy -> R.string.busy
    is NoteException.Cancelled -> R.string.cancelled
    is NoteException.Changed -> R.string.file_changed
    is NoteException.Corrupt -> R.string.corrupt
    is NoteException.Unverified -> R.string.unverified
    is NoteException.UnknownOutcome -> R.string.unknown_outcome
    is NoteException.Network -> R.string.network_error
    is NoteException.Io -> R.string.local_failure
}
