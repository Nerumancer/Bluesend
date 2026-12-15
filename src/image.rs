//! Image compression and terminal drawing.
//!
//! Images are resized to a small thumbnail and re-encoded as low quality JPEG.
//! The result is a few kilobytes, so it moves over BLE in a second or two.
//! The terminal shows it with half-block characters (two pixels per cell) in
//! 24-bit colour, so it works in any modern terminal.

use std::fs;
use std::path::Path;

use image::codecs::jpeg::JpegEncoder;
use image::imageops::FilterType;
use image::{DynamicImage, ImageFormat, ImageReader};
use ratatui::style::{Color, Style};
use ratatui::text::{Line, Span};

/// First try: longest edge in pixels and JPEG quality.
const ATTEMPTS: [(u32, u8); 5] = [(112, 45), (96, 40), (80, 35), (64, 32), (48, 30)];
/// Soft size cap. If an attempt is larger, the next (smaller) attempt is tried.
pub const MAX_OUTPUT_BYTES: usize = 10 * 1024;
/// Do not decode very large source files.
pub const MAX_INPUT_BYTES: u64 = 32 * 1024 * 1024;
/// Largest inline image in the chat, in terminal cells.
pub const MAX_ART_COLS: u16 = 56;
pub const MAX_ART_ROWS: u16 = 20;

#[derive(Debug, Clone)]
pub struct PreparedImage {
    pub jpeg: Vec<u8>,
    pub width: u32,
    pub height: u32,
    pub source_bytes: u64,
    pub source_width: u32,
    pub source_height: u32,
}

impl PreparedImage {
    pub fn kb(&self) -> f64 {
        self.jpeg.len() as f64 / 1024.0
    }
}

/// Read a PNG or JPEG file, shrink it, and encode it for the radio link.
pub fn prepare(path: &Path) -> Result<PreparedImage, String> {
    let meta = fs::metadata(path).map_err(|e| format!("cannot open {}: {e}", path.display()))?;
    if !meta.is_file() {
        return Err(format!("{} is not a file", path.display()));
    }
    if meta.len() > MAX_INPUT_BYTES {
        return Err(format!(
            "file is too big ({} MB); the limit is {} MB",
            meta.len() / (1024 * 1024),
            MAX_INPUT_BYTES / (1024 * 1024)
        ));
    }
    let reader = ImageReader::open(path)
        .map_err(|e| format!("cannot open {}: {e}", path.display()))?
        .with_guessed_format()
        .map_err(|e| format!("cannot read image: {e}"))?;
    let img = reader
        .decode()
        .map_err(|e| format!("cannot decode image (PNG or JPEG only): {e}"))?;
    let (width, height) = (img.width(), img.height());
    if width == 0 || height == 0 {
        return Err("image has no pixels".into());
    }
    compress(&img, meta.len(), width, height)
}

fn compress(img: &DynamicImage, source_bytes: u64, source_width: u32, source_height: u32) -> Result<PreparedImage, String> {
    let mut last_error = String::from("could not encode image");
    let mut best: Option<PreparedImage> = None;
    for (edge, quality) in ATTEMPTS {
        let (width, height) = fit_within(source_width, source_height, edge);
        let resized = if (width, height) == (source_width, source_height) {
            img.clone()
        } else {
            img.resize_exact(width, height, FilterType::Triangle)
        };
        let rgb = resized.to_rgb8();
        let mut jpeg = Vec::new();
        let mut encoder = JpegEncoder::new_with_quality(&mut jpeg, quality);
        if let Err(e) = encoder.encode_image(&rgb) {
            last_error = format!("cannot encode image: {e}");
            continue;
        }
        let candidate = PreparedImage {
            jpeg,
            width,
            height,
            source_bytes,
            source_width,
            source_height,
        };
        let fits = candidate.jpeg.len() <= MAX_OUTPUT_BYTES;
        best = Some(candidate);
        if fits {
            break;
        }
    }
    best.ok_or(last_error)
}

/// Keep the aspect ratio and fit inside a square `max_edge` box.
fn fit_within(width: u32, height: u32, max_edge: u32) -> (u32, u32) {
    let longest = width.max(height);
    if longest <= max_edge {
        return (width, height);
    }
    let scale = max_edge as f64 / longest as f64;
    (
        ((width as f64 * scale).round() as u32).max(1),
        ((height as f64 * scale).round() as u32).max(1),
    )
}

/// Decode a JPEG that came over the link (or was prepared locally).
pub fn decode(jpeg: &[u8]) -> Result<DynamicImage, String> {
    image::load_from_memory_with_format(jpeg, ImageFormat::Jpeg)
        .map_err(|e| format!("cannot decode jpeg: {e}"))
}

/// Draw an image as coloured half-blocks. One cell shows two pixels: the top
/// one as the text colour, the bottom one as the background colour.
pub fn render_art(img: &DynamicImage, max_cols: u16, max_rows: u16) -> Vec<Line<'static>> {
    let (width, height) = (img.width().max(1), img.height().max(1));
    let max_cols = u32::from(max_cols.max(8));
    let max_rows = u32::from(max_rows.max(4));

    let scale = (f64::from(max_cols) / f64::from(width))
        .min((f64::from(max_rows) * 2.0) / f64::from(height))
        .min(1.0);
    let new_width = ((f64::from(width) * scale).round() as u32).max(1);
    let max_px_height = max_rows * 2;
    let mut new_height = ((f64::from(height) * scale).round() as u32).max(2);
    if new_height > max_px_height {
        new_height = max_px_height;
    }
    if new_height % 2 == 1 {
        if new_height < max_px_height {
            new_height += 1;
        } else {
            new_height -= 1;
        }
    }
    let new_height = new_height.max(2);

    let resized = img
        .resize_exact(new_width, new_height, FilterType::Triangle)
        .to_rgb8();
    let rows = new_height / 2;
    let mut lines = Vec::with_capacity(rows as usize);
    for row in 0..rows {
        let mut spans: Vec<Span<'static>> = Vec::with_capacity(new_width as usize);
        let top = row * 2;
        let bottom = top + 1;
        for x in 0..new_width {
            let upper = resized.get_pixel(x, top).0;
            let lower = resized.get_pixel(x, bottom).0;
            spans.push(Span::styled(
                "▀",
                Style::default()
                    .fg(Color::Rgb(upper[0], upper[1], upper[2]))
                    .bg(Color::Rgb(lower[0], lower[1], lower[2])),
            ));
        }
        lines.push(Line::from(spans));
    }
    lines
}

#[cfg(test)]
mod tests {
    use super::*;
    use image::{Rgb, RgbImage};
    use std::path::PathBuf;

    fn make_test_png(width: u32, height: u32) -> PathBuf {
        let mut img = RgbImage::new(width, height);
        for (x, y, pixel) in img.enumerate_pixels_mut() {
            let r = (x * 255 / width.max(1)) as u8;
            let g = (y * 255 / height.max(1)) as u8;
            let b = ((x + y) % 256) as u8;
            *pixel = Rgb([r, g, b]);
        }
        let path = std::env::temp_dir().join(format!(
            "nullwave-test-{}-{}.png",
            std::process::id(),
            width
        ));
        img.save(&path).unwrap();
        path
    }

    #[test]
    fn compresses_big_image_to_a_small_jpeg() {
        let path = make_test_png(900, 600);
        let prepared = prepare(&path).unwrap();
        let _ = fs::remove_file(&path);

        assert!(prepared.jpeg.len() <= MAX_OUTPUT_BYTES, "jpeg is {} bytes", prepared.jpeg.len());
        assert!(prepared.jpeg.len() > 100);
        assert_eq!(&prepared.jpeg[..2], &[0xff, 0xd8]);
        assert!(prepared.width <= 112 && prepared.height <= 112);
        assert!(prepared.width >= prepared.height, "aspect ratio is kept");
        assert_eq!((prepared.source_width, prepared.source_height), (900, 600));

        let decoded = decode(&prepared.jpeg).unwrap();
        assert_eq!((decoded.width(), decoded.height()), (prepared.width, prepared.height));
    }

    #[test]
    fn small_image_keeps_its_size() {
        let path = make_test_png(24, 16);
        let prepared = prepare(&path).unwrap();
        let _ = fs::remove_file(&path);
        assert_eq!((prepared.width, prepared.height), (24, 16));
    }

    #[test]
    fn render_fits_the_budget_and_uses_half_blocks() {
        let path = make_test_png(400, 300);
        let prepared = prepare(&path).unwrap();
        let _ = fs::remove_file(&path);
        let img = decode(&prepared.jpeg).unwrap();
        let lines = render_art(&img, MAX_ART_COLS, MAX_ART_ROWS);
        assert!(lines.len() <= MAX_ART_ROWS as usize);
        assert!(!lines.is_empty());
        for line in &lines {
            assert!(line.spans.len() <= MAX_ART_COLS as usize);
            assert!(line.spans.iter().all(|s| s.content == "▀"));
            assert!(line.spans.iter().all(|s| s.style.bg.is_some() && s.style.fg.is_some()));
        }
    }

    /// Optional: run the user's own test images when that folder exists.
    /// Looks at /home/defucker/Pictures/Memes and does nothing on other machines.
    #[test]
    fn compresses_real_images_from_the_memes_folder_when_present() {
        let folder = Path::new("/home/defucker/Pictures/Memes");
        let Ok(entries) = fs::read_dir(folder) else {
            return;
        };
        let mut checked = 0;
        for entry in entries.flatten() {
            let path = entry.path();
            let ext = path
                .extension()
                .and_then(|value| value.to_str())
                .map(|value| value.to_ascii_lowercase());
            if !matches!(ext.as_deref(), Some("png" | "jpg" | "jpeg")) {
                continue;
            }
            let prepared = prepare(&path).unwrap_or_else(|e| panic!("{}: {e}", path.display()));
            assert!(
                prepared.jpeg.len() <= MAX_OUTPUT_BYTES,
                "{}: {} bytes",
                path.display(),
                prepared.jpeg.len()
            );
            let img = decode(&prepared.jpeg).unwrap();
            assert!(!render_art(&img, MAX_ART_COLS, MAX_ART_ROWS).is_empty());
            checked += 1;
            if checked >= 8 {
                break;
            }
        }
        assert!(checked > 0, "no PNG or JPEG files in {}", folder.display());
    }

    #[test]
    fn rejects_missing_files_and_garbage() {
        assert!(prepare(Path::new("/definitely/not/here.png")).is_err());
        let path = std::env::temp_dir().join(format!("nullwave-garbage-{}.png", std::process::id()));
        fs::write(&path, b"not an image").unwrap();
        assert!(prepare(&path).is_err());
        let _ = fs::remove_file(&path);
    }
}
