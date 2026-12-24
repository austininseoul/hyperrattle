---
name: hyperrattle
description: Make, edit, check and render video from HTML with the native `hyperframes` CLI of HyperRattle (no Chrome, no FFmpeg). Load this first for any request to create or change a video, title, launch film, vertical clip, chart animation, caption or overlay in a HyperRattle project. Holds the work loop, the HTML rules, the commands and the error format.
---

# HyperRattle

HyperRattle renders one HTML file to video. The `hyperframes` binary does all the work. Do not start a browser. Do not call FFmpeg.

Load the other skills when you need them:

| Need | Skill |
| --- | --- |
| Glow, glass, grain, color looks, transitions, particles | `hyperrattle-vfx` |
| Depth, camera, lights, shadows | `hyperrattle-3d` |
| MCP tools, live studio | `hyperrattle-mcp` |

## Work loop

Do these steps in this order.

1. Run `hyperframes doctor --json` before all other commands. Read each check that has `"ok": false`. Tell the user about a failed required check before you continue. If the check `bridge` is not `ok`, read "A build with a stub bridge" below.
2. Run `hyperframes init my-video --template launch --json`. Use `vertical` for a phone clip, `vfx-3d` for depth, `chart` for numbers and `blank` for full control.
3. Read `my-video/index.html` and `my-video/frame.md`. Then edit `index.html`.
4. Run `hyperframes check my-video --json`. Correct each error. Read each warning.
5. Run `hyperframes snapshot my-video --count 9 --json`.
6. Open the file at `contactSheet.path` with your image tool. Look at it. Do not skip this step.
7. Correct what is wrong. Go back to step 4.
8. Run `hyperframes render my-video -o my-video/out.mp4 --json`. Report `output`, `width`, `height` and `frames`. Also report each entry in `warnings`.

`check` finds errors in the document. It cannot tell you that a frame looks bad. Only the contact sheet shows this.

### A build with a stub bridge

`doctor` shows `"name": "bridge"` with `"ok": false`. It is not a required check, so `doctor` itself can succeed. Such a build does not read your HTML elements:

- `check` cannot find errors. It gives the warning `bridge-unavailable`. A result with no errors then proves nothing.
- `info`, `timeline`, `snapshot` and `render` succeed, but they show an empty composition. Read `warnings` in each result.
- `patch`, `add` and Lottie export fail with `bridge-unavailable`. Do not try them again.

Do this:

1. Tell the user that this build cannot render the HTML. Ask for a build with the full `hyperframes-bridge`.
2. If the user wants the HTML in the meantime, edit `index.html` directly. Obey the HTML rules below. Say that no tool did a check of the file.
3. Do not give an exported file to the user as a result. Its frames are empty.

An `.ecproj` project does not use the bridge. `exec`, `snapshot` and `render` operate on it in all builds.

### What to look for in the contact sheet

| You see | Do this |
| --- | --- |
| An empty or black frame | Compare the frame time with `data-start` and `data-duration`. Fill the gap or shorten the root. |
| Every frame is empty | Read `warnings`. Run `doctor`. If the check `bridge` is not `ok`, this build cannot read your elements. Tell the user. |
| Two frames that are the same | Add motion in that interval, or make the hold shorter. |
| Text that is cut, or that touches an edge | Keep text inside the central 80% of the frame. |
| Text that is hard to read | Increase the size, or increase the contrast to 3:1 or more. |
| Two elements on top of each other | Move one element, or end one clip before the other starts. |
| No clear subject | Make one element much larger. Remove or dim the others. |
| Letters made of large pixels, or the wrong font | The engine did not find the font. See "Fonts". |
| A white area with no detail | Decrease the glow intensity. |

Then examine the moments of change. Pass the start, middle and end of each entrance and transition:

```bash
hyperframes snapshot my-video --at 0.1,0.5,1.0,2.9,3.2 --json
```

## HTML rules

1. Write one root element. Give it `id`, `data-composition-id`, `data-start`, `data-duration`, `data-width`, `data-height` and `data-fps`.
2. Give each timed element `class="clip"`, a unique `id`, `data-start`, `data-duration` and `data-track-index`. Times are in seconds.
3. A clip is visible from `data-start` until `data-start` + `data-duration`. The end time is not included.
4. The root duration is the video length. End the last clip at that time.
5. Do not let two clips on the same track overlap. Use CSS `z-index` for the paint order.
6. Make one GSAP timeline with `paused: true`. Register it as `window.__timelines["main"]`. The key must equal `data-composition-id`.
7. Do not use timers, `Date.now()`, `Math.random()`, network requests or `repeat: -1`. A frame must depend only on its time.
8. Do not call `play()` or `pause()`.
9. Do not animate `display` or `visibility` on a clip. Animate `opacity`, `x`, `y`, `scale` and `rotation`.
10. Do not put a CSS `transform` on an element that GSAP transforms. Set the start state in the tween.
11. Put media and fonts in `assets/`. Write the path as `assets/logo.png`, without a first `/`.
12. Do not invent `data-*` attributes. For keyframes and expressions, use the `patch` operations.

### Minimal document

This document is complete. Copy it, then change it.

```html
<!doctype html>
<html lang="en">
<head>
<meta charset="utf-8">
<title>Signal</title>
<style>
  body { margin: 0; background: #080b14; }
  #root { position: relative; width: 1920px; height: 1080px; overflow: hidden; background: #080b14; }
  #backdrop { position: absolute; left: 0; top: 0; width: 1920px; height: 1080px; background: #10182e; z-index: 0; }
  #title { position: absolute; left: 192px; top: 380px; width: 1536px; height: 200px; margin: 0;
    font-family: Inter, sans-serif; font-size: 160px; font-weight: 800; line-height: 200px;
    text-align: center; color: #f4f7ff; z-index: 2; }
  #tagline { position: absolute; left: 192px; top: 610px; width: 1536px; height: 70px; margin: 0;
    font-family: Inter, sans-serif; font-size: 48px; font-weight: 500; line-height: 70px;
    text-align: center; color: #8fd3ff; z-index: 2; }
</style>
</head>
<body>
<div id="root" data-composition-id="main" data-start="0" data-duration="5" data-width="1920" data-height="1080" data-fps="30">
  <div id="backdrop" class="clip" data-start="0" data-duration="5" data-track-index="0"></div>
  <h1 id="title" class="clip" data-start="0.2" data-duration="4.8" data-track-index="1"
    data-fx='[{"effect_id":"ec.stylize.glow","params":{"glow_threshold":55,"glow_radius":40,"glow_intensity":2}}]'>SIGNAL</h1>
  <p id="tagline" class="clip" data-start="0.8" data-duration="4.2" data-track-index="2">Rendered without a browser</p>
</div>
<script src="https://cdn.jsdelivr.net/npm/gsap@3.15.0/dist/gsap.min.js"></script>
<script>
  window.__timelines = window.__timelines || {};
  const tl = gsap.timeline({ paused: true });
  tl.fromTo("#title", { opacity: 0, y: 80, scale: 0.92 }, { opacity: 1, y: 0, scale: 1, duration: 0.8, ease: "power3.out" }, 0.2);
  tl.fromTo("#tagline", { opacity: 0, y: 30 }, { opacity: 1, y: 0, duration: 0.6, ease: "power2.out" }, 0.8);
  tl.to("#title", { scale: 1.04, duration: 3.6, ease: "none" }, 1.1);
  window.__timelines["main"] = tl;
</script>
</body>
</html>
```

## Design defaults

- Use 1920×1080 at 30 fps. Use 1080×1920 for a vertical clip.
- Show one idea at a time. Use one hero element, one accent color and one font family.
- Use type of 120 px or more for a hero title. Use 40 px or more for all other text. For a different frame size, use 3.5% of the shorter side as the minimum.
- Let an entrance take 0.4 to 0.8 s. Use an `out` ease. Start related elements 0.08 to 0.15 s apart.
- Hold text long enough to read it. Allow 0.3 s for each word, and 1.2 s at minimum.
- Keep small motion during a hold. A scale from 1 to 1.04 is sufficient.

## Fonts

The engine reads `.ttf` and `.otf` files from `assets/fonts` in the project. It does not read the fonts of the operating system. `init` puts Inter (Regular, Medium and SemiBold) there.

- Name the file `Family-Style.ttf`, for example `Inter-Bold.ttf`. The engine takes the family and the weight from the file name.
- Put the files in `my-video/assets/fonts`. Restart `preview` and the MCP server after you add a font.
- Add an `@font-face` rule for each file. A browser needs it; the engine does not.
- If the family is not there, the engine uses Inter. If Inter is not there, it uses another loaded font. If no font is loaded, it draws the letters with a built-in pixel font. It gives no warning.

## Commands

Add `--json` to each command. The path is a project directory or an `.html` file. The default path is `.`.

| Task | Command |
| --- | --- |
| Find errors | `hyperframes check my-video --json` |
| See size, duration and effects | `hyperframes info my-video --json` |
| See clips on each track | `hyperframes timeline my-video --json` |
| See frames | `hyperframes snapshot my-video --at 0,1.5,3 --json` |
| Make a fast draft | `hyperframes render my-video -o draft.mp4 --scale 0.5 --quality draft --json` |
| Render one part | `hyperframes render my-video -o part.mp4 --start 1 --end 3 --json` |
| Render one image | `hyperframes render my-video -o still.png --time 1.5 --json` |
| List blocks | `hyperframes add --list --json` |
| Insert a block | `hyperframes add kinetic-title --into my-video --start 0.5 --text "Hello" --json` |
| Find an effect | `hyperframes effects --search glow --json` |
| Find a preset | `hyperframes effects --presets --search title --json` |
| Edit without a rewrite | `hyperframes patch my-video --op '{"op":"set_text","element_id":"title","text":"Hi"}' --json` |
| Find an engine command | `hyperframes commands --search camera --json` |
| Run an engine command | `hyperframes exec my-video <id> --params '{}' --json` |
| Export Lottie | `hyperframes export-lottie my-video -o out.lottie --json` |
| Convert a file to HTML | `hyperframes import-lottie in.json -o index.html --json` |
| Show the live studio | `hyperframes preview my-video --json` |

- `render --format` accepts `h264`, `hevc`, `av1`, `prores`, `webm`, `gif`, `exr`, `png`, `jpeg` and `lottie`. Without it, the output extension selects the format.
- For `render`, `--quality` (`-q`) accepts `draft` and `full`. It also accepts `looks`, `standard`, `delivery` and `high`, which are equal to `full`. `-f` is `--fps`.
- To select a codec, give its name: `--format hevc -o out.mp4`. An `.mp4` extension alone gives `h264`.
- For `snapshot`, `--frames` is the same as `--count`, and `--output` (`-o`) is the same as `--out-dir`.
- A GIF holds each frame for a whole number of 1/100 s. The renderer uses the nearest rate that GIF can hold. Read the true rate in `fps`. A warning tells you when it is different from your rate.
- `--start` and `--end` apply to video formats. `--time` applies to image formats.
- `import-aep` reads After Effects files. `convert` changes between `.html` and `.ecproj`.
- `preview` does not exit. Run it in the background.
- After `exec`, `patch` and `add`, read `changed`. After `exec` and `patch`, also read `htmlChanged` and `warnings`. If `changed` is true and `htmlChanged` is false, the file does not contain the change.

## Exit codes and errors

| Exit code | Meaning | Action |
| --- | --- | --- |
| 0 | The command completed. | Continue. |
| 1 | The command failed, or its result is negative. For example, `check` found errors. | Read the JSON on stdout. |
| 2 | The arguments are wrong. The code is `usage_error`. | Run `hyperframes <command> --help`. Correct the arguments. |

A failure has this form:

```json
{"ok":false,"error":{"code":"not-found","message":"No index.html in my-video","hint":"Create a project with `hyperframes init <dir>`"},"_meta":{"version":"0.1.0"}}
```

`hint` is optional. Use `code` for decisions, not `message`. A negative `check` has `"ok": false` and `findings`, but no `error`. Each finding has `line`, `column` and `fixHint`.

`patch` refuses a field that its operation does not have. The code is `invalid-patch`, and the file does not change. Correct the name of the field. The `hyperrattle-mcp` skill has the list of operations and fields.

## Limits

- Exports have no sound at present. Tell the user if the request needs music, voice or sound effects.
- Some builds have a stub bridge. They cannot read or edit HTML elements. See "A build with a stub bridge".
- Do not tell the user that a video is complete until you have looked at its frames.
