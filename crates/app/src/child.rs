//! Running a program that only tells something. It is not trusted: it is heard for a limited time and length, and it
//! is never left behind.
#![forbid(unsafe_code)]
use std::{
    io::Read,
    process::{Child, ChildStdout, Command, Stdio},
    sync::{
        atomic::{AtomicBool, Ordering},
        mpsc::{self, TryRecvError},
    },
    thread,
    time::{Duration, Instant},
};

/// The most that is kept of what a program says, in bytes.
pub const MOST_OUTPUT: usize = 64 * 1024;
/// How often it is looked whether the program has ended.
const PAUSE: Duration = Duration::from_millis(10);

/// Ends the program, when it has not done so itself, and waits for it, however this is left.
struct Ended(Child);

impl Drop for Ended {
    fn drop(&mut self) {
        // Both do nothing to a program that was waited for already.
        _ = self.0.kill();
        _ = self.0.wait();
    }
}

/// What the program wrote, when it ended well in time and did not write more than is kept. `stop` ends it early.
pub fn told(command: &mut Command, patience: Duration, stop: &AtomicBool) -> Option<Vec<u8>> {
    if stop.load(Ordering::SeqCst) {
        return None;
    }
    let start = Instant::now();
    command.stdin(Stdio::null()).stdout(Stdio::piped()).stderr(Stdio::null());
    let mut child = Ended(command.spawn().ok()?);
    let pipe = child.0.stdout.take()?;
    // On a thread of its own, because a read cannot be given up: another process may hold the pipe open for ever.
    let (done, heard) = mpsc::channel();
    thread::Builder::new().spawn(move || _ = done.send(read(pipe))).ok()?;
    let mut said = None;
    loop {
        if said.is_none() {
            match heard.try_recv() {
                Ok(all) => said = Some(all?),
                Err(TryRecvError::Empty) => {}
                Err(TryRecvError::Disconnected) => return None,
            }
        }
        if let Some(status) = child.0.try_wait().ok()? {
            if !status.success() {
                return None;
            }
            if said.is_some() {
                return said;
            }
        }
        if stop.load(Ordering::SeqCst) || start.elapsed() >= patience {
            return None;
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
