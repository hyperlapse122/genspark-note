// Adapted from plaud, copyright 2026 plaud contributors. Apache-2.0. See NOTICE.

package dev.h82.note.example.lynx;

import android.app.Application;
import com.facebook.drawee.backends.pipeline.Fresco;
import com.lynx.service.http.LynxHttpService;
import com.lynx.service.image.LynxImageService;
import com.lynx.tasm.LynxEnv;
import com.lynx.tasm.service.LynxServiceCenter;
import com.lynx.xelement.XElementBehaviors;
import dev.h82.note.lynx.NoteBleModule;

public final class ExampleApplication extends Application {
  @Override
  public void onCreate() {
    super.onCreate();
    Fresco.initialize(this);
    LynxServiceCenter.inst().registerService(LynxImageService.getInstance());
    LynxServiceCenter.inst().registerService(LynxHttpService.INSTANCE);
    LynxEnv.inst().init(this, null, null, new XElementBehaviors());
    LynxEnv.inst().registerModule(NoteBleModule.NAME, NoteBleModule.class);
    LynxEnv.inst().registerModule(ExampleFiles.NAME, ExampleFiles.class);
  }
}
