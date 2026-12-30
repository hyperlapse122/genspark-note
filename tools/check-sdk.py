#!/usr/bin/env python3
"""Check public SDK dependencies and locally built packages."""

import argparse
from hashlib import sha256
from io import BytesIO
import json
from pathlib import Path, PurePosixPath
import plistlib
import re
import subprocess
import sys
import tomllib
from xml.etree import ElementTree
import zipfile

sys.dont_write_bytecode = True
from notices import ROOT, check_inventory, native_versions

GROUP = "dev.h82.note"
KOTLIN = GROUP.replace(".", "/")
MAVEN = ROOT / "android/build/maven" / KOTLIN
VERSION = tomllib.loads((ROOT / "Cargo.toml").read_text())["workspace"]["package"]["version"]
LICENSE = "Apache-2.0"
TEST_CRATES = {"note-emulator", "note-firmware", "note-host", "note-testing"}
ABIS = {"arm64-v8a", "armeabi-v7a", "x86", "x86_64"}
MAVEN_PACKAGES = {
    "note-sdk": ("aar", ("sdk",)),
    "note-testing": ("aar", ("testing",)),
    "note-host-testing": ("jar", ("sdk", "testing", "host")),
}
# Code of these crates must not reach the library of the named crate.
EXCLUDED_CODE = {
    "sdk": ("emulator", "firmware", "host", "testing"),
    "testing": ("firmware", "host"),
    "host": ("firmware",),
}
JAR_METADATA = re.compile(
    r"META-INF/(?:MANIFEST\.MF|[\w-]+\.kotlin_module|(?:LICENSE|NOTICE)(?:\.[\w-]+)?|THIRD_PARTY_NOTICES\.md)"
)


def expect(condition, message):
    if not condition:
        sys.exit(message)


def check_dependencies():
    metadata = json.loads(subprocess.check_output(
        ["cargo", "metadata", "--locked", "--no-deps", "--format-version", "1"], cwd=ROOT,
    ))
    members = {package["name"]: package for package in metadata["packages"]}
    for name, package in members.items():
        expect(package["version"] == VERSION, f"{name} must use the workspace version {VERSION}.")
        expect(package["license"] == LICENSE, f"{name} must declare the project license {LICENSE}.")
    for name in ("note-host", "note-testing"):
        expect(any(item["kind"] is None and item["name"] == "note-emulator"
                   for item in members[name]["dependencies"]), f"{name} must include the emulator.")
    tree = subprocess.check_output(
        ["cargo", "tree", "--locked", "-p", "note-sdk", "--target", "all", "--edges", "normal,build",
         "--prefix", "none"], cwd=ROOT, text=True,
    )
    crates = {line.split()[0] for line in tree.splitlines() if line}
    expect("note-sdk" in crates and not TEST_CRATES & crates,
           f"Unexpected SDK dependencies: {sorted(TEST_CRATES & crates)}")
    print("The public SDK dependency tree excludes the emulator, host, firmware and test packages.", flush=True)
    try:
        check_inventory()
    except ValueError as error:
        sys.exit(str(error))


def check_library(data, crate, label):
    expect(f"uniffi_note_{crate}".encode() in data, f"Missing {crate} bindings in {label}")
    expect(crate == "sdk" or b"note_emulator" in data, f"Missing emulator code in {label}")
    for name in EXCLUDED_CODE[crate]:
        expect(f"note_{name}".encode() not in data, f"Unexpected {name} code in {label}")


def check_jar(archive, crates, suffix, label, native=()):
    files = {name for name in archive.namelist() if not name.endswith("/")} - set(native)
    for name in sorted(files):
        expect(JAR_METADATA.fullmatch(name) or (name.startswith(KOTLIN + "/") and name.endswith(suffix)),
               f"Unexpected file in {label}: {name}")
    for crate in crates:
        folder = KOTLIN if crate == "sdk" else f"{KOTLIN}/{crate}"
        binding = f"note_{crate}.kt" if suffix == ".kt" else f"Note_{crate}Kt.class"
        expect(f"{folder}/{binding}" in files, f"Missing {crate} bindings in {label}")
    if crates == ("sdk",):
        scopes = tuple(f"{KOTLIN}/{name}/" for name in EXCLUDED_CODE["sdk"])
        expect(not any(name.startswith(scopes) for name in files), f"Test bindings in {label}")


def check_aar(path, crate):
    with zipfile.ZipFile(path) as archive:
        native = {name for name in archive.namelist() if name.startswith("jni/") and not name.endswith("/")}
        expect(native == {f"jni/{abi}/libnote_{crate}.so" for abi in ABIS}
               and "classes.jar" in archive.namelist(), f"Unexpected AAR layout in {path.name}")
        with zipfile.ZipFile(BytesIO(archive.read("classes.jar"))) as classes:
            check_jar(classes, (crate,), ".class", f"{path.name}/classes.jar")
        for name in sorted(native):
            check_library(archive.read(name), crate, name)


def check_host_jar(path, crates):
    with zipfile.ZipFile(path) as archive:
        native = {name for name in archive.namelist() if name.endswith((".dylib", ".so"))}
        hosts = {PurePosixPath(name).parts[0] for name in native}
        expect(len(hosts) == 1, f"Expected one JVM build host in {path.name}")
        host = hosts.pop()
        extension = "dylib" if host.startswith("darwin-") else "so"
        expect(native == {f"{host}/libnote_{crate}.{extension}" for crate in crates},
               f"Unexpected native libraries in {path.name}")
        check_jar(archive, crates, ".class", path.name, native)
        for crate in crates:
            check_library(archive.read(f"{host}/libnote_{crate}.{extension}"), crate, f"{path.name}/{crate}")


def maven_packages():
    for artifact, (extension, crates) in MAVEN_PACKAGES.items():
        folder = MAVEN / artifact / VERSION
        package = folder / f"{artifact}-{VERSION}.{extension}"
        sources = folder / f"{artifact}-{VERSION}-sources.jar"
        for path in (package, sources):
            expect(path.is_file(), f"Missing {path.relative_to(ROOT)}. Run tools/check-android.sh first.")
        if extension == "aar":
            check_aar(package, crates[0])
        else:
            check_host_jar(package, crates)
        with zipfile.ZipFile(sources) as archive:
            check_jar(archive, crates, ".kt", sources.name)
        yield package
        yield sources


def check_coordinates(artifact, extension):
    prefix = MAVEN / artifact / VERSION / f"{artifact}-{VERSION}"
    namespace = "{http://maven.apache.org/POM/4.0.0}"
    pom = ElementTree.parse(f"{prefix}.pom").getroot()

    def value(element, tag, default=None):
        return element.findtext(namespace + tag, default)

    expect([value(pom, tag) for tag in ("groupId", "artifactId", "version")] == [GROUP, artifact, VERSION]
           and value(pom, "packaging", "jar") == extension, f"Wrong Maven coordinates in {artifact}")
    jna, kotlin = native_versions()
    # An Android app gets the JNA native library only from the AAR of JNA.
    dependencies = {("net.java.dev.jna", "jna", jna, extension, "runtime"),
                    ("org.jetbrains.kotlin", "kotlin-stdlib", kotlin, "jar", "compile")}
    if artifact == "note-testing":
        dependencies.add((GROUP, "note-sdk", VERSION, "jar", "compile"))
    declared = {(*(value(item, tag) for tag in ("groupId", "artifactId", "version")),
                 value(item, "type", "jar"), value(item, "scope", "compile"))
                for item in pom.findall(f"{namespace}dependencies/{namespace}dependency")}
    expect(declared == dependencies, f"Unexpected Maven dependencies in {artifact}")

    module = json.loads(Path(f"{prefix}.module").read_text())
    component = module["component"]
    expect([component[key] for key in ("group", "module", "version")] == [GROUP, artifact, VERSION],
           f"Wrong Gradle coordinates in {artifact}")
    declared = {(item["group"], item["module"], item["version"].get("requires"))
                for variant in module["variants"] for item in variant.get("dependencies", [])}
    expect(declared == {item[:3] for item in dependencies}, f"Unexpected Gradle dependencies in {artifact}")
    names = {f"{artifact}-{VERSION}.{extension}", f"{artifact}-{VERSION}-sources.jar"}
    files = {item["url"]: item["sha256"] for variant in module["variants"] for item in variant.get("files", [])}
    expect(files.keys() == names, f"Unexpected files in the Gradle metadata of {artifact}")
    for name, digest in files.items():
        expect(sha256((prefix.parent / name).read_bytes()).hexdigest() == digest,
               f"{name} differs from its Gradle metadata")
    return {prefix.parent / name for name in names}


def check_maven_metadata():
    allowed_extensions = {".aar", ".jar", ".module", ".pom", ".xml", ".md5", ".sha1", ".sha256", ".sha512"}
    expected = set()
    for artifact, (extension, _) in MAVEN_PACKAGES.items():
        expected |= check_coordinates(artifact, extension)
    found = set()
    for file in sorted(MAVEN.rglob("*")):
        expect(not file.is_symlink(), "The Maven repository must not contain symbolic links.")
        if not file.is_file():
            continue
        expect(file.suffix in allowed_extensions, "The Maven repository contains an unexpected file type.")
        if file.suffix in {".aar", ".jar"}:
            expect(file in expected, "The Maven repository contains an unexpected archive.")
            found.add(file)
        else:
            data = str(file.relative_to(MAVEN)).encode() + b"\n" + file.read_bytes()
            subprocess.run([sys.executable, ROOT / "scripts/public-check.py", "--text"],
                           input=data, check=True, stdout=subprocess.DEVNULL)
    expect(found == expected, "The Maven repository is missing an expected archive.")
    print("Maven metadata passed the public content check.", flush=True)


def check_slice(library, item, label):
    platform = "1" if item["SupportedPlatform"] == "macos" else "7" if "SupportedPlatformVariant" in item else "2"
    archs = sorted(item["SupportedArchitectures"])
    actual = subprocess.check_output(["xcrun", "lipo", "-archs", library], text=True).split()
    expect(sorted(actual) == archs, f"Wrong architectures in {label}")
    for arch in archs:
        commands = subprocess.check_output(["xcrun", "otool", "-arch", arch, "-l", library], text=True)
        # Objects from C sources can use the older version command, so this checks only the objects that name a platform.
        platforms = set(re.findall(r"cmd LC_BUILD_VERSION\s+cmdsize \d+\s+platform (\w+)", commands))
        expect(platforms == {platform}, f"Wrong platform in {label} ({arch})")


def inspect_framework(framework, module, crate, mobile):
    library = f"libnote_{crate}.a"
    expect(framework.is_dir(), f"Missing {framework.relative_to(ROOT)}. Run tools/bindings.py apple first.")
    info = plistlib.loads((framework / "Info.plist").read_bytes())
    platforms = {(item["SupportedPlatform"], item.get("SupportedPlatformVariant")):
                 set(item["SupportedArchitectures"]) for item in info["AvailableLibraries"]}
    expect({"arm64", "x86_64"} <= platforms.get(("macos", None), set()),
           f"Missing macOS architectures in {framework.name}. Run rustup target add x86_64-apple-darwin.")
    expect(not mobile or ("arm64" in platforms.get(("ios", None), set())
                          and {"arm64", "x86_64"} <= platforms.get(("ios", "simulator"), set())),
           f"Missing iOS slices in {framework.name}")
    expected = {framework / "Info.plist"}
    for item in info["AvailableLibraries"]:
        identifier = item["LibraryIdentifier"]
        expect(Path(identifier).name == identifier and item["LibraryPath"] == library,
               f"Unexpected library path in {framework.name}")
        folder = framework / identifier
        expected.update((folder / library,
                         folder / "Headers" / module / f"{module}.h",
                         folder / "Headers" / module / "module.modulemap"))
        check_library((folder / library).read_bytes(), crate, f"{framework.name}/{identifier}")
        if sys.platform == "darwin":
            check_slice(folder / library, item, f"{framework.name}/{identifier}")
    found = {path for path in framework.rglob("*") if path.is_file() or path.is_symlink()}
    expect(found == expected and not any(path.is_symlink() for path in framework.rglob("*")),
           f"Unexpected files in {framework.name}")
    return expected


def swift_package():
    apple = ROOT / "apple"
    entries = [apple / "Package.swift", apple / "README.md", apple / "HostTesting/Package.swift"]
    entries.extend(ROOT / name for name in ("LICENSE", "LICENSE-DOCS", "NOTICE", "THIRD_PARTY_NOTICES.md"))
    for directory in ("Sources", "Tests", "HostTesting/Tests"):
        entries.extend((apple / directory).rglob("*.swift"))
    for folder, module, crate in (
        (apple / "Generated", "NoteSDK", "sdk"),
        (apple / "Generated", "NoteTesting", "testing"),
        (apple / "HostTesting/Generated", "NoteHost", "host"),
    ):
        entries.append(folder / (f"{module}.swift" if crate == "host" else f"{module}/{module}.swift"))
        framework = folder / f"{module}FFI.xcframework"
        entries.extend(inspect_framework(framework, module + "FFI", crate, mobile=crate != "host"))
    output = ROOT / "target/dist/NoteSwiftPackages.zip"
    output.parent.mkdir(parents=True, exist_ok=True)
    with zipfile.ZipFile(output, "w", compression=zipfile.ZIP_DEFLATED, compresslevel=1) as archive:
        for path in sorted(entries):
            expect(not path.is_symlink(), "The Swift package must not contain symbolic links.")
            expect(path.is_file(), f"Missing package input: {path.relative_to(ROOT)}")
            archive.write(path, path.relative_to(ROOT))
    return output


def check_archives(artifacts):
    for artifact in artifacts:
        print(f"Checking {artifact.name}", flush=True)
        subprocess.run([sys.executable, ROOT / "scripts/public-check.py", "--archive", artifact], check=True)


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    mode = parser.add_mutually_exclusive_group()
    mode.add_argument("--packages", action="store_true", help="inspect the local Maven and Apple packages")
    mode.add_argument("--android-packages", action="store_true", help="inspect the local Maven packages")
    mode.add_argument("--apple-packages", action="store_true", help="inspect the local Swift package archive")
    args = parser.parse_args()
    check_dependencies()
    if args.packages or args.android_packages:
        check_archives(maven_packages())
        check_maven_metadata()
    if args.packages or args.apple_packages:
        check_archives([swift_package()])
