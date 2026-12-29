package dev.h82.note.example

import android.content.Intent
import android.content.pm.ApplicationInfo
import android.net.Uri
import android.os.Bundle
import android.provider.Settings
import androidx.activity.ComponentActivity
import androidx.activity.compose.BackHandler
import androidx.activity.compose.rememberLauncherForActivityResult
import androidx.activity.compose.setContent
import androidx.activity.enableEdgeToEdge
import androidx.activity.result.contract.ActivityResultContracts
import androidx.activity.viewModels
import androidx.annotation.StringRes
import androidx.compose.foundation.isSystemInDarkTheme
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.FlowRow
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.WindowInsets
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.imePadding
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.safeDrawing
import androidx.compose.foundation.layout.widthIn
import androidx.compose.foundation.layout.windowInsetsPadding
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.selection.toggleable
import androidx.compose.foundation.text.KeyboardOptions
import androidx.compose.foundation.verticalScroll
import androidx.compose.material3.Button
import androidx.compose.material3.Checkbox
import androidx.compose.material3.CircularProgressIndicator
import androidx.compose.material3.FilterChip
import androidx.compose.material3.HorizontalDivider
import androidx.compose.material3.LinearProgressIndicator
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.OutlinedButton
import androidx.compose.material3.OutlinedTextField
import androidx.compose.material3.Surface
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.material3.darkColorScheme
import androidx.compose.material3.lightColorScheme
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableIntStateOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.saveable.rememberSaveable
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.semantics.LiveRegionMode
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.semantics.heading
import androidx.compose.ui.semantics.liveRegion
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.text.input.KeyboardType
import androidx.compose.ui.text.input.PasswordVisualTransformation
import androidx.compose.ui.unit.dp
import androidx.lifecycle.compose.collectAsStateWithLifecycle
import dev.h82.note.Recording
import dev.h82.note.android.AndroidTransport
import java.io.File
import java.io.Reader
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.withContext

class MainActivity : ComponentActivity() {
    private val model: NoteModel by viewModels()

    override fun onCreate(savedInstanceState: Bundle?) {
        super.onCreate(savedInstanceState)
        enableEdgeToEdge()
        setContent {
            val state by model.state.collectAsStateWithLifecycle()
            MaterialTheme(colorScheme = if (isSystemInDarkTheme()) DarkPalette else LightPalette) {
                Surface(Modifier.fillMaxSize()) {
                    Box(
                        Modifier.fillMaxSize().windowInsetsPadding(WindowInsets.safeDrawing).imePadding(),
                        contentAlignment = Alignment.TopCenter,
                    ) {
                        Column(
                            Modifier.widthIn(max = 600.dp).fillMaxWidth()
                                .verticalScroll(rememberScrollState()).padding(horizontal = 24.dp, vertical = 20.dp),
                            verticalArrangement = Arrangement.spacedBy(12.dp),
                        ) {
                            Text(stringResource(R.string.app_name), Modifier.semantics { heading() },
                                style = MaterialTheme.typography.headlineLarge)
                            if (state.source == null) {
                                Setup(state, model::open, model::issue)
                            } else {
                                BackHandler(enabled = !state.busy) { model.changeConnection() }
                                Workspace(state, model)
                            }
                            if (state.source == null) state.issue?.let { StatusText(it, error = true) }
                        }
                    }
                }
            }
        }
    }

    override fun onStart() {
        super.onStart()
        model.foreground(true)
    }

    override fun onStop() {
        model.foreground(false)
        super.onStop()
    }
}

private val LightPalette = lightColorScheme(
    primary = Color(0xff196045),
    onPrimary = Color.White,
    primaryContainer = Color(0xffc4ecd7),
    onPrimaryContainer = Color(0xff112f23),
    surface = Color(0xfffafaf4),
    onSurface = Color(0xff18231d),
)
private val DarkPalette = darkColorScheme(
    primary = Color(0xff9cd7b8),
    onPrimary = Color(0xff0b3827),
    primaryContainer = Color(0xff244d3b),
    onPrimaryContainer = Color(0xffcbf0dd),
    surface = Color(0xff141d18),
    onSurface = Color(0xffe0ece2),
)

@Composable
private fun Setup(
    state: NoteScreenState,
    open: (Source, String, DeviceKeys?, Boolean, HostDetails?) -> Unit,
    showIssue: (Int) -> Unit,
) {
    val context = LocalContext.current
    var source by rememberSaveable { mutableStateOf(Source.DEVICE) }
    var owner by rememberSaveable { mutableStateOf("") }
    var rememberKeys by rememberSaveable { mutableStateOf(false) }
    var url by rememberSaveable { mutableStateOf("ws://10.0.2.2:8765/") }
    var appKey by remember { mutableStateOf("") }
    var authKey by remember { mutableStateOf("") }
    var token by remember { mutableStateOf("") }
    var imported by remember { mutableStateOf<HostDetails?>(null) }
    var candidate by remember { mutableStateOf<Uri?>(null) }
    val picker = rememberLauncherForActivityResult(ActivityResultContracts.OpenDocument()) { candidate = it }
    LaunchedEffect(candidate) {
        val selected = candidate ?: return@LaunchedEffect
        val details = withContext(Dispatchers.IO) {
            runCatching {
                val reader = context.contentResolver.openInputStream(selected)?.bufferedReader()
                requireNotNull(reader).use { HostDetails.fromJson(readHostFile(it)) }
            }.getOrNull()
        }
        if (details == null) showIssue(R.string.host_file_error) else imported = details
        candidate = null
    }
    LaunchedEffect(Unit) {
        if (context.applicationInfo.flags and ApplicationInfo.FLAG_DEBUGGABLE == 0) return@LaunchedEffect
        val details = withContext(Dispatchers.IO) {
            val file = File(context.filesDir, "note-bridge.json")
            runCatching { file.bufferedReader().use { HostDetails.fromJson(readHostFile(it)) } }.getOrNull()
        }
        if (details != null && imported == null) {
            imported = details
            if (source == Source.DEVICE) {
                source = Source.MODEL
                if (owner.isBlank()) owner = "demo"
            }
        }
    }

    Button(
        onClick = { open(Source.LOCAL, owner.ifBlank { "demo" }, null, false, null) },
        enabled = !state.busy,
    ) { Text(stringResource(R.string.try_simulator)) }
    Section(R.string.choose_connection)
    FlowRow(horizontalArrangement = Arrangement.spacedBy(8.dp)) {
        listOf(Source.DEVICE, Source.MODEL, Source.FIRMWARE).forEach { choice ->
            FilterChip(
                selected = source == choice,
                onClick = {
                    source = choice
                    if (choice == Source.DEVICE && owner == "demo") owner = ""
                    if (choice != Source.DEVICE && owner.isBlank()) owner = "demo"
                },
                label = { Text(stringResource(choice.label())) },
                enabled = !state.busy,
            )
        }
    }
    if (source == Source.FIRMWARE) {
        StatusText(R.string.firmware_unavailable)
        return
    }
    OutlinedTextField(owner, { owner = it }, Modifier.fillMaxWidth(), enabled = !state.busy,
        label = { Text(stringResource(R.string.owner)) }, singleLine = true)
    if (source == Source.DEVICE) {
        Text(stringResource(R.string.device_setup_help), style = MaterialTheme.typography.bodyMedium)
        SecretField(R.string.device_app_key, appKey, !state.busy) { appKey = it }
        SecretField(R.string.device_auth_key, authKey, !state.busy) { authKey = it }
        LabeledCheckbox(R.string.remember_keys, rememberKeys, !state.busy) { rememberKeys = it }
    } else {
        Text(stringResource(R.string.host_help), style = MaterialTheme.typography.bodyMedium)
        OutlinedButton({ picker.launch(arrayOf("application/json", "text/plain", "application/octet-stream")) },
            enabled = !state.busy) { Text(stringResource(R.string.load_host)) }
        if (imported != null) {
            StatusText(R.string.host_loaded)
            TextButton({ imported = null }, enabled = !state.busy) { Text(stringResource(R.string.enter_host)) }
        } else {
            OutlinedTextField(url, { url = it }, Modifier.fillMaxWidth(), enabled = !state.busy,
                label = { Text(stringResource(R.string.host_url)) }, singleLine = true,
                keyboardOptions = KeyboardOptions(keyboardType = KeyboardType.Uri))
            SecretField(R.string.host_token, token, !state.busy) { token = it }
        }
    }
    Button(
        onClick = {
            val keys = if (source == Source.DEVICE && (appKey.isNotEmpty() || authKey.isNotEmpty())) {
                DeviceKeys(appKey, authKey)
            } else null
            val host = if (source == Source.DEVICE) null else imported ?: runCatching {
                HostDetails.parse(url, token)
            }.getOrNull()
            if (source == Source.DEVICE || host != null) open(source, owner, keys, rememberKeys, host)
            else showIssue(R.string.invalid_host)
        },
        enabled = !state.busy,
    ) { Text(stringResource(R.string.open_session)) }
}

@Composable
private fun Workspace(state: NoteScreenState, model: NoteModel) {
    val context = LocalContext.current
    val source = requireNotNull(state.source)
    val connected = state.snapshot?.connected == true
    val phase = state.snapshot?.phase ?: "idle"
    val idle = phase == "idle"
    var quality by rememberSaveable { mutableIntStateOf(0) }
    var allowRegistration by rememberSaveable { mutableStateOf(false) }
    var requestsWifi by rememberSaveable { mutableStateOf(false) }
    val bluetoothPermissions = rememberLauncherForActivityResult(ActivityResultContracts.RequestMultiplePermissions()) {
        if (AndroidTransport.hasPermissions(context, AndroidTransport.bluetoothPermissions)) model.scan()
        else model.issue(R.string.permission_denied)
    }
    val wifiPermissions = rememberLauncherForActivityResult(ActivityResultContracts.RequestMultiplePermissions()) {
        val file = model.pendingWifiImport
        model.pendingWifiImport = null
        if (!AndroidTransport.hasPermissions(context, AndroidTransport.wifiPermissions)) {
            model.issue(R.string.permission_denied)
        } else if (file != null) {
            model.download(file, true)
        }
    }
    val permissionSettings = rememberLauncherForActivityResult(ActivityResultContracts.StartActivityForResult()) {
        val required = if (requestsWifi) AndroidTransport.wifiPermissions else AndroidTransport.bluetoothPermissions
        if (AndroidTransport.hasPermissions(context, required)) model.permissionsGranted()
    }
    fun download(file: Recording, wifi: Boolean) {
        if (wifi && source == Source.DEVICE &&
            !AndroidTransport.hasPermissions(context, AndroidTransport.wifiPermissions)) {
            requestsWifi = true
            model.pendingWifiImport = file
            wifiPermissions.launch(AndroidTransport.wifiPermissions)
        } else {
            model.download(file, wifi)
        }
    }

    Text(stringResource(source.label()), style = MaterialTheme.typography.titleMedium)
    StatusText(if (connected) R.string.connected else if (state.selected == null) R.string.select_device else R.string.disconnected)
    state.snapshot?.battery?.let { Text(stringResource(R.string.battery, it.toInt())) }
    state.snapshot?.label?.takeIf { it.isNotBlank() }?.let { Text(it, style = MaterialTheme.typography.bodyMedium) }
    state.issue?.let { StatusText(it, error = true) }
    state.message?.let { StatusText(it) }
    if (state.snapshot?.restoreFailed == true) StatusText(R.string.network_restore, error = true)
    if (state.issue == R.string.permission_denied && source == Source.DEVICE) {
        TextButton({
            permissionSettings.launch(
                Intent(Settings.ACTION_APPLICATION_DETAILS_SETTINGS, Uri.fromParts("package", context.packageName, null)),
            )
        }) { Text(stringResource(R.string.permissions_settings)) }
    }
    FlowRow(horizontalArrangement = Arrangement.spacedBy(8.dp)) {
        if (connected) {
            OutlinedButton(model::disconnect, enabled = !state.busy) { Text(stringResource(R.string.disconnect)) }
        } else {
            Button(
                onClick = {
                    if (source != Source.DEVICE || AndroidTransport.hasPermissions(context, AndroidTransport.bluetoothPermissions)) {
                        model.scan()
                    } else {
                        requestsWifi = false
                        bluetoothPermissions.launch(AndroidTransport.bluetoothPermissions)
                    }
                },
                enabled = !state.busy,
            ) { Text(stringResource(R.string.scan)) }
            if (state.selected != null) {
                OutlinedButton(model::reconnect, enabled = !state.busy) { Text(stringResource(R.string.reconnect)) }
            }
        }
        TextButton(model::changeConnection, enabled = !state.busy) { Text(stringResource(R.string.change_connection)) }
    }
    if (!connected) {
        val devices = state.devices
        if (devices?.isEmpty() == true && !state.busy) StatusText(R.string.no_devices)
        if (devices.orEmpty().any { !it.bound }) {
            LabeledCheckbox(R.string.allow_bind, allowRegistration, !state.busy) { allowRegistration = it }
        }
        devices.orEmpty().forEach { device ->
            OutlinedButton(
                {
                    val bind = !device.bound && allowRegistration
                    allowRegistration = false
                    model.connect(device, bind)
                },
                enabled = !state.busy && (device.bound || allowRegistration),
                modifier = Modifier.fillMaxWidth(),
            ) { Text(stringResource(R.string.device_row, device.sku, device.address, device.rssi)) }
        }
    }

    if (state.downloading) {
        val progress = state.snapshot?.progress ?: 0u
        val total = state.downloadTotal
        if (total > 0u) {
            LinearProgressIndicator(progress = { (progress.toDouble() / total.toDouble()).coerceIn(0.0, 1.0).toFloat() },
                modifier = Modifier.fillMaxWidth())
        } else {
            LinearProgressIndicator(Modifier.fillMaxWidth())
        }
        Text(stringResource(R.string.import_progress, progress.toString(), total.toString()))
        OutlinedButton(model::cancel) { Text(stringResource(R.string.cancel_import)) }
    } else if (state.busy) {
        CircularProgressIndicator()
    }

    if (connected || state.selected != null) {
        HorizontalDivider()
        Section(R.string.recording)
        StatusText(phase.label())
        Text(stringResource(R.string.packets, state.snapshot?.packets?.toString() ?: "0"))
        state.snapshot?.file?.let { Text(it, style = MaterialTheme.typography.bodyMedium) }
        FlowRow(horizontalArrangement = Arrangement.spacedBy(8.dp)) {
            (0..2).forEach { option ->
                FilterChip(
                    selected = quality == option,
                    onClick = { quality = option },
                    enabled = connected && idle && !state.busy,
                    label = { Text(stringResource(R.string.quality, option)) },
                )
            }
        }
        FlowRow(horizontalArrangement = Arrangement.spacedBy(8.dp)) {
            val available = connected && !state.busy
            when (phase) {
                "idle" -> Button({ model.record(quality) }, enabled = available) { Text(stringResource(R.string.start)) }
                "recording" -> OutlinedButton(model::pause, enabled = available) { Text(stringResource(R.string.pause)) }
                "paused" -> Button(model::resume, enabled = available) { Text(stringResource(R.string.resume)) }
            }
            if (phase in setOf("recording", "paused", "interrupted")) {
                OutlinedButton(model::stop, enabled = !state.busy) { Text(stringResource(R.string.stop)) }
            }
        }
        if (source.isModel) {
            FlowRow(horizontalArrangement = Arrangement.spacedBy(8.dp)) {
                TextButton(
                    { model.mock(if (idle) """{"press":"start"}""" else """{"press":"stop"}""") },
                    enabled = connected && !state.busy,
                ) { Text(stringResource(if (idle) R.string.mock_start else R.string.mock_stop)) }
                TextButton({ model.mock("""{"dropLink":true}""") }, enabled = connected && !state.busy) {
                    Text(stringResource(R.string.mock_disconnect))
                }
            }
        }

        HorizontalDivider()
        Section(R.string.on_recorder)
        OutlinedButton(model::files, enabled = connected && idle && !state.busy) { Text(stringResource(R.string.refresh_files)) }
        state.inventory?.let { inventory ->
            Text(stringResource(R.string.capacity, inventory.freeKb.toString(), inventory.totalKb.toString()))
            if (inventory.files.isEmpty()) StatusText(R.string.no_recordings)
            inventory.files.forEach { recording ->
                Text(recording.name, style = MaterialTheme.typography.titleSmall)
                Text(stringResource(R.string.file_size, recording.size.toString()), style = MaterialTheme.typography.bodySmall)
                FlowRow(horizontalArrangement = Arrangement.spacedBy(8.dp)) {
                    OutlinedButton({ download(recording, false) }, enabled = connected && idle && !state.busy) {
                        Text(stringResource(R.string.import_ble))
                    }
                    OutlinedButton({ download(recording, true) }, enabled = connected && idle && !state.busy) {
                        Text(stringResource(R.string.import_wifi))
                    }
                }
            }
        }
    }
    if (state.imported.isNotEmpty()) {
        HorizontalDivider()
        Section(R.string.on_phone)
        state.imported.forEach { recording ->
            Text(recording.title, style = MaterialTheme.typography.titleSmall)
            TextButton({ model.play(recording) }) {
                Text(stringResource(if (state.playing == recording) R.string.stop_playback else R.string.play))
            }
        }
    }
}

@Composable
private fun LabeledCheckbox(@StringRes label: Int, checked: Boolean, enabled: Boolean, change: (Boolean) -> Unit) {
    Row(
        modifier = Modifier.fillMaxWidth().toggleable(checked, enabled = enabled, role = Role.Checkbox, onValueChange = change)
            .padding(vertical = 12.dp),
        horizontalArrangement = Arrangement.spacedBy(12.dp),
        verticalAlignment = Alignment.CenterVertically,
    ) {
        Checkbox(checked, onCheckedChange = null, enabled = enabled)
        Text(stringResource(label))
    }
}

@Composable
private fun SecretField(@StringRes label: Int, value: String, enabled: Boolean, change: (String) -> Unit) {
    OutlinedTextField(value, change, Modifier.fillMaxWidth(), enabled = enabled,
        label = { Text(stringResource(label)) }, singleLine = true,
        visualTransformation = PasswordVisualTransformation(),
        keyboardOptions = KeyboardOptions(keyboardType = KeyboardType.Password, autoCorrectEnabled = false))
}

@Composable
private fun Section(@StringRes label: Int) {
    Text(stringResource(label), Modifier.semantics { heading() }, style = MaterialTheme.typography.titleLarge)
}

@Composable
private fun StatusText(@StringRes label: Int, error: Boolean = false) {
    Text(
        stringResource(label),
        Modifier.semantics { liveRegion = LiveRegionMode.Polite },
        color = if (error) MaterialTheme.colorScheme.error else MaterialTheme.colorScheme.onSurface,
    )
}

private fun Source.label() = when (this) {
    Source.DEVICE -> R.string.physical_device
    Source.LOCAL -> R.string.local_model
    Source.MODEL -> R.string.device_model
    Source.FIRMWARE -> R.string.firmware_host
}

private fun String.label() = when (this) {
    "starting" -> R.string.phase_starting
    "recording" -> R.string.phase_recording
    "paused" -> R.string.phase_paused
    "ending" -> R.string.phase_ending
    "interrupted" -> R.string.phase_interrupted
    else -> R.string.phase_idle
}

private fun readHostFile(reader: Reader): String {
    val buffer = CharArray(16_385)
    var size = 0
    while (size < buffer.size) {
        val count = reader.read(buffer, size, buffer.size - size)
        if (count < 0) break
        size += count
    }
    require(size < buffer.size)
    return String(buffer, 0, size)
}
