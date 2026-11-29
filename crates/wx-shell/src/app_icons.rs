//! Apps' own icons, for the dock, All apps and search (Aqeel, 2026-11-28:
//! third-party apps such as Chromium and Claude show their proper icons
//! everywhere). Wixzel's own apps keep their Wixzel glyph tiles.
//!
//! A small part of the freedesktop icon theme spec: an app's `Icon=` is a
//! path, or a name looked up in the `hicolor` theme (where apps install their
//! icons) under each data directory, then in `pixmaps`. The Wixzel theme is
//! skipped on purpose: it draws Wixzel glyphs, not the app's own icon.

use std::cell::RefCell;
use std::collections::HashMap;
use std::path::{Path, PathBuf};

/// Icon names that are Wixzel's own apps (Terminal, Files, Settings): these
/// keep the glyph tile.
const WIXZEL_APPS: &[&str] = &[
    "org.wixzel.Files",
    "org.wixzel.Store",
    "preferences-system",
    "org.codeberg.dnkl.foot",
    "foot",
    "utilities-terminal",
];

/// The PNG sizes apps install under hicolor, smallest first.
const SIZES: &[u32] = &[16, 24, 32, 48, 64, 72, 96, 128, 192, 256, 512];

/// Whether this `Icon=` value is one of Wixzel's own apps.
pub(crate) fn is_wixzel(icon: &str) -> bool {
    WIXZEL_APPS.contains(&icon)
}

/// Where icons live: `$XDG_DATA_HOME/icons`, `~/.icons`, then each of
/// `$XDG_DATA_DIRS`'s `icons`, then Flatpak's exports'.
fn bases() -> (Vec<PathBuf>, Vec<PathBuf>) {
    let home = std::env::var("HOME").unwrap_or_default();
    let user = std::env::var("XDG_DATA_HOME")
        .ok()
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| format!("{home}/.local/share"));
    let sys = std::env::var("XDG_DATA_DIRS")
        .ok()
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| "/usr/local/share:/usr/share".into());
    let mut data: Vec<PathBuf> = std::iter::once(user.as_str())
        .chain(sys.split(':'))
        .filter(|d| !d.is_empty())
        .map(PathBuf::from)
        .collect();
    // Flatpak's apps' icons (Flathub), as for their entries (apps.rs).
    for d in [
        PathBuf::from(format!("{home}/.local/share/flatpak/exports/share")),
        PathBuf::from("/var/lib/flatpak/exports/share"),
    ] {
        if !data.contains(&d) {
            data.push(d);
        }
    }
    let mut icons: Vec<PathBuf> = data.iter().map(|d| d.join("icons")).collect();
    icons.insert(1, Path::new(&home).join(".icons"));
    let pixmaps = data.iter().map(|d| d.join("pixmaps")).collect();
    (icons, pixmaps)
}

/// The file for an icon drawn `px` device pixels wide: a path as given, else
/// `hicolor`'s scalable SVG, then its smallest PNG at least `px` wide (the
/// biggest if none is), then `pixmaps`.
pub(crate) fn find(name: &str, px: u32, icons: &[PathBuf], pixmaps: &[PathBuf]) -> Option<PathBuf> {
    let name = name.trim();
    if name.is_empty() {
        return None;
    }
    if name.starts_with('/') {
        let p = PathBuf::from(name);
        return p.is_file().then_some(p);
    }
    // A name given with its extension, as some apps write it.
    let stem = name
        .strip_suffix(".png")
        .or_else(|| name.strip_suffix(".svg"))
        .unwrap_or(name);
    for base in icons {
        let hi = base.join("hicolor");
        let svg = hi.join("scalable/apps").join(format!("{stem}.svg"));
        if svg.is_file() {
            return Some(svg);
        }
        // Big enough to scale down from, else the biggest there is.
        let order = SIZES
            .iter()
            .filter(|s| **s >= px)
            .chain(SIZES.iter().rev().filter(|s| **s < px));
        for s in order {
            for ext in ["png", "svg"] {
                let p = hi.join(format!("{s}x{s}/apps/{stem}.{ext}"));
                if p.is_file() {
                    return Some(p);
                }
            }
        }
    }
    for dir in pixmaps {
        for ext in ["svg", "png"] {
            let p = dir.join(format!("{stem}.{ext}"));
            if p.is_file() {
                return Some(p);
            }
        }
    }
    None
}

/// An icon file as an image `px` device pixels on its longest side: SVG is
/// drawn at the size it's shown (Slint's svg support); PNG is scaled here
/// with a smooth filter to exactly that size, because Slint's software
/// renderer scales pictures with one sample a pixel (nearest), which left
/// the dock's and All apps' icons jagged (m4-pi-issues R2.10).
fn load(path: &Path, px: u32) -> Option<slint::Image> {
    if path.extension().is_some_and(|e| e == "svg") {
        let data = std::fs::read(path).ok()?;
        return slint::Image::load_from_svg_data(&data).ok();
    }
    let img = image::ImageReader::open(path)
        .ok()?
        .with_guessed_format()
        .ok()?
        .decode()
        .ok()?;
    let img = if img.width().max(img.height()) == px {
        img
    } else {
        img.resize(px, px, image::imageops::FilterType::Lanczos3)
    };
    let rgba = img.to_rgba8();
    let buf = slint::SharedPixelBuffer::<slint::Rgba8Pixel>::clone_from_slice(
        rgba.as_raw(),
        rgba.width(),
        rgba.height(),
    );
    Some(slint::Image::from_rgba8(buf))
}

thread_local! {
    static CACHE: RefCell<HashMap<(String, u32), Option<slint::Image>>> =
        RefCell::new(HashMap::new());
}

/// The device pixels `size` logical pixels take at `scale`.
pub(crate) fn device_px(size: u32, scale: f32) -> u32 {
    ((size as f32 * scale).round() as u32).clamp(1, 1024)
}

/// An app's own icon by its `Icon=` value, for drawing `size` logical pixels
/// wide on this process's surface (at its current scale; the host redoes its
/// icons when the scale changes, `layer::on_scale`). Loaded once per size.
pub(crate) fn named(name: &str, size: u32) -> Option<slint::Image> {
    let px = device_px(size, crate::layer::scale());
    let key = (name.to_string(), px);
    if let Some(hit) = CACHE.with(|c| c.borrow().get(&key).cloned()) {
        return hit;
    }
    let (icons, pixmaps) = bases();
    let img = find(name, px, &icons, &pixmaps).and_then(|p| load(&p, px));
    CACHE.with(|c| c.borrow_mut().insert(key, img.clone()));
    img
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tmp(tag: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("wx-app-icons-{tag}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        d
    }

    fn touch(p: &Path) {
        std::fs::create_dir_all(p.parent().unwrap()).unwrap();
        std::fs::write(p, b"x").unwrap();
    }

    #[test]
    fn finds_an_apps_icon_scalable_first_then_the_biggest_png() {
        let d = tmp("find");
        let user = d.join("user/icons");
        let sys = d.join("sys/icons");
        let pix = d.join("sys/pixmaps");
        touch(&sys.join("hicolor/48x48/apps/chromium-browser.png"));
        touch(&sys.join("hicolor/256x256/apps/chromium-browser.png"));
        touch(&user.join("hicolor/scalable/apps/claude-desktop.svg"));
        touch(&sys.join("hicolor/256x256/apps/claude-desktop.png"));
        touch(&pix.join("oldapp.png"));
        // Wixzel's own theme is never where an app's icon comes from.
        touch(&sys.join("Wixzel/scalable/apps/chromium-browser.svg"));
        let icons = [user.clone(), sys.clone()];
        let pixmaps = [pix.clone()];
        assert_eq!(
            find("chromium-browser", 96, &icons, &pixmaps),
            Some(sys.join("hicolor/256x256/apps/chromium-browser.png"))
        );
        // The smallest PNG big enough, so less is thrown away scaling down.
        assert_eq!(
            find("chromium-browser", 43, &icons, &pixmaps),
            Some(sys.join("hicolor/48x48/apps/chromium-browser.png"))
        );
        // None big enough: the biggest.
        assert_eq!(
            find("chromium-browser", 300, &icons, &pixmaps),
            Some(sys.join("hicolor/256x256/apps/chromium-browser.png"))
        );
        assert_eq!(
            find("claude-desktop", 96, &icons, &pixmaps),
            Some(user.join("hicolor/scalable/apps/claude-desktop.svg"))
        );
        assert_eq!(
            find("oldapp.png", 96, &icons, &pixmaps),
            Some(pix.join("oldapp.png"))
        );
        let abs = pix.join("oldapp.png");
        assert_eq!(find(abs.to_str().unwrap(), 96, &icons, &pixmaps), Some(abs));
        assert_eq!(find("nothing-here", 96, &icons, &pixmaps), None);
        assert_eq!(find("", 96, &icons, &pixmaps), None);
    }

    #[test]
    fn icons_are_sized_to_the_pixels_they_take() {
        assert_eq!(device_px(34, 1.0), 34);
        assert_eq!(device_px(34, 1.25), 43);
        assert_eq!(device_px(46, 1.25), 58);
        assert_eq!(device_px(34, 2.0), 68);
    }

    #[test]
    fn a_png_is_scaled_smoothly_to_its_exact_size() {
        let d = tmp("load");
        let p = d.join("big.png");
        image::RgbaImage::from_pixel(256, 256, image::Rgba([200, 30, 30, 255]))
            .save(&p)
            .unwrap();
        let img = load(&p, 43).unwrap();
        assert_eq!((img.size().width, img.size().height), (43, 43));
    }

    #[test]
    fn wixzels_own_apps_keep_their_glyphs() {
        assert!(is_wixzel("org.wixzel.Files"));
        assert!(is_wixzel("preferences-system"));
        assert!(is_wixzel("foot"));
        assert!(!is_wixzel("chromium-browser"));
        assert!(!is_wixzel("claude-desktop"));
    }
}
