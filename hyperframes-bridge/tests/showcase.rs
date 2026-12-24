//! End-to-end renders of the shipped showcase compositions.
use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::time::Instant;

use hyperframes_bridge::api::*;
use rattlefx_engine::export::image_io::decode_image_with_ext;

const SHOWCASES: [(&str, u32, u32); 5] = [
    ("launch-intro", 1920, 1080),
    ("vfx-3d-showcase", 1920, 1080),
    ("social-vertical", 1080, 1920),
    ("data-chart", 1920, 1080),
    ("lottie-hybrid", 1920, 1080),
];

fn load(name: &str) -> (PathBuf, String) {
    let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("../examples/hyperframes").join(name);
    let html = std::fs::read_to_string(dir.join("index.html")).expect("showcase exists");
    (dir, html)
}

fn assert_non_blank_png(name: &str, png: &[u8], expected_w: u32, expected_h: u32) -> (usize, f32) {
    assert!(png.starts_with(b"\x89PNG\r\n\x1a\n"), "{name}: invalid PNG header");
    let img = decode_image_with_ext(png, "png").expect("decodes png");
    assert_eq!((img.width, img.height), (expected_w, expected_h), "{name}: unexpected dimensions");
    let step_x = (img.width / 120).max(1) as usize;
    let step_y = (img.height / 120).max(1) as usize;
    let mut colors = HashSet::new();
    let mut min_lum = f32::INFINITY;
    let mut max_lum = f32::NEG_INFINITY;
    let mut opaque = 0usize;
    for y in (0..img.height).step_by(step_y) {
        for x in (0..img.width).step_by(step_x) {
            let p = img.get_pixel(x as i32, y as i32);
            if p[3] > 0.5 {
                opaque += 1;
            }
            let r = (p[0].clamp(0.0, 1.0) * 255.0).round() as u8;
            let g = (p[1].clamp(0.0, 1.0) * 255.0).round() as u8;
            let b = (p[2].clamp(0.0, 1.0) * 255.0).round() as u8;
            colors.insert((r / 4, g / 4, b / 4));
            let lum = 0.2126 * p[0] + 0.7152 * p[1] + 0.0722 * p[2];
            min_lum = min_lum.min(lum);
            max_lum = max_lum.max(lum);
        }
    }
    let spread = max_lum - min_lum;
    assert!(opaque > 100, "{name}: image is transparent/blank (opaque={opaque})");
    assert!(colors.len() >= 16, "{name}: image lacks visual richness (buckets={})", colors.len());
    assert!(spread > 0.15, "{name}: image luminance spread too low ({spread:.3})");
    (colors.len(), spread)
}

#[test]
fn stills() {
    for (name, w, h) in SHOWCASES {
        let (dir, html) = load(name);
        let doc = parse_html(&html, Some(&dir)).expect("parses");
        for d in &doc.diagnostics {
            println!("{name}: {d:?}");
        }
        assert!(doc.diagnostics.is_empty(), "{name}: unexpected parse diagnostics: {:?}", doc.diagnostics);
        let mut rendered = Vec::new();
        for f in [0.1, 0.35, 0.6, 0.9] {
            let t = Instant::now();
            let opts = ExportOptions { time_secs: doc.duration * f, ..ExportOptions::default() };
            let png = render_html_to_bytes(&html, Some(&dir), ExportFormat::Png, opts).expect("renders");
            let (buckets, spread) = assert_non_blank_png(name, &png, w, h);
            println!(
                "{name} @{:.2}s {w}x{h}: {:?} {} bytes (buckets={buckets}, lum_spread={spread:.2})",
                doc.duration * f,
                t.elapsed(),
                png.len()
            );
            if let Ok(out) = std::env::var("SHOWCASE_OUT") {
                std::fs::write(format!("{out}/{name}-{}.png", (f * 100.0) as u32), &png).expect("writes");
            }
            rendered.push(png);
        }
        assert!(rendered.windows(2).any(|pair| pair[0] != pair[1]), "{name}: frames did not animate across time");
    }
}

#[test]
fn mp4_exports() {
    for (name, w, h) in SHOWCASES {
        let (dir, html) = load(name);
        let doc = parse_html(&html, Some(&dir)).expect("parses");
        let start = (doc.duration * 0.25).min((doc.duration - 0.5).max(0.0));
        let end = (start + 0.4).min(doc.duration);
        let t = Instant::now();
        let opts = ExportOptions {
            start_secs: start,
            end_secs: Some(end),
            fps: Some(10.0),
            ..ExportOptions::default()
        };
        let mp4 = render_html_to_bytes(&html, Some(&dir), ExportFormat::Mp4H264, opts).expect("mp4 renders");
        println!("{name} MP4 ({w}x{h}, 4f @10fps): {:?} {} bytes", t.elapsed(), mp4.len());
        assert!(mp4.len() > 2048, "{name}: mp4 too small ({} bytes)", mp4.len());
        assert!(mp4.windows(4).any(|tag| tag == b"ftyp"), "{name}: mp4 missing ftyp box");
        assert!(mp4.windows(4).any(|tag| tag == b"moov"), "{name}: mp4 missing moov box");
        assert!(mp4.windows(4).any(|tag| tag == b"mdat"), "{name}: mp4 missing mdat box");
    }
}
