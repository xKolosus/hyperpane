# Testing and measuring

[← Wiki home](README.md)

Every change to Hyperpane is checked three ways: does it look right, does it behave right,
and is it still fast. None of it touches the real mouse or keyboard.

```mermaid
flowchart LR
    Change["A change"] --> T1["Picture tests<br/>tests/golden.rs"]
    Change --> T2["Behaviour tests<br/>tests/behaviour.rs"]
    Change --> T3["Partial-repaint test<br/>(in golden.rs)"]
    Change --> B["Benchmarks<br/>hyperpane-bench, hyperpane-dashboard,<br/>probes/gpu-cost"]
    T1 --> OK{"all pass?"}
    T2 --> OK
    T3 --> OK
    OK -->|yes| Commit["commit, with the numbers"]
    B --> Docs["docs: roadmap, wiki"]
```

## Picture tests

Scenes are rendered offscreen and compared with approved PNGs in `tests/golden`: the order
form at 100 % and 150 %, focus, hover and scrolling, every field state at 1× and 2×, text,
charts, a dialog, a drop-down, the dark theme, the settings page and the dashboard.

- A scene fails when more than 0.05 % of its pixels differ by more than 2 in any channel. The
  actual picture and a red diff go to `target/golden/`.
- `UPDATE_GOLDEN=1 cargo test --release --test golden` approves new pictures. Look at every
  changed PNG before committing it.

## Behaviour tests

The window turns Windows messages into `Ui` calls; the tests make the same calls. They cover
Tab and Shift+Tab, focus rings, buttons by mouse and keyboard, typing with accents, the IME
pre-edit, selection by keys, drag and double click, the clipboard, undo runs, dialogs that
trap focus and give it back, drop-downs, shortcuts and their precedence, toggles, swatches,
the scrollbar, the theme switch, and damage per keystroke.

## On Android

`tests/touch.rs` and `tests/phone.rs` make the calls a finger and an on-screen keyboard make,
on any system. `tests/android_contract.rs` checks that the Java layer and the Rust side name
the same functions. `tests/android_e2e.rs` installs the six demo apps on a phone or an emulator
and uses them as a person would, the system's own keyboard included. It needs the device, so
it only runs when asked:

```
bash android/demos.sh x86_64          # aarch64 for a phone
cargo test --release --test android_e2e -- --ignored --nocapture
```

Its pictures go to `target/android/seen/`. `adb shell input text` types as a hardware keyboard
does, and after it Google's keyboard gives no capital until one of its own keys is tapped.

## The partial-repaint test

Hyperpane repaints only damaged rectangles, so anything a node draws outside its own
rectangle could stay on screen. After each of eleven steps (Tab, focus on and off a button,
a dialog, a popup, typing, scrolling) and over dashboard updates, the test repaints only the
damage into the previous picture and compares it with a full repaint. It found two real bugs
on its first run (focus rings and borders, the old scrollbar thumb).

## Benchmarks

| Tool | Measures | Output |
|---|---|---|
| `scripts/bench.ps1` → `hyperpane-bench` | first frame, memory, key to screen (60 keys posted to its own window), full repaints at 1366×768, 1080p, 4K, chart time | medians, `out/bench.jsonl` |
| `hyperpane-dashboard --bench 10` | per-frame render time, pixels and tick-to-present with live data | `out/dashboard.jsonl` |
| `probes/gpu-cost/run.ps1` | what a D3D11 device, Direct2D, a swap chain, wgpu and Media Foundation cost a process | `out/gpu-cost.jsonl` |

Rules for numbers:
- Release builds only, medians of several runs, a warm-up run first (the first start of a new
  exe pays for the virus scan).
- Write down the machine and what else was running. Compare columns taken together.
- Every number that a decision rests on must also be taken on the ASUS F555L (Intel HD 5500)
  before the decision.

## Commands

```
cargo test --release
UPDATE_GOLDEN=1 cargo test --release --test golden
powershell -File scripts\bench.ps1 -Runs 7 -Label "dev PC"
target\release\examples\hyperpane-dashboard.exe --bench 10 --size 1366x768
powershell -File probes\gpu-cost\run.ps1
```

The scripts use the cargo in `CARGO_HOME` when that is set, otherwise the one on `PATH`.
