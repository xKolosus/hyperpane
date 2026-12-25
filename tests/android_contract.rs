//! The two sides of the Android window agree. `src/platform/android.rs` and `Native.java` are
//! compiled by different compilers and meet only on a phone, where a wrong name or type
//! crashes the app: here their texts are compared, on any system.

use std::collections::BTreeMap;

const RUST: &str = include_str!("../src/platform/android.rs");
const WIN32: &str = include_str!("../src/platform/win32.rs");
const JAVA: &str = include_str!("../android/java/dev/hyperpane/Native.java");
const VIEW: &str = include_str!("../android/java/dev/hyperpane/HyperpaneView.java");

/// Java's type for a Rust one across the border, "" for no result.
fn java(rust: &str) -> &'static str {
    match rust {
        "" => "void",
        "i32" => "int",
        "i64" => "long",
        "f32" => "float",
        "u8" => "boolean",
        "Ptr" | "*mut ::std::ffi::c_void" => "object",
        t => panic!("{t}: no Java type"),
    }
}

/// Each native function: its name, its arguments' types and its result.
fn in_rust() -> BTreeMap<String, Vec<String>> {
    let mut all = BTreeMap::new();
    for part in RUST.split("pub extern \"system\" fn Java_dev_hyperpane_Native_").skip(1) {
        let (name, rest) = part.split_once('(').unwrap();
        let (args, rest) = rest.split_once(')').unwrap();
        let result = rest.split_once('{').unwrap().0.trim().trim_start_matches("->").trim();
        let args: Vec<&str> = args.split(',').map(|a| a.split_once(": ").unwrap().1.trim()).collect();
        assert!(args.len() >= 2 && args[..2].iter().all(|a| java(a) == "object"), "{name}: starts with the environment and the class");
        let mut types: Vec<String> = args[2..].iter().map(|a| java(a).to_string()).collect();
        types.push(java(result).to_string());
        all.insert(name.to_string(), types);
    }
    all
}

fn in_java() -> BTreeMap<String, Vec<String>> {
    let kind = |t: &str| if matches!(t, "String" | "Surface") { "object".to_string() } else { t.to_string() };
    let mut all = BTreeMap::new();
    for part in JAVA.split("static native ").skip(1) {
        let (head, _) = part.split_once(");").unwrap();
        let (head, args) = head.split_once('(').unwrap();
        let (result, name) = head.split_once(' ').unwrap();
        let mut types: Vec<String> = args.split(',').filter(|a| !a.trim().is_empty()).map(|a| kind(a.split_whitespace().next().unwrap())).collect();
        types.push(kind(result));
        all.insert(name.to_string(), types);
    }
    all
}

#[test]
fn every_native_function_is_the_same_in_rust_and_in_java() {
    let (rust, java) = (in_rust(), in_java());
    assert!(rust.len() > 10, "{rust:?}");
    assert_eq!(rust, java);
}

#[test]
fn what_a_frame_asks_for_has_the_same_numbers_on_both_sides() {
    let line = JAVA.lines().find(|l| l.contains("static final int")).unwrap();
    let java: BTreeMap<&str, &str> = line.trim().trim_start_matches("static final int ").trim_end_matches(';').split(", ").map(|p| p.split_once(" = ").unwrap()).collect();
    assert_eq!(java.len(), 6);
    let mut seen = 0;
    for (name, value) in java {
        assert!(RUST.contains(&format!("pub const {name}: i32 = {value};")), "{name} = {value}");
        let bit: u32 = value.parse().unwrap();
        assert!(bit.is_power_of_two() && seen & bit == 0, "{name}: a bit of its own");
        seen |= bit;
        assert!(VIEW.contains(&format!("Native.{name}")), "{name}: the view does something with it");
    }
}

/// An app written against `Ctx` on Windows compiles for a phone.
#[test]
fn an_app_can_ask_the_same_of_its_window_on_a_phone() {
    let methods = |text: &str| -> Vec<String> {
        let body = &text[text.find("impl Ctx {").unwrap()..];
        let body = &body[..body.find("\n}").unwrap()];
        body.split("pub fn ").skip(1).map(|f| f.split_once('{').unwrap().0.trim().to_string()).collect()
    };
    let phone = methods(&RUST.replace("\r\n", "\n"));
    let windows = methods(&WIN32.replace("\r\n", "\n"));
    // `_h` there is `h` here: names of arguments do not matter.
    let plain = |f: &String| f.replace("(&self, _", "(&self, ").replace(", _", ", ");
    let phone: Vec<String> = phone.iter().map(plain).collect();
    for f in windows.iter().filter(|f| !f.starts_with("hwnd") && !f.starts_with("gpu_")) {
        assert!(phone.contains(&plain(f)), "missing on Android: {f}");
    }
}

/// The slots of Java's function table, against the NDK's own header when it is installed.
#[test]
fn the_slots_of_javas_function_table_are_right() {
    let Some(header) = std::env::var_os("ANDROID_HOME").and_then(|home| {
        let ndk = std::fs::read_dir(std::path::Path::new(&home).join("ndk")).ok()?.flatten().map(|d| d.path()).max()?;
        let host = std::fs::read_dir(ndk.join("toolchains/llvm/prebuilt")).ok()?.flatten().next()?.path();
        std::fs::read_to_string(host.join("sysroot/usr/include/jni.h")).ok()
    }) else {
        eprintln!("not checked: ANDROID_HOME names no SDK with an NDK");
        return;
    };
    let table = &header[header.find("struct JNINativeInterface {").unwrap()..];
    let table = &table[..table.find("};").unwrap()];
    let slots: Vec<&str> = table.split(';').filter_map(|e| if e.contains("reserved") { Some("reserved") } else { e.split_once("(*").map(|n| n.1.split(')').next().unwrap()) }).collect();
    for (name, function) in [("NEW_STRING", "NewString"), ("GET_STRING_LENGTH", "GetStringLength"), ("GET_STRING_REGION", "GetStringRegion")] {
        let slot = slots.iter().position(|s| *s == function).unwrap();
        assert!(RUST.contains(&format!("pub const {name}: usize = {slot};")), "{function} is at {slot}");
    }
}
