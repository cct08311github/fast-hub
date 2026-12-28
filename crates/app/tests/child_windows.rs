//! The same as `child.rs` on Windows, where copies of `cmd.exe` stand in: only built-in commands, so that there is
//! one process and it can be seen that it is gone.
#![cfg(windows)]
use std::{
    fs,
    os::windows::process::CommandExt,
    path::PathBuf,
    process::Command,
    sync::atomic::{AtomicBool, Ordering},
    thread,
    time::{Duration, Instant},
};

use fasthub::child::{told, Unheard};
use fasthub_core::updates::{Update, Updates};

const LONG: Duration = Duration::from_secs(10);
const SHORT: Duration = Duration::from_millis(300);
/// Never ends.
const SILENT: &str = "for /L %i in (1,0,2) do @rem";

/// A `cmd.exe` under a name of its own.
struct Shell(PathBuf);

impl Shell {
    fn new(name: &str) -> Self {
        let path = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join(format!("child-{name}.exe"));
        let system = std::env::var_os("SystemRoot").unwrap();
        fs::copy(PathBuf::from(system).join(r"System32\cmd.exe"), &path).unwrap();
        Self(path)
    }

    fn command(&self, script: &str) -> Command {
        let mut command = Command::new(&self.0);
        command.args(["/d", "/c"]).raw_arg(script);
        command
    }

    fn run(&self, script: &str, patience: Duration) -> Result<Vec<u8>, Unheard> {
        let start = Instant::now();
        let said = told(&mut self.command(script), patience, || false);
        assert!(start.elapsed() < Duration::from_secs(5), "it took too long: {script}");
        said
    }

    /// Windows does not delete the file of a program that runs.
    #[track_caller]
    fn assert_gone(&self) {
        let until = Instant::now() + Duration::from_secs(2);
        while let Err(error) = fs::remove_file(&self.0) {
            assert!(Instant::now() < until, "left behind: {error}");
            thread::sleep(Duration::from_millis(50));
        }
    }
}

#[test]
fn what_it_says_is_heard_when_it_ends_well() {
    let shell = Shell::new("said");
    assert_eq!(shell.run("echo one line", LONG), Ok(b"one line\r\n".to_vec()));
    assert_eq!(shell.run("echo one line& exit 1", LONG), Err(Unheard::Failed));
    shell.assert_gone();
}

#[test]
fn one_that_does_not_end_is_ended() {
    let shell = Shell::new("late");
    assert_eq!(shell.run(SILENT, SHORT), Err(Unheard::Late));
    shell.assert_gone();
}

#[test]
fn only_so_much_is_kept() {
    let shell = Shell::new("endless");
    assert_eq!(shell.run("for /L %i in (1,0,2) do @echo x", LONG), Err(Unheard::Failed));
    shell.assert_gone();
}

#[test]
fn nothing_goes_on_when_it_is_to_stop() {
    let shell = Shell::new("stopped");
    let stop = AtomicBool::new(false);
    let start = Instant::now();
    thread::scope(|scope| {
        scope.spawn(|| {
            thread::sleep(SHORT);
            stop.store(true, Ordering::SeqCst);
        });
        let said = told(&mut shell.command(SILENT), LONG, || stop.load(Ordering::SeqCst));
        assert_eq!(said, Err(Unheard::Failed));
    });
    assert!(start.elapsed() < Duration::from_secs(5));
    shell.assert_gone();
}

/// The pretended tool of `examples/pretend.rs`, which `cargo test` builds, as FastSetup.
#[test]
fn the_updates_of_a_pretended_fast_setup_are_taken() {
    let own = std::env::current_exe().unwrap();
    let pretend = own.parent().unwrap().parent().unwrap().join(r"examples\pretend.exe");
    let folder = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join("pretend-setup");
    fs::create_dir_all(&folder).unwrap();
    let setup = folder.join("FastSetup.exe");
    fs::copy(&pretend, &setup).unwrap_or_else(|error| panic!("{}: {error}", pretend.display()));
    let said = told(Command::new(&setup).arg("updates"), LONG, || false).unwrap();
    let update = Update { name: "FastPdf", from: Some("1.8.0".into()), to: "1.9.0".into() };
    assert_eq!(Updates::from_text(&String::from_utf8(said).unwrap()), Updates::Known(vec![update]));
}
