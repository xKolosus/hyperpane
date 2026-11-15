//! InvoiceApp's Factura screen on invoiceapp-ui: the menu, the title row, the line list of
//! `Draft::sample()` (or `--stress N`), the dark totals bar, one quantity field that updates
//! the totals live, a quarterly bar chart and a PNG thumbnail.
//!
//! `--bench`: after 3 s idle, types 50 keystrokes into the quantity field (posted to our own
//! window, never through the OS), times each from posting to the dirty rectangle presented,
//! then times offscreen repaints and the chart, and appends one JSON line to
//! `ui-metrics.jsonl` next to the exe.
#![windows_subsystem = "windows"]

use invoiceapp_core::model::{retention_label, Draft, Kind as LineKind, RETENTION_BP};
use invoiceapp_core::money::{edit_value, eur, parse_fixed, qty};
use invoiceapp_ui::canvas::{Canvas, Color, Image, Rect, Transform};
use invoiceapp_ui::chart::{self, BarChart};
use invoiceapp_ui::skia::SkiaCanvas;
use invoiceapp_ui::text::{register_font, Font};
use invoiceapp_ui::widgets::{Align, Button, Field, Id, Label, Len, Style, Ui, UiEvent};
use invoiceapp_ui::platform::{self, App, Ctx, FrameStats, Options, TitleBar};
use invoiceapp_ui::skia::render_offscreen;
use invoiceapp_ui::theme::Theme;
use invoiceapp_ui::widgets::Key;
use std::io::Write;
use std::rc::Rc;
use std::time::Instant;

const INK: Color = Color::hex(0x16181D);
const BODY: Color = Color::hex(0x2E3238);
const MUTED: Color = Color::hex(0x5A606B);
const CHIP: Color = Color::hex(0xF1F2F4);
const CHIP_HOVER: Color = Color::hex(0xE6E8EB);
const TAG_BG: Color = Color::hex(0xFFE9DF);
const TAG_INK: Color = Color::hex(0x7A2A08);
const ACCENT: Color = Color::hex(0xFF6A2B);
const BAR: Color = Color::hex(0x16181D);
const BAR_MUTED: Color = Color::hex(0xB5BAC3);
const LINE: Color = Color::hex(0xC9CCD2);
const SELECT: Color = Color::hex(0xF7F7F8);

/// InvoiceApp's fonts, registered with the toolkit on first use.
struct Fonts {
    sans400: Font,
    sans500: Font,
    sans600: Font,
    tab400: Font,
    tab500: Font,
    serif600: Font,
}

static F: std::sync::LazyLock<Fonts> = std::sync::LazyLock::new(|| {
    let reg = |b: &'static [u8]| register_font(b).expect("font");
    Fonts {
        sans400: reg(include_bytes!("../../../fonts/figtree/Figtree-Regular.ttf")),
        sans500: reg(include_bytes!("../../../fonts/figtree/Figtree-Medium.ttf")),
        sans600: reg(include_bytes!("../../../fonts/figtree/Figtree-SemiBold.ttf")),
        tab400: reg(include_bytes!("../../../fonts/figtree-tab/FigtreeTab-Regular.ttf")),
        tab500: reg(include_bytes!("../../../fonts/figtree-tab/FigtreeTab-Medium.ttf")),
        serif600: reg(include_bytes!("../../../fonts/source-serif-4/SourceSerif4Display-Semibold.ttf")),
    }
});

fn theme() -> Theme {
    Theme {
        bg: Color::WHITE,
        ink: INK,
        muted: MUTED,
        accent: ACCENT,
        selection: TAG_BG,
        error: Color::hex(0xB3261E),
        scrollbar: MUTED.alpha(110),
        grid: Color::hex(0xE2E4E8),
        axis: LINE,
        font: F.sans400,
        font_numeric: F.tab400,
        font_numeric_strong: F.tab500,
    }
}

/// Facturado por trimestre: a small fixed dataset, in cents.
fn quarters() -> BarChart {
    let cents = [1_842_000i64, 2_431_050, 2_187_000, 1_533_005];
    BarChart {
        labels: ["T1 2026", "T2 2026", "T3 2026", "T4 2026"].map(String::from).to_vec(),
        values: cents.iter().map(|c| *c as f64 / 100.0).collect(),
        value_labels: cents.iter().map(|c| format!("{} €", eur((c + 50) / 100 * 100).trim_end_matches(",00"))).collect(),
        axis_label: |v| format!("{} k", invoiceapp_core::money::fixed_es((v / 100.0).round() as i64, 1, 1).trim_end_matches(",0")),
    }
}

fn button(label: &str, font: Font, size: f32, ink: Color, hover: Color) -> Button {
    Button { label: Label::new(label, font, size, ink).align(Align::Center), icon: None, hover_fill: hover, press_fill: hover, hover_ink: None, focusable: true }
}

struct Ids {
    field: Id,
    edit_line: usize,
    line_amount: Id,
    chapter_amount: Id,
    chapter_line: usize,
    big_label: Id,
    big: Id,
    base_line: Id,
    ret_line: Id,
    isp: Id,
    retention: Id,
    menu: Vec<Id>,
}

fn build(d: &Draft, thumb: Rc<Image>) -> (Ui, TitleBar, Ids) {
    let mut ui = Ui::new(theme());
    let root = ui.root;

    // Title bar: app and company, where you are, search, and the three window buttons.
    let bar = ui.row(root, Style::new().w(Len::Fill(1.0)).h(Len::Px(40.0)).pad(14.0, 0.0, 0.0, 0.0).cross(Align::Center).gap(12.0));
    ui.text(bar, Label::new("InvoiceApp · Construcciones Ejemplo S.L.", F.sans400, 13.0, BODY), Style::new());
    ui.column(bar, Style::new().w(Len::Fill(1.0)));
    ui.text(bar, Label::new(&format!("{}  /  Borrador  ·  Guardado", d.client.name), F.sans400, 13.0, MUTED), Style::new());
    ui.button(bar, button("Buscar o hacer algo   Ctrl K", F.sans400, 13.0, BODY, CHIP_HOVER), Style::new().h(Len::Px(30.0)).pad(10.0, 0.0, 10.0, 0.0).radius(8.0).fill(CHIP));
    let caption = |icon| Button {
        label: Label::new("", F.sans400, 12.0, INK),
        icon: Some(icon),
        hover_fill: Color::hex(0xE9EAEC),
        press_fill: Color::hex(0xDCDEE1),
        hover_ink: None,
        focusable: false,
    };
    let min = ui.button(bar, caption(invoiceapp_ui::widgets::Icon::Minimize), Style::new().size(46.0, 40.0));
    let max = ui.button(bar, caption(invoiceapp_ui::widgets::Icon::Maximize), Style::new().size(46.0, 40.0));
    let close = ui.button(bar, Button { hover_fill: Color::hex(0xC42B1C), press_fill: Color::hex(0xC94F43), hover_ink: Some(Color::WHITE), ..caption(invoiceapp_ui::widgets::Icon::Close) }, Style::new().size(46.0, 40.0));
    // Pull the window buttons together (the row's gap is for the other items).
    ui.nodes[bar].style.gap = 0.0;
    for &k in &ui.nodes[bar].children.clone()[..4] {
        ui.nodes[k].style.pad[2] += 12.0;
    }

    let body = ui.row(root, Style::new().w(Len::Fill(1.0)).h(Len::Fill(1.0)));

    // Slim menu.
    let menu_col = ui.column(body, Style::new().w(Len::Px(68.0)).h(Len::Fill(1.0)).pad(0.0, 12.0, 0.0, 16.0).gap(3.0).cross(Align::Center));
    let mut menu = Vec::new();
    let items = ["Inicio", "Obras", "Presup.", "Facturas", "Clientes", "Cobros", "Gastos"];
    let mut nav = |ui: &mut Ui, parent: Id, i: usize, label: &str| {
        let active = i == 3;
        let b = ui.button(
            parent,
            Button { label: Label::new("", F.sans400, 12.0, INK), icon: None, hover_fill: CHIP, press_fill: CHIP_HOVER, hover_ink: None, focusable: true },
            Style { fill: active.then_some(CHIP), ..Style::new().size(56.0, 34.0).radius(6.0).cross(Align::Center).main(Align::Center) },
        );
        ui.text(b, Label::new(label, if active { F.sans600 } else { F.sans400 }, 12.0, if active { INK } else { BODY }), Style::new());
        ui.text(b, Label::new(&format!("Ctrl {}", i + 1), F.sans400, 10.0, MUTED), Style::new());
        menu.push(b);
    };
    for (i, label) in items.iter().enumerate() {
        nav(&mut ui, menu_col, i, label);
    }
    ui.column(menu_col, Style::new().h(Len::Fill(1.0)));
    nav(&mut ui, menu_col, 7, "Ajustes");

    // The document.
    let main = ui.column(body, Style::new().w(Len::Fill(1.0)).h(Len::Fill(1.0)).pad(22.0, 16.0, 24.0, 0.0));
    ui.text(main, Label::new(&d.title, F.serif600, 34.0, INK), Style::new());
    ui.column(main, Style::new().h(Len::Px(10.0)));
    let tags = ui.row(main, Style::new().gap(6.0).h(Len::Px(30.0)));
    let tag = |ui: &mut Ui, label: &str, on: bool, strong: bool| {
        let (fill, ink) = if on { (TAG_BG, TAG_INK) } else { (CHIP, INK) };
        let font = if strong { F.sans600 } else { F.sans500 };
        ui.button(tags, button(label, font, 13.0, ink, if on { Color::hex(0xFFDCCB) } else { CHIP_HOVER }), Style::new().h(Len::Px(30.0)).pad(10.0, 0.0, 10.0, 0.0).radius(8.0).fill(fill))
    };
    tag(&mut ui, "Factura · Borrador", false, true);
    tag(&mut ui, "Cliente · F4", false, false);
    tag(&mut ui, &d.period, false, false);
    tag(&mut ui, &d.date, false, false);
    let isp = tag(&mut ui, "Inversión del sujeto pasivo", d.isp, false);
    let retention = tag(&mut ui, &retention_label(RETENTION_BP, false).replace(" de garantía", ""), d.retention_bp > 0, false);
    ui.column(main, Style::new().h(Len::Px(12.0)));

    let list = ui.list(main, Style::new().w(Len::Fill(1.0)).h(Len::Fill(1.0)).pad(0.0, 0.0, 10.0, 0.0));
    let edit_line = d.lines.iter().position(|l| l.kind != LineKind::Chapter).unwrap_or(0);
    let chapter_line = d.chapter_of(edit_line).unwrap_or(0);
    let (mut field, mut line_amount, mut chapter_amount) = (0, 0, 0);
    for (i, l) in d.lines.iter().enumerate() {
        if l.kind == LineKind::Chapter {
            let row = ui.row(list, Style::new().w(Len::Fill(1.0)).h(Len::Px(36.0)).pad(4.0, 13.0, 14.0, 5.0).cross(Align::Center));
            ui.text(row, Label::new(&l.desc, F.sans600, 15.0, INK), Style::new().w(Len::Fill(1.0)));
            let a = ui.text(row, Label::new(&eur(d.chapter_sum(i)), F.tab500, 13.0, INK).align(Align::End), Style::new());
            if i == chapter_line {
                chapter_amount = a;
            }
            continue;
        }
        let row = ui.row(list, Style::new().w(Len::Fill(1.0)).h(Len::Px(31.0)).pad(4.0, 0.0, 14.0, 0.0).gap(14.0).cross(Align::Center));
        ui.text(row, Label::new(&l.desc, F.sans400, 14.0, BODY), Style::new().w(Len::Fill(1.0)));
        if i == edit_line {
            let cell = ui.row(row, Style::new().w(Len::Px(92.0)).h(Len::Px(26.0)).gap(5.0).cross(Align::Center));
            let mut f = Field::new(&edit_value(l.qty_milli, 3), F.tab400, 12.5, INK);
            f.align = Align::End;
            field = ui.field(cell, f, Style::new().w(Len::Fill(1.0)).h(Len::Px(26.0)).pad(6.0, 0.0, 6.0, 0.0).radius(6.0).fill(SELECT).border(1.0, LINE));
            ui.text(cell, Label::new(&l.unit, F.tab400, 12.5, MUTED), Style::new());
        } else {
            ui.text(row, Label::new(&format!("{} {}", qty(l.qty_milli), l.unit), F.tab400, 12.5, MUTED).align(Align::End), Style::new().w(Len::Px(92.0)));
        }
        ui.text(row, Label::new(&eur(l.price_cents), F.tab400, 12.5, MUTED).align(Align::End), Style::new().w(Len::Px(74.0)));
        let a = ui.text(row, Label::new(&eur(l.amount()), F.tab400, 13.0, INK).align(Align::End), Style::new().w(Len::Px(88.0)));
        if i == edit_line {
            line_amount = a;
        }
    }

    // The dark totals bar.
    let holder = ui.row(main, Style::new().w(Len::Fill(1.0)).h(Len::Px(96.0)).pad(0.0, 14.0, 10.0, 14.0));
    let tb = ui.row(holder, Style::new().w(Len::Fill(1.0)).h(Len::Px(68.0)).fill(BAR).radius(12.0).pad(20.0, 0.0, 10.0, 0.0).gap(14.0).cross(Align::Center));
    let big_col = ui.column(tb, Style::new());
    let big_label = ui.text(big_col, Label::new("Líquido a cobrar", F.sans400, 12.0, BAR_MUTED), Style::new());
    let big = ui.text(big_col, Label::new("", F.serif600, 29.0, Color::WHITE), Style::new());
    let lines_col = ui.column(tb, Style::new().w(Len::Fill(1.0)));
    let base_line = ui.text(lines_col, Label::new("", F.tab400, 12.0, BAR_MUTED), Style::new());
    let ret_line = ui.text(lines_col, Label::new("", F.tab400, 12.0, BAR_MUTED), Style::new());
    ui.button(tb, button("Datos  F3", F.sans600, 14.0, Color::WHITE, Color::hex(0x3A3F47)), Style::new().h(Len::Px(46.0)).pad(18.0, 0.0, 18.0, 0.0).radius(10.0).fill(Color::hex(0x2E3238)));
    ui.button(tb, button("Emitir factura  F12", F.sans600, 14.0, INK, Color::hex(0xFF8350)), Style::new().h(Len::Px(46.0)).pad(18.0, 0.0, 18.0, 0.0).radius(10.0).fill(ACCENT));

    // The aside: a quarterly chart and a photo, where the PDF preview goes in the real app.
    let aside = ui.column(body, Style::new().w(Len::Px(440.0)).h(Len::Fill(1.0)).fill(CHIP).pad(24.0, 20.0, 24.0, 16.0).gap(12.0));
    let card = ui.column(aside, Style::new().w(Len::Fill(1.0)).fill(Color::WHITE).radius(12.0).pad_all(14.0).gap(8.0));
    ui.text(card, Label::new("Facturado por trimestre", F.sans600, 15.0, INK), Style::new());
    let data = Rc::new(quarters());
    let th = theme();
    ui.custom(card, Rc::new(move |c: &mut dyn Canvas, r: Rect| chart::draw(c, r, &data, &th)), Style::new().w(Len::Fill(1.0)).h(Len::Px(210.0)));
    let card = ui.column(aside, Style::new().w(Len::Fill(1.0)).fill(Color::WHITE).radius(12.0).pad_all(14.0).gap(8.0));
    ui.text(card, Label::new("Foto de obra", F.sans600, 15.0, INK), Style::new());
    ui.custom(
        card,
        Rc::new(move |c: &mut dyn Canvas, r: Rect| {
            let s = (r.w / thumb.width as f32).min(r.h / thumb.height as f32);
            let (w, h) = (thumb.width as f32 * s, thumb.height as f32 * s);
            c.draw_image(&thumb, Rect::new(r.x, r.y + (r.h - h) / 2.0, w, h));
        }),
        Style::new().w(Len::Fill(1.0)).h(Len::Px(150.0)),
    );
    ui.text(card, Label::new("PNG decodificado y reducido al arrancar (muestra).", F.sans400, 12.0, MUTED), Style::new());
    ui.column(aside, Style::new().h(Len::Fill(1.0)));
    let buttons = ui.row(aside, Style::new().w(Len::Fill(1.0)).h(Len::Px(44.0)).gap(6.0));
    for label in ["Página 1 de 1", "PDF · Ctrl P"] {
        ui.button(buttons, button(label, F.sans500, 14.0, INK, CHIP_HOVER), Style::new().w(Len::Fill(1.0)).h(Len::Px(44.0)).radius(10.0).fill(Color::WHITE));
    }

    let ids = Ids { field, edit_line, line_amount, chapter_amount, chapter_line, big_label, big, base_line, ret_line, isp, retention, menu };
    (ui, TitleBar { height: 40.0, min, max, close }, ids)
}

fn memory_mb() -> (f64, f64) {
    use windows_sys::Win32::System::ProcessStatus::{K32GetProcessMemoryInfo, PROCESS_MEMORY_COUNTERS, PROCESS_MEMORY_COUNTERS_EX};
    use windows_sys::Win32::System::Threading::GetCurrentProcess;
    let mut c: PROCESS_MEMORY_COUNTERS_EX = unsafe { std::mem::zeroed() };
    c.cb = std::mem::size_of::<PROCESS_MEMORY_COUNTERS_EX>() as u32;
    unsafe { K32GetProcessMemoryInfo(GetCurrentProcess(), &mut c as *mut _ as *mut PROCESS_MEMORY_COUNTERS, c.cb) };
    (c.WorkingSetSize as f64 / 1048576.0, c.PrivateUsage as f64 / 1048576.0)
}

fn since_process_start_ms() -> f64 {
    use windows_sys::Win32::Foundation::FILETIME;
    use windows_sys::Win32::System::SystemInformation::GetSystemTimeAsFileTime;
    use windows_sys::Win32::System::Threading::{GetCurrentProcess, GetProcessTimes};
    let z = FILETIME { dwLowDateTime: 0, dwHighDateTime: 0 };
    let (mut created, mut exit, mut kernel, mut user, mut now) = (z, z, z, z, z);
    let ticks = |t: FILETIME| ((t.dwHighDateTime as u64) << 32) | t.dwLowDateTime as u64;
    unsafe {
        GetProcessTimes(GetCurrentProcess(), &mut created, &mut exit, &mut kernel, &mut user);
        GetSystemTimeAsFileTime(&mut now);
    }
    (ticks(now) - ticks(created)) as f64 / 10_000.0
}

fn stats(name: &str, v: &[f64]) -> String {
    if v.is_empty() {
        return format!("\"{name}_n\":0");
    }
    let mut s = v.to_vec();
    s.sort_by(|a, b| a.partial_cmp(b).unwrap());
    let at = |q: f64| s[((s.len() - 1) as f64 * q).round() as usize];
    format!("\"{name}_median_ms\":{:.3},\"{name}_p95_ms\":{:.3},\"{name}_max_ms\":{:.3},\"{name}_n\":{}", at(0.5), at(0.95), s[s.len() - 1], s.len())
}

const KEYS: usize = 50;
const T_START: usize = 100;
const T_KEY: usize = 101;

#[derive(Default)]
struct Bench {
    sent: Option<Instant>,
    keys: usize,
    key_ms: Vec<f64>,
    render_ms: Vec<f64>,
    pixels: Vec<f64>,
    followed: usize,
    last_total: String,
    fields: Vec<String>,
}

struct Factura {
    draft: Draft,
    ids: Ids,
    bench: Option<Bench>,
    first_present: Option<f64>,
    main_ms: f64,
    built_ms: f64,
    lines: usize,
    armed: bool,
}

impl Factura {
    fn refresh_totals(&self, ui: &mut Ui) {
        let d = &self.draft;
        let t = d.totals();
        let iva = if d.isp { format!("IVA {} € (ISP)", eur(t.iva)) } else { format!("IVA 21 % {} €", eur(t.iva)) };
        ui.set_text(self.ids.base_line, &format!("Base {} € · {iva}", eur(t.base)));
        if d.retention_bp > 0 {
            ui.set_text(self.ids.big_label, "Líquido a cobrar");
            ui.set_text(self.ids.big, &format!("{} €", eur(t.net)));
            let label = retention_label(d.retention_bp, d.retention_irpf).replace(" de garantía", "");
            ui.set_text(self.ids.ret_line, &format!("{label} −{} € · {} líneas", eur(t.retention), t.items));
        } else {
            ui.set_text(self.ids.big_label, "Total con IVA");
            ui.set_text(self.ids.big, &format!("{} €", eur(t.total)));
            ui.set_text(self.ids.ret_line, &format!("Sin retención · {} líneas", t.items));
        }
        ui.set_text(self.ids.line_amount, &eur(d.lines[self.ids.edit_line].amount()));
        ui.set_text(self.ids.chapter_amount, &eur(d.chapter_sum(self.ids.chapter_line)));
    }

    fn finish_bench(&mut self, ui: &mut Ui, ctx: &Ctx) {
        let Some(b) = self.bench.as_mut() else { return };
        let mut f = std::mem::take(&mut b.fields);
        f.push(stats("keystroke_to_present", &b.key_ms));
        f.push(stats("keystroke_render", &b.render_ms));
        f.push(format!("\"keystroke_pixels_median\":{}", { let mut p = b.pixels.clone(); p.sort_by(|a, c| a.partial_cmp(c).unwrap()); p.get(p.len() / 2).copied().unwrap_or(0.0) }));
        f.push(format!("\"total_followed\":{},\"keys\":{}", b.followed, b.key_ms.len()));
        // The chart alone, offscreen: first draw (glyphs not cached at that size) and warm.
        let data = quarters();
        let th = theme();
        let mut pm = tiny_skia::Pixmap::new(392, 210).unwrap();
        let mut chart_ms = Vec::new();
        for _ in 0..51 {
            let t = Instant::now();
            let mut c = SkiaCanvas::new(pm.as_mut(), Transform::IDENTITY, false);
            c.clear(Color::WHITE);
            chart::draw(&mut c, Rect::new(0.0, 0.0, 392.0, 210.0), &data, &th);
            chart_ms.push(t.elapsed().as_secs_f64() * 1000.0);
        }
        f.push(format!("\"chart_first_ms\":{:.3}", chart_ms[0]));
        f.push(stats("chart_draw", &chart_ms[1..]));
        // Full repaints (layout + every pixel) at two window sizes, scale 1.
        for (w, h) in [(1366u32, 768u32), (1920, 1080)] {
            let mut v = Vec::new();
            for _ in 0..15 {
                v.push(render_offscreen(ui, w, h, 1.0).0);
            }
            f.push(stats(&format!("full_repaint_{w}x{h}"), &v[1..]));
        }
        // 4K at 200 %: the whole screen, and the chart stretched over the whole screen
        // (a stand-in for a large diagram redrawn every frame).
        let mut v = Vec::new();
        for _ in 0..8 {
            v.push(render_offscreen(ui, 3840, 2160, 2.0).0);
        }
        f.push(stats("full_repaint_3840x2160_200pct", &v[1..]));
        let mut big = tiny_skia::Pixmap::new(3840, 2160).unwrap();
        let mut v = Vec::new();
        for _ in 0..8 {
            let t = Instant::now();
            let mut c = SkiaCanvas::new(big.as_mut(), Transform::scale(2.0, 2.0), false);
            c.clear(Color::WHITE);
            chart::draw(&mut c, Rect::new(0.0, 0.0, 1920.0, 1080.0), &data, &th);
            v.push(t.elapsed().as_secs_f64() * 1000.0);
        }
        f.push(stats("chart_fullscreen_4k", &v[1..]));
        let (ws, private) = memory_mb();
        f.push(format!("\"end_ws_mb\":{ws:.1},\"end_private_mb\":{private:.1}"));
        let json = format!("{{{}}}", f.join(","));
        if let Ok(exe) = std::env::current_exe() {
            if let Ok(mut file) = std::fs::OpenOptions::new().create(true).append(true).open(exe.with_file_name("ui-metrics.jsonl")) {
                let _ = writeln!(file, "{json}");
            }
        }
        if std::env::args().any(|a| a == "--shot") {
            let (_, pm) = render_offscreen(ui, 1366, 768, 1.0);
            let _ = save_png(&pm, &std::env::current_exe().unwrap().with_file_name("ui-factura.png"));
        }
        ctx.close();
    }
}

fn save_png(pm: &tiny_skia::Pixmap, path: &std::path::Path) -> Result<(), String> {
    let file = std::fs::File::create(path).map_err(|e| e.to_string())?;
    let mut enc = png::Encoder::new(std::io::BufWriter::new(file), pm.width(), pm.height());
    enc.set_color(png::ColorType::Rgba);
    enc.set_depth(png::BitDepth::Eight);
    let mut w = enc.write_header().map_err(|e| e.to_string())?;
    w.write_image_data(pm.data()).map_err(|e| e.to_string())
}

impl App for Factura {
    fn event(&mut self, ui: &mut Ui, ev: UiEvent, _ctx: &Ctx) {
        match ev {
            UiEvent::Changed(id) if id == self.ids.field => match parse_fixed(ui.field_text(id), 3) {
                Some(v) => {
                    ui.set_invalid(id, false);
                    self.draft.lines[self.ids.edit_line].qty_milli = v;
                    self.refresh_totals(ui);
                }
                None => ui.set_invalid(id, true),
            },
            UiEvent::Clicked(id) if id == self.ids.isp => {
                self.draft.isp = !self.draft.isp;
                ui.set_fill(id, Some(if self.draft.isp { TAG_BG } else { CHIP }));
                self.refresh_totals(ui);
            }
            UiEvent::Clicked(id) if id == self.ids.retention => {
                self.draft.retention_bp = if self.draft.retention_bp > 0 { 0 } else { RETENTION_BP };
                ui.set_fill(id, Some(if self.draft.retention_bp > 0 { TAG_BG } else { CHIP }));
                self.refresh_totals(ui);
            }
            UiEvent::Clicked(id) if self.ids.menu.contains(&id) => {
                for &m in &self.ids.menu {
                    ui.set_fill(m, (m == id).then_some(CHIP));
                }
            }
            _ => {}
        }
    }

    fn timer(&mut self, ui: &mut Ui, id: usize, ctx: &Ctx) {
        match id {
            T_START => {
                ctx.kill_timer(T_START);
                let (ws, private) = memory_mb();
                if let Some(b) = self.bench.as_mut() {
                    b.fields.push(format!("\"idle_ws_mb\":{ws:.1},\"idle_private_mb\":{private:.1}"));
                }
                // Edit the quantity of the first partida, caret at the end.
                ui.focus(Some(self.ids.field), false);
                ctx.set_timer(T_KEY, 40);
            }
            T_KEY => {
                let Some(b) = self.bench.as_mut() else { return };
                if b.sent.is_some() {
                    return; // the last key has not been presented yet
                }
                if b.keys >= KEYS {
                    ctx.kill_timer(T_KEY);
                    self.finish_bench(ui, ctx);
                    return;
                }
                b.sent = Some(Instant::now());
                if b.keys % 2 == 0 {
                    ctx.post_char('7');
                } else {
                    ctx.post_key(Key::Backspace);
                }
                b.keys += 1;
            }
            _ => {}
        }
    }

    fn presented(&mut self, ui: &mut Ui, frame: &FrameStats, ctx: &Ctx) {
        if self.first_present.is_none() {
            let ms = since_process_start_ms();
            self.first_present = Some(ms);
            if let Some(b) = self.bench.as_mut() {
                let marks: Vec<String> = platform::startup_marks().iter().map(|(n, t)| format!("\"run_{n}_ms\":{t:.1}")).collect();
                b.fields.push(marks.join(","));
                b.fields.push(format!("\"lines\":{},\"main_ms\":{:.1},\"tree_built_ms\":{:.1},\"first_present_ms\":{ms:.1},\"first_render_ms\":{:.2}", self.lines, self.main_ms, self.built_ms, frame.render_ms));
            }
        }
        let total = ui.nodes[self.ids.big].text().to_string();
        if let Some(b) = self.bench.as_mut() {
            if !self.armed {
                self.armed = true;
                ctx.set_timer(T_START, 3000);
            }
            if let Some(t0) = b.sent.take() {
                b.key_ms.push((frame.presented_at - t0).as_secs_f64() * 1000.0);
                b.render_ms.push(frame.render_ms);
                b.pixels.push(frame.pixels as f64);
                // Every keystroke changes the quantity, so the total on screen must move.
                if total != b.last_total {
                    b.followed += 1;
                }
            }
            b.last_total = total;
        }
    }
}

fn main() {
    let main_ms = since_process_start_ms();
    let args: Vec<String> = std::env::args().collect();
    let stress = args.iter().position(|a| a == "--stress").and_then(|i| args.get(i + 1)).and_then(|n| n.parse::<usize>().ok());
    let bench = args.iter().any(|a| a == "--bench");
    let draft = match stress {
        Some(n) => Draft::stress(n),
        None => Draft::sample(),
    };
    let photo = invoiceapp_ui::image::decode_png(include_bytes!("../assets/obra.png")).expect("sample photo");
    let thumb = Rc::new(invoiceapp_ui::image::thumbnail(&photo, 728, 300));
    let (mut ui, bar, ids) = build(&draft, thumb);
    let lines = draft.lines.len();
    let built_ms = since_process_start_ms();
    let app = Factura { draft, ids, bench: bench.then(Bench::default), first_present: None, lines, armed: false, main_ms, built_ms };
    app.refresh_totals(&mut ui);
    let opts = Options { title: "InvoiceApp".into(), width: 1366.0, height: 768.0, min_width: 1100.0, min_height: 620.0 };
    std::process::exit(platform::run(opts, ui, bar, Box::new(app)));
}
