# Contributing to Hyperpane

Thanks for looking at Hyperpane. I'm Cosmin, I maintain it alone, and I read and merge every change myself.

## Found a bug or have an idea?

Write it in [Discussions](https://github.com/xKolosus/hyperpane/discussions). When it is something to work on, I turn it into an issue, so the issue list stays a list
of agreed work.

Please don't report a security problem there. [SECURITY.md](SECURITY.md) says how to send it privately.

## Sending a change

1. For anything bigger than a small fix, open a discussion first, so you don't spend time on something that won't fit.
2. Fork the repository and make your change on a branch. One change per pull request.
3. Run the checks below.
4. Open the pull request and say what changes and why. The automatic checks start after I approve the run.

## Building and testing

You need Rust 1.92 or newer. Windows runs everything:

```powershell
cargo clippy --locked --all-targets --all-features -- -D warnings
cargo test --locked --all-features
```

On Linux everything but the window builds, so leave out the examples:

```sh
cargo clippy --locked --lib --tests --all-features -- -D warnings
cargo test --locked --lib --tests --all-features
```

Android is experimental. A change in `src/platform/android.rs` or `android/` should at least compile for it:

```sh
rustup target add aarch64-linux-android
cargo clippy --locked --lib --example phone_demos --target aarch64-linux-android -- -D warnings
```

`hyperpane-web` is a crate of its own, for Windows only: run the first two commands in its folder too, without `--all-features`.

Some tests compare pictures. If your change is meant to alter one, look at the new picture first, then approve it:

```powershell
$env:UPDATE_GOLDEN = "1"; cargo test --release --test golden
```

Say in the pull request which pictures changed and why.

## What I look for

- A test for the behaviour you add or fix.
- No new dependency without agreeing it in a discussion first. Dependencies must have a permissive licence.
- Everything outside `src/platform/` stays free of platform code.

## Licence

Hyperpane is licensed under MIT or Apache-2.0. Unless you say otherwise, what you contribute is licensed the same way, with no
extra terms.
