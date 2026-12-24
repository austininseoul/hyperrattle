import type { ClipAttributeWriter } from "./timing.ts";
import { HyperRattleError } from "./process.ts";

/** Attribute access to one element of an HTML string; edits touch only that attribute's bytes. */
export interface HtmlElementAttributes extends ClipAttributeWriter {
  readonly html: string;
}

interface Attribute {
  name: string;
  /** Includes the leading whitespace, so that removal leaves no gap. */
  start: number;
  end: number;
  value: string;
}

// Comments and raw-text elements are consumed whole so that markup inside them is never matched.
const TOKEN =
  /<!--[\s\S]*?(?:-->|$)|<(script|style|textarea|title)(?=[\s/>])((?:[^>"']|"[^"]*"|'[^']*')*)>[\s\S]*?(?:<\/\1\s*>|$)|<([A-Za-z][^\s/>]*)((?:[^>"']|"[^"]*"|'[^']*')*)>/gi;
const ATTRIBUTE = /[\s/]*([^\s/>"'=][^\s/>=]*)(?:\s*=\s*(?:"([^"]*)"|'([^']*)'|([^\s>]+)))?/y;
const ENTITIES: Record<string, string> = { amp: "&", lt: "<", gt: ">", quot: '"', apos: "'" };

function decode(value: string): string {
  return value.replace(/&(#x[0-9a-f]+|#\d+|amp|lt|gt|quot|apos);/gi, (match, body: string) => {
    if (body[0] !== "#") return ENTITIES[body.toLowerCase()] ?? match;
    const code = /x/i.test(body) ? parseInt(body.slice(2), 16) : Number(body.slice(1));
    return code <= 0x10ffff ? String.fromCodePoint(code) : match;
  });
}

function attributesAt(html: string, from: number, to: number): Attribute[] {
  const source = html.slice(0, to);
  const found: Attribute[] = [];
  ATTRIBUTE.lastIndex = from;
  for (let m = ATTRIBUTE.exec(source); m; m = ATTRIBUTE.exec(source)) {
    found.push({
      name: (m[1] ?? "").toLowerCase(),
      start: m.index,
      end: ATTRIBUTE.lastIndex,
      value: decode(m[2] ?? m[3] ?? m[4] ?? ""),
    });
  }
  return found;
}

function findTag(html: string, id: string): { attributesStart: number; attributes: Attribute[] } | undefined {
  for (const m of html.matchAll(TOKEN)) {
    const name = m[1] ?? m[3];
    if (!name) continue;
    const attributesStart = m.index + 1 + name.length;
    const attributes = attributesAt(html, attributesStart, attributesStart + (m[2] ?? m[4] ?? "").length);
    if (attributes.find((a) => a.name === "id")?.value === id) return { attributesStart, attributes };
  }
  return undefined;
}

export function elementAttributes(source: string, elementId: string): HtmlElementAttributes {
  let html = source;
  const locate = () => {
    const tag = findTag(html, elementId);
    if (!tag) throw new HyperRattleError("element-not-found", `no element with id "${elementId}"`);
    return tag;
  };
  locate();
  const find = (name: string) => locate().attributes.find((a) => a.name === name.toLowerCase());
  return {
    get html() {
      return html;
    },
    getAttribute: (name) => find(name)?.value ?? null,
    setAttribute(name, value) {
      const { attributes, attributesStart } = locate();
      const old = attributes.find((a) => a.name === name.toLowerCase());
      if (old?.value === value) return;
      const escaped = value.replaceAll("&", "&amp;");
      if (!old) {
        const at = attributes.at(-1)?.end ?? attributesStart;
        html = `${html.slice(0, at)} ${name}="${escaped.replaceAll('"', "&quot;")}"${html.slice(at)}`;
        return;
      }
      const text = html.slice(old.start, old.end);
      const [, head = text, quote] = /^([^=]*=\s*)(["'])?/.exec(text) ?? [];
      const mark = quote ?? '"';
      const body = escaped.replaceAll(mark, mark === '"' ? "&quot;" : "&#39;");
      const separator = head === text ? "=" : "";
      html = `${html.slice(0, old.start)}${head}${separator}${mark}${body}${mark}${html.slice(old.end)}`;
    },
    removeAttribute(name) {
      // Duplicates would resurface after removing only the first one.
      for (let old = find(name); old; old = find(name)) html = html.slice(0, old.start) + html.slice(old.end);
    },
  };
}
