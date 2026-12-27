//! For work done on other threads, where only the latest of it counts.
#![forbid(unsafe_code)]
use std::sync::{
    atomic::{AtomicU64, Ordering},
    Mutex, MutexGuard, PoisonError,
};

/// A value that rounds of work replace. One that ends after a later one has begun is dropped.
#[derive(Default)]
pub struct Rounds<T> {
    latest: AtomicU64,
    value: Mutex<T>,
}

impl<T> Rounds<T> {
    pub fn begin(&self) -> u64 {
        self.latest.fetch_add(1, Ordering::SeqCst) + 1
    }

    /// Whether no later round has begun.
    pub fn is_latest(&self, round: u64) -> bool {
        round == self.latest.load(Ordering::SeqCst)
    }

    /// `tell` runs before anything else can be written, so what is told comes in the order of what was written.
    pub fn finish(&self, round: u64, value: T, tell: impl FnOnce(&T)) {
        let mut held = self.read();
        if self.is_latest(round) {
            *held = value;
            tell(&held);
        }
    }

    pub fn read(&self) -> MutexGuard<'_, T> {
        // The value is only ever replaced as a whole.
        self.value.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

/// The latest of the wishes that have piled up, and whoever of them waits.
pub fn newest<W, D>(first: (W, Option<D>), rest: impl Iterator<Item = (W, Option<D>)>) -> (W, Option<D>) {
    rest.fold(first, |(_, waiting), (wish, done)| (wish, done.or(waiting)))
}
