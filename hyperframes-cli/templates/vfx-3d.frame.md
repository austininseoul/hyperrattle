---
version: alpha
name: Three lenses
description: >
  Night-blue studio with amber light: cards in 3D space and engine effects.
unit: the frame, {{width}}×{{height}} at {{fps}} fps, {{duration}} s

colors:
  ground: "#0c1016"
  ink: "#f2f0ea"
  accent: "#ffb454"
  card: "#1d2632"
  muted: "#a9b4c2"

typography:
  hero: { fontFamily: "Inter", fontSize: "{{u 200 132 132}}px", fontWeight: 900, lineHeight: 1, color: "{colors.ink}" }
  numeral: { fontFamily: "Inter", fontSize: "{{u 200 188 230}}px", fontWeight: 900, lineHeight: 1, color: "{colors.ink}" }
  angle: { fontFamily: "Inter", fontSize: "{{u 58 72 76}}px", fontWeight: 700, lineHeight: 1.1, color: "{colors.accent}" }
  note: { fontFamily: "Inter", fontSize: "{{u 44 52 56}}px", fontWeight: 400, lineHeight: 1.3, color: "{colors.muted}" }

spacing:
  title-safe: "10% of the frame on every side"
components:
  card: { rounded: "{{u 28}}px", backgroundColor: "{colors.card}" }
---

# Three lenses

## Overview

Depth carries the idea: what matters comes toward the camera, the rest steps back and dims. The angles are diagonal fields of view on a full-frame sensor.

## Scenes

| Scene | Time | What happens |
| --- | --- | --- |
| Title | {{t 0}}–{{t 2.6}} s | Two lines arrive from depth and pass the camera. |
| Cards | {{t 2.6}}–{{t 7.6}} s | Three cards turn into place; at {{t 5.2}} s the 85 mm steps forward. |
| Close | {{t 7.6}}–{{t 10}} s | Two lines tilt up and hold. |

## Motion

Arrivals from depth use `expo.out`; the change of focus uses `power2.inOut`; exits accelerate past the camera (`power3.in`).

## Do's and Don'ts

- **Do** light with effects in `data-fx`: glow on accent type; bevel, light sweep and shadow on cards; vignette and grain on the ground.
- **Do** keep all cards in one perspective.
- **Don't** add glow to body text.
- **Don't** spin a card that the viewer has to read.
