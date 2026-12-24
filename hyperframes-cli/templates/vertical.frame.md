---
version: alpha
name: Three fixes
description: >
  Social how-to in dark roast brown and cream, with large amber numerals.
unit: the frame, {{width}}×{{height}} at {{fps}} fps, {{duration}} s

colors:
  ground: "#221510"
  ink: "#fbf1df"
  accent: "#f2b33d"
  muted: "#c9b59b"

typography:
  numeral: { fontFamily: "Inter", fontSize: "{{u 340 340 400}}px", fontWeight: 900, lineHeight: 1, color: "{colors.accent}" }
  hero: { fontFamily: "Inter", fontSize: "{{u 240 220 220}}px", fontWeight: 900, lineHeight: 1, color: "{colors.ink}" }
  step: { fontFamily: "Inter", fontSize: "{{u 112}}px", fontWeight: 900, lineHeight: 1, color: "{colors.ink}" }
  note: { fontFamily: "Inter", fontSize: "{{u 54}}px", fontWeight: 400, lineHeight: 1.25, color: "{colors.muted}" }

spacing:
  title-safe: "10% of the frame on every side"
---

# Three fixes

## Overview

Made for a phone held at arm's length with the sound off. Each step is one numeral, one instruction and one reason, always in the same place. The bottom of the frame stays empty for the controls of the app.

## Scenes

| Scene | Time | What happens |
| --- | --- | --- |
| Hook | {{t 0}}–{{t 2.2}} s | The question enters from both sides. |
| Step one | {{t 2.2}}–{{t 4.2}} s | Grind. |
| Step two | {{t 4.2}}–{{t 6.2}} s | Water temperature. |
| Step three | {{t 6.2}}–{{t 8.2}} s | Ratio. |
| Close | {{t 8.2}}–{{t 10}} s | Amber floods the frame; the call to save. |

## Motion

Numerals land with a small overshoot (`back.out(1.4)`); text sharpens without moving. Exits take 0.2 s at most.

## Do's and Don'ts

- **Do** put the number that matters in the numeral.
- **Do** keep notes to two lines.
- **Don't** put text in the bottom quarter of the frame.
- **Don't** change the layout between steps.
