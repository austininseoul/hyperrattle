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

const session = await HyperRattleSession.open("my-video");
try {
  await session.patch({ op: "set_text", element_id: "title", text: "Hi" });
  await session.render({ output: "my-video/out.mp4" });
} finally {
  await session.close();
}
```

`await using session = await HyperRattleSession.open("my-video")` closes the session by itself. It needs
TypeScript 5.2+, Bun, or Node 24+; plain JavaScript on Node 22 cannot parse it.

## Paths

- Relative paths resolve against the `cwd` option, by default the working directory of the process. This holds for
  `renderComposition`, `snapshotComposition` and the session's `open`, `render` and `snapshot`.
- A session may read the project's directory, and write there and in `cwd`. Pass `readRoots` and `writeRoots` to
  change that, for example to `open` a second project; anything outside gives an `access-denied` error.
- `callTool` passes its arguments on unchanged, so give it absolute paths.
- `renderComposition({ html })` without `output` writes a new file in `renders/` under `baseDir`, or under `cwd`.

## Aborting

Every call takes a `signal`. An aborted call rejects at once with the signal's reason (an `AbortError` by default).
In a session the server is asked to stop but may have finished already: an aborted edit can be applied. Check
`session.html()` before you repeat it.

## Warnings

`info`, `timeline`, renders, snapshots and edits carry `warnings`. Show them: a build whose bridge cannot read HTML
elements reports an empty composition and says so only there. `lintComposition` reports the same as a finding with
the code `bridge-unavailable`.
