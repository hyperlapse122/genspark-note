package expo.modules.devicenote

import java.io.ByteArrayOutputStream
import java.io.File
import java.io.RandomAccessFile
import java.nio.ByteBuffer
import java.nio.ByteOrder
import java.util.UUID

internal class NoteStream {
  private val buffer = ByteArrayOutputStream()
  private var total = 0
  private var frameSize = 0
  val isAssembling: Boolean get() = total > 0

  fun reset() {
    total = 0
    buffer.reset()
  }

  fun accept(bytes: ByteArray, header: Boolean): List<ByteArray> {
    var payload = bytes
    if (header) {
      reset()
      val prefix = "*DEV#stream#".length
      val endTotal = bytes.indexOfHash(prefix)
      val endFrame = bytes.indexOfHash(endTotal + 1)
      require(endTotal >= prefix && endFrame > endTotal) { "Malformed Note stream header." }
      total = String(bytes, prefix, endTotal - prefix, Charsets.US_ASCII).toIntOrNull() ?: 0
      frameSize = String(bytes, endTotal + 1, endFrame - endTotal - 1, Charsets.US_ASCII).toIntOrNull() ?: 0
      if (total !in 1..1_048_576 || frameSize !in 1..1275 || total % frameSize != 0) {
        reset()
        error("Invalid Note stream lengths.")
      }
      payload = bytes.copyOfRange(endFrame + 1, minOf(bytes.size, endFrame + 1 + total))
    }
    if (total == 0) return emptyList()
    if (buffer.size() + payload.size > total) {
      reset()
      error("Note stream overflow.")
    }
    buffer.write(payload)
    if (buffer.size() != total) return emptyList()
    val burst = buffer.toByteArray()
    reset()
    return burst.indices.step(frameSize).map { burst.copyOfRange(it, it + frameSize) }
  }

  private fun ByteArray.indexOfHash(start: Int) = (start until size).firstOrNull { this[it] == 35.toByte() } ?: -1
}

internal class NoteAudioWriter(
  directory: File,
  origin: String,
  quality: Int,
  extension: String = "partial",
  token: String = UUID.randomUUID().toString(),
) {
  val file = File(directory, "$token.$origin.$extension")
  private val output: RandomAccessFile
  private val pending = mutableListOf<ByteArray>()
  private var pendingSamples = 0
  private var pendingSegments = 0
  private var samples = 0L
  private var sequence = 0

  init {
    directory.mkdirs()
    output = RandomAccessFile(file, "rw")
    try {
      val head = littleEndian(19).put("OpusHead".toByteArray()).put(1).put(1).putShort(0)
        .putInt(intArrayOf(8000, 16000, 32000)[quality]).putShort(0).put(0).array()
      val vendor = "Note SDK v1".toByteArray()
      val tags = littleEndian(16 + vendor.size).put("OpusTags".toByteArray()).putInt(vendor.size)
        .put(vendor).putInt(0).array()
      output.write(page(listOf(head), 2, 0, sequence++))
      output.write(page(listOf(tags), 0, 0, sequence++))
    } catch (error: Exception) {
      output.close()
      if (extension == "importing") file.delete()
      throw error
    }
  }

  fun append(packet: ByteArray) {
    val packetSamples = packetSamples(packet)
    val segments = packet.size / 255 + 1
    if (pendingSegments + segments > 255) flush(0)
    pending.add(packet)
    pendingSegments += segments
    pendingSamples += packetSamples
    if (pendingSamples >= 48000) flush(0)
  }

  fun finish(): File {
    output.use { flush(4) }
    return finalize(file, samples / 48)
  }

  fun abandon() {
    output.close()
  }

  private fun flush(flags: Int) {
    val granule = samples + pendingSamples
    output.write(page(pending, flags, granule, sequence))
    output.fd.sync()
    samples = granule
    sequence++
    pending.clear()
    pendingSegments = 0
    pendingSamples = 0
  }

  companion object {
    private fun littleEndian(size: Int) = ByteBuffer.allocate(size).order(ByteOrder.LITTLE_ENDIAN)

    private val crcTable = IntArray(256) { index ->
      var crc = index shl 24
      repeat(8) { crc = (crc shl 1) xor if (crc < 0) 0x04c11db7 else 0 }
      crc
    }

    private fun checksum(bytes: ByteArray) =
      bytes.fold(0) { crc, byte -> (crc shl 8) xor crcTable[(crc ushr 24) xor (byte.toInt() and 0xff)] }

    private fun packetSamples(packet: ByteArray): Int {
      val toc = packet.first().toInt() and 0xff
      val config = toc ushr 3
      val tenthsMs = when (config) {
        in 0..11 -> intArrayOf(100, 200, 400, 600)[config % 4]
        in 12..15 -> if (config % 2 == 0) 100 else 200
        else -> intArrayOf(25, 50, 100, 200)[config % 4]
      }
      val frames = when (toc and 3) {
        0 -> 1
        3 -> packet[1].toInt() and 0x3f
        else -> 2
      }
      require(frames > 0 && tenthsMs * frames <= 1200) { "Invalid Opus packet duration." }
      return tenthsMs * frames * 48 / 10
    }

    private fun page(packets: List<ByteArray>, flags: Int, granule: Long, sequence: Int): ByteArray {
      val segments = packets.sumOf { it.size / 255 + 1 }
      val page = littleEndian(27 + segments + packets.sumOf { it.size })
        .put("OggS".toByteArray()).put(0).put(flags.toByte()).putLong(granule).putInt(1)
        .putInt(sequence).putInt(0).put(segments.toByte())
      for (packet in packets) {
        repeat(packet.size / 255) { page.put(255.toByte()) }
        page.put((packet.size % 255).toByte())
      }
      packets.forEach { page.put(it) }
      page.putInt(22, checksum(page.array()))
      return page.array()
    }

    private fun finalize(file: File, duration: Long): File {
      val result = File(file.parentFile, "${file.nameWithoutExtension}.$duration.opus")
      check(file.renameTo(result)) { "Could not finalize Note recording." }
      return result
    }

    fun recover(file: File): File? {
      val ended = file.lastModified()
      val duration = RandomAccessFile(file, "rw").use { input ->
        var lastGood = 0L
        var granule = 0L
        var sequence = 0
        var eos = false
        while (input.length() - input.filePointer >= 27) {
          val header = ByteArray(27).also(input::readFully)
          if (!header.copyOfRange(0, 5).contentEquals(byteArrayOf(79, 103, 103, 83, 0))) break
          val count = header[26].toInt() and 0xff
          if (input.length() - input.filePointer < count) break
          val lacing = ByteArray(count).also(input::readFully)
          val bodyLength = lacing.sumOf { it.toInt() and 0xff }
          if (input.length() - input.filePointer < bodyLength) break
          val body = ByteArray(bodyLength).also(input::readFully)
          val fields = ByteBuffer.wrap(header).order(ByteOrder.LITTLE_ENDIAN)
          val stored = fields.getInt(22)
          fields.putInt(22, 0)
          if (checksum(header + lacing + body) != stored) break
          granule = fields.getLong(6)
          sequence = fields.getInt(18) + 1
          eos = header[5].toInt() and 4 != 0
          lastGood = input.filePointer
          if (eos) break
        }
        if (granule <= 0) return null
        input.setLength(lastGood)
        if (!eos) {
          input.seek(lastGood)
          input.write(page(emptyList(), 4, granule, sequence))
        }
        input.fd.sync()
        granule / 48
      }
      return finalize(file, duration).also { it.setLastModified(ended) }
    }
  }
}
