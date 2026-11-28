//! Repo automation. `cargo xtask icons` regenerates the app icons from the brand mark.
//!
//! The generated files are committed; rerun this only when `assets/brand/daymark-mark.webp`
//! changes.

use std::fs::File;
use std::path::{Path, PathBuf};
use std::process::ExitCode;

use image::imageops::{self, FilterType};
use image::{RgbImage, Rgba, RgbaImage};

/// Background navy of the brand mark, `#010614`.
const BG: [f32; 3] = [1.0, 6.0, 20.0];
/// Colour distance from the background at or below which a pixel is fully transparent.
const ALPHA_LO: f32 = 48.0;
/// Colour distance at or above which a pixel is fully opaque.
const ALPHA_HI: f32 = 150.0;
/// Alpha below which a pixel does not count towards the content box.
const CONTENT_ALPHA: u8 = 16;
/// Padding around the content box, per side, as a fraction of its longer edge.
const PADDING: f32 = 0.06;
/// Sizes in the Windows `.ico`: small-icon sizes for 100–250 % scaling, plus the larger ones
/// Explorer uses.
const ICO_SIZES: &[u32] = &[16, 20, 24, 32, 40, 48, 64, 256];

fn main() -> ExitCode {
    match std::env::args().nth(1).as_deref() {
        Some("icons") => match icons(&repo_root()) {
            Ok(()) => ExitCode::SUCCESS,
            Err(e) => {
                eprintln!("xtask icons: {e}");
                ExitCode::FAILURE
            }
        },
        _ => {
            eprintln!("usage: cargo xtask icons");
            ExitCode::FAILURE
        }
    }
}

fn repo_root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .expect("xtask lives in the repo root")
        .to_path_buf()
}

fn source_path(root: &Path) -> PathBuf {
    root.join("assets/brand/daymark-mark.webp")
}

/// Reads the brand mark and writes the transparent PNG, the `.ico` and the tray PNGs.
fn icons(root: &Path) -> Result<(), String> {
    let src = source_path(root);
    let rgb = image::open(&src)
        .map_err(|e| format!("reading {}: {e}", src.display()))?
        .to_rgb8();
    let mark = crop_square(&remove_background(&rgb));

    let transparent = root.join("assets/brand/daymark-mark-transparent.png");
    save_png(&mark, &transparent)?;

    let icons = root.join("crates/app/assets/icons");
    std::fs::create_dir_all(&icons).map_err(|e| format!("creating {}: {e}", icons.display()))?;
    for size in [16, 32] {
        save_png(
            &resize(&mark, size),
            &icons.join(format!("tray-{size}.png")),
        )?;
    }

    let mut dir = ico::IconDir::new(ico::ResourceType::Icon);
    for &size in ICO_SIZES {
        let img = resize(&mark, size);
        let icon = ico::IconImage::from_rgba_data(size, size, img.into_raw());
        let entry =
            ico::IconDirEntry::encode(&icon).map_err(|e| format!("encoding {size}px: {e}"))?;
        dir.add_entry(entry);
    }
    let ico_path = icons.join("daymark.ico");
    let file =
        File::create(&ico_path).map_err(|e| format!("creating {}: {e}", ico_path.display()))?;
    dir.write(file)
        .map_err(|e| format!("writing {}: {e}", ico_path.display()))?;

    println!("wrote {}", transparent.display());
    println!("wrote {}", icons.display());
    Ok(())
}

fn save_png(img: &RgbaImage, path: &Path) -> Result<(), String> {
    img.save(path)
        .map_err(|e| format!("writing {}: {e}", path.display()))
}

/// Maps each pixel's colour distance from the navy background to alpha, so the glow fades out
/// instead of leaving a dark square, and un-blends the colour from the background.
fn remove_background(src: &RgbImage) -> RgbaImage {
    RgbaImage::from_fn(src.width(), src.height(), |x, y| {
        let c = src.get_pixel(x, y).0.map(f32::from);
        let dist = (0..3).map(|i| (c[i] - BG[i]).powi(2)).sum::<f32>().sqrt();
        let t = ((dist - ALPHA_LO) / (ALPHA_HI - ALPHA_LO)).clamp(0.0, 1.0);
        let a = t * t * (3.0 - 2.0 * t);
        if a <= 0.0 {
            return Rgba([0, 0, 0, 0]);
        }
        // c = a * fg + (1 - a) * bg  =>  fg = bg + (c - bg) / a
        let fg = |i: usize| (BG[i] + (c[i] - BG[i]) / a).round().clamp(0.0, 255.0) as u8;
        Rgba([fg(0), fg(1), fg(2), (a * 255.0).round() as u8])
    })
}

/// Crops to the content box plus padding, centred on a transparent square canvas.
fn crop_square(img: &RgbaImage) -> RgbaImage {
    let (mut x0, mut y0, mut x1, mut y1) = (u32::MAX, u32::MAX, 0, 0);
    for (x, y, p) in img.enumerate_pixels() {
        if p.0[3] >= CONTENT_ALPHA {
            x0 = x0.min(x);
            y0 = y0.min(y);
            x1 = x1.max(x);
            y1 = y1.max(y);
        }
    }
    assert!(x0 <= x1, "the mark has no visible content");
    let (w, h) = (x1 - x0 + 1, y1 - y0 + 1);
    let side = (w.max(h) as f32 * (1.0 + 2.0 * PADDING)).round() as u32;
    let mut out = RgbaImage::new(side, side);
    let content = imageops::crop_imm(img, x0, y0, w, h).to_image();
    imageops::replace(
        &mut out,
        &content,
        i64::from((side - w) / 2),
        i64::from((side - h) / 2),
    );
    out
}

/// Resizes with premultiplied alpha, so transparent pixels do not bleed dark into the edges.
fn resize(img: &RgbaImage, size: u32) -> RgbaImage {
    let mut pre = img.clone();
    for p in pre.pixels_mut() {
        let a = u16::from(p.0[3]);
        for i in 0..3 {
            p.0[i] = ((u16::from(p.0[i]) * a + 127) / 255) as u8;
        }
    }
    let mut out = imageops::resize(&pre, size, size, FilterType::Lanczos3);
    for p in out.pixels_mut() {
        let a = u16::from(p.0[3]);
        for i in 0..3 {
            // Fully transparent pixels (a == 0) get black.
            p.0[i] = (u16::from(p.0[i]) * 255 + a / 2)
                .checked_div(a)
                .unwrap_or(0)
                .min(255) as u8;
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A point in the upper middle of the sun disc, clear of the check mark and the rays.
    const SUN: (u32, u32) = (627, 520);

    #[test]
    fn background_becomes_transparent() {
        let src = image::open(source_path(&repo_root())).unwrap().to_rgb8();
        let out = remove_background(&src);
        assert_eq!(out.get_pixel(0, 0).0[3], 0, "corner");
        let (w, h) = out.dimensions();
        assert_eq!(out.get_pixel(w - 1, h - 1).0[3], 0, "opposite corner");
        assert_eq!(out.get_pixel(SUN.0, SUN.1).0[3], 255, "sun");
    }

    #[test]
    fn crop_is_square_with_transparent_corners() {
        let mut img = RgbaImage::new(100, 60);
        for x in 20..80 {
            for y in 10..40 {
                img.put_pixel(x, y, Rgba([255, 0, 0, 255]));
            }
        }
        let out = crop_square(&img);
        assert_eq!(out.width(), out.height());
        assert_eq!(out.width(), 67); // 60 * 1.12, rounded
        assert_eq!(out.get_pixel(0, 0).0[3], 0);
        assert_eq!(out.get_pixel(33, 33).0[3], 255);
    }
}
