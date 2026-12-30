//! Pretends to be another tool, for trying FastHub without it: copied to `FastFiles.exe` or `FastRemote.exe` it
//! answers searches. As `FastVault.exe` it only reports whether it was opened without arguments. As `FastSetup.exe`
//! it answers `updates`, and writes down that it was opened. Never part of a release.
#[cfg(windows)]
fn main() {
    use std::{io::Write, sync::Arc};

    use fast_protocol::{Action, Answer, Code, Program, Receiver, Request, Server};
    use fasthub_core::settings::TOOLS;
    use serde_json::json;

    struct Pretend(Program, std::sync::atomic::AtomicBool);

    // Each three-byte BGR pixel maps to exactly four base64 characters. Do not log any picture data.
    fn covered(image: &fast_protocol::Image) -> bool {
        if (image.width, image.height) != (201, 101) || image.pixels.len() != 201 * 101 * 4 {
            return false;
        }
        let black = |x, y| {
            let offset: usize = (y * 201usize + x) * 4;
            &image.pixels.as_bytes()[offset..offset + 4] == b"AAAA"
        };
        (20..=40).all(|y| (20..=80).all(|x| black(x, y))) && !black(10, 10)
    }

    impl Receiver for Pretend {
        fn offers(&self, _: &str) -> bool {
            true
        }

        fn take(&self, request: Request, _caller: u32) -> Answer {
            let action = request.action;
            let mut out = std::io::stdout();
            if let Action::Capture(capture) = &action {
                let checked = capture.image.as_ref().is_some_and(covered);
                let first = !self.1.swap(true, std::sync::atomic::Ordering::SeqCst);
                _ = writeln!(out, "Capture covered={checked} first={first}").and_then(|()| out.flush());
                return if first { Code::BUSY } else { Code::TAKEN }.into();
            }
            let words: String = format!("{action:?}").chars().take(300).collect();
            _ = writeln!(out, "{words}").and_then(|()| out.flush());
            let Action::Search(search) = action else { return Code::TAKEN.into() };
            let found = |name: String, id: &str, kind: &str, folder: &str| json!({ "id": id, "kind": kind, "name": name, "folder": folder, "modified": "2026-01-15T02:30:00Z" });
            let text = search.text;
            let items = match self.0 {
                Program::FastRemote => vec![json!({ "id": "h1", "kind": "host", "name": format!("{text}-server-01") })],
                _ => vec![
                    found(format!("{text} plan.xlsx"), "f1", "file", r"S:\Projects\2026"),
                    found(format!("Old {text}"), "f2", "folder", r"S:\Archive"),
                ],
            };
            let mut result = serde_json::Map::new();
            result.insert("items".into(), items.into());
            Answer::with(result)
        }
    }

    let own = std::env::current_exe().expect("a program has a file");
    if own.file_stem().is_some_and(|name| name == "FastVault" || name == "FastOcr") {
        let note = if std::env::args_os().nth(1).is_none() { "opened.txt" } else { "asked.txt" };
        std::fs::write(own.with_file_name(note), []).expect("the folder can be written");
        return;
    }
    if own.file_stem().is_some_and(|name| name == "FastSetup") {
        let asked = std::env::args().nth(1);
        let note = own.with_file_name(if asked.is_some() { "asked.txt" } else { "opened.txt" });
        std::fs::write(note, asked.as_deref().unwrap_or_default()).expect("the folder can be written");
        if asked.as_deref() == Some("updates") {
            println!(r#"{{"format":1,"updates":[{{"product":"FastPdf","from":"1.8.0","to":"1.9.0"}}]}}"#);
        }
        return;
    }
    let is_own = |tool: &Program| own.file_stem().is_some_and(|name| name == tool.name());
    let tool = TOOLS.into_iter().find(is_own).expect("copy this to the name of a tool first");
    let _server = Server::start(tool, Arc::new(Pretend(tool, false.into()))).expect("the tool runs already");
    std::fs::write(own.with_file_name("ready"), []).expect("announce the test listener");
    loop {
        std::thread::park();
    }
}

#[cfg(not(windows))]
fn main() {}
