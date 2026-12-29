package dev.h82.note.example

import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertThrows
import org.junit.Test

class HostDetailsTest {
    @Test
    fun rewritesHostLoopbackAndHidesToken() {
        val details = HostDetails.parse("ws://127.0.0.1:8765/", "test-only-token")
        assertEquals("ws://10.0.2.2:8765/", details.url)
        assertEquals("test-only-token", details.token)
        assertFalse(details.toString().contains(details.token))
    }

    @Test
    fun refusesRemoteHostsAndSecretsInUrls() {
        listOf(
            "ws://example.com:8765/",
            "ws://user:password@localhost:8765/",
            "ws://localhost:8765/?token=test",
            "ws://localhost:8765/other",
        ).forEach { url ->
            assertThrows(IllegalArgumentException::class.java) { HostDetails.parse(url, "test") }
        }
    }
}
