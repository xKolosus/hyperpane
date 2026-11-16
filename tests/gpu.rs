//! The Direct2D canvas against the CPU's pictures (feature `gpu`): the same scenes drawn by
//! tiny-skia and by Direct2D on WARP (Windows' software rasteriser, so any machine runs it)
//! must agree within anti-aliasing and hinting differences. The Direct2D pictures and a diff
//! go to `target/gpu/` to look at.
#![cfg(all(windows, feature = "gpu"))]

#[path = "../examples/common/screen.rs"]
mod screen;
#[path = "../examples/common/car.rs"]
mod car;
#[path = "../examples/common/monitor.rs"]
mod monitor;

use hyperpane::gpu::d2d::render_offscreen as d2d_render;
use hyperpane::gpu::d3d11::{D3d11Backend, GpuDevice};
use hyperpane::gpu::Backend;
use hyperpane::skia::render_offscreen;
use hyperpane::Ui;
use std::path::PathBuf;

fn device() -> GpuDevice {
    D3d11Backend { warp: true, allow_software: true }.create().expect("WARP device").0
}

fn write_png(path: &PathBuf, w: u32, h: u32, rgba: &[u8]) {
    let _ = std::fs::create_dir_all(path.parent().unwrap());
    let f = std::fs::File::create(path).unwrap();
    let mut e = png::Encoder::new(std::io::BufWriter::new(f), w, h);
    e.set_color(png::ColorType::Rgba);
    e.set_depth(png::BitDepth::Eight);
    e.write_header().unwrap().write_image_data(rgba).unwrap();
}

/// Draws `ui` both ways; returns (share of pixels differing by more than 48 in a channel,
/// mean absolute difference per channel, CPU ms, Direct2D ms).
fn compare(name: &str, dev: &GpuDevice, ui: &mut Ui, w: u32, h: u32) -> (f64, f64, f64, f64) {
    let (cpu_ms, cpu) = render_offscreen(ui, w, h, 1.0);
    let (gpu_ms, gpu) = d2d_render(dev, ui, w, h, 1.0).expect("Direct2D render");
    // The CPU pixmap is premultiplied RGBA; both scenes are opaque, so compare as they are.
    let c = cpu.data();
    let (mut bad, mut sum) = (0usize, 0u64);
    let mut diff = vec![0u8; c.len()];
    for i in 0..(w * h) as usize {
        let (a, b) = (&c[i * 4..i * 4 + 3], &gpu[i * 4..i * 4 + 3]);
        let d = a.iter().zip(b).map(|(x, y)| x.abs_diff(*y)).max().unwrap();
        sum += a.iter().zip(b).map(|(x, y)| x.abs_diff(*y) as u64).sum::<u64>();
        if d > 48 {
            bad += 1;
            diff[i * 4..i * 4 + 4].copy_from_slice(&[230, 0, 0, 255]);
        } else {
            let g = 180 + (a[0] as u16 / 4) as u8;
            diff[i * 4..i * 4 + 4].copy_from_slice(&[g, g, g, 255]);
        }
    }
    let out = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("target/gpu");
    write_png(&out.join(format!("{name}.d2d.png")), w, h, &gpu);
    write_png(&out.join(format!("{name}.diff.png")), w, h, &diff);
    let n = (w * h) as f64;
    (bad as f64 / n, sum as f64 / (n * 3.0), cpu_ms, gpu_ms)
}

#[test]
fn direct2d_draws_the_samples_like_the_cpu() {
    let dev = device();
    let mut results = Vec::new();
    let (mut ui, _, _) = screen::build(24);
    results.push(("order_form", compare("order_form", &dev, &mut ui, 1366, 768)));
    let (mut ui, ids, state) = car::build();
    for _ in 0..900 {
        car::frame(&mut ui, &ids, &state, 1.0 / 60.0);
    }
    results.push(("car", compare("car", &dev, &mut ui, 1366, 768)));
    let (mut ui, ids, data) = monitor::build();
    for _ in 0..300 {
        monitor::tick(&mut ui, &ids, &data);
    }
    results.push(("monitor", compare("monitor", &dev, &mut ui, 1366, 768)));
    for (name, (bad, mean, cpu_ms, gpu_ms)) in &results {
        eprintln!("{name}: {:.2} % pixels differ by more than 48, mean difference {:.2}, CPU {:.1} ms, Direct2D on WARP {:.1} ms", bad * 100.0, mean, cpu_ms, gpu_ms);
    }
    for (name, (bad, mean, ..)) in &results {
        assert!(*bad < 0.02 && *mean < 3.0, "{name}: {:.2} % differ, mean {:.2}; see target/gpu/{name}.d2d.png and .diff.png", bad * 100.0, mean);
    }
}
