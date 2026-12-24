export interface CompositionInfo {
  name: string;
  path: string | null;
  resolution: "landscape" | "portrait" | "square";
  width: number;
  height: number;
  fps: number;
  duration: number;
  background: unknown;
  elements: number;
  tracks: number;
  types: Record<string, number>;
  variables: unknown;
  effects: Record<string, number>;
  expressions: number;
  keyframes: number;
  verification?: { status: string; theorems?: number; checker: string | null };
  /** Says, for example, that this build cannot read HTML elements, so that `elements: 0` means nothing. */
  warnings: string[];
}

export interface TimelineClip {
  id: string;
  name: string | null;
  kind: string;
  start: number;
  duration: number;
  end: number;
  trackIndex: number;
  text: string | null;
  src: string | null;
  is3d: boolean;
  effects: unknown[];
  keyframes: unknown[];
  expressions: unknown[];
}

export interface Timeline {
  compositionId: string;
  width: number;
  height: number;
  fps: number;
  duration: number;
  tracks: { index: number; kind: string | null; clips: TimelineClip[] }[];
  warnings: string[];
}

export interface Composition {
  info: CompositionInfo;
  timeline: Timeline;
}

export interface Finding {
  severity: string;
  code: string;
  message: string;
  elementId: string | null;
  attribute: string | null;
  line: number | null;
  column: number | null;
  span: [number, number] | null;
  fixHint: string;
}

export interface LintReport {
  ok: boolean;
  /** null for HTML text, which has no file. */
  path?: string | null;
  errorCount: number;
  warningCount: number;
  infoCount: number;
  findings: Finding[];
}

export interface QualityOptions {
  scale?: number;
  quality?: "full" | "draft";
  backend?: "auto" | "gpu" | "cpu";
}

export type RenderFormat =
  "h264" | "hevc" | "av1" | "prores" | "webm" | "gif" | "exr" | "png" | "jpeg" | "lottie";

export interface RenderOptions extends QualityOptions {
  output?: string;
  format?: RenderFormat;
  time?: number;
  start?: number;
  end?: number;
  fps?: number;
}

export interface RenderResult {
  output: string;
  format: string;
  width: number;
  height: number;
  frames: number;
  fps: number;
  bytes: number;
  timings: {
    parse_ms: number;
    compile_ms: number;
    render_ms: number;
    encode_ms: number;
    total_ms: number;
    fps_achieved: number;
  };
  warnings: string[];
}

export interface SnapshotOptions extends QualityOptions {
  at?: number[];
  count?: number;
  contactSheet?: string;
  outDir?: string;
}

export interface SnapshotResult {
  outDir: string;
  frames: { time: number; path: string; width: number; height: number }[];
  contactSheet: { path: string; width: number; height: number };
  renderMs: number;
  warnings: string[];
}

/** What `HyperRattleSession.snapshot` returns next to the image. */
export interface SessionSnapshot {
  times: number[];
  width: number;
  height: number;
  bytes: number;
  renderMs: number;
  outputPath: string | null;
  warnings: string[];
}

export interface Change {
  changed: boolean;
  htmlChanged: boolean;
  revision: number;
  warnings: string[];
}

export interface AddedBlock extends Change {
  block: string;
  elementIds: string[];
  start: number;
  duration: number;
  trackIndex: number;
}
