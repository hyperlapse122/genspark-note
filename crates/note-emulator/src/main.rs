use std::{
    env, fs,
    io::{self, Write},
    path::PathBuf,
    process::ExitCode,
    time::UNIX_EPOCH,
};

use clap::Parser;
use note_emulator::{start_with, Keys, Options, Recording, ADDRESS};
use serde_json::json;

#[derive(Parser)]
#[command(
    name = "note-emulator",
    version,
    about = "Run a Genspark SecondBrain Note model on 127.0.0.1.",
    after_help = "Set NOTE_APP_KEY and NOTE_AUTH_AES_KEY_HEX together to use your own credentials.\nThe emulator uses the public test keys by default."
)]
struct Args {
    /// Bridge port. Use 0 to choose a free port.
    #[arg(long, default_value_t = 47821, value_name = "NUMBER")]
    port: u16,
    /// Bridge token of at least 16 characters. Defaults to a random token.
    #[arg(long, value_name = "TEXT")]
    token: Option<String>,
    /// Store a raw recording. Repeat to store more than one recording.
    #[arg(long, value_name = "PATH")]
    file: Vec<PathBuf>,
    /// Feed the microphone raw 40-byte Opus packets.
    #[arg(long, value_name = "PATH")]
    audio: Option<PathBuf>,
    /// Battery level in percent.
    #[arg(long, default_value_t = 87, value_parser = clap::value_parser!(u8).range(0..=100))]
    battery: u8,
    /// Start with no account binding.
    #[arg(long)]
    unbound: bool,
}

fn main() -> ExitCode {
    match run(Args::parse()) {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            eprintln!("note-emulator: {error}");
            ExitCode::FAILURE
        }
    }
}

fn run(args: Args) -> Result<(), String> {
    let (keys, source) = match (env_key("NOTE_APP_KEY")?, env_key("NOTE_AUTH_AES_KEY_HEX")?) {
        (None, None) => (Keys::public_test(), "test"),
        (Some(app_key), Some(auth_key_hex)) => (
            Keys {
                app_key,
                auth_key_hex,
            },
            "environment",
        ),
        _ => return Err("Set both NOTE_APP_KEY and NOTE_AUTH_AES_KEY_HEX, or neither.".into()),
    };
    let recordings = args
        .file
        .into_iter()
        .map(recording)
        .collect::<Result<_, _>>()?;
    let audio = args
        .audio
        .map(|path| {
            fs::read(&path).map_err(|error| format!("Could not read {}: {error}", path.display()))
        })
        .transpose()?;

    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .map_err(|error| error.to_string())?;
    runtime.block_on(async {
        #[cfg(unix)]
        let mut interrupt =
            tokio::signal::unix::signal(tokio::signal::unix::SignalKind::interrupt())
                .map_err(|error| error.to_string())?;
        #[cfg(windows)]
        let mut interrupt = tokio::signal::windows::ctrl_c().map_err(|error| error.to_string())?;
        #[cfg(unix)]
        let mut terminate =
            tokio::signal::unix::signal(tokio::signal::unix::SignalKind::terminate())
                .map_err(|error| error.to_string())?;
        #[cfg(windows)]
        let mut terminate =
            tokio::signal::windows::ctrl_close().map_err(|error| error.to_string())?;

        let server = start_with(Options {
            port: args.port,
            token: args.token.filter(|token| !token.is_empty()),
            battery: args.battery,
            bound: !args.unbound,
            keys,
            recordings,
            audio,
            ..Options::default()
        })?;

        let ready = json!({
            "url": server.url(), "controlUrl": server.control_url(), "token": server.token(),
            "address": ADDRESS, "keys": source,
        });
        {
            let mut stdout = io::stdout().lock();
            writeln!(stdout, "{ready}")
                .and_then(|_| stdout.flush())
                .map_err(|error| error.to_string())?;
        }

        tokio::select! {
            _ = interrupt.recv() => {}
            _ = terminate.recv() => {}
        }
        server.stop();
        Ok(())
    })
}

fn env_key(name: &str) -> Result<Option<String>, String> {
    match env::var(name) {
        Ok(value) if !value.is_empty() => Ok(Some(value)),
        Ok(_) | Err(env::VarError::NotPresent) => Ok(None),
        Err(env::VarError::NotUnicode(_)) => Err(format!("{name} must be valid text.")),
    }
}

fn recording(path: PathBuf) -> Result<Recording, String> {
    let load = || {
        let file = fs::File::open(&path)?;
        let end = file
            .metadata()?
            .modified()?
            .duration_since(UNIX_EPOCH)
            .map_err(io::Error::other)?
            .as_secs();
        let name = path
            .file_name()
            .and_then(|name| name.to_str())
            .ok_or_else(|| {
                io::Error::new(io::ErrorKind::InvalidInput, "The file needs a valid name.")
            })?
            .to_owned();
        let mut bytes = Vec::new();
        use io::Read;
        (&file).read_to_end(&mut bytes)?;
        let start = end.saturating_sub(bytes.len().div_ceil(2000) as u64);
        Ok::<_, io::Error>(Recording {
            name,
            bytes,
            start,
            end,
        })
    };
    load().map_err(|error| format!("Could not load {}: {error}", path.display()))
}
