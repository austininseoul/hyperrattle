# RattleFX UI Design System

This document specifies the design system implemented in [`rune-app/src/`](../rune-app/src/). All values, tokens, dimensions, palettes, panels, tools, dialogs, shortcuts, and scenes come directly from the code; if a value ever differs, the source code in `rune-app/src/` is authoritative.

## 1. Design Principles

1. **Color-neutral studio surfaces.** Chrome, docks, panels, and stage surrounds use calibrated neutral grays so they never bias color grading or HDR visual inspection. Saturated color is reserved for composition imagery, the single blue focus/selection accent, 16 After Effects label chips, and X/Y/Z axis channels.
2. **WCAG-AA legibility everywhere.** Every text ink (`text`, `text2`, `text3`) achieves at least **4.5:1** contrast against every surface (`chrome`, `panel`, `raised`, `control`) and against `selection` overlays across all **4 palettes**. Semantic status inks (`danger`, `ok`, `warn`, `accent_text`) also meet **4.5:1**, and `accent` meets **3.0:1** on `panel`. Verified automatically by `wcag_aa_contrast_across_all_four_palettes` in [`rune-app/src/ui/tokens.rs`](../rune-app/src/ui/tokens.rs).
3. **Depth via tonal elevation.** Four ordered surface tiers communicate hierarchy without noisy borders: `stage` < `chrome` < `panel` < `raised`. Drop shadows appear only on floating popovers, cards, and modal dialogs.
4. **High-frequency actions have zero motion.** Keyboard commands, timeline scrubbing, Command Palette (`Ctrl+K`), and direct stage manipulations update immediately with `Transition::none()`. Subtle eased transitions (`160 ms` open / `110 ms` close) are reserved for dialogs, toasts, and folding sections, and disable completely under system reduced-motion preferences.
5. **Single source of truth.** Panels and dialogs read directly from `StudioSession` and dispatch through the 647-command engine registry so every interactive gesture produces one clean undo step and stays identical to CLI/MCP automation.

---

## 2. Color Palettes (4 WCAG-AA Verified Themes)

Defined in [`rune-app/src/ui/tokens.rs`](../rune-app/src/ui/tokens.rs) via `Palette::{Dark, Medium, Gray, Light}`. All sRGB hex literals convert through the IEC 61966-2-1 lookup table (`SRGB_TO_LINEAR`) into linear `rune::Color`.

| Token | Role | Dark | Medium | Gray | Light |
| --- | --- | --- | --- | --- | --- |
| `stage` | Composition surround | `#131417` | `#26282c` | `#9a9da3` | `#d4d6dc` |
| `chrome` | Title bar, toolbar, tabs, status bar | `#1a1b1f` | `#34363c` | `#c9ccd1` | `#f2f3f6` |
| `panel` | Dock panels, timeline rows, inspectors | `#202227` | `#3b3d43` | `#d2d5da` | `#f9fafb` |
| `raised` | Dialogs, popovers, cards, active tabs | `#272a30` | `#43464d` | `#e0e2e6` | `#ffffff` |
| `control` | Input fields, dropdowns, secondary buttons | `#2c2f36` | `#494c54` | `#c2c5cb` | `#ebedf0` |
| `control_hover` | Hovered input / secondary button | `#363a42` | `#545861` | `#b6bac1` | `#e0e3e8` |
| `hover` | Translucent row/quiet button hover | white 5.5% | white 6.0% | black 5.0% | black 4.5% |
| `press` | Active/pressed quiet button | white 9.5% | white 10.0% | black 10.0% | black 8.5% |
| `selection` | Selected layer/row fill | `#4a9eff` 20% | `#6e9ef6` 24% | `#265cc4` 17% | `#2f6bdd` 13% |
| `line` | Hairline divider | white 7.5% | white 8.0% | black 11.0% | black 9.0% |
| `line_strong` | Control/popover border | white 14.0% | white 15.0% | black 20.0% | black 15.0% |
| `text` | Primary text | `#ededf0` | `#f4f5f7` | `#15161a` | `#18191d` |
| `text2` | Secondary labels & icons | `#b8bcc6` | `#d8dbe2` | `#34363c` | `#484b54` |
| `text3` | Tertiary hints & metadata | `#959aa6` | `#c0c4ce` | `#474a52` | `#626670` |
| `accent` | Focus ring, active switches, CTI, sliders | `#4a9eff` | `#6e9ef6` | `#265cc4` | `#2b66d9` |
| `accent_hover` | Hovered accent | `#64adff` | `#84aef8` | `#1f50ae` | `#2155bc` |
| `accent_text` | High-contrast accent ink | `#8bc2ff` | `#c8dbfe` | `#173c84` | `#2052b5` |
| `on_accent` | Text on accent fill | `#0b1524` | `#0d1424` | `#ffffff` | `#ffffff` |
| `danger` | Errors, destructive indicators | `#f08580` | `#f7aaa5` | `#94221d` | `#b5322c` |
| `ok` | Success, render complete | `#68c996` | `#88daae` | `#145636` | `#1f6c47` |
| `warn` | Warnings, missing footage | `#e8bc5b` | `#f2cf78` | `#784c04` | `#885605` |
| `primary` | Primary CTA button fill | `#ededf0` | `#f4f5f7` | `#1c1d21` | `#1a1b1f` |
| `primary_hover` | Primary CTA hover | `#ffffff` | `#ffffff` | `#000000` | `#000000` |
| `on_primary` | Text on primary CTA | `#15161a` | `#1c1d21` | `#fafafa` | `#fafafa` |
| `knob` | Slider / switch thumb | `#f2f4f8` | `#f7f8fa` | `#ffffff` | `#ffffff` |
| `track` | Inactive switch / slider track | `#3b3f48` | `#5c606a` | `#a5a8b0` | `#cdd0d6` |
| `shadow` | Dialog/popover elevation shadow | black 48% | black 42% | black 24% | black 18% |
| `scrim` | Modal backdrop scrim | black 46% | black 40% | black 26% | black 24% |

### Verified Minimum Text Contrast Ratios

Computed directly across all `(text, text2, text3) × (chrome, panel, raised, control)` pairs:

| Palette | Minimum Ratio | Tightest Pair | WCAG-AA Target |
| --- | ---: | --- | --- |
| Dark | **4.75 : 1** | `text3` on `control` | >= 4.5 : 1 (Pass) |
| Medium | **4.92 : 1** | `text3` on `control` | >= 4.5 : 1 (Pass) |
| Gray | **5.13 : 1** | `text3` on `control` | >= 4.5 : 1 (Pass) |
| Light | **4.90 : 1** | `text3` on `control` | >= 4.5 : 1 (Pass) |

---

## 3. After Effects Label Colors (16) & Channel Colors

All **16 After Effects / EffectCraft layer & item label colors** (`LABEL_COLORS` / `LABEL_NAMES` in `ui/tokens.rs`; label `0` maps to neutral `#666666`):

| # | Name | Hex | # | Name | Hex |
| ---: | --- | --- | ---: | --- | --- |
| 1 | Red | `#b53838` | 9 | Green | `#4aa44c` |
| 2 | Yellow | `#e4d84c` | 10 | Purple | `#8e2c9a` |
| 3 | Aqua | `#a9cbc7` | 11 | Orange | `#e8920d` |
| 4 | Pink | `#e5bcc9` | 12 | Brown | `#7f452a` |
| 5 | Lavender | `#a9a9ca` | 13 | Fuchsia | `#f46dd6` |
| 6 | Peach | `#e7c19e` | 14 | Cyan | `#3fa2a5` |
| 7 | Sea Foam | `#b3c7b3` | 15 | Sandstone | `#a89677` |
| 8 | Blue | `#677de0` | 16 | Dark Green | `#1e401e` |

**Graph Editor, Timeline & 3D Axis Constants:**
- `AXIS_X`: `#ef5350` (Red) · `AXIS_Y`: `#66bb6a` (Green) · `AXIS_Z`: `#42a5f5` (Blue)
- `KEYFRAME_GOLD`: `#f5c542` · `CTI_BLUE`: `#4a9eff`

---

## 4. Typography & Layout Grid

RattleFX bundles **Inter** (Regular, Medium, SemiBold) for interface chrome and **JetBrains Mono** (Regular) for timecodes, frame numbers, expression/console code, and numeric readouts (`assets/fonts/`, SIL OFL 1.1).

| Token | Size (px) | Weight | Font | Usage |
| --- | ---: | ---: | --- | --- |
| `TY` | 12 | 450 | Inter | Labels, property names, menu rows |
| `TY_MED` | 12 | 500 | Inter | Buttons, panel tabs, section titles |
| `TY_SEMI` | 12 | 600 | Inter | Active tab titles, emphasis |
| `TY_SMALL` | 11 | 450 | Inter | Hints, status bar metadata, paragraphs |
| `TY_SMALL_MED` | 11 | 500 | Inter | Badges, compact pills, column headers |
| `TY_TITLE` | 13 | 600 | Inter | Dialog titles |
| `TY_HEAD` | 15 | 600 | Inter | Home screen / section headings |
| `TY_CODE` | 12 | 450 | JetBrains Mono | Timecode, ExtendScript console, numeric inputs |
| `TY_CODE_SM` | 11 | 450 | JetBrains Mono | Compact timeline ticks & readouts |

### Layout Dimensions (`tokens::size`, logical pixels)

| Constant | Value | Purpose |
| --- | ---: | --- |
| `TITLE_H` | 34 | Top title bar (menus, project name, workspace strip, theme toggle) |
| `TOOLBAR_H` | 38 | Horizontal stage tool bar & active tool options |
| `TABS_H` | 30 | Dock & viewer panel tab strips |
| `VIEWER_BAR_H` | 30 | Composition viewer footer (zoom, resolution, camera view, guides, channels) |
| `STATUS_H` | 24 | Bottom status bar (render ms, active comp info, notifications) |
| `LEFT_DOCK_W` | 276 | Left dock width (clamped to `<= 28%` window width) |
| `RIGHT_DOCK_W` | 286 | Right dock width (clamped to `<= 28%` window width; 44%/56% upper/lower split) |
| `TIMELINE_H` | 300 | Default full-width bottom timeline height (`160..=56%` workspace height) |
| `LAYER_ROW_H` | 24 | Timeline layer track row height |
| `ROW_H` | 36 | Slider / inspector row height |
| `HEADER_H` / `PAD` | 32 / 10 | Panel header height & inner panel padding |
| `FIELD_H` / `BUTTON_H` / `MENU_ROW_H` | 24 / 28 / 26 | Input fields, standard buttons, menu items |
| `R_FIELD` / `R_BUTTON` / `R_POPOVER` / `R_DIALOG` | 5 / 6 / 9 / 12 | Corner radii |

---

## 5. Studio Window Layout (`shell/mod.rs`)

Default window size is **1440 × 900** (minimum layout clamp 640 × 480). `shell::areas(s)` computes non-overlapping rectangles shared by rendering and pointer hit-testing:

```text
+-----------------------------------------------------------------------------+
| Titlebar: Menus · Project · Workspace Strip (5 featured) · Theme       34px |
+-----------------------------------------------------------------------------+
| Horizontal Toolbar: 16 Stage Tools · Active Tool Options               38px |
+-----------------+----------------------------------------+------------------+
| Left Dock       | Center Tabs (Comp / Layer / Footage /  | Right Dock Upper |
| 276px           |   Render Queue / Flowchart)       30px | 286px (~44% h)   |
|                 +----------------------------------------+ (Preview / Audio |
| Project /       |                                        |  Info / Align)   |
| Effect Controls |        Composition Stage               +------------------+
|                 |     (32-bit HDR blit + overlays)       | Right Dock Lower |
|                 |     + optional Mini-Flowchart (Tab)    | (~56% h)         |
|                 |     + Viewer Footer Bar (30px)         | (Effects & Presets
|                 |                                        |  Char/Para/Con.) |
+-----------------+----------------------------------------+------------------+
| Bottom Dock (Full Width, default 300px): Timeline + Inline Graph Editor     |
+-----------------------------------------------------------------------------+
| Status Bar: Ready / Render timing / Undo state / Notifications         24px |
+-----------------------------------------------------------------------------+
```

### 10 Studio Workspaces (`WorkspaceKind`)

`Default`, `Standard`, `Animation`, `Effects`, `EssentialGraphics`, `Text`, `Paint`, `ThreeD`, `Render`, and `Minimal`. Five featured workspaces (`Default`, `Animation`, `Effects`, `3D`, `Render`) appear directly in the titlebar strip; all 10 are accessible from the `Workspaces` dialog and Window menu.

---

## 6. Panels (18), Tools (16) & Modal Dialogs (15)

### All 18 Studio Panels (`panels/mod.rs`)

| # | PanelId | Title | Automation Key | Module |
| ---: | --- | --- | --- | --- |
| 1 | `Project` | Project | `panel.Project` | `panels/project.rs` |
| 2 | `Composition` | Composition | `panel.Composition` | `shell/stage.rs` |
| 3 | `Timeline` | Timeline | `panel.Timeline` | `panels/timeline.rs` |
| 4 | `EffectControls` | Effect Controls | `panel.EffectControls` | `panels/effect_controls.rs` |
| 5 | `EffectsPresets` | Effects & Presets | `panel.EffectsPresets` | `panels/effects_presets.rs` |
| 6 | `LayerViewer` | Layer | `panel.LayerViewer` | `panels/layer_viewer.rs` |
| 7 | `FootageViewer` | Footage | `panel.FootageViewer` | `panels/footage_viewer.rs` |
| 8 | `Preview` | Preview | `panel.Preview` | `panels/preview_panel.rs` |
| 9 | `RenderQueue` | Render Queue | `panel.RenderQueue` | `panels/render_queue.rs` |
| 10 | `Audio` | Audio | `panel.Audio` | `panels/audio.rs` |
| 11 | `Info` | Info | `panel.Info` | `panels/info.rs` |
| 12 | `Character` | Character | `panel.Character` | `panels/character.rs` |
| 13 | `Paragraph` | Paragraph | `panel.Paragraph` | `panels/paragraph.rs` |
| 14 | `Align` | Align | `panel.Align` | `panels/align.rs` |
| 15 | `Flowchart` | Flowchart | `panel.Flowchart` | `panels/flowchart.rs` |
| 16 | `Console` | Console | `panel.Console` | `panels/console.rs` |
| 17 | `Progress` | Progress | `panel.Progress` | `panels/progress.rs` |
| 18 | `Tools` | Tools | `panel.Tools` | `panels/mod.rs` |

### All 16 Stage Tools (`tools/catalog.rs`)

| # | ToolId | Label | Shortcut | Automation Key |
| ---: | --- | --- | --- | --- |
| 1 | `Selection` | Selection | `V` | `tools.Selection` |
| 2 | `Hand` | Hand | `H` (or Spacebar hold) | `tools.Hand` |
| 3 | `Zoom` | Zoom | `Z` | `tools.Zoom` |
| 4 | `Rotation` | Rotation | `W` | `tools.Rotation` |
| 5 | `CameraOrbit` | Unified Camera (Orbit / Track XY / Track Z) | `C` | `tools.CameraOrbit` |
| 6 | `PanBehind` | Pan Behind (Anchor Point) | `Y` | `tools.PanBehind` |
| 7 | `Shape` | Shape (Rect / Rounded / Ellipse / Polygon / Star) | `Q` | `tools.Shape` |
| 8 | `Pen` | Pen (Bezier vertices & tangents) | `G` | `tools.Pen` |
| 9 | `Type` | Type | `Ctrl+T` | `tools.Type` |
| 10 | `Brush` | Brush | `Ctrl+B` | `tools.Brush` |
| 11 | `CloneStamp` | Clone Stamp | `Ctrl+B` | `tools.CloneStamp` |
| 12 | `Eraser` | Eraser | `Ctrl+B` | `tools.Eraser` |
| 13 | `RotoBrush` | Roto Brush | `Alt+W` | `tools.RotoBrush` |
| 14 | `PuppetPin` | Puppet Position Pin | `Ctrl+P` | `tools.PuppetPin` |
| 15 | `RefineEdge` | Refine Edge | `Alt+W` | `tools.RefineEdge` |
| 16 | `TrackPoints` | Track Points | — | `tools.TrackPoints` |

### All 15 Modal Dialogs (`dialogs/mod.rs`)

| # | DialogKind | Title | Default Size | Module |
| ---: | --- | --- | --- | --- |
| 1 | `NewComp` | New Composition | 440 × 390 | `dialogs/new_comp.rs` |
| 2 | `CompSettings` | Composition Settings | 440 × 390 | `dialogs/new_comp.rs` |
| 3 | `SolidSettings` | Solid Settings | 400 × 290 | `dialogs/solid.rs` |
| 4 | `KeyframeVelocity` | Keyframe Velocity | 420 × 300 | `dialogs/velocity.rs` |
| 5 | `KeyframeInterpolation` | Keyframe Interpolation | 420 × 300 | `dialogs/interpolation.rs` |
| 6 | `CameraSettings` | Camera Settings | 440 × 360 | `dialogs/camera_light.rs` |
| 7 | `LightSettings` | Light Settings | 440 × 360 | `dialogs/camera_light.rs` |
| 8 | `LayerStyle` | Layer Styles | 460 × 420 | `dialogs/layer_style.rs` |
| 9 | `Export` | Export / Render Composition | 480 × 400 | `dialogs/export.rs` |
| 10 | `LottieExport` | Export Lottie / dotLottie | 480 × 400 | `dialogs/lottie.rs` |
| 11 | `Shortcuts` | Keyboard Shortcuts | 620 × 480 | `dialogs/shortcuts.rs` |
| 12 | `Preferences` | Preferences | 500 × 380 | `dialogs/prefs.rs` |
| 13 | `CommandPalette` | Quick Apply & Commands | 520 × 420 | `dialogs/palette.rs` |
| 14 | `Workspaces` | Workspaces | 440 × 360 | `dialogs/workspace.rs` |
| 15 | `About` | About RattleFX | 440 × 320 | `dialogs/about.rs` |

---

## 7. Motion & Keyboard Shortcuts

### Motion Curves (`ui/motion.rs`)

- **Easing curve:** `Easing::cubic(0.23, 1.0, 0.32, 1.0)` (strong ease-out).
- **Open / Close durations:** `160 ms` open, `110 ms` close.
- **Button press feedback:** `press_scale(0.97)` with `90 ms` / `140 ms` hover tween.
- **Instant / reduced-motion:** Command Palette (`Ctrl+K`) always uses `motion::still()` (`Transition::none()`). When `s.reduce_motion` or OS reduced-motion is active, `ui.moves = false` and `cx.reduced_motion(true)`.

### After Effects Keyboard Shortcuts (`keymap.rs`)

- **Property reveals (single / double-press within `0.45 s` / `Shift`-additive):** `A` / `AA` (Anchor / Material Options), `P` (Position), `S` (Scale), `R` (Rotation), `T` (Opacity), `M` / `MM` (Mask Path / All Masks), `F` (Mask Feather), `E` / `EE` (Effects / Expressions), `L` / `LL` (Audio Levels / Waveform), `U` / `UU` (Animated / Modified properties).
- **Keyframe at CTI:** `Alt+Shift+A/P/S/R/T`; Easy Ease (`F9`), Easy Ease In (`Shift+F9`), Easy Ease Out (`Ctrl+Shift+F9`).
- **Playback & Navigation:** `Space` (play/pause), `PageUp`/`PageDown` (±1 frame, `Shift` ±10 frames), `Home`/`End` (comp start/end), `J`/`K` (prev/next keyframe), `B`/`N` (work area start/end), `Tab` (Mini-Flowchart overlay), Arrow keys (1 px nudge, `Shift` 10 px).
- **Studio Actions:** `Ctrl+Z` / `Ctrl+Shift+Z` (Undo/Redo), `Ctrl+D` (Duplicate), `Ctrl+K` (Quick Apply / Command Palette), `Ctrl+N` (New Comp), `Ctrl+Y` (New Solid), `Ctrl+M` (Add to Render Queue), `Escape` (close menus/popovers/dialogs/inline edit).

---

## 8. Named UI Verification Scenes (9 Scenes)

Defined in [`rune-app/src/scenes.rs`](../rune-app/src/scenes.rs) and rendered headlessly by `tools/ui-harness`:

| # | Scene Name | Palette | Workspace | Showcase / State |
| ---: | --- | --- | --- | --- |
| 1 | `main` | Dark | Default | Animated Title + safe margins |
| 2 | `graph_editor` | Dark | Animation | Animated Title + Graph Editor (Value mode, animated filter, 350 px timeline) |
| 3 | `particles` | Dark | Effects | Particle Burst + Effect Controls & Effects & Presets docks |
| 4 | `scene_3d` | Dark | 3D | 3D Studio Cards & Soft Shadows (Custom Camera 1) |
| 5 | `render_queue` | Dark | Render | Lottie Badge queued in Render Queue panel |
| 6 | `home` | Dark | Home | Start / Home screen with 4 flagship showcase cards |
| 7 | `effect_controls` | Dark | Effects | Animated Title focused on Effect Controls & Effects & Presets |
| 8 | `flowchart` | Dark | Default | 3D Scene focused on Composition Flowchart panel |
| 9 | `light_theme` | Light | Default | Lottie Badge showcasing the WCAG-AA Light palette |

Render all 9 scenes without a GPU or display:

```bash
cargo run --manifest-path tools/ui-harness/Cargo.toml -- render all --out docs/window --size 1440x900
```
