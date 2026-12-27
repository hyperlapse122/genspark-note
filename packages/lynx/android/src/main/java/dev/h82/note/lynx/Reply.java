// Adapted from plaud, copyright 2026 plaud contributors. Apache-2.0. See NOTICE.

package dev.h82.note.lynx;

import com.lynx.react.bridge.Callback;

/** Answers one call from JavaScript. */
final class Reply {
  private final Callback callback;

  Reply(Callback callback) {
    this.callback = callback;
  }

  void succeed(Object value) {
    callback.invoke(NoteBleModule.json("value", value).toString());
  }

  void fail(String error, Integer status) {
    callback.invoke(NoteBleModule.json("error", error, "status", status).toString());
  }
}
