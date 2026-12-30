use std::path::PathBuf;
use std::process::ExitCode;

use clap::{value_parser, Arg, ArgAction, Command};
use note_firmware::{Run, Session};

fn path(name: &'static str, help: &'static str) -> Arg {
    Arg::new(name)
        .long(name)
        .value_name("PATH")
        .value_parser(value_parser!(PathBuf))
        .help(help)
}

fn key(text: &str) -> Result<u16, String> {
    let digits = text.strip_prefix("0x").unwrap_or(text);
    u16::from_str_radix(digits, 16).map_err(|_| "expected 1 to 4 hexadecimal digits".into())
}

fn main() -> ExitCode {
    let mut args = Command::new("note-firmware")
        .version(env!("CARGO_PKG_VERSION"))
        .about("Run a local SecondBrain Note firmware image, unmodified, in Renode.")
        .after_help(
            "Example: note-firmware --image note.bin --rom rom.bin --key <HEX> --card card.img --registered --record\n\
             See docs/firmware.md for the required files and what the model covers.",
        )
        .arg_required_else_help(true)
        .arg(path("image", "Firmware update image. It is never changed").short('i').required(true))
        .arg(path("rom", "Mask ROM of the JL701N chip, 128 KiB").required(true))
        .arg(
            Arg::new("key")
                .long("key")
                .value_name("HEX")
                .value_parser(key)
                .help("Chip key of the flash scrambler, 16 bits")
                .required(true),
        )
        .arg(path("card", "Raw exFAT image for the storage chip. Recordings are written to it"))
        .arg(
            Arg::new("registered")
                .long("registered")
                .action(ArgAction::SetTrue)
                .help("Start as a recorder that has an owner. Recording needs it"),
        )
        .arg(
            Arg::new("record")
                .long("record")
                .action(ArgAction::SetTrue)
                .conflicts_with("script")
                .help("Boot, make a short recording of a test tone, then exit"),
        )
        .arg(
            Arg::new("radio")
                .long("radio")
                .value_name("PORT")
                .value_parser(value_parser!(u16).range(1..))
                .conflicts_with_all(["script", "record"])
                .help("Boot, then let a note_firmware::Central connect through this loopback port"),
        )
        .arg(path("script", "Run a Renode script after setup, then exit. Without it the monitor stays open"))
        .get_matches();

    let run = match args.remove_one::<PathBuf>("script") {
        Some(script) => Run::Script(script),
        None if args.contains_id("radio") => Run::Radio(args.remove_one("radio").expect("a port")),
        None if args.get_flag("record") => Run::Record,
        None => Run::Monitor,
    };
    let session = Session {
        image: args.remove_one("image").expect("required image"),
        rom: args.remove_one("rom").expect("required ROM"),
        key: args.remove_one("key").expect("required key"),
        card: args.remove_one("card"),
        registered: args.get_flag("registered"),
        run,
    };

    match session.run() {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            eprintln!("{error}");
            ExitCode::FAILURE
        }
    }
}
