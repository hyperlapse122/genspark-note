//! Record or import a file with a real SecondBrain Note.

#[cfg(any(target_os = "linux", target_os = "macos", target_os = "windows"))]
mod desktop {
    use std::env;
    use std::path::PathBuf;
    use std::process::ExitCode;
    use std::sync::atomic::{AtomicBool, Ordering};
    use std::sync::Arc;
    use std::time::{Duration, Instant};

    use clap::{Parser, Subcommand};
    use note_desktop::DesktopTransport;
    use note_sdk::{parse_device, Device, NoteError, Session, Transport};

    const SCAN_MS: u32 = 5000;

    #[derive(Parser)]
    #[command(
        about = "Record or import audio with a SecondBrain Note",
        after_help = "Example\n  cargo run -p note-desktop --example note -- record --seconds 5\n\nSet NOTE_APP_KEY and NOTE_AUTH_AES_KEY_HEX for commands that connect to the Note."
    )]
    struct Args {
        /// Advertisement address from the scan command. Required if several Notes are present.
        #[arg(long, global = true)]
        device: Option<String>,
        /// Local owner identifier used to isolate recordings.
        #[arg(long, global = true, default_value = "desktop")]
        owner: String,
        /// Directory for downloaded recordings and session state.
        #[arg(long, global = true, default_value = "./note-recordings")]
        directory: PathBuf,
        /// Give consent to register an unbound Note using the supplied keys.
        #[arg(long, global = true)]
        bind: bool,
        #[command(subcommand)]
        action: Action,
    }

    #[derive(Subcommand)]
    enum Action {
        /// Find nearby Notes.
        Scan,
        /// Record for a set duration and stop. Ctrl+C stops early.
        Record {
            /// Number of seconds of active recording.
            #[arg(long, default_value_t = 5, value_parser = clap::value_parser!(u32).range(1..))]
            seconds: u32,
            /// Recorder quality setting.
            #[arg(long, default_value_t = 1, value_parser = clap::value_parser!(u8).range(0..=2))]
            quality: u8,
            /// Pause halfway through the recording for this many seconds.
            #[arg(long, default_value_t = 0)]
            pause_seconds: u32,
        },
        /// List recordings on the Note.
        List,
        /// Download one recording by its exact filename.
        Import {
            #[arg(long)]
            file: String,
            /// Allow switching this computer to the Note's access point for the transfer.
            #[arg(long)]
            wifi: bool,
        },
        /// Retry Wi-Fi restoration after a failed transfer or interrupted process.
        RecoverWifi,
    }

    pub(super) fn main() -> ExitCode {
        match run(Args::parse()) {
            Ok(()) => ExitCode::SUCCESS,
            Err(error) => {
                eprintln!("{error}");
                ExitCode::FAILURE
            }
        }
    }

    fn run(args: Args) -> Result<(), Box<dyn std::error::Error>> {
        #[cfg(target_os = "macos")]
        if matches!(
            args.action,
            Action::Import { wifi: true, .. } | Action::RecoverWifi
        ) {
            extern "C" {
                fn note_wlan_request_location() -> std::ffi::c_int;
            }
            // Core Location delivers permission changes on the app's main run loop.
            if unsafe { note_wlan_request_location() } == 0 {
                let message = "macOS hides Wi-Fi names from this process. Allow Location Services for the Note example in System Settings and start the app bundle with open.";
                if matches!(args.action, Action::Import { .. }) {
                    return Err(message.into());
                }
                eprintln!("{message}");
            }
        }
        let transport = Arc::new(DesktopTransport::new()?);
        let recovered = transport.recover_wifi();
        if matches!(args.action, Action::RecoverWifi) {
            recovered.map_err(|error| format!("Wi-Fi recovery failed ({error}). Check Wi-Fi permissions and reconnect to your previous network."))?;
            println!("Wi-Fi recovery is complete.");
            return Ok(());
        }
        if let Err(error) = recovered {
            eprintln!("Wi-Fi recovery is pending ({error}). Run recover-wifi to retry.");
        }

        if matches!(args.action, Action::Scan) {
            eprintln!("Scanning for Notes…");
            let devices = transport
                .scan(SCAN_MS)?
                .into_iter()
                .filter_map(|scan| parse_device(scan).ok())
                .collect::<Vec<_>>();
            if devices.is_empty() {
                eprintln!("No Notes found. Turn on Bluetooth and wake the Note, then scan again.");
            }
            for device in devices {
                println!(
                    "{}  SKU {}  protocol {}  {} dBm",
                    device.address, device.sku, device.protocol, device.rssi
                );
            }
            return Ok(());
        }

        let directory = args
            .directory
            .to_str()
            .ok_or("Use a UTF-8 recording directory.")?;
        let session = Session::new(
            transport.clone(),
            args.owner,
            directory.into(),
            credential("NOTE_APP_KEY")?,
            credential("NOTE_AUTH_AES_KEY_HEX")?,
        )?;
        let cancelled = Arc::new(AtomicBool::new(false));
        ctrlc::set_handler({
            let cancelled = cancelled.clone();
            let transport = Arc::downgrade(&transport);
            let session = Arc::downgrade(&session);
            move || {
                if !cancelled.swap(true, Ordering::Relaxed) {
                    eprintln!("Stopping. A Wi-Fi scan in progress can take up to 20 seconds.");
                }
                if let Some(session) = session.upgrade() {
                    session.cancel();
                }
                if let Some(transport) = transport.upgrade() {
                    transport.cancel_pending_wifi_join();
                }
            }
        })?;

        eprintln!("Scanning for Notes…");
        let device = choose(session.scan(SCAN_MS)?, args.device.as_deref())?;
        if cancelled.load(Ordering::Relaxed) {
            return Err(NoteError::Cancelled.into());
        }
        session.connect(device, args.bind)?;
        let result = match args.action {
            Action::Record {
                seconds,
                quality,
                pause_seconds,
            } => record(&session, &cancelled, seconds, quality, pause_seconds),
            Action::List => list(&session),
            Action::Import { file, wifi } => import(&session, &file, wifi),
            Action::Scan | Action::RecoverWifi => unreachable!(),
        };
        session.disconnect();
        result
    }

    fn credential(name: &str) -> Result<String, String> {
        env::var(name).map_err(|_| format!("Set {name} to connect to the Note."))
    }

    fn choose(devices: Vec<Device>, address: Option<&str>) -> Result<Device, &'static str> {
        if devices.is_empty() {
            return Err("No Notes found. Turn on Bluetooth and wake the Note, then try again.");
        }
        if let Some(address) = address {
            return devices
                .into_iter()
                .find(|d| d.address.eq_ignore_ascii_case(address))
                .ok_or("That Note was not found. Run scan to see nearby Notes.");
        }
        if devices.len() > 1 {
            return Err("Several Notes are nearby. Run scan and pass the address with --device.");
        }
        devices.into_iter().next().ok_or("No Notes found.")
    }

    fn record(
        session: &Session,
        cancelled: &AtomicBool,
        seconds: u32,
        quality: u8,
        pause_seconds: u32,
    ) -> Result<(), Box<dyn std::error::Error>> {
        if cancelled.load(Ordering::Relaxed) {
            return Err(NoteError::Cancelled.into());
        }
        session.start(quality)?;
        eprintln!("Recording. Press Ctrl+C to stop.");
        let length = Duration::from_secs(seconds.into());
        let started = Instant::now();
        let mut active = poll_for(
            session,
            cancelled,
            if pause_seconds == 0 {
                length
            } else {
                length / 2
            },
        );
        if active.is_ok() && pause_seconds > 0 && !cancelled.load(Ordering::Relaxed) {
            let remaining = length.saturating_sub(started.elapsed());
            active = (|| {
                session.pause()?;
                eprintln!("Recording paused for {pause_seconds} seconds.");
                poll_for(
                    session,
                    cancelled,
                    Duration::from_secs(pause_seconds.into()),
                )?;
                if !cancelled.load(Ordering::Relaxed) {
                    session.resume()?;
                    eprintln!("Recording resumed.");
                    poll_for(session, cancelled, remaining)?;
                }
                Ok(())
            })();
        }
        // A completed stop clears the session's packet count.
        let received = session.snapshot().packets;
        let stopped = session.stop();
        active?;
        stopped?;
        println!("Recording stopped. Received {received} Opus packets.");
        Ok(())
    }

    fn poll_for(
        session: &Session,
        cancelled: &AtomicBool,
        duration: Duration,
    ) -> Result<(), NoteError> {
        let end = Instant::now() + duration;
        while !cancelled.load(Ordering::Relaxed) {
            let wait = end.saturating_duration_since(Instant::now());
            if wait.is_zero() {
                break;
            }
            match session.poll(wait.as_millis().clamp(1, 250) as u32) {
                Ok(_) => (),
                Err(NoteError::Cancelled) if cancelled.load(Ordering::Relaxed) => break,
                Err(error) => return Err(error),
            }
        }
        Ok(())
    }

    fn list(session: &Session) -> Result<(), Box<dyn std::error::Error>> {
        let files = session.inventory()?.files;
        if files.is_empty() {
            eprintln!("There are no recordings on the Note.");
        }
        for file in files {
            println!("{}  {} bytes", file.name, file.size);
        }
        Ok(())
    }

    fn import(session: &Session, name: &str, wifi: bool) -> Result<(), Box<dyn std::error::Error>> {
        let file = session
            .inventory()?
            .files
            .into_iter()
            .find(|f| f.name == name)
            .ok_or("That recording is no longer on the Note. Run list to see current files.")?;
        eprintln!("Downloading {} bytes. Press Ctrl+C to cancel.", file.size);
        let result = session.download(file, wifi);
        if session.snapshot().restore_failed
            || result.as_ref().is_ok_and(|file| file.restore_failed)
        {
            eprintln!(
                "The previous Wi-Fi network could not be restored. Run recover-wifi to retry."
            );
        }
        let result = result?;
        println!("Saved {} bytes to {}", result.size, result.raw_path);
        if let Some(path) = result.ogg_path {
            println!("Playable copy saved to {path}");
        }
        Ok(())
    }
}

#[cfg(any(target_os = "linux", target_os = "macos", target_os = "windows"))]
fn main() -> std::process::ExitCode {
    desktop::main()
}

#[cfg(not(any(target_os = "linux", target_os = "macos", target_os = "windows")))]
fn main() -> std::process::ExitCode {
    eprintln!("Run this example on Linux, macOS, or Windows.");
    std::process::ExitCode::FAILURE
}
