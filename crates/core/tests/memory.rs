//! Whether texts are really gone from the memory. A file of its own, because it replaces how memory is given back.
use std::{
    alloc::{GlobalAlloc, Layout, System},
    sync::atomic::{AtomicU32, Ordering},
};

use fasthub_core::{
    capture::Shot,
    clipboard::{Content, History},
    image::Image,
    pins::Pins,
};

/// Part of every text here, in the two ways it is stored.
const MARK: &[u8] = b"Hidden7!";
/// And as it is in lower case, the way it is when something is looked for.
const MARK_LOWER: &[u8] = b"hidden7!";
const MARK_WIDE: &[u8] = b"H\0i\0d\0d\0e\0n\x007\0!\0";
static LEFT: AtomicU32 = AtomicU32::new(0);

struct Watching;

// SAFETY: everything is passed on. What is given back is looked at while it still belongs to us; growing always
// moves, so that the old place is looked at, too. Memory is filled first, because reading it otherwise is not allowed.
unsafe impl GlobalAlloc for Watching {
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        unsafe { System.alloc_zeroed(layout) }
    }
    unsafe fn dealloc(&self, memory: *mut u8, layout: Layout) {
        unsafe {
            let bytes = std::slice::from_raw_parts(memory, layout.size());
            let has = |mark: &[u8]| bytes.windows(mark.len()).any(|part| part == mark);
            if has(MARK) || has(MARK_LOWER) || has(MARK_WIDE) {
                LEFT.fetch_add(1, Ordering::SeqCst);
            }
            System.dealloc(memory, layout);
        }
    }
}

#[global_allocator]
static MEMORY: Watching = Watching;

#[test]
fn nothing_is_left_behind() {
    // Not in one piece here, and long enough that it would have to grow several times.
    let wide = |count: usize| -> Vec<u8> {
        let units = "Hidden7!".chars().cycle().take(8 * count).flat_map(|c| [c as u8, 0]);
        let mut memory = Vec::with_capacity(16 * count + 4);
        memory.extend(units);
        memory
    };
    let mut from = wide(400);
    let content = Content::from_text(&from);
    let mut history = History::default();
    let id = history.add(content, Some("a.exe".into()), 0).unwrap();
    let item = history.get(id).unwrap();
    drop(item.content.to_memory());
    let mut pins = Pins::default();
    assert_eq!(pins.add(item), Ok(()));
    assert_eq!(pins.texts().len(), 1);
    let bytes = pins.to_bytes();
    drop(Pins::from_bytes(&bytes));
    drop((bytes, pins));
    history.clear();

    // Looking for something makes copies in lower case. Some letters take more room then, and none may grow.
    let long = zeroize::Zeroizing::new("Hidden7! Ⱥ ".repeat(400));
    let mut words = String::with_capacity(long.len());
    words.push_str(&long);
    history.add(Content::Text(words.into()), None, 0).unwrap();
    history.add(Content::Files(vec![long.to_string()].into()), None, 0).unwrap();
    drop(long);
    assert_eq!(history.find("HIDDEN7! ⱥ").count(), 2);
    history.clear();

    let mut drop_list = vec![0; 20];
    (drop_list[0], drop_list[16]) = (20, 1);
    drop_list.reserve_exact(from.len() + 4);
    drop_list.extend_from_slice(&from);
    drop_list.extend_from_slice(&[0; 4]);
    let files = Content::from_drop(&drop_list).unwrap();
    assert!(matches!(&files, Content::Files(files) if files.len() == 1));
    drop(files.to_memory());
    drop(files);

    // Exercise the actual removal paths, not just a shutdown of the entire history.
    let secret = || Content::Text("密碼：Hidden7!示例".to_owned().into());
    let id = history.add(secret(), None, 0).unwrap();
    assert!(history.get(id).unwrap().is_secret());
    assert!(history.expire(30_000));
    assert!(history.get(id).is_none());
    let id = history.add(secret(), None, 30_001).unwrap();
    history.clear_secrets();
    assert!(history.get(id).is_none());
    let id = history.add(secret(), None, 30_002).unwrap();
    for n in 0..200 {
        history.add(Content::Text(format!("sample {n}").into()), None, 30_003).unwrap();
    }
    assert!(history.get(id).is_none());
    history.clear();

    // Dropping the source and the exported picture must wipe both copies of these BGR pixels.
    let picture = Image::from_screen(3, 1, b"Hid\0den\x007!x\0").unwrap();
    assert!(picture.pixels().starts_with(MARK));
    let shot = Shot::new(picture);
    let output = shot.result();
    assert!(output.pixels().starts_with(MARK));
    drop((shot, output));

    from.fill(0);
    drop_list.fill(0);
    drop((from, drop_list));
    assert_eq!(LEFT.load(Ordering::SeqCst), 0);
    // And the test does notice something that is left.
    drop(wide(1));
    assert_eq!(LEFT.load(Ordering::SeqCst), 1);
}
