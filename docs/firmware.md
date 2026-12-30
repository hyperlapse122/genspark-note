# SecondBrain Note firmware emulator

`note-firmware` runs the manufacturer's firmware image in [Renode](https://renode.io) without changing it. The firmware boots, sleeps and wakes, reacts to its key, records from a synthetic microphone and writes the recording to an exFAT card image. The Rust `note_sdk::Session` can connect to it over a modeled Bluetooth LE baseband and speak the real protocol with the firmware. The Android and iOS apps cannot connect to it. For a model that they can connect to, use [`note-emulator`](emulator.md).

You supply the firmware, the chip's mask ROM and the chip key. None of them is in this repository.

## Run the firmware

### Collect the files

| File | Where it comes from |
| --- | --- |
| Firmware image | The Genspark download endpoint, from a browser that is signed in to your account. See [how the app gets the firmware](#how-the-app-gets-and-sends-the-firmware). |
| Mask ROM, 131,072 bytes | `rom.lst`, a disassembly listing of the BR28 mask ROM in [Buddie-AI/Buddie](https://github.com/Buddie-AI/Buddie). Convert it with the script below. |
| Chip key, 16 bits | The key that the flash controller uses to descramble the application. This project does not publish it. |
| Card image | An empty exFAT volume that you create. |

Keep these files on local disk outside the checkout. Do not add the image, the ROM, the key or anything derived from them to Git, tests, CI, logs, pull requests, packages or releases.

Save this script outside the checkout and run it as `python3 rom.py rom.lst rom.bin`:

```python
import re, sys
rom = {}
for line in open(sys.argv[1], errors='replace'):
    if m := re.match(r'\s*([0-9a-f]+):\s+((?:[0-9a-f]{2} )*[0-9a-f]{2})\s', line):
        rom.update(enumerate(bytes.fromhex(m[2]), int(m[1], 16)))
open(sys.argv[2], 'wb').write(bytes(rom.get(at, 0) for at in range(0x20000)))
```

Create the card with [exfatprogs](https://github.com/exfatprogs/exfatprogs). The volume starts at the first sector, without a partition table.

```sh
truncate -s 512M card.img
mkfs.exfat card.img
```

### Make a recording

Install Renode 1.17.1 and put `renode` on `PATH`. From the checkout root, run:

```sh
cargo run --locked -p note-firmware -- \
	--image /path/to/image.bin --rom /path/to/rom.bin --key <HEX> \
	--card /path/to/card.img --registered --record
```

The session holds the key to boot, presses it to start a recording of a 1 kHz tone, and presses it again to stop. It takes 70 to 90 seconds and ends with `none`, which means that neither core stopped on a fault. The card then holds a `.raw` recording and the index `uxfile.dat`. The card is the only input that the emulator writes to.

`--registered` starts the recorder with two settings: the one that marks it as owned and its Bluetooth name. Without the first, the firmware does not start a recording.

### Connect the SDK

Replace `--record` with `--radio <PORT>`. The recorder boots and keeps running, and the Renode monitor stays open.

```sh
cargo run --locked -p note-firmware -- \
	--image /path/to/image.bin --rom /path/to/rom.bin --key <HEX> \
	--card /path/to/card.img --registered --radio 7602
```

In your Rust program, connect a `Central` to the port. It is the transport of the session and also its clock:

```rust
use std::sync::Arc;
use note_firmware::Central;
use note_sdk::Session;

let radio = Arc::new(Central::new(7602)?);
let session = Session::with_clock(radio.clone(), radio, owner, directory, app_key, auth_key)?;
let device = session.scan(10_000)?.pop().expect("a Note");
session.connect(device, false)?;
```

The firmware checks the same two keys as a recorder does, so you need [the keys of its owner](desktop.md). `Central::lose` breaks the link without a goodbye. To press the recorder's key, enter `include @press.resc` in the monitor.

All timeouts use the emulator's time. That time passes only while the session waits for something, so a slow or busy computer makes a run longer but does not cause a timeout. The board stands still between two calls. While no `Central` is connected, the board runs freely.

### Control the recorder yourself

Without `--record`, the Renode monitor opens with the board paused at the first instruction. `--script <PATH>` runs a Renode script and exits. [`record.resc`](../crates/note-firmware/renode/record.resc) is an example.

| Monitor command | Effect |
| --- | --- |
| `emulation RunFor "1.2"` | Run for 1.2 virtual seconds |
| `sysbus.sfr Pin "PB1" 0` | Press the key. Use `1` to release it. |
| `sysbus.sfr MicHz 1000`, `sysbus.sfr MicLevel 0.25` | Set the tone's frequency and its level relative to full scale |
| `sysbus.sfr BatteryMillivolts 3700` | Set the battery voltage |
| `sysbus.sfr SerialLog` | List the LED colors that the firmware sent |
| `sysbus.cpu Fault` | Show why a core stopped, or `none` |

A key press must last about 2.2 seconds. Wait about 1.2 seconds after boot before the first one.

### Resolve errors

The command exits with status `2` for a usage error and `1` when it cannot run the session.

| Message | What to do |
| --- | --- |
| The header does not name SKU 602 | Pass the update image for the SecondBrain Note as downloaded. |
| The mask ROM file has *n* bytes | Convert the listing again with the script above. |
| Renode was not found | Install Renode and add it to `PATH`. |
| `undefined instruction` at `pc=6000100`, then status 3 | The chip key is wrong. |
| `CPU stopped` at another address | The firmware reached an instruction or a register that the board model lacks. The message names it. |

## What runs and what stands in

| Part | In the emulator |
| --- | --- |
| Both application cores (Jieli JL701N, BR28, `pi32v2`) | Execute the image and the mask ROM instruction by instruction. An instruction without known semantics stops the core. |
| Interrupts, timers, DMA, MMU, internal flash, SPI, GPIO, battery ADC, watchdog, RTC, CRC | Modeled as far as this image uses them |
| Microphone converter, Fourier engine, math coprocessor | Modeled. The input is a synthetic tone. |
| Storage chip | Modeled as an eMMC part. Its contents are your card image. |
| Power core (P11) | **Not executed.** It has a different instruction set. A stand-in answers its mailbox and runs the low-power timer. |
| Bluetooth LE baseband | Modeled for one advertiser and one connection. The link layer, the host stack, GATT and the recorder's protocol are the firmware's own code. The model moves their packets to and from `Central`. Every packet arrives. Radio frequency, channel hopping, whitening, access addresses, CRC and encryption are not modeled. |
| Classic Bluetooth | **Not modeled** |
| Wi-Fi coprocessor | **Not modeled.** `Central` reports a network error for a Wi-Fi import. |
| Bootloader | Not part of an update image. The emulator sets the values that it hands to the application. |

These points are inferred from how the firmware uses them. No chip manual or recorder confirmed them:

- The meaning of the math coprocessor modes, the Fourier engine's output gain, and the converter scales. The 1 kHz tone comes back at 1 kHz and about 1.8 times its input level. The level difference is unexplained.
- The bootloader's hand-off values, the flash and eMMC identities, and the setting that means "registered".
- The interrupt nesting rules and the speed of 300 million instructions per second. At 96 million, encoding fell behind the microphone and the recording never stopped.
- That the ROM listing, which comes from another product with the same chip family, matches the recorder's ROM.
- The registers and the parameter block of the baseband, and the setting that holds the Bluetooth name.
- The instruction semantics, which come from [jvitkauskas/pi32v2-isa](https://github.com/jvitkauskas/pi32v2-isa) (CC0-1.0).

## The image

| Fact | Value |
| --- | --- |
| File | `OTA_T2617_GSPK_A1_SV1.4.6_0A89-15E91C8B_20261102.bin`, 763,122 bytes |
| SHA-256 | `b045e3efb5d277b68bdebf41bac59b95657246de3f9e0699ec0d8f752b042c5d` |
| Header | 20 bytes of text: `<<`, SKU `602`, `GSPK`, `HWA1`, `1.4.7`, `>>`. The file name and the download ID say 1.4.6. |
| Payload | The application, scrambled in 32-byte blocks. The chip descrambles it while reading, and the emulator does the same. |
| Location | Internal flash offset `0x10000`, mapped at `0x06000000`. Execution starts at `0x06000100`. |

`fsck.exfat` reports a wrong name hash for the files that the firmware creates and no other error. The firmware computes that hash differently from the exFAT specification, and calculating its algorithm by hand gives the stored values.

## How the emulator is built

`note-firmware` joins the files in [`crates/note-firmware/renode`](../crates/note-firmware/renode) in a temporary directory and starts Renode there. `cpu.cs` is the processor, `peripherals.cs` the devices, `radio.cs` the Bluetooth baseband and `br28.repl` the board. [`central.rs`](../crates/note-firmware/src/central.rs) is the other end of the connection. It shares its ATT client, `note-gatt`, with the Linux transport of `note-desktop`. [`scripts/generate-pi32v2.py`](../scripts/generate-pi32v2.py) generates `isa-table.txt` and `isa-exec.txt` from `pi32v2.toml`:

```sh
python3 scripts/generate-pi32v2.py /path/to/pi32v2.toml
```

The checked-in files come from `pi32v2.toml` at commit [`3608ed1`](https://github.com/jvitkauskas/pi32v2-isa/blob/3608ed19bc21324f8ecfe79cc0018d05e43d9563/isa/pi32v2.toml).

## Verify execution

The ordinary tests use synthetic files and need neither Renode nor an image. The recording test and the protocol tests are ignored unless you ask for them:

```sh
export NOTE_FIRMWARE_IMAGE=/path/to/image.bin NOTE_FIRMWARE_ROM=/path/to/rom.bin
export NOTE_FIRMWARE_KEY=<HEX> NOTE_FIRMWARE_CARD=/path/to/empty-card.img
cargo test --locked -p note-firmware --test record -- --ignored
```

The recording test copies the card, makes the recording, and checks four results. The image is unchanged. The index names one recording with its size. The CRC-32 that the firmware stored matches the file. `note-audio` reads the packets as Opus.

The protocol tests also need the SDK keys in `NOTE_APP_KEY` and `NOTE_AUTH_AES_KEY_HEX`:

```sh
cargo test --locked -p note-firmware --test protocol -- --ignored
```

| Test | What it checks |
| --- | --- |
| `a_recording_streams_and_imports_and_the_session_connects_again` | Scan, authenticate, read the battery, record, stop, list and import over BLE. The import matches the firmware's CRC-32 and starts with the streamed audio. A new connection lists the same file. |
| `the_firmware_records_on_without_a_link_and_is_silent_without_a_cpu` | Lose the link during a recording, reconnect, receive live audio again and stop. Then halt both cores. The next request must end with `NoReply`. |
| `the_key_of_the_recorder_starts_and_stops_a_take` | Press the recorder's key twice. The session follows both changes. |

| Gate | Status |
| --- | --- |
| 1. The identified image executes | Passed |
| 2. The key and a known audio input produce a recording on virtual storage | Passed |
| 3. Each app exchanges commands with the firmware | Passed for the Rust `Session`, which the apps use through their bindings. Open for the Android and iOS apps, which have no transport to this emulator. |
| 4. File transfer, disconnect, reconnect and restart | Passed over BLE for transfer, disconnect and reconnect. Open for Wi-Fi and for a restart of the recorder. |
| 5. Responses stop when the firmware CPU stops | Passed |

## Update a physical Note

1. Sign in to the Genspark app on a phone and connect the SecondBrain Note over Bluetooth.
2. Charge the Note to at least 20%. Stop recording and let sync and Fast Transfer finish.
3. In **AI Notes**, open the device bar and go to **Device Details**. Open **Firmware version** to read the installed version. A red badge indicates that Genspark is offering an update for the connected device.
4. Select **Confirm Firmware Update**, then **Start Update**. Keep the app in front until **Update Complete** and wait for the Note to reconnect.

If the update fails, move the phone closer to the Note, reconnect, and use the retry option if it appears. The app chooses the offered update. The Help Center says that an up-to-date message means no update is offered at that moment. [Genspark Help Center](https://www.genspark.ai/helpcenter/secondbrain-note), [Genspark Shop update instructions](https://shop.genspark.ai/blogs/secondbrain-note/how-do-i-update-my-device-firmware)

## How the app gets and sends the firmware

These findings come from static analysis of the Android app, version 3.2.8, and from one download in a signed-in browser on 2026-12-30. No update was run.

| Step | Read in the app or measured | Inferred or unknown |
| --- | --- | --- |
| Check | `GET https://www.genspark.ai/api/hardware/firmware/check?current_version=0.0.1&device_type=genhalo` offers the current image. | |
| Download | `GET https://www.genspark.ai/api/hardware/firmware/download?firmware_id=genhalo_v1.4.6` returns JSON with `data.download_url`, `file_size` and `md5`. Open that URL to get the file. | |
| Access | A request without a session returned HTTP 403 with `cf-mitigated: challenge`. | You need a signed-in browser. This project does not bypass the challenge or extract session tokens. |
| Start | The app writes `*APP#upgrade#` followed by the file size, the packet size, and the packet count. | The order of the three fields was inferred from the order in which the code loads them. |
| Send | The recorder requests a packet with `*DEV#otareq#<status>#<number>#`. The app replies with `*APP#ota#<number>#<length>#<check>#` and the bytes. | |
| Check value | Protocol 18 and later uses CRC-32 for each packet. Earlier protocols use an 8-bit sum. | |
| Stop | The app writes `*APP#otactrl#0#`. The recorder replies with `*DEV#otactrl#`. | |
| Version | `*APP#version#` returns two text fields. | The meaning of the second field is unknown. |

The app reads the image as raw bytes at packet offsets and does not parse or decrypt it. The recorder reports separate errors for the version, device code, `idMark`, SKU, file size, and whole-file verification.

## Device identity

The SDK observes the advertisement for SKU `602` and protocol `24`. The FCC filing identifies a SecondBrain Note from MAINFUNC PTE. LTD as model `GSA011`, FCC ID `2BVQJ-GSA011`. The image header names SKU `602`. The filing does not link its model to that SKU. [SDK device notes](PROTOCOL.md), [FCC filing mirror](https://fccid.io/2BVQJ-GSA011)
