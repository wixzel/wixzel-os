//! Photo thumbnails for the desktop: JPEG, PNG and WebP files in ~/Desktop
//! show the picture instead of the image icon.
//!
//! One worker thread decodes, one picture at a time, so a folder of photos
//! never decodes in parallel and the UI thread never waits. The decoder is
//! held to limits (file size, dimensions, memory), since a file on the
//! desktop can come from anywhere. Results are kept in memory by path and
//! modified time: a changed file is decoded again, a failed one is not
//! retried until it changes. Each thumbnail is a centre square exactly as
//! big as the tile is drawn (TILE × the output scale, 70 px at 1.25), since
//! the software renderer scales images with a single nearest sample per
//! pixel, which roughens a bigger picture shrunk to fit (m4-pi-issues R2.10).

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::mpsc::{Receiver, Sender, channel};
use std::time::SystemTime;

use slint::{Image, Rgba8Pixel, SharedPixelBuffer};

/// The desktop tile's side in logical pixels (ui/shell/desktop.slint).
pub const TILE: f32 = 56.0;
/// The thumbnail's side before the scale is known: the tile at scale 2.
pub const SIZE: u32 = 112;

/// The thumbnail's side in device pixels for an output scale.
pub fn side_for(scale: f32) -> u32 {
    ((TILE * scale.clamp(1.0, 4.0)).round() as u32).max(1)
}
/// Bigger files aren't decoded (they keep the image icon).
const MAX_FILE: u64 = 64 << 20;
/// Largest width or height accepted, and most memory one decode may take.
const MAX_SIDE: u32 = 16_384;
const MAX_ALLOC: u64 = 256 << 20;

/// Square RGBA pixels: (side, side, bytes).
pub type Pixels = (u32, u32, Vec<u8>);

/// Decodes `path` into a centred square thumbnail, upright, or None when it
/// isn't a picture we read, is too big, or is broken.
pub fn decode(path: &Path, size: u32) -> Option<Pixels> {
    use image::{DynamicImage, ImageDecoder, ImageReader, Limits};
    if std::fs::metadata(path).ok()?.len() > MAX_FILE {
        return None;
    }
    let mut reader = ImageReader::open(path).ok()?.with_guessed_format().ok()?;
    let mut limits = Limits::default();
    limits.max_image_width = Some(MAX_SIDE);
    limits.max_image_height = Some(MAX_SIDE);
    limits.max_alloc = Some(MAX_ALLOC);
    reader.limits(limits);
    let mut decoder = reader.into_decoder().ok()?;
    let turn = decoder.orientation().ok();
    let mut img = DynamicImage::from_decoder(decoder).ok()?;
    if let Some(o) = turn {
        img.apply_orientation(o);
    }
    let (w, h) = (img.width(), img.height());
    let side = w.min(h);
    if side == 0 {
        return None;
    }
    let square = img.crop_imm((w - side) / 2, (h - side) / 2, side, side);
    let t = square.thumbnail(size, size).to_rgba8();
    Some((t.width(), t.height(), t.into_raw()))
}

/// A finished job: the file, its time, the side asked for, the pixels.
type Done = (PathBuf, Option<SystemTime>, u32, Option<Pixels>);

pub struct Thumbs {
    /// Decoded (or failed) pictures, by path, with the time they were read.
    cache: HashMap<PathBuf, (Option<SystemTime>, Option<Image>)>,
    /// Asked for and not back yet.
    asked: HashMap<PathBuf, Option<SystemTime>>,
    jobs: Sender<(PathBuf, Option<SystemTime>, u32)>,
    done: Receiver<Done>,
    /// The side thumbnails are made at now.
    side: u32,
}

impl Thumbs {
    pub fn new() -> Self {
        let (jobs, rx) = channel::<(PathBuf, Option<SystemTime>, u32)>();
        let (tx, done) = channel::<Done>();
        std::thread::Builder::new()
            .name("thumbs".into())
            .spawn(move || {
                for (path, when, size) in rx {
                    let px = decode(&path, size);
                    if tx.send((path, when, size, px)).is_err() {
                        break;
                    }
                }
            })
            .ok();
        Thumbs {
            cache: HashMap::new(),
            asked: HashMap::new(),
            jobs,
            done,
            side: SIZE,
        }
    }

    /// Makes thumbnails for this output scale. A different side drops the
    /// ones made at the old one; they're decoded again as they're asked for.
    /// True if it changed.
    pub fn set_scale(&mut self, scale: f32) -> bool {
        let side = side_for(scale);
        if side == self.side {
            return false;
        }
        self.side = side;
        self.cache.clear();
        self.asked.clear();
        true
    }

    /// Takes in what the worker finished. True if anything new arrived.
    pub fn collect(&mut self) -> bool {
        let mut any = false;
        while let Ok((path, when, size, px)) = self.done.try_recv() {
            // Made for a scale since changed: dropped; it's asked for again.
            if size != self.side {
                continue;
            }
            self.asked.remove(&path);
            let img = px.map(|(w, h, bytes)| {
                Image::from_rgba8(SharedPixelBuffer::<Rgba8Pixel>::clone_from_slice(
                    &bytes, w, h,
                ))
            });
            self.cache.insert(path, (when, img));
            any = true;
        }
        any
    }

    /// The thumbnail for `path` if it's ready; otherwise asks for it (once
    /// per version of the file) and returns None.
    pub fn get(&mut self, path: &Path) -> Option<Image> {
        let when = std::fs::metadata(path).and_then(|m| m.modified()).ok();
        if let Some((w, img)) = self.cache.get(path)
            && *w == when
        {
            return img.clone();
        }
        if self.asked.get(path) != Some(&when) {
            self.asked.insert(path.to_path_buf(), when);
            let _ = self.jobs.send((path.to_path_buf(), when, self.side));
        }
        None
    }

    /// Forgets pictures no longer on the desktop.
    pub fn keep_only(&mut self, paths: &[PathBuf]) {
        self.cache.retain(|p, _| paths.contains(p));
    }
}

/// Whether the desktop should try a thumbnail for this file name.
pub fn readable(name: &str) -> bool {
    let ext = name.rsplit_once('.').map(|(_, e)| e.to_ascii_lowercase());
    matches!(ext.as_deref(), Some("jpg" | "jpeg" | "png" | "webp"))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tmp(name: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("wx-thumbs-{}", std::process::id()));
        std::fs::create_dir_all(&d).unwrap();
        d.join(name)
    }

    #[test]
    fn a_wide_png_becomes_a_centred_square() {
        // 300 x 100: red left third, green middle, blue right.
        let img = image::RgbaImage::from_fn(300, 100, |x, _| match x / 100 {
            0 => image::Rgba([255, 0, 0, 255]),
            1 => image::Rgba([0, 255, 0, 255]),
            _ => image::Rgba([0, 0, 255, 255]),
        });
        let p = tmp("wide.png");
        img.save(&p).unwrap();
        let (w, h, px) = decode(&p, SIZE).unwrap();
        // The middle 100 px square, all green, scaled to SIZE.
        assert_eq!((w, h), (SIZE, SIZE));
        assert!(px.chunks(4).all(|c| c[1] > 200 && c[0] < 50 && c[2] < 50));
    }

    #[test]
    fn thumbnails_are_made_at_the_drawn_size() {
        assert_eq!(side_for(1.0), 56);
        assert_eq!(side_for(1.25), 70);
        assert_eq!(side_for(2.0), SIZE);
        let p = tmp("scaled.png");
        image::RgbaImage::from_pixel(400, 300, image::Rgba([9, 9, 9, 255]))
            .save(&p)
            .unwrap();
        let (w, h, _) = decode(&p, side_for(1.25)).unwrap();
        assert_eq!((w, h), (70, 70));
        let mut t = Thumbs::new();
        assert!(!t.set_scale(2.0));
        assert!(t.set_scale(1.25));
        assert!(!t.set_scale(1.25));
    }

    #[test]
    fn a_big_jpeg_shrinks_to_size() {
        let img = image::RgbImage::from_pixel(1200, 800, image::Rgb([30, 60, 90]));
        let p = tmp("big.jpg");
        img.save(&p).unwrap();
        let (w, h, _) = decode(&p, SIZE).unwrap();
        assert_eq!((w, h), (SIZE, SIZE));
    }

    #[test]
    fn broken_and_disguised_files_give_nothing() {
        let p = tmp("broken.jpg");
        std::fs::write(&p, b"\xff\xd8\xff\xe0 not really a jpeg").unwrap();
        assert!(decode(&p, SIZE).is_none());
        let p = tmp("text.png");
        std::fs::write(&p, b"hello").unwrap();
        assert!(decode(&p, SIZE).is_none());
        assert!(decode(&tmp("missing.png"), SIZE).is_none());
    }

    #[test]
    fn a_huge_declared_size_is_refused() {
        // A PNG header claiming 20000 x 20000 pixels, with no data behind it.
        let img = image::RgbaImage::new(1, 1);
        let p = tmp("huge.png");
        img.save(&p).unwrap();
        let mut bytes = std::fs::read(&p).unwrap();
        // IHDR width and height are at bytes 16..24; the CRC will be wrong
        // too, and either way nothing may be allocated for it.
        bytes[16..20].copy_from_slice(&20_000u32.to_be_bytes());
        bytes[20..24].copy_from_slice(&20_000u32.to_be_bytes());
        std::fs::write(&p, bytes).unwrap();
        assert!(decode(&p, SIZE).is_none());
    }

    #[test]
    fn only_formats_we_decode_are_tried() {
        assert!(readable("beach.JPG") && readable("a.png") && readable("b.webp"));
        assert!(!readable("anim.gif") && !readable("phone.heic") && !readable("png"));
    }
}
