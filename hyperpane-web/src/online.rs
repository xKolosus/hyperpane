use crate::relay::{Relay, Why};
use crate::view::{self, take, Common, Page, View, WM_PAGE};
use crate::Failure;
use hyperpane::platform::Ctx;
use hyperpane::widgets::{Id, Key, Mods, Ui};
use std::cell::{Cell, RefCell};
use std::path::PathBuf;
use std::rc::{Rc, Weak};
use std::time::Duration;
use webview2_com::Microsoft::Web::WebView2::Win32::*;
use webview2_com::*;
use windows::core::{w, Error, Interface, Result, BOOL, HRESULT, HSTRING, PCWSTR, PWSTR};
use windows::Win32::Foundation::E_FAIL;
use windows_sys::Win32::Foundation::WPARAM;
use windows_sys::Win32::UI::WindowsAndMessaging::*;

/// How long a hidden page keeps its engine, asleep, before it closes. Its address is kept.
#[cfg(not(feature = "test-local-site"))]
const CLOSE_AFTER: Duration = Duration::from_secs(5 * 60);
#[cfg(feature = "test-local-site")]
const CLOSE_AFTER: Duration = Duration::from_secs(4);
/// A menu over the page hides it for a moment: not worth putting it to sleep.
const SLEEP_AFTER: Duration = Duration::from_secs(1);
/// An engine with the same folder and other switches is still ending.
const RETRY_AFTER: Duration = Duration::from_millis(300);
const RETRIES: u32 = 20;
/// The engine loads a page again at once when a question for a password has its answer.
const ANSWER_AFTER: Duration = Duration::from_secs(5);
const STATE_INVALID: HRESULT = HRESULT(0x8007139Fu32 as i32);

const NO_SIGN_IN: &str = "the site asks for a sign-in that is not possible here";
const BAD_CERTIFICATE: &str = "the site cannot prove that it is the one it says it is (its certificate is not valid), so it was not opened";

const TIMER_SLEEP: usize = 1;
const TIMER_CLOSE: usize = 2;
const TIMER_RETRY: usize = 3;
const TIMER_ANSWER: usize = 4;

/// What `WM_PAGE` asks: to look whether the page is hidden or shown now; to start a resting
/// engine also for a hidden page; to put a broken one away.
const LOOK: usize = 0;
const BEGIN: usize = 1;
const PUT_AWAY: usize = 2;

const ADDRESS_MOST: usize = 8 * 1024;

thread_local! {
    /// Pages open at once share one relay: they share the engine, whose switches name its port.
    static RELAY: RefCell<Weak<Relay>> = const { RefCell::new(Weak::new()) };
}

pub struct OnlineOptions {
    /// Where the engine keeps its own files, in a folder of its own there. Websites leave
    /// nothing: they run in private mode.
    pub data: PathBuf,
    /// The timer id the app's `App::timer` is called with when [`OnlinePage::take_events`] has
    /// something (from 100, not used by the app for anything else).
    pub timer: usize,
    /// Tells pages that adapt that the user prefers dark.
    pub dark: bool,
    /// Keys the app wants even while the page has the keyboard. Only keys that type nothing
    /// come here (F keys, Esc, those with Ctrl or Alt).
    pub keys: fn(Key, Mods) -> bool,
    /// Microsoft's check for known bad sites (SmartScreen): on, unless the person turns it off.
    /// It may tell Microsoft which addresses are opened.
    pub bad_site_check: bool,
}

#[derive(Debug, Clone, PartialEq)]
pub enum OnlineEvent {
    /// A page has painted and is on screen: how long after the engine was started for it.
    Shown(Duration),
    /// The address could not be opened, or the engine did not start or ended. The page is
    /// hidden: show this instead. Another `go` or `reload` tries again.
    Failed(Failure),
    /// A key chosen by `OnlineOptions::keys`; the window has the keyboard again.
    Key(Key, Mods),
    /// The address of what is shown, from the engine. Show this one and no other: a title or a
    /// link can say anything.
    Address(String),
    Title(String),
    /// A page has begun to load, or is done.
    Loading(bool),
    CanGo { back: bool, forward: bool },
    /// The page wanted to go there, or to open a window without a click, and did not.
    Refused(String),
    /// Hidden for long enough: the engine is closed. Showing the page opens its address again.
    Closed,
}

impl From<Common> for OnlineEvent {
    fn from(e: Common) -> Self {
        match e {
            Common::Shown(after) => Self::Shown(after),
            Common::Failed(why) => Self::Failed(why),
            Common::Key(key, mods) => Self::Key(key, mods),
        }
    }
}

impl view::Event for OnlineEvent {
    fn is_refused(&self) -> bool {
        matches!(self, Self::Refused(_))
    }
    /// Only the last address, title and state count.
    fn replaces(&self, earlier: &Self) -> bool {
        matches!((self, earlier), (Self::Address(_), Self::Address(_)) | (Self::Title(_), Self::Title(_)) | (Self::Loading(_), Self::Loading(_)) | (Self::CanGo { .. }, Self::CanGo { .. }))
    }
}

type Call = (PCWSTR, PCWSTR);
/// No file chooser opens, whoever asks for it. The engine takes the second call also without the
/// first, and then opens choosers all the same. The third is for the frames of other sites.
const LOCK_DOWN: &[Call] = &[
    (w!("Page.enable"), w!("{}")),
    (w!("Page.setInterceptFileChooserDialog"), w!("{\"enabled\":true,\"cancel\":true}")),
    (w!("Target.setAutoAttach"), w!("{\"autoAttach\":true,\"waitForDebuggerOnStart\":true,\"flatten\":true,\"filter\":[{\"type\":\"iframe\"}]}")),
];

/// Makes the calls one after another in the page itself. The first that fails is the last.
fn call(web: ICoreWebView2, mut calls: Vec<Call>, then: impl FnOnce(Result<()>) + 'static) {
    if calls.is_empty() {
        return then(Ok(()));
    }
    let (method, with) = calls.remove(0);
    // The engine drops the handler of a call it does not take.
    let then = Rc::new(Cell::new(Some(then)));
    let (next, w) = (then.clone(), web.clone());
    let done = CallDevToolsProtocolMethodCompletedHandler::create(Box::new(move |hr, _| {
        if let Some(then) = next.take() {
            match hr {
                Ok(()) => call(w, calls, then),
                Err(e) => then(Err(e)),
            }
        }
        Ok(())
    }));
    let taken = unsafe { web.CallDevToolsProtocolMethod(method, with, &done) };
    if let Err(e) = taken {
        if let Some(then) = then.take() {
            then(Err(e));
        }
    }
}

/// Makes the calls for a frame that waits to begin, all at once: the frame answers some of them
/// only when it goes on, which is the last call. They reach it in this order, and before anything
/// of the site. One that is not taken is the last, and the frame goes on waiting.
fn call_waiting(web: &ICoreWebView2, session: &str, calls: &[Call]) -> Result<()> {
    let (web, session) = (web.cast::<ICoreWebView2_11>()?, HSTRING::from(session));
    for &(method, with) in calls {
        let done = CallDevToolsProtocolMethodCompletedHandler::create(Box::new(|_, _| Ok(())));
        unsafe { web.CallDevToolsProtocolMethodForSession(&session, method, with, &done)? };
    }
    Ok(())
}

/// The session in what the engine tells of a new frame. A site chooses the frame's address and
/// title there, but a quote in those is written `\"`.
fn session_of(told: &str) -> Option<&str> {
    let id = told.split_once("\"sessionId\":\"")?.1.split('"').next()?;
    (!id.is_empty() && id.bytes().all(|b| b.is_ascii_alphanumeric())).then_some(id)
}

struct Site {
    view: View<OnlineEvent>,
    data: PathBuf,
    bad_site_check: bool,
    relay: RefCell<Option<Rc<Relay>>>,
    /// Opened first, and again after a rest.
    address: RefCell<String>,
    /// The load that runs now, and where it goes.
    going: RefCell<(u64, String)>,
    /// The site whose certificate was refused in that load. The engine then only says that the
    /// connection was cut.
    bad_certificate: RefCell<String>,
    /// No engine runs and none is starting.
    resting: Cell<bool>,
    asleep: Cell<bool>,
    retries: Cell<u32>,
    /// Who asked for the password that `TIMER_ANSWER` waits for: 407 the relay, 401 the site.
    asked_by: Cell<i32>,
    /// Tells of the frames of other sites.
    frames: RefCell<Option<ICoreWebView2DevToolsProtocolEventReceiver>>,
}

/// An open website. It reaches the internet, but neither this PC nor the home network, and
/// leaves nothing behind. Downloads, permissions, dialogs, file choosers, sign-in prompts of
/// servers, bad certificates and every scheme but `http` and `https` are refused.
///
/// Hidden (`place` with `on: false`), it falls asleep after a second and closes after some
/// minutes; shown again it goes on, or opens its address again. Dropping it ends it.
pub struct OnlinePage {
    site: Rc<Site>,
}

impl OnlinePage {
    /// Opens an `http` or `https` address, without waiting for it. Failures come as
    /// [`OnlineEvent::Failed`].
    pub fn open(ctx: &Ctx, options: OnlineOptions, address: &str) -> Self {
        let OnlineOptions { data, timer, dark, keys, bad_site_check } = options;
        let site = view::open(ctx, timer, dark, keys, |view| Site {
            view,
            // Never the folder of the offline pages: that engine has other switches.
            data: data.join("online"),
            bad_site_check,
            relay: RefCell::default(),
            address: RefCell::new(address.to_string()),
            going: RefCell::default(),
            bad_certificate: RefCell::default(),
            resting: Cell::new(true),
            asleep: Cell::new(false),
            retries: Cell::new(0),
            asked_by: Cell::new(0),
            frames: RefCell::default(),
        });
        Self { site }
    }

    /// Goes to another `http` or `https` address.
    pub fn go(&self, address: &str) {
        let site = &self.site;
        *site.address.borrow_mut() = address.to_string();
        if site.resting.get() {
            site.post(BEGIN);
        } else if let Some(web) = site.view.web() {
            site.navigate(&web);
        }
    }
    pub fn back(&self) {
        self.web(|web| unsafe { web.GoBack() });
    }
    pub fn forward(&self) {
        self.web(|web| unsafe { web.GoForward() });
    }
    /// Loads the page again, also one that failed.
    pub fn reload(&self) {
        let failed = self.site.view.covered.get();
        if self.site.resting.get() || failed {
            let address = self.site.address.borrow().clone();
            self.go(&address);
        } else {
            self.web(|web| unsafe { web.Reload() });
        }
    }
    pub fn stop(&self) {
        self.web(|web| unsafe { web.Stop() });
    }
    fn web(&self, what: impl FnOnce(&ICoreWebView2) -> Result<()>) {
        if let Some(web) = self.site.view.web() {
            let _ = what(&web);
        }
    }

    /// Puts the page over `node`, as [`crate::WebPage::place`] does. Any node of the window: a
    /// page moves without loading again.
    pub fn place(&self, ui: &Ui, node: Id, ctx: &Ctx, zoom: f32, on: bool) {
        if self.site.view.place(ui, node, ctx, zoom, on) {
            self.site.post(LOOK);
        }
    }

    /// Gives the page the keyboard.
    pub fn focus(&self) {
        self.site.view.focus();
    }

    pub fn take_events(&self) -> Vec<OnlineEvent> {
        self.site.view.take_events()
    }

    /// The engine's processes, for measuring.
    pub fn processes(&self) -> Vec<u32> {
        self.site.view.processes()
    }

    /// Runs a script in the page and hands back its result as JSON, for tests and measuring.
    /// To the page it is a click of the person: for a moment it may do what needs one.
    pub fn run_script(&self, script: &str, then: impl FnOnce(String) + 'static) {
        self.site.view.run_script(script, then);
    }

    /// The relay's port, for tests.
    pub fn relay_port(&self) -> Option<u16> {
        self.site.relay.borrow().as_ref().map(|r| r.port)
    }
}

impl Drop for OnlinePage {
    fn drop(&mut self) {
        self.site.view.drop_page();
    }
}

fn is_web(address: &str) -> bool {
    let rest = ["http://", "https://"].iter().find_map(|s| address.get(..s.len()).filter(|a| a.eq_ignore_ascii_case(s)).map(|_| &address[s.len()..]));
    rest.is_some_and(|r| !r.is_empty() && !r.starts_with(['/', '\\', '?', '#'])) && address.len() <= ADDRESS_MOST && !address.contains(char::is_control)
}

/// The host of an address as the engine writes it.
fn host_of(address: &str) -> &str {
    let rest = address.split_once("://").map_or(address, |(_, r)| r);
    let place = rest.split(['/', '?', '#']).next().unwrap_or("");
    let place = place.rsplit_once('@').map_or(place, |(_, p)| p);
    match place.strip_prefix('[') {
        Some(v6) => v6.split(']').next().unwrap_or(""),
        None => place.split(':').next().unwrap_or(""),
    }
}

impl Site {
    /// Acts a message later (`message`).
    fn post(&self, what: usize) {
        unsafe { PostMessageW(self.view.clip, WM_PAGE, what, 0) };
    }
    fn timer(&self, id: usize, after: Duration) {
        unsafe { SetTimer(self.view.clip, id, after.as_millis() as u32, None) };
    }
    fn no_timer(&self, id: usize) {
        unsafe { KillTimer(self.view.clip, id) };
    }

    fn navigate(&self, web: &ICoreWebView2) {
        let address = self.address.borrow().clone();
        // Its own check: the engine would also take a file's path.
        let gone = if is_web(&address) { unsafe { web.Navigate(&HSTRING::from(&address)) } } else { Err(Error::from_hresult(E_FAIL)) };
        if gone.is_err() {
            self.not_opened("only http and https addresses can be opened".into());
        }
    }

    /// Hides what is there and says why.
    fn not_opened(&self, why: String) {
        self.view.covered.set(true);
        self.view.sync();
        self.view.tell(OnlineEvent::Failed(why.into()));
    }

    fn begin(self: &Rc<Self>) -> Result<()> {
        self.resting.set(false);
        let relay = RELAY.with_borrow_mut(|kept| match kept.upgrade() {
            Some(r) => Ok(r),
            None => Relay::start().map(|r| {
                let r = Rc::new(r);
                *kept = Rc::downgrade(&r);
                r
            }),
        });
        let relay = relay.map_err(|e| Error::new(E_FAIL, e.to_string()))?;
        // Everything goes through the relay, also what is on this PC; the engine looks up no
        // name itself, and nothing goes around the proxy over UDP.
        let mut switches = format!(
            "--proxy-server=http://127.0.0.1:{} --proxy-bypass-list=<-loopback> --host-resolver-rules=\"MAP * ~NOTFOUND, EXCLUDE 127.0.0.1\" --disable-quic \
--force-webrtc-ip-handling-policy=disable_non_proxied_udp --webrtc-ip-handling-policy=disable_non_proxied_udp \
--disable-background-networking --disable-component-update --disable-domain-reliability --disable-sync --no-pings --dns-prefetch-disable",
            relay.port
        );
        // The test's sites have no certificate: with this they may try all that https sites may.
        if cfg!(feature = "test-local-site") {
            switches += " --unsafely-treat-insecure-origin-as-secure=http://site.test,http://other.test";
        }
        *self.relay.borrow_mut() = Some(relay);
        view::start_engine(self, &self.data, &switches)
    }

    /// Closes the engine and the relay; the page stays and can begin again.
    fn rest(&self) {
        for t in [TIMER_SLEEP, TIMER_CLOSE, TIMER_RETRY, TIMER_ANSWER] {
            self.no_timer(t);
        }
        self.view.stop();
        self.relay.borrow_mut().take();
        self.frames.borrow_mut().take();
        self.asleep.set(false);
        self.resting.set(true);
    }

    fn sleep(self: &Rc<Self>) -> Result<()> {
        let (Some(c), Some(web)) = (self.view.controller(), self.view.web()) else { return Ok(()) };
        self.asleep.set(true);
        unsafe {
            c.SetIsVisible(false)?;
            web.cast::<ICoreWebView2_8>()?.SetIsMuted(true)?;
            // Wakes by itself when it is visible again.
            web.cast::<ICoreWebView2_3>()?.TrySuspend(&TrySuspendCompletedHandler::create(Box::new(|_, _| Ok(()))))
        }
    }
    fn wake(&self) -> Result<()> {
        if self.asleep.replace(false) {
            if let (Some(c), Some(web)) = (self.view.controller(), self.view.web()) {
                unsafe {
                    c.SetIsVisible(true)?;
                    web.cast::<ICoreWebView2_8>()?.SetIsMuted(false)?;
                }
            }
        }
        Ok(())
    }

    fn why(&self, status: COREWEBVIEW2_WEB_ERROR_STATUS, address: &str) -> String {
        let refused = self.relay.borrow().as_ref().and_then(|r| r.refusal(host_of(address)));
        match refused {
            Some(Why::Private) => "this address is on this PC or the home network, which websites may not reach from here",
            Some(Why::NoSuchName) => "there is no site with this name, or no internet connection",
            Some(Why::NoAnswer) => "the site does not answer",
            None if !host_of(address).is_empty() && *self.bad_certificate.borrow() == host_of(address) => BAD_CERTIFICATE,
            None => match status {
                COREWEBVIEW2_WEB_ERROR_STATUS_CERTIFICATE_COMMON_NAME_IS_INCORRECT
                | COREWEBVIEW2_WEB_ERROR_STATUS_CERTIFICATE_EXPIRED
                | COREWEBVIEW2_WEB_ERROR_STATUS_CERTIFICATE_IS_INVALID
                | COREWEBVIEW2_WEB_ERROR_STATUS_CERTIFICATE_REVOKED => BAD_CERTIFICATE,
                COREWEBVIEW2_WEB_ERROR_STATUS_TIMEOUT => "the site takes too long to answer",
                COREWEBVIEW2_WEB_ERROR_STATUS_REDIRECT_FAILED => "the site sends the page round in circles",
                COREWEBVIEW2_WEB_ERROR_STATUS_VALID_AUTHENTICATION_CREDENTIALS_REQUIRED => NO_SIGN_IN,
                _ => return format!("the page could not be opened (engine error {})", status.0),
            },
        }
        .into()
    }
}

impl Page for Site {
    type Event = OnlineEvent;
    const CLASS: &'static str = "HyperpaneOnline";
    /// Higher than what is used here needs, which is 136: the first where `LOCK_DOWN` can cancel
    /// a file chooser (`ICoreWebView2_27` came with 131). A website may be hostile, and an old
    /// engine has holes that are known. Never below 136.
    const NEEDS: &'static str = "145.0.3800.47";
    fn view(&self) -> &View<OnlineEvent> {
        &self.view
    }
    fn start(self: &Rc<Self>) -> Result<()> {
        // A `go` right after `open` may have begun already.
        if self.resting.get() { self.begin() } else { Ok(()) }
    }
    fn ended(&self) {
        self.rest();
    }

    fn try_again(self: &Rc<Self>, why: HRESULT) -> bool {
        let tries = self.retries.get();
        if why != STATE_INVALID || tries >= RETRIES {
            return false;
        }
        self.retries.set(tries + 1);
        self.timer(TIMER_RETRY, RETRY_AFTER);
        true
    }

    fn broken(&self) {
        self.post(PUT_AWAY);
    }

    fn message(self: &Rc<Self>, m: u32, w: WPARAM) {
        let v = &self.view;
        let again = || {
            if let Err(e) = self.begin() {
                view::fail(&**self, view::not_started(Self::NEEDS, &e));
            }
        };
        match (m, w) {
            (WM_PAGE, PUT_AWAY) => self.rest(),
            (WM_PAGE, what) => {
                if self.resting.get() && (v.is_on() || what == BEGIN) {
                    self.retries.set(0);
                    again();
                }
                if v.is_on() {
                    self.no_timer(TIMER_SLEEP);
                    self.no_timer(TIMER_CLOSE);
                    let _ = self.wake();
                } else if !self.resting.get() {
                    self.timer(TIMER_SLEEP, SLEEP_AFTER);
                    self.timer(TIMER_CLOSE, CLOSE_AFTER);
                }
            }
            (WM_TIMER, TIMER_RETRY) => {
                self.no_timer(TIMER_RETRY);
                v.stop();
                again();
            }
            (WM_TIMER, TIMER_ANSWER) => {
                self.no_timer(TIMER_ANSWER);
                v.tell(OnlineEvent::Loading(false));
                self.not_opened(if self.asked_by.get() == 407 { "the web engine did not take the relay's password" } else { NO_SIGN_IN }.into());
            }
            // Still starting: a second later, then.
            (WM_TIMER, TIMER_SLEEP) if v.controller().is_some() => {
                self.no_timer(TIMER_SLEEP);
                let _ = self.sleep();
            }
            (WM_TIMER, TIMER_CLOSE) => {
                self.rest();
                v.tell(OnlineEvent::Closed);
            }
            _ => {}
        }
    }

    fn go_first(self: &Rc<Self>, web: &ICoreWebView2) -> Result<()> {
        // A frame of another site is a page of its own to the engine: it waits, empty, until it is
        // locked down too, and so do the frames in it.
        let w = web.clone();
        let t = &mut 0i64;
        unsafe {
            let frames = web.GetDevToolsProtocolEventReceiver(w!("Target.attachedToTarget"))?;
            frames.add_DevToolsProtocolEventReceived(&DevToolsProtocolEventReceivedEventHandler::create(Box::new(move |_, a| {
                let Some(a) = a else { return Ok(()) };
                let mut told = PWSTR::null();
                a.ParameterObjectAsJson(&mut told)?;
                if let Some(session) = session_of(&take(told)) {
                    call_waiting(&w, session, &[LOCK_DOWN, &[(w!("Runtime.runIfWaitingForDebugger"), w!("{}"))]].concat())?;
                }
                Ok(())
            })), t)?;
            *self.frames.borrow_mut() = Some(frames);
        }
        let (p, w) = (self.clone(), web.clone());
        call(web.clone(), LOCK_DOWN.to_vec(), move |done| match done {
            Ok(()) => p.navigate(&w),
            Err(e) => view::fail(&*p, format!("this version of the web engine cannot be locked down: {e}")),
        });
        Ok(())
    }

    fn ready(self: &Rc<Self>, _env: &ICoreWebView2Environment, c: &ICoreWebView2Controller) -> Result<()> {
        let t = &mut 0i64;
        unsafe {
            let web = c.CoreWebView2()?;
            web.Settings()?.cast::<ICoreWebView2Settings9>()?.SetIsReputationCheckingRequired(self.bad_site_check)?;
            // The print dialog can save files.
            web.AddScriptToExecuteOnDocumentCreated(w!("window.print=()=>{}"), &AddScriptToExecuteOnDocumentCreatedCompletedHandler::create(Box::new(|_, _| Ok(()))))?;

            let s = self.clone();
            web.add_NavigationStarting(&NavigationStartingEventHandler::create(Box::new(move |_, a| {
                let Some(a) = a else { return Ok(()) };
                let (mut uri, mut id) = (PWSTR::null(), 0);
                a.Uri(&mut uri)?;
                a.NavigationId(&mut id)?;
                let uri = take(uri);
                if !is_web(&uri) {
                    a.SetCancel(true)?;
                    s.view.tell(OnlineEvent::Refused(uri));
                    return Ok(());
                }
                s.no_timer(TIMER_ANSWER);
                *s.going.borrow_mut() = (id, uri);
                s.bad_certificate.borrow_mut().clear();
                s.view.tell(OnlineEvent::Loading(true));
                Ok(())
            })), t)?;
            let s = self.clone();
            web.add_FrameNavigationStarting(&NavigationStartingEventHandler::create(Box::new(move |_, a| {
                let Some(a) = a else { return Ok(()) };
                let mut uri = PWSTR::null();
                a.Uri(&mut uri)?;
                let uri = take(uri);
                if !(is_web(&uri) || ["about:", "data:", "blob:"].iter().any(|s| uri.starts_with(s))) {
                    a.SetCancel(true)?;
                    s.view.tell(OnlineEvent::Refused(uri));
                }
                Ok(())
            })), t)?;
            let s = self.clone();
            web.add_NavigationCompleted(&NavigationCompletedEventHandler::create(Box::new(move |_, a| {
                let Some(a) = a else { return Ok(()) };
                let (mut id, mut good, mut status, mut http) = (0, BOOL(0), COREWEBVIEW2_WEB_ERROR_STATUS::default(), 0);
                a.NavigationId(&mut id)?;
                a.IsSuccess(&mut good)?;
                a.WebErrorStatus(&mut status)?;
                a.cast::<ICoreWebView2NavigationCompletedEventArgs2>()?.HttpStatusCode(&mut http)?;
                let (now, address) = s.going.borrow().clone();
                // Refused, or another one runs already.
                if id != now {
                    return Ok(());
                }
                // A question for a password ends the first load. With the relay's password, or the
                // refusal to give a site one, the engine starts it again by itself.
                if (http == 407 || http == 401) && s.view.covered.get() {
                    s.asked_by.set(http);
                    s.timer(TIMER_ANSWER, ANSWER_AFTER);
                    return Ok(());
                }
                s.view.tell(OnlineEvent::Loading(false));
                // A site's own "not found" is a page too, unless it is empty.
                let empty = http >= 400 && s.view.covered.get();
                if !empty && (good.as_bool() || http >= 400) {
                    if !s.view.painted.get() && s.view.parsed_at.get().is_none() {
                        s.view.painted.set(true);
                        s.view.sync();
                    }
                } else if empty || status != COREWEBVIEW2_WEB_ERROR_STATUS_OPERATION_CANCELED {
                    *s.address.borrow_mut() = address.clone();
                    s.not_opened(if empty { format!("the site answers with error {http} and nothing else") } else { s.why(status, &address) });
                }
                Ok(())
            })), t)?;
            // The engine's own page for an error is empty: never on screen.
            let s = self.clone();
            web.add_ContentLoading(&ContentLoadingEventHandler::create(Box::new(move |_, a| {
                let Some(a) = a else { return Ok(()) };
                let mut error = BOOL(0);
                a.IsErrorPage(&mut error)?;
                // Nothing was shown yet: what is asked of the page before this one is over.
                if !s.view.painted.get() {
                    s.view.parsed_at.set(None);
                }
                if s.view.covered.replace(error.as_bool()) != error.as_bool() {
                    s.view.sync();
                }
                Ok(())
            })), t)?;
            let s = self.clone();
            web.add_SourceChanged(&SourceChangedEventHandler::create(Box::new(move |web, _| {
                let Some(web) = web else { return Ok(()) };
                let mut uri = PWSTR::null();
                web.Source(&mut uri)?;
                let uri = take(uri);
                if is_web(&uri) {
                    *s.address.borrow_mut() = uri.clone();
                    s.view.tell(OnlineEvent::Address(uri));
                }
                Ok(())
            })), t)?;
            let s = self.clone();
            web.add_DocumentTitleChanged(&DocumentTitleChangedEventHandler::create(Box::new(move |web, _| {
                let Some(web) = web else { return Ok(()) };
                let mut title = PWSTR::null();
                web.DocumentTitle(&mut title)?;
                s.view.tell(OnlineEvent::Title(take(title).chars().filter(|c| !c.is_control()).take(300).collect()));
                Ok(())
            })), t)?;
            let s = self.clone();
            web.add_HistoryChanged(&HistoryChangedEventHandler::create(Box::new(move |web, _| {
                let Some(web) = web else { return Ok(()) };
                let (mut back, mut forward) = (BOOL(0), BOOL(0));
                web.CanGoBack(&mut back)?;
                web.CanGoForward(&mut forward)?;
                s.view.tell(OnlineEvent::CanGo { back: back.as_bool(), forward: forward.as_bool() });
                Ok(())
            })), t)?;

            let s = self.clone();
            web.add_NewWindowRequested(&NewWindowRequestedEventHandler::create(Box::new(move |web, a| {
                let (Some(web), Some(a)) = (web, a) else { return Ok(()) };
                a.SetHandled(true)?;
                let (mut uri, mut clicked) = (PWSTR::null(), BOOL(0));
                a.Uri(&mut uri)?;
                a.IsUserInitiated(&mut clicked)?;
                let uri = take(uri);
                if clicked.as_bool() && is_web(&uri) {
                    return web.Navigate(&HSTRING::from(&uri));
                }
                s.view.tell(OnlineEvent::Refused(uri));
                Ok(())
            })), t)?;

            // The relay's question for its password. A website that asks for one gets none.
            let s = self.clone();
            web.cast::<ICoreWebView2_10>()?.add_BasicAuthenticationRequested(&BasicAuthenticationRequestedEventHandler::create(Box::new(move |_, a| {
                let Some(a) = a else { return Ok(()) };
                let mut challenge = PWSTR::null();
                a.Challenge(&mut challenge)?;
                let challenge = take(challenge);
                match s.relay.borrow().as_ref().filter(|r| challenge.contains(&r.realm)) {
                    Some(r) => {
                        let answer = a.Response()?;
                        answer.SetUserName(&HSTRING::from(&r.user))?;
                        answer.SetPassword(&HSTRING::from(&r.password))
                    }
                    None => a.SetCancel(true),
                }
            })), t)?;
            let s = self.clone();
            web.cast::<ICoreWebView2_14>()?.add_ServerCertificateErrorDetected(&ServerCertificateErrorDetectedEventHandler::create(Box::new(move |_, a| {
                let Some(a) = a else { return Ok(()) };
                a.SetAction(COREWEBVIEW2_SERVER_CERTIFICATE_ERROR_ACTION_CANCEL)?;
                let mut uri = PWSTR::null();
                a.RequestUri(&mut uri)?;
                *s.bad_certificate.borrow_mut() = host_of(&take(uri)).into();
                Ok(())
            })), t)?;
            web.cast::<ICoreWebView2_5>()?.add_ClientCertificateRequested(&ClientCertificateRequestedEventHandler::create(Box::new(|_, a| {
                if let Some(a) = a {
                    a.SetCancel(true)?;
                    a.SetHandled(true)?;
                }
                Ok(())
            })), t)?;
            web.cast::<ICoreWebView2_27>()?.add_ScreenCaptureStarting(&ScreenCaptureStartingEventHandler::create(Box::new(|_, a| {
                if let Some(a) = a {
                    a.SetCancel(true)?;
                    a.SetHandled(true)?;
                }
                Ok(())
            })), t)?;
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_web_addresses_are_opened() {
        for a in ["http://a.com", "HTTPS://a.com/x?y#z", "https://[2606:4700::1111]/"] {
            assert!(is_web(a), "{a}");
        }
        for a in ["", "a.com", "http://", "https:///x", "http:a.com", "file:///C:/Windows/win.ini", "C:\\x.html", "about:blank", "data:text/html,x", "javascript:alert(1)", "edge://settings", "view-source:http://a.com", "http://a.com\n", "ñttp://a.com"] {
            assert!(!is_web(a), "{a}");
        }
        assert!(!is_web(&format!("http://a.com/{}", "x".repeat(ADDRESS_MOST))));
    }

    #[test]
    fn a_frame_cannot_name_another_session() {
        assert_eq!(session_of(r#"{"sessionId":"0A1B","targetInfo":{"url":"http://a.com"},"waitingForDebugger":true}"#), Some("0A1B"));
        assert_eq!(session_of(r#"{"targetInfo":{"title":"\"sessionId\":\"EVIL\"","type":"iframe"},"sessionId":"0A1B"}"#), Some("0A1B"));
        for bad in ["{}", r#"{"sessionId":""}"#, r#"{"sessionId":"a b"}"#] {
            assert_eq!(session_of(bad), None, "{bad}");
        }
    }

    #[test]
    fn the_host_is_the_real_one() {
        for (a, h) in [("http://a.com", "a.com"), ("https://a.com:8080/x@y.com", "a.com"), ("https://bank.com@evil.com/", "evil.com"), ("http://[::1]:80/", "::1"), ("http://a.com?@b.com", "a.com")] {
            assert_eq!(host_of(a), h, "{a}");
        }
    }
}
