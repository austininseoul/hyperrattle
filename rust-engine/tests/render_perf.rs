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

#[test]
fn native_reduced_resolution_preview_matches_downsampled_full_res() {
    use rattlefx_engine::compositor::RenderQuality;

    for kind in [ShowcaseKind::AnimatedTitle, ShowcaseKind::LottieBadge, ShowcaseKind::Scene3DShadows] {
        let s = StudioSession::with_showcase(kind);
        let comp_id = s.active_comp().expect("comp").id;
        let t = kind.default_preview_time();

        let full = s
            .render_frame_at(comp_id, t, &RenderOptions { resolution_scale: 1.0, ..RenderOptions::default() })
            .expect("full render");
        let half = s
            .render_frame_at(comp_id, t, &RenderOptions { resolution_scale: 0.5, ..RenderOptions::default() })
            .expect("half render");
        let qtr = s
            .render_frame_at(comp_id, t, &RenderOptions { resolution_scale: 0.25, ..RenderOptions::default() })
            .expect("quarter render");
        let draft = s
            .render_frame_at(
                comp_id,
                t,
                &RenderOptions { resolution_scale: 0.5, quality: RenderQuality::Draft, ..RenderOptions::default() },
            )
            .expect("draft render");

        assert_eq!(half.color.width, full.color.width / 2);
        assert_eq!(half.color.height, full.color.height / 2);
        assert_eq!(qtr.color.width, full.color.width / 4);
        assert_eq!(qtr.color.height, full.color.height / 4);

        let full_down_half = full.color.resize_bilinear(half.color.width, half.color.height);
        let mae_half: f64 = half
            .color
            .data
            .iter()
            .zip(&full_down_half.data)
            .map(|(a, b)| (a - b).abs() as f64)
            .sum::<f64>()
            / half.color.data.len() as f64;
        assert!(mae_half < 0.04, "{kind:?} Half-res preview drifted too far from downsampled full-res: MAE={mae_half:.4}");

        let mae_draft: f64 = draft
            .color
            .data
            .iter()
            .zip(&half.color.data)
            .map(|(a, b)| (a - b).abs() as f64)
            .sum::<f64>()
            / draft.color.data.len() as f64;
        assert!(mae_draft < 0.04, "{kind:?} Draft mode drifted too far from Full: MAE={mae_draft:.4}");
        assert!(qtr.color.data.iter().all(|v| v.is_finite()));
    }
}
