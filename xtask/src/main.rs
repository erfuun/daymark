//! Repo automation. `cargo xtask icons` regenerates the app icons from the brand marks.
//!
//! Two sources, both the user's and never modified:
//! - `assets/brand/daymark-mark.webp`, the full mark on navy: the 32 px and larger icons, the
//!   32 px tray icon and the transparent brand PNG.
//! - `assets/brand/daymark-mark-small.webp`, a simplified mark (sun disc and one wave) for the
//!   16 to 24 px icons and the 16 px tray icon. Its background is neutral white and grey noise,
//!   so it is keyed by colour chroma instead of by distance from navy.
//!
//! The generated files are committed; rerun this only when a source mark changes.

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
/// Chroma (max - min channel) at or below which a small-mark pixel is fully transparent. The
/// small mark's neutral background stays below about 27.
const CHROMA_LO: f32 = 40.0;
/// Chroma at or above which a small-mark pixel is fully opaque. The sun and wave fill sit
/// above about 145.
const CHROMA_HI: f32 = 140.0;
/// Typical chroma of the small mark's fill; partly transparent edge pixels are rescaled to it
/// once the grey they were blended with is removed.
const CHROMA_FILL: f32 = 220.0;
/// Largest icon size drawn from the small mark.
const SMALL_MAX: u32 = 24;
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

fn small_source_path(root: &Path) -> PathBuf {
    root.join("assets/brand/daymark-mark-small.webp")
}

fn open_rgb(path: &Path) -> Result<RgbImage, String> {
    Ok(image::open(path)
        .map_err(|e| format!("reading {}: {e}", path.display()))?
        .to_rgb8())
}

/// Reads both brand marks and writes the transparent PNGs, the `.ico` and the tray PNGs.
fn icons(root: &Path) -> Result<(), String> {
    let mark = crop_square(&remove_background(&open_rgb(&source_path(root))?));
    let small = crop_square(&key_by_chroma(&open_rgb(&small_source_path(root))?));
    // Small sizes use the simplified mark: the full mark's rays and check mark vanish there.
    let source_for = |size: u32| if size <= SMALL_MAX { &small } else { &mark };

    let transparent = root.join("assets/brand/daymark-mark-transparent.png");
    save_png(&mark, &transparent)?;
    let small_transparent = root.join("assets/brand/daymark-mark-small-transparent.png");
    save_png(&small, &small_transparent)?;

    let icons = root.join("crates/app/assets/icons");
    std::fs::create_dir_all(&icons).map_err(|e| format!("creating {}: {e}", icons.display()))?;
    for size in [16, 32] {
        save_png(
            &resize(source_for(size), size),
            &icons.join(format!("tray-{size}.png")),
        )?;
    }

    let mut dir = ico::IconDir::new(ico::ResourceType::Icon);
    for &size in ICO_SIZES {
        let img = resize(source_for(size), size);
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
    println!("wrote {}", small_transparent.display());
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

/// Keys the small mark: alpha comes from chroma (max - min channel), since its sun and wave are
/// strongly saturated and its background is neutral white and grey. Partly transparent edge
/// pixels have the grey removed (`c - min(c)`) and are rescaled to the fill's chroma, so the
/// edges carry no grey halo.
fn key_by_chroma(src: &RgbImage) -> RgbaImage {
    RgbaImage::from_fn(src.width(), src.height(), |x, y| {
        let c = src.get_pixel(x, y).0;
        let (max, min) = (c.iter().max().unwrap(), c.iter().min().unwrap());
        let chroma = f32::from(max - min);
        let t = ((chroma - CHROMA_LO) / (CHROMA_HI - CHROMA_LO)).clamp(0.0, 1.0);
        let a = t * t * (3.0 - 2.0 * t);
        if a <= 0.0 {
            return Rgba([0, 0, 0, 0]);
        }
        if a >= 1.0 {
            return Rgba([c[0], c[1], c[2], 255]);
        }
        // c = a * fg + (1 - a) * grey, with fg's lowest channel near 0 for these colours, so
        // fg is the chroma part of c, scaled back up to the fill's strength.
        let scale = CHROMA_FILL / chroma;
        let fg = |i: usize| (f32::from(c[i] - min) * scale).round().clamp(0.0, 255.0) as u8;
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
        for c in &mut p.0[..3] {
            *c = ((u16::from(*c) * a + 127) / 255) as u8;
        }
    }
    let mut out = imageops::resize(&pre, size, size, FilterType::Lanczos3);
    for p in out.pixels_mut() {
        let a = u16::from(p.0[3]);
        for c in &mut p.0[..3] {
            // Fully transparent pixels (a == 0) get black.
            *c = (u16::from(*c) * 255 + a / 2)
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
    fn small_mark_background_becomes_transparent() {
        // Probed on the source: the sun fill is about (252, 169, 10), the wave (19, 120, 243).
        const SMALL_SUN: (u32, u32) = (627, 520);
        const SMALL_WAVE: (u32, u32) = (560, 760);
        let src = image::open(small_source_path(&repo_root()))
            .unwrap()
            .to_rgb8();
        let out = key_by_chroma(&src);
        let (w, h) = out.dimensions();
        for (x, y) in [(0, 0), (w - 1, 0), (0, h - 1), (w - 1, h - 1)] {
            assert_eq!(out.get_pixel(x, y).0[3], 0, "corner ({x}, {y})");
        }
        assert_eq!(out.get_pixel(SMALL_SUN.0, SMALL_SUN.1).0[3], 255, "sun");
        assert_eq!(out.get_pixel(SMALL_WAVE.0, SMALL_WAVE.1).0[3], 255, "wave");
        // The fill keeps its colour.
        assert_eq!(
            out.get_pixel(SMALL_SUN.0, SMALL_SUN.1).0[..3],
            [252, 169, 10]
        );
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
