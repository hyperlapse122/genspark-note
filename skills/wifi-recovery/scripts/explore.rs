//! Explores every state that the real `Switcher` can reach. `check.py` compiles this file into a
//! scratch copy of note-desktop as a child module of `wifi`, so it sees the private items.
//!
//! One step is one public operation of one process, or one event outside the program. Inside an
//! operation, every driver call and every cancellation check asks the oracle what happens, and the
//! exploration repeats the operation until it has tried every answer.

use super::*;
use std::cell::RefCell;
use std::collections::{BTreeMap, HashMap};
use std::rc::Rc;

const SSID: &str = "Note";
const PASSWORD: &str = "test-only-password";

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
enum Net {
    Off,
    Home,
    Cafe,
    Note,
}

impl Net {
    fn named(name: &[u8]) -> Self {
        [Self::Home, Self::Cafe, Self::Note]
            .into_iter()
            .find(|net| format!("{net:?}").as_bytes() == name)
            .expect("a network of this file")
    }
}

/// What survives between two operations.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
struct State {
    net: Net,
    /// The network that the user had or chose last. `Net::Off` when there was none.
    wanted: Net,
    /// The user chose a network after the record in the journal was made.
    moved: bool,
    /// The network in the journal's record. `None` without a journal.
    journal: Option<Net>,
    /// The process that holds the lock between operations.
    holder: Option<usize>,
}

/// Replays one list of answers and extends it with first choices.
#[derive(Default)]
struct Oracle {
    answers: Vec<(usize, usize)>,
    at: usize,
    story: Vec<String>,
}

impl Oracle {
    fn choose(&mut self, options: &[&str]) -> usize {
        if self.at == self.answers.len() {
            self.answers.push((0, options.len()));
        }
        let (answer, count) = self.answers[self.at];
        assert_eq!(count, options.len(), "the operation is not deterministic");
        self.at += 1;
        if !options[answer].is_empty() {
            self.story.push(options[answer].to_owned());
        }
        answer
    }

    fn next(&mut self) -> bool {
        self.at = 0;
        self.story.clear();
        while let Some((answer, count)) = self.answers.pop() {
            if answer + 1 < count {
                self.answers.push((answer + 1, count));
                return true;
            }
        }
        false
    }
}

struct World {
    state: State,
    oracle: Oracle,
    directory: PathBuf,
    /// The running process was killed. What it does from here on has no effect.
    dead: Option<Option<Net>>,
    /// The user switched networks during this operation.
    switched: bool,
    /// The record in the journal is from an import of the running process, not from an earlier one.
    importing: bool,
    /// The network that the program saw when it looked, after it last tried to leave the Note.
    looked: Option<Net>,
    broken: Vec<&'static str>,
}

impl World {
    fn journal(&self) -> Option<Net> {
        let bytes = fs::read(self.directory.join(JOURNAL)).ok()?;
        let record: Recovery = serde_json::from_slice(&bytes).expect("a whole record");
        Some(record.previous.as_deref().map_or(Net::Off, Net::named))
    }

    fn die(&mut self) -> NoteError {
        self.dead = Some(self.journal());
        NoteError::Io
    }

    /// Events that can come before any driver call. True when the process is dead.
    fn interrupted(&mut self) -> bool {
        if self.dead.is_some() {
            return true;
        }
        let events = [
            "",
            "the process is killed",
            "the user switches the computer to Cafe",
        ];
        // One switch by the user within one operation is enough, and it keeps the runs few.
        let possible = if self.switched { 2 } else { 3 };
        match self.oracle.choose(&events[..possible]) {
            1 => {
                self.die();
            }
            2 => {
                self.switched = true;
                self.state.net = Net::Cafe;
                self.state.wanted = Net::Cafe;
                self.state.moved = true;
            }
            _ => (),
        }
        self.dead.is_some()
    }
}

type Shared = Rc<RefCell<World>>;

/// The operating system. Each method allows what the Linux, macOS and Windows drivers allow.
struct Os(Shared);

impl Os {
    /// Another process tries to recover while this one is inside a driver call.
    fn contend(&self) {
        let directory = self.0.borrow().directory.clone();
        let mut other = Switcher::new(directory, Bystander);
        if other.recover() != Err(NoteError::Busy) {
            self.0.borrow_mut().broken.push("OneSwitcher");
        }
    }

    fn finish(&self) -> Result<(), NoteError> {
        let mut world = self.0.borrow_mut();
        match world
            .oracle
            .choose(&["", "the process is killed right after"])
        {
            1 => Err(world.die()),
            _ => Ok(()),
        }
    }
}

impl Driver for Os {
    fn adapters(&mut self) -> Result<Vec<Adapter>, NoteError> {
        let mut world = self.0.borrow_mut();
        if world.interrupted() {
            return Err(NoteError::Io);
        }
        let hidden = world.oracle.choose(&["", "the current network is hidden"]) == 1;
        // The new record will name the network that the computer has now. If the user's choice was
        // already taken away, UserChoiceKept has reported it.
        if world.state.moved {
            world.state.moved = false;
            world.state.wanted = world.state.net;
        }
        Ok(vec![Adapter {
            id: "wlan0".into(),
            prior: match world.state.net {
                _ if hidden => Prior::Unknown,
                Net::Off => Prior::Disconnected,
                net => Prior::Connected(format!("{net:?}").into_bytes()),
            },
        }])
    }

    fn join(
        &mut self,
        _: &Recovery,
        _: &str,
        cancelled: &dyn Fn() -> bool,
    ) -> Result<(), NoteError> {
        self.contend();
        {
            let mut world = self.0.borrow_mut();
            if world.interrupted() {
                return Err(NoteError::Io);
            }
            world.importing = true;
            if world.journal().is_none() {
                world.broken.push("RecordBeforeSwitch");
            }
            let outcomes = [
                "the computer joins the Note",
                "joining the Note fails and leaves the computer offline",
                "joining the Note reports an error although the computer is on it",
                "the Note is not found",
            ];
            let outcome = world.oracle.choose(&outcomes);
            world.state.net = [Net::Note, Net::Off, Net::Note, world.state.net][outcome];
            if outcome > 0 {
                return Err(NoteError::Network);
            }
        }
        self.finish()?;
        check_cancelled(cancelled)
    }

    fn release(&mut self, _: &Recovery) -> Result<(), NoteError> {
        self.contend();
        {
            let mut world = self.0.borrow_mut();
            if world.interrupted() {
                return Err(NoteError::Io);
            }
            world.looked = None;
            if world.oracle.choose(&["", "leaving the Note fails"]) == 1 {
                return Err(NoteError::Permission);
            }
            if world.state.net == Net::Note {
                world
                    .oracle
                    .story
                    .push("the computer leaves the Note".into());
                world.state.net = Net::Off;
            }
        }
        self.finish()
    }

    fn elsewhere(&mut self, _: &Recovery) -> Result<bool, NoteError> {
        self.contend();
        let mut world = self.0.borrow_mut();
        if world.interrupted() {
            return Err(NoteError::Io);
        }
        if world.oracle.choose(&["", "the current network is hidden"]) == 1 {
            return Err(NoteError::Permission);
        }
        world.looked = Some(world.state.net);
        Ok(!matches!(world.state.net, Net::Off | Net::Note))
    }

    fn rejoin(&mut self, _: &Recovery, previous: &[u8]) -> Result<(), NoteError> {
        self.contend();
        {
            let mut world = self.0.borrow_mut();
            if world.interrupted() {
                return Err(NoteError::Io);
            }
            let previous = Net::named(previous);
            let now = world.state.net;
            if now == previous {
                return Ok(());
            }
            // No system can connect only if nothing changed since the look, so a switch in that
            // instant is not counted.
            let seen = world.looked.is_none_or(|net| net == now);
            if world.state.moved && now == world.state.wanted && seen {
                let rule = if world.importing {
                    "UserChoiceKeptAfterImport"
                } else {
                    "UserChoiceKeptAtRecovery"
                };
                world.broken.push(rule);
            }
            let outcomes = [
                format!("the computer leaves {now:?} for {previous:?}"),
                format!("{previous:?} is out of range and the computer ends up offline"),
                format!("{previous:?} is out of range and nothing changes"),
            ];
            let outcome = world
                .oracle
                .choose(&outcomes.each_ref().map(String::as_str));
            world.state.net = [previous, Net::Off, now][outcome];
            if outcome > 0 {
                return Err(NoteError::Network);
            }
        }
        self.finish()
    }
}

/// A second process that must not get past the lock.
struct Bystander;

impl Driver for Bystander {
    fn adapters(&mut self) -> Result<Vec<Adapter>, NoteError> {
        Err(NoteError::Io)
    }
    fn join(&mut self, _: &Recovery, _: &str, _: &dyn Fn() -> bool) -> Result<(), NoteError> {
        Err(NoteError::Io)
    }
    fn release(&mut self, _: &Recovery) -> Result<(), NoteError> {
        Err(NoteError::Io)
    }
    fn elsewhere(&mut self, _: &Recovery) -> Result<bool, NoteError> {
        Err(NoteError::Io)
    }
    fn rejoin(&mut self, _: &Recovery, _: &[u8]) -> Result<(), NoteError> {
        Err(NoteError::Io)
    }
}

#[derive(Clone, Copy, Debug)]
enum Step {
    Join(usize),
    Leave(usize),
    Recover(usize),
    Exit(usize),
    Kill(usize),
    UserPicks(Net),
    SystemReconnects,
}

impl Step {
    fn story(self) -> String {
        match self {
            Self::Join(p) => format!("process {p} starts a Wi-Fi import (join)"),
            Self::Leave(p) => format!("process {p} ends the import (leave)"),
            Self::Recover(p) => format!("process {p} runs recovery, as at startup (recover)"),
            Self::Exit(p) => format!("process {p} exits normally (drop)"),
            Self::Kill(p) => format!("process {p} is killed"),
            Self::UserPicks(net) => format!("the user switches the computer to {net:?}"),
            Self::SystemReconnects => "the system reconnects to the user's network".into(),
        }
    }
}

struct Bench {
    directory: tempfile::TempDir,
}

impl Bench {
    /// Runs the real operation from `state` with the answers in `oracle`.
    fn run(&self, state: &State, step: Step, oracle: Oracle) -> World {
        let directory = self.directory.path().to_owned();
        let journal = directory.join(JOURNAL);
        let _ = fs::remove_file(&journal);
        if let Some(previous) = state.journal {
            let record = Recovery {
                adapter: "wlan0".into(),
                ssid: SSID.into(),
                previous: (previous != Net::Off).then(|| format!("{previous:?}").into_bytes()),
                profile: Uuid::nil(),
                preexisting_profile: false,
            };
            fs::write(&journal, serde_json::to_vec(&record).unwrap()).unwrap();
        }
        let shared = Rc::new(RefCell::new(World {
            state: state.clone(),
            oracle,
            directory: directory.clone(),
            dead: None,
            switched: false,
            importing: state.holder.is_some(),
            looked: None,
            broken: Vec::new(),
        }));
        let mut processes = [0, 1].map(|_| Switcher::new(directory.clone(), Os(shared.clone())));
        if let Some(holder) = state.holder {
            processes[holder].lock = Some(processes[holder].lock().unwrap());
        }

        let cancelled = || {
            let mut world = shared.borrow_mut();
            world.dead.is_none() && world.oracle.choose(&["", "the user cancels"]) == 1
        };
        let mut actor = None;
        let mut gone = false;
        match step {
            Step::Join(p) => {
                actor = Some(p);
                let _ = processes[p].join(SSID.into(), PASSWORD, &cancelled);
            }
            Step::Leave(p) => {
                actor = Some(p);
                let _ = processes[p].leave();
            }
            Step::Recover(p) => {
                actor = Some(p);
                let _ = processes[p].recover();
            }
            Step::Exit(p) => {
                actor = Some(p);
                gone = true;
                let fresh = Switcher::new(directory.clone(), Os(shared.clone()));
                drop(std::mem::replace(&mut processes[p], fresh));
            }
            Step::Kill(p) => {
                actor = Some(p);
                let mut world = shared.borrow_mut();
                world.die();
                // NetworkManager drops the activation with its client. The other systems keep it.
                if state.holder == Some(p)
                    && world.state.net == Net::Note
                    && world
                        .oracle
                        .choose(&["", "the system drops the Note's network"])
                        == 1
                {
                    world.state.net = Net::Off;
                }
            }
            Step::UserPicks(net) => {
                let mut world = shared.borrow_mut();
                world.state.net = net;
                world.state.wanted = net;
                world.state.moved = state.journal.is_some() || state.holder.is_some();
            }
            Step::SystemReconnects => {
                let mut world = shared.borrow_mut();
                world.state.net = world.state.wanted;
            }
        }

        let killed = shared.borrow().dead;
        let mut holder = (0..2).find(|p| processes[*p].lock.is_some());
        if killed.is_some() && holder == actor {
            holder = None;
        }
        if gone && holder == actor {
            holder = None;
        }
        let after = killed.unwrap_or_else(|| shared.borrow().journal());
        // Nothing that a destructor does from here on belongs to the step.
        shared.borrow_mut().dead.get_or_insert(None);
        drop(processes);

        let mut world = Rc::try_unwrap(shared).ok().unwrap().into_inner();
        world.state.journal = after;
        world.state.holder = holder.map(|_| 0); // the one that holds the lock is number 0
        world.check();
        world
    }
}

impl World {
    fn check(&mut self) {
        let state = &mut self.state;
        if state.net == Net::Note && state.journal.is_none() {
            self.broken.push("RecordBeforeSwitch");
        }
        if state.journal.is_none() && state.holder.is_none() {
            if !state.moved && state.net != state.wanted {
                self.broken.push("NetworkRestored");
            }
            // The program is done here, so what the computer has now is where the next run starts.
            state.wanted = state.net;
            state.moved = false;
        }
        self.broken.sort_unstable();
        self.broken.dedup();
    }
}

/// How a state was reached: the number of events, the state before it, and what happened.
#[derive(Clone)]
struct Trail {
    events: usize,
    last: Option<(State, Vec<String>)>,
}

fn path(from: &HashMap<State, Trail>, mut trail: Trail) -> Vec<String> {
    let mut steps = Vec::new();
    while let Some((before, story)) = trail.last {
        if from[&before].last.is_none() {
            steps.push(story.join("; "));
            steps.push(format!("start: the computer is on {:?}", before.net));
            break;
        }
        steps.push(story.join("; "));
        trail = from[&before].clone();
    }
    steps.reverse();
    steps
}

#[test]
fn explore() {
    let bench = Bench {
        directory: tempfile::tempdir().unwrap(),
    };
    let begun = Instant::now();
    let mut from: HashMap<State, Trail> = HashMap::new();
    // The state with the fewest events comes first, so each reported path is a shortest one.
    let mut queue = BTreeMap::from([(0, Vec::new())]);
    for net in [Net::Home, Net::Off] {
        let state = State {
            net,
            wanted: net,
            moved: false,
            journal: None,
            holder: None,
        };
        let trail = Trail {
            events: 0,
            last: None,
        };
        from.insert(state.clone(), trail);
        queue.get_mut(&0).unwrap().push(state);
    }
    let mut runs = 0;
    let mut found: BTreeMap<&str, Trail> = BTreeMap::new();
    while let Some((events, states)) = queue.pop_first() {
        for state in states {
            if from[&state].events < events {
                continue; // a shorter way was found later
            }
            let mut steps = vec![Step::UserPicks(Net::Home), Step::UserPicks(Net::Cafe)];
            if state.net == Net::Off && state.wanted != Net::Off {
                steps.push(Step::SystemReconnects);
            }
            // Processes that do not hold the lock are alike.
            for p in 0..=usize::from(state.holder.is_some()) {
                steps.extend([
                    Step::Join(p),
                    Step::Leave(p),
                    Step::Recover(p),
                    Step::Exit(p),
                    Step::Kill(p),
                ]);
            }
            for step in steps {
                let mut oracle = Oracle::default();
                loop {
                    let world = bench.run(&state, step, oracle);
                    runs += 1;
                    let mut story = vec![step.story()];
                    story.extend(world.oracle.story.iter().cloned());
                    let trail = Trail {
                        // A switch by the user between two operations is easier to follow.
                        events: events + story.len() + usize::from(world.switched),
                        last: Some((state.clone(), story)),
                    };
                    for rule in &world.broken {
                        if found.get(rule).is_none_or(|old| trail.events < old.events) {
                            found.insert(rule, trail.clone());
                        }
                    }
                    let known = from.get(&world.state);
                    if known.is_none_or(|old| trail.events < old.events) {
                        queue
                            .entry(trail.events)
                            .or_default()
                            .push(world.state.clone());
                        from.insert(world.state.clone(), trail);
                    }
                    oracle = world.oracle;
                    if !oracle.next() {
                        break;
                    }
                }
            }
        }
    }
    let seconds = begun.elapsed().as_secs();
    println!(
        "EXPLORED {} states, {runs} runs of the real code, {seconds} s",
        from.len()
    );
    for (rule, trail) in found {
        println!("BROKEN {rule}");
        for (number, step) in path(&from, trail).iter().enumerate() {
            println!("  {number}. {step}");
        }
    }
    println!("DONE");
}
