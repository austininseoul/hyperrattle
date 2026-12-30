// Mirrors hyperframes-bridge/src/api.rs serde output. Dialect: hyperframes-wasm/src/bridge/mod.rs.
export type HfKind =
  | "video" | "image" | "text" | "audio" | "shape" | "svg" | "lottie"
  | "composition" | "camera" | "light" | "adjustment" | "null";

export interface HfDiagnostic {
  severity: "error" | "warning" | "info";
  code: string;
  message: string;
  element_id: string | null;
  attribute: string | null;
  span: [number, number] | null;
}
export interface HfRect { x: number; y: number; width: number; height: number }
export interface HfEffect {
  effect_id: string;
  display_name: string;
  enabled: boolean;
  /** Scalar: number, colour: [r,g,b,a] 0..1 linear floats, point: [x,y] / [x,y,z], checkbox: boolean, popup: index. */
  params: Record<string, unknown>;
}
export interface HfKeyframe { property: string; time: number; value: number | number[]; easing: string }
export interface HfStyle {
  background: string | null; color: string | null; font_family: string | null;
  font_size: number | null; font_weight: number | null; text_align: string | null;
  border_radius: number | null; opacity: number | null; rotation: number | null;
  scale_x: number | null; scale_y: number | null; blend_mode: string | null;
  /** Every CSS declaration, plus every `data-*` attribute under its full name. */
  css_raw: Record<string, string>;
}
export interface HfElement {
  id: string; hf_id: string; tag: string; kind: HfKind; name: string;
  start: number; duration: number; track_index: number; track_kind: string | null;
  trim_start: number; playback_rate: number; volume: number;
  rect: HfRect; style: HfStyle; vfx_effects: HfEffect[]; keyframes: HfKeyframe[];
  expressions: Record<string, string>;
  mask_path: string | null; mask_mode: string | null; track_matte: string | null;
  is_3d: boolean; pos_z: number; rot_xyz: [number, number, number];
  casts_shadows: boolean; accepts_shadows: boolean;
  text: string | null; src: string | null; svg_markup: string | null;
  /** UTF-8 byte range in the document HTML. */
  html_span: [number, number];
}
/** `elements` is DOM order: later paints in front. */
export interface HfDocument {
  composition_id: string; width: number; height: number; fps: number; duration: number;
  background: string; elements: HfElement[]; variables: Record<string, string>;
  frame_tokens: Record<string, string>; diagnostics: HfDiagnostic[];
}

export type PatchOp =
  | { op: "set_timing"; element_id: string; start?: number; duration?: number; track_index?: number }
  | { op: "set_transform"; element_id: string; x?: number; y?: number; width?: number; height?: number;
      rotation?: number; scale_x?: number; scale_y?: number; opacity?: number }
  | { op: "set_text"; element_id: string; text: string }
  /** `property` may be a CSS property or a `data-*` attribute; empty value removes it. */
  | { op: "set_style"; element_id: string; property: string; value: string }
  | { op: "add_effect"; element_id: string; effect: HfEffect }
  | { op: "update_effect_param"; element_id: string; effect_index: number; param: string; value: unknown }
  | { op: "remove_effect"; element_id: string; effect_index: number }
  | { op: "set_blend_mode"; element_id: string; blend_mode: string }
  /** Replaces an existing key at the same property + time. */
  | { op: "add_keyframe"; element_id: string; keyframe: HfKeyframe }
  | { op: "remove_keyframe"; element_id: string; property: string; time: number }
  | { op: "set_expression"; element_id: string; property: string; expression: string | null }
  | { op: "add_element"; html_snippet: string }
  | { op: "delete_element"; element_id: string }
  | { op: "set_variable"; name: string; value: string }
  | { op: "set_composition_meta"; width?: number; height?: number; fps?: number; duration?: number };

export interface EffectParamSpec {
  id: string; name: string;
  kind: "Scalar" | "Slider" | "Angle" | "Point2D" | "Point3D" | "Color" | "Checkbox" | "Popup" | "LayerRef" | "Curves" | "Text";
  /** Plain JSON in the same encoding as `HfEffect.params`. */
  default: unknown;
  min: number | null; max: number | null; unit: string; options: string[];
}
export interface EffectSpec { id: string; name: string; category: string; description: string; params: EffectParamSpec[] }
export interface PresetSpec { id: string; name: string; category: string; description: string }
export interface CommandSpec { id: string; label: string; menu: string; shortcut: string; description: string; params_schema: unknown }

export interface EditResult {
  html: string; document: HfDocument; revision: number;
  can_undo: boolean; can_redo: boolean;
  /** execCommand only. */
  result?: unknown; unsynced?: string[];
}
export type Vec2 = [number, number];
/** One layer as the engine actually drew it: keyframes, expressions, parenting and camera applied. */
export interface LayerGeometry {
  /** Corners of the element box in composition px: top-left, top-right, bottom-right, bottom-left. */
  quad: [Vec2, Vec2, Vec2, Vec2];
  /** Anchor point in composition px. */
  anchor: Vec2;
  /** Evaluated transform in dialect units: x/y = left/top px, scale 1 = 100%, opacity 0..1. */
  x: number; y: number; z: number; scale_x: number; scale_y: number; rotation: number; opacity: number;
  /** Drawn at this time: inside its in/out range, not hidden, not consumed as a track matte. */
  visible: boolean;
}
export interface Frame { time: number; width: number; height: number; pixels: Uint8Array; ms: number; revision: number; scale: number;
  /** Keyed by element id. */
  layers: Record<string, LayerGeometry> }
export interface RenderRequest { time: number; scale: number; draft: boolean; bypass?: boolean }

export type ExportFormat = "mp4" | "av1" | "webm" | "gif" | "wav" | "png" | "jpeg" | "exr" | "lottie" | "ecproj" | "html";
export interface ExportRequest { format: ExportFormat; fps: number; scale: number; start: number; end: number; time: number }

/** `warnings`: content the format could not hold, one readable sentence each. */
export interface ExportResult { bytes: Uint8Array<ArrayBuffer>; warnings: string[] }

export interface EngineClient {
  /** Relative asset URLs resolve against `base`, default `document.baseURI`. */
  load(html: string, base?: string): Promise<EditResult>;
  /** Undoable whole-document edit. Same non-empty `coalesce` as the previous edit merges undo steps. */
  setHtml(html: string, coalesce?: string): Promise<EditResult>;
  patch(ops: PatchOp[], coalesce?: string): Promise<EditResult>;
  exec(id: string, params: unknown): Promise<EditResult>;
  applyPreset(elementId: string, presetId: string): Promise<EditResult>;
  undo(): Promise<EditResult>;
  redo(): Promise<EditResult>;
  render(req: RenderRequest): Promise<Frame>;
  export(req: ExportRequest, onProgress: (done: number, total: number) => void, signal: AbortSignal): Promise<ExportResult>;
  effects(): Promise<EffectSpec[]>;
  presets(): Promise<PresetSpec[]>;
  commands(): Promise<CommandSpec[]>;
  /** Terminates the worker; pending calls reject. */
  dispose(): void;
}
