//! Pretends to be another tool, for trying FastHub without it: copied to `FastFiles.exe` or `FastRemote.exe` it
//! answers searches, and under any name it takes everything else and writes down what it was. Never part of a release.
#[cfg(windows)]
fn main() {
    use std::{io::Write, sync::Arc};

    use fast_protocol::{Action, Answer, Code, Program, Receiver, Server};
    use fasthub_core::settings::TOOLS;
    use serde_json::json;

    struct Pretend(Program);

    impl Receiver for Pretend {
        fn offers(&self, _: &str) -> bool {
            true
        }

        fn take(&self, action: Action) -> Answer {
            let mut out = std::io::stdout();
            // Pictures are long.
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
    let is_own = |tool: &Program| own.file_stem().is_some_and(|name| name == tool.name());
    let tool = TOOLS.into_iter().find(is_own).expect("copy this to the name of a tool first");
    let _server = Server::start(tool, Arc::new(Pretend(tool))).expect("the tool runs already");
    loop {
        std::thread::park();
    }
}

#[cfg(not(windows))]
fn main() {}
