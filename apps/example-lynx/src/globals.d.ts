import type { NoteBleModule } from "@hyperlapse122/genspark-note-lynx";

declare module "@lynx-js/types" {
  interface NativeModules {
    NoteBle?: NoteBleModule;
    ExampleFiles?: {
      save(name: string, base64: string, reply: (json: string) => void): void;
    };
  }
}
