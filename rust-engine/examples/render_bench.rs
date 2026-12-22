//! Render benchmark: builds each built-in showcase and renders frames at 1080p, reporting
//! cold (first frame: thread-pool spin-up, font discovery, page faults) and warm (steady-state
//! playback / export) timings.
//!
//! ```sh
//! cargo run --release --example render_bench            # all showcases, 5 warm frames each
//! cargo run --release --example render_bench -- title 10
//! RATTLEFX_PROFILE=1 cargo run --release --example render_bench -- particles 1
//! ```

use std::time::Instant;

use rattlefx_engine::compositor::RenderOptions;
use rattlefx_engine::session::StudioSession;
use rattlefx_engine::showcase::ShowcaseKind;

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let kinds: Vec<&str> = match args.first().map(String::as_str) {
        Some(k) if k != "all" => vec![k],
        _ => vec!["title", "particles", "3d", "lottie"],
    };
    let warm_frames: usize = args.get(1).and_then(|s| s.parse().ok()).unwrap_or(5).max(1);

    println!("{:<10} {:>11} {:>11} {:>11} {:>9}", "showcase", "size", "cold ms", "warm ms", "warm fps");
    for name in kinds {
        let Some(kind) = ShowcaseKind::from_name(name) else {
            eprintln!("unknown showcase '{name}'");
            continue;
        };
        let sess = StudioSession::with_showcase(kind);
        let comp = sess.active_comp().expect("showcase comp");
        let (comp_id, w, h, fps) = (comp.id, comp.width, comp.height, comp.frame_rate.as_f64());
        let t0 = kind.default_preview_time();
        let opts = RenderOptions::default();

        let started = Instant::now();
        let _ = sess.render_frame_at(comp_id, t0, &opts).expect("render");
        let cold = started.elapsed().as_secs_f64() * 1000.0;

        let started = Instant::now();
        for i in 0..warm_frames {
            let t = t0 + (i as f64 + 1.0) / fps;
            let _ = sess.render_frame_at(comp_id, t, &opts).expect("render");
        }
        let warm = started.elapsed().as_secs_f64() * 1000.0 / warm_frames as f64;
        println!(
            "{:<10} {:>11} {:>11.1} {:>11.1} {:>9.2}",
            kind.slug(),
            format!("{w}x{h}"),
            cold,
            warm,
            1000.0 / warm
        );
    }

    // Interactive viewer path: first visit renders, revisit is a RAM-cache hit.
    let mut sess = StudioSession::with_showcase(ShowcaseKind::from_name("title").expect("title"));
    let started = Instant::now();
    let _ = sess.render_current_frame().expect("render");
    let miss = started.elapsed().as_secs_f64() * 1000.0;
    let started = Instant::now();
    let hits = 20;
    for _ in 0..hits {
        let _ = sess.render_current_frame().expect("render");
    }
    let hit = started.elapsed().as_secs_f64() * 1000.0 / hits as f64;
    println!("viewer ram cache (title): miss {miss:.1} ms, hit {hit:.2} ms");
}
