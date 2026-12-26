//! The six demo apps end to end, on a phone by cable or an emulator: installed, started,
//! tapped, typed in, flicked, left, ended and started again, all through `adb` as a person's
//! finger and the system would do it. What is on the screen is read as a screen reader has it.
//!
//! Not run by default. With the apps built (`android/demos.sh`, with `x86_64` for an
//! emulator), one device connected (`ANDROID_SERIAL` picks one of several) and unlocked:
//! `cargo test --test android_e2e -- --ignored --nocapture`. It starts each demo with its own
//! data cleared, touches no other app, and leaves the device's settings alone, except an
//! emulator's text size, which it puts back. The pictures it takes, of the demos only, are in
//! `target/android/seen`.

use std::cell::{Cell, RefCell};
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::{Duration, Instant};

const APPS: [&str; 6] = ["tasks", "chat", "weather", "calculator", "contacts", "settings"];

fn pause(ms: u64) {
    std::thread::sleep(Duration::from_millis(ms));
}

struct Device {
    adb: PathBuf,
    density: f32,
    emulator: bool,
    asked: Cell<u32>,
    /// The app on the screen.
    app: RefCell<String>,
    /// Fields the on-screen keyboard never came up for.
    no_keyboard: RefCell<Vec<String>>,
}

impl Device {
    fn new() -> Device {
        let home = std::env::var("ANDROID_HOME").expect("ANDROID_HOME names the Android SDK");
        let adb = Path::new(&home).join("platform-tools").join(if cfg!(windows) { "adb.exe" } else { "adb" });
        let mut d = Device { adb, density: 1.0, emulator: false, asked: Cell::new(std::process::id() * 1000), app: RefCell::default(), no_keyboard: RefCell::default() };
        assert_eq!(d.run(&["get-state"]).trim(), "device", "one device, connected and allowed");
        let said = d.shell("wm density");
        d.density = said.lines().last().unwrap().rsplit(' ').next().unwrap().trim().parse::<f32>().unwrap() / 160.0;
        d.emulator = d.shell("getprop ro.kernel.qemu").trim() == "1" || d.shell("getprop ro.boot.qemu").trim() == "1";
        d
    }

    fn run(&self, args: &[&str]) -> String {
        let out = Command::new(&self.adb).args(args).output().expect("adb runs");
        assert!(out.status.success(), "adb {args:?}: {}{}", String::from_utf8_lossy(&out.stdout), String::from_utf8_lossy(&out.stderr));
        String::from_utf8_lossy(&out.stdout).into_owned()
    }

    fn shell(&self, command: &str) -> String {
        self.run(&["shell", command])
    }

    fn package(&self) -> String {
        format!("dev.hyperpane.{}", self.app.borrow())
    }

    fn screen(&self) -> String {
        format!("{}/dev.hyperpane.HyperpaneActivity", self.package())
    }

    /// Starts `app` from nothing and says how long that took.
    fn start(&self, app: &str) {
        *self.app.borrow_mut() = app.to_string();
        self.shell(&format!("am force-stop {}", self.package()));
        let said = self.shell(&format!("am start -W -n {}", self.screen()));
        let took = said.lines().find_map(|l| l.trim().strip_prefix("TotalTime: ")).unwrap_or("?").to_string();
        self.tree();
        println!("{app}: on the screen in {took} ms, {} MB", self.memory());
    }

    /// The app's memory in MB, as Android counts it (PSS).
    fn memory(&self) -> u32 {
        let said = self.shell(&format!("dumpsys meminfo {}", self.package()));
        let line = said.lines().find_map(|l| l.trim().strip_prefix("TOTAL PSS:")).unwrap_or_default();
        line.split_whitespace().next().and_then(|n| n.parse::<u32>().ok()).unwrap_or(0) / 1024
    }

    /// The screen as text, once the app has answered.
    fn tree(&self) -> String {
        let word = format!("t{}", self.asked.replace(self.asked.get() + 1));
        self.shell(&format!("am start -n {} --activity-single-top --es tree {word}", self.screen()));
        let start = Instant::now();
        while start.elapsed() < Duration::from_secs(10) {
            let log = self.run(&["logcat", "-d", "-v", "raw", "-s", "hyperpane:I"]);
            if let Some((_, after)) = log.split_once(&format!("tree begins {word}")) {
                if let Some((tree, _)) = after.split_once(&format!("tree ends {word}")) {
                    return tree.lines().filter_map(|l| l.trim_end().strip_prefix('|')).collect::<Vec<_>>().join("\n");
                }
            }
            pause(100);
        }
        panic!("{} does not answer: is it on the screen, and the device unlocked?", self.package());
    }

    /// Waits until `text` is on the screen.
    fn wait_for(&self, text: &str) -> String {
        let start = Instant::now();
        loop {
            let tree = self.tree();
            if tree.contains(text) {
                return tree;
            }
            assert!(start.elapsed() < Duration::from_secs(8), "{text:?} never came:\n{tree}");
        }
    }

    /// Where `name` is, in device pixels: its middle.
    fn find(&self, name: &str) -> (i32, i32) {
        let quoted = format!(" {name:?}");
        let tree = self.wait_for(&quoted);
        let line = tree.lines().find(|l| l.contains(&quoted)).unwrap();
        let n: Vec<f32> = line.rsplit_once('@').unwrap().1.split([',', ' ', 'x']).map(|n| n.parse().unwrap()).collect();
        (((n[0] + n[2] / 2.0) * self.density) as i32, ((n[1] + n[3] / 2.0) * self.density) as i32)
    }

    fn tap(&self, name: &str) {
        let (x, y) = self.find(name);
        self.shell(&format!("input tap {x} {y}"));
    }

    fn key(&self, key: &str) {
        self.shell(&format!("input keyevent KEYCODE_{key}"));
    }

    /// Whether the app is the one in front.
    fn in_front(&self) -> bool {
        let said = self.shell("dumpsys activity activities");
        said.lines().any(|l| l.contains("ResumedActivity") && l.contains(&self.package()))
    }

    fn picture(&self, name: &str) {
        let out = Command::new(&self.adb).args(["exec-out", "screencap", "-p"]).output().unwrap();
        let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("target/android/seen");
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join(format!("{name}.png")), out.stdout).unwrap();
    }

    /// The colours on the screen itself, below the system's bar: what a person sees, where
    /// `tree` is what the app says.
    fn seen(&self) -> Vec<u8> {
        let mut out = Command::new(&self.adb).args(["exec-out", "screencap"]).output().unwrap().stdout;
        let side = |at: usize| u32::from_le_bytes(out[at..at + 4].try_into().unwrap()) as usize;
        let (w, h) = (side(0), side(4));
        let head = out.len() - w * h * 4;
        out.drain(..head + w * 4 * (60.0 * self.density) as usize);
        out
    }

    fn process(&self) -> String {
        self.shell(&format!("pidof {} || true", self.package())).trim().to_string()
    }

    /// Processor time the app has used, in hundredths of a second.
    fn ticks(&self) -> u64 {
        let stat = self.shell(&format!("cat /proc/{}/stat", self.process()));
        let n: Vec<&str> = stat.rsplit_once(") ").unwrap().1.split(' ').collect();
        n[11].parse::<u64>().unwrap() + n[12].parse::<u64>().unwrap()
    }
}

type Check = fn(&Device);

/// Waits until the on-screen keyboard has pushed the field up, and says if it did. While the
/// keyboard's app still starts, Android holds each key back for it, up to 2.5 s: a letter typed
/// then counts as held down and repeats. A slow emulator may never get it up: the rest
/// is tested all the same, and the test fails at its end, since typing was not tested.
fn keyboard_up(d: &Device, field: &str, resting: i32) -> bool {
    let up = (0..20).any(|_| {
        pause(1000);
        d.find(field).1 < resting - 100
    });
    println!("{field}: the on-screen keyboard is {}", if up { "up" } else { "NOT up, so not tested" });
    if !up {
        d.no_keyboard.borrow_mut().push(field.to_string());
    }
    pause(1500);
    up
}

/// On Google's keyboard on the emulator's 1080 x 2400.
const H: (i32, i32) = (646, 1865);
const I: (i32, i32) = (808, 1712);
const N: (i32, i32) = (753, 2025);
const O: (i32, i32) = (915, 1712);
const W: (i32, i32) = (165, 1712);
const SPACE: (i32, i32) = (593, 2180);
const STOP: (i32, i32) = (860, 2180);
const DELETE: (i32, i32) = (993, 2025);

/// Taps keys of the keyboard itself.
fn type_on(d: &Device, keys: &[(i32, i32)]) {
    for (x, y) in keys {
        d.shell(&format!("input tap {x} {y}"));
        pause(400);
    }
}

#[test]
#[ignore = "needs an Android device"]
fn the_demos_work_on_a_device() {
    let d = Device::new();
    let arch = if d.shell("getprop ro.product.cpu.abi").contains("x86_64") { "x86_64" } else { "aarch64" };
    for app in APPS {
        d.run(&["install", "-r", &format!("target/android/{app}-{arch}.apk")]);
        d.shell(&format!("pm clear dev.hyperpane.{app}"));
    }

    // Each on its own, so that one that fails does not hide the next.
    let tests: [(&str, Check); 6] = [("tasks", tasks), ("chat", chat), ("calculator", calculator), ("contacts", contacts), ("settings", settings), ("weather", weather)];
    let run = |test: Check| std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| test(&d))).is_err();
    let failed: Vec<&str> = tests.into_iter().filter(|t| run(t.1)).map(|t| t.0).collect();
    assert!(failed.is_empty(), "failed: {failed:?}");
    let untyped = d.no_keyboard.borrow();
    assert!(untyped.is_empty(), "all else passed, but the on-screen keyboard never came up for {untyped:?}");
}

/// Tick one, type one, add it; left and ended by the system, it is still there.
fn tasks(d: &Device) {
    d.start("tasks");
    d.picture("tasks");
    d.tap("Call the electrician, to do");
    d.wait_for("Call the electrician, done");
    let (_, resting) = d.find("New task");
    d.tap("New task");
    d.wait_for("caret=run0:0 FOCUSED");
    keyboard_up(d, "New task", resting);
    // Asking for the screen's text puts the app aside for a moment, as a call or a dialog does.
    assert!(d.tree().contains("caret=run0:0 FOCUSED"), "the field keeps the keyboard");
    d.shell("input text Screws");
    d.wait_for("value=\"Screws\"");
    d.picture("tasks-typing");
    d.tap("Add");
    d.wait_for("Screws, to do");
    d.key("HOME");
    pause(1000);
    d.start("tasks");
    let tree = d.tree();
    assert!(tree.contains("Screws, to do") && tree.contains("Call the electrician, done"), "kept:\n{tree}");
}

/// A message, and its answer; the keyboard stays for the next one.
fn chat(d: &Device) {
    d.start("chat");
    let (_, resting) = d.find("Message");
    d.tap("Message");
    d.wait_for("caret=run0:0 FOCUSED");
    // The field stands on the keyboard: `keyboard_up` looks at just that.
    let shown = keyboard_up(d, "Message", resting);
    d.picture("chat-typing");
    let asked = d.shell("dumpsys input_method").contains("mInputShown=true");
    assert!(shown || !asked, "the keyboard is up and the field did not move");
    d.shell("input text Eight");
    d.tap("Send");
    let tree = d.wait_for("blue folder");
    assert!(tree.contains("caret=run0:0 FOCUSED"), "the keyboard stays:\n{tree}");
    d.picture("chat");

    // On the keyboard itself: "Send" sends the word it still composes too, once.
    if shown && d.emulator {
        pause(1500);
        let sent = |keys: &[(i32, i32)], end: &str, picture: &str| {
            type_on(d, keys);
            d.picture(picture);
            d.tap("Send");
            // The field is empty again, and the message is there.
            d.wait_for("value=\"\" placeholder=\"Message\"");
            let tree = d.wait_for(end);
            assert_eq!(tree.matches(end).count(), 1, "{end}, once:\n{tree}");
            pause(1500);
        };
        // After `input text`, which types as a hardware keyboard does, Google's keyboard gives no
        // capital until one of its own keys is tapped, in any app: "hi" or "Hi".
        sent(&[H, I], "i\"", "chat-composing");
        // A word finished with a space and taken back by deleting it.
        sent(&[N, O, SPACE, DELETE, W], "\"Now\"", "chat-taken-back");
        // A finished word, so that nothing is being composed when "Send" empties the field.
        sent(&[N, O, SPACE], "\"No\"", "chat-finished-word");
        // A capital there all the same, and after a full stop.
        sent(&[H, STOP, SPACE, I], "\"H. I\"", "chat-second-sentence");

        // Sent away with Back it stays away, until the field itself is tapped.
        let is_up = || d.shell("dumpsys input_method").contains("mInputShown=true");
        assert!(is_up());
        d.key("BACK");
        pause(1500);
        assert!(!is_up(), "Back sends the keyboard away");
        d.shell("input swipe 540 1000 540 1400 200");
        d.tap("Send");
        pause(1500);
        assert!(!is_up(), "a swipe and a button leave it away");
        d.picture("chat-keyboard-away");
        d.tap("Message");
        assert!((0..10).any(|_| {
            pause(500);
            is_up()
        }), "a tap on the field brings it back");
    }
}

fn calculator(d: &Device) {
    d.start("calculator");
    for key in ["7", "Times", "6", "Equals"] {
        d.tap(key);
    }
    d.wait_for("\"42\"");
    d.picture("calculator");
}

/// A flick goes on by itself, a tap opens one, Back returns to the list.
fn contacts(d: &Device) {
    d.start("contacts");
    let before = d.wait_for("@example.com");
    let (x, top, bottom) = ((200.0 * d.density) as i32, (250.0 * d.density) as i32, (650.0 * d.density) as i32);
    d.shell(&format!("input swipe {x} {bottom} {x} {top} 80"));
    pause(3000);
    let after = d.tree();
    assert_ne!(before, after);
    d.picture("contacts");
    d.shell(&format!("input tap {x} {bottom}"));
    pause(500);
    assert!(!d.tree().contains("ListBox"));
    d.key("BACK");
    d.wait_for("ListBox");
}

fn settings(d: &Device) {
    d.start("settings");
    d.tap("Only on Wi-Fi");
    d.tap("Set everything back");
    d.wait_for("how they were at first");
    d.picture("settings-dialog");
    // Back closes the dialog, not the app.
    d.key("BACK");
    pause(500);
    assert!(d.in_front() && !d.tree().contains("how they were at first"));
    d.tap("Set everything back");
    d.tap("Set back");
    pause(500);
    assert!(!d.tree().contains("how they were at first"));
}

/// Back on the only page leaves the app; it comes back as it was, in the same process.
fn weather(d: &Device) {
    d.start("weather");
    d.picture("weather");
    let process = d.process();
    d.key("BACK");
    pause(1000);
    assert!(!d.in_front(), "Back leaves it");
    d.shell(&format!("am start -n {} --activity-single-top", d.screen()));
    d.wait_for("Santa Coloma");
    assert_eq!(d.process(), process);

    if d.emulator {
        let was = d.shell("settings get system font_scale").trim().to_string();
        let height = || d.wait_for("Santa Coloma").lines().find(|l| l.contains("Santa Coloma")).and_then(|l| l.rsplit_once('x')?.1.parse::<f32>().ok()).unwrap();
        let usual = height();
        // The app has moved in, and Android shows the screen as it was until the new size is
        // drawn: what is seen is asked as well as what the app says.
        pause(2000);
        let before = d.seen();
        d.shell("settings put system font_scale 2.0");
        let larger = (0..10).any(|_| {
            pause(1000);
            height() > usual * 1.3
        });
        let changed = |a: &[u8], b: &[u8]| a.chunks(4).zip(b.chunks(4)).filter(|(a, b)| a != b).count() * 100 / (a.len() / 4);
        let mut share = 0;
        let drawn = (0..10).any(|_| {
            pause(1000);
            share = changed(&before, &d.seen());
            share >= 3
        });
        println!("weather, twice the text size: {share} % of the screen changed");
        d.picture("weather-large-text");
        let running = d.process();
        d.shell(&if was == "null" { "settings delete system font_scale".to_string() } else { format!("settings put system font_scale {was}") });
        assert!(larger, "the text did not grow");
        assert!(drawn, "the text grew and the screen did not show it");
        assert_eq!(running, process, "twice the text size, the same app");
        assert!((0..10).any(|_| {
            pause(1000);
            d.seen() == before
        }), "the usual size again, the screen as before");
    }

    // Still, it does nothing.
    pause(3000);
    let was = d.ticks();
    pause(5000);
    let used = d.ticks() - was;
    println!("weather, still: {} ms of processor time in 5 s", used * 10);
    assert!(used <= 3, "a still screen costs nothing");
    assert_eq!(d.process(), process, "it did not crash");
}
