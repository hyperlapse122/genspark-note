package dev.h82.note.consumer

import android.content.Context
import dev.h82.note.Session
import dev.h82.note.Transport
import dev.h82.note.android.AndroidTransport

object PublishedSdk {
    fun bluetooth(context: Context): Transport = AndroidTransport(context)
    fun session(transport: Transport, directory: String, appKey: String, authKeyHex: String): Session =
        Session(transport, "consumer", directory, appKey, authKeyHex)
}
