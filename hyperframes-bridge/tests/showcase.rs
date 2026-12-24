//! End-to-end renders of the shipped showcase compositions.
use std::path::{Path, PathBuf};
use std::time::Instant;

use hyperframes_bridge::api::*;
use rattlefx_engine::compositor::RenderOptions;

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

#[test]
fn stills() {
    for (name, w, h) in SHOWCASES {
        let (dir, html) = load(name);
        let doc = parse_html(&html, Some(&dir)).expect("parses");
        for d in &doc.diagnostics {
            println!("{name}: {d:?}");
        }
        for f in [0.1, 0.35, 0.6, 0.9] {
            let t = Instant::now();
            let opts = ExportOptions { time_secs: doc.duration * f, ..ExportOptions::default() };
            let png = render_html_to_bytes(&html, Some(&dir), ExportFormat::Png, opts).expect("renders");
            println!("{name} @{:.2}s {w}x{h}: {:?} {} bytes", doc.duration * f, t.elapsed(), png.len());
            if let Ok(out) = std::env::var("SHOWCASE_OUT") {
                std::fs::write(format!("{out}/{name}-{}.png", (f * 100.0) as u32), &png).expect("writes");
            }
        }
        let _ = RenderOptions::default();
    }
}
