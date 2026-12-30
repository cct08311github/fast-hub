//! Bound the time and output of a query. On failure we stop and reap the direct child as far as the OS permits.
//! Descendants that inherited its output pipe can keep the reader thread alive until they close it.
#![forbid(unsafe_code)]
use std::{
    io::Read,
    process::{Child, ChildStdout, Command, Stdio},
    sync::mpsc::{self, TryRecvError},
    thread,
    time::{Duration, Instant},
};

/// The most that is kept of what a program says, in bytes.
pub const MOST_OUTPUT: usize = 64 * 1024;
/// How often it is looked whether the program has ended.
const PAUSE: Duration = Duration::from_millis(10);
/// How long a program that was told to end is waited for.
const ENDING: Duration = Duration::from_secs(1);

/// Ends the program, when it has not done so itself, and waits a while for it, however this is left.
struct Ended(Child);

impl Drop for Ended {
    fn drop(&mut self) {
        // Both do nothing to a program that was waited for already.
        _ = self.0.kill();
        // Not for ever: one that is stuck at a failing disk or network cannot be killed, and must not hold up FastHub.
        let start = Instant::now();
        while matches!(self.0.try_wait(), Ok(None)) && start.elapsed() < ENDING {
            thread::sleep(PAUSE);
        }
    }
}

/// Why nothing was heard.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Unheard {
    /// The time it has is over.
    Late,
    Failed,
}

/// What the program wrote, when it ended well in time and did not write more than is kept. It is ended early as soon
/// as `stop` says so.
pub fn told(command: &mut Command, patience: Duration, stop: impl Fn() -> bool) -> Result<Vec<u8>, Unheard> {
    if stop() {
        return Err(Unheard::Failed);
    }
    let start = Instant::now();
    command.stdin(Stdio::null()).stdout(Stdio::piped()).stderr(Stdio::null());
    let mut child = Ended(command.spawn().map_err(|_| Unheard::Failed)?);
    let pipe = child.0.stdout.take().ok_or(Unheard::Failed)?;
    // On a thread of its own, because a read cannot be given up: another process may hold the pipe open for ever.
    let (done, heard) = mpsc::channel();
    thread::Builder::new().spawn(move || _ = done.send(read(pipe))).map_err(|_| Unheard::Failed)?;
    let mut said = None;
    loop {
        if said.is_none() {
            match heard.try_recv() {
                Ok(all) => said = Some(all.ok_or(Unheard::Failed)?),
                Err(TryRecvError::Empty) => {}
                Err(TryRecvError::Disconnected) => return Err(Unheard::Failed),
            }
        }
        if let Some(status) = child.0.try_wait().map_err(|_| Unheard::Failed)? {
            if !status.success() {
                return Err(Unheard::Failed);
            }
            if let Some(said) = said.take() {
                return Ok(said);
            }
        }
        if stop() {
            return Err(Unheard::Failed);
        }
        if start.elapsed() >= patience {
            return Err(Unheard::Late);
        }
        thread::sleep(PAUSE);
    }
}

/// None when it cannot be read or is more than is kept.
fn read(mut pipe: ChildStdout) -> Option<Vec<u8>> {
    let mut all = Vec::new();
    pipe.by_ref().take(MOST_OUTPUT as u64).read_to_end(&mut all).ok()?;
    (pipe.read(&mut [0]).ok()? == 0).then_some(all)
}
