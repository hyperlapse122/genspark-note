use crate::{
    parse_device,
    protocol::{self, Credentials, Decoder, Frame},
    Device, NoteError as E, NoteEvent, Snapshot, Transport,
};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::{
    collections::VecDeque,
    fs::{self, File},
    io::Write,
    path::PathBuf,
    sync::{
        atomic::{AtomicBool, Ordering},
        Arc, Condvar, Mutex, MutexGuard,
    },
    time::{Duration, Instant},
};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
enum Phase {
    #[default]
    Idle,
    Starting,
    Recording,
    Paused,
    Ending,
    Interrupted,
}

impl Phase {
    fn name(self) -> &'static str {
        match self {
            Self::Idle => "idle",
            Self::Starting => "starting",
            Self::Recording => "recording",
            Self::Paused => "paused",
            Self::Ending => "ending",
            Self::Interrupted => "interrupted",
        }
    }
}

#[derive(Clone, Default, Serialize, Deserialize)]
struct Take {
    phase: Phase,
    quality: u8,
    file: Option<String>,
    packets: u64,
    from_button: bool,
}

#[derive(Default)]
struct State {
    device: Option<Device>,
    connected: bool,
    max_write: u32,
    battery: Option<u8>,
    label: Option<String>,
    take: Take,
    last_audio: Option<Instant>,
    foreign_take: bool,
    awaiting_identity: bool,
    battery_at: Option<Instant>,
    progress: u64,
    restore_failed: bool,
    decoder: Decoder,
    events: VecDeque<NoteEvent>,
    sequence: u64,
    subscribed: bool,
}

impl State {
    fn snapshot(&self) -> Snapshot {
        // A pending take stays on disk, but it is not the live recorder stream.
        let take = if self.foreign_take {
            &Take::default()
        } else {
            &self.take
        };
        Snapshot {
            connected: self.connected,
            battery: self.battery,
            label: self.label.clone(),
            phase: take.phase.name().into(),
            quality: take.quality,
            file: take.file.clone(),
            packets: take.packets,
            progress: self.progress,
            restore_failed: self.restore_failed,
        }
    }
    fn emit(&mut self, kind: &str, audio: Vec<Vec<u8>>) {
        if !self.subscribed {
            return;
        }
        if kind == "progress"
            && self
                .events
                .back()
                .is_some_and(|event| event.kind == "progress")
        {
            self.events.pop_back();
        }
        self.sequence += 1;
        if self.events.len() == 256 {
            self.events.pop_front();
            if let Some(first) = self.events.front_mut() {
                first.kind = "overflow".into();
                first.audio.clear();
            }
        }
        self.events.push_back(NoteEvent {
            sequence: self.sequence,
            kind: kind.into(),
            snapshot: self.snapshot(),
            audio,
        });
    }
}

/// The time that a session waits by. A recorder in an emulator has a time of its own.
pub trait Clock: Send + Sync {
    fn now(&self) -> Instant {
        Instant::now()
    }
    fn sleep(&self, time: Duration) {
        std::thread::sleep(time);
    }
}

struct SystemClock;

impl Clock for SystemClock {}

#[derive(uniffi::Object)]
pub struct Session {
    pub(crate) transport: Arc<dyn Transport>,
    keys: Credentials,
    root: PathBuf,
    operation: Mutex<()>,
    state: Mutex<State>,
    changed: Condvar,
    cancelled: AtomicBool,
    clock: Arc<dyn Clock>,
}

impl Session {
    /// A session on another clock than the system's.
    pub fn with_clock(
        transport: Arc<dyn Transport>,
        clock: Arc<dyn Clock>,
        owner: String,
        directory: String,
        app_key: String,
        auth_key_hex: String,
    ) -> Result<Arc<Self>, E> {
        if owner.trim().is_empty() || directory.is_empty() {
            return Err(E::InvalidInput);
        }
        let root = PathBuf::from(directory).join(format!("{:x}", Sha256::digest(owner.as_bytes())));
        Ok(Arc::new(Self {
            keys: Credentials::parse(&app_key, &auth_key_hex)?,
            transport,
            root,
            state: Mutex::new(State {
                subscribed: true,
                ..State::default()
            }),
            operation: Mutex::new(()),
            changed: Condvar::new(),
            cancelled: AtomicBool::new(false),
            clock,
        }))
    }

    pub(crate) fn now(&self) -> Instant {
        self.clock.now()
    }

    fn elapsed(&self, since: Instant) -> Duration {
        self.now().saturating_duration_since(since)
    }

    fn deadline(&self, ms: u32) -> Instant {
        self.now() + Duration::from_millis(u64::from(ms))
    }

    fn state(&self) -> MutexGuard<'_, State> {
        self.state.lock().unwrap()
    }

    fn enter(&self) -> Result<MutexGuard<'_, ()>, E> {
        let guard = self.operation.try_lock().map_err(|_| E::Busy)?;
        self.cancelled.store(false, Ordering::Release);
        Ok(guard)
    }

    pub(crate) fn storage_guard(&self) -> Result<MutexGuard<'_, ()>, E> {
        let guard = self.enter()?;
        let s = self.state();
        if !s.connected {
            return Err(E::Disconnected);
        }
        if s.foreign_take || s.take.phase != Phase::Idle {
            return Err(E::Busy);
        }
        Ok(guard)
    }

    pub(crate) fn device(&self) -> Result<Device, E> {
        self.state().device.clone().ok_or(E::Disconnected)
    }
    pub(crate) fn directory(&self) -> Result<PathBuf, E> {
        Ok(self.root.join(format!(
            "{:x}",
            Sha256::digest(self.device()?.address.as_bytes())
        )))
    }
    pub(crate) fn check_cancelled(&self) -> Result<(), E> {
        if self.cancelled.load(Ordering::Acquire) {
            Err(E::Cancelled)
        } else {
            Ok(())
        }
    }
    pub(crate) fn progress(&self, bytes: u64) {
        let mut s = self.state();
        s.progress = bytes;
        s.emit("progress", vec![]);
        self.changed.notify_all();
    }
    pub(crate) fn restore_failed(&self, failed: bool) {
        let mut s = self.state();
        s.restore_failed = failed;
        if failed {
            s.emit("restoreFailed", vec![]);
            self.changed.notify_all()
        }
    }

    fn persist(&self) -> Result<(), E> {
        let path = self.directory()?.join("take.json");
        let bytes = serde_json::to_vec(&self.state().take).map_err(|_| E::Io)?;
        let mut tmp = tempfile::NamedTempFile::new_in(path.parent().unwrap()).map_err(|_| E::Io)?;
        tmp.write_all(&bytes)
            .and_then(|_| tmp.as_file().sync_all())
            .map_err(|_| E::Io)?;
        tmp.persist(path).map_err(|_| E::Io)?;
        Ok(())
    }

    fn change(&self, kind: &str, update: impl FnOnce(&mut State)) -> Result<(), E> {
        {
            let mut s = self.state();
            update(&mut s);
            s.emit(kind, vec![]);
            self.changed.notify_all();
        }
        self.persist()
    }

    pub(crate) fn lost(&self) {
        let mut s = self.state();
        s.decoder = Decoder::default();
        s.last_audio = None;
        if !s.connected {
            return;
        }
        s.connected = false;
        s.battery = None;
        s.label = None;
        if matches!(s.take.phase, Phase::Recording | Phase::Starting) {
            s.take.phase = Phase::Interrupted;
        }
        s.emit("lost", vec![]);
        self.changed.notify_all();
        drop(s);
        let _ = self.persist();
    }

    pub(crate) fn storage_write(&self, data: Vec<u8>) -> Result<(), E> {
        if data.len() > self.state().max_write as usize {
            return Err(E::Incompatible);
        }
        self.transport.write(data).inspect_err(|e| {
            if *e == E::Disconnected {
                self.lost()
            }
        })
    }

    fn receive(&self, until: Instant) -> Result<Option<Frame>, E> {
        loop {
            self.check_cancelled()?;
            if let Some(frame) = self.state().decoder.next()? {
                return Ok(Some(frame));
            }
            let Some(left) = until.checked_duration_since(self.now()) else {
                return Ok(None);
            };
            let ms = left.as_millis().clamp(1, 100) as u32;
            match self.transport.receive(ms) {
                Ok(Some(data)) => self.state().decoder.push(&data)?,
                Ok(None) => {
                    if let Some(frame) = self.state().decoder.after_gap()? {
                        return Ok(Some(frame));
                    }
                    if left <= Duration::from_millis(100) {
                        return Ok(None);
                    }
                }
                Err(e) => {
                    self.lost();
                    return Err(e);
                }
            }
        }
    }

    pub(crate) fn storage_discard_fragment(&self) {
        self.state().decoder.abandon();
    }

    pub(crate) fn storage_incoming(&self) -> Option<u64> {
        self.state().decoder.incoming()
    }

    pub(crate) fn storage_receive(&self, timeout_ms: u32) -> Result<Option<Vec<u8>>, E> {
        let until = self.deadline(timeout_ms);
        while let Some(frame) = self.receive(until)? {
            if let Frame::Storage(data) = frame {
                return Ok(Some(data));
            }
            let recording = matches!(
                frame,
                Frame::Button(..) | Frame::Record(1..=3, ..) | Frame::Audio(_)
            );
            self.handle(frame)?;
            if recording {
                return Err(E::Busy);
            }
        }
        Ok(None)
    }

    fn authenticate(&self, device: &Device, bind: bool) -> Result<(), E> {
        let max = self.transport.connect(device.handle.clone())?;
        if max < 45 {
            return Err(E::Incompatible);
        }
        self.state().max_write = max;
        for frame in self.keys.handshake(device)? {
            self.check_cancelled()?;
            self.storage_write(frame)?;
        }
        let until = self.deadline(15_000);
        let mut binding = false;
        let mut early = Vec::new();
        loop {
            match self.receive(until)?.ok_or(E::NoReply)? {
                Frame::AppKey(false) => return Err(E::RejectedKey),
                Frame::AppKey(true) if !binding => {
                    if !bind || device.bound {
                        break;
                    }
                    binding = true;
                    self.storage_write(b"*APP#bound#1#".to_vec())?;
                }
                Frame::Bound(ok) if binding => {
                    if !ok {
                        return Err(E::RejectedKey);
                    }
                    self.state().device.as_mut().unwrap().bound = true;
                    break;
                }
                frame if early.len() < 64 => early.push(frame),
                _ => return Err(E::Corrupt),
            }
        }
        let battery = self.transport.battery().filter(|v| *v <= 100);
        let label = self.transport.info().and_then(|info| {
            let parts: Vec<_> = info.trim_matches('\0').split(',').collect();
            (parts.len() >= 7 && !parts[5].trim().is_empty()).then(|| parts[5].trim().to_owned())
        });
        {
            let mut s = self.state();
            s.connected = true;
            s.battery = battery;
            s.label = label;
            s.battery_at = Some(self.now());
            s.foreign_take = false;
            s.awaiting_identity = s.take.phase != Phase::Idle;
            s.emit("ready", vec![]);
            self.changed.notify_all();
        }
        for frame in early {
            self.reconcile(frame)?;
        }
        Ok(())
    }

    fn open(&self, bind: bool) -> Result<Snapshot, E> {
        let device = self.device()?;
        for attempt in 0..3 {
            self.check_cancelled()?;
            self.state().decoder = Decoder::default();
            match self.authenticate(&device, bind) {
                Ok(()) => break,
                Err(e) => {
                    self.transport.disconnect();
                    self.lost();
                    if attempt == 2 || !matches!(e, E::NoReply | E::Disconnected) {
                        return Err(e);
                    }
                    let until = self.deadline(2000 << attempt);
                    while self.now() < until && !self.cancelled.load(Ordering::Acquire) {
                        self.clock.sleep(Duration::from_millis(50));
                    }
                }
            }
        }
        let pending = self.state().take.clone();
        let until = self.deadline(if pending.phase == Phase::Idle {
            100
        } else {
            1500
        });
        while let Some(frame) = self.receive(until)? {
            self.reconcile(frame)?;
            let s = self.state();
            if s.foreign_take
                || matches!(s.take.phase, Phase::Idle | Phase::Recording | Phase::Paused)
                    && !s.awaiting_identity
            {
                break;
            }
        }
        let check_inventory = {
            let s = self.state();
            s.awaiting_identity && !s.foreign_take
        };
        if check_inventory {
            if let Some(name) = pending.file.as_deref() {
                if self.completed_take(name)? {
                    self.finish()?;
                }
            }
        }
        Ok(self.snapshot())
    }

    fn reconcile(&self, frame: Frame) -> Result<(), E> {
        if let Frame::Record(1..=3, Some(name), _) = &frame {
            let mut s = self.state();
            if s.awaiting_identity
                && !s.foreign_take
                && s.take.phase == Phase::Ending
                && s.take.file.as_ref() == Some(name)
            {
                s.awaiting_identity = false;
                let quality = s.take.quality;
                drop(s);
                return self.command(0, quality).map(|_| ());
            }
        }
        self.handle(frame)
    }

    fn require_own_take(&self) -> Result<(), E> {
        let s = self.state();
        if s.foreign_take {
            Err(E::Permission)
        } else if s.connected && s.awaiting_identity {
            Err(E::UnknownOutcome)
        } else {
            Ok(())
        }
    }

    pub(crate) fn management_finished(&self) {
        self.transport.disconnect();
        self.lost();
        self.state().device = None;
    }

    pub(crate) fn recover_link(&self, patience: Duration) -> Result<(), E> {
        if self.state().connected {
            match self.storage_receive(10) {
                Ok(_) | Err(E::Disconnected) => {}
                Err(e) => return Err(e),
            }
        }
        if self.state().take.phase != Phase::Idle {
            return Err(E::Busy);
        }
        self.transport.disconnect();
        self.lost();
        let until = self.now() + patience;
        loop {
            match self.open(false) {
                Err(E::NoReply | E::Disconnected) if self.now() < until => {}
                result => return result.map(|_| ()),
            }
        }
    }

    fn finish(&self) -> Result<(), E> {
        self.change("stopped", |s| {
            s.awaiting_identity = false;
            s.last_audio = None;
            s.take = Take::default();
        })
    }

    fn handle(&self, frame: Frame) -> Result<(), E> {
        match frame {
            Frame::Button(action, quality) => {
                {
                    let mut s = self.state();
                    if action == 1 {
                        s.foreign_take = false;
                        s.awaiting_identity = false;
                    } else if s.foreign_take || s.awaiting_identity || s.take.phase == Phase::Idle {
                        return Ok(());
                    }
                }
                self.storage_write(protocol::record(action, quality))?;
                match action {
                    0 => self.change("ending", |s| s.take.phase = Phase::Ending)?,
                    1 => self.change("button", |s| {
                        s.take = Take {
                            phase: Phase::Starting,
                            quality,
                            from_button: true,
                            ..Take::default()
                        };
                        s.last_audio = Some(self.now());
                    })?,
                    2 => self.change("paused", |s| s.take.phase = Phase::Paused)?,
                    3 => self.change("resuming", |s| {
                        s.take.phase = Phase::Starting;
                        s.last_audio = Some(self.now());
                    })?,
                    _ => return Err(E::Corrupt),
                }
            }
            Frame::Record(0, file, _) => {
                let mut s = self.state();
                if s.foreign_take {
                    s.foreign_take = false;
                    return Ok(());
                }
                if s.take.phase == Phase::Idle
                    || s.awaiting_identity
                    || match file {
                        Some(ref name) => s.take.file.as_ref() != Some(name),
                        None => s.take.phase != Phase::Ending,
                    }
                {
                    return Ok(());
                }
                drop(s);
                self.finish()?;
            }
            Frame::Record(action, file, elapsed) => {
                {
                    let mut s = self.state();
                    let matching = file.is_some() && file == s.take.file;
                    if s.foreign_take
                        || s.take.phase == Phase::Idle
                        || (s.awaiting_identity && !matching)
                        || (s.take.file.is_some() && file.is_some() && !matching)
                        || (s.take.file.is_none() && elapsed > 0 && !s.take.from_button)
                    {
                        s.foreign_take = true;
                        return Ok(());
                    }
                    s.awaiting_identity = false;
                }
                self.change("heard", |s| {
                    if file.is_some() {
                        s.take.file = file
                    }
                    if action == 2 {
                        s.take.phase = Phase::Paused
                    } else if !matches!(s.take.phase, Phase::Recording | Phase::Ending) {
                        s.take.phase = Phase::Starting;
                        s.last_audio = Some(self.now());
                    }
                })?;
            }
            Frame::Audio(audio) => {
                let mut s = self.state();
                if s.foreign_take
                    || s.awaiting_identity
                    || matches!(s.take.phase, Phase::Paused | Phase::Ending | Phase::Idle)
                {
                    return Ok(());
                }
                let first = s.take.phase != Phase::Recording;
                s.take.phase = Phase::Recording;
                s.last_audio = Some(self.now());
                if first {
                    let kind = if s.take.from_button {
                        "deviceRecording"
                    } else {
                        "recording"
                    };
                    s.emit(kind, vec![]);
                }
                s.take.packets += audio.len() as u64;
                s.emit("packets", audio);
                self.changed.notify_all();
                drop(s);
                if first {
                    self.persist()?
                }
            }
            _ => {}
        }
        Ok(())
    }

    fn command(&self, action: u8, quality: u8) -> Result<Snapshot, E> {
        let limit = self.deadline(6000);
        let mut heard = false;
        for _ in 0..4 {
            self.check_cancelled()?;
            if !heard {
                self.storage_write(protocol::record(action, quality))?;
            }
            let until = (self.now() + Duration::from_millis(1500)).min(limit);
            while let Some(frame) = self.receive(until)? {
                if matches!(&frame,Frame::Record(a,_,_) if *a==action) {
                    heard = true
                }
                self.handle(frame)?;
                self.require_own_take()?;
                let phase = self.state().take.phase;
                match (action, phase) {
                    (0, Phase::Idle) | (1 | 3, Phase::Recording) | (2, Phase::Paused) => {
                        return Ok(self.snapshot())
                    }
                    (_, Phase::Idle) => return Err(E::Cancelled),
                    _ => {}
                }
            }
        }
        if matches!(action, 1 | 3) {
            self.change("noAudio", |s| s.take.phase = Phase::Interrupted)?;
            Err(E::NoAudio)
        } else {
            Err(E::NoReply)
        }
    }
}

#[uniffi::export]
impl Session {
    #[uniffi::constructor]
    pub fn new(
        transport: Arc<dyn Transport>,
        owner: String,
        directory: String,
        app_key: String,
        auth_key_hex: String,
    ) -> Result<Arc<Self>, E> {
        Self::with_clock(
            transport,
            Arc::new(SystemClock),
            owner,
            directory,
            app_key,
            auth_key_hex,
        )
    }

    pub fn scan(&self, timeout_ms: u32) -> Result<Vec<Device>, E> {
        let _guard = self.enter()?;
        if self.state().connected {
            return Err(E::Busy);
        }
        let found = self.transport.scan(timeout_ms)?;
        self.check_cancelled()?;
        Ok(found
            .into_iter()
            .filter_map(|scan| parse_device(scan).ok())
            .collect())
    }

    pub fn connect(&self, device: Device, bind: bool) -> Result<Snapshot, E> {
        let _guard = self.enter()?;
        if self.state().connected {
            return Err(E::Busy);
        }
        if device.handle.is_empty()
            || device.protocol < 21
            || device.address.len() != 17
            || !device.address.bytes().enumerate().all(|(i, b)| {
                if i % 3 == 2 {
                    b == b':'
                } else {
                    b.is_ascii_hexdigit()
                }
            })
        {
            return Err(E::Incompatible);
        }
        {
            let mut s = self.state();
            s.events.clear();
            s.device = Some(device);
            s.take = Take::default();
            s.progress = 0;
            s.restore_failed = false;
            s.foreign_take = false;
            s.awaiting_identity = false;
        }
        let dir = self.directory()?;
        fs::create_dir_all(&dir).map_err(|_| E::Io)?;
        let mut take: Take = match File::open(dir.join("take.json")) {
            Ok(f) => serde_json::from_reader(f).map_err(|_| E::Corrupt)?,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Take::default(),
            Err(_) => return Err(E::Io),
        };
        if take.phase == Phase::Recording {
            take.phase = Phase::Interrupted
        }
        self.state().take = take;
        self.open(bind)
    }

    pub fn reconnect(&self) -> Result<Snapshot, E> {
        let _guard = self.enter()?;
        if self.state().connected {
            return Err(E::Busy);
        }
        self.open(false)
    }

    pub fn start(&self, quality: u8) -> Result<Snapshot, E> {
        if quality > 2 {
            return Err(E::InvalidInput);
        }
        self.cancel();
        let _guard = self.operation.lock().unwrap();
        self.cancelled.store(false, Ordering::Release);
        if !self.state().connected {
            return Err(E::Disconnected);
        }
        self.require_own_take()?;
        if self.state().take.phase != Phase::Idle {
            return Err(E::Busy);
        }
        self.change("starting", |s| {
            s.take = Take {
                phase: Phase::Starting,
                quality,
                ..Take::default()
            };
            s.progress = 0;
            s.last_audio = Some(self.now());
        })?;
        self.command(1, quality)
    }

    pub fn pause(&self) -> Result<Snapshot, E> {
        let _guard = self.enter()?;
        if !self.state().connected {
            return Err(E::Disconnected);
        }
        self.require_own_take()?;
        let take = self.state().take.clone();
        if take.phase != Phase::Recording {
            return Err(E::Busy);
        }
        self.command(2, take.quality)
    }

    pub fn resume(&self) -> Result<Snapshot, E> {
        let _guard = self.enter()?;
        if !self.state().connected {
            return Err(E::Disconnected);
        }
        self.require_own_take()?;
        let take = self.state().take.clone();
        if take.phase != Phase::Paused {
            return Err(E::Busy);
        }
        self.change("resuming", |s| {
            s.take.phase = Phase::Starting;
            s.last_audio = Some(self.now());
        })?;
        self.command(3, take.quality)
    }

    pub fn stop(&self) -> Result<Snapshot, E> {
        let _guard = self.enter()?;
        self.require_own_take()?;
        let take = self.state().take.clone();
        if take.phase == Phase::Idle {
            return Ok(self.snapshot());
        }
        self.change("ending", |s| s.take.phase = Phase::Ending)?;
        if !self.state().connected {
            return Err(E::Disconnected);
        }
        self.command(0, take.quality)
    }

    pub fn poll(&self, timeout_ms: u32) -> Result<Snapshot, E> {
        let _guard = self.enter()?;
        if !self.state().connected {
            return Err(E::Disconnected);
        }
        if let Some(frame) = self.receive(self.deadline(timeout_ms))? {
            self.handle(frame)?;
        }
        if self
            .state()
            .battery_at
            .is_some_and(|at| self.elapsed(at) >= Duration::from_secs(30))
        {
            let charge = self.transport.battery().filter(|v| *v <= 100);
            let mut s = self.state();
            s.battery_at = Some(self.now());
            if s.battery != charge {
                s.battery = charge;
                s.emit("battery", vec![]);
                self.changed.notify_all();
            }
        }
        let s = self.state();
        if s.last_audio.is_some_and(|t| match s.take.phase {
            Phase::Starting => self.elapsed(t) >= Duration::from_secs(5),
            Phase::Recording => self.elapsed(t) >= Duration::from_secs(10),
            _ => false,
        }) {
            drop(s);
            self.change("noAudio", |s| s.take.phase = Phase::Interrupted)?;
            return Err(E::NoAudio);
        }
        Ok(s.snapshot())
    }

    pub fn snapshot(&self) -> Snapshot {
        self.state().snapshot()
    }
    pub fn cancel(&self) {
        self.cancelled.store(true, Ordering::Release);
        self.changed.notify_all();
    }
    pub fn disconnect(&self) {
        self.cancel();
        let _guard = self.operation.lock().unwrap();
        self.transport.disconnect();
        self.lost();
    }
    pub fn subscribe(&self) {
        self.state().subscribed = true;
    }
    pub fn unsubscribe(&self) {
        let mut s = self.state();
        s.subscribed = false;
        s.events.clear();
        self.changed.notify_all();
    }
    pub fn next_event(&self, timeout_ms: u32) -> Result<Option<NoteEvent>, E> {
        let (mut s, _) = self
            .changed
            .wait_timeout_while(
                self.state(),
                Duration::from_millis(timeout_ms.into()),
                |s| s.subscribed && s.events.is_empty(),
            )
            .unwrap();
        Ok(s.events.pop_front())
    }
}

impl Drop for Session {
    fn drop(&mut self) {
        self.transport.disconnect();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn queue_marks_dropped_audio_and_coalesces_progress() {
        let mut state = State {
            subscribed: true,
            ..State::default()
        };
        for _ in 0..300 {
            state.emit("packets", vec![vec![0; 40]]);
        }
        for progress in 0..1000 {
            state.progress = progress;
            state.emit("progress", vec![]);
        }
        assert_eq!(state.events.len(), 256);
        assert_eq!(state.events[0].kind, "overflow");
        assert!(state.events[0].audio.is_empty());
        assert_eq!(state.events[1].kind, "packets");
        assert_eq!(state.events[255].snapshot.progress, 999);
        assert_eq!(
            state.events.iter().filter(|e| e.kind == "progress").count(),
            1
        );
    }
}
