package dev.h82.note.example

import java.net.URI
import org.json.JSONObject

internal class HostDetails(val url: String, val token: String) {
    override fun toString() = "HostDetails"

    companion object {
        fun fromJson(json: String): HostDetails {
            val details = JSONObject(json)
            return parse(details.getString("url"), details.getString("token"))
        }

        fun parse(url: String, token: String): HostDetails {
            val uri = URI(url.trim())
            val host = when (uri.host) {
                "127.0.0.1", "localhost", "::1", "[::1]" -> "10.0.2.2"
                "10.0.2.2" -> uri.host
                else -> throw IllegalArgumentException()
            }
            require(uri.scheme == "ws" && uri.port in 1..65535 &&
                uri.rawPath in setOf("", "/") && uri.rawQuery == null && uri.rawFragment == null &&
                uri.rawUserInfo == null)
            require(token.isNotEmpty() && token.length <= 1024 && token.all { it.code in 33..126 })
            return HostDetails("ws://$host:${uri.port}/", token)
        }
    }
}
