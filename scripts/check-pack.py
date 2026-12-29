#!/usr/bin/env python3
"""Verify the source tree or the mobile artifacts produced by the build scripts."""

import argparse
import json
import os
import plistlib
import re
import stat
import subprocess
import sys
import tomllib
from hashlib import sha256
from io import BytesIO
from pathlib import Path, PurePosixPath
from xml.etree import ElementTree as ET
from zipfile import BadZipFile, ZipFile

sys.dont_write_bytecode = True
from notices import ROOT, check_inventory, native_versions

GROUP = "dev.h82.note"
ABIS = {"arm64-v8a": (2, 183), "armeabi-v7a": (1, 40), "x86_64": (2, 62), "x86": (1, 3)}
TEST_CRATES = {"note-bridge", "note-testing", "note-emulator", "note-firmware"}
CACHES = {".git", ".gradle", ".kotlin", ".build", ".swiftpm", "build", "dist", "node_modules", "__pycache__"}
PRIVATE_SUFFIXES = {
    ".key", ".pem", ".p12", ".pkcs12", ".pfx", ".jks", ".keystore", ".mobileprovision",
    ".bin", ".elf", ".hex", ".img", ".ota", ".uf2", ".dfu", ".rom", ".fw", ".dump",
    ".pcap", ".pcapng", ".wav", ".mp3", ".m4a", ".aac", ".ogg", ".opus", ".flac", ".pcm",
}
PRIVATE_NAME = re.compile(
    r"^(?:\.env(?:[._-].*)?|local\.properties|notesecrets(?:[._-].*)?|"
    r"(?:credentials?|secrets?)(?:[._-].*)?|id_(?:rsa|ed25519)(?:\.pub)?)$",
    re.IGNORECASE,
)
PRIVATE_CONTENT = re.compile(
    rb"-----BEGIN (?:[A-Z0-9 ]+ )?PRIVATE KEY-----\r?\n[A-Za-z0-9+/]{24}|"
    rb"^[ \t]*(?:export[ \t]+)?(?:NOTE_APP_KEY|NOTE_AUTH_AES_KEY_HEX|"
    rb"NOTE_BRIDGE_TOKEN|NOTE_WIFI_PASSWORD)[ \t]*=[ \t]*['\"]?[A-Za-z0-9+/_=-]{12}",
    re.MULTILINE,
)
KOTLIN_ROOT = "dev/h82/note"


def expect(condition, message):
    if not condition:
        raise ValueError(message)


def file_bytes(path):
    expect(path.is_file(), f"Missing {path.relative_to(ROOT)}")
    data = path.read_bytes()
    expect(data, f"Empty file {path.relative_to(ROOT)}")
    return data


def private_path(path, source=False):
    name = path.name.lower()
    if source and name.startswith(".env") and name.endswith((".example", ".sample", ".template")):
        return False
    if PRIVATE_NAME.fullmatch(name) or name.endswith(".pcap.gz"):
        return True
    return path.suffix.lower() in PRIVATE_SUFFIXES or any(
        part.lower() in {"firmware", "recordings", ".local"} for part in path.parts
    )


def check_payload(data, name):
    expect(not PRIVATE_CONTENT.search(data), f"Private material in {name}")


def check_workspace(version):
    metadata = json.loads(subprocess.check_output(
        ["cargo", "metadata", "--locked", "--offline", "--no-deps", "--format-version", "1"], cwd=ROOT,
    ))
    members = {package["name"]: package for package in metadata["packages"]}
    locked = tomllib.loads((ROOT / "Cargo.lock").read_text())["package"]
    locked_members = {(item["name"], item["version"]) for item in locked if "source" not in item}
    expect({(name, version) for name in members} == locked_members,
           "Local package names and versions in Cargo.lock must match the workspace")
    for name, package in members.items():
        expect(package["version"] == version, f"{name} must use workspace version {version}")
        expect(package["license"] == "MIT", f"{name} must declare the project license MIT")

    pending = ["note-sdk"]
    seen = set()
    while pending:
        name = pending.pop()
        if name in seen:
            continue
        seen.add(name)
        for dependency in members[name]["dependencies"]:
            if dependency["kind"] == "dev":
                continue
            dep_name = dependency["name"]
            expect(dep_name not in TEST_CRATES, f"{name} has a production edge to {dep_name}")
            if dep_name in members:
                pending.append(dep_name)
    for name in ("note-bridge", "note-testing"):
        expect(any(dep["kind"] is None and dep["name"] == "note-emulator"
                   for dep in members[name]["dependencies"]), f"{name} must include the emulator as a normal dependency")


def check_source(version):
    expect(b"MIT License" in file_bytes(ROOT / "LICENSE"), "Expected the MIT project license")
    check_workspace(version)
    check_inventory()
    for base, directories, files in os.walk(ROOT):
        parent = Path(base)
        directories[:] = sorted(set(directories) - CACHES)
        if parent == ROOT:
            directories[:] = [name for name in directories if name != "target"]
        for name in sorted(directories + files):
            path = parent / name
            relative = path.relative_to(ROOT)
            if private_path(relative, source=True):
                raise ValueError(f"Private material path in source tree {relative}")
            if not path.is_symlink() and path.is_file() and path.suffix in {
                ".md", ".toml", ".rs", ".swift", ".kt", ".kts", ".sh", ".json",
                ".properties", ".xml", ".yaml", ".yml", ".py", ".ts",
            }:
                check_payload(path.read_bytes(), relative)


def archive_files(archive, label):
    files = set()
    for entry in archive.infolist():
        name = entry.filename
        path = PurePosixPath(name)
        expect(path.parts and not path.is_absolute() and ".." not in path.parts and "\\" not in name,
               f"Unsafe member in {label}: {name}")
        expect(not stat.S_ISLNK(entry.external_attr >> 16), f"Symlink in {label}: {name}")
        expect(not private_path(path), f"Private material path in {label}: {name}")
        if entry.is_dir():
            continue
        expect(name not in files, f"Duplicate member in {label}: {name}")
        files.add(name)
        with archive.open(entry) as payload:
            check_payload(payload.read(), f"{label}/{name}")
    return files


def check_jar(jar, product, bindings, label, extra=()):
    files = archive_files(jar, label)
    suffix = Path(bindings[0]).suffix
    metadata = re.compile(r"META-INF/(?:MANIFEST\.MF|[\w-]+\.kotlin_module|"
                          r"(?:LICENSE|NOTICE)(?:\.[\w-]+)?|THIRD_PARTY_NOTICES\.md)")
    for name in sorted(files - set(extra)):
        expect(metadata.fullmatch(name) or (name.startswith(f"{KOTLIN_ROOT}/") and name.endswith(suffix)),
               f"Unexpected file in {label}: {name}")
    for binding in bindings:
        expect(binding in files and jar.getinfo(binding).file_size > 0, f"Missing {binding} in {label}")
    if product:
        test_namespaces = tuple(
            f"{KOTLIN_ROOT}/{scope}/" for scope in ("bridge", "testing", "emulator", "firmware")
        )
        expect(not any(name.startswith(test_namespaces) for name in files), f"Test Kotlin bindings in {label}")


def check_binary(data, crate, label):
    expect(f"uniffi_note_{crate}".encode() in data, f"Missing {crate} native bindings in {label}")
    if crate in {"bridge", "testing"}:
        expect(b"note_emulator" in data, f"Missing native emulator code in {label}")
    prohibited = ("firmware", "bridge", "testing", "emulator") if crate == "sdk" else ("firmware",)
    for name in prohibited:
        expect(f"note_{name}".encode() not in data, f"Unexpected {name} code in {label}")
    check_payload(data, label)


def check_elf(data, abi, label):
    elf_class, machine = ABIS[abi]
    expect(data[:6] == b"\x7fELF" + bytes((elf_class, 1)) and
           int.from_bytes(data[16:18], "little") == 3 and
           int.from_bytes(data[18:20], "little") == machine, f"Wrong ELF shared library architecture in {label}")


def check_maven(pom, module, artifact, version, extension):
    namespace = "http://maven.apache.org/POM/4.0.0"
    root = ET.fromstring(file_bytes(pom))

    def value(element, tag, default=None):
        return element.findtext(f"{{{namespace}}}{tag}", default)

    expect(tuple(value(root, tag) for tag in ("groupId", "artifactId", "version"))
           == (GROUP, artifact, version), f"Wrong Maven coordinates in {pom.name}")
    expect(value(root, "packaging", "jar") == extension, f"Wrong packaging in {pom.name}")

    jna, kotlin = native_versions()
    dependencies = {
        ("net.java.dev.jna", "jna", jna, extension, "runtime"),
        ("org.jetbrains.kotlin", "kotlin-stdlib", kotlin, "jar", "compile"),
    }
    if artifact == "note-bridge":
        dependencies.add((GROUP, "note-sdk", version, "jar", "compile"))
    actual = [
        (value(dep, "groupId"), value(dep, "artifactId"), value(dep, "version"),
         value(dep, "type", "jar"), value(dep, "scope", "compile"))
        for dep in root.findall(f"{{{namespace}}}dependencies/{{{namespace}}}dependency")
    ]
    expect(set(actual) == dependencies and len(actual) == len(dependencies),
           f"Unexpected Maven dependencies in {pom.name}")

    metadata = json.loads(file_bytes(module))
    component = metadata["component"]
    expect((component["group"], component["module"], component["version"]) == (GROUP, artifact, version),
           f"Wrong Gradle coordinates in {module.name}")
    declared = set()
    contents = set()
    names = {f"{artifact}-{version}.{extension}", f"{artifact}-{version}-sources.jar"}
    for variant in metadata["variants"]:
        for dep in variant.get("dependencies", []):
            coordinates = (dep["group"], dep["module"], dep["version"].get("requires"))
            declared.add(coordinates)
        for entry in variant.get("files", []):
            name = entry["url"]
            expect(name in names and entry["name"] == name, f"Unexpected file reference in {module.name}")
            contents.add(name)
            payload = file_bytes(module.parent / name)
            expect(len(payload) == entry["size"] and sha256(payload).hexdigest() == entry["sha256"],
                   f"{name} differs from its Gradle metadata")
    expect(declared == {dependency[:3] for dependency in dependencies},
           f"Unexpected Gradle dependencies in {module.name}")
    expect(contents == names, f"Missing files in {module.name}")


def check_android(version):
    selected = (os.environ.get("NOTE_ANDROID_ABIS") or " ".join(ABIS)).split()
    expect(selected and set(selected) <= ABIS.keys() and len(selected) == len(set(selected)),
           "Set NOTE_ANDROID_ABIS to the unique ABIs used by scripts/android.sh")
    for artifact, extension, crates in (
        ("note-sdk", "aar", ("sdk",)),
        ("note-bridge", "aar", ("bridge",)),
        ("note-host-testing", "jar", ("sdk", "bridge", "testing")),
    ):
        repository = ROOT / "android/build/maven/dev/h82/note" / artifact / version
        prefix = f"{artifact}-{version}"
        check_maven(repository / f"{prefix}.pom", repository / f"{prefix}.module", artifact, version, extension)
        product = artifact == "note-sdk"
        bindings = [f"{KOTLIN_ROOT}/{crate + '/' if crate != 'sdk' else ''}note_{crate}" for crate in crates]
        sources_path = repository / f"{prefix}-sources.jar"
        with ZipFile(sources_path) as sources:
            check_jar(sources, product, [f"{binding}.kt" for binding in bindings], sources_path.name)
        compiled = [f"{binding.rsplit('/', 1)[0]}/Note_{crate}Kt.class"
                    for crate, binding in zip(crates, bindings)]
        path = repository / f"{prefix}.{extension}"
        with ZipFile(path) as archive:
            if extension == "aar":
                files = archive_files(archive, path.name)
                crate = crates[0]
                libraries = {f"jni/{abi}/libnote_{crate}.so" for abi in selected}
                expect({name for name in files if PurePosixPath(name).parts[0] == "jni"} == libraries,
                       f"Wrong native libraries in {path.name}. Use the build's NOTE_ANDROID_ABIS value.")
                required = {"AndroidManifest.xml", "classes.jar"} | libraries
                optional = {"R.txt", "proguard.txt", "META-INF/com/android/build/gradle/aar-metadata.properties",
                            "META-INF/LICENSE", "META-INF/THIRD_PARTY_NOTICES.md"}
                expect(required <= files <= required | optional, f"Wrong AAR contents in {path.name}")
                with ZipFile(BytesIO(archive.read("classes.jar"))) as classes:
                    check_jar(classes, product, compiled, f"{path.name}/classes.jar")
                for abi in selected:
                    name = f"jni/{abi}/libnote_{crate}.so"
                    data = archive.read(name)
                    check_elf(data, abi, name)
                    check_binary(data, crate, name)
            else:
                native = {name for name in archive.namelist() if PurePosixPath(name).suffix in {".so", ".dylib"}}
                check_jar(archive, product, compiled, path.name, native)
                hosts = {name.split("/")[0] for name in native}
                expect(len(hosts) == 1, f"Expected one JVM build host in {path.name}")
                host = hosts.pop()
                expect(host in {"darwin-aarch64", "darwin-x86-64", "linux-aarch64", "linux-x86-64"},
                       f"Unsupported JVM build host in {path.name}: {host}")
                suffix = "dylib" if host.startswith("darwin-") else "so"
                expect(native == {f"{host}/libnote_{crate}.{suffix}" for crate in crates},
                       f"Wrong host native libraries in {path.name}")
                for crate in crates:
                    name = f"{host}/libnote_{crate}.{suffix}"
                    data = archive.read(name)
                    if suffix == "so":
                        check_elf(data, "arm64-v8a" if host.endswith("aarch64") else "x86_64", name)
                    else:
                        cpu = 0x0100000C if host.endswith("aarch64") else 0x01000007
                        expect(data[:8] == b"\xcf\xfa\xed\xfe" + cpu.to_bytes(4, "little"),
                               f"Wrong Mach-O architecture in {name}")
                    check_binary(data, crate, name)


def check_apple(version):
    for package, crate in (("NoteSDK", "sdk"), ("NoteBridge", "bridge"), ("NoteTesting", "testing")):
        staged = ROOT / "target/apple" / package
        expect(not staged.is_symlink(), f"Symlink in staged {package}")
        files = set()
        for path in sorted(staged.rglob("*")):
            name = path.relative_to(staged).as_posix()
            expect(not path.is_symlink(), f"Symlink in {package}/{name}")
            expect(not private_path(PurePosixPath(name)), f"Private material path in {package}/{name}")
            if path.is_file():
                files.add(name)
        source = ROOT / "apple" / package
        ffi = f"{package}FFI"
        framework = staged / f"{ffi}.xcframework"
        manifest = file_bytes(staged / "Package.swift")
        expect(manifest == file_bytes(source / "Package.swift"), f"Stale {package} Package.swift")
        expect(b".package(" not in manifest or package == "NoteBridge",
               f"Unexpected Swift package dependency in {package}")
        expect(not (package == "NoteSDK" and re.search(rb"Note(?:Bridge|Testing|Emulator|Firmware)", manifest)),
               "Test package dependency in NoteSDK")
        expect(file_bytes(staged / "LICENSE") == file_bytes(ROOT / "LICENSE"), f"Wrong {package} license")
        sources = {f"Sources/{package}/{path.name}": path for path in (source / "Sources" / package).glob("*.swift")}
        for name, path in sorted(sources.items()):
            expect(file_bytes(staged / name) == file_bytes(path), f"Stale {package}/{name}")
        binding = f"Sources/{package}/{package}.swift"
        expect(ffi.encode() in file_bytes(staged / binding), f"Missing generated {package} FFI import")
        info = plistlib.loads(file_bytes(framework / "Info.plist"))

        expected = {("macos", "", ("arm64", "x86_64"))}
        if crate != "testing":
            expected |= {("ios", "", ("arm64",)), ("ios", "simulator", ("arm64", "x86_64"))}
        slices = set()
        allowed = {"Package.swift", "LICENSE", binding, *sources, f"{framework.name}/Info.plist"}
        binaries = set()
        notices = staged / "THIRD_PARTY_NOTICES.md"
        expect(file_bytes(notices) == file_bytes(ROOT / notices.name), f"Stale notices in {package}")
        allowed.add(notices.name)
        for item in info["AvailableLibraries"]:
            archs = tuple(sorted(item["SupportedArchitectures"]))
            platform, variant = item["SupportedPlatform"], item.get("SupportedPlatformVariant", "")
            expect((platform, variant, archs) in expected, f"Wrong XCFramework slices in {package}")
            slices.add((platform, variant, archs))
            identifier = f"{platform}-{'_'.join(archs)}" + (f"-{variant}" if variant else "")
            framework_name = f"{ffi}.framework"
            expect(item["LibraryIdentifier"] == identifier and item["LibraryPath"] == framework_name
                   and item["BinaryPath"] == f"{framework_name}/{ffi}", f"Wrong slice layout in {package}")
            prefix = framework / identifier / framework_name
            library = prefix / ffi
            header = prefix / "Headers" / f"{ffi}.h"
            modulemap = prefix / "Modules/module.modulemap"
            properties = prefix / "Info.plist"
            platform_name = "MacOSX" if platform == "macos" else "iPhoneSimulator" if variant else "iPhoneOS"
            bundle = plistlib.loads(file_bytes(properties))
            expect(bundle["CFBundleExecutable"] == ffi and bundle["CFBundlePackageType"] == "FMWK"
                   and bundle["CFBundleIdentifier"] == f"{GROUP}.{ffi}"
                   and bundle["CFBundleSupportedPlatforms"] == [platform_name],
                   f"Wrong {package} bundle metadata in {identifier}")
            expect(bundle.get("CFBundleShortVersionString") == version,
                   f"Wrong {package} workspace version in {identifier}")
            file_bytes(header)
            expect(f"framework module {ffi}".encode() in file_bytes(modulemap),
                   f"Wrong {package} module map in {identifier}")
            allowed.update(path.relative_to(staged).as_posix() for path in (
                library, header, modulemap, properties,
            ))
            binaries.add(library.relative_to(staged).as_posix())
            data = file_bytes(library)
            check_binary(data, crate, f"{package}/{identifier}")
            actual = subprocess.check_output(["xcrun", "lipo", "-archs", str(library)], text=True).split()
            expect(tuple(sorted(actual)) == archs, f"Wrong {package} architectures in {identifier}")
            target = "1" if platform == "macos" else "7" if variant == "simulator" else "2"
            for arch in archs:
                commands = subprocess.check_output(
                    ["xcrun", "otool", "-arch", arch, "-l", str(library)], text=True,
                )
                targets = set(re.findall(r"cmd LC_BUILD_VERSION\s+cmdsize \d+\s+platform (\w+)", commands))
                expect(targets == {target}, f"Wrong {package} platform in {identifier} ({arch})")
        expect(slices == expected and len(info["AvailableLibraries"]) == len(expected),
               f"Wrong XCFramework slices in {package}")
        for name in sorted(files):
            expect(name in allowed, f"Unexpected file in {package}/{name}")
            if name not in binaries:
                check_payload(file_bytes(staged / name), f"{package}/{name}")


def main():
    parser = argparse.ArgumentParser(description=__doc__, epilog=(
        "Use source before building. For android, use the same NOTE_ANDROID_ABIS "
        "as scripts/android.sh. For apple, first run scripts/apple.sh package."
    ))
    parser.add_argument("mode", choices=("source", "android", "apple"))
    args = parser.parse_args()
    try:
        version = tomllib.loads((ROOT / "Cargo.toml").read_text())["workspace"]["package"]["version"]
        {"source": check_source, "android": check_android, "apple": check_apple}[args.mode](version)
    except (OSError, ValueError, KeyError, TypeError, RuntimeError, ET.ParseError, BadZipFile,
            subprocess.CalledProcessError) as error:
        if isinstance(error, FileNotFoundError) and error.filename and Path(error.filename).is_absolute():
            missing = Path(error.filename)
            if missing.is_relative_to(ROOT):
                error = ValueError(f"Missing {missing.relative_to(ROOT)}")
        print(f"check-pack {args.mode}: {error}", file=sys.stderr)
        if args.mode == "android":
            print("Build local Maven artifacts with scripts/android.sh.", file=sys.stderr)
        elif args.mode == "apple":
            print("Stage the Swift packages with scripts/apple.sh package.", file=sys.stderr)
        return 1
    print(f"check-pack {args.mode} passed for workspace {version}")
    return 0


if __name__ == "__main__":
    sys.exit(main())
