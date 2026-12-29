package dev.h82.note.consumer

import dev.h82.note.NoteEvent
import dev.h82.note.NoteException
import dev.h82.note.Session
import dev.h82.note.testing.BridgeTransport
import dev.h82.note.testing.TestDevice
import dev.h82.note.testing.TestKeys
import java.nio.file.Files
import java.nio.file.Path
import java.util.concurrent.Executors
import java.util.concurrent.TimeUnit
import java.util.zip.CRC32
import org.junit.Assert.assertArrayEquals
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNotNull
import org.junit.Assert.assertTrue
import org.junit.Assert.assertThrows
import org.junit.Test

class PublishedSdkTest {
    @Test
    fun embeddedModelOpensWithoutHostDetails() {
        val directory = Files.createTempDirectory("note-local-junit-")
        try {
            BridgeTransport("mock://local", "").use { transport ->
                open(transport, "standalone", directory).use { session ->
                    val model = session.scan(300u).single()
                    assertTrue(session.connect(model, !model.bound).connected)
                    assertEquals("recording", session.start(2u).phase)
                    assertEquals("idle", session.stop().phase)
                    assertTrue(session.download(session.inventory().files.single(), true).verified)
                    session.disconnect()
                }
            }
        } finally {
            directory.toFile().deleteRecursively()
        }
    }

    @Test
    fun hostButtonsAndAppCommandsShareSession() = withRecorder { device, transport, directory ->
        val recorder = open(transport, "buttons", directory)
        recorder.use { session ->
            session.subscribe()
            val scan = session.scan(400u).single()
            assertEquals("602", scan.sku)
            assertEquals(24.toUByte(), scan.protocol)
            if (scan.bound) {
                assertTrue(session.connect(scan, false).connected)
            } else {
                assertThrows(NoteException.Permission::class.java) { session.connect(scan, false) }
                assertTrue(session.connect(scan, true).connected)
            }

            device.control("""{"press":"start"}""").assertAccepted()
            val started = pollUntil(session) { it == "recording" }
            assertTrue(started.packets > 0u)
            assertEquals("paused", session.pause().phase)
            assertTrue(device.status().contains("\"paused\":true"))
            assertEquals("recording", session.resume().phase)

            device.control("""{"dropLink":true}""").assertAccepted()
            assertThrows(NoteException.Disconnected::class.java) { session.poll(500u) }
            assertEquals("interrupted", session.snapshot().phase)
            assertTrue(session.reconnect().connected)
            pollUntil(session) { it == "recording" }
            assertEquals("idle", session.stop().phase)
            assertTrue(device.status().contains("\"recording\":null"))

            val events = buildList {
                while (true) add(session.nextEvent(0u) ?: break)
            }
            assertTrue(events.zipWithNext().all { (first, next) -> first.sequence < next.sequence })
            val packets = events.flatMap(NoteEvent::audio)
            assertTrue(packets.isNotEmpty())
            assertTrue(packets.all { it.size == 40 || it.size == 80 })
            session.unsubscribe()
            assertEquals(null, session.nextEvent(0u))
            session.disconnect()
        }
    }

    @Test
    fun wifiDropResumesOverBluetoothAndMatchesBluetoothOnlyDownload() = withRecorder { device, transport, directory ->
        val wifiBytes = open(transport, "wifi", directory).use { session ->
            val scan = session.scan(300u).single()
            session.connect(scan, !scan.bound)
            assertEquals("recording", session.start(2u).phase)
            device.control("""{"advanceMs":4500}""").assertAccepted()
            session.stop()
            val file = session.inventory().files.single()
            assertTrue(file.size > 8_192u)
            device.control("""{"faults":{"disconnectWifiAfterPackets":1}}""").assertAccepted()
            val result = session.download(file, true)
            assertTrue(result.verified)
            assertFalse(result.restoreFailed)
            assertTrue(device.status().contains("\"wifi\":false"))
            val requests = Regex("opusfile#0#0#([0-9]+)#0#0").findAll(transport.events(0u))
            assertEquals(listOf(1, 9), requests.take(2).map { it.groupValues[1].toInt() }.toList())
            val raw = Files.readAllBytes(Path.of(result.rawPath))
            assertEquals(file.size, raw.size.toULong())
            assertNotNull(file.crc)
            assertEquals(file.crc, CRC32().apply { update(raw) }.value.toUInt())
            val ogg = Files.readAllBytes(Path.of(requireNotNull(result.oggPath)))
            assertEquals("OggS", ogg.copyOf(4).toString(Charsets.US_ASCII))
            session.disconnect()
            raw
        }
        open(transport, "ble", directory).use { session ->
            val scan = session.scan(300u).single()
            session.connect(scan, !scan.bound)
            val result = session.download(session.inventory().files.single(), false)
            assertTrue(result.verified)
            assertArrayEquals(wifiBytes, Files.readAllBytes(Path.of(result.rawPath)))
            session.disconnect()
        }
    }

    @Test
    fun cancelOnAnotherThreadAndRetryTheSameFile() = withRecorder { device, transport, directory ->
        open(transport, "cancel", directory).use { session ->
            session.subscribe()
            val recorder = session.scan(300u).single()
            session.connect(recorder, !recorder.bound)
            session.start(2u)
            device.control("""{"advanceMs":4500}""").assertAccepted()
            session.stop()
            val file = session.inventory().files.single()
            assertTrue(file.size > 8_192u)
            device.control("""{"faults":{"stallWifiAfterPackets":1}}""").assertAccepted()
            val worker = Executors.newSingleThreadExecutor()
            try {
                val downloading = worker.submit<NoteException?> {
                    try {
                        session.download(file, true)
                        null
                    } catch (error: NoteException) {
                        error
                    }
                }
                val deadline = System.nanoTime() + 5_000_000_000
                var checkpoint = 0uL
                while (checkpoint == 0uL && System.nanoTime() < deadline) {
                    checkpoint = session.nextEvent(200u)?.snapshot?.progress ?: 0uL
                }
                assertTrue(checkpoint in 1uL until file.size)
                session.cancel()
                assertTrue(downloading.get(10, TimeUnit.SECONDS) is NoteException.Cancelled)
                if (!session.snapshot().connected) session.reconnect()
                val resumed = session.download(file, false)
                assertTrue(resumed.verified)
                val bytes = Files.readAllBytes(Path.of(resumed.rawPath))
                assertEquals(file.crc, CRC32().apply { update(bytes) }.value.toUInt())
            } finally {
                session.cancel()
                worker.shutdown()
                assertTrue(worker.awaitTermination(10, TimeUnit.SECONDS))
                session.unsubscribe()
                session.disconnect()
            }
        }
    }

    @Test
    fun unauthorizedBridgeAndRejectedDeviceKeyAreDistinct() = withRecorder { device, transport, directory ->
        BridgeTransport(device.url(), "invalid").use { denied ->
            assertThrows(NoteException.Disconnected::class.java) { denied.scan(100u) }
            assertTrue(denied.events(0u).contains("\"error\""))
        }
        Session(transport, "wrong-key", directory.toString(), "fedcba9876543210", TestKeys.AUTH_KEY_HEX).use { session ->
            val scan = session.scan(300u).single()
            assertThrows(NoteException.RejectedKey::class.java) { session.connect(scan, !scan.bound) }
        }
        open(transport, "right-key", directory).use { session ->
            val scan = session.scan(300u).single()
            assertTrue(session.connect(scan, !scan.bound).connected)
            session.disconnect()
        }
    }

    private fun open(transport: BridgeTransport, owner: String, directory: Path) =
        Session(transport, owner, directory.toString(), TestKeys.APP_KEY, TestKeys.AUTH_KEY_HEX)

    private fun pollUntil(session: Session, ready: (String) -> Boolean): dev.h82.note.Snapshot {
        val deadline = System.nanoTime() + 5_000_000_000
        while (System.nanoTime() < deadline) {
            val snapshot = session.poll(200u)
            if (ready(snapshot.phase) && snapshot.packets > 0u) return snapshot
        }
        throw AssertionError("The expected recording state did not arrive.")
    }

    private fun String.assertAccepted() {
        assertFalse("The test recorder rejected a control action", contains("\"error\""))
    }

    private fun withRecorder(action: (TestDevice, BridgeTransport, Path) -> Unit) {
        val directory = Files.createTempDirectory("note-junit-")
        try {
            TestDevice().use { device ->
                try {
                    BridgeTransport(device.url(), device.token()).use { action(device, it, directory) }
                } finally {
                    device.shutdown()
                }
            }
        } finally {
            directory.toFile().deleteRecursively()
        }
    }
}
