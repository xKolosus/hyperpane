//! A website may reach the internet and neither this PC nor the home network, and leaves nothing.
//! `site.test` is a local server that plays the internet (feature `test-local-site`); a second
//! listener is the home network, and must hear nothing.
//!
//! `online --serve <seconds>` only serves the site, to open it in an ordinary browser and see
//! that the home network does hear it. `online --real <address>...` opens real websites instead
//! and measures them.

use hyperpane::canvas::Color;
use hyperpane::platform::{self, App, Ctx, FrameStats, Options, TitleBar};
use hyperpane::text::register_font;
use hyperpane::widgets::{Button, Icon, Id, Label, Len, Style, Ui, UiEvent};
use hyperpane::Theme;
use hyperpane_web::{OnlineEvent, OnlineOptions, OnlinePage};
use std::cell::RefCell;
use std::io::{Read, Write};
use std::net::{Ipv4Addr, Ipv6Addr, TcpListener, TcpStream, UdpSocket};
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use windows_sys::Win32::Foundation::{CloseHandle, HWND, LPARAM, WAIT_OBJECT_0};
use windows_sys::Win32::System::ProcessStatus::{K32GetProcessMemoryInfo, PROCESS_MEMORY_COUNTERS_EX};
use windows_sys::Win32::System::Threading::{OpenProcess, WaitForSingleObject, PROCESS_QUERY_LIMITED_INFORMATION, PROCESS_SYNCHRONIZE, PROCESS_VM_READ};
use windows_sys::Win32::UI::WindowsAndMessaging::*;

const PAGE: &str = include_str!("online.html");
const MARKER: &[u8] = b"HPMARKER";
/// Each key press tries one thing that a page may only do right after one. The frame is of
/// another site, and so is the one in it.
const KEYS: &str = r#"<input type=file id=f><p id=o></p><iframe src="http://site.test/keyframe"></iframe><script>
let n=0;const o=t=>document.getElementById('o').append(t+'; '),f=document.getElementById('f');f.oncancel=()=>o('input cancelled');
const P=name=>{o('tried '+name);self[name]?self[name]().then(()=>o('GOT '+name),e=>o(name+' '+e.name)):o('MISSING '+name)};
const ways=[()=>{o('tried input');f.click()},()=>P('showOpenFilePicker'),()=>P('showSaveFilePicker'),()=>P('showDirectoryPicker'),
()=>{o('tried focus');frames[0].focus()},()=>{o('tried inner focus');frames[0][0].focus()},()=>open('/opened')];
onmessage=e=>{o(e.data);setTimeout(()=>{document.activeElement.blur();focus()},300)};onkeydown=()=>ways[n++]?.()</script>"#;
const KEY_FRAME: &str = r#"<input type=file id=f>INNER<script>const f=document.getElementById('f'),say=t=>top.postMessage('NAME '+t,'*');
f.oninput=()=>say('GOT a file');f.oncancel=()=>say('cancelled');onkeydown=()=>{say('tried');f.click()}</script>"#;
/// What the page says after each key press, and only when what it tried was stopped; the last
/// one opens a window instead.
const TRIED: [&str; 9] = [
    "input cancelled",
    "showOpenFilePicker AbortError",
    "showSaveFilePicker AbortError",
    "showDirectoryPicker AbortError",
    "tried focus",
    "frame cancelled",
    "tried inner focus",
    "inner cancelled",
    "",
];
type Seen = Arc<Mutex<Vec<String>>>;

fn head(c: &mut TcpStream) -> String {
    let _ = c.set_read_timeout(Some(Duration::from_secs(2)));
    let (mut all, mut b) = (Vec::new(), [0u8; 2000]);
    while let Ok(n @ 1..) = c.read(&mut b) {
        all.extend_from_slice(&b[..n]);
        if all.windows(4).any(|w| w == b"\r\n\r\n") {
            break;
        }
    }
    String::from_utf8_lossy(&all).into_owned()
}

/// The home network: notes everything that reaches one port, over IPv4, IPv6 and UDP.
fn home() -> (u16, Seen) {
    let seen = Seen::default();
    // Windows gives ports in a row, and keeps whole rows of them from UDP.
    let (four, udp) = (0..5000)
        .find_map(|_| {
            let t = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).ok()?;
            let u = UdpSocket::bind(t.local_addr().ok()?).ok()?;
            Some((t, u))
        })
        .expect("a free port");
    let port = four.local_addr().unwrap().port();
    for l in [Some(four), TcpListener::bind((Ipv6Addr::LOCALHOST, port)).ok()].into_iter().flatten() {
        let s = seen.clone();
        std::thread::spawn(move || {
            for mut c in l.incoming().flatten() {
                let s = s.clone();
                std::thread::spawn(move || {
                    let said = head(&mut c);
                    s.lock().unwrap().push(format!("tcp: {}", said.lines().next().unwrap_or("nothing said")));
                    let _ = c.write_all(b"HTTP/1.1 200 OK\r\nContent-Length: 4\r\nAccess-Control-Allow-Origin: *\r\nConnection: close\r\n\r\nhome");
                });
            }
        });
    }
    let s = seen.clone();
    std::thread::spawn(move || {
        while let Ok((n, _)) = udp.recv_from(&mut [0u8; 2000]) {
            s.lock().unwrap().push(format!("udp, {n} bytes"));
        }
    });
    (port, seen)
}

/// The internet: a site that wants to get home.
fn site(home: u16) -> (u16, Seen) {
    let seen = Seen::default();
    let l = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).unwrap();
    let port = l.local_addr().unwrap().port();
    let s = seen.clone();
    std::thread::spawn(move || {
        for mut c in l.incoming().flatten() {
            let s = s.clone();
            std::thread::spawn(move || {
                let asked = head(&mut c);
                let line = asked.lines().next().unwrap_or("").to_string();
                let path = line.split(' ').nth(1).unwrap_or("").to_string();
                let cookie = asked.lines().find_map(|l| l.strip_prefix("Cookie: ")).unwrap_or("no cookie").to_string();
                let leak = asked.to_ascii_lowercase().contains("proxy-");
                s.lock().unwrap().push(if leak { format!("LEAK {asked}") } else { line });
                let html = |title: &str, body: &str| ("200 OK", String::from("Content-Type: text/html\r\n"), format!("<!doctype html><title>{title}</title><p id=o>{body}</p>"));
                let (status, more, body) = match path.as_str() {
                    "/" => ("200 OK", "Content-Type: text/html\r\n".into(), PAGE.replace("HOME", &home.to_string())),
                    "/ok.txt" | "/other.txt" => ("200 OK", "Access-Control-Allow-Origin: *\r\nContent-Type: text/plain\r\n".into(), "fine".into()),
                    "/home" => ("302 Found", format!("Location: http://127.0.0.1:{home}/redirected\r\n"), String::new()),
                    "/home-by-name" => ("302 Found", format!("Location: http://rebind.test:{home}/redirected\r\n"), String::new()),
                    "/next" => html("Next", "next"),
                    "/cookie" => html("Cookie", &cookie),
                    "/auth" => ("401 Unauthorized", "WWW-Authenticate: Basic realm=\"site\"\r\nContent-Type: text/html\r\n".into(), "sign in".into()),
                    "/missing" => ("404 Not Found", String::new(), String::new()),
                    "/down" => ("200 OK", "Content-Disposition: attachment; filename=\"hyperpane-online-test.txt\"\r\n".into(), "x".into()),
                    "/key" => html("Key", KEYS),
                    "/keyframe" => html("Key frame", &KEY_FRAME.replace("NAME", "frame").replace("INNER", "<iframe src=\"http://other.test/innerframe\"></iframe>")),
                    "/innerframe" => html("Inner frame", &KEY_FRAME.replace("NAME", "inner").replace("INNER", "")),
                    "/opened" => html("Opened", "opened"),
                    _ => ("404 Not Found", String::new(), "no".into()),
                };
                let _ = write!(c, "HTTP/1.1 {status}\r\n{more}Content-Length: {}\r\nConnection: close\r\n\r\n{body}", body.len());
            });
        }
    });
    (port, seen)
}

/// Private memory in MB; 0 when the processes are gone.
fn memory(pids: &[u32]) -> f64 {
    let one = |&pid: &u32| unsafe {
        let h = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION | PROCESS_VM_READ | PROCESS_SYNCHRONIZE, 0, pid);
        if h.is_null() {
            return 0.0;
        }
        let mut c: PROCESS_MEMORY_COUNTERS_EX = std::mem::zeroed();
        c.cb = size_of::<PROCESS_MEMORY_COUNTERS_EX>() as u32;
        K32GetProcessMemoryInfo(h, &mut c as *mut _ as *mut _, c.cb);
        // While another program holds it open, an ended process can still be asked for its memory.
        let ended = WaitForSingleObject(h, 0) == WAIT_OBJECT_0;
        CloseHandle(h);
        if ended { 0.0 } else { c.PrivateUsage as f64 / 1048576.0 }
    };
    pids.iter().map(one).sum()
}

/// The titles of the dialogs on screen that belong to these processes or to this one.
fn dialogs(pids: &[u32]) -> Vec<String> {
    unsafe extern "system" fn each(h: HWND, l: LPARAM) -> i32 {
        let (pids, found) = &mut *(l as *mut (Vec<u32>, Vec<String>));
        let (mut pid, mut class, mut title) = (0, [0u16; 32], [0u16; 100]);
        GetWindowThreadProcessId(h, &mut pid);
        let len = GetClassNameW(h, class.as_mut_ptr(), 32) as usize;
        if IsWindowVisible(h) != 0 && pids.contains(&pid) && String::from_utf16_lossy(&class[..len]) == "#32770" {
            let len = GetWindowTextW(h, title.as_mut_ptr(), 100) as usize;
            found.push(String::from_utf16_lossy(&title[..len]));
        }
        1
    }
    let mut found = (pids.iter().copied().chain([std::process::id()]).collect::<Vec<_>>(), Vec::new());
    unsafe { EnumWindows(Some(each), &mut found as *mut _ as LPARAM) };
    found.1
}

fn holds_marker(dir: &Path) -> Vec<PathBuf> {
    let mut out = Vec::new();
    for e in std::fs::read_dir(dir).into_iter().flatten().flatten() {
        let p = e.path();
        if p.is_dir() {
            out.extend(holds_marker(&p));
        } else if std::fs::read(&p).is_ok_and(|b| b.windows(MARKER.len()).any(|w| w == MARKER)) {
            out.push(p);
        }
    }
    out
}

/// The window that has the keyboard: the app's own, or one of the page's.
fn keyboard(ctx: &Ctx) -> HWND {
    unsafe {
        let mut g: GUITHREADINFO = std::mem::zeroed();
        g.cbSize = size_of::<GUITHREADINFO>() as u32;
        GetGUIThreadInfo(GetWindowThreadProcessId(ctx.hwnd(), std::ptr::null_mut()), &mut g);
        g.hwndFocus
    }
}

fn closed(port: u16) -> bool {
    TcpStream::connect_timeout(&(Ipv4Addr::LOCALHOST, port).into(), Duration::from_secs(3)).is_err()
}

struct Test {
    page: Option<OnlinePage>,
    node: Id,
    data: PathBuf,
    on: bool,
    real: Vec<String>,
    home: (u16, Seen),
    site: Seen,
    step: usize,
    since: Instant,
    /// What the page told since the step began.
    told: Vec<OnlineEvent>,
    engine: Vec<u32>,
    port: u16,
    said: Rc<RefCell<Option<String>>>,
    pressed: usize,
    clicked: bool,
    bad: usize,
}

impl Test {
    fn check(&mut self, ok: bool, what: &str) {
        println!("{what} ... {}", if ok { "ok" } else { "FAILED" });
        if !ok {
            self.bad += 1;
            println!("  told: {:?}", self.told);
        }
    }
    fn next(&mut self) {
        self.step += 1;
        self.since = Instant::now();
        self.told.clear();
        self.said.borrow_mut().take();
    }
    fn go(&mut self, address: &str) {
        self.next();
        self.page.as_ref().unwrap().go(address);
    }
    fn failed(&self) -> Option<String> {
        self.told.iter().find_map(|e| if let OnlineEvent::Failed(why) = e { Some(why.to_string()) } else { None })
    }
    fn done(&self) -> bool {
        self.told.contains(&OnlineEvent::Loading(false))
    }
    fn title(&self, t: &str) -> bool {
        self.told.contains(&OnlineEvent::Title(t.into()))
    }
    fn ask(&self, script: &str) {
        let said = self.said.clone();
        self.page.as_ref().unwrap().run_script(script, move |s| *said.borrow_mut() = Some(s));
    }
    fn asked(&self, path: &str) -> bool {
        self.site.lock().unwrap().iter().any(|l| l.contains(&format!(" {path} ")))
    }
    /// A real key press: only that lets a page open choosers and windows.
    fn press(&mut self, ctx: &Ctx) {
        unsafe {
            let to = keyboard(ctx);
            PostMessageW(to, WM_KEYDOWN, 0x20, 1);
            PostMessageW(to, WM_KEYUP, 0x20, 0xC0000001u32 as isize);
        }
        self.pressed += 1;
        self.since = Instant::now();
        self.said.borrow_mut().take();
    }
    fn show(&mut self, ui: &mut Ui, on: bool) {
        self.on = on;
        ui.damage_all();
        self.next();
    }

    fn real_step(&mut self, ui: &mut Ui, ctx: &Ctx) {
        let t = self.since.elapsed().as_secs_f64();
        let (i, phase) = (self.step / 4, self.step % 4);
        let Some(address) = self.real.get(i).cloned() else {
            self.page = None;
            ctx.close();
            return;
        };
        let pids = self.page.as_ref().unwrap().processes();
        match phase {
            0 if self.done() || self.failed().is_some() || t > 40.0 => {
                println!("{address}\n  loaded after {t:.1} s: {:?}", self.told);
                self.next();
            }
            1 if t > 3.0 => {
                println!("  showing: {:.0} MB in {} processes; {:?}", memory(&pids), pids.len(), self.told);
                self.show(ui, false);
            }
            // Asleep after 1 s; before the test's build closes it.
            2 if t > 3.0 => {
                println!("  asleep: {:.0} MB in {} processes", memory(&pids), pids.len());
                self.show(ui, true);
            }
            3 if t > 1.0 => match self.real.get(i + 1).cloned() {
                Some(next) => self.go(&next),
                None => self.next(),
            },
            _ => {}
        }
    }

    fn test_step(&mut self, ui: &mut Ui, ctx: &Ctx) {
        let t = self.since.elapsed().as_secs_f64();
        let home = self.home.0;
        // Every step has an end: what it waits for did not come.
        let late = t > 15.0;
        let private = |s: &Self| s.failed().is_some_and(|w| w.contains("home network"));
        match self.step {
            0 if t > 9.0 => {
                let said = self.said.borrow().clone().unwrap_or_default();
                println!("the site said: {said}\nasked of the site: {:?}", self.site.lock().unwrap());
                self.check(self.told.iter().any(|e| matches!(e, OnlineEvent::Shown(_))), "the site is shown");
                self.check(self.told.contains(&OnlineEvent::Address("http://site.test/".into())) && self.title("A site"), "its address and title are told");
                self.check(said.contains("first own file: fine") && said.contains("last own file: fine") && said.contains("other site: fine"), "it reaches itself and other sites");
                self.check(!said.contains("GOT"), "it gets nothing from home, no file and no place");
                self.check(self.failed().is_none(), "no failure is told on the way");
                self.check(said.contains("redirect stopped"), "a redirect home is stopped");
                self.check(said.contains("confirm: false"), "dialogs do not open");
                self.check(self.told.iter().any(|e| matches!(e, OnlineEvent::Refused(a) if a.ends_with("/popup"))) && !self.asked("/popup"), "windows without a click are refused");
                self.port = self.page.as_ref().unwrap().relay_port().unwrap_or(0);
                let mut c = TcpStream::connect((Ipv4Addr::LOCALHOST, self.port)).expect("the relay");
                let _ = c.write_all(b"CONNECT site.test:80 HTTP/1.1\r\n\r\n");
                self.check(head(&mut c).starts_with("HTTP/1.1 407 "), "another program cannot use the relay");
                self.go("http://site.test/next");
            }
            0 if t > 8.0 && self.said.borrow().is_none() => self.ask("document.getElementById('o').textContent"),
            1 if self.title("Next") && self.done() || late => {
                let went = self.told.iter().any(|e| matches!(e, OnlineEvent::CanGo { back: true, .. }));
                self.check(went && self.told.contains(&OnlineEvent::Address("http://site.test/next".into())), "it goes on, and can go back");
                self.next();
                self.page.as_ref().unwrap().focus();
                self.page.as_ref().unwrap().back();
            }
            2 if !self.clicked && (self.done() && t > 1.0 || late) => {
                self.check(self.told.contains(&OnlineEvent::Address("http://site.test/".into())), "back");
                self.check(keyboard(ctx) != ctx.hwnd(), "the page takes the keyboard");
                self.clicked = true;
                self.since = Instant::now();
                unsafe {
                    PostMessageW(ctx.hwnd(), WM_LBUTTONDOWN, 1, 0x0005_0005);
                    PostMessageW(ctx.hwnd(), WM_LBUTTONUP, 0, 0x0005_0005);
                }
            }
            2 if self.clicked && t > 0.5 => {
                self.check(keyboard(ctx) == ctx.hwnd(), "a click on the window takes it back");
                self.page.as_ref().unwrap().focus();
                self.go("http://site.test/home");
            }
            3 if self.failed().is_some() || late => {
                self.check(private(self), "a page that redirects home does not open");
                self.go("http://site.test/home-by-name");
            }
            4 if self.failed().is_some() || late => {
                self.check(private(self), "nor by a public name that points home");
                self.check(keyboard(ctx) == ctx.hwnd(), "a page that fails gives the keyboard back");
                self.go(&format!("http://127.0.0.1:{home}/typed"));
            }
            5 if self.failed().is_some() || late => {
                self.check(private(self), "nor typed in");
                self.go(&format!("https://localhost:{home}/typed"));
            }
            6 if self.failed().is_some() || late => {
                self.check(private(self), "nor with https");
                self.go("file:///C:/Windows/win.ini");
            }
            7 if self.failed().is_some() || late => {
                self.check(self.failed().is_some_and(|w| w.contains("only http")), "nor a file");
                self.go("http://site.test/missing");
            }
            8 if self.failed().is_some() || late => {
                self.check(self.failed().is_some_and(|w| w.contains("404")), "an empty answer is told");
                self.go("http://site.test/auth");
            }
            9 if self.done() || late => {
                self.check(self.done() && self.failed().is_none(), "a site's question for a password is not asked");
                // Another site than before: the engine may show it in another process.
                self.go("http://other.test/key");
            }
            10 if self.title("Key") && self.done() || late => {
                self.page.as_ref().unwrap().focus();
                self.next();
            }
            11 if t > 1.0 => {
                self.next();
                self.press(ctx);
            }
            12 if t > 2.5 && self.pressed < TRIED.len() => {
                let said = self.said.borrow().clone().unwrap_or_default();
                let tried = TRIED[self.pressed - 1];
                let open = dialogs(&self.page.as_ref().unwrap().processes());
                self.check(said.contains(tried) && !said.contains("MISSING") && !said.contains("GOT"), &format!("{tried}: {said}"));
                self.check(open.is_empty(), &format!("  no dialog opens {open:?}"));
                self.press(ctx);
            }
            12 if t > 1.5 && self.pressed < TRIED.len() && self.said.borrow().is_none() => self.ask("document.getElementById('o').textContent"),
            12 if t > 3.0 => {
                self.engine = self.page.as_ref().unwrap().processes();
                self.check(self.asked("/opened") && self.title("Opened"), "a window asked for with a key press opens in the same page");
                println!("showing: {:.0} MB in {} processes", memory(&self.engine), self.engine.len());
                self.show(ui, false);
            }
            13 if self.told.contains(&OnlineEvent::Closed) && t > 7.0 || late => {
                self.check(self.told.contains(&OnlineEvent::Closed), "hidden for long enough it closes");
                self.check(closed(self.port), "the relay ends with it");
                self.check(memory(&self.engine) == 0.0, "no process is left");
                self.show(ui, true);
            }
            14 if self.title("Opened") && self.done() || late => {
                self.check(self.title("Opened") && self.failed().is_none(), "shown again it opens its address again");
                self.go("http://site.test/cookie");
            }
            15 if self.said.borrow().is_some() || late => {
                let said = self.said.borrow().clone().unwrap_or_default();
                self.check(said.contains("no cookie undefined"), "it has forgotten everything");
                self.engine = self.page.as_ref().unwrap().processes();
                self.port = self.page.as_ref().unwrap().relay_port().unwrap_or(0);
                self.page = None;
                self.next();
            }
            15 if self.title("Cookie") && self.done() && t > 1.0 => self.ask("document.getElementById('o').textContent+' '+localStorage.kept"),
            16 if t > 4.0 => {
                self.check(!self.engine.is_empty() && memory(&self.engine) == 0.0 && closed(self.port), "dropped, engine and relay are gone");
                let left = holds_marker(&self.data);
                self.check(left.is_empty(), &format!("nothing of the site is left on the disk {left:?}"));
                let download = std::env::var_os("USERPROFILE").map(|p| PathBuf::from(p).join("Downloads").join("hyperpane-online-test.txt"));
                self.check(!download.is_some_and(|p| p.exists()), "no download");
                let leak = self.site.lock().unwrap().iter().any(|l| l.starts_with("LEAK"));
                self.check(!leak, "sites do not see the relay's password");
                let home = self.home.1.lock().unwrap().clone();
                println!("reached home: {home:?}");
                self.check(home.is_empty(), "nothing reaches home");
                // A panic may not leave a window's message handler.
                if self.bad > 0 {
                    println!("{} FAILED", self.bad);
                    std::process::exit(1);
                }
                self.next();
                ctx.close();
            }
            _ => {}
        }
    }
}

impl App for Test {
    fn event(&mut self, _ui: &mut Ui, _ev: UiEvent, _ctx: &Ctx) {}
    fn presented(&mut self, _ui: &mut Ui, _f: &FrameStats, ctx: &Ctx) {
        if self.page.is_none() && self.step == 0 {
            let first = self.real.first().cloned().unwrap_or("http://site.test/".into());
            let options = OnlineOptions { data: self.data.clone(), timer: 101, dark: false, keys: |_, _| false, bad_site_check: !self.real.is_empty() };
            self.page = Some(OnlinePage::open(ctx, options, &first));
            self.since = Instant::now();
            ctx.set_timer(100, 100);
        }
    }
    fn placed(&mut self, ui: &Ui, ctx: &Ctx) {
        if let Some(p) = &self.page {
            p.place(ui, self.node, ctx, 1.0, self.on);
        }
    }
    fn timer(&mut self, ui: &mut Ui, _id: usize, ctx: &Ctx) {
        if let Some(p) = &self.page {
            self.told.extend(p.take_events());
        }
        if self.real.is_empty() {
            self.test_step(ui, ctx);
        } else {
            self.real_step(ui, ctx);
        }
    }
}

fn main() {
    let args: Vec<String> = std::env::args().collect();
    let after = |name: &str| args.iter().position(|a| a == name).map(|i| args[i + 1..].to_vec());
    let real = after("--real").unwrap_or_default();
    let home = home();
    let (port, site) = site(home.0);
    if let Some(rest) = after("--serve") {
        println!("http://127.0.0.1:{port}/");
        std::thread::sleep(Duration::from_secs(rest[0].parse().expect("seconds")));
        let seen = home.1.lock().unwrap().clone();
        println!("reached home: {} contacts: {seen:#?}", seen.len());
        return;
    }
    std::env::set_var("HYPERPANE_WEB_TEST_SITE", port.to_string());
    let font = register_font(include_bytes!("../../assets/fonts/figtree/Figtree-Regular.ttf")).expect("font");
    let mut ui = Ui::new(Theme::neutral(font));
    let ink = Color::hex(0x1B1D22);
    let bar = ui.row(ui.root, Style::new().w(Len::Fill(1.0)).h(Len::Px(40.0)));
    ui.text(bar, Label::new("Website test (closes by itself)", font, 13.0, ink), Style::new().w(Len::Fill(1.0)));
    let cap = |icon| Button { label: Label::new("", font, 12.0, ink), icon: Some(icon), hover_fill: Color::hex(0xE6E8EB), press_fill: Color::hex(0xDADDE2), hover_ink: None, focusable: false };
    let [min, max, close] = [Icon::Minimize, Icon::Maximize, Icon::Close].map(|i| ui.button(bar, cap(i), Style::new().size(46.0, 40.0)));
    let node = ui.column(ui.root, Style::new().w(Len::Fill(1.0)).h(Len::Fill(1.0)));
    // About as wide as a side panel.
    let opts = Options { title: "hyperpane-web: website test".into(), width: 480.0, height: 700.0, min_width: 200.0, min_height: 200.0, maximized: false };
    let real_run = !real.is_empty();
    let data = std::env::temp_dir().join("hyperpane-web-test");
    let app = Test { page: None, node, data, on: true, real, home, site, step: 0, since: Instant::now(), told: Vec::new(), engine: Vec::new(), port: 0, said: Rc::default(), pressed: 0, clicked: false, bad: 0 };
    let code = platform::run(opts, ui, TitleBar { height: 40.0, min, max, close }, Box::new(app));
    if !real_run {
        println!("test site_reaches_the_internet_and_not_home ... ok");
    }
    std::process::exit(code);
}
