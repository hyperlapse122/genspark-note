//! Runs a user-supplied SecondBrain Note firmware image, unmodified, in Renode.

mod central;

pub use central::Central;

use std::error::Error;
use std::ffi::OsStr;
use std::fmt;
use std::fs;
use std::io::{self, Read};
use std::path::{Component, Path, PathBuf, Prefix};
use std::process::{Command, ExitStatus, Stdio};

pub const GUIDE: &str = "docs/firmware.md";

const CPU: &str = include_str!("../renode/cpu.cs");
const ISA_EXEC: &str = include_str!("../renode/isa-exec.txt");
const ISA_TABLE: &str = include_str!("../renode/isa-table.txt");
const PERIPHERALS: &str = include_str!("../renode/peripherals.cs");
const RADIO: &str = include_str!("../renode/radio.cs");
const BOARD: &str = include_str!("../renode/br28.repl");
/// Presses the key to boot, record and stop. Needs a card.
const RECORD: &str = include_str!("../renode/record.resc");
/// Presses the key to boot and leaves the recorder running.
const RADIO_ON: &str = include_str!("../renode/radio.resc");
/// A key press for the monitor of a running recorder.
const PRESS: &str = include_str!("../renode/press.resc");

/// The transport header in front of the scrambled application: `<<`, SKU, vendor, hardware, version, `>>`.
const HEADER: u64 = 0x14;
const HEADER_START: &[u8] = b"<<602GSPK";
/// Flash between the application's offset and the settings area.
const APPLICATION: u64 = 0x1f_c000 - 0x1_0000;
const ROM: u64 = 0x2_0000;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Input {
    Image,
    Rom,
    Card,
    Script,
}

impl fmt::Display for Input {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::Image => "firmware image",
            Self::Rom => "mask ROM",
            Self::Card => "card image",
            Self::Script => "Renode script",
        })
    }
}

#[derive(Debug)]
pub enum FirmwareError {
    PathRequired(Input),
    NonLocalPath(Input),
    NotFound(Input),
    Metadata(Input, io::Error),
    NotAFile(Input),
    Empty(Input),
    UnsupportedPath(Input),
    ImageHeader,
    ImageSize(u64),
    RomSize(u64),
    CardSize(u64),
    CardRequired,
    RenodeNotFound,
    Launch(io::Error),
    Renode(ExitStatus),
}

impl fmt::Display for FirmwareError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::PathRequired(input) => write!(f, "The {input} path is empty. Pass a local file."),
            Self::NonLocalPath(input) => write!(
                f,
                "The {input} path is a URL or network path. Pass a file on local disk."
            ),
            Self::NotFound(input) => write!(f, "The {input} file was not found. Check the path."),
            Self::Metadata(input, error) if error.kind() == io::ErrorKind::PermissionDenied => {
                write!(
                    f,
                    "Cannot access the {input} path. Check file and directory permissions."
                )
            }
            Self::Metadata(input, _) => {
                write!(f, "Cannot inspect the {input} path. Check the path.")
            }
            Self::NotAFile(input) => write!(f, "The {input} path must point to a regular file."),
            Self::Empty(input) => write!(f, "The {input} file is empty. Check your local copy."),
            Self::UnsupportedPath(input) => write!(
                f,
                "Renode cannot read the {input} path. Use a path without quotation marks."
            ),
            Self::ImageHeader => write!(
                f,
                "The firmware image header does not name SKU 602. Pass an update image for the SecondBrain Note."
            ),
            Self::ImageSize(size) => write!(
                f,
                "The firmware image has {size} bytes, which does not fit the application area."
            ),
            Self::RomSize(size) => write!(
                f,
                "The mask ROM file has {size} bytes. The JL701N mask ROM has {ROM} bytes."
            ),
            Self::CardSize(size) => write!(
                f,
                "The card image has {size} bytes. Its size must be a multiple of 512."
            ),
            Self::CardRequired => write!(f, "The recording demo needs a card. Add --card."),
            Self::RenodeNotFound => write!(
                f,
                "Renode was not found. Install Renode and add it to PATH."
            ),
            Self::Launch(_) => write!(f, "Cannot start the Renode session."),
            Self::Renode(status) => write!(f, "Renode stopped with {status}."),
        }?;
        write!(f, " See {GUIDE}.")
    }
}

impl Error for FirmwareError {
    fn source(&self) -> Option<&(dyn Error + 'static)> {
        match self {
            Self::Metadata(_, error) | Self::Launch(error) => Some(error),
            _ => None,
        }
    }
}

/// What to do after the board is ready.
#[derive(Clone, Debug, Default)]
pub enum Run {
    /// Leave the Renode monitor open with the board paused.
    #[default]
    Monitor,
    /// Boot, keep running and let a [`Central`] connect through this loopback port. The monitor
    /// stays open.
    Radio(u16),
    /// Boot, record for a few seconds, stop, then exit.
    Record,
    /// Run the user's Renode script, then exit.
    Script(PathBuf),
}

/// Inputs of one emulator session. Only `card` is written to.
#[derive(Clone, Debug)]
pub struct Session {
    pub image: PathBuf,
    pub rom: PathBuf,
    /// Chip key of the flash scrambler.
    pub key: u16,
    pub card: Option<PathBuf>,
    /// Start with the settings of a recorder in use: its name, and that it has an owner.
    pub registered: bool,
    pub run: Run,
}

impl Session {
    /// Check the inputs, build the board in a temporary directory and run Renode until it exits.
    pub fn run(&self) -> Result<(), FirmwareError> {
        self.run_with(OsStr::new("renode"))
    }

    pub fn run_with(&self, renode: &OsStr) -> Result<(), FirmwareError> {
        let board = tempfile::tempdir().map_err(FirmwareError::Launch)?;
        let settings = board.path().join("settings.bin");
        let start = self.start_script(&settings)?;
        let script = match &self.run {
            Run::Monitor | Run::Radio(_) => None,
            Run::Record => Some(RECORD.to_owned()),
            Run::Script(path) => {
                check(Input::Script, path)?;
                let text = fs::read_to_string(path)
                    .map_err(|error| FirmwareError::Metadata(Input::Script, error))?;
                Some(text)
            }
        };

        let write = |name: &str, text: &str| {
            fs::write(board.path().join(name), text).map_err(FirmwareError::Launch)
        };
        write("br28.cs", &board_source())?;
        write("br28.repl", BOARD)?;
        write("start.resc", &start)?;
        if self.registered {
            fs::write(settings, registered_settings()).map_err(FirmwareError::Launch)?;
        }

        let mut command = Command::new(renode);
        command
            .args(["--console", "--disable-gui", "--plain"])
            .current_dir(board.path());
        match script {
            None if matches!(self.run, Run::Radio(_)) => {
                write("radio.resc", RADIO_ON)?;
                write("press.resc", PRESS)?;
                command.args(["-e", "include @start.resc; include @radio.resc"])
            }
            None => command.args(["-e", "include @start.resc"]),
            Some(script) => {
                write("script.resc", &script)?;
                command
                    .args([
                        "-e",
                        "include @start.resc; include @script.resc; sysbus.cpu ExitIfStopped; quit",
                    ])
                    .stdin(Stdio::null())
            }
        };
        let status = command.status().map_err(|error| match error.kind() {
            io::ErrorKind::NotFound => FirmwareError::RenodeNotFound,
            _ => FirmwareError::Launch(error),
        })?;
        if status.success() {
            Ok(())
        } else {
            Err(FirmwareError::Renode(status))
        }
    }

    fn start_script(&self, settings: &Path) -> Result<String, FirmwareError> {
        let size = check(Input::Image, &self.image)?;
        if !(HEADER + 0x100..=HEADER + APPLICATION).contains(&size) {
            return Err(FirmwareError::ImageSize(size));
        }
        let mut start = [0; HEADER_START.len()];
        fs::File::open(&self.image)
            .and_then(|mut image| image.read_exact(&mut start))
            .map_err(|error| FirmwareError::Metadata(Input::Image, error))?;
        if start != HEADER_START {
            return Err(FirmwareError::ImageHeader);
        }
        let size = check(Input::Rom, &self.rom)?;
        if size != ROM {
            return Err(FirmwareError::RomSize(size));
        }
        let mut card = String::new();
        if let Some(path) = &self.card {
            let size = check(Input::Card, path)?;
            if size % 512 != 0 {
                return Err(FirmwareError::CardSize(size));
            }
            card = format!("sysbus.sfr CardFile {}\n", quoted(Input::Card, path)?);
        } else if matches!(self.run, Run::Record) {
            return Err(FirmwareError::CardRequired);
        }
        let settings = if self.registered {
            let path = settings.to_string_lossy().replace('\\', "/");
            format!("sysbus.sfr LoadSettings \"{path}\"\n")
        } else {
            String::new()
        };
        let radio = match self.run {
            Run::Radio(port) => format!("sysbus.radio Port {port}\n"),
            _ => String::new(),
        };
        // The encoder needs about this speed to keep up with the microphone. Pin PB1 low is a pressed key.
        Ok(format!(
            "include @br28.cs\n\
             mach create \"note\"\n\
             machine LoadPlatformDescription @br28.repl\n\
             sysbus.cpu LoadImages {} {} {:#x}\n\
             sysbus.cpu PC 0x6000100\n\
             sysbus.cpu PerformanceInMips 300\n\
             sysbus.cpu1 PerformanceInMips 300\n\
             emulation SetGlobalQuantum \"0.0005\"\n\
             emulation SetGlobalSerialExecution true\n\
             {settings}{card}{radio}",
            quoted(Input::Image, &self.image)?,
            quoted(Input::Rom, &self.rom)?,
            self.key,
        ))
    }
}

fn board_source() -> String {
    CPU.replace("//EXEC\n", ISA_EXEC)
        .replace("//TABLE\n", ISA_TABLE)
        .replace("//SFR\n", PERIPHERALS)
        .replace("//RADIO\n", RADIO)
}

/// A settings area with the two records that a recorder in use has. Item 0x95 marks it as
/// registered. Item 0x96 is the Bluetooth name, which the firmware itself writes on a factory reset.
fn registered_settings() -> Vec<u8> {
    let mut area = vec![0x5a, 0x5a, 0x5a, 0xff];
    for (item, value) in [(0x95u16, &[1u8][..]), (0x96, b"SecondBrain Note\0\0")] {
        area.extend([
            crc16(value) as u8,
            item as u8,
            (value.len() as u8 & 0xf) << 4 | (item >> 8) as u8,
            (value.len() >> 4) as u8,
        ]);
        area.extend(value);
    }
    area.resize(0x2000, 0xff);
    area
}

fn crc16(bytes: &[u8]) -> u16 {
    bytes.iter().fold(0, |crc, byte| {
        (0..8).fold(crc ^ u16::from(*byte) << 8, |crc, _| {
            crc << 1 ^ if crc & 0x8000 != 0 { 0x1021 } else { 0 }
        })
    })
}

/// Check that `path` is a nonempty local file and return its size.
fn check(input: Input, path: &Path) -> Result<u64, FirmwareError> {
    if path.as_os_str().is_empty() {
        return Err(FirmwareError::PathRequired(input));
    }
    if is_non_local_path(path) {
        return Err(FirmwareError::NonLocalPath(input));
    }
    let metadata = fs::metadata(path).map_err(|error| match error.kind() {
        io::ErrorKind::NotFound => FirmwareError::NotFound(input),
        _ => FirmwareError::Metadata(input, error),
    })?;
    if !metadata.is_file() {
        return Err(FirmwareError::NotAFile(input));
    }
    if metadata.len() == 0 {
        return Err(FirmwareError::Empty(input));
    }
    Ok(metadata.len())
}

/// The absolute path as a Renode monitor string.
fn quoted(input: Input, path: &Path) -> Result<String, FirmwareError> {
    let path = std::path::absolute(path).map_err(|error| FirmwareError::Metadata(input, error))?;
    match path.to_str() {
        Some(text) if !text.contains(['"', '\'', '\n']) => {
            Ok(format!("\"{}\"", text.replace('\\', "/")))
        }
        _ => Err(FirmwareError::UnsupportedPath(input)),
    }
}

fn is_non_local_path(path: &Path) -> bool {
    if let Some(Component::Prefix(prefix)) = path.components().next() {
        return !matches!(prefix.kind(), Prefix::Disk(_) | Prefix::VerbatimDisk(_));
    }

    let text = path.as_os_str().to_string_lossy();
    text.starts_with("//")
        || text.starts_with(r"\\")
        || text.split_once("://").is_some_and(|(scheme, _)| {
            scheme.starts_with(|c: char| c.is_ascii_alphabetic())
                && scheme
                    .bytes()
                    .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'+' | b'-' | b'.'))
        })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_board_source_contains_every_generated_part() {
        let source = board_source();
        for (file, marker) in [
            (CPU, "//EXEC\n"),
            (CPU, "//TABLE\n"),
            (CPU, "//SFR\n"),
            (PERIPHERALS, "//RADIO\n"),
        ] {
            assert_eq!(file.matches(marker).count(), 1, "{marker}");
            assert!(!source.contains(marker), "{marker}");
        }
        for part in [ISA_EXEC, ISA_TABLE, RADIO] {
            assert!(source.contains(part));
        }
    }

    #[test]
    fn the_settings_are_two_records_in_an_erased_area() {
        let area = registered_settings();
        assert_eq!(area.len(), 0x2000);
        assert_eq!(
            area[..9],
            [0x5a, 0x5a, 0x5a, 0xff, 0x21, 0x95, 0x10, 0x00, 0x01]
        );
        assert_eq!(area[10..13], [0x96, 0x20, 0x01]);
        assert_eq!(area[13..31], *b"SecondBrain Note\0\0");
        assert!(area[31..].iter().all(|byte| *byte == 0xff));
    }
}
