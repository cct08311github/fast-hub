//! A program that only tells something is heard for a limited time and length, and never left behind. The shell
//! stands in for it.
#![cfg(unix)]
use std::{
    fs,
    path::PathBuf,
    process::Command,
    sync::atomic::{AtomicBool, Ordering},
    thread,
    time::{Duration, Instant},
};

use fasthub::child::{told, MOST_OUTPUT};

const LONG: Duration = Duration::from_secs(10);
const SHORT: Duration = Duration::from_millis(300);

fn shell(script: &str) -> Command {
    let mut command = Command::new("/bin/sh");
    command.args(["-c", script]);
    command
}

fn run(script: &str, patience: Duration) -> Option<Vec<u8>> {
    let start = Instant::now();
    let said = told(&mut shell(script), patience, &AtomicBool::new(false));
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
        assert!(!PathBuf::from("/proc").join(id.trim()).exists(), "{id} is left behind");
    }
}

#[test]
fn what_it_says_is_heard() {
    assert_eq!(run("echo one line", LONG), Some(b"one line\n".to_vec()));
    assert_eq!(run("cat; echo nothing to read", LONG), Some(b"nothing to read\n".to_vec()));
    assert_eq!(run("echo no >&2", LONG), Some(Vec::new()));
}

#[test]
fn only_an_ending_that_went_well_counts() {
    assert_eq!(run("echo one line; exit 1", LONG), None);
    assert_eq!(run("echo one line; kill -9 $$", LONG), None);
    assert_eq!(told(&mut Command::new("/no/such/program"), LONG, &AtomicBool::new(false)), None);
}

#[test]
fn only_so_much_is_kept() {
    let zeros = |count: usize| format!("head -c {count} /dev/zero");
    assert_eq!(run(&zeros(MOST_OUTPUT), LONG).map(|said| said.len()), Some(MOST_OUTPUT));
    assert_eq!(run(&zeros(MOST_OUTPUT + 1), LONG), None);
    let note = Note::new("endless");
    assert_eq!(run(&note.writing("exec cat /dev/zero"), LONG), None);
    note.assert_gone();
}

#[test]
fn one_that_does_not_end_is_ended() {
    for (name, then) in
        [("silent", "exec sleep 30"), ("closed", "exec sleep 30 >&-"), ("said", "echo x; exec sleep 30")]
    {
        let note = Note::new(name);
        assert_eq!(run(&note.writing(then), SHORT), None, "{name}");
        note.assert_gone();
    }
}

#[test]
fn a_pipe_held_open_by_another_does_not_hold_up() {
    let note = Note::new("held");
    assert_eq!(run(&note.writing("sleep 3 & echo x"), SHORT), None);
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
        assert_eq!(told(&mut shell(&note.writing("exec sleep 30")), LONG, &stop), None);
    });
    assert!(start.elapsed() < Duration::from_secs(5));
    note.assert_gone();
    let never = Note::new("never");
    assert_eq!(told(&mut shell(&never.writing("true")), LONG, &stop), None);
    assert!(!never.0.exists(), "not even started");
}
