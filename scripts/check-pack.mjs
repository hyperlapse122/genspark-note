import assert from "node:assert/strict";
import { execFileSync } from "node:child_process";
import { mkdirSync, mkdtempSync, readFileSync, rmSync, symlinkSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join, resolve } from "node:path";

const output = resolve("artifacts");
mkdirSync(output, { recursive: true });
const archives = [];
const sdk = "@hyperlapse122/genspark-note";
const version = JSON.parse(readFileSync("packages/react-native/package.json")).version;
for (const folder of ["packages/protocol", "packages/node", "packages/react-native", "packages/web", "apps/emulator"]) {
  const cwd = resolve(folder);
  const name = JSON.parse(readFileSync(join(cwd, "package.json"))).name;
  execFileSync("pnpm", ["pack", "--pack-destination", output], { cwd });
  const archive = join(output, name.slice(1).replace("/", "-") + "-" + version + ".tgz");
  const manifest = JSON.parse(execFileSync("tar", ["-xOf", archive, "package/package.json"]));
  assert.equal(manifest.name, name);
  assert.equal(manifest.version, version);
  for (const [name, dependency] of Object.entries(manifest.dependencies ?? {})) {
    if (name.startsWith(sdk)) assert.equal(dependency, version);
  }
  const paths = new Set(execFileSync("tar", ["-tf", archive], { encoding: "utf8" })
    .trim().split("\n").map(path => path.replace(/^package\//, "")));
  for (const path of paths) {
    assert(!path.includes("NoteSecrets.generated"), path);
    assert.match(path, /^(LICENSE|README\.md|package\.json|expo-module\.config\.json|dist\/(node\/)?[\w-]+(\.js|\.d\.ts)|android\/(build\.gradle|src\/main\/(AndroidManifest\.xml|java\/expo\/modules\/devicenote\/\w+\.kt))|ios\/(DeviceNote\.podspec|NoteKit\.podspec|\w+\.swift|NoteKit\/Sources\/NoteKit\/\w+\.(swift|xcstrings)))$/);
  }
  for (const target of Object.values(manifest.exports).flatMap(Object.values)) {
    assert(paths.has(target.slice(2)), target);
  }
  for (const path of ["LICENSE", "README.md"]) assert(paths.has(path), path);
  if (name === sdk) {
    for (const path of ["expo-module.config.json", "ios/DeviceNote.podspec",
      "ios/NoteKit.podspec", "android/src/main/AndroidManifest.xml"]) assert(paths.has(path), path);
  }
  archives.push(archive);
  console.log(name, version, paths.size, "files");
}

const cwd = mkdtempSync(join(tmpdir(), "note-consumer-"));
try {
  writeFileSync(join(cwd, "package.json"), '{"private":true,"type":"module"}');
  execFileSync("npm", ["install", "--ignore-scripts", "--no-audit", "--no-fund", ...archives], { cwd });
  symlinkSync(resolve("node_modules/vitest"), join(cwd, "node_modules/vitest"), "junction");
  mkdirSync(join(cwd, "node_modules/expo"));
  writeFileSync(join(cwd, "node_modules/expo/index.js"),
    "exports.requireNativeModule = name => ({ getState: async () => name });");
  writeFileSync(join(cwd, "consumer.test.mjs"), `
    import { expect, test } from "vitest";
    import deviceNote, { deviceNote as named } from "${sdk}";
    import { FakeNote } from "${sdk}/fake-note";
    test("Expo bridge and test transport", async () => {
      expect(deviceNote).toBe(named);
      expect(await deviceNote.getState()).toBe("DeviceNote");
      expect(new FakeNote().link().write).toBeTypeOf("function");
    });
  `);
  execFileSync(process.execPath, [resolve("node_modules/vitest/vitest.mjs"), "run"], { cwd, stdio: "inherit" });
  execFileSync(process.execPath, ["--input-type=module", "-e", `
    import assert from "node:assert/strict";
    import { crc32, createNoteSession } from "${sdk}/node";
    import { noteRequestId } from "${sdk}/sync";
    import { FakeAp } from "${sdk}/fake-wifi";
    import * as protocol from "${sdk}-protocol";
    import * as node from "${sdk}-node";
    import { createNoteSession as webSession, createWebNoteTransport } from "${sdk}-web";
    import { createFakeNoteTransport } from "${sdk}-protocol/fake-note";
    import "${sdk}/device";
    assert.equal(createNoteSession, node.createNoteSession);
    assert.equal(createNoteSession, webSession);
    assert.equal(createWebNoteTransport().adapter(), "missing");
    assert.equal(createFakeNoteTransport().adapter(), "on");
    assert.equal(noteRequestId, protocol.noteRequestId);
    assert.equal(typeof FakeAp, "function");
    assert.equal(crc32(Buffer.from("123456789")), 0xcbf43926);
  `], { cwd, stdio: "inherit" });
  execFileSync(process.execPath, ["--input-type=module", "-e", `
    import assert from "node:assert/strict";
    import { spawn } from "node:child_process";
    import { once } from "node:events";
    import { createNoteSession } from "${sdk}-node";
    import { createBridgeTransport } from "${sdk}-emulator/client";
    import { KEYS } from "${sdk}-protocol/fake-note";
    const { NOTE_APP_KEY, NOTE_AUTH_AES_KEY_HEX, ...env } = process.env;
    const emulator = spawn("node_modules/.bin/note-emulator", ["--port", "0"], { env, stdio: ["ignore", "pipe", "inherit"] });
    try {
      const [line] = await once(emulator.stdout, "data");
      const transport = createBridgeTransport(JSON.parse(line));
      const stop = new AbortController();
      let target;
      await transport.scan(found => { target = found; stop.abort(); }, stop.signal);
      const session = createNoteSession(transport, KEYS);
      await session.connect(target);
      await session.start(1);
      await session.stop();
      assert.equal((await session.storage()).files.length, 1);
      await session.disconnect();
      transport.close();
    } finally {
      emulator.kill();
    }
    const [code] = await once(emulator, "exit");
    assert.equal(code, 0);
  `], { cwd, stdio: "inherit", timeout: 30_000 });
} finally {
  rmSync(cwd, { recursive: true, force: true });
}
