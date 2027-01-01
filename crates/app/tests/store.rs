//! The settings file and replacing a file of the user, on real files.
use std::{
    fs, io,
    path::{Path, PathBuf},
};

use fasthub::{
    hub::{Act, Entry, Hub, Mode, Press, Setting},
    store::{mark_settings, read_settings, replace_file, save_first_settings, Loaded},
};
use fasthub_core::{settings::Settings, when::Time};

/// An empty folder for one test.
fn folder(name: &str) -> PathBuf {
    let folder = Path::new(env!("CARGO_TARGET_TMPDIR")).join(format!("{name}-{}", std::process::id()));
    _ = fs::remove_dir_all(&folder);
    fs::create_dir_all(&folder).unwrap();
    folder
}

fn set_aside(path: &Path) -> io::Result<()> {
    fs::rename(path, path.with_extension("damaged-1"))
}

fn write(path: &Path, bytes: &[u8]) -> io::Result<()> {
    fs::write(path, bytes)
}

fn read(folder: &Path) -> Loaded {
    read_settings(folder, set_aside, write)
}

/// Whether a start with what was read records.
fn records(loaded: &Loaded) -> bool {
    if loaded.are_lost {
        assert!(!loaded.settings.records && !loaded.settings.start_menu);
    }
    loaded.settings.records
}

#[test]
fn the_first_use_records() {
    let folder = folder("first");
    for folder in [folder.clone(), folder.join("not-there")] {
        let loaded = read(&folder);
        assert!(records(&loaded) && loaded.may_be_saved && loaded.problems.is_empty());
    }
}

#[test]
fn first_pin_remembers_the_default_but_losing_the_settings_stops_recording() {
    let folder = folder("first-pin");
    let first = read(&folder);
    assert!(first.first_use && records(&first));
    let file = folder.join("settings.json");
    assert!(!file.try_exists().unwrap());
    save_first_settings(&folder, &first.settings).unwrap();
    fs::write(folder.join("pins.dat"), b"kept").unwrap();
    let restart = read(&folder);
    assert!(!restart.first_use && !restart.are_lost && records(&restart));
    fs::remove_file(file).unwrap();
    let lost = read(&folder);
    assert!(!lost.first_use && lost.are_lost && !records(&lost));
    assert_eq!(fs::read(folder.join("pins.dat")).unwrap(), b"kept");
}

#[test]
fn writing_the_initial_settings_never_replaces_a_file_created_since_startup() {
    let folder = folder("appeared");
    let first = read(&folder);
    let file = folder.join("settings.json");
    let saved = Settings { records: false, ..Settings::default() }.to_text();
    fs::write(&file, &saved).unwrap();
    assert_eq!(save_first_settings(&folder, &first.settings).unwrap_err().kind(), io::ErrorKind::AlreadyExists);
    assert_eq!(fs::read_to_string(file).unwrap(), saved);
    assert!(!records(&read(&folder)));
}

#[test]
fn missing_settings_with_evidence_of_a_previous_use_do_not_record() {
    let folder = folder("gone");
    fs::write(folder.join("profile.lock"), []).unwrap();
    assert!(records(&read(&folder)), "the current process holds the lock even on first use");
    for name in [
        "pins.dat",
        "pins.new",
        "pins.damaged-2",
        "SETTINGS.NEW",
        "settings.damaged-1",
        "settings.new-1",
        "PINS.NEW-27",
    ] {
        let path = folder.join(name);
        fs::write(&path, b"kept").unwrap();
        let loaded = read(&folder);
        assert!(loaded.are_lost && loaded.may_be_saved && !records(&loaded), "{name}");
        assert_eq!(fs::read(&path).unwrap(), b"kept");
        fs::remove_file(path).unwrap();
    }
    mark_settings(&folder).unwrap();
    mark_settings(&folder).unwrap();
    let loaded = read(&folder);
    assert!(loaded.are_lost && !records(&loaded));
    fs::write(folder.join("settings.json"), Settings::default().to_text()).unwrap();
    assert!(records(&read(&folder)));
}

#[test]
#[cfg(windows)]
fn just_one_session_can_write_the_same_profile() {
    use fasthub::store::lock_profile;
    let folder = folder("lock");
    let first = lock_profile(&folder).unwrap();
    assert!(lock_profile(&folder).is_err());
    drop(first);
    assert!(lock_profile(&folder).is_ok());
}

#[test]
fn a_damaged_file_stops_recording_until_the_user_says_so() {
    let folder = folder("damaged");
    let file = folder.join("settings.json");
    fs::write(&file, "{ broken").unwrap();
    let loaded = read(&folder);
    assert!(loaded.are_lost && loaded.may_be_saved && loaded.problems.len() == 1);
    assert_eq!(fs::read(folder.join("settings.damaged-1")).unwrap(), b"{ broken");
    // The next start reads what was written in its place.
    assert!(!records(&read(&folder)));
    assert!(!read(&folder).settings.start_menu, "nor is an entry made in the start menu");

    let today = Time { year: 2026, month: 3, day: 5, hour: 9, minute: 30 };
    assert!(!records(&loaded));
    let mut hub = Hub::new(loaded.settings, None, today, |time| time);
    hub.open(Mode::Settings, 0, today);
    let at = hub.rows.entries().position(|entry| *entry == Entry::Setting(Setting::Records)).unwrap();
    hub.list.select(at, &hub.rows);
    assert_eq!(hub.press(Press::Enter, 0), [Act::Save]);
    fs::write(&file, hub.settings().to_text()).unwrap();
    assert!(records(&read(&folder)), "the renamed copy does not count when there are settings");
}

#[test]
fn nothing_is_recorded_when_the_new_settings_cannot_be_written() {
    let folder = folder("unwritten");
    fs::write(folder.join("settings.json"), "{ broken").unwrap();
    let loaded = read_settings(&folder, set_aside, |_, _| Err(io::ErrorKind::PermissionDenied.into()));
    assert!(!records(&loaded) && loaded.problems.len() == 2);
    // The next start finds only the copy.
    let loaded = read(&folder);
    assert!(loaded.are_lost && loaded.may_be_saved);
    assert!(!folder.join("settings.json").exists());
}

#[test]
fn a_file_that_cannot_be_renamed_is_not_written_over() {
    let folder = folder("kept");
    fs::write(folder.join("settings.json"), "{ broken").unwrap();
    let deny = |_: &Path| Err(io::ErrorKind::PermissionDenied.into());
    let loaded = read_settings(&folder, deny, |_, _| panic!("written"));
    assert!(loaded.are_lost && !loaded.may_be_saved);
    assert!(!records(&loaded));
}

#[test]
fn a_file_over_the_limit_is_damaged() {
    let folder = folder("large");
    let mut text = Settings::default().to_text();
    text += &" ".repeat((1 << 20) - text.len());
    fs::write(folder.join("settings.json"), &text).unwrap();
    assert!(records(&read(&folder)), "just as large as it may be");
    text.push(' ');
    fs::write(folder.join("settings.json"), &text).unwrap();
    assert!(read(&folder).are_lost);
    assert_eq!(fs::metadata(folder.join("settings.damaged-1")).unwrap().len(), (1 << 20) + 1);
}

#[test]
fn a_file_that_cannot_be_read_just_now_is_left_alone() {
    let folder = folder("unreadable");
    // Reading a folder is an error of the system, like a file that another program holds.
    fs::create_dir(folder.join("settings.json")).unwrap();
    let loaded = read_settings(&folder, |_| panic!("renamed"), |_, _| panic!("written"));
    assert!(loaded.are_lost && !loaded.may_be_saved);
    assert!(!records(&loaded));
}

fn names(folder: &Path) -> Vec<String> {
    let entries = fs::read_dir(folder).unwrap();
    let mut names: Vec<_> = entries.map(|entry| entry.unwrap().file_name().into_string().unwrap()).collect();
    names.sort();
    names
}

#[test]
fn a_file_is_replaced_whole_and_no_other_is_touched() {
    let folder = folder("replace");
    // Names that a temporary file could take.
    let taken = format!("fasthub-{}-0.tmp", std::process::id());
    fs::write(folder.join(&taken), "not ours").unwrap();
    fs::write(folder.join("picture.new"), "not ours either").unwrap();
    let picture = folder.join("picture.png");
    fs::write(&picture, "old").unwrap();
    replace_file(&picture, b"new").unwrap();
    assert_eq!(fs::read(&picture).unwrap(), b"new");
    assert_eq!(fs::read(folder.join(&taken)).unwrap(), b"not ours");
    assert_eq!(fs::read(folder.join("picture.new")).unwrap(), b"not ours either");
    assert_eq!(names(&folder), [taken.as_str(), "picture.new", "picture.png"]);
}

#[test]
fn a_file_that_cannot_be_replaced_stays_and_nothing_is_left_behind() {
    let folder = folder("stays");
    // A folder with something in it cannot be replaced by a file.
    let target = folder.join("picture.png");
    fs::create_dir(&target).unwrap();
    fs::write(target.join("inside"), "kept").unwrap();
    assert!(replace_file(&target, b"new").is_err());
    assert_eq!(fs::read(target.join("inside")).unwrap(), b"kept");
    assert_eq!(names(&folder), ["picture.png"]);
}
