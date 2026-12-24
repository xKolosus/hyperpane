//! What both kinds of page have in common: the child windows that hold the engine's view, its
//! place, the keyboard, its events and the locks that are the same for all pages.

use crate::Failure;
use hyperpane::platform::Ctx;
use hyperpane::widgets::{Id, Key, Mods, Ui};
use std::cell::{Cell, RefCell};
use std::collections::VecDeque;
use std::path::Path;
use std::rc::Rc;
use std::time::{Duration, Instant};
use webview2_com::Microsoft::Web::WebView2::Win32::*;
use webview2_com::*;
use windows::core::{w, Error, Interface, Result, HRESULT, HSTRING, PCWSTR, PWSTR};
use windows::Win32::Foundation::{ERROR_FILE_NOT_FOUND, E_FAIL, E_NOINTERFACE, HWND as WebHwnd, RECT as WebRect};
use windows::Win32::System::Com::{CoInitializeEx, CoTaskMemFree, COINIT_APARTMENTTHREADED};
use windows_sys::Win32::Foundation::{HWND, LPARAM, LRESULT, WPARAM};
use windows_sys::Win32::UI::Input::KeyboardAndMouse::*;
use windows_sys::Win32::UI::WindowsAndMessaging::*;

/// The longest a loaded page is waited for to paint before it is shown anyway (an empty page
/// never paints).
const PAINT_WAIT: Duration = Duration::from_millis(300);

/// Events kept for the app; further refused addresses are dropped.
const MAX_WAITING: usize = 256;

/// Sent to the page's outer window. What starts, ends or refocuses goes this way, a message
/// later: a page is opened and dropped while the app's window handles a message, and it must
/// not be called again from inside that.
const WM_TAKE_FOCUS: u32 = WM_APP + 1;
const WM_START: u32 = WM_APP + 2;
const WM_END: u32 = WM_APP + 3;
/// For the kinds of page themselves ([`Page::message`]).
pub(crate) const WM_PAGE: u32 = WM_APP + 4;

/// What every kind of page tells the app.
pub(crate) enum Common {
    Shown(Duration),
    Failed(Failure),
    Key(Key, Mods),
}

pub(crate) trait Event: From<Common> + 'static {
    /// May be dropped when too many wait.
    fn is_refused(&self) -> bool;
    /// Makes an `earlier` event that still waits pointless.
    fn replaces(&self, earlier: &Self) -> bool;
}

/// One kind of page. `Self` is kept by its outer window until `WM_END`.
pub(crate) trait Page: Sized + 'static {
    type Event: Event;
    /// The window class, one for each kind.
    const CLASS: &'static str;
    /// The oldest WebView2 it runs with.
    const NEEDS: &'static str;
    fn view(&self) -> &View<Self::Event>;
    fn start(self: &Rc<Self>) -> Result<()>;
    /// The page is gone; the engine was told to close.
    fn ended(&self);
    /// Locks a new view down and says what it opens first. Not done: no page.
    fn ready(self: &Rc<Self>, env: &ICoreWebView2Environment, c: &ICoreWebView2Controller) -> Result<()>;
    fn go_first(self: &Rc<Self>, web: &ICoreWebView2) -> Result<()>;
    /// The engine did not start. True: the page tries again by itself.
    fn try_again(self: &Rc<Self>, _why: HRESULT) -> bool {
        false
    }
    /// The engine did not start or has ended, and the app was told.
    fn broken(&self) {}
    fn message(self: &Rc<Self>, _m: u32, _w: WPARAM) {}
}

/// Who has the keyboard. The engine says that the page got it some time after it was asked.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Keyboard {
    Window,
    Asked,
    Page,
    /// Asked for, and taken back before the page got it.
    TakenBack,
}

impl Keyboard {
    /// The page is not to have it (any more). Whether to give it to the window now.
    fn take_back(&mut self) -> bool {
        let had = matches!(self, Self::Asked | Self::Page);
        *self = match self {
            Self::Asked | Self::TakenBack => Self::TakenBack,
            _ => Self::Window,
        };
        had
    }
    /// The page got it. Whether to give it to the window now.
    fn got(&mut self) -> bool {
        let too_late = *self == Self::TakenBack;
        *self = if too_late { Self::Window } else { Self::Page };
        too_late
    }
}

pub(crate) struct View<E> {
    pub(crate) window: HWND,
    pub(crate) clip: HWND,
    host_window: HWND,
    timer: usize,
    pub(crate) dark: bool,
    keys: fn(Key, Mods) -> bool,
    events: RefCell<VecDeque<E>>,
    env: RefCell<Option<ICoreWebView2Environment>>,
    controller: RefCell<Option<ICoreWebView2Controller>>,
    /// Counts the engine's starts: what an earlier one still answers is not wanted.
    run: Cell<u32>,
    pub(crate) painted: Cell<bool>,
    /// Keeps a painted page out of sight: what is in it is not what the person asked for.
    pub(crate) covered: Cell<bool>,
    opened_at: Cell<Instant>,
    pub(crate) parsed_at: Cell<Option<Instant>>,
    keyboard: Cell<Keyboard>,
    pub(crate) closed: Cell<bool>,
    /// The page's size and position in device pixels: clip window, then the page inside it.
    at: Cell<[i32; 8]>,
    scale: Cell<f32>,
    on: Cell<bool>,
}

/// Makes the windows and a page in them; the outer one keeps it until it is gone (`WM_END`).
pub(crate) fn open<P: Page>(ctx: &Ctx, timer: usize, dark: bool, keys: fn(Key, Mods) -> bool, make: impl FnOnce(View<P::Event>) -> P) -> Rc<P> {
    let clip = child::<P>(ctx.hwnd());
    let page = Rc::new(make(View {
        window: ctx.hwnd(),
        clip,
        host_window: child::<P>(clip),
        timer,
        dark,
        keys,
        events: RefCell::default(),
        env: RefCell::default(),
        controller: RefCell::default(),
        run: Cell::new(0),
        painted: Cell::new(false),
        covered: Cell::new(false),
        opened_at: Cell::new(Instant::now()),
        parsed_at: Cell::new(None),
        keyboard: Cell::new(Keyboard::Window),
        closed: Cell::new(false),
        at: Cell::new([0, 0, 0, 0, 0, 0, 800, 600]),
        scale: Cell::new(ctx.scale),
        on: Cell::new(false),
    }));
    unsafe {
        SetWindowLongPtrW(clip, GWLP_USERDATA, Rc::into_raw(page.clone()) as isize);
        PostMessageW(clip, WM_START, 0, 0);
    }
    page
}

impl<E: Event> View<E> {
    pub(crate) fn tell(&self, e: E) {
        let mut events = self.events.borrow_mut();
        // A page that asks or changes its title without end must not fill the memory or the
        // window's queue.
        if e.is_refused() && events.len() >= MAX_WAITING {
            return;
        }
        events.retain(|old| !e.replaces(old));
        let first = events.is_empty();
        events.push_back(e);
        if first {
            unsafe { PostMessageW(self.window, WM_TIMER, self.timer, 0) };
        }
    }
    pub(crate) fn take_events(&self) -> Vec<E> {
        self.events.borrow_mut().drain(..).collect()
    }
    /// Gives the window the keyboard back.
    fn focus_window(&self) {
        unsafe { PostMessageW(self.clip, WM_TAKE_FOCUS, 0, 0) };
    }
    /// The keyboard goes back to the window, also when the page was only asked to take it.
    fn take_back(&self) {
        let mut k = self.keyboard.get();
        if k.take_back() {
            self.focus_window();
        }
        self.keyboard.set(k);
    }
    pub(crate) fn controller(&self) -> Option<ICoreWebView2Controller> {
        self.controller.borrow().clone()
    }
    pub(crate) fn web(&self) -> Option<ICoreWebView2> {
        self.controller().and_then(|c| unsafe { c.CoreWebView2() }.ok())
    }
    fn fail(&self, what: impl Into<Failure>) {
        if !self.closed.get() {
            self.painted.set(false);
            self.sync();
            self.take_back();
            self.tell(Common::Failed(what.into()).into());
        }
    }
    /// Puts the windows where `at` says. Until the page has painted its clip window has no
    /// size: the engine paints, nobody sees it half done.
    pub(crate) fn sync(&self) {
        let [x, y, w, h, px, py, pw, ph] = self.at.get();
        let show = self.on.get() && self.painted.get() && !self.covered.get() && w > 0 && h > 0;
        unsafe {
            let f = SWP_NOZORDER | SWP_NOACTIVATE | SWP_NOCOPYBITS;
            SetWindowPos(self.host_window, std::ptr::null_mut(), px, py, pw, ph, f);
            let (w, h) = if show { (w, h) } else { (0, 0) };
            SetWindowPos(self.clip, std::ptr::null_mut(), x, y, w, h, f);
        }
        // A page that still loads may keep what it was asked to take.
        let k = self.keyboard.get();
        if show && k == Keyboard::TakenBack {
            self.keyboard.set(Keyboard::Window);
        } else if !show && (k == Keyboard::Page || !self.on.get() || self.covered.get()) {
            self.take_back();
        }
    }
    fn size(&self) -> Result<()> {
        let Some(c) = self.controller() else { return Ok(()) };
        let [.., pw, ph] = self.at.get();
        unsafe {
            c.cast::<ICoreWebView2Controller3>()?.SetRasterizationScale(self.scale.get() as f64)?;
            c.SetBounds(WebRect { left: 0, top: 0, right: pw, bottom: ph })
        }
    }
    pub(crate) fn is_on(&self) -> bool {
        self.on.get()
    }
    /// True: it was hidden and is not any more, or the other way round.
    pub(crate) fn place(&self, ui: &Ui, node: Id, ctx: &Ctx, zoom: f32, on: bool) -> bool {
        let mut at = self.at.get();
        let (r, v) = (ui.nodes[node].rect, ui.nodes[node].vis);
        if on && r.w > 0.0 && r.h > 0.0 {
            let px = |a: f32| (a * ctx.scale).round() as i32;
            let (l, t) = (px(v.x), px(v.y));
            at = [l, t, px(v.right()) - l, px(v.bottom()) - t, px(r.x) - l, px(r.y) - t, px(r.right()) - px(r.x), px(r.bottom()) - px(r.y)];
        }
        let scale = ctx.scale * zoom;
        let old = self.at.replace(at);
        let resized = old[6..] != at[6..] || self.scale.replace(scale) != scale;
        let turned = self.on.replace(on) != on;
        if turned || old != at {
            self.sync();
        }
        if resized {
            let _ = self.size();
        }
        turned
    }
    pub(crate) fn focus(&self) {
        if let Some(c) = self.controller() {
            if self.keyboard.get() != Keyboard::Page {
                self.keyboard.set(Keyboard::Asked);
            }
            if unsafe { c.MoveFocus(COREWEBVIEW2_MOVE_FOCUS_REASON_PROGRAMMATIC) }.is_err() && self.keyboard.get() == Keyboard::Asked {
                self.keyboard.set(Keyboard::Window);
            }
        }
    }
    pub(crate) fn processes(&self) -> Vec<u32> {
        let mut out = Vec::new();
        let env = self.env.borrow().clone();
        if let Some(env) = env {
            let _: Result<()> = (|| unsafe {
                let list = env.cast::<ICoreWebView2Environment8>()?.GetProcessInfos()?;
                let mut n = 0;
                list.Count(&mut n)?;
                for i in 0..n {
                    let mut pid = 0;
                    list.GetValueAtIndex(i)?.ProcessId(&mut pid)?;
                    out.push(pid as u32);
                }
                Ok(())
            })();
        }
        out
    }
    pub(crate) fn run_script(&self, script: &str, then: impl FnOnce(String) + 'static) {
        if let Some(web) = self.web() {
            unsafe {
                let done = ExecuteScriptCompletedHandler::create(Box::new(move |_, out| {
                    then(out);
                    Ok(())
                }));
                let _ = web.ExecuteScript(&HSTRING::from(script), &done);
            }
        }
    }
    /// The page is not wanted any more: hides it now, ends it a message later.
    pub(crate) fn drop_page(&self) {
        self.closed.set(true);
        self.on.set(false);
        self.sync();
        unsafe { PostMessageW(self.clip, WM_END, 0, 0) };
    }
    /// Closes the engine; the windows stay.
    pub(crate) fn stop(&self) {
        self.run.set(self.run.get() + 1);
        self.painted.set(false);
        self.covered.set(false);
        self.parsed_at.set(None);
        self.sync();
        let c = self.controller.borrow_mut().take();
        if let Some(c) = c {
            unsafe {
                let _ = c.Close();
            }
        }
        self.env.borrow_mut().take();
    }
    fn alive(&self, run: u32) -> bool {
        !self.closed.get() && self.run.get() == run
    }
}

/// Tells the app why there is no page.
pub(crate) fn fail<P: Page>(page: &P, why: impl Into<Failure>) {
    page.view().fail(why);
    page.broken();
}

unsafe extern "system" fn child_proc<P: Page>(h: HWND, m: u32, w: WPARAM, l: LPARAM) -> LRESULT {
    let kept = GetWindowLongPtrW(h, GWLP_USERDATA) as *const P;
    match m {
        WM_ERASEBKGND => return 1,
        WM_TAKE_FOCUS => {
            SetFocus(GetParent(h));
            return 0;
        }
        WM_START | WM_PAGE | WM_TIMER if !kept.is_null() => {
            Rc::increment_strong_count(kept);
            let page = Rc::from_raw(kept);
            if page.view().closed.get() {
                return 0;
            }
            if m != WM_START {
                page.message(m, w);
            } else if let Err(e) = page.start() {
                fail(&*page, not_started(P::NEEDS, &e));
            }
            return 0;
        }
        WM_END if !kept.is_null() => {
            SetWindowLongPtrW(h, GWLP_USERDATA, 0);
            let page = Rc::from_raw(kept);
            // The engine's handlers hold `page`: letting go of it here breaks the circle.
            page.view().stop();
            page.ended();
            DestroyWindow(h);
            return 0;
        }
        _ => {}
    }
    DefWindowProcW(h, m, w, l)
}

fn child<P: Page>(parent: HWND) -> HWND {
    unsafe {
        let class: Vec<u16> = P::CLASS.encode_utf16().chain([0]).collect();
        let wc = WNDCLASSW { lpfnWndProc: Some(child_proc::<P>), lpszClassName: class.as_ptr(), ..std::mem::zeroed() };
        // Fails when it is already there, which is fine.
        RegisterClassW(&wc);
        let style = WS_CHILD | WS_CLIPCHILDREN | WS_CLIPSIBLINGS | WS_VISIBLE;
        CreateWindowExW(WS_EX_NOPARENTNOTIFY, class.as_ptr(), std::ptr::null(), style, 0, 0, 0, 0, parent, std::ptr::null_mut(), std::ptr::null_mut(), std::ptr::null())
    }
}

pub(crate) fn take(p: PWSTR) -> String {
    if p.is_null() {
        return String::new();
    }
    unsafe {
        let s = p.to_string().unwrap_or_default();
        CoTaskMemFree(Some(p.0 as *const _));
        s
    }
}

/// What is wrong when the engine does not start or lacks something.
pub(crate) fn not_started(needs: &'static str, e: &Error) -> Failure {
    let mut found = PWSTR::null();
    let asked = unsafe { GetAvailableCoreWebView2BrowserVersionString(PCWSTR::null(), &mut found) };
    let (found, not_found) = (take(found), ERROR_FILE_NOT_FOUND.to_hresult());
    match asked {
        Err(a) if a.code() == not_found => Failure::NoEngine,
        Ok(()) if found.is_empty() => Failure::NoEngine,
        Ok(()) if e.code() == not_found => Failure::BrokenEngine { found },
        Ok(()) if older(&found, needs) || e.code() == E_NOINTERFACE => Failure::OldEngine { found, needs },
        _ => Failure::Other(format!("the web engine did not start: {e}")),
    }
}

fn version_of(env: &ICoreWebView2Environment) -> Result<String> {
    let mut found = PWSTR::null();
    unsafe { env.BrowserVersionString(&mut found)? };
    Ok(take(found))
}

/// Compares versions such as `141.0.3537.71` or `141.0.3537.71 beta`.
fn older(found: &str, needs: &str) -> bool {
    let parts = |v: &str| -> Vec<u32> { v.split(' ').next().unwrap_or("").split('.').map(|n| n.parse().unwrap_or(0)).collect() };
    parts(found) < parts(needs)
}

/// Starts the engine with these switches and makes a view in it, in private mode.
pub(crate) fn start_engine<P: Page>(page: &Rc<P>, folder: &Path, switches: &str) -> Result<()> {
    let v = page.view();
    v.opened_at.set(Instant::now());
    let run = v.run.get();
    unsafe {
        // Already set up on this thread is fine.
        let _ = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
        let options = CoreWebView2EnvironmentOptions::default();
        // Only tells WebView2 what this was made for: an older one starts all the same.
        options.set_target_compatible_browser_version(P::NEEDS.into());
        options.set_additional_browser_arguments(switches.into());
        // Crash reports stay on the PC.
        options.set_is_custom_crash_reporting_enabled(true);
        options.set_enable_tracking_prevention(false);
        options.set_scroll_bar_style(COREWEBVIEW2_SCROLLBAR_STYLE_FLUENT_OVERLAY);
        let options: ICoreWebView2EnvironmentOptions = options.into();
        let p = page.clone();
        let done = CreateCoreWebView2EnvironmentCompletedHandler::create(Box::new(move |hr, env| {
            if !p.view().alive(run) {
                return Ok(());
            }
            let Some(env) = env else {
                let e = hr.err().unwrap_or_else(|| E_FAIL.into());
                if !p.try_again(e.code()) {
                    fail(&*p, not_started(P::NEEDS, &e));
                }
                return Ok(());
            };
            // Before there is a page: an old one takes some of the locks without a word and does
            // not know them.
            let found = version_of(&env).unwrap_or_default();
            if older(&found, P::NEEDS) {
                fail(&*p, Failure::OldEngine { found, needs: P::NEEDS });
                return Ok(());
            }
            *p.view().env.borrow_mut() = Some(env.clone());
            if let Err(e) = make_controller(&p, &env, run) {
                if !p.try_again(e.code()) {
                    fail(&*p, not_started(P::NEEDS, &e));
                }
            }
            Ok(())
        }));
        CreateCoreWebView2EnvironmentWithOptions(PCWSTR::null(), &HSTRING::from(folder.as_os_str()), &options, &done).or_else(|e| if page.try_again(e.code()) { Ok(()) } else { Err(e) })
    }
}

fn make_controller<P: Page>(page: &Rc<P>, env: &ICoreWebView2Environment, run: u32) -> Result<()> {
    unsafe {
        let env10: ICoreWebView2Environment10 = env.cast()?;
        let o = env10.CreateCoreWebView2ControllerOptions()?;
        o.SetIsInPrivateModeEnabled(true)?;
        let (p, env) = (page.clone(), env.clone());
        let made = CreateCoreWebView2ControllerCompletedHandler::create(Box::new(move |hr, c| {
            let v = p.view();
            let Some(c) = c else {
                let why = hr.err().map_or(HRESULT(0), |e| e.code());
                if v.alive(run) && !p.try_again(why) {
                    fail(&*p, format!("the page could not be made: {why:?}"));
                }
                return Ok(());
            };
            if !v.alive(run) {
                return c.Close();
            }
            if let Err(e) = lock_all(&p, &c).and_then(|()| p.ready(&env, &c)) {
                // Never a page with half its locks on.
                let _ = c.Close();
                fail(&*p, not_started(P::NEEDS, &e));
                return Ok(());
            }
            *v.controller.borrow_mut() = Some(c.clone());
            let ready = v.size().and_then(|()| {
                c.SetIsVisible(true)?;
                p.go_first(&c.CoreWebView2()?)
            });
            if let Err(e) = ready {
                fail(&*p, e.to_string());
            }
            Ok(())
        }));
        env10.CreateCoreWebView2ControllerWithOptions(WebHwnd(page.view().host_window), &o, &made)
    }
}

/// The locks and the wiring that every page has.
fn lock_all<P: Page>(page: &Rc<P>, c: &ICoreWebView2Controller) -> Result<()> {
    let t = &mut 0i64;
    unsafe {
        let web = c.CoreWebView2()?;
        c.cast::<ICoreWebView2Controller3>()?.SetShouldDetectMonitorScaleChanges(false)?;
        let scheme = if page.view().dark { COREWEBVIEW2_PREFERRED_COLOR_SCHEME_DARK } else { COREWEBVIEW2_PREFERRED_COLOR_SCHEME_LIGHT };
        web.cast::<ICoreWebView2_13>()?.Profile()?.SetPreferredColorScheme(scheme)?;

        let set: ICoreWebView2Settings9 = web.Settings()?.cast()?;
        set.SetIsStatusBarEnabled(false)?;
        set.SetAreDevToolsEnabled(false)?;
        set.SetAreDefaultContextMenusEnabled(false)?;
        set.SetAreHostObjectsAllowed(false)?;
        set.SetIsWebMessageEnabled(false)?;
        set.SetAreDefaultScriptDialogsEnabled(false)?;
        set.SetIsBuiltInErrorPageEnabled(false)?;
        set.SetAreBrowserAcceleratorKeysEnabled(false)?;
        set.SetIsGeneralAutofillEnabled(false)?;
        set.SetIsPasswordAutosaveEnabled(false)?;
        set.SetIsSwipeNavigationEnabled(false)?;

        web.add_PermissionRequested(&PermissionRequestedEventHandler::create(Box::new(|_, a| match a {
            Some(a) => a.SetState(COREWEBVIEW2_PERMISSION_STATE_DENY),
            None => Ok(()),
        })), t)?;
        web.cast::<ICoreWebView2_4>()?.add_DownloadStarting(&DownloadStartingEventHandler::create(Box::new(|_, a| {
            if let Some(a) = a {
                a.SetCancel(true)?;
                a.SetHandled(true)?;
            }
            Ok(())
        })), t)?;
        web.cast::<ICoreWebView2_18>()?.add_LaunchingExternalUriScheme(&LaunchingExternalUriSchemeEventHandler::create(Box::new(|_, a| match a {
            Some(a) => a.SetCancel(true),
            None => Ok(()),
        })), t)?;

        let s = page.clone();
        web.cast::<ICoreWebView2_2>()?.add_DOMContentLoaded(&DOMContentLoadedEventHandler::create(Box::new(move |web, _| {
            if let Some(web) = web.filter(|_| s.view().parsed_at.get().is_none()) {
                s.view().parsed_at.set(Some(Instant::now()));
                show_when_painted(&s, &web);
            }
            Ok(())
        })), t)?;
        let s = page.clone();
        web.add_ProcessFailed(&ProcessFailedEventHandler::create(Box::new(move |_, a| {
            let mut kind = COREWEBVIEW2_PROCESS_FAILED_KIND::default();
            if let Some(a) = a {
                a.ProcessFailedKind(&mut kind)?;
            }
            if [COREWEBVIEW2_PROCESS_FAILED_KIND_BROWSER_PROCESS_EXITED, COREWEBVIEW2_PROCESS_FAILED_KIND_RENDER_PROCESS_EXITED].contains(&kind) {
                fail(&*s, "the page stopped working".to_string());
            }
            Ok(())
        })), t)?;

        let s = page.clone();
        c.add_GotFocus(&FocusChangedEventHandler::create(Box::new(move |_, _| {
            let v = s.view();
            let mut k = v.keyboard.get();
            if k.got() {
                v.focus_window();
            }
            v.keyboard.set(k);
            Ok(())
        })), t)?;
        let s = page.clone();
        c.add_LostFocus(&FocusChangedEventHandler::create(Box::new(move |_, _| {
            if s.view().keyboard.get() == Keyboard::Page {
                s.view().keyboard.set(Keyboard::Window);
            }
            Ok(())
        })), t)?;
        // Tab past the page's last field: back to the window.
        let s = page.clone();
        c.add_MoveFocusRequested(&MoveFocusRequestedEventHandler::create(Box::new(move |_, a| {
            if let Some(a) = a {
                a.SetHandled(true)?;
            }
            s.view().focus_window();
            Ok(())
        })), t)?;
        let s = page.clone();
        c.add_AcceleratorKeyPressed(&AcceleratorKeyPressedEventHandler::create(Box::new(move |_, a| {
            let Some(a) = a else { return Ok(()) };
            let (mut vk, mut kind) = (0u32, COREWEBVIEW2_KEY_EVENT_KIND::default());
            a.VirtualKey(&mut vk)?;
            a.KeyEventKind(&mut kind)?;
            if ![COREWEBVIEW2_KEY_EVENT_KIND_KEY_DOWN, COREWEBVIEW2_KEY_EVENT_KIND_SYSTEM_KEY_DOWN].contains(&kind) {
                return Ok(());
            }
            let down = |k: VIRTUAL_KEY| GetKeyState(k as i32) < 0;
            let mods = Mods { shift: down(VK_SHIFT), ctrl: down(VK_CONTROL), alt: down(VK_MENU) };
            if vk == VK_F4 as u32 && mods.alt {
                a.SetHandled(true)?;
                PostMessageW(s.view().window, WM_SYSCOMMAND, SC_CLOSE as usize, 0);
            } else if let Some(key) = key_of(vk, mods).filter(|&k| (s.view().keys)(k, mods)) {
                a.SetHandled(true)?;
                s.view().focus_window();
                s.view().tell(Common::Key(key, mods).into());
            }
            Ok(())
        })), t)?;
    }
    Ok(())
}

/// Asks the page whether it has painted, again until it has, then shows it.
fn show_when_painted<P: Page>(page: &Rc<P>, web: &ICoreWebView2) {
    let (s, again, run, parsed) = (page.clone(), web.clone(), page.view().run.get(), page.view().parsed_at.get());
    let done = CallDevToolsProtocolMethodCompletedHandler::create(Box::new(move |_, out| {
        let v = s.view();
        // Another page came since: it is asked itself.
        if !v.alive(run) || v.parsed_at.get() != parsed {
            return Ok(());
        }
        if v.covered.get() {
            // Not this page: the next one that loads.
            v.parsed_at.set(None);
            return Ok(());
        }
        let waited = parsed.is_some_and(|t| t.elapsed() > PAINT_WAIT);
        if out.contains("\"value\":true") || waited {
            v.painted.set(true);
            v.sync();
            v.tell(Common::Shown(v.opened_at.get().elapsed()).into());
        } else {
            show_when_painted(&s, &again);
        }
        Ok(())
    }));
    // Not `ExecuteScript`: that counts as a click of the person, and the page may then open a
    // window as if it had been clicked.
    unsafe {
        if web.CallDevToolsProtocolMethod(w!("Runtime.evaluate"), w!("{\"expression\":\"performance.getEntriesByType('paint').length>0\"}"), &done).is_err() {
            page.view().painted.set(true);
            page.view().sync();
        }
    }
}

fn key_of(vk: u32, mods: Mods) -> Option<Key> {
    Some(match vk as u16 {
        // Alone they move the caret or scroll: the page's own.
        VK_LEFT if mods.ctrl || mods.alt => Key::Left,
        VK_RIGHT if mods.ctrl || mods.alt => Key::Right,
        VK_ESCAPE => Key::Escape,
        VK_F4 => Key::F4,
        v @ VK_F1..=VK_F24 => Key::F((v - VK_F1 + 1) as u8),
        0x41 => Key::A,
        0x43 => Key::C,
        0x56 => Key::V,
        0x58 => Key::X,
        0x59 => Key::Y,
        0x5A => Key::Z,
        v @ 0x42..=0x57 => Key::Letter(v as u8 as char),
        v @ 0x30..=0x39 => Key::Digit((v - 0x30) as u8),
        VK_OEM_PLUS => Key::Punct('='),
        VK_OEM_MINUS => Key::Punct('-'),
        VK_OEM_COMMA => Key::Punct(','),
        VK_OEM_PERIOD => Key::Punct('.'),
        VK_OEM_2 => Key::Punct('/'),
        _ => return None,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn arrows_are_offered_with_ctrl_or_alt_only() {
        let alt = Mods { alt: true, ..Mods::NONE };
        assert_eq!((key_of(VK_LEFT as u32, alt), key_of(VK_RIGHT as u32, Mods::CTRL)), (Some(Key::Left), Some(Key::Right)));
        assert_eq!((key_of(VK_LEFT as u32, Mods::NONE), key_of(VK_RIGHT as u32, Mods::NONE)), (None, None));
    }

    #[test]
    fn a_page_that_ends_gives_the_keyboard_back_even_if_it_gets_it_later() {
        // It had it.
        let mut k = Keyboard::Page;
        assert!(k.take_back() && k == Keyboard::Window);
        // It was asked, ended, and the engine's answer came after: given back once more.
        let mut k = Keyboard::Asked;
        assert!(k.take_back() && !k.take_back());
        assert!(k.got() && k == Keyboard::Window);
        // The next time it is asked or clicked, it keeps it.
        assert!(!k.got() && k == Keyboard::Page);
        // It never had it: the window's focus is left alone.
        assert!(!Keyboard::Window.take_back());
    }

    #[test]
    fn versions_are_numbers() {
        for (a, b) in [("99.0.1.1", "125.0.2535.41"), ("125.0.2535.9", "125.0.2535.41"), ("141.0.3537.71 beta", "145.0.3800.47")] {
            assert!(older(a, b) && !older(b, a), "{a} {b}");
        }
        assert!(!older("125.0.2535.41", "125.0.2535.41"));
    }

    /// The PC needs a WebView2 for this, as for the other tests.
    #[test]
    fn an_old_engine_is_not_a_missing_one() {
        let future = "999.0.0.0";
        let said: Rc<RefCell<Option<String>>> = Rc::default();
        let s = said.clone();
        let folder = std::env::temp_dir().join("hyperpane-web-version");
        unsafe {
            let _ = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
            let options = CoreWebView2EnvironmentOptions::default();
            options.set_target_compatible_browser_version(future.into());
            let options: ICoreWebView2EnvironmentOptions = options.into();
            let done = CreateCoreWebView2EnvironmentCompletedHandler::create(Box::new(move |hr, env| {
                *s.borrow_mut() = Some(match env {
                    Some(env) => version_of(&env)?,
                    None => format!("{hr:?}"),
                });
                Ok(())
            }));
            CreateCoreWebView2EnvironmentWithOptions(PCWSTR::null(), &HSTRING::from(folder.as_os_str()), &options, &done).unwrap();
            let start = Instant::now();
            while said.borrow().is_none() && start.elapsed() < Duration::from_secs(10) {
                let mut m = std::mem::zeroed();
                while PeekMessageW(&mut m, std::ptr::null_mut(), 0, 0, PM_REMOVE) != 0 {
                    DispatchMessageW(&m);
                }
                std::thread::sleep(Duration::from_millis(5));
            }
        }
        // It starts though more was asked for, so the version is looked at here.
        let found = said.take().expect("an answer");
        assert!(older(&found, future) && !older(&found, "100.0.0.0"), "{found}");
        let e = Error::from(E_FAIL);
        assert_eq!(not_started(future, &e), Failure::OldEngine { found: found.clone(), needs: future });
        assert_eq!(not_started("100.0.0.0", &ERROR_FILE_NOT_FOUND.to_hresult().into()), Failure::BrokenEngine { found });
        assert!(matches!(not_started("100.0.0.0", &e), Failure::Other(_)));
    }
}
