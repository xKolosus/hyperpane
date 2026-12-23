//! A web page inside a Hyperpane window, run by the engine Windows already has (WebView2), in its
//! own processes. Hyperpane itself draws nothing with it and does not depend on it. There are two
//! kinds, and one can't become the other:
//!
//! - [`WebPage`] shows HTML someone else made (a report, an interactive artifact). It gets
//!   everything it asks for from the app ([`Host`]) and nothing from the network. Links, new
//!   windows, downloads, permissions and dialogs are refused.
//! - [`OnlinePage`] shows a website. It reaches the internet, but not this PC and not the home
//!   network, and forgets everything when it closes.
//!
//! The engine starts with the page and ends when the page is dropped: an app without an open
//! page has none of it in memory.
//!
//! The page is a child window over the node that holds its place: call [`WebPage::place`] from
//! [`hyperpane::platform::App::placed`]. It lies above everything the window draws, so hide it
//! (`on: false`) while a menu or a dialog is open over it.
#![cfg(windows)]

mod online;
mod relay;
mod view;

pub use online::{OnlineEvent, OnlineOptions, OnlinePage};

use hyperpane::platform::Ctx;
use hyperpane::widgets::{Id, Key, Mods, Ui};
use std::cell::RefCell;
use std::fmt;
use std::path::PathBuf;
use std::rc::Rc;
use std::sync::atomic::{AtomicU32, Ordering};
use std::time::Duration;
use view::{take, Common, Page, View};
use webview2_com::Microsoft::Web::WebView2::Win32::*;
use webview2_com::*;
use windows::core::{w, Interface, Result, BOOL, HSTRING, PWSTR};
use windows::Win32::System::Com::IStream;

#[link(name = "shlwapi")]
extern "system" {
    fn SHCreateMemStream(p: *const u8, n: u32) -> *mut core::ffi::c_void;
}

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

/// Why there is no page. As text it says so in a sentence.
#[derive(Debug, Clone, PartialEq)]
pub enum Failure {
    /// This Windows has no WebView2. Installing it is enough: open the page again.
    NoEngine,
    /// Its WebView2 is too old for this kind of page. Windows updates it by itself, though a
    /// fresh one can take a while; installing the current one is enough too.
    OldEngine { found: String, needs: &'static str },
    /// WebView2 is registered with this version, but its files are not found. Seen in a fresh
    /// Windows Sandbox; installing the current one mended it.
    BrokenEngine { found: String },
    /// Anything else, in words.
    Other(String),
}

impl fmt::Display for Failure {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        match self {
            Self::NoEngine => f.write_str("the web engine (WebView2) is not installed"),
            Self::OldEngine { found, needs } => write!(f, "the web engine (WebView2) is too old: it is {found}, and this needs {needs} or later"),
            Self::BrokenEngine { found } => write!(f, "the web engine (WebView2) {found} is installed but does not start: its files are not found"),
            Self::Other(why) => f.write_str(why),
        }
    }
}

impl From<String> for Failure {
    fn from(why: String) -> Self {
        Self::Other(why)
    }
}

#[derive(Debug, Clone, PartialEq)]
pub enum WebEvent {
    /// The page has painted and is on screen: how long after [`WebPage::open`].
    Shown(Duration),
    /// The engine is missing, did not start, or its process ended. Show something else.
    Failed(Failure),
    /// A key chosen by `Options::keys`; the window has the keyboard again.
    Key(Key, Mods),
    /// The page wanted this address and did not get it. Not a full list: most of what a page
    /// asks for is stopped by its content policy before it gets here, and is not told.
    Refused(String),
    /// The person clicked a link out of the page; it stays where it is. The page chose the
    /// address and may have put anything in it: show it before opening it.
    Link(String),
}

impl From<Common> for WebEvent {
    fn from(e: Common) -> Self {
        match e {
            Common::Shown(after) => Self::Shown(after),
            Common::Failed(why) => Self::Failed(why),
            Common::Key(key, mods) => Self::Key(key, mods),
        }
    }
}

impl view::Event for WebEvent {
    fn is_refused(&self) -> bool {
        matches!(self, Self::Refused(_))
    }
    fn replaces(&self, _earlier: &Self) -> bool {
        false
    }
}

struct Shared {
    view: View<WebEvent>,
    data: PathBuf,
    host: RefCell<Option<Host>>,
    origin: String,
}

impl Shared {
    fn went_out(&self, uri: String, clicked: BOOL) {
        let web = uri.starts_with("https://") || uri.starts_with("http://");
        self.view.tell(if clicked.as_bool() && web { WebEvent::Link(uri) } else { WebEvent::Refused(uri) });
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
        let Options { data, timer, dark, keys } = options;
        let origin = format!("https://p{}.hyperpane.invalid/", PAGES.fetch_add(1, Ordering::Relaxed));
        Self { sh: view::open(ctx, timer, dark, keys, |view| Shared { view, data, host: RefCell::new(Some(host)), origin }) }
    }

    /// Puts the page over `node`. `on` false hides it: the node is not shown, or a menu or a
    /// dialog is open over it. `zoom` is the app's own zoom, 1.0 for none.
    pub fn place(&self, ui: &Ui, node: Id, ctx: &Ctx, zoom: f32, on: bool) {
        self.sh.view.place(ui, node, ctx, zoom, on);
    }

    /// Gives the page the keyboard.
    pub fn focus(&self) {
        self.sh.view.focus();
    }

    pub fn take_events(&self) -> Vec<WebEvent> {
        self.sh.view.take_events()
    }

    /// The engine's processes, for measuring.
    pub fn processes(&self) -> Vec<u32> {
        self.sh.view.processes()
    }

    /// Runs a script in the page and hands back its result as JSON, for tests and measuring.
    /// To the page it is a click of the person: for a moment it may do what needs one.
    pub fn run_script(&self, script: &str, then: impl FnOnce(String) + 'static) {
        self.sh.view.run_script(script, then);
    }
}

impl Drop for WebPage {
    fn drop(&mut self) {
        self.sh.view.drop_page();
    }
}

impl Page for Shared {
    type Event = WebEvent;
    const CLASS: &'static str = "HyperpaneWeb";
    /// The first with all that is used here, by Microsoft's release notes: the filter for the
    /// requests of workers came with 122, `ICoreWebView2Settings9` with 123, the scroll bars
    /// with 125. Look there before using something newer.
    const NEEDS: &'static str = "125.0.2535.41";
    fn view(&self) -> &View<WebEvent> {
        &self.view
    }
    fn start(self: &Rc<Self>) -> Result<()> {
        view::start_engine(self, &self.data, NO_NETWORK)
    }
    fn ended(&self) {
        self.host.borrow_mut().take();
    }
    fn go_first(self: &Rc<Self>, web: &ICoreWebView2) -> Result<()> {
        unsafe { web.Navigate(&HSTRING::from(&self.origin)) }
    }
    fn ready(self: &Rc<Self>, env: &ICoreWebView2Environment, c: &ICoreWebView2Controller) -> Result<()> {
        let sh = self;
        let t = &mut 0i64;
        unsafe {
            let web = c.CoreWebView2()?;
            // The check would send the address to Microsoft.
            web.Settings()?.cast::<ICoreWebView2Settings9>()?.SetIsReputationCheckingRequired(false)?;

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
                        s.view.tell(WebEvent::Refused(uri));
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
        }
        Ok(())
    }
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
