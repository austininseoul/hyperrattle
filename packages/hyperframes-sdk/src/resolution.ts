// Copied from @hyperframes/parsers types.ts (behaviour must stay identical).
export const CANVAS_DIMENSIONS = {
  landscape: { width: 1920, height: 1080 },
  portrait: { width: 1080, height: 1920 },
  "landscape-4k": { width: 3840, height: 2160 },
  "portrait-4k": { width: 2160, height: 3840 },
  square: { width: 1080, height: 1080 },
  "square-4k": { width: 2160, height: 2160 },
  "landscape-1440p": { width: 2560, height: 1440 },
  "portrait-1440p": { width: 1440, height: 2560 },
  "square-1440p": { width: 1440, height: 1440 },
  "landscape-720p": { width: 1280, height: 720 },
  "portrait-720p": { width: 720, height: 1280 },
  "square-720p": { width: 720, height: 720 },
  // 480 tall at 16:9 is 853.33 wide: 854 keeps both sides even for 4:2:0 encoders.
  "landscape-480p": { width: 854, height: 480 },
  "portrait-480p": { width: 480, height: 854 },
  "square-480p": { width: 480, height: 480 },
} as const;

// Single source of truth: derive the type from the table so adding a preset
// extends the union automatically. Avoids the prior `as readonly CanvasResolution[]`
// cast on `VALID_CANVAS_RESOLUTIONS` quietly drifting if the table grew but
// the union didn't.
export type CanvasResolution = keyof typeof CANVAS_DIMENSIONS;

// `Object.keys` ordering matches insertion order in `CANVAS_DIMENSIONS` on
// every supported JS engine; tests pin the order in `index.test.ts`. Reorder
// the table above with care.
export const VALID_CANVAS_RESOLUTIONS = Object.keys(
  CANVAS_DIMENSIONS,
) as readonly CanvasResolution[];

const RESOLUTION_ALIASES: Record<string, CanvasResolution> = {
  "1080p": "landscape",
  hd: "landscape",
  "1080p-portrait": "portrait",
  "portrait-1080p": "portrait",
  "4k": "landscape-4k",
  uhd: "landscape-4k",
  "4k-portrait": "portrait-4k",
  "1080p-square": "square",
  "square-1080p": "square",
  "4k-square": "square-4k",
  "1440p": "landscape-1440p",
  qhd: "landscape-1440p",
  "1440p-portrait": "portrait-1440p",
  "1440p-square": "square-1440p",
  "720p": "landscape-720p",
  "720p-portrait": "portrait-720p",
  "720p-square": "square-720p",
  "480p": "landscape-480p",
  "480p-portrait": "portrait-480p",
  "480p-square": "square-480p",
};

/**
 * Aliases that name a resolution *tier* (1080p / 4K) without also nailing an
 * orientation. Historically they all normalize to the `landscape` preset
 * (`normalizeResolutionFlag("1080p") === "landscape"`), which then rejects
 * portrait / square compositions with a cryptic "aspect ratio does not match"
 * error deep inside the render pipeline. Consumers that know the composition's
 * dimensions can consult this set to decide whether to auto-adapt the preset's
 * orientation instead — see `adaptAspectAgnosticResolution` in the compile
 * stage (`@hyperframes/producer`) and `suggestMatchingPreset` here.
 *
 * Orientation-suffixed aliases (`1080p-portrait`, `4k-square`, …) are absent
 * on purpose: the user *did* pick an orientation, and honoring it is important
 * for the "you asked for landscape but composed portrait" error to still fire.
 */
const ASPECT_AGNOSTIC_RESOLUTION_ALIASES: ReadonlySet<string> = new Set([
  "1080p",
  "hd",
  "4k",
  "uhd",
  "1440p",
  "qhd",
  "720p",
  "480p",
]);

/**
 * Map a user-facing resolution string (canonical name or alias) to a
 * `CanvasResolution`. Returns undefined for unknown values so callers
 * can produce their own "invalid" UX (CLI exit, route validation, etc.).
 */
export function normalizeResolutionFlag(input: string | undefined): CanvasResolution | undefined {
  if (!input) return undefined;
  const lowered = input.toLowerCase();
  if ((VALID_CANVAS_RESOLUTIONS as readonly string[]).includes(lowered)) {
    return lowered as CanvasResolution;
  }
  return RESOLUTION_ALIASES[lowered];
}

/**
 * True when `input` names a resolution *tier* without nailing an orientation
 * (`1080p`, `hd`, `4k`, `uhd`). Case-insensitive.
 *
 * The `--resolution` CLI flag treats these as "target this size; keep the
 * composition's orientation" — a portrait 1080×1920 comp with `--resolution
 * 1080p` should land at 1080×1920, not blow up on aspect mismatch. Explicit
 * canonical presets (`landscape`, `portrait`, …) and orientation-suffixed
 * aliases (`1080p-portrait`) stay strict — the user picked an orientation.
 *
 * Consumers pair this signal with the composition's dimensions (in a
 * follow-up pass after HTML parse) to pick the right preset via
 * `suggestMatchingPreset` — see `adaptAspectAgnosticResolution` in the
 * compile stage (`@hyperframes/producer`) for the canonical remap.
 */
export function isAspectAgnosticResolutionAlias(input: string | undefined): boolean {
  if (!input) return false;
  return ASPECT_AGNOSTIC_RESOLUTION_ALIASES.has(input.toLowerCase());
}

/**
 * Public-boundary helper: given a raw `--resolution` / `--output-resolution`
 * flag value, return the pair every distributed render entrypoint needs to
 * forward end-to-end so the compile stage can adapt aspect-agnostic aliases
 * to the composition's orientation:
 *
 *   - `outputResolution`: normalized {@link CanvasResolution} (or `undefined`
 *     for unknown values — callers own their invalid-input UX).
 *   - `outputResolutionAspectAgnostic`: `true` when the raw input was a
 *     tier-only alias (`1080p` / `hd` / `4k` / `uhd`). Passes through to
 *     `DistributedRenderConfig.outputResolutionAspectAgnostic` so the compile
 *     stage remaps `landscape` → `portrait` / `square` when the composition
 *     dimensions demand it.
 *
 * Exported to centralize the two-step pattern (`normalizeResolutionFlag` +
 * `isAspectAgnosticResolutionAlias`) that would otherwise be duplicated at
 * every entrypoint that emits a `DistributedRenderConfig` (`hyperframes
 * cloudrun render`, `hyperframes lambda render` / `render-batch`, the local
 * CLI). Divergence between those callers is what shipped the portrait-1080p
 * regression this helper prevents from recurring.
 */
export interface ResolvedResolutionFlag {
  outputResolution: CanvasResolution | undefined;
  outputResolutionAspectAgnostic: boolean;
}

export function resolveResolutionFlagPair(input: string | undefined): ResolvedResolutionFlag {
  return {
    outputResolution: normalizeResolutionFlag(input),
    outputResolutionAspectAgnostic: isAspectAgnosticResolutionAlias(input),
  };
}

