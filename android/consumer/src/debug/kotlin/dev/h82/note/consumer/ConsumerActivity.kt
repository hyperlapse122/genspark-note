package dev.h82.note.consumer

import android.app.Activity
import android.os.Bundle
import android.view.Gravity
import android.widget.TextView
import dev.h82.note.testing.BridgeTransport
import dev.h82.note.testing.TestKeys
import java.nio.file.Files
import java.util.concurrent.Executors

class ConsumerActivity : Activity() {
    private val executor = Executors.newSingleThreadExecutor()

    override fun onCreate(savedInstanceState: Bundle?) {
        super.onCreate(savedInstanceState)
        val result = TextView(this).apply {
            text = "Checking the installed Note packages…"
            gravity = Gravity.CENTER
            textSize = 20f
            setPadding(48, 48, 48, 48)
            accessibilityLiveRegion = TextView.ACCESSIBILITY_LIVE_REGION_POLITE
        }
        setContentView(result)
        executor.execute {
            val message = try {
                "Note packages loaded\nVerified recordings: ${verifyImport()}"
            } catch (failure: Exception) {
                "Note package check failed\n" + failure.javaClass.simpleName
            }
            runOnUiThread { if (!isDestroyed) result.text = message }
        }
    }

    private fun verifyImport(): Int {
        val directory = Files.createTempDirectory(cacheDir.toPath(), "consumer").toFile()
        try {
            return BridgeTransport("mock://local", "").use { transport ->
                PublishedSdk.session(transport, directory.absolutePath, TestKeys.APP_KEY, TestKeys.AUTH_KEY_HEX)
                    .use { session ->
                        val note = session.scan(400u).single()
                        session.connect(note, !note.bound)
                        try {
                            session.start(1u)
                            session.stop()
                            session.inventory().files.count { session.download(it, false).verified }
                        } finally {
                            session.disconnect()
                        }
                    }
            }
        } finally {
            directory.deleteRecursively()
        }
    }

    override fun onDestroy() {
        executor.shutdown()
        super.onDestroy()
    }
}
