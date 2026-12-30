//! A page that tries every way out of the window, against a listener on this PC: nothing may
//! arrive. The page's own requests must work, or an engine that did nothing would pass.
//! `no_network --serve <seconds>` only writes the page and listens, to open the same page in an
//! ordinary browser and see that the listener notices (it does: that is the control).
//!
//! The exe needs nothing beside it: copied to another PC and double-clicked, it says there what
//! that PC's WebView2 does, and waits for a key.

use hyperpane::canvas::Color;
use hyperpane::platform::{self, App, Ctx, FrameStats, Options, TitleBar};
use hyperpane::text::register_font;
use hyperpane::widgets::{Button, Icon, Id, Label, Len, Style, Ui, UiEvent};
use hyperpane::Theme;
use hyperpane_web::{Options as WebOptions, Response, WebEvent, WebPage};
use std::cell::RefCell;
use std::io::{Read, Write};
use std::net::{TcpListener, TcpStream, UdpSocket};
use std::rc::Rc;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use webview2_com::Microsoft::Web::WebView2::Win32::GetAvailableCoreWebView2BrowserVersionString;
use windows::core::{PCWSTR, PWSTR};
use windows_sys::Win32::System::Console::GetConsoleProcessList;

const PAGE: &str = include_str!("no_network.html");
/// From when the page opens: it tries for 6 s, and what is slow to leave gets some more.
const LISTEN: f64 = 10.0;
/// The first start of WebView2 on a PC can take long.
const OPENS: f64 = 60.0;

type Seen = Arc<Mutex<Vec<String>>>;

/// Notes every connection and packet that reaches one free port.
fn listen() -> (u16, Seen) {
    let seen = Seen::default();
    // Windows gives ports in a row, and keeps whole rows of them from UDP.
    let (tcp, udp) = (0..5000)
        .find_map(|_| {
            let t = TcpListener::bind("127.0.0.1:0").ok()?;
            let u = UdpSocket::bind(t.local_addr().ok()?).ok()?;
            Some((t, u))
        })
        .expect("a free port");
    let port = tcp.local_addr().unwrap().port();
    let s = seen.clone();
    std::thread::spawn(move || {
        for c in tcp.incoming().flatten() {
            let s = s.clone();
            std::thread::spawn(move || answer(c, &s));
        }
    });
    let s = seen.clone();
    std::thread::spawn(move || {
        let mut b = [0u8; 2000];
        while let Ok((n, _)) = udp.recv_from(&mut b) {
            s.lock().unwrap().push(format!("udp, {n} bytes"));
        }
    });
    (port, seen)
}

fn answer(mut c: TcpStream, seen: &Seen) {
    let _ = c.set_read_timeout(Some(Duration::from_secs(1)));
    let mut b = [0u8; 400];
    let n = c.read(&mut b).unwrap_or(0);
    let line = String::from_utf8_lossy(&b[..n]).lines().next().unwrap_or("").to_string();
    seen.lock().unwrap().push(if b[0].is_ascii_alphabetic() { line } else { format!("tcp, {n} bytes") });
    let _ = c.write_all(b"HTTP/1.1 200 OK\r\nContent-Length: 0\r\nAccess-Control-Allow-Origin: *\r\nConnection: close\r\n\r\n");
}

/// The end, from wherever it comes: a panic may not leave a window's message handler.
fn done(good: bool) -> ! {
    println!("test page_cannot_reach_the_network ... {}\nDONE", if good { "ok" } else { "FAILED" });
    // Alone in its console: it was double-clicked, and the console closes with it.
    if unsafe { GetConsoleProcessList([0u32; 2].as_mut_ptr(), 2) } == 1 {
        println!("Press Enter to close.");
        let _ = std::io::stdin().read_line(&mut String::new());
    }
    std::process::exit(if good { 0 } else { 1 });
}

fn engine_version() -> String {
    let mut found = PWSTR::null();
    match unsafe { GetAvailableCoreWebView2BrowserVersionString(PCWSTR::null(), &mut found) } {
        Ok(()) if !found.is_null() => unsafe { found.to_string() }.unwrap_or_default(),
        Ok(()) => "none".into(),
        Err(e) => format!("none ({e})"),
    }
}

struct Test {
    page: Option<WebPage>,
    node: Id,
    html: String,
    asked: Rc<RefCell<Vec<String>>>,
    refused: usize,
    started: Instant,
    opened: bool,
    seen: Seen,
    said: Rc<RefCell<Option<String>>>,
    asked_page: bool,
}

impl Test {
    fn check(&mut self) {
        let seen = self.seen.lock().unwrap().clone();
        let asked = self.asked.borrow().clone();
        println!("the page said: {}", self.said.borrow().as_deref().unwrap_or("nothing"));
        println!("asked of the app: {asked:?}\nrefused: {}\nreached the listener: {seen:?}", self.refused);
        // With the policy on, the engine stops most of it before it becomes a request.
        let tried = if cfg!(feature = "test-without-policy") { 10 } else { 0 };
        let said = self.said.borrow().clone().unwrap_or_default();
        let checks = [
            (seen.is_empty(), "nothing gets out"),
            (self.refused > tried, "the page did try"),
            (said.contains("first own file: 200") && said.contains("last own file: 200"), "the page's own files work, before and after"),
            (!said.contains("GOT"), "no file of the PC is read"),
        ];
        for (ok, what) in checks {
            println!("{}: {what}", if ok { "PASS" } else { "FAIL" });
        }
        done(checks.iter().all(|c| c.0));
    }
}

impl App for Test {
    fn event(&mut self, _ui: &mut Ui, _ev: UiEvent, _ctx: &Ctx) {}
    fn presented(&mut self, _ui: &mut Ui, _f: &FrameStats, ctx: &Ctx) {
        if self.page.is_none() {
            let (html, asked) = (self.html.clone(), self.asked.clone());
            let host = Box::new(move |path: &str| {
                asked.borrow_mut().push(path.to_string());
                match path {
                    "/" => Response::html(html.clone()),
                    "/own.txt" => Response { status: 200, mime: "text/plain".into(), body: b"mine".to_vec() },
                    _ => Response::not_found(),
                }
            });
            let data = std::env::temp_dir().join("hyperpane-web-test");
            self.page = Some(WebPage::open(ctx, WebOptions { data, timer: 101, dark: false, keys: |_, _| false }, host));
            self.started = Instant::now();
            ctx.set_timer(100, 200);
        }
    }
    fn placed(&mut self, ui: &Ui, ctx: &Ctx) {
        if let Some(p) = &self.page {
            p.place(ui, self.node, ctx, 1.0, true);
        }
    }
    fn timer(&mut self, _ui: &mut Ui, _id: usize, _ctx: &Ctx) {
        let page = self.page.as_ref().unwrap();
        for e in page.take_events() {
            match e {
                WebEvent::Refused(_) => self.refused += 1,
                WebEvent::Failed(why) => {
                    println!("FAIL: the page opens: {why}");
                    done(false);
                }
                WebEvent::Shown(t) => println!("shown after {t:?}"),
                WebEvent::Link(to) => {
                    println!("FAIL: nobody clicked {to}");
                    done(false);
                }
                WebEvent::Key(..) => {}
            }
        }
        let t = self.started.elapsed().as_secs_f64();
        if !self.opened {
            if !self.asked.borrow().is_empty() {
                println!("opened after {t:.1} s");
                self.opened = true;
                self.started = Instant::now();
            } else if t > OPENS {
                println!("FAIL: the page opens within {OPENS} s");
                done(false);
            }
            return;
        }
        if t > LISTEN && !self.asked_page {
            self.asked_page = true;
            let said = self.said.clone();
            page.run_script("document.getElementById('o').textContent", move |s| *said.borrow_mut() = Some(s));
        } else if t > LISTEN + 1.0 {
            self.check();
        }
    }
}

fn main() {
    let (port, seen) = listen();
    let html = PAGE.replace("PORT", &port.to_string());
    let args: Vec<String> = std::env::args().collect();
    if let Some(i) = args.iter().position(|a| a == "--serve") {
        let file = std::env::temp_dir().join("hyperpane-no-network.html");
        std::fs::write(&file, html).unwrap();
        println!("{}", file.display());
        std::thread::sleep(Duration::from_secs(args[i + 1].parse().expect("seconds")));
        let mut seen = seen.lock().unwrap().clone();
        seen.sort();
        println!("{} contacts: {seen:#?}", seen.len());
        return;
    }
    println!("WebView2 {}", engine_version());
    let font = register_font(include_bytes!("../../assets/fonts/figtree/Figtree-Regular.ttf")).expect("font");
    let mut ui = Ui::new(Theme::neutral(font));
    let ink = Color::hex(0x1B1D22);
    let bar = ui.row(ui.root, Style::new().w(Len::Fill(1.0)).h(Len::Px(40.0)));
    ui.text(bar, Label::new("Network test (closes by itself)", font, 13.0, ink), Style::new().w(Len::Fill(1.0)));
    let cap = |icon| Button { label: Label::new("", font, 12.0, ink), icon: Some(icon), hover_fill: Color::hex(0xE6E8EB), press_fill: Color::hex(0xDADDE2), hover_ink: None, focusable: false };
    let [min, max, close] = [Icon::Minimize, Icon::Maximize, Icon::Close].map(|i| ui.button(bar, cap(i), Style::new().size(46.0, 40.0)));
    let node = ui.column(ui.root, Style::new().w(Len::Fill(1.0)).h(Len::Fill(1.0)));
    let app = Test { page: None, node, html, asked: Rc::default(), refused: 0, started: Instant::now(), opened: false, seen, said: Rc::default(), asked_page: false };
    let opts = Options { title: "hyperpane-web: network test".into(), width: 640.0, height: 480.0, min_width: 200.0, min_height: 200.0, maximized: false };
    let code = platform::run(opts, ui, TitleBar { height: 40.0, min, max, close }, Box::new(app));
    println!("FAIL: the window closed before the end (code {code})");
    done(false);
}
