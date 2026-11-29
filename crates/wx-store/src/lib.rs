//! Wixzel Store (docs/milestones/m4-store.md): Flathub's catalogue and the
//! `flatpak` command, without the window, so it can be tested on its own.

pub mod flathub;
pub mod flatpak;
pub mod reach;

/// The colour of an app's stand-in tile (its initial, while its icon
/// loads or when it has none), the same for an app every time.
pub fn tint(id: &str) -> u32 {
    const TINTS: &[u32] = &[
        0xE8590C, 0x1E8E3E, 0xF08C00, 0x5C5F66, 0xD9480F, 0x2B8A3E, 0x343A40, 0x1971C2, 0x6E3FD8,
        0xC2255C, 0x0C8599, 0x5F3DC4,
    ];
    let h = id.bytes().fold(2_166_136_261u32, |h, b| {
        (h ^ u32::from(b)).wrapping_mul(16_777_619)
    });
    TINTS[h as usize % TINTS.len()]
}

/// The letter on an app's stand-in tile.
pub fn initial(name: &str) -> String {
    name.chars()
        .find(|c| c.is_alphanumeric())
        .map(|c| c.to_uppercase().collect())
        .unwrap_or_else(|| "?".into())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tiles_are_stable() {
        assert_eq!(tint("org.videolan.VLC"), tint("org.videolan.VLC"));
        assert_eq!(initial("vlc"), "V");
        assert_eq!(initial("  0 A.D."), "0");
        assert_eq!(initial(""), "?");
    }
}
