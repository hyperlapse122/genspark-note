use std::path::Path;
use std::process::{Command, Output};
use std::{fs, str};

fn preflight(path: &Path) -> Output {
    Command::new(env!("CARGO_BIN_EXE_note-firmware"))
        .arg("--image")
        .arg(path)
        .output()
        .expect("run firmware preflight")
}

fn assert_rejected(output: Output, reason: &str) {
    assert_eq!(output.status.code(), Some(1));
    assert!(output.stdout.is_empty(), "must not announce a session");
    let diagnostic = str::from_utf8(&output.stderr).unwrap();
    assert!(diagnostic.contains(reason), "{diagnostic}");
    assert!(diagnostic.contains("docs/firmware.md"), "{diagnostic}");
}

#[test]
fn rejects_missing_and_invalid_files() {
    let root = tempfile::tempdir().unwrap();
    let image = root.path().join("empty candidate");
    fs::write(&image, []).unwrap();

    assert_rejected(
        preflight(&root.path().join("missing candidate")),
        "file was not found",
    );
    assert_rejected(preflight(root.path()), "regular file");
    assert_rejected(preflight(&image), "file is empty");
}

#[test]
fn refuses_remote_inputs_before_inspecting_a_file() {
    for value in [
        "https://firmware.invalid/image",
        "file:///tmp/image",
        "//firmware.invalid/share/image",
        r"\\firmware.invalid\share\image",
        r"\\?\UNC\firmware.invalid\share\image",
    ] {
        let output = preflight(Path::new(value));
        let diagnostic = str::from_utf8(&output.stderr).unwrap();
        assert!(!diagnostic.contains(value), "{diagnostic}");
        assert_rejected(output, "URL or network path");
    }
}

#[test]
fn a_nonempty_file_cannot_open_a_firmware_session() {
    let root = tempfile::tempdir().unwrap();
    let image = root.path().join("candidate with spaces");
    let bytes = b"synthetic bytes, not a firmware image";
    fs::write(&image, bytes).unwrap();

    for _ in 0..2 {
        assert_rejected(preflight(&image), "Firmware execution is unavailable");
    }
    assert_eq!(fs::read(&image).unwrap(), bytes);
    assert_eq!(fs::read_dir(root.path()).unwrap().count(), 1);
}

#[test]
fn help_and_missing_argument_point_to_the_guide() {
    let cli = env!("CARGO_BIN_EXE_note-firmware");
    let help = Command::new(cli).arg("--help").output().unwrap();
    assert!(help.status.success());
    assert!(help.stderr.is_empty());
    let help = str::from_utf8(&help.stdout).unwrap();
    assert!(help.contains("--image <PATH>"));
    assert!(help.contains("docs/firmware.md"));

    let missing = Command::new(cli).output().unwrap();
    assert_eq!(missing.status.code(), Some(2));
    assert!(missing.stdout.is_empty());
    let diagnostic = str::from_utf8(&missing.stderr).unwrap();
    assert!(diagnostic.contains("--image <PATH>"));
    assert!(diagnostic.contains("docs/firmware.md"));
}
