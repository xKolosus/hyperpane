//! PNG decoding (the `png` crate, MIT/Apache) and box-filtered thumbnails.

use crate::canvas::Image;

pub fn decode_png(bytes: &[u8]) -> Result<Image, String> {
    let mut dec = png::Decoder::new(std::io::Cursor::new(bytes));
    dec.set_transformations(png::Transformations::EXPAND | png::Transformations::STRIP_16);
    let mut reader = dec.read_info().map_err(|e| e.to_string())?;
    let mut buf = vec![0; reader.output_buffer_size().ok_or("image too large")?];
    let info = reader.next_frame(&mut buf).map_err(|e| e.to_string())?;
    let px = (info.width * info.height) as usize;
    let rgba = match info.color_type {
        png::ColorType::Rgba => buf[..px * 4].to_vec(),
        png::ColorType::Rgb => buf[..px * 3].as_chunks::<3>().0.iter().flat_map(|p| [p[0], p[1], p[2], 255]).collect(),
        png::ColorType::GrayscaleAlpha => buf[..px * 2].as_chunks::<2>().0.iter().flat_map(|p| [p[0], p[0], p[0], p[1]]).collect(),
        png::ColorType::Grayscale => buf[..px].iter().flat_map(|&g| [g, g, g, 255]).collect(),
        png::ColorType::Indexed => return Err("palette not expanded".into()),
    };
    let mut img = Image::new(info.width, info.height, rgba);
    img.png = Some(bytes.to_vec());
    Ok(img)
}

/// Scales down to fit `max_w` × `max_h`, averaging every source pixel (no aliasing).
pub fn thumbnail(src: &Image, max_w: u32, max_h: u32) -> Image {
    let s = (max_w as f32 / src.width as f32).min(max_h as f32 / src.height as f32).min(1.0);
    let (w, h) = (((src.width as f32 * s).round() as u32).max(1), ((src.height as f32 * s).round() as u32).max(1));
    let mut acc = vec![[0u32; 5]; (w * h) as usize];
    let rgba = src.straight_rgba();
    for y in 0..src.height {
        let ty = (y * h / src.height) as usize;
        for x in 0..src.width {
            let tx = (x * w / src.width) as usize;
            let p = &rgba[((y * src.width + x) * 4) as usize..][..4];
            let a = &mut acc[ty * w as usize + tx];
            for k in 0..4 {
                a[k] += p[k] as u32;
            }
            a[4] += 1;
        }
    }
    let rgba = acc.iter().flat_map(|a| {
        let n = a[4].max(1);
        [(a[0] / n) as u8, (a[1] / n) as u8, (a[2] / n) as u8, (a[3] / n) as u8]
    });
    Image::new(w, h, rgba.collect())
}
