"""Write the remote Swift manifest and archives for the release commit."""

import hashlib
from pathlib import Path
import shutil
import tomllib

version = tomllib.loads(Path("Cargo.toml").read_text())["workspace"]["package"]["version"]
base = f"https://github.com/hyperlapse122/genspark-note/releases/download/v{version}"
manifest = """// swift-tools-version: 6.0
import PackageDescription

let package = Package(
    name: "Note",
    defaultLocalization: "ko",
    platforms: [.iOS(.v17), .macOS(.v14)],
    products: [
        .library(name: "NoteSDK", targets: ["NoteSDK"]),
        .library(name: "NoteTesting", targets: ["NoteTesting"]),
        .library(name: "NoteAudio", targets: ["NoteAudio"]),
        .executable(name: "note-audit", targets: ["note-audit"]),
    ],
    targets: [
"""
for module in ("NoteSDK", "NoteTesting"):
    ffi = module + "FFI"
    archive = Path(shutil.make_archive(f"target/dist/{ffi}", "zip", "apple/Generated", f"{ffi}.xcframework"))
    checksum = hashlib.sha256(archive.read_bytes()).hexdigest()
    dependencies = '"NoteSDK", ' if module == "NoteTesting" else ""
    manifest += f'''        .binaryTarget(name: "{ffi}", url: "{base}/{archive.name}", checksum: "{checksum}"),
        .target(name: "{module}", dependencies: [{dependencies}"{ffi}"], path: "apple/Sources/{module}",
                swiftSettings: [.swiftLanguageMode(.v5)]),
'''
    shutil.copyfile(f"apple/Generated/{module}/{module}.swift", f"apple/Sources/{module}/Bindings.swift")
manifest += """        .target(name: "NoteAudio", path: "apple/Sources/NoteAudio", resources: [.process("Localizable.xcstrings")]),
        .executableTarget(name: "note-audit", dependencies: ["NoteAudio"], path: "apple/Sources/note-audit"),
"""
Path("Package.swift").write_text(manifest + "    ]\n)\n")
