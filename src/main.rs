//! DockPlay: a capsule beside the rustyfiles Dock with what is playing. An add-on: a program of its own, never code inside the Dock.
#![cfg_attr(not(test), windows_subsystem = "windows")]

mod dock;
mod draw;
mod look;
mod media;

use std::cell::RefCell;
use std::sync::Mutex;
use std::sync::mpsc::Sender;
use std::time::SystemTime;

use rf_glass::{GlassOptions, GlassState};
use windows::Win32::Foundation::*;
use windows::Win32::System::Com::{COINIT_APARTMENTTHREADED, CoInitializeEx};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::System::Registry::*;
use windows::Win32::UI::Accessibility::{HWINEVENTHOOK, SetWinEventHook, UnhookWinEvent};
use windows::Win32::UI::Controls::WM_MOUSELEAVE;
use windows::Win32::UI::HiDpi::{DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2, SetProcessDpiAwarenessContext};
use windows::Win32::UI::Input::KeyboardAndMouse::{TME_LEAVE, TRACKMOUSEEVENT, TrackMouseEvent};
use windows::Win32::UI::WindowsAndMessaging::*;
use windows::core::{HSTRING, PCWSTR, Result, w};

use media::{Button, Msg, Track};

const CLASS: PCWSTR = w!("DockPlay.Capsule");
const RUN: PCWSTR = w!(r"Software\Microsoft\Windows\CurrentVersion\Run");
const RUN_NAME: PCWSTR = w!("DockPlay");
/// The media thread has something new in `TRACK`.
const WM_TRACK: u32 = WM_APP + 1;
const TICK: usize = 1;

static TRACK: Mutex<Option<Track>> = Mutex::new(None);

struct App {
    hwnd: HWND,
    media: Sender<Msg>,
    painter: Option<draw::Painter>,
    track: Option<Track>,
    look: look::Look,
    look_at: Option<SystemTime>,
    dock: Option<dock::Dock>,
    /// The Dock process whose windows are watched.
    hook: Option<(u32, HWINEVENTHOOK)>,
    rect: RECT,
    shown: bool,
    glass: bool,
    /// The glass is the light one (dark text), by what is behind it.
    light: bool,
    pointer: bool,
    hover: Option<Button>,
    painted: bool,
}

thread_local! {
    static APP: RefCell<Option<App>> = const { RefCell::new(None) };
}

/// Runs `f` on the app. A message that arrives while the app is at work is left out: the next tick looks at everything again.
fn with(f: impl FnOnce(&mut App)) {
    APP.with(|a| {
        if let Ok(mut a) = a.try_borrow_mut()
            && let Some(app) = a.as_mut()
        {
            f(app);
        }
    });
}

fn main() -> Result<()> {
    unsafe {
        // Open again (or after an update) replaces the copy that runs; Remove only ends it.
        // A copy that runs as administrator never gets the message: five seconds, then it stays.
        for _ in 0..100 {
            let Ok(old) = FindWindowW(CLASS, None) else { break };
            let _ = PostMessageW(Some(old), WM_CLOSE, WPARAM(0), LPARAM(0));
            std::thread::sleep(std::time::Duration::from_millis(50));
        }
        if std::env::args().any(|a| a == "--uninstall") {
            return set_autostart(false);
        }
        if FindWindowW(CLASS, None).is_ok() {
            return Ok(()); // two capsules would stand on each other
        }
        if autostart() {
            // an update moved the program
            let _ = set_autostart(true);
        }
        SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2)?;
        CoInitializeEx(None, COINIT_APARTMENTTHREADED).ok()?;
        let instance: HINSTANCE = GetModuleHandleW(None)?.into();
        let class = WNDCLASSW { lpfnWndProc: Some(proc), hInstance: instance, lpszClassName: CLASS, hCursor: LoadCursorW(None, IDC_ARROW)?, ..Default::default() };
        RegisterClassW(&class);
        let ex = WS_EX_NOREDIRECTIONBITMAP | WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE | WS_EX_TOPMOST;
        let hwnd = CreateWindowExW(ex, CLASS, w!("DockPlay"), WS_POPUP, 0, 0, 1, 1, None, None, Some(instance), None)?;
        let to = hwnd.0 as isize;
        let media = media::follow(move |t| {
            *TRACK.lock().unwrap_or_else(|p| p.into_inner()) = t;
            let _ = PostMessageW(Some(HWND(to as _)), WM_TRACK, WPARAM(0), LPARAM(0));
        });
        APP.with(|a| {
            *a.borrow_mut() = Some(App {
                hwnd,
                media,
                painter: None,
                track: None,
                look: look::read(),
                look_at: look::changed_at(),
                dock: None,
                hook: None,
                rect: RECT::default(),
                shown: false,
                glass: false,
                light: false,
                pointer: false,
                hover: None,
                painted: false,
            });
        });
        SetTimer(Some(hwnd), TICK, 500, None);
        let mut msg = MSG::default();
        while GetMessageW(&mut msg, None, 0, 0).as_bool() {
            DispatchMessageW(&msg);
        }
    }
    Ok(())
}

impl App {
    /// Looks at the Dock again and puts the capsule where it belongs.
    fn follow_dock(&mut self) {
        // Without music there is nothing to place, so the Dock is not looked for.
        if self.track.is_some() {
            self.dock = dock::find().or(self.dock.filter(|_| self.dock_alive()));
            self.watch();
        }
        self.arrange();
    }

    /// The Dock's process still has windows (a panel that is open hides its island's resting shape for a moment).
    fn dock_alive(&self) -> bool {
        self.dock.is_some_and(|d| unsafe {
            let mut alive = false;
            unsafe extern "system" fn each(h: HWND, p: LPARAM) -> windows::core::BOOL {
                let want = unsafe { &mut *(p.0 as *mut (u32, bool)) };
                let mut pid = 0;
                unsafe { GetWindowThreadProcessId(h, Some(&mut pid)) };
                want.1 |= pid == want.0;
                (!want.1).into()
            }
            let mut want = (d.pid, false);
            let _ = EnumWindows(Some(each), LPARAM(&raw mut want as isize));
            alive |= want.1;
            alive
        })
    }

    /// Hears at once when the Dock shows, hides or moves; the tick is the net under it.
    fn watch(&mut self) {
        let pid = self.dock.map(|d| d.pid);
        if self.hook.map(|h| h.0) == pid {
            return;
        }
        unsafe {
            if let Some((_, h)) = self.hook.take() {
                let _ = UnhookWinEvent(h);
            }
            if let Some(pid) = pid {
                self.hook = Some((pid, SetWinEventHook(EVENT_OBJECT_SHOW, EVENT_OBJECT_LOCATIONCHANGE, None, Some(dock_moved), pid, 0, WINEVENT_OUTOFCONTEXT)));
            }
        }
    }

    fn arrange(&mut self) {
        // A Dock that hides itself does not take the capsule from under the pointer.
        let show = self.track.is_some() && self.dock.is_some_and(|d| d.right.visible || (self.shown && self.pointer));
        unsafe {
            if !show {
                if self.shown {
                    let _ = ShowWindow(self.hwnd, SW_HIDE);
                    self.shown = false;
                    self.pointer = false;
                    self.hover = None;
                }
                return;
            }
            if self.painter.is_none() {
                self.painter = draw::Painter::new(self.hwnd).ok();
                if let (Some(p), Some(t)) = (&mut self.painter, &self.track) {
                    p.set_cover(&t.art);
                }
                self.painted = false;
            }
            let (Some(p), Some(t), Some(d)) = (&self.painter, &self.track, &self.dock) else { return };
            let height = d.right.glass.bottom - d.right.glass.top;
            let rect = dock::place(d, p.wanted_width(t, &self.look, height as f32));
            let sized = (rect.right - rect.left, height) != (self.rect.right - self.rect.left, self.rect.bottom - self.rect.top);
            if rect != self.rect || !self.shown {
                self.rect = rect;
                let _ = SetWindowPos(self.hwnd, Some(HWND_TOPMOST), rect.left, rect.top, rect.right - rect.left, height, SWP_NOACTIVATE);
            }
            if sized || !self.painted {
                self.cut_glass();
                self.paint();
            }
            if !self.shown {
                let _ = ShowWindow(self.hwnd, SW_SHOWNOACTIVATE);
                rf_glass::shown(self.hwnd.0 as isize);
                self.shown = true;
            }
        }
    }

    /// Gives the capsule its glass, or its new size.
    fn cut_glass(&mut self) {
        let id = self.hwnd.0 as isize;
        if self.look.solid {
            rf_glass::detach(id);
            self.glass = false;
            return;
        }
        let (w, h) = ((self.rect.right - self.rect.left) as f32, (self.rect.bottom - self.rect.top) as f32);
        let options = GlassOptions { radius_px: Some(h / 2.0), cut_corners: true, shape: Some([0.0, 0.0, w, h]), ..GlassOptions::window(!self.light) };
        rf_glass::set_look(self.look.glass);
        if self.glass {
            rf_glass::set_options(id, options);
        } else {
            self.glass = rf_glass::attach_with(id, options);
        }
    }

    fn paint(&mut self) {
        let (Some(p), Some(t)) = (&mut self.painter, &self.track) else { return };
        let size = ((self.rect.right - self.rect.left) as u32, (self.rect.bottom - self.rect.top) as u32);
        let (ink, fill) = match (self.glass, self.light) {
            (false, _) => (self.look.ink, Some(self.look.fill)),
            (true, false) => ([1.0, 1.0, 1.0, 0.94], None),
            (true, true) => ([0.0, 0.0, 0.0, 0.9], None),
        };
        self.painted = p.paint(t, &self.look, size, ink, fill, self.hover).is_ok();
        if !self.painted {
            // the graphics device went away: the next tick makes a new one
            self.painter = None;
        }
    }

    fn tick(&mut self) {
        let at = look::changed_at();
        if at != self.look_at {
            self.look_at = at;
            self.look = look::read();
            self.painted = false;
        }
        if self.shown && self.glass {
            let id = self.hwnd.0 as isize;
            if matches!(rf_glass::state(id), GlassState::Failed(_)) {
                self.glass = false;
                self.look.solid = true;
                self.painted = false;
            } else if let Some(luma) = rf_glass::backdrop_luma(id) {
                let light = wants_light(self.light, luma);
                if light != self.light {
                    self.light = light;
                    self.painted = false;
                }
            }
        }
        self.follow_dock();
    }

    fn new_track(&mut self, t: Option<Track>) {
        if let (Some(p), Some(t)) = (&mut self.painter, &t)
            && self.track.as_ref().is_none_or(|old| old.art != t.art)
        {
            p.set_cover(&t.art);
        }
        // (what a screen reader calls the window)
        let name = t.as_ref().map_or("DockPlay".into(), |t| format!("{} - {}", t.title, t.artist));
        let _ = unsafe { SetWindowTextW(self.hwnd, &HSTRING::from(name)) };
        self.track = t;
        self.painted = false;
        self.follow_dock();
    }

    fn pointer_at(&mut self, x: i32) {
        if !self.pointer {
            self.pointer = true;
            rf_glass::pointer_over(self.hwnd.0 as isize);
            let mut leave = TRACKMOUSEEVENT { cbSize: size_of::<TRACKMOUSEEVENT>() as u32, dwFlags: TME_LEAVE, hwndTrack: self.hwnd, dwHoverTime: 0 };
            let _ = unsafe { TrackMouseEvent(&mut leave) };
        }
        self.set_hover(self.button(x));
    }

    fn button(&self, x: i32) -> Option<Button> {
        draw::button_at(x as f32, (self.rect.right - self.rect.left) as f32, (self.rect.bottom - self.rect.top) as f32)
            .filter(|&b| self.track.as_ref().is_some_and(|t| draw::enabled(t, b)))
    }

    fn set_hover(&mut self, b: Option<Button>) {
        if b != self.hover {
            self.hover = b;
            self.paint();
        }
    }
}

/// Light glass with dark text over a bright backdrop, with the Dock's own two limits.
fn wants_light(now: bool, luma: f32) -> bool {
    if now { luma >= 0.46 } else { luma > 0.58 }
}

unsafe extern "system" fn dock_moved(_: HWINEVENTHOOK, _: u32, _: HWND, object: i32, _: i32, _: u32, _: u32) {
    // (the caret and the pointer move too)
    if object == OBJID_WINDOW.0 {
        with(App::follow_dock);
    }
}

unsafe extern "system" fn proc(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    let x = lp.0 as i16 as i32;
    match msg {
        WM_TIMER => with(App::tick),
        WM_TRACK => {
            let t = TRACK.lock().unwrap_or_else(|p| p.into_inner()).clone();
            with(|a| a.new_track(t));
        }
        WM_MOUSEMOVE => with(|a| a.pointer_at(x)),
        WM_MOUSELEAVE => with(|a| {
            a.pointer = false;
            a.set_hover(None);
        }),
        WM_LBUTTONUP => with(|a| {
            if let Some(b) = a.button(x) {
                let _ = a.media.send(Msg::Press(b));
            }
        }),
        WM_RBUTTONUP => menu(hwnd),
        WM_MOUSEACTIVATE => return LRESULT(MA_NOACTIVATE as isize),
        WM_DESTROY => {
            rf_glass::detach(hwnd.0 as isize);
            unsafe { PostQuitMessage(0) };
        }
        _ => return unsafe { DefWindowProcW(hwnd, msg, wp, lp) },
    }
    LRESULT(0)
}

/// The right click's menu. The app is not borrowed while it is open: its messages go on.
fn menu(hwnd: HWND) {
    let french = APP.with(|a| a.borrow().as_ref().is_some_and(|a| a.look.french));
    let on = autostart();
    unsafe {
        let Ok(m) = CreatePopupMenu() else { return };
        let (start, quit) = if french { (w!("Démarrer avec Windows"), w!("Quitter")) } else { (w!("Start with Windows"), w!("Quit")) };
        let _ = AppendMenuW(m, if on { MF_CHECKED } else { MF_UNCHECKED }, 1, start);
        let _ = AppendMenuW(m, MF_STRING, 2, quit);
        let mut at = POINT::default();
        let _ = GetCursorPos(&mut at);
        // (without this a click elsewhere does not close the menu)
        let _ = SetForegroundWindow(hwnd);
        let choice = TrackPopupMenu(m, TPM_RETURNCMD | TPM_NONOTIFY | TPM_BOTTOMALIGN, at.x, at.y, None, hwnd, None);
        let _ = DestroyMenu(m);
        match choice.0 {
            1 => {
                let _ = set_autostart(!on);
            }
            2 => {
                let _ = DestroyWindow(hwnd);
            }
            _ => {}
        }
    }
}

fn autostart() -> bool {
    unsafe { RegGetValueW(HKEY_CURRENT_USER, RUN, RUN_NAME, RRF_RT_REG_SZ, None, None, None) }.is_ok()
}

fn set_autostart(on: bool) -> Result<()> {
    unsafe {
        if !on {
            let gone = RegDeleteKeyValueW(HKEY_CURRENT_USER, RUN, RUN_NAME);
            return if gone == ERROR_FILE_NOT_FOUND { Ok(()) } else { gone.ok() };
        }
        let exe = std::env::current_exe().unwrap_or_default();
        let line = HSTRING::from(format!("\"{}\"", exe.display()));
        let bytes = (line.len() as u32 + 1) * 2;
        RegSetKeyValueW(HKEY_CURRENT_USER, RUN, RUN_NAME, REG_SZ.0, Some(line.as_ptr().cast()), bytes).ok()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_text_does_not_flicker_between_the_two_limits() {
        assert!(!wants_light(false, 0.5));
        assert!(wants_light(true, 0.5));
        assert!(wants_light(false, 0.6) && !wants_light(true, 0.4));
    }
}
