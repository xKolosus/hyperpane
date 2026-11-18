//! A neutral sample screen, shared by the demo, the benchmark and the tests (picture and
//! behaviour). It uses every widget the library has: the title bar, a side menu, text in
//! several fonts, single-line fields, buttons, a scrolling list, the bar chart and an
//! image. One field (quantity) drives the line amount and the totals, so typing into it
//! changes text in several places, like a real form.
//!
//! Included with `#[path]` from `examples/` and `tests/`; it is not part of the library.
#![allow(dead_code)]

use hyperpane::canvas::{Canvas, Color, Image, Rect};
use hyperpane::chart::{self, BarChart};
use hyperpane::platform::TitleBar;
use hyperpane::text::{register_font, Font};
use hyperpane::widgets::{Align, Button, Choice, Field, Icon, Id, Label, Len, Overlay, ShortcutTarget, Style, Ui};
use hyperpane::Theme;
use std::rc::Rc;
use std::sync::OnceLock;

pub const INK: Color = Color::hex(0x1B1D22);
pub const BODY: Color = Color::hex(0x3A3F47);
pub const MUTED: Color = Color::hex(0x6B717C);
pub const LINE: Color = Color::hex(0xDADDE2);
pub const CHIP: Color = Color::hex(0xF1F2F4);
pub const CHIP_HOVER: Color = Color::hex(0xE6E8EB);
pub const ACCENT: Color = Color::hex(0x2F5BD3);
pub const SOFT: Color = Color::hex(0xE3EAFB);
pub const BAR: Color = Color::hex(0x16181D);

/// The sample's colours, light or dark. The library's own drawing follows the `Theme`
/// (`theme_for`); everything the app draws follows this.
#[derive(Clone, Copy)]
pub struct Palette {
    pub bg: Color,
    pub side: Color,
    pub ink: Color,
    pub body: Color,
    pub muted: Color,
    pub line: Color,
    pub grid: Color,
    pub chip: Color,
    pub chip_hover: Color,
    pub caption_press: Color,
    pub accent: Color,
    pub accent_hover: Color,
    pub on_accent: Color,
    pub soft: Color,
    pub bar: Color,
    pub bar_ink: Color,
    pub bar_muted: Color,
    pub bar_hover: Color,
    pub error: Color,
    pub danger: Color,
    pub danger_hover: Color,
    pub dialog: Color,
    /// A dark dialog needs an edge: its shadow does not show on a dark scrim.
    pub dialog_border: Option<Color>,
}

pub const LIGHT: Palette = Palette {
    bg: Color::WHITE,
    side: Color::hex(0xFAFAFB),
    ink: INK,
    body: BODY,
    muted: MUTED,
    line: LINE,
    grid: Color::hex(0xE2E4E8),
    chip: CHIP,
    chip_hover: CHIP_HOVER,
    caption_press: Color::hex(0xDCDEE1),
    accent: ACCENT,
    accent_hover: Color::hex(0x3B67DF),
    on_accent: Color::WHITE,
    soft: SOFT,
    bar: BAR,
    bar_ink: Color::WHITE,
    bar_muted: Color::hex(0xB8BDC6),
    bar_hover: Color::hex(0x2A2D33),
    error: Color::hex(0xB3261E),
    danger: Color::hex(0xB3261E),
    danger_hover: Color::hex(0xC42B1C),
    dialog: Color::WHITE,
    dialog_border: None,
};

pub const DARK: Palette = Palette {
    bg: Color::hex(0x17191D),
    side: Color::hex(0x1C1F24),
    ink: Color::hex(0xE8EAED),
    body: Color::hex(0xC9CDD3),
    muted: Color::hex(0x9AA0A8),
    line: Color::hex(0x30343B),
    grid: Color::hex(0x2B2F36),
    chip: Color::hex(0x262A30),
    chip_hover: Color::hex(0x30353C),
    caption_press: Color::hex(0x3A3F47),
    accent: Color::hex(0x4F7BF0),
    accent_hover: Color::hex(0x6189F2),
    on_accent: Color::WHITE,
    soft: Color::hex(0x2C4170),
    bar: Color::hex(0x0F1013),
    bar_ink: Color::hex(0xF1F3F5),
    bar_muted: Color::hex(0x9AA0A8),
    bar_hover: Color::hex(0x24272D),
    error: Color::hex(0xF2726B),
    danger: Color::hex(0xC7372C),
    danger_hover: Color::hex(0xD8483D),
    dialog: Color::hex(0x22252B),
    dialog_border: Some(Color::hex(0x3A3F47)),
};

/// What the rest of the machine was doing while a benchmark ran, for its row: CPU time
/// used by other processes as a share of all cores' time (`GetSystemTimes` less this
/// process's own `GetProcessTimes`). A row taken under a compile says so.
pub struct Load {
    idle: u64,
    busy: u64,
    own: u64,
}

#[cfg(windows)]
fn system_times() -> (u64, u64, u64) {
    use windows_sys::Win32::Foundation::FILETIME;
    use windows_sys::Win32::System::Threading::{GetCurrentProcess, GetProcessTimes, GetSystemTimes};
    let ft = |f: FILETIME| (f.dwHighDateTime as u64) << 32 | f.dwLowDateTime as u64;
    unsafe {
        let z = FILETIME { dwLowDateTime: 0, dwHighDateTime: 0 };
        let (mut idle, mut kernel, mut user) = (z, z, z);
        GetSystemTimes(&mut idle, &mut kernel, &mut user);
        let (mut c, mut e, mut pk, mut pu) = (z, z, z, z);
        GetProcessTimes(GetCurrentProcess(), &mut c, &mut e, &mut pk, &mut pu);
        // Kernel time includes idle time.
        (ft(idle), ft(kernel) + ft(user) - ft(idle), ft(pk) + ft(pu))
    }
}

#[cfg(not(windows))]
fn system_times() -> (u64, u64, u64) {
    (0, 0, 0)
}

impl Load {
    pub fn start() -> Load {
        let (idle, busy, own) = system_times();
        Load { idle, busy, own }
    }

    /// Other processes' share of all cores since `start`, in percent (0 when unknown).
    pub fn other_pct(&self) -> f64 {
        let (idle, busy, own) = system_times();
        let (idle, busy, own) = (idle.saturating_sub(self.idle), busy.saturating_sub(self.busy), own.saturating_sub(self.own));
        let all = idle + busy;
        if all == 0 {
            return 0.0;
        }
        busy.saturating_sub(own) as f64 / all as f64 * 100.0
    }

    /// `"load_pct":x.x,"threads":n,"refresh_hz":r` for a bench row: the other load, the
    /// raster threads the library uses on this machine, and the primary display's refresh
    /// rate (the frame budget is one refresh: 6.9 ms at 144 Hz, 16.7 at 60).
    pub fn fields(&self) -> String {
        format!("{},\"refresh_hz\":{:.0}", self.load_fields(), hyperpane::platform::primary_refresh_hz())
    }

    /// The same without the refresh rate (a window row records its own display's).
    pub fn load_fields(&self) -> String {
        format!("\"load_pct\":{:.1},\"threads\":{}", self.other_pct(), hyperpane::pool::threads())
    }
}

/// The layer policy's view of every paint node, as a JSON array for the benches: its name
/// (or id), where the policy puts it (Cpu, Wanting = would move to the GPU), its median CPU
/// ms and how many of the last 60 frames drew it.
pub fn layer_summary(ui: &hyperpane::Ui) -> String {
    let items: Vec<String> = ui
        .layer_report()
        .iter()
        .filter(|l| l.drawn > 0)
        .map(|l| format!("{{\"node\":{:?},\"state\":\"{:?}\",\"median_ms\":{:.2},\"drawn\":{}}}", ui.name(l.id).map(str::to_string).unwrap_or_else(|| format!("#{}", l.id)), l.state, l.median_ms, l.drawn))
        .collect();
    format!("[{}]", items.join(","))
}

/// The palette in the system's contrast colours: backgrounds `window`, text and lines
/// `window_text`, accents and selection `highlight` (with `highlight_text` on them), links
/// and errors `hotlight`. Hover fills stay the button face: in a contrast theme the outline
/// and focus ring show state, not a tint.
pub fn contrast(c: &hyperpane::SystemColors) -> Palette {
    Palette {
        bg: c.window,
        side: c.window,
        ink: c.window_text,
        body: c.window_text,
        muted: c.window_text,
        line: c.window_text,
        grid: c.gray_text,
        chip: c.button_face,
        chip_hover: c.button_face,
        caption_press: c.button_face,
        accent: c.highlight,
        accent_hover: c.highlight,
        on_accent: c.highlight_text,
        soft: c.highlight,
        bar: c.window,
        bar_ink: c.window_text,
        bar_muted: c.window_text,
        bar_hover: c.button_face,
        error: c.hotlight,
        danger: c.highlight,
        danger_hover: c.highlight,
        dialog: c.window,
        dialog_border: Some(c.window_text),
    }
}

#[derive(Clone, Copy)]
pub struct Fonts {
    pub sans: Font,
    pub sans_med: Font,
    pub sans_semi: Font,
    pub tab: Font,
    pub tab_med: Font,
    pub tab_bold: Font,
    pub serif: Font,
}

/// Registers the OFL fonts in `assets/fonts` once per process.
pub fn fonts() -> Fonts {
    static F: OnceLock<Fonts> = OnceLock::new();
    *F.get_or_init(|| {
        let r = |b: &'static [u8]| register_font(b).expect("font");
        Fonts {
            sans: r(include_bytes!("../../assets/fonts/figtree/Figtree-Regular.ttf")),
            sans_med: r(include_bytes!("../../assets/fonts/figtree/Figtree-Medium.ttf")),
            sans_semi: r(include_bytes!("../../assets/fonts/figtree/Figtree-SemiBold.ttf")),
            tab: r(include_bytes!("../../assets/fonts/figtree-tab/FigtreeTab-Regular.ttf")),
            tab_med: r(include_bytes!("../../assets/fonts/figtree-tab/FigtreeTab-Medium.ttf")),
            tab_bold: r(include_bytes!("../../assets/fonts/figtree-tab/FigtreeTab-Bold.ttf")),
            serif: r(include_bytes!("../../assets/fonts/source-serif-4/SourceSerif4Display-Semibold.ttf")),
        }
    })
}

pub fn theme() -> Theme {
    theme_for(&LIGHT)
}

pub fn theme_for(p: &Palette) -> Theme {
    let f = fonts();
    Theme {
        bg: p.bg,
        ink: p.ink,
        muted: p.muted,
        accent: p.accent,
        selection: p.soft,
        error: p.error,
        scrollbar: p.muted.alpha(110),
        grid: p.grid,
        axis: p.line,
        font: f.sans,
        font_numeric: f.tab,
        font_numeric_strong: f.tab_med,
    }
}

pub fn chart_data() -> BarChart {
    let v = [18_420.0, 24_310.5, 21_870.0, 15_330.05];
    BarChart {
        labels: ["Q1", "Q2", "Q3", "Q4"].map(String::from).to_vec(),
        values: v.to_vec(),
        value_labels: v.iter().map(|x| format!("{:.1} k", x / 1000.0)).collect(),
        axis_label: |v| format!("{} k", (v / 1000.0).round()),
    }
}

/// The sample photo, decoded and reduced to the size it is shown at, kept once:
/// premultiplied for drawing (`Image::premultiplied`), not straight beside it as well.
pub fn thumb() -> Rc<Image> {
    let photo = hyperpane::image::decode_png(include_bytes!("../../assets/obra.png")).expect("sample photo");
    let t = hyperpane::image::thumbnail(&photo, 600, 260);
    Rc::new(Image::premultiplied(t.width, t.height, t.rgba))
}

pub fn button(label: &str, font: Font, size: f32, ink: Color, hover: Color) -> Button {
    Button { label: Label::new(label, font, size, ink).align(Align::Center), icon: None, hover_fill: hover, press_fill: hover, hover_ink: None, focusable: true }
}

/// One line of the order: description, quantity, unit price in cents.
pub struct Line {
    pub name: String,
    pub qty: f64,
    pub price: i64,
}

pub fn lines(n: usize) -> Vec<Line> {
    const NAMES: [&str; 8] = ["Ceramic floor tiles, 60×60", "Tile adhesive C2TE, 25 kg", "Grout, anthracite", "Levelling compound", "Skirting board, oak", "Labour: tiling, m²", "Waterproofing membrane", "Corner trims, aluminium"];
    (0..n).map(|i| Line { name: format!("{}{}", NAMES[i % NAMES.len()], if i >= NAMES.len() { format!(" ({})", i / NAMES.len() + 1) } else { String::new() }), qty: 1.0 + (i * 7 % 23) as f64, price: 450 + (i as i64 * 1_337) % 9_000 }).collect()
}

pub fn money(cents: i64) -> String {
    let neg = cents < 0;
    let c = cents.abs();
    let units = (c / 100).to_string();
    let mut grouped = String::new();
    for (i, ch) in units.chars().enumerate() {
        if i > 0 && (units.len() - i) % 3 == 0 {
            grouped.push(',');
        }
        grouped.push(ch);
    }
    format!("{}{grouped}.{:02}", if neg { "−" } else { "" }, c % 100)
}

pub fn amount(l: &Line) -> i64 {
    (l.qty * l.price as f64).round() as i64
}

pub struct Ids {
    pub bar: TitleBar,
    pub menu: Vec<Id>,
    pub customer: Id,
    pub reference: Id,
    pub qty: Id,
    /// The tax rate: a choice of `TAX_RATES`.
    pub tax: Id,
    pub list: Id,
    pub first_amount: Id,
    pub subtotal: Id,
    pub total: Id,
    pub save: Id,
    pub cancel: Id,
    pub chart: Id,
    /// "Discard this order?": opened by Cancel.
    pub dialog: Id,
    pub dialog_keep: Id,
    pub dialog_discard: Id,
}

pub const ACTION_SEARCH: u32 = 1;

pub const TAX_RATES: [(&str, f64); 4] = [("21 %", 0.21), ("10 %", 0.10), ("4 %", 0.04), ("Exempt", 0.0)];

/// Builds the screen with `n` order lines, light.
pub fn build(n: usize) -> (Ui, Ids, Vec<Line>) {
    build_with(n, &LIGHT)
}

/// Builds the screen with `n` order lines in a palette.
pub fn build_with(n: usize, pal: &Palette) -> (Ui, Ids, Vec<Line>) {
    let p = *pal;
    let f = fonts();
    let data = lines(n);
    let thumb = thumb();
    let mut ui = Ui::new(theme_for(&p));
    let root = ui.root;

    // Title bar.
    let bar = ui.row(root, Style::new().w(Len::Fill(1.0)).h(Len::Px(40.0)).pad(14.0, 0.0, 0.0, 0.0).cross(Align::Center).gap(12.0));
    ui.text(bar, Label::new("Hyperpane · Sample workspace", f.sans, 13.0, p.body), Style::new());
    ui.column(bar, Style::new().w(Len::Fill(1.0)));
    ui.button(bar, button("Search or run a command   Ctrl K", f.sans, 13.0, p.body, p.chip_hover), Style::new().h(Len::Px(30.0)).pad(10.0, 0.0, 10.0, 0.0).radius(8.0).fill(p.chip));
    let gap = ui.column(bar, Style::new().w(Len::Px(8.0)));
    let _ = gap;
    let caption = |icon| Button { label: Label::new("", f.sans, 12.0, p.ink), icon: Some(icon), hover_fill: p.chip_hover, press_fill: p.caption_press, hover_ink: None, focusable: false };
    let min = ui.button(bar, caption(Icon::Minimize), Style::new().size(46.0, 40.0));
    let max = ui.button(bar, caption(Icon::Maximize), Style::new().size(46.0, 40.0));
    let close = ui.button(bar, Button { hover_fill: Color::hex(0xC42B1C), press_fill: Color::hex(0xC94F43), hover_ink: Some(Color::WHITE), ..caption(Icon::Close) }, Style::new().size(46.0, 40.0));
    ui.column(root, Style::new().w(Len::Fill(1.0)).h(Len::Px(1.0)).fill(p.line));

    let body = ui.row(root, Style::new().w(Len::Fill(1.0)).h(Len::Fill(1.0)));

    // Side menu.
    let side = ui.column(body, Style::new().w(Len::Px(188.0)).h(Len::Fill(1.0)).pad(10.0, 14.0, 10.0, 14.0).gap(2.0).fill(p.side));
    let mut menu = Vec::new();
    for (i, m) in ["Home", "Projects", "Quotes", "Orders", "Customers", "Payments", "Expenses"].iter().enumerate() {
        let b = ui.button(side, Button { label: Label::new(m, f.sans_med, 13.5, p.body), ..button(m, f.sans_med, 13.5, p.body, p.chip_hover) }, Style::new().w(Len::Fill(1.0)).h(Len::Px(32.0)).pad(10.0, 0.0, 10.0, 0.0).radius(7.0));
        if i == 3 {
            ui.set_fill(b, Some(p.chip));
        }
        menu.push(b);
    }
    ui.column(body, Style::new().w(Len::Px(1.0)).h(Len::Fill(1.0)).fill(p.line));

    // Main column.
    let main = ui.column(body, Style::new().w(Len::Fill(1.0)).h(Len::Fill(1.0)));
    let head = ui.column(main, Style::new().w(Len::Fill(1.0)).pad(28.0, 20.0, 28.0, 14.0).gap(12.0));
    let title = ui.row(head, Style::new().w(Len::Fill(1.0)).cross(Align::Center).gap(10.0));
    ui.text(title, Label::new("Order 2026-0142", f.serif, 26.0, p.ink), Style::new());
    ui.text(title, Label::new("Draft", f.sans_med, 12.0, p.accent), Style::new().pad(8.0, 3.0, 8.0, 3.0).radius(10.0).fill(p.soft));
    let form = ui.row(head, Style::new().w(Len::Fill(1.0)).gap(14.0).cross(Align::End));
    let labelled = |ui: &mut Ui, label: &str, text: &str, w: Len, numeric: bool| {
        let col = ui.column(form, Style::new().w(w).gap(5.0));
        ui.text(col, Label::new(label, f.sans_med, 12.0, p.muted), Style::new());
        let mut fld = Field::new(text, if numeric { f.tab } else { f.sans }, 14.0, p.ink);
        if numeric {
            fld.align = Align::End;
        }
        ui.field(col, fld, Style::new().w(Len::Fill(1.0)).h(Len::Px(34.0)).pad(10.0, 0.0, 10.0, 0.0).radius(7.0).border(1.0, p.line))
    };
    let customer = labelled(&mut ui, "Customer", "Northwind Renovations Ltd.", Len::Fill(2.0), false);
    let reference = labelled(&mut ui, "Reference", "Kitchen, 2nd floor", Len::Fill(1.5), false);
    let tax_col = ui.column(form, Style::new().w(Len::Px(120.0)).gap(5.0));
    ui.text(tax_col, Label::new("Tax", f.sans_med, 12.0, p.muted), Style::new());
    let names: Vec<&str> = TAX_RATES.iter().map(|t| t.0).collect();
    let tax = ui.choice(tax_col, Choice::new(&names, 0, f.sans, 14.0, p.ink), Style::new().w(Len::Fill(1.0)).h(Len::Px(34.0)).pad(10.0, 0.0, 10.0, 0.0).radius(7.0).border(1.0, p.line));
    let qty = labelled(&mut ui, "Quantity, line 1", &fmt_qty(data.first().map_or(1.0, |l| l.qty)), Len::Px(130.0), true);

    // Header of the list.
    let lh = ui.row(main, Style::new().w(Len::Fill(1.0)).h(Len::Px(30.0)).pad(28.0, 0.0, 28.0, 0.0).cross(Align::Center).gap(12.0));
    ui.text(lh, Label::new("Description", f.sans_med, 12.0, p.muted), Style::new().w(Len::Fill(1.0)));
    for (t, w) in [("Qty", 60.0), ("Price", 90.0), ("Amount", 100.0)] {
        ui.text(lh, Label::new(t, f.sans_med, 12.0, p.muted).align(Align::End), Style::new().w(Len::Px(w)));
    }
    ui.column(main, Style::new().w(Len::Fill(1.0)).h(Len::Px(1.0)).fill(p.line));

    let content = ui.row(main, Style::new().w(Len::Fill(1.0)).h(Len::Fill(1.0)));
    let list = ui.list(content, Style::new().w(Len::Fill(1.0)).h(Len::Fill(1.0)).pad(28.0, 4.0, 28.0, 4.0));
    let mut first_amount = 0;
    for (i, l) in data.iter().enumerate() {
        let row = ui.row(list, Style::new().w(Len::Fill(1.0)).h(Len::Px(31.0)).cross(Align::Center).gap(12.0));
        ui.text(row, Label::new(&l.name, f.sans, 13.5, p.ink), Style::new().w(Len::Fill(1.0)));
        ui.text(row, Label::new(&fmt_qty(l.qty), f.tab, 13.5, p.body).align(Align::End), Style::new().w(Len::Px(60.0)));
        ui.text(row, Label::new(&money(l.price), f.tab, 13.5, p.body).align(Align::End), Style::new().w(Len::Px(90.0)));
        let a = ui.text(row, Label::new(&money(amount(l)), f.tab_med, 13.5, p.ink).align(Align::End), Style::new().w(Len::Px(100.0)));
        if i == 0 {
            first_amount = a;
        }
    }

    // Right panel: the chart and the photo.
    let side2 = ui.column(content, Style::new().w(Len::Px(340.0)).h(Len::Fill(1.0)).pad(0.0, 14.0, 24.0, 14.0).gap(12.0));
    ui.text(side2, Label::new("Invoiced per quarter", f.sans_semi, 13.0, p.ink), Style::new());
    let th = theme_for(&p);
    let cd = Rc::new(chart_data());
    let chart = ui.custom(side2, Rc::new(move |c: &mut dyn Canvas, r: Rect| chart::draw(c, r, &cd, &th)), Style::new().w(Len::Fill(1.0)).h(Len::Px(190.0)));
    ui.text(side2, Label::new("Site photo", f.sans_semi, 13.0, p.ink), Style::new());
    let img = thumb.clone();
    ui.custom(
        side2,
        Rc::new(move |c: &mut dyn Canvas, r: Rect| {
            let s = (r.w / img.width as f32).min(r.h / img.height as f32);
            let (w, h) = (img.width as f32 * s, img.height as f32 * s);
            c.draw_image(&img, Rect::new(r.x, r.y, w, h));
        }),
        Style::new().w(Len::Fill(1.0)).h(Len::Px(140.0)),
    );

    // Totals bar.
    let tb = ui.row(main, Style::new().w(Len::Fill(1.0)).h(Len::Px(64.0)).pad(28.0, 0.0, 28.0, 0.0).cross(Align::Center).gap(14.0).fill(p.bar));
    let cancel = ui.button(tb, button("Cancel", f.sans_med, 13.5, p.bar_ink, p.bar_hover), Style::new().h(Len::Px(34.0)).pad(14.0, 0.0, 14.0, 0.0).radius(8.0));
    let save = ui.button(tb, button("Save order", f.sans_semi, 13.5, p.on_accent, p.accent_hover), Style::new().h(Len::Px(34.0)).pad(16.0, 0.0, 16.0, 0.0).radius(8.0).fill(p.accent));
    ui.column(tb, Style::new().w(Len::Fill(1.0)));
    let subtotal = ui.text(tb, Label::new("", f.tab, 13.0, p.bar_muted), Style::new());
    let total = ui.text(tb, Label::new("", f.tab_bold, 22.0, p.bar_ink), Style::new());

    // The confirm dialog.
    let mut dialog_style = Style::new().w(Len::Px(380.0)).pad(22.0, 20.0, 22.0, 18.0).gap(10.0).radius(12.0).fill(p.dialog);
    if let Some(b) = p.dialog_border {
        dialog_style = dialog_style.border(1.0, b);
    }
    let dialog = ui.overlay(Overlay::dialog(), dialog_style);
    ui.text(dialog, Label::new("Discard this order?", f.sans_semi, 17.0, p.ink), Style::new());
    ui.text(dialog, Label::new("The changes since it was saved will be lost.", f.sans, 13.5, p.body), Style::new());
    let actions = ui.row(dialog, Style::new().w(Len::Fill(1.0)).pad(0.0, 10.0, 0.0, 0.0).gap(10.0).main(Align::End));
    let dialog_keep = ui.button(actions, button("Keep editing", f.sans_med, 13.5, p.ink, p.chip_hover), Style::new().h(Len::Px(34.0)).pad(14.0, 0.0, 14.0, 0.0).radius(8.0).fill(p.chip));
    let dialog_discard = ui.button(actions, button("Discard", f.sans_semi, 13.5, p.on_accent, p.danger_hover), Style::new().h(Len::Px(34.0)).pad(16.0, 0.0, 16.0, 0.0).radius(8.0).fill(p.danger));

    // Shortcuts: Ctrl+S clicks Save; Ctrl+K is the app's search action; Ctrl+Enter
    // discards in the dialog (only while it is open); Esc there is the overlay's own.
    ui.add_shortcut("Ctrl+S", ShortcutTarget::Click(save));
    ui.add_shortcut("Ctrl+K", ShortcutTarget::Action(ACTION_SEARCH));
    ui.add_shortcut("Ctrl+Enter", ShortcutTarget::Click(dialog_discard));

    let ids = Ids { bar: TitleBar { height: 40.0, min, max, close }, menu, customer, reference, qty, tax, list, first_amount, subtotal, total, save, cancel, chart, dialog, dialog_keep, dialog_discard };
    refresh(&mut ui, &ids, &data);
    (ui, ids, data)
}

pub fn fmt_qty(q: f64) -> String {
    let s = format!("{q:.3}");
    s.trim_end_matches('0').trim_end_matches('.').to_string()
}

/// Recomputes the first line's amount and the totals.
pub fn refresh(ui: &mut Ui, ids: &Ids, data: &[Line]) {
    let sum: i64 = data.iter().map(amount).sum();
    let (name, rate) = TAX_RATES[ui.choice_selected(ids.tax).min(TAX_RATES.len() - 1)];
    let tax = (sum as f64 * rate).round() as i64;
    ui.set_text(ids.subtotal, &format!("Subtotal {}  ·  Tax {name} {}  ·  {} lines", money(sum), money(tax), data.len()));
    ui.set_text(ids.total, &format!("{}", money(sum + tax)));
    if let Some(l) = data.first() {
        ui.set_text(ids.first_amount, &money(amount(l)));
    }
}

/// Applies the quantity field: returns false (and marks the field invalid) if it is not a
/// number.
pub fn apply_qty(ui: &mut Ui, ids: &Ids, data: &mut [Line]) -> bool {
    match ui.field_text(ids.qty).trim().replace(',', ".").parse::<f64>() {
        Ok(v) if v.is_finite() && v >= 0.0 => {
            ui.set_invalid(ids.qty, false);
            if let Some(l) = data.first_mut() {
                l.qty = v;
            }
            refresh(ui, ids, data);
            true
        }
        _ => {
            ui.set_invalid(ids.qty, true);
            false
        }
    }
}

/// What the sample app does with the screen's events.
pub fn handle(ui: &mut Ui, ids: &Ids, data: &mut [Line], ev: hyperpane::widgets::UiEvent) {
    use hyperpane::widgets::UiEvent::*;
    match ev {
        Changed(id) if id == ids.qty => {
            apply_qty(ui, ids, data);
        }
        Changed(id) if id == ids.tax => refresh(ui, ids, data),
        Clicked(id) if id == ids.cancel => ui.open(ids.dialog),
        Clicked(id) if id == ids.dialog_keep || id == ids.dialog_discard => ui.close(ids.dialog),
        _ => {}
    }
}
