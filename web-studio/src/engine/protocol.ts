import type { CommandSpec, EditResult, EffectSpec, ExportRequest, ExportResult, Frame, PatchOp, PresetSpec, RenderRequest } from "../core/types";

/** Request payload and response value of every worker call. */
export interface Calls {
  init: { req: null; res: null };
  load: { req: { html: string; base: string }; res: EditResult };
  setHtml: { req: { html: string; key: string }; res: EditResult };
  patch: { req: { ops: PatchOp[]; key: string }; res: EditResult };
  exec: { req: { id: string; params: unknown }; res: EditResult };
  preset: { req: { elementId: string; presetId: string }; res: EditResult };
  undo: { req: null; res: EditResult };
  redo: { req: null; res: EditResult };
  /** `stills`: pictures of the video clips at this time, for sources whose picture changed. */
  render: { req: RenderRequest & { stills?: { src: string; bytes: Uint8Array }[] }; res: Frame };
  export: { req: ExportRequest; res: ExportResult };
  effects: { req: null; res: EffectSpec[] };
  presets: { req: null; res: PresetSpec[] };
  commands: { req: null; res: CommandSpec[] };
}
export type Op = keyof Calls;
export type Request = { [K in Op]: { id: number; op: K; req: Calls[K]["req"] } }[Op];
/** `cancel` names the export request to stop. */
export type ToWorker = Request | { cancel: number };
export type FromWorker =
  | { id: number; value: Calls[Op]["res"] }
  | { id: number; error: string; aborted: boolean }
  | { id: number; done: number; total: number }
  | { crash: string };
