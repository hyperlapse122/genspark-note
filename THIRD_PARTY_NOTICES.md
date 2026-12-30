# Third-party notices

The project licenses are in [LICENSE](LICENSE) and [LICENSE-DOCS](LICENSE-DOCS). This inventory covers the
dependencies in `Cargo.lock`, across all targets and including development and
build dependencies, and the runtime dependencies of the Android and JVM
library publications. Each dependency retains its upstream license and
copyright notices. The pinned source links provide the license texts and
copyright notices shipped by each dependency.

Refresh after a dependency change with `python3 tools/notices.py > THIRD_PARTY_NOTICES.md`.
Run `python3 tools/notices.py --check` to compare the complete generated document.
The generator uses Cargo's registry cache and may fetch packages from crates.io.

<!-- Cargo dependency inventory SHA-256 6bdb8c0c27ce9ac0c38c640e6a8760f83fce8abf2126807634f567580ef5b1f8 -->

## Android and JVM consumers

These are the runtime dependencies of the published Android libraries and JVM
testing JAR. The Maven metadata identifies the runtime artifact to resolve.
Apple packages have local Swift targets and Rust archives, with no external
Swift package dependencies.

| Dependency | Version | License declared upstream | Source and notices |
| --- | --- | --- | --- |
| `net.java.dev.jna:jna` | `5.18.1` | Apache-2.0 OR LGPL-2.1-or-later | [JNA license](https://github.com/java-native-access/jna/blob/5.18.1/LICENSE) |
| libffi (bundled by JNA) | JNA `5.18.1` source snapshot | MIT | [Bundled libffi license](https://github.com/java-native-access/jna/blob/5.18.1/native/libffi/LICENSE) |
| `org.jetbrains.kotlin:kotlin-stdlib` | `2.2.20` | Apache-2.0 | [Kotlin license](https://github.com/JetBrains/kotlin/blob/v2.2.20/license/LICENSE.txt) |
| `org.jetbrains:annotations` | `13.0` | Apache-2.0 | [Annotations 13.0 POM](https://repo.maven.apache.org/maven2/org/jetbrains/annotations/13.0/annotations-13.0.pom), [Apache license](https://www.apache.org/licenses/LICENSE-2.0) |

The JNA Android AAR and host JAR carry the JNA native dispatch library with
libffi. The Maven publications resolve JNA as a dependency. JetBrains
Annotations is a transitive dependency of the Kotlin standard library.

## Rust workspace

| Crate | Version | License declared upstream | Source and license files |
| --- | --- | --- | --- |
| `aes` | `0.8.4` | `MIT OR Apache-2.0` | [Published crate](https://docs.rs/crate/aes/0.8.4/source/) |
| `android_system_properties` | `0.1.7` | `MIT OR Apache-2.0` | [Published crate](https://docs.rs/crate/android_system_properties/0.1.7/source/) |
| `anstream` | `1.0.1` | `MIT OR Apache-2.0` | [Published crate](https://docs.rs/crate/anstream/1.0.1/source/) |
| `anstyle` | `1.0.15` | `MIT OR Apache-2.0` | [Published crate](https://docs.rs/crate/anstyle/1.0.15/source/) |
| `anstyle-parse` | `1.0.1` | `MIT OR Apache-2.0` | [Published crate](https://docs.rs/crate/anstyle-parse/1.0.1/source/) |
| `anstyle-query` | `1.1.6` | `MIT OR Apache-2.0` | [Published crate](https://docs.rs/crate/anstyle-query/1.1.6/source/) |
| `anstyle-wincon` | `3.0.12` | `MIT OR Apache-2.0` | [Published crate](https://docs.rs/crate/anstyle-wincon/3.0.12/source/) |
| `anyhow` | `1.0.105` | `MIT OR Apache-2.0` | [Published crate](https://docs.rs/crate/anyhow/1.0.105/source/) |
| `askama` | `0.16.1` | `MIT OR Apache-2.0` | [Published crate](https://docs.rs/crate/askama/0.16.1/source/) |
| `askama_derive` | `0.16.1` | `MIT OR Apache-2.0` | [Published crate](https://docs.rs/crate/askama_derive/0.16.1/source/) |
| `askama_macros` | `0.16.1` | `MIT OR Apache-2.0` | [Published crate](https://docs.rs/crate/askama_macros/0.16.1/source/) |
| `askama_parser` | `0.16.1` | `MIT OR Apache-2.0` | [Published crate](https://docs.rs/crate/askama_parser/0.16.1/source/) |
| `async-broadcast` | `0.7.2` | `MIT OR Apache-2.0` | [Published crate](https://docs.rs/crate/async-broadcast/0.7.2/source/) |
| `async-channel` | `2.5.0` | `Apache-2.0 OR MIT` | [Published crate](https://docs.rs/crate/async-channel/2.5.0/source/) |
| `async-executor` | `1.14.1` | `Apache-2.0 OR MIT` | [Published crate](https://docs.rs/crate/async-executor/1.14.1/source/) |
| `async-io` | `2.7.0` | `Apache-2.0 OR MIT` | [Published crate](https://docs.rs/crate/async-io/2.7.0/source/) |
| `async-lock` | `3.5.0` | `Apache-2.0 OR MIT` | [Published crate](https://docs.rs/crate/async-lock/3.5.0/source/) |
| `async-process` | `2.6.0` | `Apache-2.0 OR MIT` | [Published crate](https://docs.rs/crate/async-process/2.6.0/source/) |
| `async-recursion` | `1.2.0` | `MIT OR Apache-2.0` | [Published crate](https://docs.rs/crate/async-recursion/1.2.0/source/) |
| `async-signal` | `0.2.15` | `Apache-2.0 OR MIT` | [Published crate](https://docs.rs/crate/async-signal/0.2.15/source/) |
| `async-task` | `4.8.0` | `Apache-2.0 OR MIT` | [Published crate](https://docs.rs/crate/async-task/4.8.0/source/) |
| `async-trait` | `0.1.95` | `MIT OR Apache-2.0` | [Published crate](https://docs.rs/crate/async-trait/0.1.95/source/) |
| `atomic-waker` | `1.1.2` | `Apache-2.0 OR MIT` | [Published crate](https://docs.rs/crate/atomic-waker/1.1.2/source/) |
| `autocfg` | `1.5.2` | `Apache-2.0 OR MIT` | [Published crate](https://docs.rs/crate/autocfg/1.5.2/source/) |
| `axum` | `0.8.9` | `MIT` | [Published crate](https://docs.rs/crate/axum/0.8.9/source/) |
| `axum-core` | `0.5.6` | `MIT` | [Published crate](https://docs.rs/crate/axum-core/0.5.6/source/) |
| `base64` | `0.22.1` | `MIT OR Apache-2.0` | [Published crate](https://docs.rs/crate/base64/0.22.1/source/) |
| `base64` | `0.23.1` | `MIT OR Apache-2.0` | [Published crate](https://docs.rs/crate/base64/0.23.1/source/) |
| `basic-toml` | `0.1.10` | `MIT OR Apache-2.0` | [Published crate](https://docs.rs/crate/basic-toml/0.1.10/source/) |
| `bitflags` | `2.13.3` | `MIT OR Apache-2.0` | [Published crate](https://docs.rs/crate/bitflags/2.13.3/source/) |
| `block-buffer` | `0.10.4` | `MIT OR Apache-2.0` | [Published crate](https://docs.rs/crate/block-buffer/0.10.4/source/) |
| `block-padding` | `0.3.3` | `MIT OR Apache-2.0` | [Published crate](https://docs.rs/crate/block-padding/0.3.3/source/) |
| `block2` | `0.6.2` | `MIT` | [Published crate](https://docs.rs/crate/block2/0.6.2/source/) |
| `blocking` | `1.7.0` | `Apache-2.0 OR MIT` | [Published crate](https://docs.rs/crate/blocking/1.7.0/source/) |
| `bluez-async` | `0.9.1` | `MIT OR Apache-2.0` | [Published crate](https://docs.rs/crate/bluez-async/0.9.1/source/) |
| `bluez-generated` | `0.4.0` | `MIT OR Apache-2.0` | [Published crate](https://docs.rs/crate/bluez-generated/0.4.0/source/) |
| `btleplug` | `0.13.7` | `MIT/Apache-2.0/BSD-3-Clause` | [Published crate](https://docs.rs/crate/btleplug/0.13.7/source/) |
| `bumpalo` | `3.20.4` | `MIT OR Apache-2.0` | [Published crate](https://docs.rs/crate/bumpalo/3.20.4/source/) |
| `bytes` | `1.12.2` | `MIT` | [Published crate](https://docs.rs/crate/bytes/1.12.2/source/) |
| `camino` | `1.2.6` | `MIT OR Apache-2.0` | [Published crate](https://docs.rs/crate/camino/1.2.6/source/) |
| `cargo-platform` | `0.3.5` | `MIT OR Apache-2.0` | [Published crate](https://docs.rs/crate/cargo-platform/0.3.5/source/) |
| `cargo_metadata` | `0.23.1` | `MIT` | [Published crate](https://docs.rs/crate/cargo_metadata/0.23.1/source/) |
| `cbc` | `0.1.2` | `MIT OR Apache-2.0` | [Published crate](https://docs.rs/crate/cbc/0.1.2/source/) |
| `cc` | `1.16.0` | `MIT OR Apache-2.0` | [Published crate](https://docs.rs/crate/cc/1.16.0/source/) |
| `cfg-if` | `1.0.5` | `MIT OR Apache-2.0` | [Published crate](https://docs.rs/crate/cfg-if/1.0.5/source/) |
| `cfg_aliases` | `0.2.2` | `MIT` | [Published crate](https://docs.rs/crate/cfg_aliases/0.2.2/source/) |
| `cipher` | `0.4.4` | `MIT OR Apache-2.0` | [Published crate](https://docs.rs/crate/cipher/0.4.4/source/) |
| `clap` | `4.6.10` | `MIT OR Apache-2.0` | [Published crate](https://docs.rs/crate/clap/4.6.10/source/) |
| `clap_builder` | `4.6.10` | `MIT OR Apache-2.0` | [Published crate](https://docs.rs/crate/clap_builder/4.6.10/source/) |
| `clap_derive` | `4.6.9` | `MIT OR Apache-2.0` | [Published crate](https://docs.rs/crate/clap_derive/4.6.9/source/) |
| `clap_lex` | `1.1.2` | `MIT OR Apache-2.0` | [Published crate](https://docs.rs/crate/clap_lex/1.1.2/source/) |
| `codespan-reporting` | `0.13.1` | `Apache-2.0` | [Published crate](https://docs.rs/crate/codespan-reporting/0.13.1/source/) |
| `colorchoice` | `1.0.6` | `MIT OR Apache-2.0` | [Published crate](https://docs.rs/crate/colorchoice/1.0.6/source/) |
| `concurrent-queue` | `2.5.0` | `Apache-2.0 OR MIT` | [Published crate](https://docs.rs/crate/concurrent-queue/2.5.0/source/) |
| `cpufeatures` | `0.2.17` | `MIT OR Apache-2.0` | [Published crate](https://docs.rs/crate/cpufeatures/0.2.17/source/) |
| `crc32fast` | `1.5.6` | `MIT OR Apache-2.0` | [Published crate](https://docs.rs/crate/crc32fast/1.5.6/source/) |
| `crossbeam-utils` | `0.8.23` | `MIT OR Apache-2.0` | [Published crate](https://docs.rs/crate/crossbeam-utils/0.8.23/source/) |
| `crypto-common` | `0.1.7` | `MIT OR Apache-2.0` | [Published crate](https://docs.rs/crate/crypto-common/0.1.7/source/) |
| `ctrlc` | `3.5.4` | `MIT OR Apache-2.0` | [Published crate](https://docs.rs/crate/ctrlc/3.5.4/source/) |
| `dashmap` | `6.2.1` | `MIT` | [Published crate](https://docs.rs/crate/dashmap/6.2.1/source/) |
| `data-encoding` | `2.12.0` | `MIT` | [Published crate](https://docs.rs/crate/data-encoding/2.12.0/source/) |
| `dbus` | `0.9.12` | `Apache-2.0/MIT` | [Published crate](https://docs.rs/crate/dbus/0.9.12/source/) |
| `dbus-tokio` | `0.7.6` | `Apache-2.0/MIT` | [Published crate](https://docs.rs/crate/dbus-tokio/0.7.6/source/) |
| `digest` | `0.10.7` | `MIT OR Apache-2.0` | [Published crate](https://docs.rs/crate/digest/0.10.7/source/) |
| `dispatch2` | `0.3.1` | `Zlib OR Apache-2.0 OR MIT` | [Published crate](https://docs.rs/crate/dispatch2/0.3.1/source/) |
| `endi` | `1.1.1` | `MIT` | [Published crate](https://docs.rs/crate/endi/1.1.1/source/) |
| `enumflags2` | `0.7.12` | `MIT OR Apache-2.0` | [Published crate](https://docs.rs/crate/enumflags2/0.7.12/source/) |
| `enumflags2_derive` | `0.7.12` | `MIT OR Apache-2.0` | [Published crate](https://docs.rs/crate/enumflags2_derive/0.7.12/source/) |
| `equivalent` | `1.0.3` | `Apache-2.0 OR MIT` | [Published crate](https://docs.rs/crate/equivalent/1.0.3/source/) |
| `errno` | `0.3.15` | `MIT OR Apache-2.0` | [Published crate](https://docs.rs/crate/errno/0.3.15/source/) |
| `event-listener` | `5.4.2` | `Apache-2.0 OR MIT` | [Published crate](https://docs.rs/crate/event-listener/5.4.2/source/) |
| `event-listener-strategy` | `0.5.4` | `Apache-2.0 OR MIT` | [Published crate](https://docs.rs/crate/event-listener-strategy/0.5.4/source/) |
| `fastrand` | `2.5.0` | `Apache-2.0 OR MIT` | [Published crate](https://docs.rs/crate/fastrand/2.5.0/source/) |
| `find-msvc-tools` | `0.1.18` | `MIT OR Apache-2.0` | [Published crate](https://docs.rs/crate/find-msvc-tools/0.1.18/source/) |
| `form_urlencoded` | `1.2.3` | `MIT OR Apache-2.0` | [Published crate](https://docs.rs/crate/form_urlencoded/1.2.3/source/) |
| `fs-err` | `3.3.3` | `MIT OR Apache-2.0` | [Published crate](https://docs.rs/crate/fs-err/3.3.3/source/) |
| `futures` | `0.3.34` | `MIT OR Apache-2.0` | [Published crate](https://docs.rs/crate/futures/0.3.34/source/) |
| `futures-channel` | `0.3.34` | `MIT OR Apache-2.0` | [Published crate](https://docs.rs/crate/futures-channel/0.3.34/source/) |
| `futures-core` | `0.3.34` | `MIT OR Apache-2.0` | [Published crate](https://docs.rs/crate/futures-core/0.3.34/source/) |
| `futures-executor` | `0.3.34` | `MIT OR Apache-2.0` | [Published crate](https://docs.rs/crate/futures-executor/0.3.34/source/) |
| `futures-io` | `0.3.34` | `MIT OR Apache-2.0` | [Published crate](https://docs.rs/crate/futures-io/0.3.34/source/) |
| `futures-lite` | `2.7.0` | `Apache-2.0 OR MIT` | [Published crate](https://docs.rs/crate/futures-lite/2.7.0/source/) |
| `futures-macro` | `0.3.34` | `MIT OR Apache-2.0` | [Published crate](https://docs.rs/crate/futures-macro/0.3.34/source/) |
| `futures-sink` | `0.3.34` | `MIT OR Apache-2.0` | [Published crate](https://docs.rs/crate/futures-sink/0.3.34/source/) |
| `futures-task` | `0.3.34` | `MIT OR Apache-2.0` | [Published crate](https://docs.rs/crate/futures-task/0.3.34/source/) |
| `futures-util` | `0.3.34` | `MIT OR Apache-2.0` | [Published crate](https://docs.rs/crate/futures-util/0.3.34/source/) |
| `generic-array` | `0.14.7` | `MIT` | [Published crate](https://docs.rs/crate/generic-array/0.14.7/source/) |
| `getrandom` | `0.2.17` | `MIT OR Apache-2.0` | [Published crate](https://docs.rs/crate/getrandom/0.2.17/source/) |
| `getrandom` | `0.3.4` | `MIT OR Apache-2.0` | [Published crate](https://docs.rs/crate/getrandom/0.3.4/source/) |
| `getrandom` | `0.4.4` | `MIT OR Apache-2.0` | [Published crate](https://docs.rs/crate/getrandom/0.4.4/source/) |
| `glob` | `0.3.4` | `MIT OR Apache-2.0` | [Published crate](https://docs.rs/crate/glob/0.3.4/source/) |
| `goblin` | `0.8.2` | `MIT` | [Published crate](https://docs.rs/crate/goblin/0.8.2/source/) |
| `hashbrown` | `0.14.5` | `MIT OR Apache-2.0` | [Published crate](https://docs.rs/crate/hashbrown/0.14.5/source/) |
| `hashbrown` | `0.17.2` | `MIT OR Apache-2.0` | [Published crate](https://docs.rs/crate/hashbrown/0.17.2/source/) |
| `heck` | `0.5.0` | `MIT OR Apache-2.0` | [Published crate](https://docs.rs/crate/heck/0.5.0/source/) |
| `hermit-abi` | `0.5.3` | `MIT OR Apache-2.0` | [Published crate](https://docs.rs/crate/hermit-abi/0.5.3/source/) |
| `hex` | `0.4.3` | `MIT OR Apache-2.0` | [Published crate](https://docs.rs/crate/hex/0.4.3/source/) |
| `http` | `1.6.0` | `MIT OR Apache-2.0` | [Published crate](https://docs.rs/crate/http/1.6.0/source/) |
| `http-body` | `1.1.0` | `MIT` | [Published crate](https://docs.rs/crate/http-body/1.1.0/source/) |
| `http-body-util` | `0.1.5` | `MIT` | [Published crate](https://docs.rs/crate/http-body-util/0.1.5/source/) |
| `httparse` | `1.10.1` | `MIT OR Apache-2.0` | [Published crate](https://docs.rs/crate/httparse/1.10.1/source/) |
| `httpdate` | `1.0.4` | `MIT OR Apache-2.0` | [Published crate](https://docs.rs/crate/httpdate/1.0.4/source/) |
| `hyper` | `1.13.1` | `MIT` | [Published crate](https://docs.rs/crate/hyper/1.13.1/source/) |
| `hyper-util` | `0.1.23` | `MIT` | [Published crate](https://docs.rs/crate/hyper-util/0.1.23/source/) |
| `indexmap` | `2.15.0` | `Apache-2.0 OR MIT` | [Published crate](https://docs.rs/crate/indexmap/2.15.0/source/) |
| `inout` | `0.1.4` | `MIT OR Apache-2.0` | [Published crate](https://docs.rs/crate/inout/0.1.4/source/) |
| `is_terminal_polyfill` | `1.70.2` | `MIT OR Apache-2.0` | [Published crate](https://docs.rs/crate/is_terminal_polyfill/1.70.2/source/) |
| `itoa` | `1.0.19` | `MIT OR Apache-2.0` | [Published crate](https://docs.rs/crate/itoa/1.0.19/source/) |
| `jni` | `0.22.5` | `MIT OR Apache-2.0` | [Published crate](https://docs.rs/crate/jni/0.22.5/source/) |
| `jni-macros` | `0.22.5` | `MIT OR Apache-2.0` | [Published crate](https://docs.rs/crate/jni-macros/0.22.5/source/) |
| `jni-sys` | `0.4.1` | `MIT OR Apache-2.0` | [Published crate](https://docs.rs/crate/jni-sys/0.4.1/source/) |
| `jni-sys-macros` | `0.4.1` | `MIT OR Apache-2.0` | [Published crate](https://docs.rs/crate/jni-sys-macros/0.4.1/source/) |
| `js-sys` | `0.3.108` | `MIT OR Apache-2.0` | [Published crate](https://docs.rs/crate/js-sys/0.3.108/source/) |
| `libc` | `0.2.192` | `MIT OR Apache-2.0` | [Published crate](https://docs.rs/crate/libc/0.2.192/source/) |
| `libdbus-sys` | `0.2.7` | `Apache-2.0/MIT` | [Published crate](https://docs.rs/crate/libdbus-sys/0.2.7/source/) |
| `linux-raw-sys` | `0.12.1` | `Apache-2.0 WITH LLVM-exception OR Apache-2.0 OR MIT` | [Published crate](https://docs.rs/crate/linux-raw-sys/0.12.1/source/) |
| `lock_api` | `0.4.14` | `MIT OR Apache-2.0` | [Published crate](https://docs.rs/crate/lock_api/0.4.14/source/) |
| `log` | `0.4.35` | `MIT OR Apache-2.0` | [Published crate](https://docs.rs/crate/log/0.4.35/source/) |
| `matchit` | `0.8.4` | `MIT AND BSD-3-Clause` | [Published crate](https://docs.rs/crate/matchit/0.8.4/source/) |
| `memchr` | `2.8.4` | `Unlicense OR MIT` | [Published crate](https://docs.rs/crate/memchr/2.8.4/source/) |
| `memoffset` | `0.9.1` | `MIT` | [Published crate](https://docs.rs/crate/memoffset/0.9.1/source/) |
| `mime` | `0.3.18` | `MIT OR Apache-2.0` | [Published crate](https://docs.rs/crate/mime/0.3.18/source/) |
| `minimal-lexical` | `0.2.1` | `MIT/Apache-2.0` | [Published crate](https://docs.rs/crate/minimal-lexical/0.2.1/source/) |
| `mio` | `1.2.6` | `MIT` | [Published crate](https://docs.rs/crate/mio/1.2.6/source/) |
| `nix` | `0.32.0` | `MIT` | [Published crate](https://docs.rs/crate/nix/0.32.0/source/) |
| `nom` | `7.1.3` | `MIT` | [Published crate](https://docs.rs/crate/nom/7.1.3/source/) |
| `objc2` | `0.6.5` | `MIT` | [Published crate](https://docs.rs/crate/objc2/0.6.5/source/) |
| `objc2-core-bluetooth` | `0.3.2` | `Zlib OR Apache-2.0 OR MIT` | [Published crate](https://docs.rs/crate/objc2-core-bluetooth/0.3.2/source/) |
| `objc2-encode` | `4.1.0` | `MIT` | [Published crate](https://docs.rs/crate/objc2-encode/4.1.0/source/) |
| `objc2-foundation` | `0.3.2` | `MIT` | [Published crate](https://docs.rs/crate/objc2-foundation/0.3.2/source/) |
| `once_cell` | `1.21.4` | `MIT OR Apache-2.0` | [Published crate](https://docs.rs/crate/once_cell/1.21.4/source/) |
| `once_cell_polyfill` | `1.70.2` | `MIT OR Apache-2.0` | [Published crate](https://docs.rs/crate/once_cell_polyfill/1.70.2/source/) |
| `ordered-stream` | `0.2.1` | `MIT OR Apache-2.0` | [Published crate](https://docs.rs/crate/ordered-stream/0.2.1/source/) |
| `parking` | `2.2.1` | `Apache-2.0 OR MIT` | [Published crate](https://docs.rs/crate/parking/2.2.1/source/) |
| `parking_lot_core` | `0.9.12` | `MIT OR Apache-2.0` | [Published crate](https://docs.rs/crate/parking_lot_core/0.9.12/source/) |
| `percent-encoding` | `2.3.2` | `MIT OR Apache-2.0` | [Published crate](https://docs.rs/crate/percent-encoding/2.3.2/source/) |
| `pin-project-lite` | `0.2.19` | `Apache-2.0 OR MIT` | [Published crate](https://docs.rs/crate/pin-project-lite/0.2.19/source/) |
| `piper` | `0.2.5` | `MIT OR Apache-2.0` | [Published crate](https://docs.rs/crate/piper/0.2.5/source/) |
| `pkg-config` | `0.3.34` | `MIT OR Apache-2.0` | [Published crate](https://docs.rs/crate/pkg-config/0.3.34/source/) |
| `plain` | `0.2.3` | `MIT/Apache-2.0` | [Published crate](https://docs.rs/crate/plain/0.2.3/source/) |
| `polling` | `3.12.0` | `Apache-2.0 OR MIT` | [Published crate](https://docs.rs/crate/polling/3.12.0/source/) |
| `ppv-lite86` | `0.2.21` | `MIT OR Apache-2.0` | [Published crate](https://docs.rs/crate/ppv-lite86/0.2.21/source/) |
| `proc-macro-crate` | `3.5.0` | `MIT OR Apache-2.0` | [Published crate](https://docs.rs/crate/proc-macro-crate/3.5.0/source/) |
| `proc-macro2` | `1.0.113` | `MIT OR Apache-2.0` | [Published crate](https://docs.rs/crate/proc-macro2/1.0.113/source/) |
| `quote` | `1.0.47` | `MIT OR Apache-2.0` | [Published crate](https://docs.rs/crate/quote/1.0.47/source/) |
| `r-efi` | `5.3.0` | `MIT OR Apache-2.0 OR LGPL-2.1-or-later` | [Published crate](https://docs.rs/crate/r-efi/5.3.0/source/) |
| `r-efi` | `7.2.0` | `MIT OR Apache-2.0 OR LGPL-2.1-or-later` | [Published crate](https://docs.rs/crate/r-efi/7.2.0/source/) |
| `rand` | `0.8.8` | `MIT OR Apache-2.0` | [Published crate](https://docs.rs/crate/rand/0.8.8/source/) |
| `rand` | `0.9.5` | `MIT OR Apache-2.0` | [Published crate](https://docs.rs/crate/rand/0.9.5/source/) |
| `rand_chacha` | `0.3.1` | `MIT OR Apache-2.0` | [Published crate](https://docs.rs/crate/rand_chacha/0.3.1/source/) |
| `rand_chacha` | `0.9.0` | `MIT OR Apache-2.0` | [Published crate](https://docs.rs/crate/rand_chacha/0.9.0/source/) |
| `rand_core` | `0.6.4` | `MIT OR Apache-2.0` | [Published crate](https://docs.rs/crate/rand_core/0.6.4/source/) |
| `rand_core` | `0.9.5` | `MIT OR Apache-2.0` | [Published crate](https://docs.rs/crate/rand_core/0.9.5/source/) |
| `redox_syscall` | `0.5.18` | `MIT` | [Published crate](https://docs.rs/crate/redox_syscall/0.5.18/source/) |
| `rustc-hash` | `2.1.5` | `Apache-2.0 OR MIT` | [Published crate](https://docs.rs/crate/rustc-hash/2.1.5/source/) |
| `rustc_version` | `0.4.1` | `MIT OR Apache-2.0` | [Published crate](https://docs.rs/crate/rustc_version/0.4.1/source/) |
| `rustix` | `1.1.7` | `Apache-2.0 WITH LLVM-exception OR Apache-2.0 OR MIT` | [Published crate](https://docs.rs/crate/rustix/1.1.7/source/) |
| `rustversion` | `1.0.23` | `MIT OR Apache-2.0` | [Published crate](https://docs.rs/crate/rustversion/1.0.23/source/) |
| `scopeguard` | `1.2.0` | `MIT OR Apache-2.0` | [Published crate](https://docs.rs/crate/scopeguard/1.2.0/source/) |
| `scroll` | `0.12.0` | `MIT` | [Published crate](https://docs.rs/crate/scroll/0.12.0/source/) |
| `scroll_derive` | `0.12.1` | `MIT` | [Published crate](https://docs.rs/crate/scroll_derive/0.12.1/source/) |
| `semver` | `1.0.28` | `MIT OR Apache-2.0` | [Published crate](https://docs.rs/crate/semver/1.0.28/source/) |
| `serde` | `1.0.230` | `MIT OR Apache-2.0` | [Published crate](https://docs.rs/crate/serde/1.0.230/source/) |
| `serde-xml-rs` | `0.8.2` | `MIT` | [Published crate](https://docs.rs/crate/serde-xml-rs/0.8.2/source/) |
| `serde_core` | `1.0.230` | `MIT OR Apache-2.0` | [Published crate](https://docs.rs/crate/serde_core/1.0.230/source/) |
| `serde_derive` | `1.0.230` | `MIT OR Apache-2.0` | [Published crate](https://docs.rs/crate/serde_derive/1.0.230/source/) |
| `serde_json` | `1.0.157` | `MIT OR Apache-2.0` | [Published crate](https://docs.rs/crate/serde_json/1.0.157/source/) |
| `serde_repr` | `0.1.21` | `MIT OR Apache-2.0` | [Published crate](https://docs.rs/crate/serde_repr/0.1.21/source/) |
| `serde_spanned` | `1.1.3` | `MIT OR Apache-2.0` | [Published crate](https://docs.rs/crate/serde_spanned/1.1.3/source/) |
| `sha1` | `0.10.7` | `MIT OR Apache-2.0` | [Published crate](https://docs.rs/crate/sha1/0.10.7/source/) |
| `sha2` | `0.10.9` | `MIT OR Apache-2.0` | [Published crate](https://docs.rs/crate/sha2/0.10.9/source/) |
| `shlex` | `2.0.1` | `MIT OR Apache-2.0` | [Published crate](https://docs.rs/crate/shlex/2.0.1/source/) |
| `signal-hook-registry` | `1.4.9` | `MIT OR Apache-2.0` | [Published crate](https://docs.rs/crate/signal-hook-registry/1.4.9/source/) |
| `simd_cesu8` | `1.2.1` | `Apache-2.0 OR MIT` | [Published crate](https://docs.rs/crate/simd_cesu8/1.2.1/source/) |
| `simdutf8` | `0.1.5` | `MIT OR Apache-2.0` | [Published crate](https://docs.rs/crate/simdutf8/0.1.5/source/) |
| `siphasher` | `1.0.6` | `MIT OR Apache-2.0` | [Published crate](https://docs.rs/crate/siphasher/1.0.6/source/) |
| `slab` | `0.4.12` | `MIT` | [Published crate](https://docs.rs/crate/slab/0.4.12/source/) |
| `smallvec` | `1.16.7` | `MIT OR Apache-2.0` | [Published crate](https://docs.rs/crate/smallvec/1.16.7/source/) |
| `smawk` | `0.3.3` | `MIT` | [Published crate](https://docs.rs/crate/smawk/0.3.3/source/) |
| `socket2` | `0.6.7` | `MIT OR Apache-2.0` | [Published crate](https://docs.rs/crate/socket2/0.6.7/source/) |
| `static_assertions` | `1.1.0` | `MIT OR Apache-2.0` | [Published crate](https://docs.rs/crate/static_assertions/1.1.0/source/) |
| `strsim` | `0.11.1` | `MIT` | [Published crate](https://docs.rs/crate/strsim/0.11.1/source/) |
| `subtle` | `2.6.1` | `BSD-3-Clause` | [Published crate](https://docs.rs/crate/subtle/2.6.1/source/) |
| `syn` | `2.0.119` | `MIT OR Apache-2.0` | [Published crate](https://docs.rs/crate/syn/2.0.119/source/) |
| `syn` | `3.0.12` | `MIT OR Apache-2.0` | [Published crate](https://docs.rs/crate/syn/3.0.12/source/) |
| `sync_wrapper` | `1.0.3` | `Apache-2.0` | [Published crate](https://docs.rs/crate/sync_wrapper/1.0.3/source/) |
| `target-lexicon` | `0.13.6` | `Apache-2.0 WITH LLVM-exception` | [Published crate](https://docs.rs/crate/target-lexicon/0.13.6/source/) |
| `tempfile` | `3.27.0` | `MIT OR Apache-2.0` | [Published crate](https://docs.rs/crate/tempfile/3.27.0/source/) |
| `termcolor` | `1.4.1` | `Unlicense OR MIT` | [Published crate](https://docs.rs/crate/termcolor/1.4.1/source/) |
| `textwrap` | `0.16.4` | `MIT` | [Published crate](https://docs.rs/crate/textwrap/0.16.4/source/) |
| `thiserror` | `2.0.27` | `MIT OR Apache-2.0` | [Published crate](https://docs.rs/crate/thiserror/2.0.27/source/) |
| `thiserror-impl` | `2.0.27` | `MIT OR Apache-2.0` | [Published crate](https://docs.rs/crate/thiserror-impl/2.0.27/source/) |
| `tokio` | `1.55.1` | `MIT` | [Published crate](https://docs.rs/crate/tokio/1.55.1/source/) |
| `tokio-macros` | `2.7.2` | `MIT` | [Published crate](https://docs.rs/crate/tokio-macros/2.7.2/source/) |
| `tokio-stream` | `0.1.19` | `MIT` | [Published crate](https://docs.rs/crate/tokio-stream/0.1.19/source/) |
| `tokio-tungstenite` | `0.29.0` | `MIT` | [Published crate](https://docs.rs/crate/tokio-tungstenite/0.29.0/source/) |
| `tokio-util` | `0.7.20` | `MIT` | [Published crate](https://docs.rs/crate/tokio-util/0.7.20/source/) |
| `toml` | `1.2.3+spec-1.1.0` | `MIT OR Apache-2.0` | [Published crate](https://docs.rs/crate/toml/1.2.3+spec-1.1.0/source/) |
| `toml_datetime` | `1.1.3+spec-1.1.0` | `MIT OR Apache-2.0` | [Published crate](https://docs.rs/crate/toml_datetime/1.1.3+spec-1.1.0/source/) |
| `toml_edit` | `0.25.22+spec-1.1.0` | `MIT OR Apache-2.0` | [Published crate](https://docs.rs/crate/toml_edit/0.25.22+spec-1.1.0/source/) |
| `toml_parser` | `1.1.7+spec-1.1.0` | `MIT OR Apache-2.0` | [Published crate](https://docs.rs/crate/toml_parser/1.1.7+spec-1.1.0/source/) |
| `toml_writer` | `1.2.0+spec-1.1.0` | `MIT OR Apache-2.0` | [Published crate](https://docs.rs/crate/toml_writer/1.2.0+spec-1.1.0/source/) |
| `tower` | `0.5.3` | `MIT` | [Published crate](https://docs.rs/crate/tower/0.5.3/source/) |
| `tower-layer` | `0.3.3` | `MIT` | [Published crate](https://docs.rs/crate/tower-layer/0.3.3/source/) |
| `tower-service` | `0.3.3` | `MIT` | [Published crate](https://docs.rs/crate/tower-service/0.3.3/source/) |
| `tracing` | `0.1.45` | `MIT` | [Published crate](https://docs.rs/crate/tracing/0.1.45/source/) |
| `tracing-attributes` | `0.1.32` | `MIT` | [Published crate](https://docs.rs/crate/tracing-attributes/0.1.32/source/) |
| `tracing-core` | `0.1.37` | `MIT` | [Published crate](https://docs.rs/crate/tracing-core/0.1.37/source/) |
| `tungstenite` | `0.29.0` | `MIT OR Apache-2.0` | [Published crate](https://docs.rs/crate/tungstenite/0.29.0/source/) |
| `typenum` | `1.20.1` | `MIT OR Apache-2.0` | [Published crate](https://docs.rs/crate/typenum/1.20.1/source/) |
| `uds_windows` | `1.2.1` | `MIT` | [Published crate](https://docs.rs/crate/uds_windows/1.2.1/source/) |
| `unicode-ident` | `1.0.27` | `(MIT OR Apache-2.0) AND Unicode-3.0` | [Published crate](https://docs.rs/crate/unicode-ident/1.0.27/source/) |
| `unicode-width` | `0.2.3` | `MIT OR Apache-2.0` | [Published crate](https://docs.rs/crate/unicode-width/0.2.3/source/) |
| `uniffi` | `0.33.0` | `MPL-2.0` | [Published crate](https://docs.rs/crate/uniffi/0.33.0/source/) |
| `uniffi_bindgen` | `0.33.0` | `MPL-2.0` | [Published crate](https://docs.rs/crate/uniffi_bindgen/0.33.0/source/) |
| `uniffi_core` | `0.33.0` | `MPL-2.0` | [Published crate](https://docs.rs/crate/uniffi_core/0.33.0/source/) |
| `uniffi_internal_macros` | `0.33.0` | `MPL-2.0` | [Published crate](https://docs.rs/crate/uniffi_internal_macros/0.33.0/source/) |
| `uniffi_macros` | `0.33.0` | `MPL-2.0` | [Published crate](https://docs.rs/crate/uniffi_macros/0.33.0/source/) |
| `uniffi_meta` | `0.33.0` | `MPL-2.0` | [Published crate](https://docs.rs/crate/uniffi_meta/0.33.0/source/) |
| `uniffi_parse_rs` | `0.33.0` | `MPL-2.0` | [Published crate](https://docs.rs/crate/uniffi_parse_rs/0.33.0/source/) |
| `uniffi_pipeline` | `0.33.0` | `MPL-2.0` | [Published crate](https://docs.rs/crate/uniffi_pipeline/0.33.0/source/) |
| `uniffi_udl` | `0.33.0` | `MPL-2.0` | [Published crate](https://docs.rs/crate/uniffi_udl/0.33.0/source/) |
| `ureq` | `3.6.1` | `MIT OR Apache-2.0` | [Published crate](https://docs.rs/crate/ureq/3.6.1/source/) |
| `ureq-proto` | `0.7.3` | `MIT OR Apache-2.0` | [Published crate](https://docs.rs/crate/ureq-proto/0.7.3/source/) |
| `utf8-zero` | `0.8.1` | `MIT OR Apache-2.0` | [Published crate](https://docs.rs/crate/utf8-zero/0.8.1/source/) |
| `utf8parse` | `0.2.2` | `Apache-2.0 OR MIT` | [Published crate](https://docs.rs/crate/utf8parse/0.2.2/source/) |
| `uuid` | `1.30.0` | `Apache-2.0 OR MIT` | [Published crate](https://docs.rs/crate/uuid/1.30.0/source/) |
| `version_check` | `0.9.5` | `MIT/Apache-2.0` | [Published crate](https://docs.rs/crate/version_check/0.9.5/source/) |
| `wasi` | `0.11.1+wasi-snapshot-preview1` | `Apache-2.0 WITH LLVM-exception OR Apache-2.0 OR MIT` | [Published crate](https://docs.rs/crate/wasi/0.11.1+wasi-snapshot-preview1/source/) |
| `wasip2` | `1.0.4+wasi-0.2.12` | `Apache-2.0 WITH LLVM-exception OR Apache-2.0 OR MIT` | [Published crate](https://docs.rs/crate/wasip2/1.0.4+wasi-0.2.12/source/) |
| `wasm-bindgen` | `0.2.131` | `MIT OR Apache-2.0` | [Published crate](https://docs.rs/crate/wasm-bindgen/0.2.131/source/) |
| `wasm-bindgen-macro` | `0.2.131` | `MIT OR Apache-2.0` | [Published crate](https://docs.rs/crate/wasm-bindgen-macro/0.2.131/source/) |
| `wasm-bindgen-macro-support` | `0.2.131` | `MIT OR Apache-2.0` | [Published crate](https://docs.rs/crate/wasm-bindgen-macro-support/0.2.131/source/) |
| `wasm-bindgen-shared` | `0.2.131` | `MIT OR Apache-2.0` | [Published crate](https://docs.rs/crate/wasm-bindgen-shared/0.2.131/source/) |
| `weedle2` | `5.0.0` | `MIT` | [Published crate](https://docs.rs/crate/weedle2/5.0.0/source/) |
| `winapi-util` | `0.1.11` | `Unlicense OR MIT` | [Published crate](https://docs.rs/crate/winapi-util/0.1.11/source/) |
| `windows` | `0.62.2` | `MIT OR Apache-2.0` | [Published crate](https://docs.rs/crate/windows/0.62.2/source/) |
| `windows-collections` | `0.3.2` | `MIT OR Apache-2.0` | [Published crate](https://docs.rs/crate/windows-collections/0.3.2/source/) |
| `windows-core` | `0.62.2` | `MIT OR Apache-2.0` | [Published crate](https://docs.rs/crate/windows-core/0.62.2/source/) |
| `windows-future` | `0.3.2` | `MIT OR Apache-2.0` | [Published crate](https://docs.rs/crate/windows-future/0.3.2/source/) |
| `windows-implement` | `0.60.2` | `MIT OR Apache-2.0` | [Published crate](https://docs.rs/crate/windows-implement/0.60.2/source/) |
| `windows-interface` | `0.59.3` | `MIT OR Apache-2.0` | [Published crate](https://docs.rs/crate/windows-interface/0.59.3/source/) |
| `windows-link` | `0.100.0` | `MIT OR Apache-2.0` | [Published crate](https://docs.rs/crate/windows-link/0.100.0/source/) |
| `windows-link` | `0.101.0` | `MIT OR Apache-2.0` | [Published crate](https://docs.rs/crate/windows-link/0.101.0/source/) |
| `windows-link` | `0.2.1` | `MIT OR Apache-2.0` | [Published crate](https://docs.rs/crate/windows-link/0.2.1/source/) |
| `windows-numerics` | `0.3.1` | `MIT OR Apache-2.0` | [Published crate](https://docs.rs/crate/windows-numerics/0.3.1/source/) |
| `windows-result` | `0.4.1` | `MIT OR Apache-2.0` | [Published crate](https://docs.rs/crate/windows-result/0.4.1/source/) |
| `windows-strings` | `0.5.1` | `MIT OR Apache-2.0` | [Published crate](https://docs.rs/crate/windows-strings/0.5.1/source/) |
| `windows-sys` | `0.101.0` | `MIT OR Apache-2.0` | [Published crate](https://docs.rs/crate/windows-sys/0.101.0/source/) |
| `windows-sys` | `0.61.2` | `MIT OR Apache-2.0` | [Published crate](https://docs.rs/crate/windows-sys/0.61.2/source/) |
| `windows-threading` | `0.2.1` | `MIT OR Apache-2.0` | [Published crate](https://docs.rs/crate/windows-threading/0.2.1/source/) |
| `winnow` | `1.0.5` | `MIT` | [Published crate](https://docs.rs/crate/winnow/1.0.5/source/) |
| `wit-bindgen` | `0.57.1` | `Apache-2.0 WITH LLVM-exception OR Apache-2.0 OR MIT` | [Published crate](https://docs.rs/crate/wit-bindgen/0.57.1/source/) |
| `xml` | `1.4.0` | `MIT` | [Published crate](https://docs.rs/crate/xml/1.4.0/source/) |
| `zbus` | `5.19.2` | `MIT` | [Published crate](https://docs.rs/crate/zbus/5.19.2/source/) |
| `zbus_macros` | `5.19.2` | `MIT` | [Published crate](https://docs.rs/crate/zbus_macros/5.19.2/source/) |
| `zbus_names` | `4.3.5` | `MIT` | [Published crate](https://docs.rs/crate/zbus_names/4.3.5/source/) |
| `zcheapstr` | `1.4.0` | `MIT` | [Published crate](https://docs.rs/crate/zcheapstr/1.4.0/source/) |
| `zerocopy` | `0.8.66` | `BSD-2-Clause OR Apache-2.0 OR MIT` | [Published crate](https://docs.rs/crate/zerocopy/0.8.66/source/) |
| `zerocopy-derive` | `0.8.66` | `BSD-2-Clause OR Apache-2.0 OR MIT` | [Published crate](https://docs.rs/crate/zerocopy-derive/0.8.66/source/) |
| `zmij` | `1.0.23` | `MIT` | [Published crate](https://docs.rs/crate/zmij/1.0.23/source/) |
| `zvariant` | `5.15.2` | `MIT` | [Published crate](https://docs.rs/crate/zvariant/5.15.2/source/) |
| `zvariant_derive` | `5.15.1` | `MIT` | [Published crate](https://docs.rs/crate/zvariant_derive/5.15.1/source/) |
| `zvariant_utils` | `4.2.1` | `MIT` | [Published crate](https://docs.rs/crate/zvariant_utils/4.2.1/source/) |
