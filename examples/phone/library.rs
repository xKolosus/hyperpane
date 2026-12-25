//! The same demos as the shared library a phone loads; elsewhere there is nothing in it.
#![cfg(target_os = "android")]

#[path = "main.rs"]
mod phone;

hyperpane::android_main!(phone::main);
