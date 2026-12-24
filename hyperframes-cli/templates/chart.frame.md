---
version: alpha
name: Winter trips
description: >
  Data story on a pale ground: gray-green bars and one deep green for the bar that matters.
unit: the frame, {{width}}×{{height}} at {{fps}} fps, {{duration}} s

colors:
  ground: "#f7f8f5"
  ink: "#14231d"
  accent: "#0a7d55"
  bar: "#b9c6bd"
  muted: "#55645c"

typography:
  number: { fontFamily: "Inter", fontSize: "{{u 400 360 360}}px", fontWeight: 900, lineHeight: 1, color: "{colors.accent}" }
  hero: { fontFamily: "Inter", fontSize: "{{u 190 172 172}}px", fontWeight: 900, lineHeight: 1, color: "{colors.ink}" }
  title: { fontFamily: "Inter", fontSize: "{{u 88 92 92}}px", fontWeight: 900, lineHeight: 1, color: "{colors.ink}" }
  value: { fontFamily: "Inter", fontSize: "{{u 68 64 68}}px", fontWeight: 900, lineHeight: 1, color: "{colors.ink}" }
  note: { fontFamily: "Inter", fontSize: "{{u 44}}px", fontWeight: 400, lineHeight: 1.25, color: "{colors.muted}" }

spacing:
  title-safe: "10% of the frame on every side"
---

# Winter trips

## Overview

The numbers are sample data, and the chart says so. Bars start at zero. A bar is {{h 5 3.75 8}} px high per thousand trips; keep that scale when you change a value, and move `top` with `height`.

## Scenes

| Scene | Time | What happens |
| --- | --- | --- |
| Question | {{t 0}}–{{t 2.4}} s | What the chart will answer. |
| Chart | {{t 2.4}}–{{t 7.5}} s | Bars rise in order; the last waits a beat, then lands. |
| Takeaway | {{t 7.5}}–{{t 10}} s | The ratio and what it means. |

## Motion

Bars grow from the baseline with `scaleY` on `expo.out`, {{t 0+0.08}} s apart. Values appear while their bar settles.

## Do's and Don'ts

- **Do** write the finding as the chart title.
- **Do** name the unit and the source.
- **Don't** cut the axis.
- **Don't** use the accent on more than one bar.
