//! A web page inside a Hyperpane window, for apps that must show HTML someone else made (a
//! report, an interactive artifact). It is run by the engine Windows already has (WebView2),
//! in its own processes. Hyperpane itself draws nothing with it and does not depend on it.
//!
//! The page gets everything it asks for from the app ([`Host`]) and nothing from the network.
//! Links, new windows, downloads, permissions and dialogs are refused.
//!
//! The engine starts with [`WebPage::open`] and ends when the page is dropped: an app without an
//! open page has none of it in memory.
//!
//! The page is a child window over the node that holds its place: call [`WebPage::place`] from
//! [`hyperpane::platform::App::placed`]. It lies above everything the window draws, so hide it
//! (`on: false`) while a menu or a dialog is open over it.
#![cfg(windows)]

use hyperpane::platform::Ctx;
use hyperpane::widgets::{Id, Key, Mods, Ui};
use std::cell::{Cell, RefCell};
use std::collections::VecDeque;
use std::path::PathBuf;
use std::rc::Rc;
use std::sync::atomic::{AtomicU32, Ordering};
use std::time::{Duration, Instant};
use webview2_com::Microsoft::Web::WebView2::Win32::*;
use webview2_com::*;
use windows::core::{w, Interface, Result, BOOL, HSTRING, PCWSTR, PWSTR};
use windows::Win32::Foundation::{HWND as WebHwnd, RECT as WebRect};
use windows::Win32::System::Com::{CoInitializeEx, CoTaskMemFree, IStream, COINIT_APARTMENTTHREADED};
use windows_sys::Win32::Foundation::{HWND, LPARAM, LRESULT, WPARAM};
use windows_sys::Win32::UI::Input::KeyboardAndMouse::*;
use windows_sys::Win32::UI::WindowsAndMessaging::*;

#[link(name = "shlwapi")]
extern "system" {
    fn SHCreateMemStream(p: *const u8, n: u32) -> *mut core::ffi::c_void;
}

/// The longest a loaded page is waited for to paint before it is shown anyway (an empty page
/// never paints).
const PAINT_WAIT: Duration = Duration::from_millis(300);

/// The engine cannot reach the network even where the request filter does not look: every
/// address is sent to a proxy that does not exist, names are not looked up, and WebRTC may
/// not go around the proxy.
const NO_NETWORK: &str = "--proxy-server=http://127.0.0.1:1 --proxy-bypass-list=<-loopback> --host-resolver-rules=\"MAP * ~NOTFOUND\" \
--force-webrtc-ip-handling-policy=disable_non_proxied_udp --webrtc-ip-handling-policy=disable_non_proxied_udp \
--disable-background-networking --disable-component-update --disable-domain-reliability --disable-sync --no-pings --dns-prefetch-disable";

/// Sent with every answer: only the page's own address, and what it carries inside itself.
#[cfg(not(feature = "test-without-policy"))]
const POLICY: &str = "default-src 'self' 'unsafe-inline' 'unsafe-eval' data: blob:; form-action 'none'; base-uri 'self'; webrtc 'block'";
/// The network test runs once like this: the engine's own blocks must hold alone.
#[cfg(feature = "test-without-policy")]
const POLICY: &str = "default-src * 'unsafe-inline' 'unsafe-eval' data: blob:";

/// Events kept for the app; further refused addresses are dropped.
const MAX_WAITING: usize = 256;

/// Sent to the page's outer window. What starts, ends or refocuses goes this way, a message
/// later: a page is opened and dropped while the app's window handles a message, and it must
/// not be called again from inside that.
const WM_TAKE_FOCUS: u32 = WM_APP + 1;
const WM_START: u32 = WM_APP + 2;
const WM_END: u32 = WM_APP + 3;

/// Numbers the pages: none shares an address, so an origin, with another.
static PAGES: AtomicU32 = AtomicU32::new(1);

/// What the app answers a request of the page with.
pub struct Response {
    pub status: i32,
    /// The content type, such as `text/html; charset=utf-8`.
    pub mime: String,
    pub body: Vec<u8>,
}

impl Response {
    pub fn html(body: impl Into<Vec<u8>>) -> Self {
        Self { status: 200, mime: "text/html; charset=utf-8".into(), body: body.into() }
    }
    pub fn not_found() -> Self {
        Self { status: 404, mime: "text/plain".into(), body: Vec::new() }
    }
}

/// Answers the page's requests: the argument is the path as the page wrote it, `/` for the
/// page itself, still percent-encoded and without the query.
pub type Host = Box<dyn FnMut(&str) -> Response>;

pub struct Options {
    /// Where the engine keeps its own files. Pages leave nothing there: they run in private mode.
    pub data: PathBuf,
    /// The timer id the app's `App::timer` is called with when [`WebPage::take_events`] has
    /// something (from 100, not used by the app for anything else).
    pub timer: usize,
    /// Tells pages that adapt that the user prefers dark.
    pub dark: bool,
    /// Keys the app wants even while the page has the keyboard. Only keys that type nothing
    /// come here (F keys, Esc, those with Ctrl or Alt).
    pub keys: fn(Key, Mods) -> bool,
}

#[derive(Debug, Clone, PartialEq)]
pub enum WebEvent {
    /// The page has painted and is on screen: how long after [`WebPage::open`].
    Shown(Duration),
    /// The engine is missing, did not start, or its process ended. Show something else.
    Failed(String),
    /// A key chosen by `Options::keys`; the window has the keyboard again.
    Key(Key, Mods),
    /// The page wanted this address and did not get it. Not a full list: most of what a page
    /// asks for is stopped by its content policy before it gets here, and is not told.
    Refused(String),
    /// The person clicked a link out of the page; it stays where it is. The page chose the
    /// address and may have put anything in it: show it before opening it.
    Link(String),
}

struct Shared {
    window: HWND,
    clip: HWND,
    host_window: HWND,
    options: Options,
    events: RefCell<VecDeque<WebEvent>>,
    env: RefCell<Option<ICoreWebView2Environment>>,
    controller: RefCell<Option<ICoreWebView2Controller>>,
    host: RefCell<Option<Host>>,
    origin: String,
    painted: Cell<bool>,
    opened_at: Instant,
    parsed_at: Cell<Option<Instant>>,
    focused: Cell<bool>,
    closed: Cell<bool>,
    /// The page's size and position in device pixels: clip window, then the page inside it.
    at: Cell<[i32; 8]>,
    scale: Cell<f32>,
    on: Cell<bool>,
}

impl Shared {
    fn tell(&self, e: WebEvent) {
        let mut events = self.events.borrow_mut();
        // A page that asks without end must not fill the memory or the window's queue.
        if matches!(e, WebEvent::Refused(_)) && events.len() >= MAX_WAITING {
            return;
        }
        events.push_back(e);
        if events.len() == 1 {
            unsafe { PostMessageW(self.window, WM_TIMER, self.options.timer, 0) };
        }
    }
    /// Gives the window the keyboard back.
    fn focus_window(&self) {
        unsafe { PostMessageW(self.clip, WM_TAKE_FOCUS, 0, 0) };
    }
    fn went_out(&self, uri: String, clicked: BOOL) {
        let web = uri.starts_with("https://") || uri.starts_with("http://");
        self.tell(if clicked.as_bool() && web { WebEvent::Link(uri) } else { WebEvent::Refused(uri) });
    }
    fn controller(&self) -> Option<ICoreWebView2Controller> {
        self.controller.borrow().clone()
    }
    fn fail(&self, what: impl Into<String>) {
        if !self.closed.get() {
            self.painted.set(false);
            self.sync();
            self.tell(WebEvent::Failed(what.into()));
        }
    }
    /// Puts the windows where `at` says. Until the page has painted its clip window has no
    /// size: the engine paints, nobody sees it half done.
    fn sync(&self) {
        let [x, y, w, h, px, py, pw, ph] = self.at.get();
        let show = self.on.get() && self.painted.get() && w > 0 && h > 0;
        unsafe {
            let f = SWP_NOZORDER | SWP_NOACTIVATE | SWP_NOCOPYBITS;
            SetWindowPos(self.host_window, std::ptr::null_mut(), px, py, pw, ph, f);
            let (w, h) = if show { (w, h) } else { (0, 0) };
            SetWindowPos(self.clip, std::ptr::null_mut(), x, y, w, h, f);
            if !show && self.focused.replace(false) {
                self.focus_window();
            }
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
}

/// An open page. Dropping it ends the page, its scripts and, with the last one, the engine.
pub struct WebPage {
    sh: Rc<Shared>,
}

impl WebPage {
    /// Opens a page that asks `host` for everything it needs, without waiting for it. Failures
    /// come as [`WebEvent::Failed`].
    pub fn open(ctx: &Ctx, options: Options, host: Host) -> Self {
        let clip = child(ctx.hwnd());
        let host_window = child(clip);
        let sh = Rc::new(Shared {
            window: ctx.hwnd(),
            clip,
            host_window,
            options,
            events: Default::default(),
            env: Default::default(),
            controller: Default::default(),
            host: RefCell::new(Some(host)),
            origin: format!("https://p{}.hyperpane.invalid/", PAGES.fetch_add(1, Ordering::Relaxed)),
            painted: Cell::new(false),
            opened_at: Instant::now(),
            parsed_at: Cell::new(None),
            focused: Cell::new(false),
            closed: Cell::new(false),
            at: Cell::new([0, 0, 0, 0, 0, 0, 800, 600]),
            scale: Cell::new(ctx.scale),
            on: Cell::new(false),
        });
        // The outer window keeps `sh` until it is gone (`WM_END`).
        unsafe {
            SetWindowLongPtrW(clip, GWLP_USERDATA, Rc::into_raw(sh.clone()) as isize);
            PostMessageW(clip, WM_START, 0, 0);
        }
        Self { sh }
    }

    /// Puts the page over `node`. `on` false hides it: the node is not shown, or a menu or a
    /// dialog is open over it. `zoom` is the app's own zoom, 1.0 for none.
    pub fn place(&self, ui: &Ui, node: Id, ctx: &Ctx, zoom: f32, on: bool) {
        let sh = &self.sh;
        let mut at = sh.at.get();
        let (r, v) = (ui.nodes[node].rect, ui.nodes[node].vis);
        if on && r.w > 0.0 && r.h > 0.0 {
            let px = |a: f32| (a * ctx.scale).round() as i32;
            let (l, t) = (px(v.x), px(v.y));
            at = [l, t, px(v.right()) - l, px(v.bottom()) - t, px(r.x) - l, px(r.y) - t, px(r.right()) - px(r.x), px(r.bottom()) - px(r.y)];
        }
        let scale = ctx.scale * zoom;
        let old = sh.at.replace(at);
        let resized = old[6..] != at[6..] || sh.scale.replace(scale) != scale;
        if sh.on.replace(on) != on || old != at {
            sh.sync();
        }
        if resized {
            let _ = sh.size();
        }
    }

    /// Gives the page the keyboard.
    pub fn focus(&self) {
        if let Some(c) = self.sh.controller() {
            unsafe {
                let _ = c.MoveFocus(COREWEBVIEW2_MOVE_FOCUS_REASON_PROGRAMMATIC);
            }
        }
    }

    pub fn take_events(&self) -> Vec<WebEvent> {
        self.sh.events.borrow_mut().drain(..).collect()
    }

    /// The engine's processes, for measuring.
    pub fn processes(&self) -> Vec<u32> {
        let mut out = Vec::new();
        let env = self.sh.env.borrow().clone();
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

    /// Runs a script in the page and hands back its result as JSON, for tests and measuring.
    pub fn run_script(&self, script: &str, then: impl FnOnce(String) + 'static) {
        if let Some(c) = self.sh.controller() {
            unsafe {
                let done = ExecuteScriptCompletedHandler::create(Box::new(move |_, out| {
                    then(out);
                    Ok(())
                }));
                let _ = c.CoreWebView2().and_then(|web| web.ExecuteScript(&HSTRING::from(script), &done));
            }
        }
    }
}

impl Drop for WebPage {
    fn drop(&mut self) {
        let sh = &self.sh;
        sh.closed.set(true);
        sh.on.set(false);
        sh.sync();
        unsafe { PostMessageW(sh.clip, WM_END, 0, 0) };
    }
}

unsafe extern "system" fn child_proc(h: HWND, m: u32, w: WPARAM, l: LPARAM) -> LRESULT {
    let kept = GetWindowLongPtrW(h, GWLP_USERDATA) as *const Shared;
    match m {
        WM_ERASEBKGND => return 1,
        WM_TAKE_FOCUS => {
            SetFocus(GetParent(h));
            return 0;
        }
        WM_START if !kept.is_null() => {
            Rc::increment_strong_count(kept);
            let sh = Rc::from_raw(kept);
            if !sh.closed.get() {
                if let Err(e) = start(&sh) {
                    sh.fail(format!("the web engine did not start: {e}"));
                }
            }
            return 0;
        }
        WM_END if !kept.is_null() => {
            SetWindowLongPtrW(h, GWLP_USERDATA, 0);
            let sh = Rc::from_raw(kept);
            // The engine's handlers hold `sh`: letting go of it here breaks the circle.
            let c = sh.controller.borrow_mut().take();
            if let Some(c) = c {
                let _ = c.Close();
            }
            sh.env.borrow_mut().take();
            sh.host.borrow_mut().take();
            DestroyWindow(h);
            return 0;
        }
        _ => {}
    }
    DefWindowProcW(h, m, w, l)
}

fn child(parent: HWND) -> HWND {
    unsafe {
        let class: Vec<u16> = "HyperpaneWeb\0".encode_utf16().collect();
        let wc = WNDCLASSW { lpfnWndProc: Some(child_proc), lpszClassName: class.as_ptr(), ..std::mem::zeroed() };
        // Fails when it is already there, which is fine.
        RegisterClassW(&wc);
        let style = WS_CHILD | WS_CLIPCHILDREN | WS_CLIPSIBLINGS | WS_VISIBLE;
        CreateWindowExW(WS_EX_NOPARENTNOTIFY, class.as_ptr(), std::ptr::null(), style, 0, 0, 0, 0, parent, std::ptr::null_mut(), std::ptr::null_mut(), std::ptr::null())
    }
}

fn take(p: PWSTR) -> String {
    if p.is_null() {
        return String::new();
    }
    unsafe {
        let s = p.to_string().unwrap_or_default();
        CoTaskMemFree(Some(p.0 as *const _));
        s
    }
}

fn start(sh: &Rc<Shared>) -> Result<()> {
    unsafe {
        // Already set up on this thread is fine.
        let _ = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
        let options = CoreWebView2EnvironmentOptions::default();
        options.set_additional_browser_arguments(NO_NETWORK.into());
        // Crash reports stay on the PC.
        options.set_is_custom_crash_reporting_enabled(true);
        options.set_enable_tracking_prevention(false);
        options.set_scroll_bar_style(COREWEBVIEW2_SCROLLBAR_STYLE_FLUENT_OVERLAY);
        let options: ICoreWebView2EnvironmentOptions = options.into();
        let s = sh.clone();
        let done = CreateCoreWebView2EnvironmentCompletedHandler::create(Box::new(move |hr, env| {
            if s.closed.get() {
                return Ok(());
            }
            let Some(env) = env else {
                s.fail(format!("the web engine did not start: {hr:?}"));
                return Ok(());
            };
            *s.env.borrow_mut() = Some(env.clone());
            if let Err(e) = make_controller(&s, &env) {
                s.fail(format!("the web engine did not start: {e}"));
            }
            Ok(())
        }));
        CreateCoreWebView2EnvironmentWithOptions(PCWSTR::null(), &HSTRING::from(sh.options.data.as_os_str()), &options, &done)
    }
}

fn make_controller(sh: &Rc<Shared>, env: &ICoreWebView2Environment) -> Result<()> {
    unsafe {
        let env10: ICoreWebView2Environment10 = env.cast()?;
        let o = env10.CreateCoreWebView2ControllerOptions()?;
        o.SetIsInPrivateModeEnabled(true)?;
        let (s, env) = (sh.clone(), env.clone());
        let made = CreateCoreWebView2ControllerCompletedHandler::create(Box::new(move |hr, c| {
            let Some(c) = c else {
                s.fail(format!("the page could not be made: {hr:?}"));
                return Ok(());
            };
            if s.closed.get() {
                return c.Close();
            }
            if let Err(e) = lock_down(&s, &env, &c) {
                // Never a page with half its locks on.
                let _ = c.Close();
                s.fail(format!("this version of the web engine is too old: {e}"));
                return Ok(());
            }
            *s.controller.borrow_mut() = Some(c.clone());
            let ready = s.size().and_then(|()| {
                c.SetIsVisible(true)?;
                c.CoreWebView2()?.Navigate(&HSTRING::from(&s.origin))
            });
            if let Err(e) = ready {
                s.fail(e.to_string());
            }
            Ok(())
        }));
        env10.CreateCoreWebView2ControllerWithOptions(WebHwnd(sh.host_window), &o, &made)
    }
}

fn lock_down(sh: &Rc<Shared>, env: &ICoreWebView2Environment, c: &ICoreWebView2Controller) -> Result<()> {
    let t = &mut 0i64;
    unsafe {
        let web = c.CoreWebView2()?;
        c.cast::<ICoreWebView2Controller3>()?.SetShouldDetectMonitorScaleChanges(false)?;
        let scheme = if sh.options.dark { COREWEBVIEW2_PREFERRED_COLOR_SCHEME_DARK } else { COREWEBVIEW2_PREFERRED_COLOR_SCHEME_LIGHT };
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
        // The check would send the address to Microsoft.
        set.SetIsReputationCheckingRequired(false)?;

        // Every request of the page, its frames and its workers comes here first.
        web.cast::<ICoreWebView2_22>()?.AddWebResourceRequestedFilterWithRequestSourceKinds(w!("*"), COREWEBVIEW2_WEB_RESOURCE_CONTEXT_ALL, COREWEBVIEW2_WEB_RESOURCE_REQUEST_SOURCE_KINDS_ALL)?;
        let (s, env) = (sh.clone(), env.clone());
        web.add_WebResourceRequested(&WebResourceRequestedEventHandler::create(Box::new(move |_, a| {
            let Some(a) = a else { return Ok(()) };
            let mut uri = PWSTR::null();
            a.Request()?.Uri(&mut uri)?;
            let uri = take(uri);
            let answer = match uri.strip_prefix(&s.origin) {
                Some(rest) => {
                    let path = format!("/{}", rest.split(['?', '#']).next().unwrap_or(""));
                    // Out of its cell while it runs: it may do anything.
                    let host = s.host.borrow_mut().take();
                    host.map_or_else(Response::not_found, |mut h| {
                        let r = h(&path);
                        s.host.borrow_mut().get_or_insert(h);
                        r
                    })
                }
                None => {
                    s.tell(WebEvent::Refused(uri));
                    Response { status: 403, mime: "text/plain".into(), body: Vec::new() }
                }
            };
            let stream = IStream::from_raw(SHCreateMemStream(answer.body.as_ptr(), answer.body.len() as u32));
            let mime: String = answer.mime.chars().filter(|c| !c.is_control()).collect();
            let head = format!("Content-Type: {mime}\r\nContent-Security-Policy: {POLICY}\r\nX-Content-Type-Options: nosniff\r\nReferrer-Policy: no-referrer\r\nCache-Control: no-store");
            let why = if answer.status == 200 { w!("OK") } else { w!("Refused") };
            a.SetResponse(&env.CreateWebResourceResponse(&stream, answer.status, why, &HSTRING::from(head))?)
        })), t)?;

        let s = sh.clone();
        web.add_NavigationStarting(&NavigationStartingEventHandler::create(Box::new(move |_, a| own_address_only(&s, a))), t)?;
        let s = sh.clone();
        web.add_FrameNavigationStarting(&NavigationStartingEventHandler::create(Box::new(move |_, a| own_address_only(&s, a))), t)?;
        let s = sh.clone();
        web.add_NewWindowRequested(&NewWindowRequestedEventHandler::create(Box::new(move |_, a| {
            if let Some(a) = a {
                a.SetHandled(true)?;
                let mut uri = PWSTR::null();
                a.Uri(&mut uri)?;
                let mut clicked = BOOL(0);
                a.IsUserInitiated(&mut clicked)?;
                s.went_out(take(uri), clicked);
            }
            Ok(())
        })), t)?;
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

        let s = sh.clone();
        web.cast::<ICoreWebView2_2>()?.add_DOMContentLoaded(&DOMContentLoadedEventHandler::create(Box::new(move |web, _| {
            if let Some(web) = web.filter(|_| s.parsed_at.get().is_none()) {
                s.parsed_at.set(Some(Instant::now()));
                show_when_painted(&s, &web);
            }
            Ok(())
        })), t)?;
        let s = sh.clone();
        web.add_ProcessFailed(&ProcessFailedEventHandler::create(Box::new(move |_, a| {
            let mut kind = COREWEBVIEW2_PROCESS_FAILED_KIND::default();
            if let Some(a) = a {
                a.ProcessFailedKind(&mut kind)?;
            }
            if [COREWEBVIEW2_PROCESS_FAILED_KIND_BROWSER_PROCESS_EXITED, COREWEBVIEW2_PROCESS_FAILED_KIND_RENDER_PROCESS_EXITED].contains(&kind) {
                s.fail("the page stopped working");
            }
            Ok(())
        })), t)?;

        let s = sh.clone();
        c.add_GotFocus(&FocusChangedEventHandler::create(Box::new(move |_, _| {
            s.focused.set(true);
            Ok(())
        })), t)?;
        let s = sh.clone();
        c.add_LostFocus(&FocusChangedEventHandler::create(Box::new(move |_, _| {
            s.focused.set(false);
            Ok(())
        })), t)?;
        // Tab past the page's last field: back to the window.
        let s = sh.clone();
        c.add_MoveFocusRequested(&MoveFocusRequestedEventHandler::create(Box::new(move |_, a| {
            if let Some(a) = a {
                a.SetHandled(true)?;
            }
            s.focus_window();
            Ok(())
        })), t)?;
        let s = sh.clone();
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
                PostMessageW(s.window, WM_SYSCOMMAND, SC_CLOSE as usize, 0);
            } else if let Some(key) = key_of(vk).filter(|&k| (s.options.keys)(k, mods)) {
                a.SetHandled(true)?;
                s.focus_window();
                s.tell(WebEvent::Key(key, mods));
            }
            Ok(())
        })), t)?;
    }
    Ok(())
}

/// Lets a page go to its own address and to what it made itself; everything else stops here.
fn own_address_only(sh: &Shared, a: Option<ICoreWebView2NavigationStartingEventArgs>) -> Result<()> {
    let Some(a) = a else { return Ok(()) };
    unsafe {
        let mut uri = PWSTR::null();
        a.Uri(&mut uri)?;
        let uri = take(uri);
        if !(uri.starts_with(&sh.origin) || ["about:", "data:", "blob:"].iter().any(|s| uri.starts_with(s))) {
            a.SetCancel(true)?;
            let mut clicked = BOOL(0);
            a.IsUserInitiated(&mut clicked)?;
            sh.went_out(uri, clicked);
        }
    }
    Ok(())
}

/// Asks the page whether it has painted, again until it has, then shows it.
fn show_when_painted(sh: &Rc<Shared>, web: &ICoreWebView2) {
    let (s, again) = (sh.clone(), web.clone());
    let done = ExecuteScriptCompletedHandler::create(Box::new(move |_, out| {
        if s.closed.get() {
            return Ok(());
        }
        let waited = s.parsed_at.get().is_some_and(|t| t.elapsed() > PAINT_WAIT);
        if out == "true" || waited {
            s.painted.set(true);
            s.sync();
            s.tell(WebEvent::Shown(s.opened_at.elapsed()));
        } else {
            show_when_painted(&s, &again);
        }
        Ok(())
    }));
    unsafe {
        if web.ExecuteScript(w!("performance.getEntriesByType('paint').length>0"), &done).is_err() {
            sh.painted.set(true);
            sh.sync();
        }
    }
}

fn key_of(vk: u32) -> Option<Key> {
    Some(match vk as u16 {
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
