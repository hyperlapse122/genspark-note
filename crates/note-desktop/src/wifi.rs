use std::fs::{self, File, OpenOptions, TryLockError};
use std::io::ErrorKind;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use note_sdk::NoteError;
use serde::{Deserialize, Serialize};
use tempfile::NamedTempFile;
use uuid::Uuid;

#[cfg(target_os = "linux")]
#[path = "wifi/linux.rs"]
mod platform;
#[cfg(target_os = "macos")]
#[path = "wifi/macos.rs"]
mod platform;
#[cfg(target_os = "windows")]
#[path = "wifi/windows.rs"]
mod platform;

pub(crate) use platform::SystemWifi;

const JOURNAL: &str = "wifi-recovery.json";
#[cfg(not(target_os = "macos"))]
const WAIT: Duration = Duration::from_secs(20);

pub(crate) struct Adapter {
    id: String,
    prior: Prior,
}

enum Prior {
    Disconnected,
    Connected(Vec<u8>),
    Unknown,
}

#[derive(Serialize, Deserialize)]
pub(crate) struct Recovery {
    adapter: String,
    ssid: String,
    previous: Option<Vec<u8>>,
    profile: Uuid,
    preexisting_profile: bool,
}

impl Recovery {
    #[cfg(target_os = "windows")]
    fn profile_name(&self) -> String {
        format!("note-desktop-{}", self.profile)
    }
}

pub(crate) trait Driver {
    fn adapters(&mut self) -> Result<Vec<Adapter>, NoteError>;
    fn has_profile(&mut self, _adapter: &str, _ssid: &str) -> Result<bool, NoteError> {
        Ok(false)
    }
    fn join(
        &mut self,
        record: &Recovery,
        password: &str,
        cancelled: &dyn Fn() -> bool,
    ) -> Result<(), NoteError>;
    fn release(&mut self, record: &Recovery) -> Result<(), NoteError>;
    /// Whether the adapter is on a network other than the Note's, or was on its way to one that
    /// the user chose when `release` was called. Always true where the system picks the network.
    fn elsewhere(&mut self, record: &Recovery) -> Result<bool, NoteError>;
    fn rejoin(&mut self, record: &Recovery, previous: &[u8]) -> Result<(), NoteError>;
}

pub(crate) struct Switcher<D: Driver> {
    directory: PathBuf,
    driver: D,
    lock: Option<File>,
}

pub(crate) fn state_directory() -> Result<PathBuf, NoteError> {
    #[cfg(unix)]
    let home = || std::env::var_os("HOME").map(PathBuf::from);
    #[cfg(target_os = "linux")]
    let base = std::env::var_os("XDG_STATE_HOME")
        .map(PathBuf::from)
        .filter(|path| path.is_absolute())
        .or_else(|| home().map(|path| path.join(".local/state")));
    #[cfg(target_os = "macos")]
    let base = home().map(|path| path.join("Library/Application Support"));
    #[cfg(target_os = "windows")]
    let base = std::env::var_os("LOCALAPPDATA").map(PathBuf::from);
    base.filter(|path| path.is_absolute())
        .map(|path| path.join("note-desktop"))
        .ok_or(NoteError::Io)
}

impl<D: Driver> Switcher<D> {
    pub(crate) fn new(directory: PathBuf, driver: D) -> Self {
        Self {
            directory,
            driver,
            lock: None,
        }
    }

    fn lock(&self) -> Result<File, NoteError> {
        create_state_dir(&self.directory)?;
        let file = OpenOptions::new()
            .create(true)
            .truncate(false)
            .read(true)
            .write(true)
            .open(self.directory.join("wifi.lock"))
            .map_err(|_| NoteError::Io)?;
        file.try_lock().map_err(|error| match error {
            TryLockError::WouldBlock => NoteError::Busy,
            TryLockError::Error(_) => NoteError::Io,
        })?;
        Ok(file)
    }

    fn restore(&mut self) -> Result<(), NoteError> {
        let path = self.directory.join(JOURNAL);
        let bytes = match fs::read(&path) {
            Ok(bytes) => bytes,
            Err(error) if error.kind() == ErrorKind::NotFound => return Ok(()),
            Err(_) => return Err(NoteError::Io),
        };
        let record = serde_json::from_slice::<Recovery>(&bytes).map_err(|_| NoteError::Corrupt)?;
        let released = self.driver.release(&record);
        // Look only after the release, because the user can choose another network until then.
        let rejoined = match &record.previous {
            Some(previous) => match self.driver.elsewhere(&record) {
                Ok(true) => Ok(()),
                Ok(false) => self.driver.rejoin(&record, previous),
                Err(error) => Err(error),
            },
            None => Ok(()),
        };
        released.and(rejoined)?;
        fs::remove_file(path).map_err(|_| NoteError::Io)
    }

    pub(crate) fn recover(&mut self) -> Result<(), NoteError> {
        if self.lock.is_some() {
            return self.leave();
        }
        let _lock = self.lock()?;
        self.restore()
    }

    pub(crate) fn join(
        &mut self,
        ssid: String,
        password: &str,
        cancelled: &dyn Fn() -> bool,
    ) -> Result<(), NoteError> {
        if self.lock.is_some() {
            return Err(NoteError::Busy);
        }
        if ssid.is_empty()
            || ssid.len() > 32
            || ssid.contains('\0')
            || !(8..=64).contains(&password.len())
            || !password.bytes().all(|byte| (32..=126).contains(&byte))
            || (password.len() == 64 && !password.bytes().all(|byte| byte.is_ascii_hexdigit()))
        {
            return Err(NoteError::InvalidInput);
        }
        let lock = self.lock()?;
        self.restore()?;
        check_cancelled(cancelled)?;
        let adapters = self.driver.adapters()?;
        let adapter = adapters
            .iter()
            .find(|adapter| matches!(adapter.prior, Prior::Disconnected))
            .or_else(|| {
                adapters
                    .iter()
                    .find(|adapter| matches!(adapter.prior, Prior::Connected(_)))
            })
            .ok_or(if adapters.is_empty() {
                NoteError::Network
            } else {
                NoteError::Permission
            })?;
        let preexisting_profile = self.driver.has_profile(&adapter.id, &ssid)?;
        let record = Recovery {
            adapter: adapter.id.clone(),
            ssid,
            previous: match &adapter.prior {
                Prior::Connected(previous) => Some(previous.clone()),
                _ => None,
            },
            profile: Uuid::new_v4(),
            preexisting_profile,
        };
        check_cancelled(cancelled)?;
        self.record(&record)?;
        self.lock = Some(lock);
        let outcome = self
            .driver
            .join(&record, password, cancelled)
            .and_then(|()| check_cancelled(cancelled));
        if outcome.is_err() {
            // The original join error and the subsequent restoration result are independent.
            // A failed restore leaves the record available for leave() or a later process.
            let _ = self.leave();
        }
        outcome
    }

    fn record(&self, record: &Recovery) -> Result<(), NoteError> {
        let file = NamedTempFile::new_in(&self.directory).map_err(|_| NoteError::Io)?;
        serde_json::to_writer(file.as_file(), record).map_err(|_| NoteError::Io)?;
        file.as_file().sync_all().map_err(|_| NoteError::Io)?;
        file.persist_noclobber(self.directory.join(JOURNAL))
            .map_err(|_| NoteError::Io)?;
        #[cfg(unix)]
        File::open(&self.directory)
            .and_then(|dir| dir.sync_all())
            .map_err(|_| NoteError::Io)?;
        Ok(())
    }

    pub(crate) fn leave(&mut self) -> Result<(), NoteError> {
        if self.lock.is_none() {
            return Ok(());
        }
        self.restore()?;
        self.lock = None;
        Ok(())
    }
}

impl<D: Driver> Drop for Switcher<D> {
    fn drop(&mut self) {
        if self.lock.is_some() {
            let _ = self.leave();
        }
    }
}

fn create_state_dir(path: &Path) -> Result<(), NoteError> {
    let mut builder = fs::DirBuilder::new();
    builder.recursive(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::DirBuilderExt;
        builder.mode(0o700);
    }
    builder.create(path).map_err(|_| NoteError::Io)
}

fn check_cancelled(cancelled: &dyn Fn() -> bool) -> Result<(), NoteError> {
    if cancelled() {
        return Err(NoteError::Cancelled);
    }
    Ok(())
}

fn wait_until(
    timeout: Duration,
    cancelled: &dyn Fn() -> bool,
    mut ready: impl FnMut() -> Result<bool, NoteError>,
) -> Result<(), NoteError> {
    let deadline = Instant::now() + timeout;
    loop {
        check_cancelled(cancelled)?;
        if ready()? {
            return Ok(());
        }
        let remaining = deadline.saturating_duration_since(Instant::now());
        if remaining.is_zero() {
            return Err(NoteError::Network);
        }
        std::thread::park_timeout(remaining.min(Duration::from_millis(200)));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::Cell;
    use std::process::Command;
    use std::rc::Rc;
    use tempfile::tempdir;

    const SSID: &str = "Synthetic Note";
    const PASSWORD: &str = "test-only-password";
    const OLD: &[u8] = b"oldprofile";
    const STATE_ENV: &str = "NOTE_DESKTOP_SYNTHETIC_CRASH_TEST";

    #[derive(Default)]
    struct Fake {
        idle_adapter: bool,
        redacted: bool,
        release_failed: bool,
        rejoin_failed: bool,
        join_failed: bool,
        cancel_after_join: Option<Rc<Cell<bool>>>,
        active: Option<String>,
        selected: Option<String>,
        rejoined: usize,
    }

    impl Driver for Fake {
        fn adapters(&mut self) -> Result<Vec<Adapter>, NoteError> {
            let mut adapters = vec![Adapter {
                id: "current".into(),
                prior: if self.redacted {
                    Prior::Unknown
                } else {
                    Prior::Connected(OLD.into())
                },
            }];
            if self.idle_adapter {
                adapters.push(Adapter {
                    id: "spare".into(),
                    prior: Prior::Disconnected,
                });
            }
            Ok(adapters)
        }

        fn join(
            &mut self,
            record: &Recovery,
            _: &str,
            _: &dyn Fn() -> bool,
        ) -> Result<(), NoteError> {
            self.selected = Some(record.adapter.clone());
            self.active = Some(record.ssid.clone());
            if let Some(cancelled) = &self.cancel_after_join {
                cancelled.set(true);
            }
            if self.join_failed {
                Err(NoteError::Network)
            } else {
                Ok(())
            }
        }

        fn release(&mut self, record: &Recovery) -> Result<(), NoteError> {
            if self.active.as_ref() == Some(&record.ssid) {
                self.active = None;
            }
            if self.release_failed {
                Err(NoteError::Permission)
            } else {
                Ok(())
            }
        }

        fn elsewhere(&mut self, record: &Recovery) -> Result<bool, NoteError> {
            Ok(self
                .active
                .as_ref()
                .is_some_and(|active| *active != record.ssid))
        }

        fn rejoin(&mut self, _: &Recovery, previous: &[u8]) -> Result<(), NoteError> {
            assert_eq!(previous, OLD);
            self.rejoined += 1;
            if self.rejoin_failed {
                return Err(NoteError::Network);
            }
            self.active = Some(String::from_utf8(previous.to_vec()).unwrap());
            Ok(())
        }
    }

    fn join(switcher: &mut Switcher<Fake>) -> Result<(), NoteError> {
        switcher.join(SSID.into(), PASSWORD, &|| false)
    }

    #[test]
    fn prefers_idle_adapter_and_leave_is_idempotent() {
        let dir = tempdir().unwrap();
        let driver = Fake {
            idle_adapter: true,
            ..Default::default()
        };
        let mut switcher = Switcher::new(dir.path().into(), driver);
        join(&mut switcher).unwrap();
        assert_eq!(switcher.driver.selected.as_deref(), Some("spare"));
        switcher.leave().unwrap();
        switcher.leave().unwrap();
        assert_eq!(switcher.driver.rejoined, 0);
        assert!(switcher.driver.active.is_none());
        assert!(!dir.path().join(JOURNAL).exists());
    }

    #[test]
    fn preserves_previous_network_and_excludes_password_from_journal() {
        let dir = tempdir().unwrap();
        let mut switcher = Switcher::new(dir.path().into(), Fake::default());
        join(&mut switcher).unwrap();
        let journal = fs::read_to_string(dir.path().join(JOURNAL)).unwrap();
        assert!(journal.contains(SSID));
        assert!(!journal.contains(PASSWORD));

        let mut contender = Switcher::new(dir.path().into(), Fake::default());
        assert_eq!(join(&mut contender), Err(NoteError::Busy));
        assert_eq!(contender.recover(), Err(NoteError::Busy));
        contender.leave().unwrap();
        assert_eq!(switcher.driver.active.as_deref(), Some(SSID));

        switcher.leave().unwrap();
        assert_eq!(switcher.driver.active.as_deref(), Some("oldprofile"));
        contender.recover().unwrap();
        assert_eq!(contender.driver.rejoined, 0);
    }

    #[test]
    fn will_not_take_over_a_network_with_hidden_identity() {
        let dir = tempdir().unwrap();
        let driver = Fake {
            redacted: true,
            ..Default::default()
        };
        let mut switcher = Switcher::new(dir.path().into(), driver);
        assert_eq!(join(&mut switcher), Err(NoteError::Permission));
        assert!(switcher.driver.selected.is_none());
        assert!(!dir.path().join(JOURNAL).exists());
    }

    #[test]
    fn failed_association_restores_prior_network() {
        let dir = tempdir().unwrap();
        let driver = Fake {
            join_failed: true,
            ..Default::default()
        };
        let mut switcher = Switcher::new(dir.path().into(), driver);
        assert_eq!(join(&mut switcher), Err(NoteError::Network));
        assert_eq!(switcher.driver.active.as_deref(), Some("oldprofile"));
        assert!(!dir.path().join(JOURNAL).exists());
    }

    #[test]
    fn cancelled_join_waits_for_association_and_restores_prior_network() {
        let dir = tempdir().unwrap();
        let cancelled = Rc::new(Cell::new(false));
        let driver = Fake {
            cancel_after_join: Some(cancelled.clone()),
            ..Default::default()
        };
        let mut switcher = Switcher::new(dir.path().into(), driver);
        let cancel = || cancelled.get();
        assert_eq!(
            switcher.join(SSID.into(), PASSWORD, &cancel),
            Err(NoteError::Cancelled)
        );
        assert_eq!(switcher.driver.active.as_deref(), Some("oldprofile"));
        assert!(!dir.path().join(JOURNAL).exists());
    }

    #[test]
    fn keeps_failed_restore_for_retry_and_attempts_rejoin_after_release_fails() {
        let dir = tempdir().unwrap();
        let driver = Fake {
            release_failed: true,
            ..Default::default()
        };
        let mut switcher = Switcher::new(dir.path().into(), driver);
        join(&mut switcher).unwrap();
        assert_eq!(switcher.leave(), Err(NoteError::Permission));
        assert_eq!(switcher.driver.active.as_deref(), Some("oldprofile"));
        assert!(dir.path().join(JOURNAL).exists());

        switcher.driver.active = None;
        switcher.driver.release_failed = false;
        switcher.driver.rejoin_failed = true;
        assert_eq!(switcher.leave(), Err(NoteError::Network));
        assert!(dir.path().join(JOURNAL).exists());

        switcher.driver.rejoin_failed = false;
        switcher.leave().unwrap();
        assert!(!dir.path().join(JOURNAL).exists());
    }

    #[test]
    fn keeps_a_network_that_the_user_chose_during_an_import() {
        let dir = tempdir().unwrap();
        let mut switcher = Switcher::new(dir.path().into(), Fake::default());
        join(&mut switcher).unwrap();
        switcher.driver.active = Some("cafe".into());
        switcher.leave().unwrap();
        assert_eq!(switcher.driver.active.as_deref(), Some("cafe"));
        assert!(!dir.path().join(JOURNAL).exists());
    }

    #[test]
    fn recovery_keeps_a_network_that_the_user_chose_after_a_crash() {
        let dir = tempdir().unwrap();
        let mut killed = Switcher::new(dir.path().into(), Fake::default());
        join(&mut killed).unwrap();
        killed.lock = None;
        drop(killed);
        assert!(dir.path().join(JOURNAL).is_file());

        let driver = Fake {
            active: Some("cafe".into()),
            ..Default::default()
        };
        let mut next = Switcher::new(dir.path().into(), driver);
        next.recover().unwrap();
        assert_eq!(next.driver.active.as_deref(), Some("cafe"));
        assert!(!dir.path().join(JOURNAL).exists());
    }

    #[test]
    fn cleanup_repairs_an_exit_without_destructors() {
        let dir = tempdir().unwrap();
        let child = Command::new(std::env::current_exe().unwrap())
            .args([
                "--exact",
                "wifi::tests::quit_while_connected",
                "--nocapture",
            ])
            .env(STATE_ENV, dir.path())
            .status()
            .unwrap();
        assert_eq!(child.code(), Some(41));
        assert!(dir.path().join(JOURNAL).is_file());

        let driver = Fake {
            active: Some(SSID.into()),
            ..Default::default()
        };
        let mut next = Switcher::new(dir.path().into(), driver);
        next.recover().unwrap();
        next.recover().unwrap();
        assert_eq!(next.driver.active.as_deref(), Some("oldprofile"));
        assert_eq!(next.driver.rejoined, 1);
        assert!(!dir.path().join(JOURNAL).exists());
    }

    #[test]
    fn quit_while_connected() {
        let Some(path) = std::env::var_os(STATE_ENV) else {
            return;
        };
        let mut switcher = Switcher::new(path.into(), Fake::default());
        join(&mut switcher).unwrap();
        std::process::exit(41);
    }
}
