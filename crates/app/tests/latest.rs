//! That only the latest of the work on other threads counts.
use fasthub::latest::{newest, Rounds};

#[test]
fn a_round_that_ends_after_a_later_one_has_begun_is_dropped() {
    let rounds = Rounds::<&str>::default();
    let (slow, fast) = (rounds.begin(), rounds.begin());
    let mut told = Vec::new();
    rounds.finish(fast, "new", |value| told.push(*value));
    rounds.finish(slow, "old", |value| told.push(*value));
    assert_eq!((*rounds.read(), told), ("new", vec!["new"]));
    // Also when the later one has not ended yet.
    let (slow, _) = (rounds.begin(), rounds.begin());
    rounds.finish(slow, "old", |_| panic!("told of an old round"));
    assert_eq!(*rounds.read(), "new");
}

#[test]
fn only_the_newest_round_is_the_latest() {
    let rounds = Rounds::<()>::default();
    let first = rounds.begin();
    assert!(rounds.is_latest(first));
    // Also one that was told of already is old once the next has begun.
    rounds.finish(first, (), |()| {});
    let second = rounds.begin();
    assert!(!rounds.is_latest(first) && rounds.is_latest(second));
}

#[test]
fn of_the_wishes_that_piled_up_the_latest_counts_and_who_waits_is_kept() {
    assert_eq!(newest((1, None::<u8>), std::iter::empty()), (1, None));
    assert_eq!(newest((1, None), [(2, Some('a')), (3, None)].into_iter()), (3, Some('a')));
    assert_eq!(newest((1, Some('a')), [(2, None)].into_iter()), (2, Some('a')));
}
