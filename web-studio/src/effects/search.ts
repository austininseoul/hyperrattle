/** Fuzzy score of one term against one lowercase string; null when its letters do not appear in order. */
function one(term: string, text: string): number | null {
  const at = text.indexOf(term);
  if (at >= 0) return 1000 - at * 2 - text.length + (at === 0 || /[\s._-]/.test(text[at - 1]!) ? 200 : 0);
  let pos = -1, gaps = 0;
  for (const c of term) {
    const next = text.indexOf(c, pos + 1);
    if (next < 0) return null;
    if (pos >= 0) gaps += next - pos - 1;
    pos = next;
  }
  // Letters scattered across the whole string are noise, not a match.
  return gaps > term.length * 3 ? null : 300 - gaps * 10 - text.length;
}

/** Every space-separated term must match some field; earlier fields weigh more. */
export function score(query: string, fields: string[]): number | null {
  let total = 0;
  for (const term of query.toLowerCase().split(/\s+/).filter(Boolean)) {
    let best: number | null = null;
    fields.forEach((f, i) => {
      const s = one(term, f.toLowerCase());
      if (s !== null && (best === null || s - i * 100 > best)) best = s - i * 100;
    });
    if (best === null) return null;
    total += best;
  }
  return total;
}
