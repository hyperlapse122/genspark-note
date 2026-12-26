package expo.modules.devicenote

import expo.modules.devicenote.NoteProtocol.Handshake
import org.junit.Assert.assertArrayEquals
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertTrue
import org.junit.Test
import java.nio.file.Files

class NoteProtocolTest {
  private fun scan(last: Byte, flags: Byte = 64): NoteProtocol.Advertisement {
    val data = "602".toByteArray() + byteArrayOf(2, -51, -100, -13, 43, last) +
      "GSPKHW".toByteArray() + byteArrayOf(flags, 0, 0, 0, 0, 24) + "A1NV".toByteArray()
    val record = byteArrayOf(2, 1, 6, (data.size + 1).toByte(), -1) + data
    return checkNotNull(NoteProtocol.advertisement(record, "SecondBrain Note"))
  }

  @Test
  fun storageReadCommandsCannotFormatOrDelete() {
    assertTrue(NoteProtocol.storageRead.matches("*APP#mem#"))
    assertTrue(NoteProtocol.storageRead.matches("*APP#opusfile#0#1#1#0#0#"))
    assertFalse(NoteProtocol.storageRead.matches("*APP#opusfile#0#1#1#1#0#"))
    assertFalse(NoteProtocol.storageRead.matches("*APP#format#"))
  }

  @Test
  fun offlineStopNeedsADisconnectEvenAfterPacketLoss() {
    val loss = "transportLoss" to 123L
    assertTrue(NoteProtocol.allowsOfflineStop(listOf(loss)))
    assertTrue(NoteProtocol.allowsOfflineStop(listOf(loss, "connectionLost" to 0L)))
    assertFalse(NoteProtocol.allowsOfflineStop(listOf("transportLoss" to 0L)))
    assertFalse(NoteProtocol.allowsOfflineStop(listOf("connectionLost" to 0L)))
    for (reason in listOf("unknownOwner", "controlUncertain", "other")) {
      assertFalse(NoteProtocol.allowsOfflineStop(listOf(loss, reason to 124L)))
    }
  }

  @Test
  fun reconnectAcceptsStartAndResumeButNeverPauseOrStopAsALiveFile() {
    assertTrue(NoteProtocol.identifiesLiveRecording(1))
    assertTrue(NoteProtocol.identifiesLiveRecording(3))
    assertFalse(NoteProtocol.identifiesLiveRecording(0))
    assertFalse(NoteProtocol.identifiesLiveRecording(2))
  }

  @Test
  fun obtainsRecordingIdentityOnlyFromAnExactRecordFrame() {
    fun file(frame: String) = NoteProtocol.recordingFile(frame.split('#'))
    assertEquals(
      NoteProtocol.RecordingFile("9fd041.raw", 9, 12_000),
      file("*DEV#record#1#0#1084752896#1#12000#9#9fd041.raw#"),
    )
    assertEquals(null, file("*DEV#record#1#0#1084752896#1#12000#"))
    assertEquals(null, file("*DEV#record#1#0#1084752896#1#12000#9#../other.raw#"))
    assertEquals(null, file("*APP#record#1#0#1084752896#1#12000#9#9fd041.raw#"))
  }

  @Test
  fun storedStereoPacketIsPreservedInAMonoContainer() {
    val directory = Files.createTempDirectory("note-import").toFile()
    try {
      val packet = ByteArray(80) { 0x55 }.also { it[0] = 0xbc.toByte() }
      val writer = NoteAudioWriter(directory, "device", 2, extension = "importing")
      writer.append(packet)
      val output = writer.finish()
      val bytes = output.readBytes()
      assertEquals(1, bytes[37].toInt())
      assertArrayEquals(packet, bytes.takeLast(packet.size).toByteArray())
      assertTrue(output.name.endsWith(".20.opus"))
    } finally {
      directory.deleteRecursively()
    }
  }

  @Test
  fun readsAddressInWireOrderForNotesWithTheSameMark() {
    assertEquals("02:CD:9C:F3:2B:01", scan(1).address)
    assertEquals("02:CD:9C:F3:2B:02", scan(2).address)
  }

  @Test
  fun retriesAppStartWithTheRequestedQualityUntilTheAudioDeadline() {
    val request = NoteProtocol.StartRequest(2)
    assertEquals("*APP#record#1#2#1#", request.command.toString(Charsets.US_ASCII))
    assertEquals(listOf(1_000L, 2_000L, 3_000L, 4_000L), request.retryDelays.toList())
    assertEquals(5_000L, NoteProtocol.START_TIMEOUT_MS)
  }

  @Test
  fun freshNoteRequiresBindingAfterAuthentication() {
    val bound = scan(1, 0).bound
    val appkey = "*DEV#appkey#0#".split('#')
    val approval = "*DEV#bound#0#1#".split('#')
    assertEquals(Handshake.AUTHENTICATING, Handshake.AUTHENTICATING.receive(approval, bound))
    val pending = Handshake.AUTHENTICATING.receive(appkey, bound)
    assertEquals(Handshake.BINDING, pending)
    assertEquals(Handshake.BINDING, pending.receive(appkey, bound))
    assertEquals(Handshake.READY, pending.receive(approval, bound))
    assertEquals(Handshake.REJECTED, pending.receive("*DEV#bound#0#0#".split('#'), bound))
    assertEquals(Handshake.REJECTED, pending.receive("*DEV#bound#1#1#".split('#'), bound))
    assertEquals(Handshake.REJECTED, pending.receive("*DEV#bound#0#".split('#'), bound))
  }

  @Test
  fun boundFlagSkipsBindingButStillRequiresAuthentication() {
    val bound = scan(1, 65).bound
    assertEquals(Handshake.READY, Handshake.AUTHENTICATING.receive("*DEV#appkey#0#".split('#'), bound))
    assertEquals(Handshake.REJECTED, Handshake.AUTHENTICATING.receive("*DEV#appkey#1#".split('#'), bound))
  }
}
