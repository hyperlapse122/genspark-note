# Rust quickstart

Build a command-line program that reads the Bluetooth advertisement of a recorder. The program works offline with a synthetic advertisement. It needs no credentials and no recorder.

> [!IMPORTANT]
> These steps need a published release. If `v0.3.0` is not on the [releases page](https://github.com/hyperlapse122/genspark-note/releases), [build from source](../build.md) instead.

## Prerequisites

- Linux, macOS, or Windows.
- Stable [Rust with Cargo](https://www.rust-lang.org/tools/install) and Git.
- A C compiler. On macOS, run `xcode-select --install`. On Linux, install GCC or Clang.

The first build downloads the repository and the dependencies.

## Create the project

<!-- run -->
```sh
cargo new note-quickstart
cd note-quickstart
```

Replace `Cargo.toml` with this file. Cargo finds the `note-sdk` crate inside the Git repository.

<!-- file: Cargo.toml -->
```toml
[package]
name = "note-quickstart"
version = "0.1.0"
edition = "2021"

[dependencies]
note-sdk = { git = "https://github.com/hyperlapse122/genspark-note", tag = "v0.3.0" }
```

Replace `src/main.rs` with this file.

<!-- file: src/main.rs -->
```rust
use note_sdk::{parse_device, NoteError, ScanResult};

fn main() -> Result<(), NoteError> {
    let mut manufacturer = vec![0; 25];
    manufacturer[..3].copy_from_slice(b"602");
    manufacturer[20] = 24;
    manufacturer[23..].copy_from_slice(b"NV");

    let device = parse_device(ScanResult {
        handle: "example".into(),
        name: "SecondBrain Note".into(),
        manufacturer,
        rssi: -50,
    })?;
    println!("Note SDK loaded. SKU {}, protocol {}", device.sku, device.protocol);
    Ok(())
}
```

## Run it

<!-- run -->
```sh
cargo run
```

The last line of the output confirms that the SDK loaded:

<!-- output -->
```text
Note SDK loaded. SKU 602, protocol 24
```

## Update the SDK

A Git tag is an exact version, so `cargo update` does not move to a newer release. Change `tag` to a [published release](https://github.com/hyperlapse122/genspark-note/releases) and build again.

`note-sdk` and `note-desktop` are the public crates. The other crates in the repository are internal, including `note-testing` and `note-host`, and they can change in any release.

## Connect a recorder

Add `note-desktop` from the same tag. Its `DesktopTransport` connects a `Session` over Bluetooth LE and the recorder's Wi-Fi network. Follow the [desktop guide](../desktop.md) for the system packages, permissions, and credentials.
