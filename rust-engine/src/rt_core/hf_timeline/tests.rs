// AUTO-GENERATED from crates/hf_timeline/tests by tools/rattle_to_rust.py

use super::*;

const MAX: u64 = u64::MAX;
const EXTREMES: [u64; 12] = [
    0,
    1,
    29,
    30,
    999,
    1000,
    5001,
    MAX_RAMP_MS,
    MAX_RAMP_MS + 1,
    MAX_TIME_MS,
    MAX - 1,
    MAX,
];

fn root(offset: i64, duration: u64) -> RefClip {
    RefClip { ref_index: usize::MAX, has_ref: false, offset, duration }
}

fn after(ref_index: usize, offset: i64, duration: u64) -> RefClip {
    RefClip { ref_index, has_ref: true, offset, duration }
}

fn clip(start: u64, duration: u64) -> ClipInterval {
    ClipInterval { start, duration }
}

#[test]
fn agrees_with_the_antt_definitions() {
    let names = crate::rt_core::antt_vectors::check("HyperFramesTimeline", |name, a| match name {
        "HyperFramesTimeline.tl_ms_to_ticks" => ms_to_ticks(a[0]),
        "HyperFramesTimeline.tl_ticks_to_ms" => ticks_to_ms(a[0]),
        "HyperFramesTimeline.tl_derive_end" => derive_end(a[0], a[1]),
        "HyperFramesTimeline.tl_derive_duration" => derive_duration(a[0], a[1]),
        "HyperFramesTimeline.tl_end_is_consistent" => end_is_consistent(a[0], a[1], a[2]) as u64,
        "HyperFramesTimeline.tl_ref_after" => ref_start_after(a[0], a[1]),
        "HyperFramesTimeline.tl_ref_before" => ref_start_before(a[0], a[1]),
        "HyperFramesTimeline.tl_depth_next" => ref_depth_next(a[0]),
        "HyperFramesTimeline.tl_depth_left" => ref_depth_left(a[0]),
        "HyperFramesTimeline.tl_can_split" => can_split(a[0], a[1], a[2]) as u64,
        "HyperFramesTimeline.tl_split_left" => split_left_duration(a[0], a[1]),
        "HyperFramesTimeline.tl_split_right" => split_right_duration(a[0], a[1], a[2]),
        "HyperFramesTimeline.tl_clamp_rate" => clamp_rate(a[0]),
        "HyperFramesTimeline.tl_source_delta" => source_delta(a[0], a[1]),
        "HyperFramesTimeline.tl_source_time" => source_time(a[0], a[1], a[2], a[3]),
        "HyperFramesTimeline.tl_ramp_rate_at" => ramp_rate_at(a[0], a[1], a[2], a[3]),
        "HyperFramesTimeline.tl_ramp_delta" => ramp_source_delta(a[0], a[1], a[2], a[3]),
        "HyperFramesTimeline.tl_ramp_time" => ramp_source_time(a[0], a[1], a[2], a[3], a[4], a[5]),
        "HyperFramesTimeline.tl_nested_time" => nested_local_time(a[0], a[1], a[2], a[3], a[4]),
        "HyperFramesTimeline.tl_nested_active" => nested_active(a[0], a[1], a[2]) as u64,
        "HyperFramesTimeline.tl_cut_start" => cut_to_host_start(a[0], a[1]),
        "HyperFramesTimeline.tl_cut_end" => cut_to_host_end(a[0], a[1], a[2], a[3]),
        "HyperFramesTimeline.tl_lane_place" => lane_place(a[0], a[1]),
        "HyperFramesTimeline.tl_lane_next_end" => lane_next_end(a[0], a[1], a[2]),
        "HyperFramesTimeline.tl_lane_accepts" => lane_accepts(a[0], a[1]) as u64,
        "HyperFramesTimeline.tl_overlap" => intervals_overlap(a[0], a[1], a[2], a[3]) as u64,
        other => panic!("no engine function for {other}"),
    });
    assert_eq!(names.len(), 26);
}

#[test]
fn ticks_agree_with_the_time_crate() {
    assert_eq!(TICKS_PER_MS * 1000, crate::rt_core::time::TICKS_PER_SEC);
    assert_eq!(MAX_TIME_MS, 1 << 40);
    assert_eq!(ms_to_ticks(1500), 900_000);
    assert_eq!(ticks_to_ms(899_999), 1499);
}

#[test]
fn no_function_panics_for_extreme_arguments() {
    for a in EXTREMES {
        ms_to_ticks(a);
        ticks_to_ms(a);
        assert!(ref_depth_next(a) <= MAX_REF_DEPTH && ref_depth_left(a) <= MAX_REF_DEPTH);
        for b in EXTREMES {
            derive_end(a, b);
            derive_duration(a, b);
            split_left_duration(a, b);
            source_delta(a, b);
            for offset in [i64::MIN, i64::MIN + 1, -1, 0, 1, i64::MAX] {
                let exact = (a as i128 + offset as i128).clamp(0, MAX as i128);
                assert_eq!(resolve_ref_start(a, offset) as i128, exact);
            }
            for c in EXTREMES {
                let end = a as u128 + b as u128;
                assert_eq!(end_is_consistent(a, b, c), end == c as u128);
                let fits = a as u128 + 30 <= c as u128 && c as u128 + 30 <= end;
                assert_eq!(can_split(a, b, c), fits);
                assert_eq!(split_clip(a, b, c).is_some(), fits);
                let right = end.saturating_sub(c as u128).min(MAX as u128);
                assert_eq!(split_right_duration(a, b, c) as u128, right);
                assert_eq!(nested_active(c, a, b), a <= c && (c as u128) < end);
                lane_next_end(a, b, c);
                for d in EXTREMES {
                    let rate = ramp_rate_at(a, b, c, d);
                    assert!((MIN_RATE_MILLI..=MAX_RATE_MILLI).contains(&rate));
                    assert!(ramp_source_delta(a, b, c, d) as u128 <= 5 * d as u128);
                    assert!(source_time(a, b, c, d) <= d);
                    assert!(ramp_source_time(a, b, c, d, a, b) <= b);
                    assert!(nested_local_time(a, b, c, d, a) <= a);
                    assert!(cut_to_host_start(a, c) <= cut_to_host_end(a, b, c, d));
                    intervals_overlap(a, b, c, d);
                }
            }
        }
    }
}

#[test]
fn source_delta_is_exact_until_it_saturates() {
    for local in EXTREMES {
        for rate in [0, 100, 333, 1000, 1001, 5000, MAX] {
            let exact = local as u128 * rate.clamp(100, 5000) as u128 / 1000;
            assert_eq!(source_delta(local, rate) as u128, exact.min(MAX as u128));
        }
    }
}

#[test]
fn chain_resolves_signed_offsets() {
    let clips = [root(1000, 2000), after(0, 500, 1000), after(1, -5000, 700), after(2, -100, 50)];
    assert_eq!(resolve_ref_chain(&clips, 0), Some(1000));
    assert_eq!(resolve_ref_chain(&clips, 1), Some(3500));
    assert_eq!(resolve_ref_chain(&clips, 2), Some(0));
    assert_eq!(resolve_ref_chain(&clips, 3), Some(600));
    assert_eq!(resolve_ref_chain(&[root(-7, 1)], 0), Some(0));
    assert_eq!(resolve_ref_chain(&[root(i64::MIN, MAX), after(0, i64::MAX, MAX)], 1), Some(MAX));
}

#[test]
fn chain_refuses_cycles_and_bad_indices() {
    assert_eq!(resolve_ref_chain(&[], 0), None);
    assert_eq!(resolve_ref_chain(&[root(0, 1)], 1), None);
    assert_eq!(resolve_ref_chain(&[after(0, 0, 1)], 0), None);
    assert_eq!(resolve_ref_chain(&[after(1, 0, 1), after(0, 0, 1)], 0), None);
    assert_eq!(resolve_ref_chain(&[after(usize::MAX, 0, 1)], 0), None);
}

#[test]
fn chain_accepts_exactly_the_maximum_depth() {
    let mut clips = vec![root(5, 10)];
    for i in 0..70 {
        clips.push(after(i, 1, 10));
    }
    assert_eq!(resolve_ref_chain(&clips, 64), Some(5 + 64 * 11));
    assert_eq!(resolve_ref_chain(&clips, 65), None);
    assert_eq!(resolve_ref_chain(&clips, 70), None);
}

#[test]
fn split_parts_cover_the_clip() {
    let s = split_clip(1000, 60, 1030).unwrap();
    assert_eq!((s.left_start, s.left_duration, s.right_start, s.right_duration), (1000, 30, 1030, 30));
    for duration in 0..130 {
        for t in 0..160 {
            match split_clip(7, duration, t) {
                Some(s) => {
                    assert_eq!(s.left_duration + s.right_duration, duration);
                    assert!(s.left_duration >= 30 && s.right_duration >= 30);
                    assert_eq!(s.left_start + s.left_duration, s.right_start);
                    assert_eq!(s.right_start + s.right_duration, 7 + duration);
                }
                None => assert!(t < 37 || t + 30 > 7 + duration),
            }
        }
    }
}

#[test]
fn ramp_has_the_expected_shape() {
    assert_eq!(ramp_rate_at(1000, 3000, 2000, 1000), 2000);
    assert_eq!(ramp_source_delta(1000, 3000, 2000, 1000), 1500);
    assert_eq!(ramp_source_delta(1000, 3000, 2000, 2000), 4000);
    assert_eq!(ramp_source_delta(1000, 3000, 2000, 9000), 4000);
    assert_eq!(ramp_source_time(100, 1000, 3000, 2000, 3000, 50_000), 7100);
    assert_eq!(ramp_source_time(100, 1000, 3000, 2000, 3000, 6000), 6000);
    // No duration: a jump to the second rate.
    assert_eq!(ramp_rate_at(1000, 3000, 0, 0), 3000);
    assert_eq!(ramp_source_time(0, 1000, 3000, 0, 10, 1000), 30);
    // The largest ramp does not overflow.
    assert_eq!(ramp_source_delta(MAX, MAX, MAX_RAMP_MS, MAX), 5 * MAX_RAMP_MS);
}

#[test]
fn ramp_is_monotonic_and_a_flat_ramp_is_a_constant_rate() {
    for (r0, r1) in [(100, 5000), (5000, 100), (1000, 1000), (250, 333)] {
        for d in 1..40 {
            let mut last = 0;
            for t in 0..60 {
                let now = ramp_source_time(0, r0, r1, d, t, MAX);
                assert!(now >= last, "{r0} {r1} {d} {t}");
                last = now;
                if t <= d {
                    assert_eq!(ramp_source_delta(r0, r0, d, t), source_delta(t, r0));
                }
                // Also after the end of the ramp, where both parts have a remainder.
                assert_eq!(ramp_source_time(7, r1, r1, d, t, MAX), source_time(7, t, r1, MAX));
                let (a, b) = (r0 as u128, r1 as u128);
                let (dd, x, after) = (d as u128, t.min(d) as u128, t.saturating_sub(d) as u128);
                let area = x * (a * (2 * dd - x) + b * x) + after * b * 2 * dd;
                assert_eq!(now as u128, area / (2000 * dd), "{r0} {r1} {d} {t}");
            }
        }
    }
}

#[test]
fn nested_time_and_host_slots() {
    assert_eq!(nested_local_time(500, 1000, 200, 2000, 5000), 200);
    assert_eq!(nested_local_time(1500, 1000, 200, 2000, 5000), 1200);
    assert_eq!(nested_local_time(9000, 1000, 200, 2000, 5000), 5000);
    assert!(nested_active(1000, 1000, 1) && !nested_active(1001, 1000, 1));
    assert_eq!((cut_to_host_start(0, 10), cut_to_host_end(0, 50, 10, 40)), (10, 40));
    // A span outside its host is empty.
    assert_eq!((cut_to_host_start(60, 10), cut_to_host_end(60, 90, 10, 40)), (60, 60));
}

#[test]
fn packing_uses_the_first_free_lane() {
    let clips = [clip(0, 10), clip(5, 10), clip(10, 5), clip(12, 1), clip(15, 1)];
    let mut ends = [777; 3];
    let mut lanes = [9; 5];
    assert_eq!(pack_lanes(&clips, &mut ends, &mut lanes), Some(3));
    assert_eq!(lanes, [0, 1, 0, 2, 0]);
    assert_eq!(ends, [16, 15, 13]);
    assert!((0..3).all(|lane| lane_is_packed(&clips, &lanes, lane)));
    assert!(!lane_is_packed(&clips, &[0; 5], 0));
    assert!(!lane_is_packed(&clips, &[0; 4], 0));
}

#[test]
fn packing_refuses_bad_input() {
    let clips = [clip(0, 10), clip(5, 10)];
    assert_eq!(pack_lanes(&clips, &mut [0; 1], &mut [0; 2]), None);
    assert_eq!(pack_lanes(&clips, &mut [0; 2], &mut [0; 1]), None);
    assert_eq!(pack_lanes(&clips, &mut [], &mut [0; 2]), None);
    assert_eq!(pack_lanes(&[clip(5, 1), clip(4, 1)], &mut [0; 2], &mut [0; 2]), None);
    assert_eq!(pack_lanes(&[], &mut [], &mut []), Some(0));
    let mut lanes = [0; 2];
    assert_eq!(pack_lanes(&[clip(MAX, MAX), clip(MAX, 0)], &mut [0; 2], &mut lanes), Some(1));
}

#[test]
fn packed_clips_never_overlap_and_use_the_fewest_lanes() {
    // All sorted sets of 4 clips with small starts and durations.
    for code in 0..(3 * 4 * 3 * 4 * 3 * 4 * 3 * 4u64) {
        let (mut rest, mut start) = (code, 0);
        let clips: [ClipInterval; 4] = std::array::from_fn(|_| {
            start += rest % 3;
            let duration = rest / 3 % 4;
            rest /= 12;
            clip(start, duration)
        });
        let (mut ends, mut lanes) = ([0; 4], [0; 4]);
        let used = pack_lanes(&clips, &mut ends, &mut lanes).unwrap();
        assert!((0..used).all(|lane| lane_is_packed(&clips, &lanes, lane)));
        for i in 0..4 {
            assert!(lanes[i] < used);
            for j in 0..i {
                let (a, b) = (clips[j], clips[i]);
                let overlap =
                    intervals_overlap(a.start, a.start + a.duration, b.start, b.start + b.duration);
                assert!(lanes[i] != lanes[j] || !overlap);
            }
        }
        // Clips with a duration need exactly as many lanes as run at the same time.
        if clips.iter().all(|c| c.duration > 0) {
            let busy = |t| clips.iter().filter(|c| nested_active(t, c.start, c.duration)).count();
            assert_eq!(used, (0..16).map(busy).max().unwrap());
        }
    }
}
