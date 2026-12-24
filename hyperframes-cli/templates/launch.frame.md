---
version: alpha
name: Tempo launch
description: >
  Product launch in warm paper and ink. One burnt-orange accent stands for focus time.
unit: the frame, {{width}}×{{height}} at {{fps}} fps, {{duration}} s

colors:
  ground: "#f4efe6"
  ink: "#16130f"
  accent: "#d9481f"
  meeting: "#cfc6b6"
  muted: "#6a6257"

typography:
  name: { fontFamily: "Inter", fontSize: "{{u 330 256 256}}px", fontWeight: 900, lineHeight: 1, color: "{colors.ground}" }
  hero: { fontFamily: "Inter", fontSize: "{{u 176 120 120}}px", fontWeight: 900, lineHeight: 1, color: "{colors.ink}" }
  claim: { fontFamily: "Inter", fontSize: "{{u 84 106 110}}px", fontWeight: 900, lineHeight: 1, color: "{colors.ink}" }
  promise: { fontFamily: "Inter", fontSize: "{{u 60 60 64}}px", fontWeight: 700, lineHeight: 1.1, color: "{colors.ground}" }
  body: { fontFamily: "Inter", fontSize: "{{u 44 44 50}}px", fontWeight: 400, lineHeight: 1.3, color: "{colors.muted}" }
  label: { fontFamily: "Inter", fontSize: "{{u 44}}px", fontWeight: 700, lineHeight: 1, color: "{colors.muted}" }

spacing:
  title-safe: "10% of the frame on every side"
components:
  block: { rounded: "{{u 14}}px", backgroundColor: "{colors.meeting}" }
  focus-block: { rounded: "{{u 14}}px", backgroundColor: "{colors.accent}" }
---

# Tempo launch

## Overview

Tempo is an example product: a calendar that groups meetings to leave one open block. Replace the name, the copy and the calendar with the real product. Orange always means focus: the reveal, the open block, the last line. Meetings are flat beige.

## Scenes

| Scene | Time | What happens |
| --- | --- | --- |
| Hook | {{t 0}}–{{t 3}} s | The problem in two lines; the second is the larger. |
| Reveal | {{t 3}}–{{t 6}} s | Orange floods the frame and carries the name. |
| Proof | {{t 6}}–{{t 9.5}} s | Scattered meetings close up; the focus block grows into the space. |
| Close | {{t 9.5}}–{{t 12}} s | The claim and the address hold still. |

## Motion

Type arrives on `expo.out` or sharpens in a quarter second. Blocks and the flood move on `power2.inOut` and `power3.inOut`. Exits are shorter than entrances.

## Do's and Don'ts

- **Do** show the product doing its work in the proof scene.
- **Do** keep every headline to one line.
- **Don't** use orange for anything but focus time.
- **Don't** add gradients or a second typeface.
