//! Render-performance infrastructure tests: the viewer RAM cache must never serve stale frames,
//! and the optimised render path must stay deterministic.

use rattlefx_engine::compositor::RenderOptions;
use rattlefx_engine::session::StudioSession;
use rattlefx_engine::showcase::ShowcaseKind;

#[test]
fn viewer_ram_cache_hits_on_revisit_and_invalidates_on_any_edit() {
    let mut s = StudioSession::with_showcase(ShowcaseKind::LottieBadge);
    s.resolution_scale = 0.25;
    s.current_time = 1.2;

    let first = s.render_current_frame().expect("render");
    let again = s.render_current_frame().expect("render");
    assert_eq!(first, again, "cached frame must be identical to the rendered one");
    let (frames, bytes, hits, misses) = s.frame_cache_stats();
    assert_eq!((frames, hits, misses), (1, 1, 1));
    assert!(bytes > 0);

    // A different time is a different frame.
    s.current_time = 0.4;
    let other_time = s.render_current_frame().expect("render");
    assert_ne!(first, other_time);
    assert_eq!(s.frame_cache_stats().3, 2);

    // Editing the project (hide the full-frame backdrop + new comp background) must invalidate:
    // same time, new pixels.
    s.current_time = 1.2;
    let comp_id = s.active_comp().expect("comp").id;
    {
        let comp = s.project.comp_by_id_mut(comp_id).expect("comp");
        comp.bg_color = [0.9, 0.1, 0.1, 1.0];
        if let Some(backdrop) = comp.layers.last_mut() {
            backdrop.enabled = false;
        }
    }
    let edited = s.render_current_frame().expect("render");
    assert_eq!(s.frame_cache_stats().3, 3, "edit must miss the cache");
    assert_ne!(first.color.data, edited.color.data);

    // Matches an uncached render exactly.
    let opts = RenderOptions { resolution_scale: 0.25, ..RenderOptions::default() };
    let direct = s.render_frame_at(comp_id, 1.2, &opts).expect("render");
    assert_eq!(direct.color.data, edited.color.data);

    // Changing render options (resolution) is also a miss.
    s.resolution_scale = 0.5;
    let half = s.render_current_frame().expect("render");
    assert_eq!(half.color.width, edited.color.width * 2);

    // Purge + disabled cache.
    s.purge_frame_cache();
    assert_eq!(s.frame_cache_stats().0, 0);
    rattlefx_engine::commands::dispatch(&mut s, "prefs.memory", serde_json::json!({ "ramCacheMb": 0 })).expect("prefs");
    let _ = s.render_current_frame().expect("render");
    assert_eq!(s.frame_cache_stats().0, 0, "ramCacheMb = 0 disables the viewer cache");
}

#[test]
fn optimised_render_is_deterministic_across_repeated_frames() {
    for kind in ShowcaseKind::ALL {
        let s = StudioSession::with_showcase(kind);
        let comp_id = s.active_comp().expect("comp").id;
        let opts = RenderOptions { resolution_scale: 0.25, ..RenderOptions::default() };
        let t = kind.default_preview_time();
        let a = s.render_frame_at(comp_id, t, &opts).expect("render");
        let b = s.render_frame_at(comp_id, t, &opts).expect("render");
        assert_eq!(a.color.data, b.color.data, "{kind:?} must render bit-identically every time");
        assert!(a.color.data.iter().all(|v| v.is_finite()), "{kind:?} produced non-finite pixels");
    }
}
