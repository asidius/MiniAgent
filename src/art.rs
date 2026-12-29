//! The software renderer scales with nearest-neighbour, which turns line art blocky.
//! So resample each picture to the size it is drawn at, and it gets drawn 1:1.

use image::{imageops, RgbaImage};
use slint::{Image, Rgba8Pixel, SharedPixelBuffer};
use std::cell::RefCell;

thread_local! {
    static CACHE: RefCell<Vec<(Image, (u32, u32), Image)>> = const { RefCell::new(Vec::new()) };
}

/// `width` and `height` are the box in physical pixels; the picture is contained in it.
pub fn fit(src: Image, width: f32, height: f32) -> Image {
    let from = src.size();
    let scale = (width / from.width as f32).min(height / from.height as f32);
    if !scale.is_finite() || scale <= 0.0 {
        return src;
    }
    let to = |side: u32| ((side as f32 * scale).round() as u32).max(1);
    let size = (to(from.width), to(from.height));
    CACHE.with_borrow_mut(|cache| {
        if let Some(hit) = cache.iter().find(|c| c.0 == src && c.1 == size) {
            return hit.2.clone();
        }
        let Some(out) = resample(&src, size) else { return src.clone() };
        if cache.len() >= 12 {
            cache.remove(0);
        }
        cache.push((src.clone(), size, out.clone()));
        out
    })
}

fn resample(src: &Image, (width, height): (u32, u32)) -> Option<Image> {
    // Premultiplied, so see-through pixels do not leave fringes on the edges.
    let px = src.to_rgba8_premultiplied()?;
    let img = RgbaImage::from_raw(px.width(), px.height(), px.as_bytes().to_vec())?;
    let mut out = imageops::resize(&img, width, height, imageops::FilterType::CatmullRom);
    // Catmull-Rom can overshoot; a colour must not exceed its alpha.
    for p in out.pixels_mut() {
        let a = p[3];
        p.0 = [p[0].min(a), p[1].min(a), p[2].min(a), a];
    }
    let buffer = SharedPixelBuffer::<Rgba8Pixel>::clone_from_slice(out.as_raw(), width, height);
    Some(Image::from_rgba8_premultiplied(buffer))
}
