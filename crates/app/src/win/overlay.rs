//! The window over all screens for taking a screenshot. It shows a picture taken before, so nothing moves meanwhile.
use std::cell::{Cell, RefCell};

use fast_ui::{
    d2d::Renderer,
    input::Event,
    paint::{Painter, Shape},
    theme::Theme,
};
use fasthub_core::{
    capture::{Point, Rect},
    clipboard::{Content, CopyResult},
    image::Image,
};
use fasthub_win::{
    clipboard, now,
    system::{local_time, utc_now},
    Window,
};
use windows::{
    core::{w, Result, HSTRING},
    Win32::{
        Foundation::{HINSTANCE, HWND, LPARAM, LRESULT, POINT, WPARAM},
        Graphics::{
            Direct2D::{
                Common::{D2D1_COLOR_F, D2D_RECT_F, D2D_SIZE_U},
                ID2D1Bitmap, ID2D1Factory, ID2D1HwndRenderTarget, D2D1_BITMAP_INTERPOLATION_MODE_NEAREST_NEIGHBOR,
                D2D1_HWND_RENDER_TARGET_PROPERTIES,
            },
            Gdi::{InvalidateRect, UpdateWindow, ValidateRect},
        },
        System::LibraryLoader::GetModuleHandleW,
        UI::{
            HiDpi::GetDpiForWindow,
            Input::Ime::{ImmAssociateContext, HIMC},
            Input::KeyboardAndMouse::{
                GetKeyState, ReleaseCapture, SetCapture, VK_CONTROL, VK_DOWN, VK_ESCAPE, VK_LEFT, VK_RETURN, VK_RIGHT,
                VK_SHIFT, VK_UP,
            },
            WindowsAndMessaging::{
                CreateWindowExW, DefWindowProcW, DestroyWindow, GetCursorPos, GetForegroundWindow, KillTimer,
                LoadCursorW, RegisterClassW, SetCursor, SetCursorPos, SetForegroundWindow, SetTimer, SetWindowTextW,
                ShowWindow, CS_DBLCLKS, IDC_ARROW, IDC_CROSS, SW_SHOW, WM_ACTIVATE, WM_CAPTURECHANGED, WM_CLOSE,
                WM_DISPLAYCHANGE, WM_DPICHANGED, WM_KEYDOWN, WM_LBUTTONDBLCLK, WM_LBUTTONDOWN, WM_LBUTTONUP,
                WM_MOUSEMOVE, WM_PAINT, WM_RBUTTONUP, WM_SETCURSOR, WM_TIMER, WNDCLASSW, WS_EX_TOOLWINDOW,
                WS_EX_TOPMOST, WS_POPUP,
            },
        },
    },
};

use super::{draw::bitmap, files::save_picture};
use crate::{
    ocr::Error,
    shot::{Do, End, Picker},
    view::{AfterLoss, Losses},
};

/// How much of the picture is left where nothing is chosen.
const DIM: f32 = 0.45;
const TEXT_TIMER: usize = 1;
const TEXT_LIMIT_MS: u64 = 60_000;

fn interruption(foreground: bool, start: u64, tick: u64) -> Option<Error> {
    if !foreground {
        Some(Error::Cancelled)
    } else if tick.saturating_sub(start) >= TEXT_LIMIT_MS {
        Some(Error::TimedOut)
    } else {
        None
    }
}

struct Overlay {
    window: HWND,
    picker: Picker,
    renderer: Renderer,
    theme: Theme,
    d2d: ID2D1Factory,
    target: Option<ID2D1HwndRenderTarget>,
    losses: Losses,
    /// One for each screen.
    pictures: Vec<ID2D1Bitmap>,
    /// Start time and clipboard sequence before the request. No text is posted in window messages.
    reading: Option<(u64, u32)>,
    status: Option<&'static str>,
}

thread_local! {
    // The reply to an old screenshot must never close a newer one.
    static NEXT_OUTPUT: Cell<u64> = const { Cell::new(0) };
    static OVERLAY: RefCell<Option<Overlay>> = const { RefCell::new(None) };
    // Activation can change inside a synchronous call while the overlay is already mutably borrowed.
    static SAVING: Cell<bool> = const { Cell::new(false) };
    // A synchronous Windows call can dispatch a close, session change or loss of focus back into this thread.
    static CLOSE_PENDING: Cell<bool> = const { Cell::new(false) };
}

pub fn is_open() -> bool {
    SAVING.get() || OVERLAY.with(|overlay| overlay.try_borrow().map_or(true, |overlay| overlay.is_some()))
}

fn hidden(picker: Picker, theme: Theme, d2d: ID2D1Factory) -> Result<Overlay> {
    if is_open() {
        return Err(windows::Win32::Foundation::E_UNEXPECTED.into());
    }
    let desktop = picker.desktop();
    let renderer = Renderer::new()?;
    // SAFETY: plain window setup; every string is static.
    let window = unsafe {
        let module: HINSTANCE = GetModuleHandleW(None)?.into();
        let class = WNDCLASSW {
            style: CS_DBLCLKS,
            lpfnWndProc: Some(procedure),
            hInstance: module,
            lpszClassName: w!("FastHubCapture"),
            ..Default::default()
        };
        // Fails from the second time on, and then the class is there.
        RegisterClassW(&class);
        CreateWindowExW(
            WS_EX_TOPMOST | WS_EX_TOOLWINDOW,
            class.lpszClassName,
            w!("FastHub 截圖"),
            WS_POPUP,
            desktop.left(),
            desktop.top(),
            desktop.width() as i32,
            desktop.height() as i32,
            None,
            None,
            Some(module),
            None,
        )?
    };
    Ok(Overlay {
        window,
        picker,
        renderer,
        theme,
        d2d,
        target: None,
        losses: Losses::default(),
        pictures: Vec::new(),
        reading: None,
        status: None,
    })
}

/// Show the picker and keep the picture until the selected action succeeds.
pub fn open(picker: Picker, theme: Theme, d2d: ID2D1Factory) -> Result<()> {
    let mut overlay = hidden(picker, theme, d2d)?;
    let window = overlay.window;
    // Before it is shown, so that the screen does not turn black meanwhile.
    if let Err(error) = overlay.prepare() {
        // SAFETY: a window of this thread.
        _ = unsafe { DestroyWindow(window) };
        return Err(error);
    }
    OVERLAY.with(|slot| *slot.borrow_mut() = Some(overlay));
    // SAFETY: a window of this thread.
    unsafe {
        // Its keys are commands and not text.
        ImmAssociateContext(window, HIMC::default());
        _ = ShowWindow(window, SW_SHOW);
        _ = UpdateWindow(window);
        _ = SetForegroundWindow(window);
    }
    Ok(())
}

fn with<T>(f: impl FnOnce(&mut Overlay) -> T) -> Option<T> {
    OVERLAY.with(|slot| {
        let mut current = slot.try_borrow_mut().ok()?;
        let result = f(current.as_mut()?);
        drop(current);
        if CLOSE_PENDING.take() {
            close();
            return None;
        }
        Some(result)
    })
}

#[derive(Debug, PartialEq, Eq)]
enum TextOutcome {
    NoCopy,
    Copied,
    Cleared,
}

fn text_tick(check: impl FnOnce(&mut Overlay) -> TextOutcome) -> Option<&'static str> {
    // A nested close can discard a pending action, but cannot undo an actual clipboard change.
    let mut outcome = TextOutcome::NoCopy;
    let active = with(|overlay| outcome = check(overlay)).is_some();
    match outcome {
        TextOutcome::Cleared => Some(Error::ClipboardCleared.message()),
        TextOutcome::Copied => {
            if active {
                close();
            }
            Some("已複製辨識文字，貼上後請核對內容")
        }
        TextOutcome::NoCopy => None,
    }
}

fn act(what: Do) {
    let end = with(|overlay| overlay.act(what, clipboard::sequence));
    match end.flatten() {
        Some(End::Save(image)) => save(&image),
        Some(End::Nothing) => close(),
        Some(end) => {
            let label = match &end {
                End::Note(_) => "正在送進筆記，離開不會撤回",
                _ => "正在複製截圖",
            };
            let id = NEXT_OUTPUT.get().wrapping_add(1);
            NEXT_OUTPUT.set(id);
            if with(|overlay| {
                let ready = overlay.picker.begin_output(id, label);
                overlay.redraw();
                ready
            }) == Some(true)
            {
                super::captured(end, id);
            }
        }
        None => {}
    }
}

pub(super) fn current(id: u64) -> bool {
    with(|overlay| {
        // SAFETY: no pointers.
        overlay.picker.output() == Some(id) && unsafe { GetForegroundWindow() } == overlay.window
    }) == Some(true)
}

/// Ignore a late reply, even if the user has already opened another screenshot.
pub(super) fn finish(id: u64, error: Option<&'static str>, uncertain: bool) -> bool {
    let active = with(|overlay| {
        if overlay.picker.output() != Some(id) {
            return false;
        }
        if let Some(notice) = error {
            overlay.picker.output_failed(id, notice, uncertain);
            overlay.redraw();
        }
        true
    }) == Some(true);
    if active && error.is_none() {
        close();
    }
    active
}

/// The screenshot stays until it is really saved.
fn save(image: &Image) {
    let now = local_time(utc_now());
    let name = format!("截圖 {}-{:02}-{:02} {:02}{:02}", now.year, now.month, now.day, now.hour, now.minute);
    if let Some(words) = save_with(|window| save_picture(window, image, &name)) {
        super::say(words);
    }
}

fn save_with(ask: impl FnOnce(HWND) -> Option<Result<()>>) -> Option<&'static str> {
    if SAVING.get() {
        return None;
    }
    let window = with(|overlay| overlay.window)?;
    SAVING.set(true);
    let result = ask(window);
    SAVING.set(false);
    // A lock or display change may already have closed the overlay. Report the result without using its handle.
    match result? {
        Ok(()) => {
            close();
            Some("截圖已存檔")
        }
        Err(error) => {
            fast_log::error("SavePicture", error.code().0);
            Some("圖片存不進去，請換一個位置")
        }
    }
}

pub fn close() {
    let current = OVERLAY.with(|slot| match slot.try_borrow_mut() {
        Ok(mut current) => current.take(),
        Err(_) => {
            CLOSE_PENDING.set(true);
            None
        }
    });
    let Some(overlay) = current else { return };
    // SAFETY: a window of this thread.
    _ = unsafe { DestroyWindow(overlay.window) };
    // The CPU image buffers are wiped here. Direct2D resources are released, with no guarantee about GPU memory.
    drop(overlay);
}

impl Overlay {
    fn act(&mut self, what: Do, sequence: impl FnOnce() -> u32) -> Option<End> {
        let end = self.picker.act_checked(what, || {
            let state = sequence();
            if state == 0 {
                fast_log::error("OcrClipboardState", "Unknown");
                return Err(Error::NoClipboardState);
            }
            // SAFETY: this thread owns the window. Its procedure receives WM_TIMER.
            if unsafe { SetTimer(Some(self.window), TEXT_TIMER, 50, None) } == 0 {
                fast_log::error("OcrTimer", "Unavailable");
                return Err(Error::NoTimer);
            }
            self.reading = Some((now(), state));
            Ok(())
        });
        if !self.picker.is_reading() {
            self.stop_timer();
        }
        self.redraw();
        end
    }

    fn stop_timer(&mut self) {
        if self.reading.take().is_some() {
            // SAFETY: this thread owns the window and its timer.
            _ = unsafe { KillTimer(Some(self.window), TEXT_TIMER) };
        }
    }

    fn check_text(&mut self) -> TextOutcome {
        let window = self.window;
        // SAFETY: no pointers.
        let status = || (unsafe { GetForegroundWindow() } == window, now());
        self.check_text_at(status, |text, state, wanted| {
            clipboard::put_recognized(Window(window.0 as isize), text, state, wanted)
        })
    }

    fn check_text_at(
        &mut self,
        status: impl Fn() -> (bool, u64),
        copy: impl FnOnce(&Content, u32, &mut dyn FnMut() -> bool) -> CopyResult,
    ) -> TextOutcome {
        let Some((start, state)) = self.reading else { return TextOutcome::NoCopy };
        let interrupted = || {
            let (foreground, tick) = status();
            interruption(foreground && !CLOSE_PENDING.get(), start, tick)
        };
        let mut outcome = TextOutcome::NoCopy;
        let mut stopped = interrupted();
        if stopped.is_none() {
            let copied = self.picker.poll_text(|text| {
                let result = copy(text, state, &mut || {
                    stopped = interrupted();
                    stopped.is_none()
                });
                // If the clear already happened, its warning takes priority over a late timeout.
                if matches!(result, CopyResult::Cleared(_)) {
                    stopped = None;
                    outcome = TextOutcome::Cleared;
                }
                // The clipboard is closed. Log only the stage and the system code, never the text.
                match result {
                    CopyResult::Failed(Some(code)) => fast_log::error("OcrBeforeClear", code),
                    CopyResult::Cleared(Some(code)) => fast_log::error("OcrAfterClear", code),
                    CopyResult::Failed(None) => fast_log::error("OcrBeforeClear", "Unknown"),
                    CopyResult::Cleared(None) => fast_log::error("OcrAfterClear", "Unknown"),
                    _ => {}
                }
                result
            });
            if copied {
                self.stop_timer();
                return TextOutcome::Copied;
            }
        }
        if let Some(error) = stopped {
            self.picker.stop_reading(error.message());
        }
        if !self.picker.is_reading() {
            self.stop_timer();
            self.redraw();
        }
        outcome
    }

    fn scale(&self) -> f32 {
        // SAFETY: a window of this thread.
        (unsafe { GetDpiForWindow(self.window) }.max(96) as f32) / 96.0
    }

    fn redraw(&mut self) {
        let status = self.picker.text_status();
        if self.status != status {
            let title = match status {
                Some(words) => HSTRING::from(format!("FastHub 截圖　{words}")),
                None => HSTRING::from("FastHub 截圖"),
            };
            // SAFETY: this thread owns the window. The caption lives through the call.
            if unsafe { SetWindowTextW(self.window, &title) }.is_ok() {
                self.status = status;
            }
        }
        // SAFETY: a window of this thread.
        _ = unsafe { InvalidateRect(Some(self.window), None, false) };
    }

    /// `at` is in pixels from the corner of the window, which is that of the desktop.
    fn mouse(&mut self, at: (i32, i32), message: fn(f32, f32) -> Event) -> Option<Do> {
        let (desktop, scale) = (self.picker.desktop(), self.scale());
        let event = message(at.0 as f32 / scale, at.1 as f32 / scale);
        let what = self.picker.mouse(Point { x: desktop.left() + at.0, y: desktop.top() + at.1 }, &event);
        self.redraw();
        what
    }

    /// Makes what is drawn on, unless it is there. It takes a while for large screens.
    fn prepare(&mut self) -> Result<ID2D1HwndRenderTarget> {
        if let Some(target) = &self.target {
            return Ok(target.clone());
        }
        let desktop = self.picker.desktop();
        let size = D2D_SIZE_U { width: desktop.width() as u32, height: desktop.height() as u32 };
        let window = D2D1_HWND_RENDER_TARGET_PROPERTIES { hwnd: self.window, pixelSize: size, ..Default::default() };
        // SAFETY: the window is alive.
        let target = unsafe { self.d2d.CreateHwndRenderTarget(&Default::default(), &window) }?;
        let pictures = self.picker.screens().iter().map(|screen| {
            let image = &screen.image;
            bitmap(&target, image, image.width(), image.height())
        });
        self.pictures = pictures.collect::<Result<_>>()?;
        self.target = Some(target.clone());
        Ok(target)
    }

    fn paint(&mut self) -> Result<()> {
        let target = self.prepare()?;
        let desktop = self.picker.desktop();
        let scale = self.scale();
        let mut painter = Painter::new(self.theme, scale, &self.renderer);
        self.picker.paint(&mut painter, &self.renderer, scale);
        let shapes: Vec<Shape> = painter.finish();
        let area = self.picker.area();
        // SAFETY: drawing is between BeginDraw and EndDraw, and everything lives through the calls.
        unsafe {
            target.BeginDraw();
            // Pixels for the pictures, so that nothing is blurred.
            target.SetDpi(96.0, 96.0);
            target.Clear(Some(&D2D1_COLOR_F { r: 0.0, g: 0.0, b: 0.0, a: 1.0 }));
            for (screen, picture) in self.picker.screens().iter().zip(&self.pictures) {
                let draw = |part: &Rect, opacity| {
                    let mode = D2D1_BITMAP_INTERPOLATION_MODE_NEAREST_NEIGHBOR;
                    let (to, from) = (seen(part, &desktop), seen(part, &screen.area));
                    target.DrawBitmap(picture, Some(&to), opacity, mode, Some(&from));
                };
                draw(&screen.area, DIM);
                if let Some(part) = area.and_then(|area| area.common(&screen.area)) {
                    draw(&part, 1.0);
                }
            }
            target.SetDpi(96.0 * scale, 96.0 * scale);
            let drawn = self.renderer.draw(&target, &shapes);
            // A lost device: everything is made anew, and only when that fails too is there an error.
            if let Err(error) = target.EndDraw(None, None) {
                if self.losses.lost() != AfterLoss::Again {
                    return Err(error);
                }
                (self.target, self.pictures) = (None, Vec::new());
                self.redraw();
                return Ok(());
            }
            self.losses.drawn();
            drawn
        }
    }
}

fn seen(part: &Rect, from: &Rect) -> D2D_RECT_F {
    let (left, top) = ((part.left() - from.left()) as f32, (part.top() - from.top()) as f32);
    D2D_RECT_F { left, top, right: left + part.width() as f32, bottom: top + part.height() as f32 }
}

fn key(code: u16, repeated: bool) {
    // A held key must not confirm, submit again or remove more than one mark.
    if repeated && ![VK_LEFT.0, VK_RIGHT.0, VK_UP.0, VK_DOWN.0].contains(&code) {
        return;
    }
    // SAFETY: no pointers.
    let is_held = |key: u16| unsafe { GetKeyState(key.into()) } < 0;
    let (ctrl, shift) = (is_held(VK_CONTROL.0), is_held(VK_SHIFT.0));
    let step = if ctrl { 10 } else { 1 };
    let (x, y) = match code {
        code if code == VK_LEFT.0 => (-step, 0),
        code if code == VK_RIGHT.0 => (step, 0),
        code if code == VK_UP.0 => (0, -step),
        code if code == VK_DOWN.0 => (0, step),
        _ => {
            let what = match code {
                code if code == VK_ESCAPE.0 => Do::Back,
                code if code == VK_RETURN.0 => Do::Enter,
                _ => {
                    let Some(what) = Do::shortcut(ctrl, code) else { return };
                    what
                }
            };
            return act(what);
        }
    };
    if with(|overlay| overlay.picker.is_editing()) == Some(true) {
        act(Do::Nudge { x, y, is_stretching: shift });
    } else {
        // The pointer itself moves, for hitting a pixel exactly.
        let mut at = POINT::default();
        // SAFETY: `at` outlives the call.
        unsafe {
            _ = GetCursorPos(&mut at);
            _ = SetCursorPos(at.x + x, at.y + y);
        }
    }
}

unsafe extern "system" fn procedure(window: HWND, message: u32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    let mouse = |event: fn(f32, f32) -> Event| {
        let at = (i32::from(lparam.0 as u16 as i16), i32::from((lparam.0 >> 16) as u16 as i16));
        if let Some(what) = with(|overlay| overlay.mouse(at, event)).flatten() {
            act(what);
        }
    };
    match message {
        WM_PAINT => {
            // Validated first, so that painting can ask for another one.
            // SAFETY: a window of this thread.
            _ = unsafe { ValidateRect(Some(window), None) };
            match with(Overlay::paint) {
                Some(Ok(())) | None => {}
                // Without a picture nobody could see what is being taken.
                Some(Err(error)) => {
                    fast_log::error("PaintCapture", error.code().0);
                    close();
                    super::say("無法顯示截圖畫面，請再試一次");
                }
            }
            return LRESULT(0);
        }
        WM_TIMER if wparam.0 == TEXT_TIMER => {
            if let Some(words) = text_tick(Overlay::check_text) {
                super::say(words);
            }
            return LRESULT(0);
        }
        WM_MOUSEMOVE => mouse(Event::Move),
        WM_LBUTTONDOWN | WM_LBUTTONDBLCLK => {
            // SAFETY: a window of this thread.
            unsafe { SetCapture(window) };
            mouse(Event::Down);
        }
        WM_LBUTTONUP => {
            mouse(Event::Up);
            // SAFETY: no pointers.
            _ = unsafe { ReleaseCapture() };
        }
        WM_CAPTURECHANGED => {
            with(|overlay| {
                overlay.picker.capture_lost();
                overlay.redraw();
            });
        }
        WM_RBUTTONUP => act(Do::Back),
        WM_KEYDOWN => key(wparam.0 as u16, lparam.0 & (1 << 30) != 0),
        WM_SETCURSOR => {
            let is_choosing = with(|overlay| !overlay.picker.is_editing()).unwrap_or(true);
            // SAFETY: a cursor of Windows, which needs no release.
            unsafe { SetCursor(LoadCursorW(None, if is_choosing { IDC_CROSS } else { IDC_ARROW }).ok()) };
            return LRESULT(1);
        }
        // The user went elsewhere, or the screens are not the ones in the picture any more.
        WM_ACTIVATE if wparam.0 as u16 == 0 && !SAVING.get() => {
            close();
        }
        WM_DISPLAYCHANGE => close(),
        WM_CLOSE => {
            // The default procedure would destroy the window even when close has to wait for the current operation.
            close();
            return LRESULT(0);
        }
        // The size is that of the desktop, whatever the scaling.
        WM_DPICHANGED => return LRESULT(0),
        _ => {}
    }
    // SAFETY: the arguments are the ones received.
    unsafe { DefWindowProcW(window, message, wparam, lparam) }
}

#[test]
fn the_text_deadline_applies_from_the_first_tick_at_sixty_seconds() {
    let start = 123_456;
    // The timer may allow the copy and the final check just before EmptyClipboard must still stop it.
    assert_eq!(interruption(true, start, start + 59_999), None);
    assert_eq!(interruption(true, start, start + 60_000), Some(Error::TimedOut));
    assert_eq!(interruption(true, start, start + 60_001), Some(Error::TimedOut));
    assert_eq!(interruption(false, start, start + 59_999), Some(Error::Cancelled));
}

#[cfg(test)]
#[path = "../../tests/support/ocr.rs"]
mod wire;

#[cfg(test)]
fn test_overlay() -> (Overlay, std::sync::mpsc::Receiver<crate::ocr::Job>) {
    use fasthub_core::capture::Screen;
    use windows::Win32::Graphics::Direct2D::{D2D1CreateFactory, D2D1_FACTORY_TYPE_SINGLE_THREADED};

    // The overlay is never shown. No real screen or clipboard content is read or written.
    let screen = Screen { area: Rect::new(0, 0, 30, 20).unwrap(), image: Image::black(30, 20).unwrap() };
    let picker = Picker::new(vec![screen], vec![], Point { x: 1, y: 1 }).unwrap();
    let (send, jobs) = std::sync::mpsc::sync_channel(1);
    // SAFETY: no pointers. All use is on this thread.
    let factory: ID2D1Factory = unsafe { D2D1CreateFactory(D2D1_FACTORY_TYPE_SINGLE_THREADED, None) }.unwrap();
    let mut overlay = hidden(picker.with_ocr(send), fast_ui::theme::DARK, factory).unwrap();
    overlay.picker.act(Do::Enter);
    (overlay, jobs)
}

#[cfg(test)]
fn ready(overlay: &mut Overlay, jobs: &std::sync::mpsc::Receiver<crate::ocr::Job>) -> u64 {
    use std::io::Read;

    assert!(overlay.act(Do::CopyText, || 42).is_none());
    jobs.try_recv().unwrap().run(|request, _| {
        let bytes = wire::reply(&[vec!["字"]]);
        request.exchange(std::io::sink(), wire::READY.chain(bytes.as_slice()))?.after_exit(Some(0))
    });
    overlay.reading.unwrap().0
}

#[test]
fn only_the_active_output_can_dismiss_a_capture() {
    let (mut overlay, _) = test_overlay();
    assert!(overlay.picker.begin_output(22, "送出中"));
    OVERLAY.with(|slot| *slot.borrow_mut() = Some(overlay));
    assert!(!finish(21, None, false));
    assert!(finish(22, Some("失敗"), false));
    assert!(is_open());
    assert_eq!(with(|overlay| overlay.picker.text_status()), Some(Some("失敗")));
    assert_eq!(with(|overlay| overlay.picker.begin_output(23, "複製中")), Some(true));
    assert!(!finish(22, None, false));
    assert!(finish(23, None, false));
    assert!(!is_open());
}

#[test]
fn a_nested_close_message_waits_until_the_window_is_no_longer_in_use() {
    use windows::Win32::UI::WindowsAndMessaging::{IsWindow, SendMessageW};

    let (overlay, _jobs) = test_overlay();
    let window = overlay.window;
    OVERLAY.with(|slot| *slot.borrow_mut() = Some(overlay));
    let result = with(|_| {
        // SAFETY: a synchronous message with no pointers to this thread's hidden window.
        unsafe {
            SendMessageW(window, WM_CLOSE, None, None);
            assert!(IsWindow(Some(window)).as_bool());
        }
        assert!(CLOSE_PENDING.get());
    });
    assert!(result.is_none());
    assert!(!is_open() && !CLOSE_PENDING.get());
    // SAFETY: checked immediately after handling the message on this thread.
    assert!(!unsafe { IsWindow(Some(window)) }.as_bool());
}

#[test]
fn a_close_during_the_save_dialog_does_not_hide_the_result() {
    use windows::Win32::Foundation::E_FAIL;

    for (result, expected) in [
        (Some(Ok(())), Some("截圖已存檔")),
        (Some(Err(E_FAIL.into())), Some("圖片存不進去，請換一個位置")),
        (None, None),
    ] {
        let (overlay, _jobs) = test_overlay();
        OVERLAY.with(|slot| *slot.borrow_mut() = Some(overlay));
        let notice = save_with(|_| {
            close();
            assert!(SAVING.get());
            assert!(with(|_| ()).is_none());
            result
        });
        assert_eq!(notice, expected);
        assert!(!is_open());
    }
}

#[test]
fn a_timeout_or_lost_focus_cancels_the_job_and_stops_the_timer() {
    use windows::Win32::UI::WindowsAndMessaging::GetWindowTextW;

    let (mut overlay, jobs) = test_overlay();
    let window = overlay.window;
    let area = overlay.picker.area();
    assert!(overlay.act(Do::CopyText, || 0).is_none());
    assert_eq!(overlay.picker.text_status(), Some(Error::NoClipboardState.message()));
    assert!(overlay.reading.is_none() && jobs.try_recv().is_err());
    for (focus, age, notice) in [(false, 1, "已取消文字辨識"), (true, 60_000, Error::TimedOut.message())] {
        assert!(overlay.act(Do::CopyText, || 1).is_none());
        let job = jobs.try_recv().unwrap();
        let (start, sequence) = overlay.reading.unwrap();
        assert_eq!(sequence, 1);
        let result = overlay.check_text_at(|| (focus, start + age), |_, _, _| unreachable!());
        assert_eq!(result, TextOutcome::NoCopy);
        assert!(overlay.reading.is_none() && !overlay.picker.is_reading());
        assert!(overlay.picker.is_editing());
        assert_eq!(overlay.picker.area(), area);
        job.run(|_, _| panic!("cancelled request"));
        // SAFETY: the same window and timer. The buffer lives until the call returns.
        assert!(unsafe { KillTimer(Some(window), TEXT_TIMER) }.is_err());
        let mut caption = [0u16; 128];
        let length = unsafe { GetWindowTextW(window, &mut caption) };
        assert!(String::from_utf16(&caption[..length as usize]).unwrap().contains(notice));
    }
    // Leave the cancelled job in the one-slot queue. Submission fails after the timer has started.
    assert!(overlay.act(Do::CopyText, || 1).is_none());
    assert!(overlay.reading.is_some());
    assert!(overlay.act(Do::Back, || unreachable!()).is_none());
    let mut rejected = |error: Error| {
        assert!(overlay.act(Do::CopyText, || 1).is_none());
        assert!(overlay.reading.is_none() && !overlay.picker.is_reading());
        assert_eq!(overlay.picker.text_status(), Some(error.message()));
        assert_eq!(overlay.picker.area(), area);
        // SAFETY: the still-live hidden window belongs to this thread.
        assert!(unsafe { KillTimer(Some(window), TEXT_TIMER) }.is_err());
    };
    rejected(Error::Busy);
    jobs.try_recv().unwrap().run(|_, _| panic!("cancelled request"));
    drop(jobs);
    rejected(Error::Stopped);
    OVERLAY.with(|slot| *slot.borrow_mut() = Some(overlay));
    close();
}

#[test]
fn the_timer_preserves_the_reason_for_failure_during_copy() {
    let (mut overlay, jobs) = test_overlay();
    let area = overlay.picker.area();
    for (result, focus, age, error) in [
        (CopyResult::Changed, true, 1, Error::Changed),
        (CopyResult::Changed, false, 1, Error::Cancelled),
        (CopyResult::Changed, true, TEXT_LIMIT_MS, Error::TimedOut),
        (CopyResult::Failed(Some(8)), true, 1, Error::CopyFailed),
        (CopyResult::Failed(None), true, 1, Error::CopyFailed),
        (CopyResult::Cleared(Some(8)), true, 1, Error::ClipboardCleared),
        (CopyResult::Cleared(None), true, TEXT_LIMIT_MS, Error::ClipboardCleared),
        (CopyResult::Cleared(None), false, 1, Error::ClipboardCleared),
    ] {
        let start = ready(&mut overlay, &jobs);
        let status = Cell::new((true, start));
        let outcome = overlay.check_text_at(
            || status.get(),
            |text, state, wanted| {
                assert_eq!(text, &Content::Text("字".to_owned().into()));
                assert_eq!(state, 42);
                if matches!(result, CopyResult::Cleared(_)) {
                    assert!(wanted());
                }
                status.set((focus, start + age));
                assert_eq!(wanted(), focus && age < TEXT_LIMIT_MS);
                result
            },
        );
        let expected = if error == Error::ClipboardCleared { TextOutcome::Cleared } else { TextOutcome::NoCopy };
        assert_eq!(outcome, expected);
        assert_eq!(overlay.picker.area(), area);
        assert_eq!(overlay.picker.text_status(), Some(error.message()));
        assert_eq!(overlay.status, Some(error.message()));
        assert!(overlay.reading.is_none() && !overlay.picker.is_reading());
        // SAFETY: this hidden window is still alive and its timer should already be gone.
        assert!(unsafe { KillTimer(Some(overlay.window), TEXT_TIMER) }.is_err());
    }
    let start = ready(&mut overlay, &jobs);
    let status = || (true, start);
    for _ in 0..4 {
        assert_eq!(overlay.check_text_at(status, |_, _, _| CopyResult::Busy), TextOutcome::NoCopy);
        assert!(overlay.reading.is_some() && overlay.picker.is_reading());
    }
    let outcome = overlay.check_text_at(status, |_, _, wanted| {
        assert!(wanted() && wanted());
        CopyResult::Copied
    });
    assert_eq!(outcome, TextOutcome::Copied);
    assert!(overlay.reading.is_none() && !overlay.picker.is_reading());
    OVERLAY.with(|slot| *slot.borrow_mut() = Some(overlay));
    close();
}

#[test]
fn a_nested_close_still_reports_the_actual_clipboard_change() {
    use windows::Win32::UI::WindowsAndMessaging::SendMessageW;

    let deactivate = |result| {
        let (mut overlay, jobs) = test_overlay();
        let start = ready(&mut overlay, &jobs);
        OVERLAY.with(|slot| *slot.borrow_mut() = Some(overlay));
        let notice = text_tick(|active| {
            let window = active.window;
            // SAFETY: synchronous message to this thread's hidden window. No pointers in the message.
            let lose_focus = || unsafe { SendMessageW(window, WM_ACTIVATE, Some(WPARAM(0)), None) };
            SAVING.set(true);
            lose_focus();
            SAVING.set(false);
            assert!(!CLOSE_PENDING.get());
            active.check_text_at(
                || (true, start),
                |_, _, wanted| {
                    if result != CopyResult::Changed {
                        assert!(wanted());
                    }
                    if result == CopyResult::Copied {
                        assert!(wanted());
                    }
                    lose_focus();
                    assert!(CLOSE_PENDING.get());
                    assert!(with(|_| ()).is_none());
                    if result != CopyResult::Copied {
                        assert!(!wanted());
                    }
                    result
                },
            )
        });
        assert!(!is_open() && !CLOSE_PENDING.get());
        notice
    };
    assert_eq!(deactivate(CopyResult::Cleared(None)), Some(Error::ClipboardCleared.message()));
    let copied = deactivate(CopyResult::Copied);
    assert_eq!(copied, Some("已複製辨識文字，貼上後請核對內容"));
    assert_eq!(deactivate(CopyResult::Changed), None);
}
