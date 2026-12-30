package dev.h82.note.example

import android.app.Application
import android.media.MediaPlayer
import androidx.test.ext.junit.runners.AndroidJUnit4
import androidx.test.platform.app.InstrumentationRegistry
import dev.h82.note.NoteException
import dev.h82.note.Session
import dev.h82.note.testing.BridgeTransport
import dev.h82.note.testing.TestKeys
import java.io.File
import java.util.zip.CRC32
import org.json.JSONArray
import org.junit.Assert.assertArrayEquals
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertThrows
import org.junit.Assert.assertTrue
import org.junit.Test
import org.junit.runner.RunWith

@RunWith(AndroidJUnit4::class)
class PublishedBridgeTest {
    @Test
    fun localModelImportsAndPreparesVerifiedOggWithoutHost() {
        val context = InstrumentationRegistry.getInstrumentation().targetContext
        val directory = java.nio.file.Files.createTempDirectory(context.cacheDir.toPath(), "note-local-test-").toFile()
        try {
            BridgeTransport("mock://local", "").use { transport ->
                Session(transport, "local-test", directory.absolutePath, TestKeys.APP_KEY, TestKeys.AUTH_KEY_HEX)
                    .use { session ->
                        val recorder = session.scan(400u).single()
                        session.connect(recorder, !recorder.bound)
                        assertEquals("recording", session.start(2u).phase)
                        assertFalse(transport.control("""{"advanceMs":1000}""").contains("\"error\""))
                        session.stop()
                        val file = session.inventory().files.single()
                        val result = session.download(file, true)
                        assertTrue(result.verified)
                        val player = MediaPlayer()
                        try {
                            player.setDataSource(requireNotNull(result.oggPath))
                            player.prepare()
                            assertTrue(player.duration > 0)
                            player.start()
                            assertTrue(player.isPlaying)
                        } finally {
                            player.release()
                        }
                        session.disconnect()
                    }
            }
        } finally {
            directory.deleteRecursively()
        }
    }

    @Test
    fun appKeepsUpWithLiveAudio() {
        val instrumentation = InstrumentationRegistry.getInstrumentation()
        val model = NoteModel(instrumentation.targetContext.applicationContext as Application)
        fun awaitState(ready: (NoteScreenState) -> Boolean): NoteScreenState {
            val deadline = System.nanoTime() + 10_000_000_000
            while (!ready(model.state.value) && System.nanoTime() < deadline) Thread.sleep(20)
            return model.state.value.also { assertTrue(ready(it)) }
        }
        instrumentation.runOnMainSync {
            model.foreground(true)
            model.open(Source.LOCAL, "live-audio-${System.nanoTime()}", null, false, null)
        }
        try {
            awaitState { it.snapshot?.connected == true && !it.busy }
            instrumentation.runOnMainSync { model.record(1) }
            val before = awaitState { it.snapshot?.phase == "recording" && !it.busy }.snapshot!!.packets
            Thread.sleep(3_000)
            val received = model.state.value.snapshot!!.packets - before
            // The recorder sends 50 packets a second.
            assertTrue("Only $received packets in 3 seconds", received >= 100uL)
            instrumentation.runOnMainSync { model.stop() }
            awaitState { it.snapshot?.phase == "idle" && !it.busy }
        } finally {
            instrumentation.runOnMainSync {
                model.foreground(false)
                model.changeConnection()
            }
        }
    }

    @Test
    fun buttonRecordingRecoversAndImportsFromTheSameHost() {
        val context = InstrumentationRegistry.getInstrumentation().targetContext
        val details = HostDetails.fromJson(File(context.filesDir, "note-bridge.json").readText())
        val directory = java.nio.file.Files.createTempDirectory(context.cacheDir.toPath(), "note-android-test-").toFile()
        try {
            BridgeTransport(details.url, details.token).use { control ->
                BridgeTransport(details.url, details.token).use { transport ->
                    Session(transport, "android-test", directory.absolutePath, TestKeys.APP_KEY, TestKeys.AUTH_KEY_HEX)
                        .use { session ->
                            session.subscribe()
                            val scan = session.scan(500u).single()
                            assertTrue(session.connect(scan, !scan.bound).connected)
                            assertFalse(control.control("""{"press":"start"}""").contains("\"error\""))
                            val deadline = System.nanoTime() + 5_000_000_000
                            while (session.snapshot().packets == 0uL && System.nanoTime() < deadline) session.poll(200u)
                            assertTrue(session.snapshot().packets > 0uL)
                            assertFalse(control.control("""{"dropLink":true}""").contains("\"error\""))
                            assertThrows(NoteException.Disconnected::class.java) {
                                repeat(20) { session.poll(150u) }
                            }
                            assertTrue(session.reconnect().connected)
                            assertFalse(control.control("""{"advanceMs":10000}""").contains("\"error\""))
                            assertEquals("idle", session.stop().phase)
                            assertTrue(control.status().contains("\"recording\":null"))
                            val file = session.inventory().files.single()
                            assertTrue(file.size > 8_192u)
                            assertFalse(control.control("""{"faults":{"disconnectWifiAfterPackets":1}}""").contains("\"error\""))
                            val result = session.download(file, true)
                            assertTrue(result.verified)
                            val raw = File(result.rawPath).readBytes()
                            assertEquals(file.size, raw.size.toULong())
                            assertEquals(file.crc, CRC32().apply { update(raw) }.value.toUInt())
                            assertTrue(File(requireNotNull(result.oggPath)).isFile)
                            val events = JSONArray(control.events(0u))
                            val log = (0 until events.length()).map { events.getJSONObject(it) }
                            assertTrue(log.any { it.optString("kind") == "wifi" && it.optBoolean("on") })
                            val requests = log.filter { it.optString("kind") == "command" && it.optBoolean("handled") }
                                .map { it.getString("command").split('#') }
                                .filter { it.first() == "opusfile" }
                                .map { it[3].toInt() }
                            // Probe the BLE width, then resume after one 8,192-byte Wi-Fi packet.
                            assertEquals(listOf(1, 9), requests.take(2))
                            session.unsubscribe()
                            session.disconnect()
                            BridgeTransport(details.url, details.token).use { separate ->
                                val fresh = File(directory, "ble-reference")
                                Session(separate, "android-test", fresh.absolutePath, TestKeys.APP_KEY, TestKeys.AUTH_KEY_HEX)
                                    .use { reference ->
                                        reference.connect(reference.scan(500u).single(), false)
                                        val copy = reference.download(reference.inventory().files.single(), false)
                                        assertTrue(copy.verified)
                                        assertArrayEquals(raw, File(copy.rawPath).readBytes())
                                        reference.disconnect()
                                    }
                            }
                        }
                }
            }
        } finally {
            directory.deleteRecursively()
        }
    }
}
