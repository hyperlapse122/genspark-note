import assert from "node:assert/strict";
import { execFileSync } from "node:child_process";
import { readFileSync } from "node:fs";

const manifest = JSON.parse(readFileSync("package.json", "utf8"));
const [archive] = JSON.parse(execFileSync("npm", ["pack", "--json"], { encoding: "utf8" }));
const paths = new Set(archive.files.map(file => file.path));
for (const path of paths) {
  assert.match(path, /^(LICENSE|README\.md|package\.json|expo-module\.config\.json|dist\/(node\/)?[\w-]+(\.js|\.d\.ts)|android\/(build\.gradle|src\/main\/(AndroidManifest\.xml|java\/expo\/modules\/devicenote\/\w+\.kt))|ios\/(DeviceNote\.podspec|NoteKit\.podspec|\w+\.swift|NoteKit\/Sources\/NoteKit\/\w+\.(swift|xcstrings)))$/);
}
for (const target of Object.values(manifest.exports).flatMap(Object.values)) {
  assert(paths.has(target.slice(2)), target);
}
for (const path of ["LICENSE", "README.md", "expo-module.config.json", "ios/DeviceNote.podspec",
  "ios/NoteKit.podspec", "android/src/main/AndroidManifest.xml"]) assert(paths.has(path), path);
console.log(archive.filename, paths.size, "files", archive.integrity);
