import type { ClipAttributeWriter } from "./timing.ts";
import { HyperRattleError } from "./process.ts";

/** Attribute access to one element of an HTML string; edits touch only that attribute's bytes. */
export interface HtmlElementAttributes extends ClipAttributeWriter {
  readonly html: string;
}

interface Attribute {
  name: string;
  /** Includes the leading whitespace. */
  start: number;
  nameStart: number;
  /** Where the value with its quotes starts; undefined for an attribute without `=`. */
  valueStart: number | undefined;
  end: number;
  quote: string;
  raw: string;
}

// `<!-->`, `<!--->` and `--!>` also end a comment. `<!x>`, `<?x>` and `</?>` are comments up to the next `>`.
const MARKUP =
  /<!--(?:>|->|[\s\S]*?(?:--!?>|$))|<(?:[!?]|\/(?![A-Za-z]))[^>]*|<(\/?)([A-Za-z][^ \t\n\f\r/>]*)/g;
const ATTRIBUTE =
  /((?:[ \t\n\f\r]*\/)*[ \t\n\f\r]*)([^ \t\n\f\r/>][^ \t\n\f\r/>=]*)(?:([ \t\n\f\r]*=[ \t\n\f\r]*)(?:"([^"]*)"|'([^']*)'|(["'])|([^ \t\n\f\r>]*)))?/y;
const TAG_END = /[ \t\n\f\r/]*>/y;
// `noscript` is raw text because the page runs with scripting on.
const RAW_TEXT = /^(?:script|style|textarea|title|noscript|iframe|xmp|noembed|noframes|plaintext)$/i;
const INVALID_NAME = /^$|[\s"'<>/=\x00-\x1f\x7f]/;

// Code points 160 to 255 in order. These are exactly the names that HTML also accepts without `;`.
const LATIN1 = (
  "nbsp iexcl cent pound curren yen brvbar sect uml copy ordf laquo not shy reg macr " +
  "deg plusmn sup2 sup3 acute micro para middot cedil sup1 ordm raquo frac14 frac12 frac34 iquest " +
  "Agrave Aacute Acirc Atilde Auml Aring AElig Ccedil Egrave Eacute Ecirc Euml Igrave Iacute Icirc Iuml " +
  "ETH Ntilde Ograve Oacute Ocirc Otilde Ouml times Oslash Ugrave Uacute Ucirc Uuml Yacute THORN szlig " +
  "agrave aacute acirc atilde auml aring aelig ccedil egrave eacute ecirc euml igrave iacute icirc iuml " +
  "eth ntilde ograve oacute ocirc otilde ouml divide oslash ugrave uacute ucirc uuml yacute thorn yuml"
).split(" ");
const NAMES = new Map<string, string>([
  ...LATIN1.map((name, i): [string, string] => [name, String.fromCharCode(160 + i)]),
  ["amp", "&"],
  ["AMP", "&"],
  ["lt", "<"],
  ["LT", "<"],
  ["gt", ">"],
  ["GT", ">"],
  ["quot", '"'],
  ["QUOT", '"'],
  ["COPY", "©"],
  ["REG", "®"],
]);
const NAMES_WITH_SEMICOLON = new Map([
  ["apos", "'"],
  ["ndash", "–"],
  ["mdash", "—"],
  ["lsquo", "‘"],
  ["rsquo", "’"],
  ["ldquo", "“"],
  ["rdquo", "”"],
  ["bull", "•"],
  ["hellip", "…"],
  ["trade", "™"],
  ["euro", "€"],
]);
const REFERENCE = /&(?:#[xX][0-9a-fA-F]+|#[0-9]+|[A-Za-z][A-Za-z0-9]*);?/g;

function decodeReference(reference: string, next: string | undefined): string {
  const closed = reference.endsWith(";");
  const body = reference.slice(1, closed ? -1 : undefined);
  if (body[0] !== "#") {
    // In attributes `&copy=` is text, so that query strings work.
    const text = closed || next !== "=" ? NAMES.get(body) : undefined;
    return text ?? (closed ? NAMES_WITH_SEMICOLON.get(body) : undefined) ?? reference;
  }
  const code = /x/i.test(body) ? parseInt(body.slice(2), 16) : Number(body.slice(1));
  if (code >= 0x80 && code <= 0x9f) return new TextDecoder("windows-1252").decode(Uint8Array.of(code));
  const valid = code > 0 && code <= 0x10ffff && !(code >= 0xd800 && code <= 0xdfff);
  return valid ? String.fromCodePoint(code) : "\ufffd";
}

function decode(raw: string): string {
  return raw.replace(REFERENCE, (match, at: number) => decodeReference(match, raw[at + match.length]));
}

/**
 * Escapes `value`, but writes what the old value spelled as a reference in the same way again.
 * That also keeps names this file does not know, which `decode` returns as they are.
 */
function encode(value: string, quote: string, oldRaw: string): string {
  const spellings = new Map<string, string>();
  for (const { 0: reference, index } of oldRaw.matchAll(REFERENCE)) {
    const text = decodeReference(reference, oldRaw[index + reference.length]);
    const closed = reference.endsWith(";");
    if (closed || text !== reference) spellings.set(text, closed ? reference : `${reference};`);
  }
  return value.replace(/&[A-Za-z][A-Za-z0-9]*;|[\s\S]/gu, (token) => {
    const spelling = spellings.get(token);
    if (spelling) return spelling;
    if (token === quote) return quote === '"' ? "&quot;" : "&#39;";
    return token.replace("&", "&amp;");
  });
}

/** The attributes and end of the tag whose name ends at `from`; undefined if the tag never ends. */
function readTag(html: string, from: number): { attributes: Attribute[]; end: number } | undefined {
  const attributes: Attribute[] = [];
  let at = from;
  for (;;) {
    TAG_END.lastIndex = at;
    if (TAG_END.test(html)) return { attributes, end: TAG_END.lastIndex };
    ATTRIBUTE.lastIndex = at;
    const m = ATTRIBUTE.exec(html);
    if (!m || m[6]) return undefined;
    const [, gap = "", name = "", equals] = m;
    at = ATTRIBUTE.lastIndex;
    const nameStart = m.index + gap.length;
    attributes.push({
      name: name.toLowerCase(),
      start: m.index + gap.lastIndexOf("/") + 1,
      nameStart,
      valueStart: equals === undefined ? undefined : nameStart + name.length + equals.length,
      end: at,
      quote: m[4] !== undefined ? '"' : m[5] !== undefined ? "'" : "",
      raw: m[4] ?? m[5] ?? m[7] ?? "",
    });
  }
}

function findAttributes(html: string, id: string): Attribute[] | undefined {
  MARKUP.lastIndex = 0;
  for (let m = MARKUP.exec(html); m; m = MARKUP.exec(html)) {
    const name = m[2];
    if (!name) continue;
    const tag = readTag(html, MARKUP.lastIndex);
    if (!tag) return undefined;
    MARKUP.lastIndex = tag.end;
    if (m[1]) continue;
    const own = tag.attributes.find((a) => a.name === "id");
    if (own && decode(own.raw) === id) return tag.attributes;
    if (RAW_TEXT.test(name)) {
      if (name.toLowerCase() === "plaintext") return undefined;
      const close = new RegExp(`</${name}(?=[ \\t\\n\\f\\r/>])`, "gi");
      close.lastIndex = tag.end;
      const end = close.exec(html);
      if (!end) return undefined;
      MARKUP.lastIndex = end.index;
    }
  }
  return undefined;
}

export function elementAttributes(source: string, elementId: string): HtmlElementAttributes {
  let html = source;
  const locate = () => {
    const attributes = findAttributes(html, elementId);
    if (!attributes) throw new HyperRattleError("element-not-found", `no element with id "${elementId}"`);
    return attributes;
  };
  locate();
  const find = (name: string) => locate().find((a) => a.name === name.toLowerCase());
  const splice = (from: number, to: number, text: string) => {
    html = html.slice(0, from) + text + html.slice(to);
  };
  return {
    get html() {
      return html;
    },
    getAttribute(name) {
      const found = find(name);
      return found ? decode(found.raw) : null;
    },
    setAttribute(name, value) {
      if (INVALID_NAME.test(name)) {
        throw new HyperRattleError("invalid-attribute-name", `${JSON.stringify(name)} is not a valid attribute name`);
      }
      const old = find(name);
      if (!old) {
        const last = locate().at(-1);
        if (!last) return;
        // After an attribute that ends in `=`, the new one would become its value.
        const open = last.valueStart !== undefined && last.quote === "" && last.raw === "";
        const at = open ? last.start : last.end;
        return splice(at, at, ` ${name}="${encode(value, '"', "")}"`);
      }
      if (decode(old.raw) === value) return;
      const quote = old.quote || '"';
      const text = `${quote}${encode(value, quote, old.raw)}${quote}`;
      if (old.valueStart === undefined) splice(old.end, old.end, `=${text}`);
      else splice(old.valueStart, old.end, text);
    },
    removeAttribute(name) {
      // Duplicates would resurface after removing only the first one.
      for (let old = find(name); old; old = find(name)) {
        // `a=1 b="2"c` and `a=1 b="2"/>` need the space that separates `b` from `a`.
        const spaced = /[ \t\n\f\r>]/.test(html.charAt(old.end));
        splice(spaced ? old.start : old.nameStart, old.end, "");
      }
    },
  };
}
