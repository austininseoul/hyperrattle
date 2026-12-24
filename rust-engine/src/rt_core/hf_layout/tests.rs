// AUTO-GENERATED from crates/hf_layout/tests by tools/rattle_to_rust.py

use super::*;
use crate::rt_core::antt_vectors;

fn size(w: u64, h: u64) -> Size {
    Size { w, h }
}

const EXTREMES: [u64; 9] = [0, 1, 2, 3, 65_536, 1 << 32, 1 << 63, u64::MAX - 1, u64::MAX];
const JUSTIFY: [Justify; 4] = [Justify::Start, Justify::Center, Justify::End, Justify::SpaceBetween];

#[test]
fn antt_definitions_match_engine() {
    let names = antt_vectors::check("HyperFramesLayout", |name, a| match name {
        "HyperFramesLayout.LY_ACTION_SAFE_PCT" => ACTION_SAFE_PCT,
        "HyperFramesLayout.LY_TITLE_SAFE_PCT" => TITLE_SAFE_PCT,
        "HyperFramesLayout.ly_contain_len" => contain_len(a[0], a[1], a[2], a[3]),
        "HyperFramesLayout.ly_cover_len" => cover_len(a[0], a[1], a[2], a[3]),
        "HyperFramesLayout.ly_nonempty" => both_nonempty(size(a[0], a[1]), size(a[2], a[3])) as u64,
        "HyperFramesLayout.ly_fit_len" => {
            // The same axis formula serves the width and, with swapped axes, the height.
            let w = fit_contain(size(a[0], a[1]), size(a[2], a[3])).w;
            let h = fit_contain(size(a[1], a[0]), size(a[3], a[2])).h;
            assert_eq!(w, h, "{a:?}");
            w
        }
        "HyperFramesLayout.ly_even_down" => even_down(a[0]),
        "HyperFramesLayout.ly_even_up" => even_up(a[0]),
        "HyperFramesLayout.ly_fit_even_len" => fit_even_len(a[0], a[1]),
        "HyperFramesLayout.ly_center_offset" => center_offset(a[0], a[1]),
        "HyperFramesLayout.ly_crop_offset" => crop_offset(a[0], a[1]),
        "HyperFramesLayout.ly_action_margin" => action_margin(a[0]),
        "HyperFramesLayout.ly_title_margin" => title_margin(a[0]),
        "HyperFramesLayout.ly_action_len" => action_safe_len(a[0]),
        "HyperFramesLayout.ly_title_len" => title_safe_len(a[0]),
        "HyperFramesLayout.ly_flex_used" => flex_used(a[0], a[1], a[2]),
        "HyperFramesLayout.ly_flex_free" => flex_free(a[0], a[1]),
        "HyperFramesLayout.ly_lead_center" => flex_lead_center(a[0]),
        "HyperFramesLayout.ly_lead_end" => flex_lead_end(a[0]),
        "HyperFramesLayout.ly_between_shift" => between_shift(a[0], a[1], a[2]),
        "HyperFramesLayout.ly_flex_offset" => flex_offset(a[0], a[1], a[2], a[3]),
        "HyperFramesLayout.ly_between_offset" => between_offset(a[0], a[1], a[2], a[3], a[4]),
        "HyperFramesLayout.ly_map_coord" => map_coord(a[0], a[1], a[2]),
        "HyperFramesLayout.ly_clamp_len" => clamp_len(a[0], a[1]),
        "HyperFramesLayout.ly_clamp_pos" => clamp_pos(a[0], a[1], a[2]),
        other => panic!("no engine function for {other}"),
    });
    assert_eq!(names.len(), 25, "{names:?}");
}

#[test]
fn fits_known_sizes() {
    assert_eq!(fit_contain(size(1920, 1080), size(1080, 1920)), size(1080, 607));
    assert_eq!(fit_cover(size(1920, 1080), size(1080, 1920)), size(3414, 1920));
    assert_eq!(fit_contain_even(size(1920, 1080), size(1080, 1920)), size(1080, 606));
    assert_eq!(fit_cover_even(size(1000, 999), size(101, 99)), size(102, 102));
    assert_eq!(fit_contain(size(MAX_LAYOUT_DIM, 1), size(10, 10)), size(10, 1));
    let placed = place_contain(size(1920, 1080), size(1080, 1920));
    assert_eq!(placed, LayoutBox { x: 0, y: 656, w: 1080, h: 607 });
    assert_eq!(contain_len(5, 0, 7, 9), 0);
    assert_eq!(cover_len(5, 0, 7, 9), 7);
}

#[test]
fn fitting_holds_for_all_small_sizes() {
    for n in 0..12u64.pow(4) {
        let src = size(n % 12, n / 12 % 12);
        let frame = size(n / 144 % 12, n / 1728);
        let fit = fit_contain(src, frame);
        let cover = fit_cover(src, frame);
        let even = fit_contain_even(src, frame);
        let cover_even = fit_cover_even(src, frame);
        let placed = place_contain(src, frame);
        assert_eq!((placed.w, placed.h), (fit.w, fit.h));
        assert!(placed.x + placed.w <= frame.w && placed.y + placed.h <= frame.h);
        if !both_nonempty(src, frame) {
            assert_eq!((fit, cover, even, cover_even), (size(0, 0), size(0, 0), size(0, 0), size(0, 0)));
            continue;
        }
        assert!(fit.w >= 1 && fit.h >= 1 && fit.w <= frame.w && fit.h <= frame.h);
        assert!(fit.w == frame.w || fit.h == frame.h);
        assert!(cover.w >= frame.w && cover.h >= frame.h);
        assert!(cover.w == frame.w || cover.h == frame.h);
        assert!(cover_even.w >= cover.w && cover_even.w % 2 == 0 && cover_even.h % 2 == 0);
        if src.w * frame.h == src.h * frame.w {
            assert_eq!((fit, cover), (frame, frame));
        }
        if frame.w >= 2 && frame.h >= 2 {
            assert!(even.w >= 2 && even.h >= 2 && even.w % 2 == 0 && even.h % 2 == 0);
            assert!(even.w <= frame.w && even.h <= frame.h);
        } else {
            assert_eq!(even, size(0, 0));
        }
    }
}

#[test]
fn safe_boxes() {
    let action = action_safe_box(1920, 1080);
    assert_eq!(action, LayoutBox { x: 96, y: 54, w: 1728, h: 972 });
    let title = title_safe_box(1920, 1080);
    assert_eq!(title, LayoutBox { x: 192, y: 108, w: 1536, h: 864 });
    assert_eq!(action_safe_box(0, 19), LayoutBox { x: 0, y: 0, w: 0, h: 19 });
    assert_eq!(title_safe_box(9, 10), LayoutBox { x: 0, y: 1, w: 9, h: 8 });
}

#[test]
fn flex_layout_known_rows() {
    let widths = [10, 20, 30];
    for (justify, wanted) in JUSTIFY.into_iter().zip([[0, 15, 40], [15, 30, 55], [30, 45, 70], [0, 30, 70]]) {
        let mut out = [7u64; 4];
        assert!(flex_layout(&widths, 100, 5, justify, &mut out));
        assert_eq!(out, [wanted[0], wanted[1], wanted[2], 7], "{justify:?}");
    }
    assert_eq!(flex_lead(Justify::Center, 31), 15);
    assert_eq!(flex_lead(Justify::End, 31), 31);
}

#[test]
fn flex_layout_rejects_without_writing() {
    for justify in JUSTIFY {
        let mut out = [7u64; 2];
        assert!(!flex_layout(&[5, 5], 10, 1, justify, &mut out));
        assert!(!flex_layout(&[u64::MAX, 1], u64::MAX, 0, justify, &mut out));
        assert!(!flex_layout(&[0, 1], u64::MAX, u64::MAX, justify, &mut out));
        assert!(!flex_layout(&[1, 1, 1], 100, 0, justify, &mut out));
        assert_eq!(out, [7, 7]);
        assert!(flex_layout(&[], 0, u64::MAX, justify, &mut out));
        assert_eq!(out, [7, 7]);
    }
}

#[test]
fn flex_layout_holds_for_small_and_huge_rows() {
    for n in 0..5u64.pow(3) {
        let all = [n % 5, n / 5 % 5, n / 25];
        for len in 1..=3usize {
            let widths = &all[..len];
            let sum: u64 = widths.iter().sum();
            for gap in 0..4u64 {
                let used = sum + (len as u64 - 1) * gap;
                for container in (0..24u64).chain([u64::MAX]) {
                    for justify in JUSTIFY {
                        let mut out = [99u64; 3];
                        let fits = flex_layout(widths, container, gap, justify, &mut out);
                        assert_eq!(fits, used <= container);
                        if !fits {
                            assert_eq!(out, [99; 3]);
                            continue;
                        }
                        for i in 1..len {
                            assert!(out[i] >= out[i - 1] + widths[i - 1] + gap);
                        }
                        let right = container - (out[len - 1] + widths[len - 1]);
                        match justify {
                            Justify::Start => assert_eq!(out[0], 0),
                            Justify::Center => assert!(right >= out[0] && right - out[0] <= 1),
                            Justify::End => assert_eq!(right, 0),
                            Justify::SpaceBetween => {
                                assert_eq!(out[0], 0);
                                assert!(len < 2 || right == 0);
                            }
                        }
                    }
                }
            }
        }
    }
}

#[test]
fn stages_and_mapping() {
    assert_eq!(stage_size(StageAspect::Wide16x9), size(1920, 1080));
    assert_eq!(stage_size(StageAspect::Tall9x16), size(1080, 1920));
    assert_eq!(stage_size(StageAspect::Square1x1), size(1080, 1080));
    assert_eq!(map_coord(960, 1920, 1080), 540);
    assert_eq!(map_coord(5, 0, 9), 0);
    for src in 1..30u64 {
        for dst in src..60 {
            for x in 0..=src {
                let there = map_coord(x, src, dst);
                let back = map_coord(there, dst, src);
                assert!(there <= dst && back <= x && x <= back + 1);
            }
        }
    }
}

#[test]
fn clamp_box_moves_then_shortens() {
    let b = LayoutBox { x: 1900, y: 5, w: 100, h: 2000 };
    let stage = stage_size(StageAspect::Wide16x9);
    let clamped = clamp_box(b, stage);
    assert_eq!(clamped, LayoutBox { x: 1820, y: 0, w: 100, h: 1080 });
    assert_eq!(clamp_box(clamped, stage), clamped);
}

#[test]
fn extreme_arguments_do_not_panic() {
    assert_eq!(even_up(u64::MAX), u64::MAX);
    assert_eq!(between_shift(u64::MAX, 3, 2), u64::MAX);
    for a in EXTREMES {
        for b in EXTREMES {
            for c in EXTREMES {
                for d in EXTREMES {
                    let (src, frame) = (size(a, b), size(c, d));
                    let fit = fit_contain(src, frame);
                    assert!(fit.w <= c && fit.h <= d);
                    let cover = fit_cover(src, frame);
                    assert!(!both_nonempty(src, frame) || (cover.w >= c && cover.h >= d));
                    let even = fit_contain_even(src, frame);
                    assert!(even.w <= c && even.h <= d);
                    fit_cover_even(src, frame);
                    let placed = place_contain(src, frame);
                    assert!(placed.w <= c - placed.x && placed.h <= d - placed.y);
                    let clamped = clamp_box(LayoutBox { x: a, y: b, w: c, h: d }, size(b, c));
                    assert!(clamped.w <= b - clamped.x && clamped.h <= c - clamped.y);
                    flex_offset(a, b, c, d);
                    between_offset(a, b, c, d, a);
                }
                map_coord(a, b, c);
                flex_used(a, b, c);
                for justify in JUSTIFY {
                    flex_layout(&[a, b], c, a, justify, &mut [0; 2]);
                }
            }
            action_safe_box(a, b);
            title_safe_box(a, b);
            crop_offset(a, b);
        }
    }
}
