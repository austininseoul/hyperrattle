---
name: hyperrattle-vfx
description: Find and apply the 308 built-in HyperRattle effects and 84 animation presets with `data-fx` or patch operations. Load this for glow, glass, film grain, vignette, light sweep, color grade, animated background, particles or a wipe transition in a HyperRattle video, or when an effect id or parameter is not known.
---

# HyperRattle effects

Do not guess an effect id or a parameter. Find it in the catalog. Read the `hyperrattle` skill first for the work loop.

## Find an effect

```bash
hyperframes effects --search glow --json
hyperframes effects --category Transition --json
hyperframes effects --presets --search title --json
```

Each effect has `id`, `params` and `snippet`. Each parameter has `id`, `kind`, `default`, `min`, `max`, `unit` and `options`. Copy `snippet` into the start tag of the element. Then change the parameters.

The full catalog is large. Always use `--search` or `--category`. Useful categories: `Stylize`, `Generate`, `Noise & Grain`, `Blur & Sharpen`, `Color Correction`, `Transition`, `Simulation`, `Distort`, `Perspective`.

## Write `data-fx`

`data-fx` holds a JSON array. Put the attribute in single quotes. Effects operate in array order.

```html
<h1 id="title" class="clip" data-start="0" data-duration="4" data-track-index="2" data-fx='[{"effect_id":"ec.stylize.glow","params":{"glow_threshold":55,"glow_radius":40,"glow_intensity":2}}]'>SIGNAL</h1>
```

| Parameter kind | JSON value |
| --- | --- |
| `Slider`, `Scalar`, `Angle` (degrees) | `22` |
| `Checkbox` | `true` |
| `Popup` | The index in `options`, from 0 |
| `Color` | `[r, g, b, a]`, where 1 is full. A value above 1 is brighter than white. |
| `Point2D` | `[x, y]`. Values from 0 to 1 are a part of the layer. `[0.5, 0.5]` is the center. |

- Write a percentage as `0` to `100`, not as `0` to `1`.
- Write `&` as `&amp;` and `'` as `&#39;` in the attribute.
- A parameter that you do not write keeps its default.

The patch operation adds the same effect to an existing element:

```bash
hyperframes patch my-video --op '{"op":"add_effect","element_id":"title","effect":{"effect_id":"ec.stylize.glow","params":{"glow_radius":40,"glow_intensity":2}}}' --json
```

## Recipes

Start with these values. Then look at a snapshot.

### Hero title: glow and shadow

```html
<h1 id="hero" class="clip" data-start="0" data-duration="4" data-track-index="2" data-fx='[{"effect_id":"ec.stylize.glow","params":{"glow_threshold":55,"glow_radius":40,"glow_intensity":2}},{"effect_id":"ec.perspective.dropshadow","params":{"opacity":65,"distance":18,"softness":24}}]'>SIGNAL</h1>
```

### Neon title: colored glow

Set `glow_colors` to `1` to use `color_a` and `color_b`. `color_a` is the dominant color near the letters.

```html
<h1 id="neon" class="clip" data-start="0" data-duration="4" data-track-index="2" data-fx='[{"effect_id":"ec.stylize.glow","params":{"glow_threshold":35,"glow_radius":60,"glow_intensity":3,"glow_colors":1,"color_a":[0.2,0.9,1,1],"color_b":[1,0.2,0.8,1]}}]'>NEON</h1>
```

### Metal title: bevel and light sweep

Animate `center` from `[0, 0.5]` to `[1, 0.5]` to move the light.

```html
<h1 id="metal" class="clip" data-start="0" data-duration="4" data-track-index="2" data-fx='[{"effect_id":"ec.perspective.bevelalpha","params":{"edge_thickness":3,"light_intensity":0.9}},{"effect_id":"ec.generate.cclightsweep","params":{"center":[0.5,0.5],"direction":-28,"width":65,"sweep_intensity":110}}]'>METAL</h1>
```

### Glass relief

Put this effect on an image that has detail. It uses the brightness of the image to make a raised glass surface. On a flat color it only changes the brightness. On text it smears the letters. It does not blur the layers behind it. For a glass panel with text, insert the block `glass-lower-third`.

```html
<img id="glass" class="clip" src="assets/texture.png" alt="" data-start="0" data-duration="4" data-track-index="1" data-fx='[{"effect_id":"ec.stylize.ccglass","params":{"softness":10,"height":25,"displacement":60,"light_intensity":100,"specular":65,"roughness":0.12}}]'>
```

### Background: radial gradient

Put this effect on a full-frame element. It gives depth behind a title.

```html
<div id="backdrop" class="clip" data-start="0" data-duration="4" data-track-index="0" data-fx='[{"effect_id":"ec.generate.gradientramp","params":{"start_of_ramp":[0.5,0.35],"start_color":[0.14,0.09,0.28,1],"end_of_ramp":[0.5,1],"end_color":[0.02,0.03,0.08,1],"ramp_shape":1}}]'></div>
```

### Film finish: color, grain and vignette

Put this on the image or background that fills the frame. Keep the color first and the grain last.

```html
<div id="plate" class="clip" data-start="0" data-duration="4" data-track-index="0" data-fx='[{"effect_id":"ec.color.lumetri","params":{"temperature":8,"contrast":12,"saturation":108}},{"effect_id":"ec.stylize.ccvignette","params":{"amount":45,"angle_of_view":55}},{"effect_id":"ec.noise.addgrain","params":{"viewing_mode":2,"intensity":0.4,"size":1.2,"monochromatic":true}}]'></div>
```

To put the finish on all layers, insert the block:

```bash
hyperframes add film-grain-vignette --into my-video --json
```

### Transition

A transition effect removes the element on which you put it. `completion` `0` shows all of the element. `completion` `100` shows none of it. Put the outgoing scene above the incoming scene. Let the two clips overlap for 0.4 to 0.8 s, on different tracks. Animate `completion` from `0` to `100` in the overlap.

```html
<div id="scene-a" class="clip" data-start="0" data-duration="3" data-track-index="3" data-fx='[{"effect_id":"ec.transition.linearwipe","params":{"completion":0,"wipe_angle":90,"feather":120}}]'></div>
```

| Look | Effect | Parameters to change |
| --- | --- | --- |
| Soft wipe | `ec.transition.linearwipe` | `wipe_angle`, `feather` |
| Refracted glass | `ec.transition.ccglasswipe` | `angle`, `softness`, `refraction` |
| Bright edge | `ec.transition.cclightwipe` | `shape`, `edge_intensity`, `edge_thickness` |
| Iris | `ec.transition.iriswipe` | `iris_points`, `feather` |

A static `completion` value does not move. The names of effect keyframe properties belong to the bridge. Do not guess them. If you need a transition immediately, use a block, or use GSAP `opacity`:

```bash
hyperframes add flash-through-white --into my-video --start 2.8 --json
```

## Presets

A preset can contain effects, expressions and keyframes. The `snippet` contains only the effects. To apply all of it, run the engine command. `layer` is the layer name or its number.

```bash
hyperframes exec my-video preset.apply --params '{"layer":"title","preset":"preset.text.cinematic_tracking_in"}' --json
```

Read `htmlChanged` in the result. If it is false, the file does not contain the preset. Then use `snippet`, and write the motion with GSAP.

| Need | Preset id |
| --- | --- |
| Calm title | `preset.text.fade_up_words` |
| Film title | `preset.text.cinematic_tracking_in` |
| Fast title | `preset.text.kinetic_pop` |
| Focus pull | `preset.text.blur_by_word` |
| Color background | `preset.bg.aurora_fourcolor` |
| Space background | `preset.bg.deep_space_nebula` |
| Film color | `preset.look.teal_orange_blockbuster` |
| Night color | `preset.look.cyberpunk_neon` |
| Sparks | `preset.vfx.golden_sparks_3d` |

A `preset.bg.*` preset replaces the pixels of its layer. Put it on a full-frame background, not on text.

## Rules for good frames

- Use glow on one element at a time. If letters lose their edges, decrease `glow_intensity` first.
- Use three effects or fewer on one element.
- Keep grain `intensity` at 0.5 or less.
- Use the same transition in the full video.
- Test at full scale. A draft at `--scale 0.25` changes fine grain and thin edges.
- `Audio` effects have no result in an export at present, because exports have no sound.
- If `check` reports an effect problem, search the catalog for the correct id. Do not remove the effect silently.
