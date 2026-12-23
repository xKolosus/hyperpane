//! What an online page's traffic goes through: a proxy inside the app that lets it reach the
//! internet and neither this PC nor the home network.
//!
//! Looking at the addresses a page asks for is not enough. A public name can point at a private
//! address, and can point there only the second time it is asked. So the relay looks the name up
//! itself and connects to exactly the address it checked. TLS goes through untouched: of an
//! `https` site the relay knows the name and the port.
//!
//! It listens on 127.0.0.1 only and asks for a password made anew each time, which the engine
//! gets through its own event: another program on this PC is turned away. It ends when dropped.

use std::collections::{HashMap, VecDeque};
use std::io::{Error, ErrorKind, Read, Result, Write};
use std::net::{IpAddr, Ipv4Addr, Ipv6Addr, Shutdown, SocketAddr, TcpListener, TcpStream, ToSocketAddrs, UdpSocket};
use std::sync::atomic::{AtomicBool, AtomicU16, AtomicU64, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::thread::{Builder, JoinHandle};
use std::time::Duration;

const HEAD_MOST: usize = 64 * 1024;
const CONNECTIONS_MOST: usize = 128;
const CONNECT_WAIT: Duration = Duration::from_secs(6);
const HEAD_WAIT: Duration = Duration::from_secs(30);
/// Enough for a name lookup; the default would be 2 MB for each of the two threads of a connection.
const STACK: usize = 256 * 1024;

/// The port used last, taken again if it is free: the engine's switches name it, and an engine
/// still ending refuses a new page with other switches.
static LAST_PORT: AtomicU16 = AtomicU16::new(0);

#[link(name = "bcrypt")]
extern "system" {
    fn BCryptGenRandom(algorithm: *mut core::ffi::c_void, buffer: *mut u8, len: u32, flags: u32) -> i32;
}
const SYSTEM_PREFERRED_RNG: u32 = 2;

/// Why a site was not reached.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Why {
    /// It is this PC or on the home network.
    Private,
    NoSuchName,
    NoAnswer,
}

/// An address a name stands for. `site` is for tests only: a local server that plays the internet.
#[derive(Clone, Copy)]
pub(crate) struct Found {
    at: SocketAddr,
    site: bool,
}

type Find = fn(&str, u16) -> Vec<Found>;

pub(crate) struct Relay {
    pub(crate) port: u16,
    pub(crate) user: String,
    pub(crate) password: String,
    /// Named in the relay's question for the password: no website can know it.
    pub(crate) realm: String,
    inner: Arc<Inner>,
    listening: Option<JoinHandle<()>>,
}

struct Inner {
    realm: String,
    expected: String,
    find: Find,
    stop: AtomicBool,
    next: AtomicU64,
    open: Mutex<HashMap<u64, Vec<TcpStream>>>,
    refused: Mutex<VecDeque<(String, Why)>>,
}

fn held<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(PoisonError::into_inner)
}

fn random() -> Result<String> {
    let mut b = [0u8; 16];
    // Without good randomness there is no relay, so no page.
    match unsafe { BCryptGenRandom(std::ptr::null_mut(), b.as_mut_ptr(), b.len() as u32, SYSTEM_PREFERRED_RNG) } {
        0 => Ok(b.iter().map(|b| format!("{b:02x}")).collect()),
        e => Err(Error::other(format!("no random numbers: {e:#x}"))),
    }
}

impl Relay {
    pub(crate) fn start() -> Result<Self> {
        Self::start_with(find)
    }

    fn start_with(find: Find) -> Result<Self> {
        let last = LAST_PORT.load(Ordering::Relaxed);
        let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, last)).or_else(|_| TcpListener::bind((Ipv4Addr::LOCALHOST, 0)))?;
        let port = listener.local_addr()?.port();
        LAST_PORT.store(port, Ordering::Relaxed);
        let (user, password, realm) = (random()?, random()?, random()?);
        let inner = Arc::new(Inner {
            realm: realm.clone(),
            expected: format!("Basic {}", base64(format!("{user}:{password}").as_bytes())),
            find,
            stop: AtomicBool::new(false),
            next: AtomicU64::new(0),
            open: Mutex::default(),
            refused: Mutex::default(),
        });
        let me = inner.clone();
        let listening = Builder::new().name("web relay".into()).stack_size(STACK).spawn(move || {
            for c in listener.incoming() {
                if me.stop.load(Ordering::SeqCst) {
                    break;
                }
                let Ok(c) = c else {
                    std::thread::sleep(Duration::from_millis(20));
                    continue;
                };
                let me = me.clone();
                let _ = Builder::new().name("web relay".into()).stack_size(STACK).spawn(move || me.serve(c));
            }
        })?;
        Ok(Self { port, user, password, realm, inner, listening: Some(listening) })
    }

    /// Why this host was last not reached, if it was not.
    pub(crate) fn refusal(&self, host: &str) -> Option<Why> {
        held(&self.inner.refused).iter().rev().find(|(h, _)| h.eq_ignore_ascii_case(host)).map(|(_, why)| *why)
    }
}

impl Drop for Relay {
    fn drop(&mut self) {
        self.inner.stop.store(true, Ordering::SeqCst);
        for s in held(&self.inner.open).drain().flat_map(|(_, s)| s) {
            let _ = s.shutdown(Shutdown::Both);
        }
        // Wakes the listening thread, which then closes the port.
        let woken = TcpStream::connect_timeout(&(Ipv4Addr::LOCALHOST, self.port).into(), Duration::from_millis(500));
        if let (Ok(_), Some(t)) = (woken, self.listening.take()) {
            let _ = t.join();
        }
    }
}

impl Inner {
    fn serve(&self, c: TcpStream) {
        let id = self.next.fetch_add(1, Ordering::Relaxed);
        if self.keep(id, &c) {
            let _ = self.answer(id, c);
        }
        for s in held(&self.open).remove(&id).into_iter().flatten() {
            let _ = s.shutdown(Shutdown::Both);
        }
    }

    /// Remembers a stream so the end of the relay ends it. False: the relay has ended, or is full.
    fn keep(&self, id: u64, s: &TcpStream) -> bool {
        let Ok(s) = s.try_clone() else { return false };
        let mut open = held(&self.open);
        if self.stop.load(Ordering::SeqCst) || (open.len() >= CONNECTIONS_MOST && !open.contains_key(&id)) {
            return false;
        }
        open.entry(id).or_default().push(s);
        true
    }

    fn answer(&self, id: u64, mut c: TcpStream) -> Result<()> {
        c.set_nodelay(true)?;
        c.set_read_timeout(Some(HEAD_WAIT))?;
        let (head, mut more) = read_head(&mut c)?;
        let bad = || Error::from(ErrorKind::InvalidData);
        let mut lines = head.split("\r\n");
        let first: Vec<&str> = lines.next().unwrap_or("").split(' ').collect();
        let [method, target, _version] = first[..] else { return Err(bad()) };
        let fields: Vec<(&str, &str)> = lines.filter_map(|l| l.split_once(':')).map(|(n, v)| (n, v.trim())).collect();
        let all = |name: &str| fields.iter().filter(|(n, _)| n.eq_ignore_ascii_case(name)).map(|(_, v)| *v).collect::<Vec<_>>();

        if !all("proxy-authorization").first().is_some_and(|v| same(v.as_bytes(), self.expected.as_bytes())) {
            write!(c, "HTTP/1.1 407 Proxy Authentication Required\r\nProxy-Authenticate: Basic realm=\"{}\"\r\nContent-Length: 0\r\nProxy-Connection: close\r\nConnection: close\r\n\r\n", self.realm)?;
            return finish(c);
        }

        let tunnel = method == "CONNECT";
        let (place, path) = if tunnel {
            (target, "")
        } else {
            let rest = target.strip_prefix("http://").ok_or_else(bad)?;
            rest.split_at(rest.find(['/', '?']).unwrap_or(rest.len()))
        };
        let (host, port) = authority(place, if tunnel { None } else { Some(80) }).ok_or_else(bad)?;
        let mut s = match self.reach(&host, port) {
            Ok(s) => s,
            Err(why) => {
                let mut refused = held(&self.refused);
                if refused.len() >= 64 {
                    refused.pop_front();
                }
                refused.push_back((host, why));
                drop(refused);
                // A plain page would show an answer as if the site had sent it: it gets none.
                if tunnel {
                    c.write_all(b"HTTP/1.1 403 Refused\r\nContent-Length: 0\r\nConnection: close\r\n\r\n")?;
                    return finish(c);
                }
                return Ok(());
            }
        };
        s.set_nodelay(true)?;
        if !self.keep(id, &s) {
            return Ok(());
        }

        let mut body = u64::MAX;
        if tunnel {
            c.write_all(b"HTTP/1.1 200 OK\r\n\r\n")?;
        } else {
            // One request for each connection: the next one may be for another site.
            body = match (&all("transfer-encoding")[..], &all("content-length")[..]) {
                ([], []) => 0,
                ([], [n]) if n.bytes().all(|b| b.is_ascii_digit()) => n.parse().map_err(|_| bad())?,
                _ => return Err(bad()),
            };
            if more.len() as u64 > body {
                return Err(bad());
            }
            let slash = if path.starts_with('/') { "" } else { "/" };
            let mut out = format!("{method} {slash}{path} HTTP/1.1\r\n");
            for (n, v) in &fields {
                let own = ["connection", "keep-alive", "upgrade", "te", "trailer"].iter().any(|h| n.eq_ignore_ascii_case(h));
                if !own && !n.to_ascii_lowercase().starts_with("proxy-") {
                    out += &format!("{n}: {v}\r\n");
                }
            }
            out += "Connection: close\r\n\r\n";
            let mut out: Vec<u8> = out.chars().map(|c| c as u8).collect();
            body -= more.len() as u64;
            out.append(&mut more);
            s.write_all(&out)?;
        }
        if tunnel && !more.is_empty() {
            s.write_all(&more)?;
        }

        c.set_read_timeout(None)?;
        let (mut from, mut to) = (c.try_clone()?, s.try_clone()?);
        let up = Builder::new().name("web relay".into()).stack_size(STACK).spawn(move || {
            let whole = std::io::copy(&mut (&mut from).take(body), &mut to).is_ok_and(|n| n == body);
            if tunnel {
                let _ = to.shutdown(Shutdown::Write);
                return;
            }
            // After its request the engine has nothing to say here. If it goes, or asks again, this ends.
            if whole {
                let _ = from.read(&mut [0u8; 1]);
            }
            let _ = from.shutdown(Shutdown::Both);
            let _ = to.shutdown(Shutdown::Both);
        })?;
        let _ = std::io::copy(&mut s, &mut c);
        let _ = c.shutdown(Shutdown::Write);
        if !tunnel {
            let _ = c.shutdown(Shutdown::Both);
        }
        let _ = up.join();
        Ok(())
    }

    fn reach(&self, host: &str, port: u16) -> std::result::Result<TcpStream, Why> {
        if home_name(host) {
            return Err(Why::Private);
        }
        let found = (self.find)(host, port);
        if found.is_empty() {
            return Err(Why::NoSuchName);
        }
        let mut open: Vec<SocketAddr> = found.iter().filter(|f| f.site || (public(f.at.ip()) && !own(f.at.ip()))).map(|f| f.at).collect();
        if open.is_empty() {
            return Err(Why::Private);
        }
        open.sort_by_key(SocketAddr::is_ipv6);
        open.iter().take(4).find_map(|a| TcpStream::connect_timeout(a, CONNECT_WAIT).ok()).ok_or(Why::NoAnswer)
    }
}

/// Up to the empty line, as text byte for byte, and what came after it.
fn read_head(c: &mut TcpStream) -> Result<(String, Vec<u8>)> {
    let (mut all, mut b) = (Vec::new(), [0u8; 4096]);
    loop {
        let n = c.read(&mut b)?;
        let seen = all.len();
        all.extend_from_slice(&b[..n]);
        let from = seen.saturating_sub(3);
        if let Some(i) = all[from..].windows(4).position(|w| w == b"\r\n\r\n") {
            let more = all.split_off(from + i + 4);
            return Ok((all[..from + i].iter().map(|&b| b as char).collect(), more));
        }
        if n == 0 || all.len() > HEAD_MOST {
            return Err(ErrorKind::InvalidData.into());
        }
    }
}

/// Lets the engine read the answer: closing with unread bytes would throw it away.
fn finish(mut c: TcpStream) -> Result<()> {
    c.shutdown(Shutdown::Write)?;
    c.set_read_timeout(Some(Duration::from_secs(1)))?;
    std::io::copy(&mut (&mut c).take(1 << 20), &mut std::io::sink())?;
    Ok(())
}

fn authority(s: &str, port: Option<u16>) -> Option<(String, u16)> {
    let (host, rest) = match s.strip_prefix('[') {
        Some(v6) => v6.split_once(']')?,
        None => s.split_at(s.find(':').unwrap_or(s.len())),
    };
    let port = match rest.strip_prefix(':') {
        Some(p) => p.parse().ok()?,
        None if rest.is_empty() => port?,
        None => return None,
    };
    let odd = |c: char| c.is_control() || " @/\\?#%".contains(c);
    (!host.is_empty() && port != 0 && !host.contains(odd)).then(|| (host.to_string(), port))
}

/// Takes as long whatever is wrong with `a`.
fn same(a: &[u8], b: &[u8]) -> bool {
    a.len() == b.len() && a.iter().zip(b).fold(0, |d, (a, b)| d | (a ^ b)) == 0
}

fn base64(b: &[u8]) -> String {
    const ABC: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::new();
    for c in b.chunks(3) {
        let n = c.iter().fold(0u32, |n, &b| n << 8 | b as u32) << (8 * (3 - c.len()));
        for i in 0..4 {
            out.push(if i <= c.len() { ABC[(n >> (18 - 6 * i)) as usize & 63] as char } else { '=' });
        }
    }
    out
}

/// Names that only mean something at home: not even looked up.
fn home_name(host: &str) -> bool {
    let h = host.trim_end_matches('.').to_ascii_lowercase();
    if h.parse::<IpAddr>().is_ok() {
        return false;
    }
    !h.contains('.') || ["localhost", "local", "lan", "home", "internal", "intranet", "home.arpa"].iter().any(|t| h.strip_suffix(t).is_some_and(|r| r.ends_with('.')))
}

/// Whether an address is one of the open internet's.
fn public(ip: IpAddr) -> bool {
    match ip {
        IpAddr::V4(a) => {
            let [a, b, c, _] = a.octets();
            !matches!(
                (a, b, c),
                (0 | 10 | 127 | 224.., ..)
                    | (100, 64..=127, _)
                    | (169, 254, _)
                    | (172, 16..=31, _)
                    | (192, 168, _)
                    | (192, 0, 0 | 2)
                    | (192, 88, 99)
                    | (198, 18 | 19, _)
                    | (198, 51, 100)
                    | (203, 0, 113)
            )
        }
        // Only what is given out to the world, without the ranges that carry an IPv4 address in them.
        IpAddr::V6(a) => {
            let s = a.segments();
            s[0] & 0xe000 == 0x2000 && s[0] != 0x2002 && !(s[0] == 0x2001 && s[1] < 0x200) && !(s[0] == 0x2001 && s[1] == 0xdb8) && !(s[0] == 0x3fff && s[1] < 0x1000)
        }
    }
}

/// Whether a public address is this PC's own or, for IPv6, on its network: there every device at
/// home has a public address.
fn own(ip: IpAddr) -> bool {
    let mine = |bind: IpAddr, to: IpAddr| {
        // Sends nothing: it only asks Windows which address it would use.
        let s = UdpSocket::bind((bind, 0)).ok()?;
        s.connect((to, 9)).ok()?;
        Some(s.local_addr().ok()?.ip())
    };
    match ip {
        IpAddr::V4(_) => mine(Ipv4Addr::UNSPECIFIED.into(), ip) == Some(ip),
        IpAddr::V6(a) => match mine(Ipv6Addr::UNSPECIFIED.into(), ip) {
            Some(IpAddr::V6(m)) => m.segments()[..3] == a.segments()[..3],
            _ => false,
        },
    }
}

#[cfg(not(feature = "test-local-site"))]
fn find(host: &str, port: u16) -> Vec<Found> {
    look_up(host, port)
}

fn look_up(host: &str, port: u16) -> Vec<Found> {
    (host, port).to_socket_addrs().map(|a| a.map(|at| Found { at, site: false }).collect()).unwrap_or_default()
}

/// For `tests/online.rs`: `site.test` and `other.test` are a server of the test that plays the
/// internet; `rebind.test` is a public name that points at this PC.
#[cfg(feature = "test-local-site")]
fn find(host: &str, port: u16) -> Vec<Found> {
    let here = |port| SocketAddr::from((Ipv4Addr::LOCALHOST, port));
    match host {
        "site.test" | "other.test" => {
            let site = std::env::var("HYPERPANE_WEB_TEST_SITE").ok().and_then(|p| p.parse().ok()).expect("the test's port");
            vec![Found { at: here(site), site: true }]
        }
        "rebind.test" => vec![Found { at: here(port), site: false }],
        _ => look_up(host, port),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A server that answers every connection with what it was sent, up to an empty line.
    fn echo() -> u16 {
        let l = TcpListener::bind("127.0.0.1:0").unwrap();
        let port = l.local_addr().unwrap().port();
        ECHO.store(port, Ordering::SeqCst);
        std::thread::spawn(move || {
            for mut c in l.incoming().flatten() {
                std::thread::spawn(move || {
                    let mut b = [0u8; 4096];
                    let mut all = Vec::new();
                    while let Ok(n @ 1..) = c.read(&mut b) {
                        all.extend_from_slice(&b[..n]);
                        if all.ends_with(b"\r\n\r\n") || all.ends_with(b"BODY") {
                            break;
                        }
                    }
                    let _ = c.write_all(&all);
                });
            }
        });
        port
    }
    static ECHO: AtomicU16 = AtomicU16::new(0);
    fn test_find(host: &str, port: u16) -> Vec<Found> {
        let echo = SocketAddr::from((Ipv4Addr::LOCALHOST, ECHO.load(Ordering::SeqCst)));
        match host {
            "site.example" => vec![Found { at: echo, site: true }],
            "points-home.example" => vec![Found { at: echo, site: false }],
            "nowhere.example" => Vec::new(),
            _ => look_up(host, port),
        }
    }
    fn ask(port: u16, what: &str) -> String {
        let mut c = TcpStream::connect(("127.0.0.1", port)).unwrap();
        c.set_read_timeout(Some(Duration::from_secs(10))).unwrap();
        c.write_all(what.as_bytes()).unwrap();
        let mut out = Vec::new();
        let _ = c.read_to_end(&mut out);
        String::from_utf8_lossy(&out).into_owned()
    }

    #[test]
    fn only_the_open_internet_is_public() {
        for ip in ["8.8.8.8", "1.1.1.1", "100.63.0.1", "100.128.0.1", "172.15.0.1", "172.32.0.1", "192.167.1.1", "223.255.255.1", "2606:4700::1111", "2a00:1450::1", "2001:4860:4860::8888"] {
            assert!(public(ip.parse().unwrap()), "{ip}");
        }
        for ip in [
            "0.0.0.0", "10.0.0.1", "100.64.0.1", "100.127.255.255", "127.0.0.1", "127.9.9.9", "169.254.169.254", "172.16.0.1", "172.31.255.255", "192.168.1.1", "192.0.0.8", "192.0.2.1", "192.88.99.1",
            "198.18.0.1", "198.51.100.1", "203.0.113.1", "224.0.0.251", "255.255.255.255", "::", "::1", "::ffff:127.0.0.1", "::ffff:8.8.8.8", "::127.0.0.1", "64:ff9b::7f00:1", "64:ff9b:1::1", "fe80::1",
            "fc00::1", "fd12:3456::1", "ff02::fb", "2002:7f00:1::", "2001::1", "2001:db8::1", "3fff::1", "fec0::1",
        ] {
            assert!(!public(ip.parse().unwrap()), "{ip}");
        }
    }

    #[test]
    fn home_names_are_not_looked_up() {
        for h in ["localhost", "LOCALHOST.", "router", "nas", "printer.local", "a.b.localhost", "x.home.arpa", "box.lan", "db.internal"] {
            assert!(home_name(h), "{h}");
        }
        for h in ["example.com", "local.example.com", "mylocal.net", "127.0.0.1", "::1", "xn--e1afmkfd.com"] {
            assert!(!home_name(h), "{h}");
        }
    }

    #[test]
    fn places_are_read_strictly() {
        assert_eq!(authority("a.com:443", None), Some(("a.com".into(), 443)));
        assert_eq!(authority("a.com", Some(80)), Some(("a.com".into(), 80)));
        assert_eq!(authority("[::1]:8080", None), Some(("::1".into(), 8080)));
        for s in ["a.com", "a.com:", "a.com:0", "a.com:70000", ":80", "[::1", "[::1]x:1", "u@a.com:80", "a b:80", "[fe80::1%4]:80"] {
            assert_eq!(authority(s, None), None, "{s}");
        }
        assert_eq!([base64(b""), base64(b"f"), base64(b"fo"), base64(b"foo"), base64(b"foob")], ["", "Zg==", "Zm8=", "Zm9v", "Zm9vYg=="]);
    }

    #[test]
    fn the_relay_lets_only_its_page_reach_only_the_internet() {
        echo();
        let r = Relay::start_with(test_find).unwrap();
        let key = format!("Proxy-Authorization: Basic {}\r\n", base64(format!("{}:{}", r.user, r.password).as_bytes()));

        // Another program on this PC, without the password or with a wrong one.
        for wrong in ["", "Proxy-Authorization: Basic Zm9vOmJhcg==\r\n", "Proxy-Authorization: \r\n"] {
            let got = ask(r.port, &format!("CONNECT site.example:443 HTTP/1.1\r\n{wrong}\r\n"));
            assert!(got.starts_with("HTTP/1.1 407 ") && got.contains(&r.realm), "{got}");
        }

        let got = ask(r.port, &format!("CONNECT site.example:443 HTTP/1.1\r\n{key}\r\nhello\r\n\r\n"));
        assert_eq!(got, "HTTP/1.1 200 OK\r\n\r\nhello\r\n\r\n");

        let got = ask(r.port, &format!("GET http://site.example/a?b=1 HTTP/1.1\r\nHost: site.example\r\n{key}Proxy-Connection: keep-alive\r\nCookie: x=1\r\n\r\n"));
        assert_eq!(got, "GET /a?b=1 HTTP/1.1\r\nHost: site.example\r\nCookie: x=1\r\nConnection: close\r\n\r\n", "the password stays here");
        let got = ask(r.port, &format!("POST http://site.example HTTP/1.1\r\n{key}Content-Length: 6\r\n\r\n12BODY"));
        assert!(got.starts_with("POST / HTTP/1.1\r\n") && got.ends_with("\r\n\r\n12BODY"), "{got}");
        // A second request on the same connection, or a body of unclear length, goes nowhere.
        for odd in ["Content-Length: 1\r\n\r\n12BODY", "Content-Length: +4\r\n\r\nBODY", "Transfer-Encoding: chunked\r\n\r\n4\r\nBODY"] {
            assert_eq!(ask(r.port, &format!("POST http://site.example/ HTTP/1.1\r\n{key}{odd}")), "", "{odd}");
        }

        for (host, why) in [
            ("points-home.example", Some(Why::Private)),
            ("127.0.0.1", Some(Why::Private)),
            // Other ways to write it: the engine makes 127.0.0.1 of them, the system may know no such name.
            ("127.1", None),
            ("0x7f.0.0.1", None),
            ("2130706433.", None),
            ("[::1]", Some(Why::Private)),
            ("[::ffff:127.0.0.1]", Some(Why::Private)),
            ("192.168.1.1", Some(Why::Private)),
            ("localhost", Some(Why::Private)),
            ("router", Some(Why::Private)),
            ("nowhere.example", Some(Why::NoSuchName)),
        ] {
            let port = ECHO.load(Ordering::SeqCst);
            let got = ask(r.port, &format!("CONNECT {host}:{port} HTTP/1.1\r\n{key}\r\n"));
            assert!(got.starts_with("HTTP/1.1 403 "), "{host}: {got}");
            let told = r.refusal(host.trim_matches(['[', ']']));
            assert!(told.is_some() && (why.is_none() || told == why), "{host}: {told:?}");
            assert_eq!(ask(r.port, &format!("GET http://{host}:{port}/ HTTP/1.1\r\n{key}\r\n")), "", "{host}");
        }
        assert_eq!(r.refusal("site.example"), None);

        // Its end ends what is open and closes the port.
        let mut c = TcpStream::connect(("127.0.0.1", r.port)).unwrap();
        c.write_all(format!("CONNECT site.example:443 HTTP/1.1\r\n{key}\r\n").as_bytes()).unwrap();
        let mut b = [0u8; 100];
        assert!(c.read(&mut b).unwrap() > 0);
        let port = r.port;
        drop(r);
        c.set_read_timeout(Some(Duration::from_secs(5))).unwrap();
        assert!(!matches!(c.read(&mut b), Ok(1..)), "the open connection ended");
        assert!(TcpStream::connect_timeout(&(Ipv4Addr::LOCALHOST, port).into(), Duration::from_secs(3)).is_err(), "the port is closed");
    }
}
