package dev.h82.note.example.lynx;

import android.content.Context;
import android.os.Environment;
import android.util.Base64;
import com.lynx.jsbridge.LynxMethod;
import com.lynx.jsbridge.LynxModule;
import com.lynx.react.bridge.Callback;
import java.io.File;
import java.io.FileOutputStream;
import java.io.IOException;
import java.util.UUID;
import org.json.JSONObject;

public final class ExampleFiles extends LynxModule {
  public static final String NAME = "ExampleFiles";
  private final Context context;

  public ExampleFiles(Context context) {
    super(context);
    this.context = context.getApplicationContext();
  }

  private String reply(String error, String path) {
    return "{\"error\":" + JSONObject.quote(error) + ",\"path\":" + JSONObject.quote(path) + "}";
  }

  @LynxMethod
  public void save(String name, String base64, Callback callback) {
    try {
      if (!name.matches("[a-zA-Z0-9_-][a-zA-Z0-9_.-]*")) throw new IOException("Invalid file name");
      File folder = context.getExternalFilesDir(Environment.DIRECTORY_DOWNLOADS);
      if (folder == null) throw new IOException("Downloads storage is unavailable");
      File file = new File(folder, UUID.randomUUID() + "-" + name);
      boolean saved = false;
      try {
        try (FileOutputStream output = new FileOutputStream(file)) {
          output.write(Base64.decode(base64, Base64.DEFAULT));
        }
        saved = true;
      } finally {
        if (!saved) file.delete();
      }
      callback.invoke(reply("", file.getAbsolutePath()));
    } catch (Exception error) {
      callback.invoke(reply(error.toString(), ""));
    }
  }
}
