//! Check output limits and the exit of the direct child on Unix. The Windows tests use a separate program.
#![cfg(unix)]
use std::{
    fs,
    path::PathBuf,
    process::Command,
    sync::atomic::{AtomicBool, Ordering},
    thread,
    time::{Duration, Instant},
};

use fasthub::child::{told, Unheard, MOST_OUTPUT};

const LONG: Duration = Duration::from_secs(10);
const SHORT: Duration = Duration::from_millis(300);

fn shell(script: &str) -> Command {
    let mut command = Command::new("/bin/sh");
    command.args(["-c", script]);
    command
}

fn run(script: &str, patience: Duration) -> Result<Vec<u8>, Unheard> {
    let start = Instant::now();
    let said = told(&mut shell(script), patience, || false);
    assert!(start.elapsed() < Duration::from_secs(5), "it took too long: {script}");
    said
}

/// Where a script writes down who it is.
struct Note(PathBuf);

impl Note {
    fn new(name: &str) -> Self {
        let path = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join(name);
        _ = fs::remove_file(&path);
        Self(path)
    }

    fn writing(&self, then: &str) -> String {
        format!("echo $$ > '{}'; {then}", self.0.display())
    }

    /// Neither running nor waiting to be waited for.
    #[track_caller]
    fn assert_gone(&self) {
        let id = fs::read_to_string(&self.0).unwrap();
        let pid: u32 = id.trim().parse().unwrap();
        assert!(!exists(pid), "{id} is left behind");
    }
}

// POSIX signal zero checks existence without delivering a signal. Also works on macOS, which has no /proc.
fn exists(pid: u32) -> bool {
    assert!(pid > 0);
    Command::new("/bin/kill").args(["-0", &pid.to_string()]).output().unwrap().status.success()
}

#[test]
fn the_existence_check_sees_a_live_process() {
    assert!(exists(std::process::id()));
}

#[test]
fn what_it_says_is_heard() {
    assert_eq!(run("echo one line", LONG), Ok(b"one line\n".to_vec()));
    assert_eq!(run("cat; echo nothing to read", LONG), Ok(b"nothing to read\n".to_vec()));
    assert_eq!(run("echo no >&2", LONG), Ok(Vec::new()));
}

#[test]
fn only_an_ending_that_went_well_counts() {
    assert_eq!(run("echo one line; exit 1", LONG), Err(Unheard::Failed));
    assert_eq!(run("echo one line; kill -9 $$", LONG), Err(Unheard::Failed));
    assert_eq!(told(&mut Command::new("/no/such/program"), LONG, || false), Err(Unheard::Failed));
}

#[test]
fn only_so_much_is_kept() {
    let zeros = |count: usize| format!("head -c {count} /dev/zero");
    assert_eq!(run(&zeros(MOST_OUTPUT), LONG).map(|said| said.len()), Ok(MOST_OUTPUT));
    assert_eq!(run(&zeros(MOST_OUTPUT + 1), LONG), Err(Unheard::Failed));
    let note = Note::new("endless");
    assert_eq!(run(&note.writing("exec cat /dev/zero"), LONG), Err(Unheard::Failed));
    note.assert_gone();
}

#[test]
fn one_that_does_not_end_is_ended() {
    for (name, then) in
        [("silent", "exec sleep 30"), ("closed", "exec sleep 30 >&-"), ("said", "echo x; exec sleep 30")]
    {
        let note = Note::new(name);
        assert_eq!(run(&note.writing(then), SHORT), Err(Unheard::Late), "{name}");
        note.assert_gone();
    }
}

#[test]
fn a_pipe_held_open_by_another_does_not_hold_up() {
    let note = Note::new("held");
    assert_eq!(run(&note.writing("sleep 3 & echo x"), SHORT), Err(Unheard::Late));
    note.assert_gone();
}

#[test]
fn nothing_goes_on_when_it_is_to_stop() {
    let stop = AtomicBool::new(false);
    let note = Note::new("stopped");
    let start = Instant::now();
    thread::scope(|scope| {
        scope.spawn(|| {
            thread::sleep(SHORT);
            stop.store(true, Ordering::SeqCst);
        });
        let said = told(&mut shell(&note.writing("exec sleep 30")), LONG, || stop.load(Ordering::SeqCst));
        assert_eq!(said, Err(Unheard::Failed));
    });
    assert!(start.elapsed() < Duration::from_secs(5));
    note.assert_gone();
    let never = Note::new("never");
    assert_eq!(told(&mut shell(&never.writing("true")), LONG, || true), Err(Unheard::Failed));
    assert!(!never.0.exists(), "not even started");
}
