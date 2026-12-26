package expo.modules.devicenote

import java.security.SecureRandom
import java.util.UUID
import javax.crypto.Cipher
import javax.crypto.spec.IvParameterSpec
import javax.crypto.spec.SecretKeySpec

internal object NoteProtocol {
  val service = UUID.fromString("06068d0c-6b97-11ef-b864-0240ac120002")
  val command = UUID.fromString("06068d1c-6b97-11ef-b864-0241ac120002")
  val notify = UUID.fromString("06068d2c-6b97-11ef-b864-0242ac120002")
  val batteryService = UUID.fromString("0000180f-0000-1000-8000-00805f9b34fb")
  val battery = UUID.fromString("00002a19-0000-1000-8000-00805f9b34fb")
  val cccd = UUID.fromString("00002902-0000-1000-8000-00805f9b34fb")
  private val random = SecureRandom()

  data class Advertisement(val address: String, val sku: String, val abilities: Long, val bound: Boolean, val protocolVersion: Int) {
    fun supports(bit: Int) = abilities and (1L shl bit) != 0L
  }

  const val START_TIMEOUT_MS = 5_000L

  data class RecordingFile(val name: String, val serial: Int, val elapsed: Long)

  private val fileName = Regex("[A-Za-z0-9_-]+\\.[A-Za-z0-9]+")

  // Packet loss can remain the first interruption even after the link drops.
  fun allowsOfflineStop(fragments: List<Pair<String, Long>>): Boolean =
    fragments.any { (_, disconnectedAt) -> disconnectedAt > 0 } &&
      fragments.all { (reason, _) -> reason == "connectionLost" || reason == "transportLoss" }

  fun identifiesLiveRecording(action: Int) = action == 1 || action == 3

  fun recordingFile(fields: List<String>): RecordingFile? {
    if (fields.size !in 9..10 || fields[0] != "*DEV" || fields[1] != "record" ||
      (fields.size == 10 && fields[9] != "")
    ) return null
    val elapsed = fields[6].toLongOrNull()?.takeIf { it >= 0 } ?: return null
    val serial = fields[7].toIntOrNull()?.takeIf { it >= 0 } ?: return null
    val name = fields[8].takeIf(fileName::matches) ?: return null
    return RecordingFile(name, serial, elapsed)
  }

  class StartRequest(quality: Int) {
    val command = frame("record", 1, quality, 1)
    val retryDelays = 1_000L until START_TIMEOUT_MS step 1_000L
  }

  enum class Handshake {
    AUTHENTICATING, BINDING, READY, REJECTED;

    fun receive(fields: List<String>, bound: Boolean): Handshake = when {
      this == AUTHENTICATING && fields.getOrNull(1) == "appkey" -> when {
        fields.getOrNull(2) != "0" -> REJECTED
        bound -> READY
        else -> BINDING
      }
      this == BINDING && fields.getOrNull(1) == "bound" ->
        if (fields.getOrNull(2) == "0" && fields.getOrNull(3) == "1") READY else REJECTED
      else -> this
    }
  }

  fun advertisement(record: ByteArray, name: String?): Advertisement? {
    if (name != "SecondBrain Note") return null
    var i = 0
    while (i < record.size) {
      val size = record[i].toInt() and 255
      val end = i + 1 + size
      if (size == 0 || end > record.size) break
      if (size >= 26 && record[i + 1] == 0xff.toByte()) {
        val data = i + 2
        if (String(record, data + 23, 2, Charsets.US_ASCII) == "NV" &&
          (record[data + 20].toInt() and 255) >= 21
        ) {
          val sku = String(record, data, 3, Charsets.US_ASCII)
          val address = (data + 3 until data + 9).joinToString(":") { "%02X".format(record[it]) }
          val abilities = (data + 16 until data + 20).fold(0L) { value, at ->
            (value shl 8) or (record[at].toLong() and 255)
          }
          val bound = record[data + 15].toInt() and 0x40 != 0
          return Advertisement(address, sku, abilities, bound, record[data + 20].toInt() and 255)
        }
      }
      i = end
    }
    return null
  }

  val deleteFile = Regex("""\*APP#delfile#[0-9]+#([A-Za-z0-9_.-]{1,60})#""")
  val storageRead = Regex("""\*APP#(mem|getlist|wifi#[01]|listreq#[012]#[0-9]+|opusfile#[012]#[0-9]+#[0-9]+#0#0)#""")
  val storagePacket = Regex("""^\*DEV#(?:listreq#[0-9]+|opusfile#(?:[0-9]+#){2}[0-9]+)#([0-9]+)#[0-9]+#""")
  val storageDeviceIntent = Regex("""\*DEV#devrec#[0-3]#[0-9]+#(?:[0-9]+#)?""")

  fun frame(command: String, vararg args: Any): ByteArray =
    (listOf("*APP", command) + args).joinToString("#", postfix = "#").toByteArray(Charsets.US_ASCII)

  fun credentialsAvailable(): Boolean =
    BuildConfig.NOTE_APP_KEY.length == 16 && BuildConfig.NOTE_APP_KEY.all { it.code in 32..126 } &&
      BuildConfig.NOTE_AUTH_AES_KEY_HEX.matches(Regex("[a-fA-F0-9]{32}"))

  fun auth(): ByteArray {
    check(credentialsAvailable()) { "Note credentials are missing from this build." }
    val key = BuildConfig.NOTE_AUTH_AES_KEY_HEX.chunked(2).map { it.toInt(16).toByte() }.toByteArray()
    val app = BuildConfig.NOTE_APP_KEY.toByteArray(Charsets.US_ASCII)
    val cipher = Cipher.getInstance("AES/CBC/NoPadding")
    repeat(64) {
      val iv = ByteArray(16).also(random::nextBytes)
      cipher.init(Cipher.ENCRYPT_MODE, SecretKeySpec(key, "AES"), IvParameterSpec(iv))
      val packet = iv + cipher.doFinal(app)
      if (35.toByte() !in packet) return binaryFrame("appkey", packet)
    }
    error("Could not create the Note authentication frame.")
  }

  fun algorithmKey(): ByteArray {
    val key = ByteArray(16)
    do { random.nextBytes(key) } while (35.toByte() in key)
    return binaryFrame("algkey", key)
  }

  private fun binaryFrame(command: String, payload: ByteArray) =
    "*APP#$command#".toByteArray(Charsets.US_ASCII) + payload + 35.toByte()
}
