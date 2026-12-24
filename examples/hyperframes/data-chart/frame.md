---
name: data-chart
canvas: { width: 1920, height: 1080, fps: 30, duration: 6 }
colors:
  bg: "#0A0D14"
  surface: "#121722"
  line: "#232B3B"
  text: "#F5F7FF"
  muted: "#8B94A9"
  blue: "#335CFF"
  pink: "#FB4BA3"
  orange: "#FF8447"
fonts:
  sans: Inter
  mono: JetBrains Mono
spacing: { xs: 8, sm: 16, md: 24, lg: 48, xl: 96 }
safe_area: { top: 72, right: 96, bottom: 72, left: 96 }
---

# Frame

Dark keynote surface. Blue is the primary series, pink the line chart, orange the highlight.
Numbers are always JetBrains Mono with tabular numerals. Entrances finish by 2.4 s; data moves 2.6–4.8 s.
Tokens are consumed as `var(--name, fallback)` in `index.html`.
