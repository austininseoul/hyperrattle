// AUTO-GENERATED from crates/hf_html_patch (.rt) by tools/rattle_to_rust.py
#![allow(dead_code, unused_imports, unused_variables, unused_mut, unused_assignments, unreachable_patterns, clippy::all)]


/// Byte-span patching of HTML documents (L0). Spans are half-open `[start, end)`.
/// Follows the attribute spans of HyperFrames `htmlAttributeSpans.ts`.

/// Largest document and replacement length for which the arithmetic is exact.
pub const MAX_DOC_LEN: u64 = 1 << 40;

/// Replaces the bytes `[start, end)` of the old document by `replacement_len` bytes.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Patch {
    pub start: u64,
    pub end: u64,
    pub replacement_len: u64,
}

pub fn span_valid(start: u64, end: u64, doc_len: u64) -> bool {
    start <= end && end <= doc_len
}

pub fn span_len(start: u64, end: u64) -> u64
{
    end.saturating_sub(start)
}

pub fn spans_disjoint(a_start: u64, a_end: u64, b_start: u64, b_end: u64) -> bool {
    a_end <= b_start || b_end <= a_start
}

pub fn span_contains(start: u64, end: u64, offset: u64) -> bool {
    start <= offset && offset < end
}

pub fn patched_len(old_len: u64, start: u64, end: u64, replacement_len: u64) -> u64
{
    old_len.saturating_sub(span_len(start, end)).saturating_add(replacement_len)
}

pub fn patched_total(old_len: u64, deleted: u64, inserted: u64) -> u64
{
    old_len.saturating_sub(deleted).saturating_add(inserted)
}

/// New position of `offset` after one patch. An offset at or behind `end` moves with the
/// tail, so an insertion at the offset moves it right. An offset inside the span stays inside
/// the replacement. An invalid span changes nothing.
pub fn remap_offset(offset: u64, start: u64, end: u64, replacement_len: u64) -> u64 {
    if end < start || offset < start {
        offset
    } else if offset >= end {
        (offset - (end - start)).saturating_add(replacement_len)
    } else {
        let inside = offset - start;
        let kept = if inside < replacement_len { inside } else { replacement_len };
        start + kept
    }
}

/// Every patch is valid, and the patches are sorted and do not overlap.
pub fn patches_valid(patches: &[Patch], doc_len: u64) -> bool {
    let mut previous: u64 = 0;
    let mut i: usize = 0;
    while i < patches.len() {
        let p = patches[i];
        if p.start < previous || !span_valid(p.start, p.end, doc_len) {
            return false;
        }
        previous = p.end;
        i += 1;
    }
    true
}

pub fn deleted_total(patches: &[Patch]) -> u64 {
    let mut total: u64 = 0;
    let mut i: usize = 0;
    while i < patches.len() {
        total = total.saturating_add(span_len(patches[i].start, patches[i].end));
        i += 1;
    }
    total
}

pub fn inserted_total(patches: &[Patch]) -> u64 {
    let mut total: u64 = 0;
    let mut i: usize = 0;
    while i < patches.len() {
        total = total.saturating_add(patches[i].replacement_len);
        i += 1;
    }
    total
}

/// Length of the new document, `None` for invalid patches or if it does not fit in `u64`.
pub fn patches_new_len(patches: &[Patch], old_len: u64) -> Option<u64> {
    if !patches_valid(patches, old_len) {
        return None;
    }
    let mut total: u64 = old_len.saturating_sub(deleted_total(patches));
    let mut i: usize = 0;
    while i < patches.len() {
        let r = patches[i].replacement_len;
        if r > u64::MAX - total {
            return None;
        }
        total += r;
        i += 1;
    }
    Some(total)
}

/// Maps an offset of the old document through all patches, from the last to the first.
/// Exact while the document and the inserted total are at most `MAX_DOC_LEN`; above, it saturates.
pub fn remap_through(patches: &[Patch], offset: u64, doc_len: u64) -> Option<u64> {
    if offset > doc_len || !patches_valid(patches, doc_len) {
        return None;
    }
    let mut at: u64 = offset;
    let mut i: usize = patches.len();
    while i > 0 {
        i -= 1;
        let p = patches[i];
        at = remap_offset(at, p.start, p.end, p.replacement_len);
    }
    Some(at)
}

/// Writes the patched document to `out` and returns its length. `replacements` holds the
/// replacement bytes of all patches in patch order. `out` is untouched on `None`.
pub fn apply_patches(doc: &[u8], patches: &[Patch], replacements: &[u8], out: &mut [u8]) -> Option<usize> {
    let new_len = match patches_new_len(patches, doc.len() as u64) {
        Some(n) => n,
        None => return None,
    };
    if inserted_total(patches) != replacements.len() as u64 || new_len > out.len() as u64 {
        return None;
    }
    let mut read: usize = 0;
    let mut used: usize = 0;
    let mut written: usize = 0;
    let mut i: usize = 0;
    while i < patches.len() {
        let p = patches[i];
        written = copy_at(out, written, doc, read, p.start as usize);
        let next = used + p.replacement_len as usize;
        written = copy_at(out, written, replacements, used, next);
        used = next;
        read = p.end as usize;
        i += 1;
    }
    Some(copy_at(out, written, doc, read, doc.len()))
}

/// Copies `src[from..to]` to `out` at `at` and returns the position behind the copy.
fn copy_at(out: &mut [u8], at: usize, src: &[u8], from: usize, to: usize) -> usize {
    let mut w: usize = at;
    let mut r: usize = from;
    while r < to && r < src.len() && w < out.len() {
        out[w] = src[r];
        w += 1;
        r += 1;
    }
    w
}

/// The patch of the new document that puts the old span length back.
pub fn inverse_patch(p: Patch) -> Patch {
    Patch {
        start: p.start,
        end: p.start.saturating_add(p.replacement_len),
        replacement_len: span_len(p.start, p.end),
    }
}

pub fn is_length_preserving(p: Patch) -> bool {
    p.replacement_len == span_len(p.start, p.end)
}

#[cfg(test)]
mod tests;
