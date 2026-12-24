//! `CANVAS_DIMENSIONS` presets and resolution aliases.

/// All upstream presets: `(name, width, height)`.
pub const CANVAS_DIMENSIONS: &[(&str, u32, u32)] = &[
    ("landscape", 1920, 1080),
    ("portrait", 1080, 1920),
    ("landscape-4k", 3840, 2160),
    ("portrait-4k", 2160, 3840),
    ("square", 1080, 1080),
    ("square-4k", 2160, 2160),
    ("landscape-1440p", 2560, 1440),
    ("portrait-1440p", 1440, 2560),
    ("square-1440p", 1440, 1440),
    ("landscape-720p", 1280, 720),
    ("portrait-720p", 720, 1280),
    ("square-720p", 720, 720),
    ("landscape-480p", 854, 480),
    ("portrait-480p", 480, 854),
    ("square-480p", 480, 480),
];

const ALIASES: &[(&str, &str)] = &[
    ("1080p", "landscape"),
    ("hd", "landscape"),
    ("1080p-portrait", "portrait"),
    ("portrait-1080p", "portrait"),
    ("4k", "landscape-4k"),
    ("uhd", "landscape-4k"),
    ("4k-portrait", "portrait-4k"),
    ("1080p-square", "square"),
    ("square-1080p", "square"),
    ("4k-square", "square-4k"),
    ("1440p", "landscape-1440p"),
    ("qhd", "landscape-1440p"),
    ("1440p-portrait", "portrait-1440p"),
    ("1440p-square", "square-1440p"),
    ("720p", "landscape-720p"),
    ("720p-portrait", "portrait-720p"),
    ("720p-square", "square-720p"),
    ("480p", "landscape-480p"),
    ("480p-portrait", "portrait-480p"),
    ("480p-square", "square-480p"),
];

const MAX_SIDE: u32 = 16_384;

/// Preset name or alias (`1080p`, `4k`, `portrait`, `square`, `1920x1080`, ...) -> dimensions.
pub fn resolve_resolution(s: &str) -> Option<(u32, u32)> {
    let key = s.trim().to_ascii_lowercase();
    if let Some((w, h)) = key.split_once('x') {
        let side = |v: &str| {
            v.trim()
                .parse::<u32>()
                .ok()
                .filter(|n| (1..=MAX_SIDE).contains(n))
        };
        return Some((side(w)?, side(h)?));
    }
    let name = ALIASES
        .iter()
        .find(|(alias, _)| *alias == key)
        .map_or(key.as_str(), |(_, preset)| preset);
    CANVAS_DIMENSIONS
        .iter()
        .find(|(preset, _, _)| *preset == name)
        .map(|&(_, w, h)| (w, h))
}

/// Preset name for exact dimensions, or `"custom"`.
pub fn preset_for(w: u32, h: u32) -> &'static str {
    CANVAS_DIMENSIONS
        .iter()
        .find(|&&(_, pw, ph)| (pw, ph) == (w, h))
        .map_or("custom", |&(name, _, _)| name)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn aliases_and_presets() {
        assert_eq!(resolve_resolution("4K"), Some((3840, 2160)));
        assert_eq!(resolve_resolution(" 480p "), Some((854, 480)));
        assert_eq!(resolve_resolution("1080p-portrait"), Some((1080, 1920)));
        assert_eq!(resolve_resolution("1920x1080"), Some((1920, 1080)));
        assert_eq!(resolve_resolution("0x10"), None);
        assert_eq!(resolve_resolution("8k"), None);
        assert_eq!(preset_for(2160, 2160), "square-4k");
        assert_eq!(preset_for(1, 1), "custom");
    }
}
