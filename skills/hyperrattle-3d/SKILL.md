---
name: hyperrattle-3d
description: Build a 3D stage in a HyperRattle video with card layers at different depths, a camera move, lights, soft shadows and depth of field. Load this for parallax, tilted or rotating cards, a camera push or orbit, 3D product shots, or cast shadows in HyperRattle.
---

# HyperRattle 3D

The engine puts flat layers in 3D space. It has a perspective camera, four light types, ray-traced shadows and depth of field. Read the `hyperrattle` skill first for the work loop.

## Select a method

The HTML spelling of the 3D fields is not specified. Do not invent attributes such as `data-z` or `data-camera`. Try these methods in this order.

1. **Insert the 3D block.** This is the best start. The tool writes the correct HTML.
2. **Use CSS 3D transforms and GSAP.** Use this for tilt, depth and rotation.
3. **Run engine commands.** Use this for the camera lens, the lights and the shadows. Make sure that the file contains the result.

### 1. The block

```bash
hyperframes add card-stage-3d --into my-video --start 0 --json
hyperframes timeline my-video --json
hyperframes snapshot my-video --count 6 --json
```

Read `elementIds` in the first result. Look at those elements in `index.html`. Copy their spelling for more 3D elements. In the timeline, a 3D clip has `"is3d": true`.

### 2. CSS and GSAP

Put `perspective` on the parent. Put the start state in the GSAP tween, not in a CSS `transform`.

```html
<div id="stage" class="clip" data-start="0" data-duration="5" data-track-index="1" style="position:absolute;left:0;top:0;width:1920px;height:1080px;perspective:1600px;transform-style:preserve-3d">
  <div id="card-back" class="clip" data-start="0" data-duration="5" data-track-index="2" style="position:absolute;left:1000px;top:300px;width:560px;height:420px;background:#1d4ed8;border-radius:28px"></div>
  <div id="card-front" class="clip" data-start="0" data-duration="5" data-track-index="3" style="position:absolute;left:420px;top:330px;width:620px;height:460px;background:#f59e0b;border-radius:28px"></div>
</div>
```

```js
tl.fromTo("#card-back", { z: -400, rotationY: 24 }, { z: -300, rotationY: 12, duration: 5, ease: "sine.inOut" }, 0);
tl.fromTo("#card-front", { z: 0, rotationY: -22 }, { z: 160, rotationY: -8, duration: 5, ease: "sine.inOut" }, 0);
```

Add these lines to the registered timeline. Then take a snapshot. If the cards are flat, this build does not read the 3D transforms. Use the block.

### 3. Engine commands

```bash
hyperframes commands --search camera --json
hyperframes exec my-video layer.newCamera --params '{"name":"Hero Camera","zoom":1550}' --json
```

Each `exec` opens the project again. Give `layer` in each command. Read `htmlChanged` after each command. If it is false, the change is not saved. Stop, and use method 1 or 2. For many commands, use the MCP server, which keeps the project open.

| Command | Parameters |
| --- | --- |
| `layer.toggle3d` | `layer`, `enabled` |
| `layer.newCamera` | `name`, `kind` (`OneNode`, `TwoNode`), `zoom` |
| `layer.newLight` | `name`, `kind` (`Spot`, `Point`, `Parallel`, `Ambient`), `intensity`, `color`, `castsShadows` |
| `camera.orbit` | `layer`, `dx`, `dy` in **radians** (0.2 is approximately 11 degrees) |
| `camera.dolly` | `layer`, `dz` (`10` goes 10% nearer to the target) |
| `camera.setZoom` | `layer`, `zoom` in pixels |
| `camera.setDof` | `layer`, `enabled` |
| `camera.setFocusDistance` | `layer`, `distance` in pixels |
| `camera.setAperture` | `layer`, `aperture` |
| `light.settings` | `layer`, `kind`, `intensity`, `color`, `castsShadows`, `shadowDarkness`, `shadowDiffusion` |
| `light.setConeAngle` | `layer`, `angle` in degrees |
| `light.setConeFeather` | `layer`, `feather` in percent |
| `prop.set` | `layer`, `path`, `value`. For example, `Transform.Position` with `[960,560,0]`, `Transform.X Rotation` with `90`, or `Material Options.Casts Shadows` with `1` |

## Coordinates

| | Engine | CSS and GSAP |
| --- | --- | --- |
| X | To the right | To the right |
| Y | Down | Down |
| Z | A larger value is **farther** from the camera | A larger value is **nearer** to the viewer |

The z sign is opposite. If the depth order is wrong in a snapshot, change the sign.

The `document` JSON of the studio API shows the parsed fields of each element: `is_3d`, `pos_z`, `rot_xyz` (degrees, x, y, z), `casts_shadows` and `accepts_shadows`. Use these fields to verify the result. No patch operation sets them. Use `layer.toggle3d` and `prop.set` to set the related layer properties.

## Camera

- The default lens has a 50 mm look. Its zoom is comp width × 50 / 36. This is 2667 px for a width of 1920.
- The default camera is at z = −zoom and points at the center of the frame.
- A layer at depth `z` has a size of zoom / (zoom + z). With the default camera, z = 1000 gives 73%.
- Use a zoom of 1500 to 1800 for strong depth at a width of 1920. Move the camera nearer, to keep the subject large.
- Make one slow move in a shot. An orbit of 15 to 25 degrees in 3 to 6 s is sufficient. Use an ease at the start and at the end.
- Keep the target of the camera on the hero element.

## Depth

- Use three planes: a small foreground element, the hero, and a background.
- Put a minimum of 200 px of depth between planes. Less depth looks flat.
- Tilt cards 8 to 25 degrees. At more than 60 degrees, text is not legible.
- Give each card some depth of its own. Cards at the same depth do not show parallax.
- Make the background larger than the frame. If not, a camera move shows its edge.
- For depth of field, set the focus distance to the distance from the camera to the hero. Turn it off if the hero text becomes soft.

## Light

A scene without lights shows each layer in its own color. After you add one light, all 3D layers need light. Thus one spot light alone gives black areas.

Use this set. It comes from the 3D showcase of the engine, at 1920×1080:

| Item | Values |
| --- | --- |
| Key light | `Spot`, intensity 145, cone angle 82, cone feather 45, at upper left and in front of the cards |
| Key shadow | `castsShadows` true, darkness 82, diffusion 16 |
| Fill light | `Ambient`, intensity 34 |
| Camera | zoom 1550, approximately 1150 px in front of the cards |
| Floor | A large layer, rotated 90 degrees on x, below the cards |

A shadow needs four conditions:

1. The card and the floor are 3D layers. Use `layer.toggle3d`.
2. The light casts shadows. The default is off. Set `castsShadows` in `layer.newLight` or `light.settings`.
3. The card casts shadows. The default is off. Use `prop.set`, because the `light.*` commands do not accept a card.
4. Another 3D layer, such as a floor or a wall, accepts shadows. The default is on.

This example puts light and a shadow in a 1920×1080 `.ecproj` project that has the 3D layers `Card` and `Floor`:

```bash
hyperframes exec scene.ecproj layer.newLight --params '{"name":"Key","kind":"Spot","intensity":145,"castsShadows":true}' --json
hyperframes exec scene.ecproj prop.set --params '{"layer":"Key","path":"Transform.Position","value":[500,-100,-700]}' --json
hyperframes exec scene.ecproj light.setConeAngle --params '{"layer":"Key","angle":82}' --json
hyperframes exec scene.ecproj light.setConeFeather --params '{"layer":"Key","feather":45}' --json
hyperframes exec scene.ecproj light.settings --params '{"layer":"Key","shadowDarkness":82,"shadowDiffusion":16}' --json
hyperframes exec scene.ecproj prop.set --params '{"layer":"Card","path":"Material Options.Casts Shadows","value":1}' --json
hyperframes exec scene.ecproj layer.newLight --params '{"name":"Fill","kind":"Ambient","intensity":34}' --json
```

In the scene for these values, the card is at `[960,560,0]`. The floor is at `[960,760,0]`, with an X rotation of 90. The camera is at `[960,300,-1300]`, with a zoom of 1550. The shadow falls on the floor behind the card and to its right. Keep the camera above the floor. If not, the shadow is not visible. The spot light makes only a part of the floor bright. The ambient light shows the remainder.

If the frame is dark, increase the ambient intensity first. If the shadow has a hard edge, increase the diffusion.

## Look at the frames

Take a snapshot at the start, middle and end of the camera move. Look for these faults:

- The edge of the background is visible.
- A card goes through another card.
- Text is too oblique to read, or shows its back.
- A layer is black. It has no light.
- All cards have the same size and angle. The shot has no depth.
