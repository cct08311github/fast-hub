//! Rehearse the portable instructions on the test's own profile. No system-wide settings are changed.
use std::{collections::BTreeMap, os::windows::fs::MetadataExt};

use fasthub::store;
use fasthub_core::{clipboard::History, settings::Settings};
use fasthub_win::{clipboard::sequence, pins::PinFile, system::write_whole};
use windows::Win32::{
    Storage::FileSystem::FILE_ATTRIBUTE_REPARSE_POINT,
    UI::WindowsAndMessaging::{WM_ENDSESSION, WM_QUERYENDSESSION},
};

use super::*;

type Contents = BTreeMap<PathBuf, Vec<u8>>;

fn contents(root: &Path) -> Contents {
    fn read(root: &Path, path: &Path, files: &mut Contents) {
        let metadata = path.symlink_metadata().unwrap();
        assert_eq!(metadata.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT.0, 0);
        if metadata.is_dir() {
            for entry in fs::read_dir(path).unwrap() {
                read(root, &entry.unwrap().path(), files);
            }
        } else {
            assert!(metadata.is_file());
            let name = path.strip_prefix(root).unwrap().to_owned();
            assert!(files.insert(name, fs::read(path).unwrap()).is_none());
        }
    }
    let mut files = Contents::new();
    read(root, root, &mut files);
    files
}

fn copy_to_new(from: &Path, to: &Path) -> Contents {
    let original = contents(from);
    fs::create_dir(to).unwrap();
    for name in original.keys() {
        let path = to.join(name);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::copy(from.join(name), path).unwrap();
    }
    assert!(contents(to) == original);
    original
}

fn settings(home: &Path) -> Settings {
    let loaded = store::read_settings(home, |_| panic!("valid settings expected"), |_, _| panic!("read only"));
    assert!(loaded.problems.is_empty() && !loaded.first_use && !loaded.are_lost && loaded.may_be_saved);
    loaded.settings
}

fn pins(home: &Path) -> Vec<String> {
    let (_, pins) = PinFile::open(&home.join("pins.dat")).unwrap();
    pins.texts().iter().map(|text| text.to_string()).collect()
}

/// Launch with the normal logon argument. Send only the test window a logoff query, cancellation, then completion.
fn start_and_end(folder: &Folder, home: &Path, expected_pin: &str) {
    let child = Command::new(folder.file("FastHub")).arg("--background").spawn().unwrap();
    let mut hub = Running(child);
    let running = || fs::metadata(home.join("Logs").join("running")).unwrap().len() != 0;
    soon("hidden window at logon", || window(HUB).is_some_and(|w| belongs_to(w, &hub)));
    let owner = window(HUB).unwrap();
    let logoff = |message, ending: bool| {
        assert!(belongs_to(owner, &hub));
        // SAFETY: numeric flags for our own test window. No broadcast and no change to the desktop session.
        unsafe { SendMessageW(owner, message, Some(WPARAM(usize::from(ending))), Some(LPARAM(0x8000_0000))) }
    };
    assert_ne!(logoff(WM_QUERYENDSESSION, false).0, 0);
    logoff(WM_ENDSESSION, false);
    assert!(running(), "a cancelled logoff must keep the running mark");
    assert!(is_gone(HUB));
    press(&OPEN);
    soon("hotkey after a cancelled logoff", || is_in_front(HUB) && belongs_to(owner, &hub));
    press(&[VK_F1]);
    let before = sequence();
    press(&[VK_CONTROL, VK_RETURN]);
    let expected = Content::Text(expected_pin.to_owned().into()).to_memory();
    soon("recovered pin from the running program", || {
        is_gone(HUB) && sequence() != before && copied_as(13, |data| Some(data.starts_with(&expected))) == Some(true)
    });
    assert_ne!(logoff(WM_QUERYENDSESSION, false).0, 0);
    assert!(running());
    logoff(WM_ENDSESSION, true);
    assert!(!running(), "FastHub must mark a clean end before the message returns");
    assert!(belongs_to(owner, &hub) && hub.0.try_wait().unwrap().is_none());
    // Windows would terminate this process after the message returns. End only our child instead.
    drop(hub);
}

pub(super) fn update_and_restore(folder: &Folder, home: &Path) {
    let saved = home.with_file_name(format!("try-hub-profile-{}", std::process::id()));
    fs::create_dir(&saved).unwrap();
    let saved = Folder(saved);
    let previous = saved.0.join("original");
    let later = saved.0.join("updated");
    let old = settings(home);
    assert_eq!(pins(home), ["z older"]);
    let original = copy_to_new(home, &previous);

    // Keep the complete old distribution. Interrupt staging before the executable reaches the new folder.
    let active = folder.0.join("FastHub");
    let former = folder.0.join("old");
    let package = contents(&active);
    assert_eq!(package.len(), 4);
    fs::rename(&active, &former).unwrap();
    fs::create_dir(&active).unwrap();
    fs::copy(former.join("LICENSE.txt"), active.join("LICENSE.txt")).unwrap();
    let error = Command::new(folder.file("FastHub")).spawn().unwrap_err();
    assert_eq!(error.kind(), std::io::ErrorKind::NotFound);
    assert!(contents(home) == original && contents(&former) == package);
    fs::rename(&active, folder.0.join("interrupted")).unwrap();
    fs::rename(&former, &active).unwrap();
    start_and_end(folder, home, "z older");
    assert_eq!(settings(home), old);
    assert_eq!(pins(home), ["z older"]);

    // Use the same verified distribution for both sides. Simulate new user data with the real file writers.
    fs::rename(&active, &former).unwrap();
    assert!(copy_to_new(&former, &active) == package);
    let mut changed = old.clone();
    assert!(changed.add_program("test-program.exe"));
    write_whole(&home.join("settings.json"), changed.to_text().as_bytes()).unwrap();
    let (file, mut list) = PinFile::open(&home.join("pins.dat")).unwrap();
    let mut history = History::default();
    let id = history.add(Content::Text("second profile".to_owned().into()), None, 0).unwrap();
    list.add(history.get(id).unwrap()).unwrap();
    file.save(&list).unwrap();
    let newer = pins(home);
    assert_eq!(newer.len(), 2);
    assert!(newer.iter().any(|text| text == "second profile") && newer.iter().any(|text| text == "z older"));
    start_and_end(folder, home, &newer[0]);
    assert_eq!(settings(home), changed);
    let updated = contents(home);

    fs::rename(&active, folder.0.join("candidate")).unwrap();
    fs::rename(&former, &active).unwrap();
    fs::rename(home, &later).unwrap();
    assert!(copy_to_new(&previous, home) == original);
    assert!(contents(&active) == package);
    start_and_end(folder, home, "z older");
    assert_eq!(settings(home), old);
    assert_eq!(pins(home), ["z older"]);
    assert!(contents(&previous) == original && contents(&later) == updated);
    assert_eq!(settings(&later), changed);
    assert_eq!(pins(&later), newer);
    println!("portable interruption, two profiles, logon argument, logoff messages and rollback passed");
}
