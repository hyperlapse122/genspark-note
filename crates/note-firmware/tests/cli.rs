use std::ffi::OsStr;
use std::path::{Path, PathBuf};
use std::process::{Command, Output};
use std::{fs, str};

use note_firmware::{FirmwareError, Run, Session};

struct Files {
    root: tempfile::TempDir,
    image: PathBuf,
    rom: PathBuf,
}

/// A header and nothing else.
fn synthetic_image() -> Vec<u8> {
    let mut image = b"<<602GSPKtest>>".to_vec();
    image.resize(0x1000, 0);
    image
}

/// Synthetic files that pass the size checks. They hold no firmware.
fn files() -> Files {
    let root = tempfile::tempdir().unwrap();
    let image = root.path().join("synthetic image");
    let rom = root.path().join("synthetic rom");
    fs::write(&image, synthetic_image()).unwrap();
    fs::write(&rom, vec![0; 0x2_0000]).unwrap();
    Files { root, image, rom }
}

fn cli(image: &Path, rom: &Path, extra: &[&OsStr]) -> Output {
    Command::new(env!("CARGO_BIN_EXE_note-firmware"))
        .args([OsStr::new("--image"), image.as_os_str()])
        .args([OsStr::new("--rom"), rom.as_os_str()])
        .args(["--key", "0x1234"])
        .args(extra)
        .env("PATH", "")
        .output()
        .expect("run note-firmware")
}

fn assert_rejected(output: Output, reason: &str) {
    assert_eq!(output.status.code(), Some(1));
    assert!(output.stdout.is_empty(), "must not announce a session");
    let diagnostic = str::from_utf8(&output.stderr).unwrap();
    assert!(diagnostic.contains(reason), "{diagnostic}");
    assert!(diagnostic.contains("docs/firmware.md"), "{diagnostic}");
}

#[test]
fn rejects_files_that_cannot_be_an_image_or_a_rom() {
    let Files { root, image, rom } = files();
    let empty = root.path().join("empty");
    fs::write(&empty, []).unwrap();
    let large = root.path().join("large");
    fs::write(&large, vec![0; 0x20_0000]).unwrap();

    let missing = root.path().join("missing");
    assert_rejected(
        cli(&missing, &rom, &[]),
        "firmware image file was not found",
    );
    assert_rejected(cli(root.path(), &rom, &[]), "regular file");
    assert_rejected(cli(&empty, &rom, &[]), "firmware image file is empty");
    assert_rejected(cli(&large, &rom, &[]), "does not fit");
    assert_rejected(cli(&rom, &rom, &[]), "does not name SKU 602");
    assert_rejected(cli(&image, &missing, &[]), "mask ROM file was not found");
    assert_rejected(cli(&image, &image, &[]), "mask ROM has 131072 bytes");
}

#[test]
fn refuses_remote_inputs_before_inspecting_a_file() {
    let Files { rom, .. } = files();
    for value in [
        "https://firmware.invalid/image",
        "file:///tmp/image",
        "//firmware.invalid/share/image",
        r"\\firmware.invalid\share\image",
        r"\\?\UNC\firmware.invalid\share\image",
    ] {
        let output = cli(Path::new(value), &rom, &[]);
        let diagnostic = str::from_utf8(&output.stderr).unwrap();
        assert!(!diagnostic.contains(value), "{diagnostic}");
        assert_rejected(output, "URL or network path");
    }
}

#[test]
fn a_recording_needs_a_card_of_whole_sectors() {
    let Files { root, image, rom } = files();
    let record = OsStr::new("--record");
    assert_rejected(cli(&image, &rom, &[record]), "Add --card");

    let card = root.path().join("card");
    fs::write(&card, [0; 513]).unwrap();
    assert_rejected(
        cli(
            &image,
            &rom,
            &[record, OsStr::new("--card"), card.as_os_str()],
        ),
        "multiple of 512",
    );
}

#[test]
fn says_when_renode_is_missing_and_leaves_the_inputs_alone() {
    let Files { root, image, rom } = files();
    assert_rejected(cli(&image, &rom, &[]), "Install Renode");
    assert_eq!(fs::read(&image).unwrap(), synthetic_image());
    assert_eq!(fs::read_dir(root.path()).unwrap().count(), 2);
}

#[test]
fn a_failed_emulator_fails_the_session() {
    let Files {
        root: _root,
        image,
        rom,
    } = files();
    let session = Session {
        image,
        rom,
        key: 0x1234,
        card: None,
        registered: true,
        run: Run::Monitor,
    };
    // This program exits with a usage error for the arguments meant for Renode.
    let result = session.run_with(OsStr::new(env!("CARGO_BIN_EXE_note-firmware")));
    assert!(
        matches!(result, Err(FirmwareError::Renode(_))),
        "{result:?}"
    );
}

#[test]
fn help_and_usage_errors_point_to_the_guide() {
    let cli = env!("CARGO_BIN_EXE_note-firmware");
    let help = Command::new(cli).arg("--help").output().unwrap();
    assert!(help.status.success());
    assert!(help.stderr.is_empty());
    let help = str::from_utf8(&help.stdout).unwrap();
    for argument in [
        "--image <PATH>",
        "--rom <PATH>",
        "--key <HEX>",
        "docs/firmware.md",
    ] {
        assert!(help.contains(argument), "{argument}");
    }

    let missing = Command::new(cli).output().unwrap();
    assert_eq!(missing.status.code(), Some(2));
    assert!(missing.stdout.is_empty());
    assert!(str::from_utf8(&missing.stderr)
        .unwrap()
        .contains("docs/firmware.md"));

    let key = Command::new(cli)
        .args(["--image", "a", "--rom", "b", "--key", "12345"])
        .output()
        .unwrap();
    assert_eq!(key.status.code(), Some(2));
    assert!(str::from_utf8(&key.stderr).unwrap().contains("hexadecimal"));
}
