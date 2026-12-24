// AUTO-GENERATED from crates/hf_html_patch/tests by tools/rattle_to_rust.py

use super::*;

const fn patch(start: u64, end: u64, replacement_len: u64) -> Patch {
    Patch { start, end, replacement_len }
}

#[test]
fn matches_antt_vectors() {
    let names = crate::rt_core::antt_vectors::check("HyperFramesPatch", |name, a| match name {
        "HyperFramesPatch.hp_span_valid" => span_valid(a[0], a[1], a[2]) as u64,
        "HyperFramesPatch.hp_span_len" => span_len(a[0], a[1]),
        "HyperFramesPatch.hp_disjoint" => spans_disjoint(a[0], a[1], a[2], a[3]) as u64,
        "HyperFramesPatch.hp_contains" => span_contains(a[0], a[1], a[2]) as u64,
        "HyperFramesPatch.hp_patched_len" => patched_len(a[0], a[1], a[2], a[3]),
        "HyperFramesPatch.hp_patched_total" => patched_total(a[0], a[1], a[2]),
        "HyperFramesPatch.hp_remap" => remap_offset(a[0], a[1], a[2], a[3]),
        "HyperFramesPatch.hp_inv_end" => inverse_patch(patch(a[0], a[0], a[1])).end,
        "HyperFramesPatch.hp_len_preserving" => is_length_preserving(patch(a[0], a[1], a[2])) as u64,
        other => panic!("no engine function for {other}"),
    });
    assert_eq!(names.len(), 9);
}

#[test]
fn extreme_arguments_do_not_overflow() {
    let m = u64::MAX;
    assert_eq!(span_len(m, 0), 0);
    assert_eq!(patched_len(m, 0, 0, m), m);
    assert_eq!(patched_total(0, m, m), m);
    assert_eq!(remap_offset(m, 0, 0, m), m);
    assert_eq!(remap_offset(5, 9, 3, 7), 5);
    assert_eq!(remap_offset(m, 1, m, m), m);
    assert_eq!(inverse_patch(patch(m, 0, m)).end, m);
    let huge = [patch(0, 0, m), patch(0, 0, m)];
    assert_eq!(deleted_total(&huge), 0);
    assert_eq!(inserted_total(&huge), m);
    assert_eq!(patches_new_len(&huge, 0), None);
    assert_eq!(remap_through(&[], m, m), Some(m));
    assert_eq!(remap_through(&[], 2, 1), None);
}

#[test]
fn invalid_input_leaves_out_untouched() {
    let doc = b"abcdef";
    let mut out = [7u8; 8];
    assert!(!patches_valid(&[patch(0, 3, 0), patch(2, 4, 0)], 6));
    assert!(!patches_valid(&[patch(3, 2, 0)], 6));
    assert!(!patches_valid(&[patch(0, 7, 0)], 6));
    assert_eq!(apply_patches(doc, &[patch(0, 7, 0)], b"", &mut out), None);
    assert_eq!(apply_patches(doc, &[patch(0, 1, 2)], b"x", &mut out), None);
    assert_eq!(apply_patches(doc, &[patch(0, 0, 3)], b"xyz", &mut out), None);
    assert_eq!(out, [7u8; 8]);
}

/// Every single patch and every sorted pair on a short document.
#[test]
fn apply_and_remap_match_naive_splice() {
    let doc: [u8; 5] = [1, 2, 3, 4, 5];
    let n = doc.len() as u64;
    let mut spans = Vec::new();
    for start in 0..=n {
        for end in start..=n {
            for r in 0..4 {
                spans.push(patch(start, end, r));
            }
        }
    }
    let mut lists: Vec<Vec<Patch>> = vec![Vec::new()];
    for &a in &spans {
        lists.push(vec![a]);
        for &b in spans.iter().filter(|b| b.start >= a.end) {
            lists.push(vec![a, b]);
        }
    }
    for list in lists {
        let total = inserted_total(&list) as usize;
        let replacements: Vec<u8> = (0..total).map(|i| 100 + i as u8).collect();
        let mut naive = doc.to_vec();
        let mut used = total;
        for p in list.iter().rev() {
            let r = p.replacement_len as usize;
            used -= r;
            naive.splice(p.start as usize..p.end as usize, replacements[used..used + r].iter().copied());
        }
        let mut out = [0u8; 16];
        let len = apply_patches(&doc, &list, &replacements, &mut out).unwrap();
        assert_eq!(&out[..len], &naive[..]);
        assert_eq!(patches_new_len(&list, n), Some(len as u64));
        assert_eq!(patched_total(n, deleted_total(&list), total as u64), len as u64);
        assert_eq!(remap_through(&list, n, n), Some(len as u64));
        for (i, &byte) in doc.iter().enumerate() {
            let replaced = list.iter().any(|p| span_contains(p.start, p.end, i as u64));
            if !replaced {
                let at = remap_through(&list, i as u64, n).unwrap();
                assert_eq!(out[at as usize], byte);
            }
        }
    }
}
