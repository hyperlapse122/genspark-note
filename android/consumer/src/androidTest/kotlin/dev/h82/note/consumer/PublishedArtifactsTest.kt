package dev.h82.note.consumer

import androidx.test.ext.junit.runners.AndroidJUnit4
import androidx.test.platform.app.InstrumentationRegistry
import dev.h82.note.testing.BridgeTransport
import dev.h82.note.testing.TestKeys
import java.nio.file.Files
import org.junit.Assert.assertEquals
import org.junit.Assert.assertNotNull
import org.junit.Assert.assertTrue
import org.junit.Test
import org.junit.runner.RunWith

@RunWith(AndroidJUnit4::class)
class PublishedArtifactsTest {
    @Test
    fun consumesThePublishedSdkAndTestAars() {
        val context = InstrumentationRegistry.getInstrumentation().targetContext
        val directory = Files.createTempDirectory(context.cacheDir.toPath(), "consumer").toFile()
        try {
            BridgeTransport("mock://local", "").use { transport ->
                PublishedSdk.session(transport, directory.absolutePath, TestKeys.APP_KEY, TestKeys.AUTH_KEY_HEX)
                    .use { session ->
                        val note = session.scan(400u).single()
                        assertTrue(session.connect(note, !note.bound).connected)
                        assertEquals("recording", session.start(1u).phase)
                        assertEquals("idle", session.stop().phase)
                        assertTrue(session.download(session.inventory().files.single(), false).verified)
                        session.disconnect()
                    }
            }
            assertNotNull(PublishedSdk.bluetooth(context))
        } finally {
            directory.deleteRecursively()
        }
    }
}
