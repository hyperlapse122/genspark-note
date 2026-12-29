use std::path::PathBuf;
use std::process::ExitCode;

use clap::{value_parser, Arg, Command};

fn main() -> ExitCode {
    let mut args = Command::new("note-firmware")
        .version(env!("CARGO_PKG_VERSION"))
        .about("Check a local SecondBrain Note firmware path. Firmware execution is unavailable.")
        .after_help(
            "Example: note-firmware --image /path/to/firmware\n\
             See docs/firmware.md for acquisition and execution status.",
        )
        .arg_required_else_help(true)
        .arg(
            Arg::new("image")
                .short('i')
                .long("image")
                .value_name("PATH")
                .value_parser(value_parser!(PathBuf))
                .help("Path to a firmware file on local disk")
                .required(true),
        )
        .get_matches();
    let image = args.remove_one::<PathBuf>("image").expect("required image");

    match note_firmware::preflight(&image) {
        Ok(impossible) => match impossible {},
        Err(error) => {
            eprintln!("{error}");
            ExitCode::FAILURE
        }
    }
}
