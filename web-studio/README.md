# HyperRattle Web Studio

Browser studio and embeddable `<hyperframes-player>` web component powered by `hyperframes-wasm`.

## Prerequisites

- Rust toolchain with the `wasm32-unknown-unknown` target
- `wasm-bindgen-cli` pinned to `0.2.100`
- `bun` (or `npm`) and `node`

## Clean Rebuild

Generated artifacts (`node_modules/`, `src/engine/pkg/`, and `dist/`) are ignored by git and rebuilt from source:

```bash
cd web-studio
bun install
bun run wasm   # builds hyperframes-wasm -> src/engine/pkg/ (runs wasm-opt -O3 + smoke render)
bun run build  # runs tsc --noEmit, Vite studio+player build, and standalone hyperframes-player.js build
```

Set `FAST=1 bun run wasm` during local iteration to skip release LTO and `wasm-opt`.

## Local Preview

```bash
cd web-studio
bun run dev      # Vite dev server
bun run preview  # Serve built dist/
```

Built outputs in `dist/`:

- `index.html`: Full HyperRattle Web Studio
- `player.html`: `<hyperframes-player>` demo and API page
- `hyperframes-player.js`: Standalone ES module web component with sibling worker and `.wasm` assets
