// MP4 with the sound mix and moving video clips. The engine's own exporter writes pictures only and sees one frame of a video.
import { audible, mixdown } from "../core/sound";
import type { ExportRequest, ExportResult, Frame, HfDocument, RenderRequest } from "../core/types";
import { mp4, type AudioTrack, type Packet } from "./mp4";

const RATE = 48000;
const bytesOf = (c: EncodedVideoChunk | EncodedAudioChunk): Uint8Array => { const b = new Uint8Array(c.byteLength); c.copyTo(b); return b; };
const copy = (d: AllowSharedBufferSource): Uint8Array => (ArrayBuffer.isView(d) ? new Uint8Array(d.buffer, d.byteOffset, d.byteLength).slice() : new Uint8Array(d).slice());

/** True when the engine's exporter would lose something of this composition. */
export const needsMovie = (doc: HfDocument): boolean => typeof VideoEncoder !== "undefined" && (audible(doc).length > 0 || doc.elements.some((e) => e.kind === "video"));

function videoConfig(width: number, height: number, fps: number): VideoEncoderConfig {
  const big = width * height > 1920 * 1088 || fps > 30.5;
  return { codec: big ? "avc1.640033" : "avc1.640028", width, height, framerate: fps, bitrate: Math.round(Math.min(60e6, Math.max(1e6, width * height * fps * 0.16))), avc: { format: "avc" }, latencyMode: "quality" };
}

async function encodeSound(sound: AudioBuffer): Promise<{ track: AudioTrack; warning: string | null }> {
  const base = { sampleRate: RATE, numberOfChannels: 2, bitrate: 192_000 };
  const aac = (await AudioEncoder.isConfigSupported({ codec: "mp4a.40.2", ...base })).supported === true;
  const packets: Packet[] = [];
  let config: Uint8Array | null = null, failure: Error | null = null;
  const encoder = new AudioEncoder({
    output: (chunk, meta) => {
      if (meta?.decoderConfig?.description) config ??= copy(meta.decoderConfig.description);
      packets.push({ data: bytesOf(chunk), duration: aac ? 1024 : Math.round(((chunk.duration ?? 20_000) * RATE) / 1e6), key: true });
    },
    error: (e) => { failure = e; },
  });
  encoder.configure({ codec: aac ? "mp4a.40.2" : "opus", ...base });
  const left = sound.getChannelData(0), right = sound.getChannelData(1), step = 4800;
  for (let i = 0; i < sound.length; i += step) {
    const n = Math.min(step, sound.length - i), data = new Float32Array(n * 2);
    data.set(left.subarray(i, i + n));
    data.set(right.subarray(i, i + n), n);
    const block = new AudioData({ format: "f32-planar", sampleRate: RATE, numberOfChannels: 2, numberOfFrames: n, timestamp: Math.round((i / RATE) * 1e6), data });
    encoder.encode(block);
    block.close();
  }
  await encoder.flush();
  encoder.close();
  if (failure) throw failure;
  if (!config) throw new Error("The sound encoder gave no settings");
  return { track: { codec: aac ? "aac" : "opus", rate: RATE, channels: 2, config, packets }, warning: aac ? null : "This browser has no AAC encoder, so the sound is Opus. QuickTime may not play it; browsers and most editors do." };
}

/** Null when this browser cannot encode H.264 at this size. */
export async function movie(doc: HfDocument, req: ExportRequest, render: (r: RenderRequest) => Promise<Frame>, onProgress: (done: number, total: number) => void, signal: AbortSignal): Promise<ExportResult | null> {
  const width = Math.floor(Math.round(doc.width * req.scale) / 2) * 2, height = Math.floor(Math.round(doc.height * req.scale) / 2) * 2, config = videoConfig(width, height, req.fps);
  if (!(await VideoEncoder.isConfigSupported(config).catch(() => null))?.supported) return null;
  const total = Math.max(1, Math.round((req.end - req.start) * req.fps)), packets: Packet[] = [], warnings: string[] = [];
  let avcC: Uint8Array | null = null, failure: Error | null = null, last = -1;
  const encoder = new VideoEncoder({
    output: (chunk, meta) => {
      if (meta?.decoderConfig?.description) avcC ??= copy(meta.decoderConfig.description);
      if (chunk.timestamp <= last) failure ??= new Error("The video encoder changed the order of the frames");
      last = chunk.timestamp;
      packets.push({ data: bytesOf(chunk), duration: 1000, key: chunk.type === "key" });
    },
    error: (e) => { failure = e; },
  });
  try {
    encoder.configure(config);
    onProgress(0, total);
    for (let i = 0; i < total; i++) {
      signal.throwIfAborted();
      if (failure) throw failure;
      const f = await render({ time: Math.min(req.start + i / req.fps, doc.duration - 1e-4), scale: req.scale, draft: false, bypass: false });
      const picture = new VideoFrame(f.pixels as Uint8Array<ArrayBuffer>, { format: "RGBX", codedWidth: f.width, codedHeight: f.height, visibleRect: { x: 0, y: 0, width, height }, timestamp: Math.round((i / req.fps) * 1e6), duration: Math.round(1e6 / req.fps) });
      encoder.encode(picture, { keyFrame: i % Math.max(1, Math.round(req.fps * 2)) === 0 });
      picture.close();
      while (encoder.encodeQueueSize > 4) await new Promise((r) => setTimeout(r, 4));
      onProgress(i + 1, total);
    }
    await encoder.flush();
    if (failure) throw failure;
    if (!avcC) throw new Error("The video encoder gave no settings");
  } finally { if (encoder.state !== "closed") encoder.close(); }
  signal.throwIfAborted();
  let audio: AudioTrack | null = null;
  if (audible(doc).length) {
    const { track, warning } = await encodeSound(await mixdown(doc, req.start, req.start + total / req.fps, RATE));
    audio = track;
    if (warning) warnings.push(warning);
  }
  return { bytes: mp4({ width, height, timescale: Math.round(req.fps * 1000), avcC, packets }, audio), warnings };
}
