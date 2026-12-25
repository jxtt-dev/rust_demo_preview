# Rust Demo Preview Viewer

The viewer opens `.rustpack` files
([docs/rustpack-format.md](../docs/rustpack-format.md)), `.rustreplay` archives,
and `.dem` recordings that the launcher decodes while they play
([docs/live-playback.md](../docs/live-playback.md)). React owns the
interface. Three.js owns the scene and GPU resources. Replay decoding runs in a
worker.

## Development

Use Node.js 22.13 or newer (the minimum in `package.json`).

```powershell
npm ci
npm run dev
```

Prepared models and their catalog belong in `public\assets`. These large files
are not tracked in Git.

The development server cannot decode a `.dem` file. For that, run `npm run build`
and serve the result with the launcher, or with its `--serve` mode
([docs/live-playback.md](../docs/live-playback.md#test-server)).

`package.json` uses two TypeScript packages on purpose:

- `@typescript/native` is TypeScript 7.0.2. The `typecheck` and `build` scripts
  run its compiler directly (`node node_modules/@typescript/native/bin/tsc`).
- `typescript` is an alias of `@typescript/typescript6`. It exists only because
  `typescript-eslint` 8.73 supports TypeScript below 6.1. Lint uses it.

Do not depend on the `tsc` command of `node_modules/.bin`: it resolves to the
native compiler here, but the alias makes that fragile.

## Timing mode

Add `?benchmark` to the viewer URL to log playback timing to the browser
console. Any value enables the mode, so `?benchmark=0` also enables it. The mode
prints one `benchmark {json}` line per timing event with `console.info`, for
frame pacing and worker timing.

Optional parameters:

- `speed` sets the starting playback rate. Use a speed preset, for example
  `speed=10`. The selector still changes the rate during the run. An unknown
  value falls back to the default rate.
- `autoplay=1` starts playback 100 ms after the replay is ready.

## Code ownership

| Area | Responsibility |
| --- | --- |
| `src\replay` | Archive contract, validation, live demo reader, event reducer, worker client, and log exporter |
| `src\scene` | Three.js models, instancing, poses, terrain, labels, camera, and prefab definitions |
| `src\state` | UI store, playback controller, clock, keyboard shortcuts, and player domain logic |
| `src\viewTypes.ts` | Shared view-toggle, player-label, render-category, and scene-visual types |
| `src\components` | Flat React component tree (`App.tsx`, shared primitives in `ui.tsx`, and panel components) |
| `src\utils.ts` | Shared pure utilities (time, formatting, downloads, clan colors, inventory helpers) |
| `src\styles.css` | Theme variables and application layout |
| `src\main.tsx` | Entry point that mounts `<App />` and wires the scene and controller |

Per-frame camera text stays out of React state.

The replay layer must not import React, scene, or component modules. It uses
browser platform APIs directly: the worker protocol uses `Worker`,
`MessageChannel`, and `Blob`, and the log exporter downloads a `Blob`. Panel
state and export rules stay out of rendering systems. Import a module from its
owner.

## State and update rates

- The recorded replay state is authoritative. Exports use this state, not the
  visible subset of the scene.
- Scene positions and interpolation are derived data. Do not write them back to
  the replay state.
- The animation loop updates the camera and scene independently of React.
- Panel updates are bounded. Do not copy the full entity map into React state
  on each animation frame.
- Pausing does not cancel an advance that is already in flight. Apply that reply
  before the next step, so the worker cursor and the displayed cursor stay
  equal. A cancelled seek sends a `cancel` message to the worker.
- An advance request carries the client cursor (`afterSeq`). When the worker
  cursor differs, the worker sends the state of a seek instead.
- A seek reply holds only the rows that differ from the last state that the
  worker sent. The client therefore applies every reply to its row list
  (`src\replay\rowMirror.ts`), also a stale one that it does not publish.
  Unchanged rows keep their object, so the scene can skip them by identity.
- A new session must reject replies from an old session. A newer seek must reject
  stale replies from an earlier request.

Native (game) positions and renderer positions use different bases. Keep
conversions explicit at rendering and picking boundaries.

## Verification

```powershell
npm test
npm run typecheck
npm run lint
npm run build
```

`npm run verify` runs all four checks.

Keep the archive conformance and renderer tests when changing module boundaries.
Use controller tests for clock and request behavior.

`tests\unit\conformance.ts` loads the shared fixture
`crates\core\tests\fixtures\conformance.json` across the project boundary. The
fixture is deliberately shared with the Rust tests: one input format for both
validators. `tests\unit\limits.test.ts` also reads
`crates\core\src\limits.rs` and checks that every viewer limit equals its Rust
value.
