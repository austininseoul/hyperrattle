---
version: alpha
name: Blank
description: >
  A quiet starting point: warm paper, near-black type and one blue accent.
unit: the frame, {{width}}×{{height}} at {{fps}} fps, {{duration}} s

colors:
  ground: "#f3f1ec"
  ink: "#17181a"
  accent: "#1f4bd8"

typography:
  display: { fontFamily: "Inter", fontSize: "{{u 160 116 116}}px", fontWeight: 900, lineHeight: 1, color: "{colors.ink}" }

spacing:
  title-safe: "10% of the frame on every side"
---

# Blank

## Overview

One line of type on an empty ground. Replace these values with the look of the film before adding scenes; `index.html` declares the same colors in `:root`.

## Scenes

| Scene | Time | What happens |
| --- | --- | --- |
| Title | {{t 0}}–{{t 5}} s | The rule draws, the title sharpens and holds. |

## Motion

Arrivals decelerate (`expo.out`, `power4.out`). A landed title stays still.

## Do's and Don'ts

- **Do** keep text left-aligned to the rule.
- **Do** use the accent for one thing per frame.
- **Don't** add a second accent color.
- **Don't** loop or float a title that has landed.
