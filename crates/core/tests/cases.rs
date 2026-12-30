//! Runs the samples in `testcases/`, which another language could use as they are.
use fast_protocol::Program;
use fasthub_core::{
    search::{Item, Line, Reply, Search, Source},
    secret::looks_secret,
    settings::TOOLS,
    takes_requests,
    text::shown,
    updates::{Update, Updates, MOST_TEXT},
};
use serde_json::Value;

fn cases(file: &str) -> Vec<Value> {
    let path = format!("{}/../../testcases/{file}.json", env!("CARGO_MANIFEST_DIR"));
    let all: Value = serde_json::from_slice(&std::fs::read(path).unwrap()).unwrap();
    all["cases"].as_array().unwrap().clone()
}

#[test]
fn secrets() {
    let wrong: Vec<_> = cases("secret")
        .into_iter()
        .filter(|case| looks_secret(case["text"].as_str().unwrap()) != case["secret"].as_bool().unwrap())
        .collect();
    assert!(wrong.is_empty(), "{wrong:#?}");
}

#[test]
fn launching_a_tool() {
    for case in cases("launch") {
        let tool = TOOLS.into_iter().find(|tool| tool.name() == case["tool"]).unwrap();
        let version = serde_json::from_value(case["version"].clone()).unwrap();
        assert_eq!(takes_requests(tool, version), case["request"].as_bool().unwrap(), "{case}");
    }
}

#[test]
fn reports_of_updates() {
    for case in cases("updates") {
        let update = |found: &Value| Update {
            // Only a name of the list can be a `&'static str` of a result.
            name: found[0].as_str().unwrap().to_owned().leak(),
            from: found[1].as_str().map(Into::into),
            to: found[2].as_str().unwrap().into(),
        };
        let expected = match case["state"].as_str() {
            Some("NoFolder") => Updates::NoFolder,
            Some("Unreadable") => Updates::Unreadable,
            Some("Failed") => Updates::Failed,
            Some(other) => panic!("{other}"),
            None => match (case["unclear"].as_u64(), case["unusable"].as_u64()) {
                (Some(count), _) => Updates::Unclear(count.try_into().unwrap()),
                (None, Some(count)) => Updates::Unusable(count.try_into().unwrap()),
                (None, None) => Updates::Known(case["updates"].as_array().unwrap().iter().map(update).collect()),
            },
        };
        assert_eq!(Updates::from_text(case["text"].as_str().unwrap()), expected, "{}", case["name"]);
    }
}

#[test]
fn a_report_of_updates_stays_small() {
    let report = r#"{"format":1,"updates":[]}"#;
    let filled = |length: usize| format!("{report}{}", " ".repeat(length - report.len()));
    assert_eq!(Updates::from_text(&filled(MOST_TEXT)), Updates::Known(Vec::new()));
    assert_eq!(Updates::from_text(&filled(MOST_TEXT + 1)), Updates::Failed);
    let deep = "[".repeat(30_000) + &"]".repeat(30_000);
    assert_eq!(Updates::from_text(&format!(r#"{{"format":1,"updates":[],"more":{deep}}}"#)), Updates::Failed);
}

#[test]
fn names() {
    for case in cases("shown") {
        let text = match case["text"].as_str() {
            Some(text) => text.to_owned(),
            None => {
                let part = |name: &str| case["repeat"][name].as_str().unwrap();
                let count = case["repeat"]["count"].as_u64().unwrap() as usize;
                [part("before"), &part("part").repeat(count), part("after")].concat()
            }
        };
        let result = shown(&text);
        assert!(result.chars().count() <= 120, "{case}");
        if let Some(expected) = case["shown"].as_str() {
            assert_eq!(result, expected, "{case}");
        }
        if case["is_whole"] == true {
            assert_eq!(result, text);
        }
        if case["is_trimmed"] == true {
            assert_eq!(result, text.trim());
        }
        assert!(result.starts_with(case["starts"].as_str().unwrap_or("")), "{case} {result}");
        assert!(result.ends_with(case["ends"].as_str().unwrap_or("")), "{case} {result}");
    }
}

fn name(source: Source) -> &'static str {
    match source {
        Source::Files => "files",
        Source::Hosts => "hosts",
    }
}

fn label(line: &Line) -> String {
    match line {
        Line::Command(_, name) => (*name).into(),
        Line::Item(_, item) => item.name.clone(),
        Line::FindIn(tool) => format!("find:{}", tool.name()),
    }
}

fn reply(step: &Value) -> Reply {
    match step["reply"].as_str() {
        Some("off") => Reply::Off,
        Some("not running") => Reply::NotRunning,
        Some(other) => panic!("{other}"),
        None => {
            let item = |name: &Value| Item {
                id: format!("id-{}", name.as_str().unwrap()),
                name: name.as_str().unwrap().into(),
                is_folder: false,
                folder: None,
                modified: None,
            };
            Reply::Items(step["items"].as_array().unwrap().iter().map(item).collect())
        }
    }
}

#[test]
fn searches() {
    for case in cases("search") {
        let is_finder =
            |tool: &Program| case["finders"].as_array().is_some_and(|all| all.contains(&tool.name().into()));
        let finders = [Program::FastFiles, Program::FastPdf].into_iter().filter(is_finder).collect();
        let mut search = Search::new(8, finders);
        if case["setup"] == true {
            search.set_has_setup(true);
        }
        let commands: Vec<Value> = search.lines().iter().map(|line| label(line).into()).collect();
        let mut sent = Vec::new();
        for step in case["steps"].as_array().unwrap() {
            let place = format!("{}: {step}", case["name"]);
            let now = step["at"].as_u64().unwrap();
            let source = |name: &str| if name == "files" { Source::Files } else { Source::Hosts };
            if let Some(text) = step["type"].as_str() {
                search.set_text(text, now);
            }
            if let Some(from) = step["answer"].as_str() {
                let to = step["to"].as_str().unwrap();
                let at = sent.iter().position(|(s, text, _)| *s == source(from) && text == to).expect(&place);
                let (source, _, number) = sent.remove(at);
                search.answer(source, number, reply(step));
            }
            if let Some(wanted) = step["choose"].as_str() {
                let line = search.lines().into_iter().find(|line| label(line) == wanted).expect(&place);
                search.choose(&line);
            }
            if step["close"] == true {
                search.close();
            }
            search.drop_late(now);
            if let Some(expected) = step["late"].as_array() {
                let late = [Source::Files, Source::Hosts].into_iter().filter(|s| search.is_late(*s, now)).map(name);
                assert_eq!(&late.map(Value::from).collect::<Vec<_>>(), expected, "{place}");
            }
            if let Some(expected) = step["asks"].as_array() {
                let asks = search.asks(now);
                let said: Vec<Value> = asks.iter().map(|a| format!("{} {}", name(a.source), a.text).into()).collect();
                assert_eq!(&said, expected, "{place}");
                sent.extend(asks.into_iter().map(|ask| (ask.source, ask.text, ask.number)));
            }
            let lines = search.lines();
            let expected = if step["lines"] == "all commands" { Some(&commands) } else { step["lines"].as_array() };
            if let Some(expected) = expected {
                assert_eq!(&lines.iter().map(|l| label(l).into()).collect::<Vec<Value>>(), expected, "{place}");
            }
            if let Some(expected) = step["ready"].as_bool() {
                assert_eq!(search.is_ready(), expected, "{place}");
            }
            if let Some(expected) = step.get("chosen") {
                assert_eq!(search.chosen().map(label).as_deref(), expected.as_str(), "{place}");
            }
            // Enter opens the marked line, so it must be one that is seen.
            assert_eq!(search.chosen().is_some(), !lines.is_empty(), "{place}");
            assert!(search.chosen().is_none_or(|chosen| lines.contains(chosen)), "{place}");
        }
    }
}
