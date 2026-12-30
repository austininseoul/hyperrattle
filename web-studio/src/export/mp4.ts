// A small MP4 writer: one H.264 track and at most one AAC or Opus track, index first so the file starts at once on the web.

export interface Packet { data: Uint8Array; duration: number; key: boolean }
export interface VideoTrack { width: number; height: number; timescale: number; avcC: Uint8Array; packets: Packet[] }
export interface AudioTrack { codec: "aac" | "opus"; rate: number; channels: number; config: Uint8Array; packets: Packet[] }
type Part = number[] | Uint8Array;

const u16 = (n: number) => [(n >> 8) & 255, n & 255];
const u32 = (n: number) => [(n >>> 24) & 255, (n >>> 16) & 255, (n >>> 8) & 255, n & 255];
const text = (s: string) => [...s].map((c) => c.charCodeAt(0));
const zeros = (n: number) => new Uint8Array(n);
function join(parts: Part[]): Uint8Array<ArrayBuffer> {
  const out = new Uint8Array(parts.reduce((n, p) => n + p.length, 0));
  let at = 0;
  for (const p of parts) { out.set(p, at); at += p.length; }
  return out;
}
const box = (type: string, ...parts: Part[]): Uint8Array => { const body = join(parts); return join([u32(body.length + 8), text(type), body]); };
const full = (type: string, version: number, flags: number, ...parts: Part[]): Uint8Array => box(type, [version, ...u32(flags).slice(1)], ...parts);
const MATRIX = [0x10000, 0, 0, 0, 0x10000, 0, 0, 0, 0x40000000].flatMap(u32);
const MOVIE = 1000;

/** Equal neighbours as `[count, value]`. */
function runs(values: number[]): [number, number][] {
  const out: [number, number][] = [];
  for (const v of values) { const last = out.at(-1); if (last?.[1] === v) last[0]++; else out.push([1, v]); }
  return out;
}
/** MPEG-4 descriptor with a one-byte length; everything here is short. */
const descriptor = (tag: number, ...parts: Part[]): Uint8Array => { const body = join(parts); return join([[tag, body.length], body]); };

function videoEntry(v: VideoTrack): Uint8Array {
  return box("avc1", zeros(6), u16(1), zeros(16), u16(v.width), u16(v.height), u32(0x480000), u32(0x480000), u32(0), u16(1), zeros(32), u16(24), u16(0xffff),
    box("avcC", v.avcC), box("colr", text("nclx"), u16(1), u16(1), u16(1), [0]));
}
function audioEntry(a: AudioTrack): Uint8Array {
  const head = [...zeros(6), ...u16(1), ...zeros(8), ...u16(a.channels), ...u16(16), ...u32(0), ...u32(a.rate * 65536)];
  if (a.codec === "opus") {
    // OpusHead without its magic, with the numbers turned to big endian.
    const d = new DataView(a.config.buffer, a.config.byteOffset, a.config.byteLength);
    return box("Opus", head, box("dOps", [0, a.channels], u16(d.getUint16(10, true)), u32(d.getUint32(12, true)), u16(d.getUint16(16, true)), [0]));
  }
  return box("mp4a", head, full("esds", 0, 0, descriptor(3, u16(0), [0],
    descriptor(4, [0x40, 0x15, 0, 0, 0], u32(256000), u32(192000), descriptor(5, a.config)), descriptor(6, [2]))));
}

interface Laid { id: number; kind: "vide" | "soun"; timescale: number; packets: Packet[]; entry: Uint8Array; media: Uint8Array; width: number; height: number; chunks: { count: number; at: number }[] }

function track(t: Laid, base: number): Uint8Array {
  const length = t.packets.reduce((n, p) => n + p.duration, 0), movie = Math.round((length / t.timescale) * MOVIE);
  const stsc: number[][] = [];
  t.chunks.forEach((c, i) => { if (t.chunks[i - 1]?.count !== c.count) stsc.push([i + 1, c.count, 1]); });
  const keys = t.packets.flatMap((p, i) => (p.key ? [i + 1] : [])), stts = runs(t.packets.map((p) => p.duration));
  const stbl = box("stbl", full("stsd", 0, 0, u32(1), t.entry), full("stts", 0, 0, u32(stts.length), stts.flatMap(([n, d]) => [...u32(n), ...u32(d)])),
    ...(t.kind === "vide" ? [full("stss", 0, 0, u32(keys.length), keys.flatMap(u32))] : []),
    full("stsc", 0, 0, u32(stsc.length), stsc.flat().flatMap(u32)), full("stsz", 0, 0, u32(0), u32(t.packets.length), t.packets.flatMap((p) => u32(p.data.length))),
    full("stco", 0, 0, u32(t.chunks.length), t.chunks.flatMap((c) => u32(base + c.at))));
  return box("trak",
    full("tkhd", 0, 3, u32(0), u32(0), u32(t.id), u32(0), u32(movie), zeros(8), u16(0), u16(t.kind === "soun" ? 1 : 0), u16(t.kind === "soun" ? 0x100 : 0), u16(0), MATRIX, u32(t.width * 65536), u32(t.height * 65536)),
    box("mdia", full("mdhd", 0, 0, u32(0), u32(0), u32(t.timescale), u32(length), u16(0x55c4), u16(0)),
      full("hdlr", 0, 0, u32(0), text(t.kind), zeros(12), text("HyperRattle\0")),
      box("minf", t.media, box("dinf", full("dref", 0, 0, u32(1), full("url ", 0, 1))), stbl)));
}

export function mp4(video: VideoTrack, audio: AudioTrack | null): Uint8Array<ArrayBuffer> {
  const tracks: Laid[] = [{ id: 1, kind: "vide", timescale: video.timescale, packets: video.packets, entry: videoEntry(video), media: full("vmhd", 0, 1, zeros(8)), width: video.width, height: video.height, chunks: [] }];
  if (audio?.packets.length) tracks.push({ id: 2, kind: "soun", timescale: audio.rate, packets: audio.packets, entry: audioEntry(audio), media: full("smhd", 0, 0, zeros(4)), width: 0, height: 0, chunks: [] });
  // Half a second of picture, half a second of sound, and so on: players read both without jumping.
  const data: Uint8Array[] = [], next = tracks.map(() => ({ i: 0, t: 0 }));
  let at = 0;
  for (let until = 0.5; tracks.some((t, k) => next[k]!.i < t.packets.length); until += 0.5) {
    tracks.forEach((t, k) => {
      const n = next[k]!, chunk = { count: 0, at };
      while (n.i < t.packets.length && n.t / t.timescale < until) {
        const p = t.packets[n.i++]!;
        data.push(p.data);
        at += p.data.length;
        n.t += p.duration;
        chunk.count++;
      }
      if (chunk.count) t.chunks.push(chunk);
    });
  }
  const ftyp = box("ftyp", text("isom"), u32(512), text("isomiso2avc1mp41"));
  const length = Math.max(...tracks.map((t) => Math.round((t.packets.reduce((n, p) => n + p.duration, 0) / t.timescale) * MOVIE)));
  const moov = (base: number) => box("moov", full("mvhd", 0, 0, u32(0), u32(0), u32(MOVIE), u32(length), u32(0x10000), u16(0x100), zeros(10), MATRIX, zeros(24), u32(3)), ...tracks.map((t) => track(t, base)));
  // Offsets have a fixed size, so the index is as long with the right numbers as with zeros.
  const head = ftyp.length + moov(0).length + 8;
  return join([ftyp, moov(head), u32(at + 8), text("mdat"), ...data]);
}
