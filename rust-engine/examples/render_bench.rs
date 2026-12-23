//! Render benchmark: builds each built-in showcase and measures steady-state 1080p frame times
//! across Full Exact, Full Draft, Half-res (0.5x), Quarter-res (0.25x), and viewer RAM-cache hit.
//!
//! ```sh
//! cargo run --release --example render_bench            # all showcases, 3 warm frames each
//! cargo run --release --example render_bench -- title 5
//! RATTLEFX_BACKEND=gpu cargo run --release --example render_bench -- lottie 2
//! RATTLEFX_PROFILE=1 cargo run --release --example render_bench -- particles 1
//! ```

use std::time::Instant;

use rattlefx_engine::compositor::{RenderBackend, RenderOptions, RenderQuality};
use rattlefx_engine::session::StudioSession;
use rattlefx_engine::showcase::ShowcaseKind;

fn bench_mode(
    sess: &StudioSession,
    comp_id: u64,
    t0: f64,
    fps: f64,
    warm_frames: usize,
    opts: &RenderOptions,
) -> (f64, f64) {
    let started = Instant::now();
    let _ = sess.render_frame_at(comp_id, t0, opts).expect("render");
    let cold = started.elapsed().as_secs_f64() * 1000.0;

    let started = Instant::now();
    for i in 0..warm_frames {
        let t = t0 + (i as f64 + 1.0) / fps;
        let _ = sess.render_frame_at(comp_id, t, opts).expect("render");
    }
    let warm = started.elapsed().as_secs_f64() * 1000.0 / warm_frames as f64;
    (cold, warm)
}

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let kinds: Vec<&str> = match args.first().map(String::as_str) {
        Some(k) if k != "all" => vec![k],
        _ => vec!["title", "particles", "3d", "lottie"],
    };
    let warm_frames: usize = args.get(1).and_then(|s| s.parse().ok()).unwrap_or(3).max(1);
    let backend = args
        .get(2)
        .and_then(|s| RenderBackend::from_str_name(s))
        .unwrap_or_else(rattlefx_engine::gpu::active_backend);

    if let Some(info) = rattlefx_engine::gpu::adapter_info() {
        println!(
            "gpu adapter: {} ({}, {}, hardware={}) | backend={}",
            info.name,
            info.backend,
            info.device_type,
            info.is_hardware,
            backend.as_str()
        );
    } else {
        println!("gpu adapter: none | backend={}", backend.as_str());
    }

    println!(
        "{:<10} {:>10} {:>10} {:>10} {:>10} {:>10} {:>10}",
        "showcase", "size", "full ms", "draft ms", "half ms", "qtr ms", "qtr+drft"
    );
    for name in kinds {
        let Some(kind) = ShowcaseKind::from_name(name) else {
            eprintln!("unknown showcase '{name}'");
            continue;
        };
        let sess = StudioSession::with_showcase(kind);
        let comp = sess.active_comp().expect("showcase comp");
        let (comp_id, w, h, fps) = (comp.id, comp.width, comp.height, comp.frame_rate.as_f64());
        let t0 = kind.default_preview_time();

        let opts_full = RenderOptions { resolution_scale: 1.0, quality: RenderQuality::Full, backend, ..RenderOptions::default() };
        let opts_draft = RenderOptions { resolution_scale: 1.0, quality: RenderQuality::Draft, backend, ..RenderOptions::default() };
        let opts_half = RenderOptions { resolution_scale: 0.5, quality: RenderQuality::Full, backend, ..RenderOptions::default() };
        let opts_qtr = RenderOptions { resolution_scale: 0.25, quality: RenderQuality::Full, backend, ..RenderOptions::default() };
        let opts_qtr_d = RenderOptions { resolution_scale: 0.25, quality: RenderQuality::Draft, backend, ..RenderOptions::default() };

        let (_, full_ms) = bench_mode(&sess, comp_id, t0, fps, warm_frames, &opts_full);
        let (_, draft_ms) = bench_mode(&sess, comp_id, t0, fps, warm_frames, &opts_draft);
        let (_, half_ms) = bench_mode(&sess, comp_id, t0, fps, warm_frames, &opts_half);
        let (_, qtr_ms) = bench_mode(&sess, comp_id, t0, fps, warm_frames, &opts_qtr);
        let (_, qtr_d_ms) = bench_mode(&sess, comp_id, t0, fps, warm_frames, &opts_qtr_d);

        println!(
            "{:<10} {:>10} {:>10.1} {:>10.1} {:>10.1} {:>10.1} {:>10.1}",
            kind.slug(),
            format!("{w}x{h}"),
            full_ms,
            draft_ms,
            half_ms,
            qtr_ms,
            qtr_d_ms
        );
    }

    // Interactive viewer path: first visit renders, revisit is a RAM-cache hit.
    let mut sess = StudioSession::with_showcase(ShowcaseKind::from_name("title").expect("title"));
    sess.render_backend = backend;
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
