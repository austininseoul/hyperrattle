# @hyperrattle/hyperframes-sdk

HyperFrames-compatible TypeScript API (Node 22+, Bun) over the native `hyperframes` binary.
The binary is found through the `binary` option, then `HYPERFRAMES_BIN`, then `PATH`.

## Switching over

Alias the reference packages in the bundler:

```js
// vite / esbuild
alias: {
  "@hyperframes/core": "@hyperrattle/hyperframes-sdk/core",
  "@hyperframes/parsers": "@hyperrattle/hyperframes-sdk/parsers",
  "@hyperframes/producer": "@hyperrattle/hyperframes-sdk/producer",
}
```

Only these parts of the reference are covered: clip timing, resolution presets, composition constants,
and `createRenderJob` / `executeRenderJob` (progress is 0 then 100; formats mp4, webm, mov, gif).

```ts
import { HyperRattleSession, elementAttributes, writeClipTiming } from "@hyperrattle/hyperframes-sdk";

const element = elementAttributes(html, "title"); // edits only the attributes it writes
writeClipTiming(element, { start: 2, duration: 3 });

await using session = await HyperRattleSession.open("my-video");
await session.patch({ op: "set_text", element_id: "title", text: "Hi" });
await session.render({ output: "my-video/out.mp4" });
```
