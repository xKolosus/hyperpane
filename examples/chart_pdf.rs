//! Proves the canvas seam: the bar chart and the photo thumbnail the Factura screen draws
//! through tiny-skia are drawn by the same code into a PDF page through krilla, and into a
//! PNG through tiny-skia. Writes `out/chart.pdf` and `chart.png`.
//! Build with `--features pdf`.

use hyperpane::canvas::{Canvas, Color, Rect, Transform};
use hyperpane::chart::{self, BarChart};
use hyperpane::pdf::PdfCanvas;
use hyperpane::skia::SkiaCanvas;
use hyperpane::text::{register_font, shape, Font};
use hyperpane::theme::Theme;
use krilla::page::PageSettings;
use std::time::Instant;

const W: f32 = 560.0;
const H: f32 = 420.0;

struct Fonts {
    sans: Font,
    sans600: Font,
    serif: Font,
    theme: Theme,
}

fn fonts() -> Fonts {
    let reg = |b: &'static [u8]| register_font(b).expect("font");
    let sans = reg(include_bytes!("../assets/fonts/figtree/Figtree-Regular.ttf"));
    let tab = reg(include_bytes!("../assets/fonts/figtree-tab/FigtreeTab-Regular.ttf"));
    let tab500 = reg(include_bytes!("../assets/fonts/figtree-tab/FigtreeTab-Medium.ttf"));
    let theme = Theme {
        accent: Color::hex(0xFF6A2B),
        ink: Color::hex(0x16181D),
        muted: Color::hex(0x5A606B),
        grid: Color::hex(0xE2E4E8),
        axis: Color::hex(0xC9CCD2),
        font_numeric: tab,
        font_numeric_strong: tab500,
        ..Theme::neutral(sans)
    };
    Fonts {
        sans,
        sans600: reg(include_bytes!("../assets/fonts/figtree/Figtree-SemiBold.ttf")),
        serif: reg(include_bytes!("../assets/fonts/source-serif-4/SourceSerif4Display-Semibold.ttf")),
        theme,
    }
}

/// The same four quarters as the Factura example (euros).
fn quarters() -> BarChart {
    let euros = [18_420.0, 24_310.5, 21_870.0, 15_330.05];
    BarChart {
        labels: ["T1 2026", "T2 2026", "T3 2026", "T4 2026"].map(String::from).to_vec(),
        values: euros.to_vec(),
        value_labels: euros.iter().map(|e: &f64| {
            let n = e.round() as i64;
            format!("{}.{:03} €", n / 1000, n % 1000)
        }).collect(),
        axis_label: |v| format!("{} k", v / 1000.0).replace('.', ","),
    }
}

/// The page content, written once against `Canvas`.
fn draw(c: &mut dyn Canvas, photo: &hyperpane::canvas::Image, f: &Fonts) {
    c.fill_rect(Rect::new(0.0, 0.0, W, H), Color::WHITE);
    let title = shape(f.serif, 24.0, "Facturado por trimestre");
    c.draw_text(&title, 24.0, 44.0, Color::hex(0x16181D));
    let note = shape(f.sans, 12.0, "Mismo código de dibujo que la pantalla: hyperpane::chart::draw sobre Canvas.");
    c.draw_text(&note, 24.0, 64.0, Color::hex(0x5A606B));
    chart::draw(c, Rect::new(24.0, 80.0, 330.0, 230.0), &quarters(), &f.theme);
    let s = 170.0 / photo.width as f32;
    c.draw_image(photo, Rect::new(370.0, 100.0, 170.0, photo.height as f32 * s));
    // A rotated label shows transforms going through both backends.
    c.save();
    c.concat(&Transform::translate(455.0, 330.0).then(&Transform::rotate(-0.2)));
    let r = shape(f.sans600, 14.0, "Foto de obra");
    c.fill_round_rect(Rect::new(-r.width / 2.0 - 10.0, -18.0, r.width + 20.0, 28.0), 8.0, Color::hex(0xFFE9DF));
    c.draw_text(&r, -r.width / 2.0, 1.0, Color::hex(0x7A2A08));
    c.restore();
}

fn main() -> Result<(), String> {
    let out = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("out");
    std::fs::create_dir_all(&out).map_err(|e| e.to_string())?;
    let f = fonts();
    let photo = hyperpane::image::decode_png(include_bytes!("../assets/obra.png"))?;

    // PDF through krilla: logical pixels to points (0.75), as invoiceapp-document does.
    let t = Instant::now();
    let mut doc = krilla::Document::new();
    let mut page = doc.start_page_with(PageSettings::from_wh(W * 0.75, H * 0.75).ok_or("page size")?);
    let mut surface = page.surface();
    {
        let mut c = PdfCanvas::new(&mut surface);
        c.concat(&Transform::scale(0.75, 0.75));
        draw(&mut c, &photo, &f);
        c.finish();
    }
    surface.finish();
    page.finish();
    let pdf = doc.finish().map_err(|e| format!("{e:?}"))?;
    let pdf_ms = t.elapsed().as_secs_f64() * 1000.0;
    std::fs::write(out.join("chart.pdf"), &pdf).map_err(|e| e.to_string())?;

    // The same function into pixels, at 2x.
    let t = Instant::now();
    let mut pm = tiny_skia::Pixmap::new((W * 2.0) as u32, (H * 2.0) as u32).ok_or("pixmap")?;
    {
        let mut c = SkiaCanvas::new(pm.as_mut(), Transform::scale(2.0, 2.0), false);
        draw(&mut c, &photo, &f);
    }
    let png_ms = t.elapsed().as_secs_f64() * 1000.0;
    let file = std::fs::File::create(out.join("chart.png")).map_err(|e| e.to_string())?;
    let mut enc = png::Encoder::new(std::io::BufWriter::new(file), pm.width(), pm.height());
    enc.set_color(png::ColorType::Rgba);
    enc.set_depth(png::BitDepth::Eight);
    enc.write_header().and_then(|mut w| w.write_image_data(pm.data())).map_err(|e| e.to_string())?;
    println!("chart.pdf {} bytes in {pdf_ms:.1} ms; chart.png (tiny-skia, 2x) drawn in {png_ms:.1} ms; {}", pdf.len(), out.display());
    // A row for out/summary.json (the site shows it): one page, vector, through krilla.
    let row = format!("{{\"bench\":\"chart-pdf 1\",\"commit\":\"{}\",\"pdf_ms\":{pdf_ms:.2},\"pdf_bytes\":{},\"png_2x_ms\":{png_ms:.2}}}", env!("HYPERPANE_COMMIT"), pdf.len());
    use std::io::Write as _;
    if let Ok(mut f) = std::fs::OpenOptions::new().create(true).append(true).open(out.join("pdf.jsonl")) {
        let _ = writeln!(f, "{row}");
    }
    Ok(())
}
