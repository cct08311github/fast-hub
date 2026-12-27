//! The window over all screens for taking a screenshot. It shows a picture taken before, so nothing moves meanwhile.
use std::cell::RefCell;

use fast_ui::{
    d2d::Renderer,
    input::Event,
    paint::{Painter, Shape},
    theme::Theme,
};
use fasthub_core::{
    capture::{Point, Rect},
    image::Image,
};
use fasthub_win::system::{local_time, utc_now};
use windows::{
    core::{w, Result},
    Win32::{
        Foundation::{HINSTANCE, HWND, LPARAM, LRESULT, POINT, WPARAM},
        Graphics::{
            Direct2D::{
                Common::{D2D1_COLOR_F, D2D_RECT_F, D2D_SIZE_U},
                ID2D1Bitmap, ID2D1Factory, ID2D1HwndRenderTarget, D2D1_BITMAP_INTERPOLATION_MODE_NEAREST_NEIGHBOR,
                D2D1_HWND_RENDER_TARGET_PROPERTIES,
            },
            Gdi::{InvalidateRect, ValidateRect},
        },
        System::LibraryLoader::GetModuleHandleW,
        UI::{
            HiDpi::GetDpiForWindow,
            Input::KeyboardAndMouse::{
                GetKeyState, ReleaseCapture, SetCapture, VK_CONTROL, VK_DOWN, VK_ESCAPE, VK_LEFT, VK_RETURN, VK_RIGHT,
                VK_SHIFT, VK_UP,
            },
            WindowsAndMessaging::{
                CreateWindowExW, DefWindowProcW, DestroyWindow, GetCursorPos, LoadCursorW, RegisterClassW, SetCursor,
                SetCursorPos, SetForegroundWindow, ShowWindow, CS_DBLCLKS, IDC_ARROW, IDC_CROSS, SW_SHOW, WM_ACTIVATE,
                WM_CAPTURECHANGED, WM_CLOSE, WM_DISPLAYCHANGE, WM_DPICHANGED, WM_KEYDOWN, WM_LBUTTONDBLCLK,
                WM_LBUTTONDOWN, WM_LBUTTONUP, WM_MOUSEMOVE, WM_PAINT, WM_RBUTTONUP, WM_SETCURSOR, WNDCLASSW,
                WS_EX_TOOLWINDOW, WS_EX_TOPMOST, WS_POPUP,
            },
        },
    },
};

use super::{draw::bitmap, files::save_picture};
use crate::shot::{Do, End, Picker, Tool};

/// How much of the picture is left where nothing is chosen.
const DIM: f32 = 0.45;

struct Overlay {
    window: HWND,
    picker: Picker,
    renderer: Renderer,
    theme: Theme,
    d2d: ID2D1Factory,
    target: Option<ID2D1HwndRenderTarget>,
    /// One for each screen.
    pictures: Vec<ID2D1Bitmap>,
    /// While the user chooses where to save, another window is in front.
    is_asking: bool,
    /// Told once, when the user is done.
    tell: fn(End),
}

thread_local! {
    static OVERLAY: RefCell<Option<Overlay>> = const { RefCell::new(None) };
}

pub fn is_open() -> bool {
    OVERLAY.with(|overlay| overlay.try_borrow().map_or(true, |overlay| overlay.is_some()))
}

/// Shows it. `tell` is called when the user is done, after the window is gone.
pub fn open(picker: Picker, theme: Theme, d2d: ID2D1Factory, tell: fn(End)) -> Result<()> {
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
    let overlay =
        Overlay { window, picker, renderer, theme, d2d, target: None, pictures: Vec::new(), is_asking: false, tell };
    OVERLAY.with(|slot| *slot.borrow_mut() = Some(overlay));
    // SAFETY: a window of this thread.
    unsafe {
        _ = ShowWindow(window, SW_SHOW);
        _ = SetForegroundWindow(window);
    }
    Ok(())
}

fn with<T>(f: impl FnOnce(&mut Overlay) -> T) -> Option<T> {
    OVERLAY.with(|overlay| overlay.try_borrow_mut().ok()?.as_mut().map(f))
}

fn act(what: Do) {
    let end = with(|overlay| {
        let end = overlay.picker.act(what);
        overlay.redraw();
        end
    });
    match end.flatten() {
        Some(End::Save(image)) => save(&image),
        Some(end) => close(end),
        None => {}
    }
}

/// The screenshot stays until it is really saved.
fn save(image: &Image) {
    let Some(window) = with(|overlay| {
        overlay.is_asking = true;
        overlay.window
    }) else {
        return;
    };
    let now = local_time(utc_now());
    let name = format!("截圖 {}-{:02}-{:02} {:02}{:02}", now.year, now.month, now.day, now.hour, now.minute);
    let result = save_picture(window, image, &name);
    with(|overlay| overlay.is_asking = false);
    match result {
        Some(Ok(())) => {
            close(End::Nothing);
            super::say("截圖已存檔");
        }
        Some(Err(error)) => {
            fast_log::error("SavePicture", error.code().0);
            super::say("圖片存不進去，請換一個位置");
        }
        None => {}
    }
}

pub fn close(end: End) {
    let Some(overlay) = OVERLAY.with(|overlay| overlay.try_borrow_mut().ok()?.take()) else { return };
    // SAFETY: a window of this thread.
    _ = unsafe { DestroyWindow(overlay.window) };
    let tell = overlay.tell;
    // The pictures of the screens are overwritten here, before anything else happens.
    drop(overlay);
    tell(end);
}

impl Overlay {
    fn scale(&self) -> f32 {
        // SAFETY: a window of this thread.
        (unsafe { GetDpiForWindow(self.window) }.max(96) as f32) / 96.0
    }

    fn redraw(&self) {
        // SAFETY: a window of this thread.
        _ = unsafe { InvalidateRect(Some(self.window), None, false) };
    }

    fn mouse(&mut self, message: fn(f32, f32) -> Event) -> Option<Do> {
        let mut at = POINT::default();
        // SAFETY: `at` outlives the call.
        _ = unsafe { GetCursorPos(&mut at) };
        let (desktop, scale) = (self.picker.desktop(), self.scale());
        let to = |n: i32, from: i32| (n - from) as f32 / scale;
        let event = message(to(at.x, desktop.left()), to(at.y, desktop.top()));
        let what = self.picker.mouse(Point { x: at.x, y: at.y }, &event);
        self.redraw();
        what
    }

    fn paint(&mut self) -> Result<()> {
        let desktop = self.picker.desktop();
        let size = D2D_SIZE_U { width: desktop.width() as u32, height: desktop.height() as u32 };
        if self.target.is_none() {
            let window =
                D2D1_HWND_RENDER_TARGET_PROPERTIES { hwnd: self.window, pixelSize: size, ..Default::default() };
            // SAFETY: the window is alive.
            let target = unsafe { self.d2d.CreateHwndRenderTarget(&Default::default(), &window) }?;
            let pictures = self.picker.screens().iter().map(|screen| {
                let image = &screen.image;
                bitmap(&target, image, image.width(), image.height())
            });
            self.pictures = pictures.collect::<Result<_>>()?;
            self.target = Some(target);
        }
        let scale = self.scale();
        let mut painter = Painter::new(self.theme, scale, &self.renderer);
        self.picker.paint(&mut painter, &self.renderer, scale);
        let shapes: Vec<Shape> = painter.finish();
        let area = self.picker.area();
        let Some(target) = &self.target else { return Ok(()) };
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
            let drawn = self.renderer.draw(target, &shapes);
            // A lost device: the next drawing makes everything anew.
            if target.EndDraw(None, None).is_err() {
                (self.target, self.pictures) = (None, Vec::new());
                self.redraw();
            }
            drawn
        }
    }
}

fn seen(part: &Rect, from: &Rect) -> D2D_RECT_F {
    let (left, top) = ((part.left() - from.left()) as f32, (part.top() - from.top()) as f32);
    D2D_RECT_F { left, top, right: left + part.width() as f32, bottom: top + part.height() as f32 }
}

fn key(code: u16) {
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
            let what = match (ctrl, code) {
                (_, code) if code == VK_ESCAPE.0 => Do::Back,
                (_, code) if code == VK_RETURN.0 => Do::Enter,
                (true, 0x43) => Do::Copy,
                (true, 0x4E) => Do::Note,
                (true, 0x53) => Do::Save,
                (true, 0x5A) => Do::Undo,
                (false, 0x43) => Do::Use(Tool::Cover),
                (false, 0x46) => Do::Use(Tool::Frame),
                _ => return,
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
        if let Some(what) = with(|overlay| overlay.mouse(event)).flatten() {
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
                    close(End::Nothing);
                }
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
            with(|overlay| overlay.mouse(|_, _| Event::CaptureLost));
        }
        WM_RBUTTONUP => act(Do::Back),
        WM_KEYDOWN => key(wparam.0 as u16),
        WM_SETCURSOR => {
            let is_choosing = with(|overlay| !overlay.picker.is_editing()).unwrap_or(true);
            // SAFETY: a cursor of Windows, which needs no release.
            unsafe { SetCursor(LoadCursorW(None, if is_choosing { IDC_CROSS } else { IDC_ARROW }).ok()) };
            return LRESULT(1);
        }
        // The user went elsewhere, or the screens are not the ones in the picture any more.
        WM_ACTIVATE if wparam.0 as u16 == 0 && with(|overlay| overlay.is_asking) == Some(false) => {
            close(End::Nothing);
        }
        WM_DISPLAYCHANGE | WM_CLOSE => close(End::Nothing),
        // The size is that of the desktop, whatever the scaling.
        WM_DPICHANGED => return LRESULT(0),
        _ => {}
    }
    // SAFETY: the arguments are the ones received.
    unsafe { DefWindowProcW(window, message, wparam, lparam) }
}
