export type TokenClass = "tag" | "attr" | "str" | "com" | "num" | "kw" | "punct";
/** Sorted, non-overlapping; offsets are UTF-16 indices. Unlisted text is plain. */
export interface Token { from: number; to: number; cls: TokenClass }

const CSS = /(\/\*[\s\S]*?(?:\*\/|$))|("(?:\\.|[^"\\\n])*"?|'(?:\\.|[^'\\\n])*'?)|(@[\w-]+)|(#[0-9a-fA-F]{3,8}\b|-?(?:\d*\.)?\d+(?:%|[a-z]+)?)|([{}])|(--[\w-]+|[A-Za-z_][\w-]*)|([:;,])/g;
const JS = /(\/\/.*|\/\*[\s\S]*?(?:\*\/|$))|("(?:\\.|[^"\\\n])*"?|'(?:\\.|[^'\\\n])*'?|`(?:\\[\s\S]|[^`\\])*`?)|\b(const|let|var|function|return|if|else|for|while|of|in|new|class|import|export|from|await|async|this|true|false|null|undefined|typeof|try|catch|throw)\b|([A-Za-z_$][\w$]*)|((?:\d*\.)?\d+)|([{}()[\];,.])/g;

export function tokenize(src: string): Token[] {
  const out: Token[] = [];
  const push = (from: number, to: number, cls: TokenClass) => { if (to > from) out.push({ from, to, cls }); };
  let i = 0;
  const eat = (re: RegExp): string | null => {
    re.lastIndex = i;
    const m = re.exec(src);
    if (m) i += m[0].length;
    return m ? m[0] : null;
  };

  const css = (from: number, to: number) => {
    const part = src.slice(from, to);
    let depth = 0;
    for (const m of part.matchAll(CSS)) {
      const a = from + m.index, b = a + m[0].length;
      if (m[1]) push(a, b, "com");
      else if (m[2]) push(a, b, "str");
      else if (m[3]) push(a, b, "kw");
      else if (m[4]) push(a, b, depth > 0 || !m[4].startsWith("#") ? "num" : "tag");
      else if (m[5]) { depth += m[5] === "{" ? 1 : -1; push(a, b, "punct"); }
      else if (m[6]) {
        if (depth <= 0) push(a, b, "tag");
        else if (/^\s*:/.test(part.slice(b - from, b - from + 40))) push(a, b, "attr");
      } else push(a, b, "punct");
    }
  };
  const js = (from: number, to: number) => {
    for (const m of src.slice(from, to).matchAll(JS)) {
      if (m[4]) continue;
      const a = from + m.index;
      push(a, a + m[0].length, m[1] ? "com" : m[2] ? "str" : m[3] ? "kw" : m[5] ? "num" : "punct");
    }
  };

  while (i < src.length) {
    const lt = src.indexOf("<", i);
    if (lt < 0) break;
    i = lt;
    if (src.startsWith("<!--", i)) {
      const end = src.indexOf("-->", i + 4);
      i = end < 0 ? src.length : end + 3;
      push(lt, i, "com");
      continue;
    }
    const open = eat(/<[/!]?[A-Za-z][\w:-]*/y);
    if (!open) { i++; continue; }
    push(lt, i, "tag");
    while (i < src.length) {
      eat(/\s+/y);
      const at = i;
      if (eat(/\/?>/y)) { push(at, i, "tag"); break; }
      if (src[i] === "<") break;
      if (eat(/"[^"]*"?|'[^']*'?/y)) push(at, i, "str");
      else if (eat(/=/y)) {
        push(at, i, "punct");
        eat(/\s*/y);
        const v = i;
        if (eat(/"[^"]*"?|'[^']*'?|[^\s>]+/y)) push(v, i, "str");
      } else if (eat(/[^\s=>/"'<]+/y)) push(at, i, "attr");
      else i++;
    }
    const raw = /^<(style|script)$/i.exec(open)?.[1]?.toLowerCase();
    if (raw) {
      const close = new RegExp(`</${raw}`, "ig");
      close.lastIndex = i;
      const end = close.exec(src)?.index ?? src.length;
      (raw === "style" ? css : js)(i, end);
      i = end;
    }
  }
  return out;
}
