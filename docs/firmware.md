# SecondBrain Note firmware execution

Firmware execution is blocked. The manufacturer documents updates for a physical SecondBrain Note through its app. As of 2026-12-30, this investigation has no firmware image and no board specification sufficient to boot one. The app downloads the image from an endpoint that requires a signed-in Genspark session. The `note-firmware` command checks a local path and exits with an error. It does not start a CPU, a bridge, or the protocol emulator.

## Update a physical Note

1. Sign in to the Genspark app on a phone and connect the SecondBrain Note over Bluetooth.
2. Charge the Note to at least 20%. Stop recording and let sync and Fast Transfer finish.
3. In **AI Notes**, open the device bar and go to **Device Details**. Open **Firmware version** to read the installed version. A red badge indicates that Genspark is offering an update for the connected device.
4. Select **Confirm Firmware Update**, then **Start Update**. Keep the app in front until **Update Complete** and wait for the Note to reconnect.

If the update fails, move the phone closer to the Note, reconnect, and use the retry option if it appears. The app chooses the offered update. The Help Center says that an up-to-date message means no update is offered at that moment. [Genspark Help Center](https://www.genspark.ai/helpcenter/secondbrain-note), [Genspark Shop update instructions](https://shop.genspark.ai/blogs/secondbrain-note/how-do-i-update-my-device-firmware)

## Obtain a host-executable image

The app update procedure installs firmware onto the recorder. Genspark's public instructions provide no export step, host image, or authorization for host execution. The download route in the next section is the app's own. No package contents, version choices, or published checksum are confirmed. The signed-in account and paired recorder above apply to physical updates. [Genspark Help Center](https://www.genspark.ai/helpcenter/secondbrain-note), [Genspark Terms of Service](https://www.genspark.ai/terms)

Genspark lists `support@genspark.ai` as the product support contact. An official distribution that permits local execution would need to identify the supported model and board revision, the image version and format, all required files, instructions for verifying integrity and authenticity, and the conditions for accessing and using the image. No supported download, file preparation, or integrity check can be documented until those details are available. [Genspark Shop safety and warranty guide](https://shop.genspark.ai/blogs/secondbrain-note/safety-warranty)

Keep any authorized image and files derived from it on local disk outside the checkout. Exclude them from Git and Git LFS, test fixtures, builds, CI, caches, logs, pull requests, packages, and releases. The command accepts an explicit path and inspects file metadata. It does not read image contents, copy the image, or fetch firmware. Use a local filesystem for the path and its parent directories, including any targets of symbolic links.

## How the app gets and sends the firmware

These findings come from static analysis of the Android app, version 3.2.8. No image was downloaded and no update was run.

| Step | Read in the app or measured | Inferred or unknown |
| --- | --- | --- |
| Check | `GET https://www.genspark.ai/api/hardware/firmware/check`. The app logs whether an update exists. | The required query parameters and the response schema are unknown. |
| Download | `GET https://www.genspark.ai/api/hardware/firmware/download`. The app has a `?firmware_id=` query string and logs the host of the returned URL. | The query string belongs to this request. The storage host is unknown. |
| Access | A request without a session returned HTTP 403 with `cf-mitigated: challenge` on 2026-12-30. | A signed-in session is required. This project does not bypass the challenge or extract session tokens. |
| Start | The app writes `*APP#upgrade#` followed by the file size, the packet size, and the packet count. | The order of the three fields was inferred from the order in which the code loads them. |
| Send | The recorder requests a packet with `*DEV#otareq#<status>#<number>#`. The app replies with `*APP#ota#<number>#<length>#<check>#` and the bytes. | |
| Check value | Protocol 18 and later uses CRC-32 for each packet. Earlier protocols use an 8-bit sum. | |
| Stop | The app writes `*APP#otactrl#0#`. The recorder replies with `*DEV#otactrl#`. | |
| Version | `*APP#version#` returns two text fields. | The meaning of the second field is unknown. |

The app reads the image as raw bytes at packet offsets. The transfer code examined does not parse a header, name a CPU, or decrypt the file. The recorder reports separate errors for the version, device code, `idMark`, SKU, file size, and whole-file verification. Those errors suggest that the image carries identity and integrity data. The app cannot reveal the layout.

### Supply an image

Save the image outside the checkout. Record its SHA-256 digest, the firmware version, and how you obtained it. The first analysis must answer these questions before anyone writes a board description:

1. Is the image encrypted or compressed as a whole? An encrypted image cannot run in Renode without the key held by the recorder.
2. Which instruction set does the code use? Renode can run the image only if it supports that CPU. Several audio chip vendors use private instruction sets.
3. Where are the load address, vector table, and separate cores or radio images?
4. Which code runs from the chip's boot ROM? An update image normally omits that ROM.

## Check a local path

From the checkout root, run the command with the path supplied by your authorized distribution. The command below uses a placeholder path.

```sh
cargo run --locked --offline -p note-firmware -- --image '/absolute/path/to/local/firmware'
```

`--help` lists the arguments. The command exits with status `2` for a usage error and status `1` when a supplied image path fails preflight. Failures go to standard error and point to this guide.

| Diagnostic | What to check |
| --- | --- |
| Pass a local firmware image path | Supply a file path with `--image`. Quote paths that contain spaces. |
| URL or network path | Use the path to your local copy on disk. |
| Image file was not found | Check the path, including the filename. |
| Cannot access or inspect the firmware image path | Check the path and the file and directory permissions. |
| Path must point to a regular file | Pass the file itself. |
| Image file is empty | Check your local copy against the distributor's instructions. |
| Image format and board profile are unverified | The file exists and is nonempty. No image version, checksum, compatibility, or boot was verified. |

No firmware bridge endpoint is available. There is no command for either mobile app to connect to running firmware yet.

## Hardware and runtime evidence

| Question | Evidence available |
| --- | --- |
| Device identity | The SDK observes the advertisement for SKU `602` and protocol `24`. The FCC filing identifies a SecondBrain Note from MAINFUNC PTE. LTD as model `GSA011`, FCC ID `2BVQJ-GSA011`. The filing does not link that model and board revision to SKU `602`. Protocol `24` identifies the wire protocol. [SDK device notes](PROTOCOL.md), [FCC filing mirror](https://fccid.io/2BVQJ-GSA011) |
| Firmware and board | The public Bluetooth LE report lists neither a hardware nor a software version and does not identify an SoC or CPU. A boot artifact, reset and boot sequence, boot ROM requirements, flash and RAM layout, peripheral register map, clocks, and interrupt wiring all remain unconfirmed. [Bluetooth LE test report excerpt](https://manuals.plus/m/467b349e40c1d09c75e96b21f5b141be60373c3f4d59fb4454345ef0b0a8c931) |
| Peripherals | Vendor material describes microphones, recording controls, Bluetooth, and Wi-Fi Fast Transfer. The FCC filing supplies radio test data. Neither establishes the board wiring, audio and storage controllers, or where the BLE and Wi-Fi stacks run. [Genspark Help Center](https://www.genspark.ai/helpcenter/secondbrain-note), [Genspark Shop microphone guide](https://shop.genspark.ai/blogs/secondbrain-note/where-are-the-microphones), [FCC filing mirror](https://fccid.io/2BVQJ-GSA011) |
| Renode | A machine needs a CPU and memory. Renode defines the board's devices and connections through a platform description. The published board examples do not establish a board for this model. A Renode implementation needs the board's actual CPU, memory map, boot path, and peripheral interfaces. [Renode machine documentation](https://renode.readthedocs.io/en/latest/basic/machines.html), [Renode supported boards](https://renode.readthedocs.io/en/latest/introduction/supported-boards.html) |
| QEMU | Its Arm system documentation makes it a candidate if the board and CPU are confirmed to match a supported machine or a documented machine can be added. There is no evidence that the Note boots as an existing QEMU machine. [QEMU Arm system documentation](https://www.qemu.org/docs/master/system/target-arm) |

The implementation has one host-side boundary for the local path check. No board, CPU, or image format is selected while these details are unverified. A firmware bridge needs to carry requests to the emulated peripherals and return responses generated by the running firmware.

### Research access and fallbacks

- Firecrawl retrieved the manufacturer's Help Center, shop update instructions, safety and warranty guide, terms, and the product page's sign-in screen. The sign-in screen supplied no host image information. [Genspark product portal](https://www.genspark.ai/secondbrain-note)
- The official FCC search page returned an access denial via Firecrawl and was inaccessible with the built-in web reader. The FCC filing mirror supplied the record, including the certification and exhibit index. [FCC ID search](https://www.fcc.gov/oet/ea/fccid), [FCC filing mirror](https://fccid.io/2BVQJ-GSA011)
- The built-in web reader was used after Firecrawl encountered access checks on both internal-photo exhibits, the manual, the WLAN test report, and the confidentiality letter at the FCC filing mirror. The photos and manual remained inaccessible through the mirror and the FCC attachment viewer. The WLAN result supplied exhibit metadata. The FCC filing mirror and the public text copy of the confidentiality letter identify a request to withhold schematics, block diagram, parts list, and operational description. The BT LE report text came from a public copy of the exhibit. [Internal photos 9341224](https://fccid.io/2BVQJ-GSA011/Internal-Photos/InternalPhotos-9341224), [Internal photos 9341282](https://fccid.io/2BVQJ-GSA011/Internal-Photos/Internal-photos-9341282), [Manual](https://fccid.io/2BVQJ-GSA011/User-Manual/User-Manual-9341231), [WLAN test report](https://fccid.io/2BVQJ-GSA011/Test-Report/2-4G-WLAN-9341216), [Confidentiality letter](https://fccid.io/2BVQJ-GSA011/Letter/FCC-Short-Long-Term-Confidentiality-Request-Rev4-1-9341281), [Letter text](https://manuals.plus/m/665636cb74860bc7a88effc39c485b4f9edddd414d665a05215f0ac17976fac2)
- An alternate certification mirror and the bare shop product URL were also inaccessible with the built-in web reader after Firecrawl returned no content or a rate limit. Firecrawl was also rate limited for the active product listing, which the built-in web search could read. [Alternate certification mirror](https://fcc.report/FCC-ID/2BVQJ-GSA011), [Shop URL](https://shop.genspark.ai/products/secondbrain-note), [Active product listing](https://shop.genspark.ai/products/secondbrain-note-sale)

## Verify execution

Run the preflight regression tests without the recorder or a firmware image.

```sh
cargo test --locked --offline -p note-firmware
```

On macOS 27.4 with Apple silicon and Rust 1.99.1, all four CLI tests passed. They cover help, missing paths, directories, empty files, remote path syntax, and repeated rejection of a nonempty synthetic file. The diagnostic path produces no session output and preserves the input. These are checks of the local path boundary.

The same host passed the package's format and Clippy checks and type-checked the package and its tests for Linux and Windows. The Linux and Windows commands below use cross-compilation targets.

```sh
cargo fmt -p note-firmware -- --check
cargo clippy --locked --offline -p note-firmware --all-targets -- -D warnings
cargo check --locked --offline -p note-firmware --all-targets --target x86_64-unknown-linux-gnu
cargo check --locked --offline -p note-firmware --all-targets --target x86_64-pc-windows-msvc
```

All five execution gates are blocked. Retain sanitized evidence for each when model documentation and a permitted image become available.

1. Verify the image version and digest against the manufacturer's documentation. Record instruction addresses and startup events that tie the execution to that image.
2. Show that firmware accesses the virtual peripherals. Correlate a button and deterministic audio input with a recording-state change and a write to virtual storage.
3. Use the public SDK in the Android app and in the iOS app. Match commands from each app to firmware-generated responses over the bridge.
4. Verify recording controls, state events, file contents, disconnect and reconnect, and a headless restart in isolated sessions.
5. Stop the firmware CPU during a connected session. Send a fresh command and verify that the response stops too.
