//! Where the other tools are, and handing them something. Everything here may take seconds, so it runs on threads of
//! its own and the window only gets the news.
use std::{
    cell::Cell,
    collections::BTreeMap,
    os::windows::process::CommandExt,
    path::{Path, PathBuf},
    process::{Command, Stdio},
    sync::{
        atomic::{AtomicBool, AtomicU64, Ordering},
        mpsc::{self, Receiver, Sender},
        Arc,
    },
    thread,
    time::{Duration, Instant},
};

use fast_protocol::{ask, start_with, Action, Answer, Code, Failed, Program, Request, ShowResults};
use fasthub_core::{
    search::{Ask, Reply, Source, LIMIT},
    settings::{Settings, TOOLS},
    takes_requests,
    updates::Updates,
};
use fasthub_win::system::{is_on_network, is_running, version_of};

use super::{shortcut, Mail};
use crate::{
    child::{told, Unheard},
    hub::{Errand, Outcome},
    latest::{newest, Rounds},
};

pub enum News {
    Answered {
        source: Source,
        number: u64,
        reply: Reply,
    },
    Ended(Errand, Outcome, Option<u64>),
    Found {
        files: BTreeMap<&'static str, PathBuf>,
        /// Whether installing and updating has anything to show: FastSetup is there, or this FastHub came from it.
        has_setup: bool,
    },
    /// With the number of the question.
    Updates(u64, Updates),
    /// Whether FastSetup could be started.
    SetupStarted(bool),
}

/// How long FastSetup may take to say what there is to update.
const LOOK: Duration = Duration::from_secs(20);
/// How long the end of FastHub waits for the thread that asks FastSetup.
const ENDING: Duration = Duration::from_secs(2);
/// No console window for a program that is only asked something.
const CREATE_NO_WINDOW: u32 = 0x0800_0000;

/// The program files of the tools that are there, by name.
type Files = Arc<Rounds<BTreeMap<&'static str, PathBuf>>>;

/// What the panel of FastNotes is to do, and who waits until that is done: it is told by the sender being dropped.
type Wish = (Option<Beside>, Option<Sender<()>>);

/// The panel of FastNotes beside the window.
pub struct Beside {
    pub text: String,
    pub x: i32,
    pub y: i32,
    pub width: i32,
    pub height: i32,
}

pub struct Tools {
    files: Files,
    mail: Mail,
    askers: [Sender<Ask>; 2],
    notes: Sender<Wish>,
    /// Whether the panel was ever wished for, so there may be one on the screen.
    is_wished: Cell<bool>,
    /// The thread that asks FastSetup, one question at a time.
    updates: Option<(Sender<u64>, thread::JoinHandle<()>)>,
    rounds: Arc<Rounds<()>>,
    /// FastHub ends, so nothing is waited for any more.
    is_ending: Arc<AtomicBool>,
}

impl Tools {
    pub fn new(mail: Mail) -> Self {
        let files = Files::default();
        let asker = |source| {
            let (sender, asks) = mpsc::channel();
            let (files, mail) = (files.clone(), mail.clone());
            thread::spawn(move || answer(source, &asks, &files, &mail));
            sender
        };
        let askers = [asker(Source::Files), asker(Source::Hosts)];
        let (notes, wishes) = mpsc::channel();
        let known = files.clone();
        thread::spawn(move || show_notes(&wishes, &known));
        let rounds = Arc::new(Rounds::default());
        let is_ending = Arc::new(AtomicBool::new(false));
        let (sender, wished) = mpsc::channel();
        let (latest, stop, news) = (rounds.clone(), is_ending.clone(), mail.clone());
        let worker = thread::spawn(move || ask_setup(&wished, &latest, &stop, &news));
        let updates = Some((sender, worker));
        Self { files, mail, askers, notes, is_wished: Cell::new(false), updates, rounds, is_ending }
    }

    /// Asks FastSetup what there is to update. The answer to an earlier question is dropped.
    pub fn look_for_updates(&self) {
        if let Some((sender, _)) = &self.updates {
            _ = sender.send(self.rounds.begin());
        }
    }

    /// Whether no later question was asked than the one with this number.
    pub fn is_latest_look(&self, round: u64) -> bool {
        self.rounds.is_latest(round)
    }

    pub fn open_setup(&self) {
        let mail = self.mail.clone();
        thread::spawn(move || {
            let is_started = setup().is_some_and(|mut command| match command.spawn() {
                Ok(_) => true,
                Err(error) => {
                    fast_log::error("Start", &error);
                    false
                }
            });
            mail.tell(News::SetupStarted(is_started).into());
        });
    }

    /// Looks for the program files anew. A drive that sleeps may take its time.
    pub fn look(&self, settings: &Settings) {
        let (own, files, mail) = (settings.tools.clone(), self.files.clone(), self.mail.clone());
        // A look that is slow must not undo what a later one found.
        let round = files.begin();
        thread::spawn(move || {
            let found: BTreeMap<_, _> = TOOLS
                .into_iter()
                .filter_map(|tool| {
                    Some((tool.name(), own.get(tool.name()).map(PathBuf::from).or_else(|| beside(tool))?))
                })
                // Nothing is started from the network. Asked first, so that a server is not waited for.
                .filter(|(_, file)| !is_on_network(file) && file.is_file())
                .collect();
            // An installed one that has lost its FastSetup still shows the rows, so that this is noticed.
            let has_setup = is_installed();
            files.finish(round, found, |found| mail.tell(News::Found { files: found.clone(), has_setup }.into()));
        });
    }

    pub fn ask(&self, ask: Ask) {
        let asker = match ask.source {
            Source::Files => &self.askers[0],
            Source::Hosts => &self.askers[1],
        };
        _ = asker.send(ask);
    }

    pub fn run(&self, errand: Errand, shot: Option<u64>) {
        let (file, mail) = (file_of(&self.files, errand.tool), self.mail.clone());
        thread::spawn(move || {
            let mut outcome = file.map_or(Outcome::CannotStart, |file| run(&errand, &file));
            // Not found or not answering at its pipe does not mean that it is closed.
            if errand.action == (Action::Lock {}) && matches!(outcome, Outcome::CannotStart | Outcome::NotRunning) {
                let program = format!("{}.exe", errand.tool.name());
                outcome = match is_running(&program) {
                    Some(false) => Outcome::NotRunning,
                    _ => Outcome::NoAnswer,
                };
            }
            mail.tell(News::Ended(errand, outcome, shot).into());
        });
    }

    /// Lets FastNotes show what it finds beside the window, or close that again.
    pub fn show_notes(&self, wish: Option<Beside>) {
        self.is_wished.set(self.is_wished.get() || wish.is_some());
        _ = self.notes.send((wish, None));
    }

    /// Closes the panel, and gives what ends once FastNotes has answered. None when there never was one.
    pub fn hide_notes(&self) -> Option<Receiver<()>> {
        if !self.is_wished.get() {
            return None;
        }
        let (done, gone) = mpsc::channel();
        _ = self.notes.send((None, Some(done)));
        Some(gone)
    }
}

/// So that FastSetup is not left running behind a FastHub that has ended.
impl Drop for Tools {
    fn drop(&mut self) {
        self.is_ending.store(true, Ordering::SeqCst);
        if let Some((sender, worker)) = self.updates.take() {
            drop(sender);
            // Not joined, which could wait for ever. It is let go of when the time is over.
            let start = Instant::now();
            while !worker.is_finished() && start.elapsed() < ENDING {
                thread::sleep(Duration::from_millis(10));
            }
        }
    }
}

/// Only the installed Hub can open FastSetup, even from an explicit command. A portable download
/// must not expose an installer just because another folder happens to be next to it.
fn setup() -> Option<Command> {
    let own = std::env::current_exe().ok()?;
    if !shortcut::is_installed(&own) {
        return None;
    }
    let programs = own.parent()?.parent()?;
    let folder = programs.join("FastSetup");
    let file = ["FastSetup.exe", "FastSetup.old.exe"]
        .into_iter()
        .map(|name| folder.join(name))
        .find(|file| !is_on_network(file) && file.is_file())?;
    let mut command = Command::new(file);
    // A folder that a program works in cannot be renamed, and FastSetup renames those of the programs.
    command.current_dir(programs).stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null());
    Some(command)
}

/// Whether this is the FastHub that FastSetup installed.
fn is_installed() -> bool {
    std::env::current_exe().is_ok_and(|own| shortcut::is_installed(&own))
}

fn ask_setup(wished: &Receiver<u64>, rounds: &Rounds<()>, stop: &AtomicBool, mail: &Mail) {
    while let Ok(first) = wished.recv() {
        // Only the latest question counts.
        let round = wished.try_iter().last().unwrap_or(first);
        // Only the installed FastHub runs FastSetup without being asked to. Elsewhere it is not FastHub that decides
        // who may put a folder beside its own.
        let updates = match setup() {
            None => Updates::NoSetup,
            Some(mut command) => {
                command.arg("updates").creation_flags(CREATE_NO_WINDOW);
                // A question that a newer one waits behind is of no use any more.
                let is_over = || stop.load(Ordering::SeqCst) || !rounds.is_latest(round);
                match told(&mut command, LOOK, is_over) {
                    Ok(bytes) => String::from_utf8(bytes).map_or(Updates::Failed, |text| Updates::from_text(&text)),
                    Err(Unheard::Late) => Updates::Late,
                    Err(Unheard::Failed) => Updates::Failed,
                }
            }
        };
        rounds.finish(round, (), |()| mail.tell(News::Updates(round, updates).into()));
    }
}

/// Every tool has a folder of its own beside that of FastHub.
fn beside(tool: Program) -> Option<PathBuf> {
    let own = std::env::current_exe().ok()?;
    Some(own.parent()?.parent()?.join(tool.name()).join(format!("{}.exe", tool.name())))
}

fn file_of(files: &Files, tool: Program) -> Option<PathBuf> {
    files.read().get(tool.name()).cloned()
}

fn request(action: Action) -> Request {
    static LAST: AtomicU64 = AtomicU64::new(0);
    Request { id: format!("hub-{}", LAST.fetch_add(1, Ordering::Relaxed)), action }
}

fn answer(source: Source, asks: &Receiver<Ask>, files: &Files, mail: &Mail) {
    let tool = match source {
        Source::Files => Program::FastFiles,
        Source::Hosts => Program::FastRemote,
    };
    for asked in asks {
        let search = Action::Search(fast_protocol::Search { text: asked.text, limit: LIMIT });
        let reply = match file_of(files, tool) {
            None => Reply::Off,
            Some(file) => match ask(tool, &file, &request(search)) {
                Ok(answer) => Reply::from_answer(source, &answer),
                Err(Failed::NotRunning) => Reply::NotRunning,
                Err(_) => Reply::Failed,
            },
        };
        mail.tell(News::Answered { source, number: asked.number, reply }.into());
    }
}

fn run(errand: &Errand, file: &Path) -> Outcome {
    let send = |action: Action| ask(errand.tool, file, &request(action));
    let answer = match (send(errand.action.clone()), &errand.action) {
        // An older FastNotes has no small window for it. Nothing has happened yet, so its big one may be shown.
        (Ok(Answer { code: Code::ACTION, .. }), Action::QuickNote {}) => send(Action::Show {}),
        (answer, _) => answer,
    };
    match answer {
        Err(Failed::NotRunning) if errand.is_starting => start(errand, file),
        answer => outcome(answer),
    }
}

fn outcome(answer: Result<Answer, Failed>) -> Outcome {
    match answer {
        Ok(Answer { code: Code::TAKEN, .. }) => Outcome::Taken,
        Ok(Answer { code: Code::NO_ANSWER, .. }) | Err(Failed::NoAnswer) => Outcome::NoAnswer,
        Ok(answer) => Outcome::Refused(answer.message),
        Err(Failed::NotRunning) => Outcome::NotRunning,
        Err(Failed::Invalid(Code::TOO_LARGE)) => Outcome::TooLarge,
        Err(Failed::Invalid(_)) => Outcome::Refused(String::new()),
        Err(Failed::NotAllowed(_)) => Outcome::Refused("開著的不是設定裡的那個程式".into()),
        Err(Failed::NotSent(error)) => {
            fast_log::error("Send", &error);
            Outcome::NoAnswer
        }
    }
}

#[test]
fn a_forwarded_request_may_have_arrived() {
    assert_eq!(outcome(Ok(Code::NO_ANSWER.into())), Outcome::NoAnswer);
    assert_eq!(outcome(Err(Failed::NoAnswer)), Outcome::NoAnswer);
    assert_eq!(outcome(Ok(Code::ACTION.into())), Outcome::Refused(String::new()));
}

/// The version is looked at first: a program that cannot be asked is only opened.
fn start(errand: &Errand, file: &Path) -> Outcome {
    if takes_requests(errand.tool, version_of(file)) {
        match start_with(file, &request(errand.action.clone())) {
            // It has ended again without a window.
            Ok(Answer { code: Code::ACTION, .. }) => {}
            Err(Failed::NotSent(_)) => return Outcome::CannotStart,
            answer => return outcome(answer),
        }
    }
    let Some(mut command) = plain_command(file) else { return Outcome::CannotStart };
    match command.spawn() {
        Ok(_) => Outcome::OnlyOpened,
        Err(error) => {
            fast_log::error("Start", &error);
            Outcome::CannotStart
        }
    }
}

/// Like start_with, do not leave the tool working in the folder of the caller.
fn plain_command(file: &Path) -> Option<Command> {
    if !file.is_absolute() {
        return None;
    }
    let mut command = Command::new(file);
    command.current_dir(file.parent()?).stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null());
    Some(command)
}

#[test]
fn a_plain_start_uses_the_folder_of_the_program() {
    let file = Path::new(r"C:\Programs\Tool\Tool.exe");
    let command = plain_command(file).unwrap();
    assert_eq!(command.get_program(), file.as_os_str());
    assert_eq!(command.get_current_dir(), file.parent());
    assert!(plain_command(Path::new("Tool.exe")).is_none());
}

/// Keep the last path for later hide requests unless the panel is known to be gone.
fn ready_for_panel(
    shown: &mut Option<PathBuf>,
    next: Option<&Path>,
    hide: impl FnOnce(&Path) -> Result<Answer, Failed>,
    running: impl FnOnce(&str) -> Option<bool>,
) -> bool {
    let Some(previous) = shown.as_deref().filter(|path| Some(*path) != next) else { return true };
    match hide(previous) {
        Ok(Answer { code: Code::TAKEN, .. }) => {}
        Err(Failed::NotRunning)
            if previous.file_name().and_then(|name| name.to_str()).and_then(running) == Some(false) => {}
        // A new copy may already own the pipe. Nothing was sent. The new show request checks its own
        // destination independently, and replaces the remembered path only if it could have arrived.
        Err(Failed::NotAllowed(_)) => return next.is_some(),
        _ => return false,
    }
    *shown = None;
    true
}

#[test]
fn rediscovery_cannot_lose_the_previous_panel() {
    let original = Path::new("original");
    let mut shown = Some(original.to_owned());
    assert!(ready_for_panel(&mut shown, Some(original), |_| unreachable!(), |_| unreachable!()));
    let other = Some(Path::new("other"));
    for result in [Err(Failed::NoAnswer), Ok(Code::ACTION.into()), Ok(Code::NO_ANSWER.into())] {
        assert!(!ready_for_panel(
            &mut shown,
            other,
            |path| {
                assert_eq!(path, original);
                result
            },
            |_| unreachable!()
        ));
        assert_eq!(shown.as_deref(), Some(original));
    }
    assert!(ready_for_panel(
        &mut shown,
        None,
        |path| {
            assert_eq!(path, original);
            Ok(Code::TAKEN.into())
        },
        |_| unreachable!()
    ));
    assert!(shown.is_none());
    assert!(ready_for_panel(&mut shown, None, |_| unreachable!(), |_| unreachable!()));
}

#[test]
fn a_copy_that_has_ended_does_not_block_the_next_one() {
    let original = Path::new(r"C:\Apps\NotesBackup.exe");
    let other = Some(Path::new("other"));
    let mut shown = Some(original.to_owned());
    for present in [Some(true), None] {
        assert!(!ready_for_panel(
            &mut shown,
            None,
            |_| Err(Failed::NotRunning),
            |name| {
                assert_eq!(name, "NotesBackup.exe");
                present
            }
        ));
        assert_eq!(shown.as_deref(), Some(original));
    }
    // The replacement is already open. Its pipe refuses the old path. Only the new show may proceed.
    let refused = |_: &Path| Err(Failed::NotAllowed(String::new()));
    assert!(!ready_for_panel(&mut shown, None, refused, |_| unreachable!()));
    assert!(ready_for_panel(&mut shown, other, refused, |_| unreachable!()));
    assert_eq!(shown.as_deref(), Some(original));
    // We saw the old process exit before the replacement opened.
    assert!(ready_for_panel(&mut shown, None, |_| Err(Failed::NotRunning), |_| Some(false)));
    assert!(shown.is_none());
    assert!(ready_for_panel(&mut shown, other, |_| unreachable!(), |_| unreachable!()));
}

/// Nothing depends on this, so what does not work stays unsaid. A version that does not know the panel is not asked
/// again until the window opens anew.
fn show_notes(wishes: &Receiver<Wish>, files: &Files) {
    let (mut shown, mut is_known) = (None, true);
    while let Ok(first) = wishes.recv() {
        // Only the latest wish counts. Whoever waits is let go at the end of the round.
        let (wish, _waiting) = newest(first, wishes.try_iter());
        let file = wish.as_ref().and_then(|_| file_of(files, Program::FastNotes));
        // Retry a failed hide on a later wish, never in a loop while the other tool is not answering.
        let ready = ready_for_panel(
            &mut shown,
            file.as_deref(),
            |previous| ask(Program::FastNotes, previous, &request(Action::HideResults {})),
            is_running,
        );
        match wish {
            Some(at) if ready && is_known => {
                let Some(file) = file else { continue };
                let results = ShowResults {
                    text: at.text,
                    x: at.x.into(),
                    y: at.y.into(),
                    width: at.width.max(1) as u64,
                    height: at.height.max(1) as u64,
                };
                match ask(Program::FastNotes, &file, &request(Action::ShowResults(results))) {
                    Ok(Answer { code: Code::TAKEN, .. }) => shown = Some(file),
                    Ok(Answer { code: Code::NO_ANSWER, .. }) | Err(Failed::NoAnswer) => {
                        // It may be there. Hide it on close, but do not ask again in the meantime.
                        shown = Some(file);
                        is_known = false;
                    }
                    Ok(answer) => is_known = answer.code != Code::ACTION,
                    Err(_) => is_known = false,
                }
            }
            Some(_) => {}
            None => is_known = true,
        }
    }
}
