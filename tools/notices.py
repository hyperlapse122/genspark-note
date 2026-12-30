#!/usr/bin/env python3
"""Generate the dependency inventory from Cargo.lock and native packaging inputs."""

import argparse
import hashlib
import json
import re
import subprocess
import sys
import tomllib
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
NOTICES = ROOT / "THIRD_PARTY_NOTICES.md"
CARGO_SOURCE = "registry+https://github.com/rust-lang/crates.io-index"


def locked_dependencies():
    return {
        (package["name"], package["version"], package["source"])
        for package in tomllib.loads((ROOT / "Cargo.lock").read_text())["package"]
        if "source" in package
    }


def lock_marker():
    lock = tomllib.loads((ROOT / "Cargo.lock").read_text())
    dependencies = [package for package in lock["package"] if "source" in package]
    data = json.dumps(dependencies, sort_keys=True, separators=(",", ":")).encode()
    return f"<!-- Cargo dependency inventory SHA-256 {hashlib.sha256(data).hexdigest()} -->"


def native_versions():
    jna = set()
    for module in ("sdk", "testing", "host-testing"):
        manifest = (ROOT / "android" / module / "build.gradle.kts").read_text()
        versions = re.findall(r'"net\.java\.dev\.jna:jna:([\d.]+)(@aar)?"', manifest)
        suffix = "" if module == "host-testing" else "@aar"
        if len(versions) != 1 or versions[0][1] != suffix:
            raise ValueError(f"Expected one pinned JNA dependency in android/{module}/build.gradle.kts")
        jna.add(versions[0][0])
    if len(jna) != 1:
        raise ValueError("The Android and JVM artifacts must use the same version of JNA")

    build = (ROOT / "android/build.gradle.kts").read_text()
    kotlin = re.findall(r'id\("org\.jetbrains\.kotlin\.(?:android|jvm)"\) version "([\d.]+)"', build)
    if len(kotlin) != 2 or kotlin[0] != kotlin[1]:
        raise ValueError("Expected matching Kotlin Android and JVM plugin versions")
    return jna.pop(), kotlin[0]


def native_table():
    jna, kotlin = native_versions()
    return f"""## Android and JVM consumers

These are the runtime dependencies of the published Android libraries and JVM
testing JAR. The Maven metadata identifies the runtime artifact to resolve.
Apple packages have local Swift targets and Rust archives, with no external
Swift package dependencies.

| Dependency | Version | License declared upstream | Source and notices |
| --- | --- | --- | --- |
| `net.java.dev.jna:jna` | `{jna}` | Apache-2.0 OR LGPL-2.1-or-later | [JNA license](https://github.com/java-native-access/jna/blob/{jna}/LICENSE) |
| libffi (bundled by JNA) | JNA `{jna}` source snapshot | MIT | [Bundled libffi license](https://github.com/java-native-access/jna/blob/{jna}/native/libffi/LICENSE) |
| `org.jetbrains.kotlin:kotlin-stdlib` | `{kotlin}` | Apache-2.0 | [Kotlin license](https://github.com/JetBrains/kotlin/blob/v{kotlin}/license/LICENSE.txt) |
| `org.jetbrains:annotations` | `13.0` | Apache-2.0 | [Annotations 13.0 POM](https://repo.maven.apache.org/maven2/org/jetbrains/annotations/13.0/annotations-13.0.pom), [Apache license](https://www.apache.org/licenses/LICENSE-2.0) |

The JNA Android AAR and host JAR carry the JNA native dispatch library with
libffi. The Maven publications resolve JNA as a dependency. JetBrains
Annotations is a transitive dependency of the Kotlin standard library.

"""


def cargo_table(metadata):
    rows = []
    recorded = set()
    for package in metadata["packages"]:
        source = package["source"]
        if source is None:
            continue
        name, version = package["name"], package["version"]
        if source != CARGO_SOURCE or not package["license"]:
            raise ValueError(f"Review the source and license of {name} {version}")
        recorded.add((name, version, source))
        upstream = f"https://docs.rs/crate/{name}/{version}/source/"
        rows.append((name, version, package["license"], upstream))
    if recorded != locked_dependencies():
        raise ValueError("Cargo metadata does not cover Cargo.lock")

    return "\n".join(
        ["| Crate | Version | License declared upstream | Source and license files |",
         "| --- | --- | --- | --- |"]
        + [f"| `{name}` | `{version}` | `{license_}` | [Published crate]({upstream}) |"
           for name, version, license_, upstream in sorted(rows)]
    ) + "\n"


def inventory():
    metadata = json.loads(subprocess.check_output(
        ["cargo", "metadata", "--locked", "--all-features", "--format-version", "1"],
        cwd=ROOT,
    ))
    return f"""# Third-party notices

The project licenses are in [LICENSE](LICENSE) and [LICENSE-DOCS](LICENSE-DOCS). This inventory covers the
dependencies in `Cargo.lock`, across all targets and including development and
build dependencies, and the runtime dependencies of the Android and JVM
library publications. Each dependency retains its upstream license and
copyright notices. The pinned source links provide the license texts and
copyright notices shipped by each dependency.

Refresh after a dependency change with `python3 tools/notices.py > THIRD_PARTY_NOTICES.md`.
Run `python3 tools/notices.py --check` to compare the complete generated document.
The generator uses Cargo's registry cache and may fetch packages from crates.io.

{lock_marker()}

{native_table()}## Rust workspace

{cargo_table(metadata)}"""


def check_inventory():
    document = NOTICES.read_text()
    if lock_marker() not in document or native_table() not in document:
        raise ValueError("Dependency notices are stale. Run python3 tools/notices.py > THIRD_PARTY_NOTICES.md")
    rows = re.findall(r"^\| `([\w-]+)` \| `([^\n`]+)` \| `([^\n`]+)` \| \[Published crate\]",
                      document, re.MULTILINE)
    listed = {(name, version, CARGO_SOURCE) for name, version, _ in rows}
    if listed != locked_dependencies() or len(rows) != len(listed):
        raise ValueError("Dependency notices do not list every locked crate exactly once")


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--check", action="store_true", help="compare with THIRD_PARTY_NOTICES.md")
    args = parser.parse_args()
    try:
        document = inventory()
        if not args.check:
            print(document, end="")
        elif document != NOTICES.read_text():
            raise ValueError("THIRD_PARTY_NOTICES.md differs from the generated inventory")
    except (OSError, ValueError, subprocess.CalledProcessError) as error:
        print(f"notices: {error}", file=sys.stderr)
        return 1
    return 0


if __name__ == "__main__":
    sys.exit(main())
