#!/usr/bin/env bash
set -euo pipefail
version=$(sed -n 's/^version = "\(.*\)"/\1/p' Cargo.toml)
url=https://github.com/hyperlapse122/genspark-note
work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT

cp -R apple/Consumer "$work/SwiftConsumer"
cd "$work/SwiftConsumer"
cat > Package.swift <<EOF
// swift-tools-version: 6.0
import PackageDescription
let package = Package(
    name: "SwiftConsumer",
    platforms: [.iOS(.v17), .macOS(.v14)],
    dependencies: [.package(url: "$url", exact: "$version")],
    targets: [.executableTarget(name: "Consumer", dependencies: [
        .product(name: "NoteSDK", package: "genspark-note"),
        .product(name: "NoteTesting", package: "genspark-note"),
    ])]
)
EOF
swift run Consumer
xcodebuild -scheme SwiftConsumer -destination 'generic/platform=iOS Simulator' build
