//! Exercise the native window's private handlers on an isolated test desktop. No desktop settings are changed.
use std::time::Instant;

use fast_protocol::ShowResults;
use fasthub_core::settings::Settings;
use windows::Win32::System::RemoteDesktop::WTSUnRegisterSessionNotification;

use super::*;
use crate::hub::Preview;

struct Notes(Sender<Action>);

impl Listener for Notes {
    fn offers(&self, action: &str) -> bool {
        matches!(action, "show_results" | "hide_results")
    }

    fn take(&self, request: Request, caller: u32) -> Answer {
        if caller != std::process::id() || self.0.send(request.action).is_err() {
            return Code::ACTION.into();
        }
        Code::TAKEN.into()
    }
}

/// A hidden window with neither a profile nor a system clipboard watcher. Only the fixture's own listener is used.
fn fixture(window: HWND, edit: HWND) -> App {
    let (box_, letters) = mpsc::channel();
    let mail = Mail { box_, window: window.0 as isize };
    let renderer = Renderer::new().unwrap();
    let mut settings = Settings::default();
    let file = std::env::current_exe().unwrap();
    settings.tools.insert(Program::FastNotes.name(), file.to_str().unwrap().to_owned());
    let tools = Tools::new(mail.clone());
    tools.look(&settings);
    let found = letters.recv_timeout(Duration::from_secs(10)).unwrap();
    assert!(
        matches!(found, Letter::News(News::Found { files, .. }) if files.get(Program::FastNotes.name()) == Some(&file))
    );
    let mut hub = Hub::new(settings, Some(Pins::default()), local_time(utc_now()), local_time);
    hub.set_installed(vec![Program::FastNotes], 0);
    App {
        window,
        edit,
        style: renderer.edit_style(&LIGHT, 1.0, Font::Title),
        renderer,
        // SAFETY: the factory belongs to this thread and requires no input pointers.
        d2d: unsafe { D2D1CreateFactory(D2D1_FACTORY_TYPE_SINGLE_THREADED, None) }.unwrap(),
        target: None,
        losses: Losses::default(),
        slide: None,
        theme: LIGHT,
        scale: 1.0,
        hub,
        view: View::new((0.0, 0.0)),
        tray: Tray::new(window),
        tools,
        mail,
        letters,
        work: RECT::default(),
        place: RECT::default(),
        before: Target::default(),
        folder: PathBuf::new(),
        may_save_settings: false,
        first_use: false,
        pin_file: None,
        watcher: None,
        watch_round: 0,
        never: Arc::default(),
        taken: Vec::new(),
        later: Vec::new(),
        is_asking: false,
        session: SessionWatch::default(),
    }
}

fn simulated_work_areas(app: &mut App, actions: &Receiver<Action>) {
    let receive = || actions.recv_timeout(Duration::from_secs(10)).unwrap();
    app.hub.open(Mode::Search, 0, local_time(utc_now()));
    app.restyle();
    // Each request goes through the real layout, timer decision, worker and pipe. Only the work area is supplied.
    for (at, width, text) in [(100, 1600, "first"), (300, 1040, "第二筆"), (500, 1024, "narrow")] {
        app.work = RECT { right: app.pixels(width as f32), bottom: app.pixels(900.0), ..Default::default() };
        app.restyle();
        app.hub.typed("earlier", at);
        app.hub.typed(text, at + 1);
        app.arrange();
        let due = app.hub.tick(at + 100);
        assert!(due.contains(&Act::ShowNotes));
        app.perform(due);
        if width == 1024 {
            assert_eq!(receive(), Action::HideResults {});
        } else {
            let x = app.place.right + app.pixels(8.0);
            let panel = ShowResults {
                text: text.into(),
                x: x.into(),
                y: app.place.top.into(),
                width: (app.work.right - x).min(app.pixels(320.0)) as u64,
                height: app.pixels(480.0) as u64,
            };
            assert!(panel.width >= app.pixels(180.0) as u64);
            assert_eq!(receive(), Action::ShowResults(panel));
        }
    }
}

/// Start at the retry decision after a simulated first failure. The timer, dispatcher and WTS registration are real.
fn register_on_retry(window: HWND) {
    assert_eq!(with(|app| app.session.tried(false)), Some(Registration::Again));
    let deadline = Instant::now() + Duration::from_secs(10);
    // SAFETY: this thread created the hidden test window. Only its timer messages are dispatched.
    unsafe {
        assert_ne!(SetTimer(Some(window), SESSION_TIMER, SESSION_AGAIN, None), 0);
        let mut msg = MSG::default();
        loop {
            assert!(Instant::now() < deadline, "the registration timer did not fire");
            if PeekMessageW(&mut msg, Some(window), WM_TIMER, WM_TIMER, PM_REMOVE).as_bool() {
                assert_eq!(msg.wParam.0, SESSION_TIMER);
                DispatchMessageW(&msg);
                break;
            }
            std::thread::sleep(Duration::from_millis(20));
        }
        WTSUnRegisterSessionNotification(window).expect("the retry must have registered the window");
        assert!(KillTimer(Some(window), SESSION_TIMER).is_err(), "the retry timer was left running");
    }
}

fn simulated_departure(window: HWND, event: u32) {
    let today = local_time(utc_now());
    let state = clipboard::sequence();
    let marked = Content::Text("PublicExample1!".to_owned().into());
    with(|app| {
        // A desktop that has never seen a copy can return zero. Do not carry the first event's
        // thirty-second precaution over to the next independent case.
        app.hub = Hub::new(Settings::default(), Some(Pins::default()), today, local_time);
        let at = now();
        app.hub.copied(Content::Text("ordinary text".to_owned().into()), None, state, at);
        app.hub.copied(marked.clone(), None, state, at);
        app.hub.open(Mode::Clipboard, at, today);
        assert!(matches!(app.hub.preview(), Preview::Secret));
    })
    .unwrap();
    // SAFETY: a numeric event on our own window. No request is made to disconnect or lock Windows.
    unsafe { SendMessageW(window, WM_WTSSESSION_CHANGE, Some(WPARAM(event as usize)), None) };
    with(|app| {
        assert!(!app.hub.is_open());
        // Even a pending watcher delivery for the pre-event sequence cannot restore the sensitive row.
        app.hub.copied(marked, None, state, now());
        app.hub.open(Mode::Clipboard, now(), today);
        assert!(matches!(app.hub.preview(), Preview::Text("ordinary text")));
        assert_eq!(app.hub.rows.entries().filter(|entry| matches!(entry, crate::hub::Entry::Copy(_))).count(), 1);
    })
    .unwrap();
}

#[test]
fn simulated_wide_panel_and_session_events_with_real_registration_retry() {
    let hosted = std::env::var("GITHUB_ACTIONS").as_deref() == Ok("true")
        && std::env::var("RUNNER_ENVIRONMENT").as_deref() == Ok("github-hosted");
    assert!(hosted || std::env::var("FASTHUB_DISPOSABLE").as_deref() == Ok("1"), "requires a disposable desktop");
    for program in ["FastHub.exe", "FastNotes.exe"] {
        assert_eq!(fasthub_win::system::is_running(program), Some(false));
    }
    let (send, actions) = mpsc::channel();
    let _server = Server::start(Program::FastNotes, Arc::new(Notes(send))).unwrap();
    // SAFETY: create the private window just once on this thread and handle all of its messages here.
    let (window, edit) = unsafe {
        CoInitializeEx(None, COINIT_APARTMENTTHREADED).ok().unwrap();
        make_windows().unwrap()
    };
    let mut app = fixture(window, edit);
    simulated_work_areas(&mut app, &actions);
    APP.with(|slot| *slot.borrow_mut() = Some(app));
    register_on_retry(window);
    simulated_departure(window, WTS_SESSION_LOCK);
    simulated_departure(window, WTS_REMOTE_DISCONNECT);
    APP.with(|slot| slot.borrow_mut().take());
    // SAFETY: the window and COM apartment belong to this thread.
    unsafe {
        DestroyWindow(window).unwrap();
        CoUninitialize();
    }
}
