import { readFileSync } from 'node:fs';
import { defineConfig, type Plugin } from 'vite';

// three.js DRACOLoader makes static `new URL(...)` defaults for both decoder
// sets. The viewer uses the glTF set, so the build drops the default set to
// keep about 1.3 MB of files that the viewer never fetches out of `dist`.
const dracoDir = new URL('./node_modules/three/examples/jsm/libs/draco/', import.meta.url);
const unusedDracoSizes = new Set(
  ['draco_decoder.js', 'draco_decoder.wasm', 'draco_wasm_wrapper.js']
    .map(name => readFileSync(new URL(name, dracoDir)).byteLength),
);

function dropUnusedDraco(): Plugin {
  return {
    name: 'drop-unused-draco',
    generateBundle(_options, bundle) {
      for (const [name, output] of Object.entries(bundle)) {
        if (output.type !== 'asset' || !name.includes('draco_')) continue;
        const size = typeof output.source === 'string'
          ? Buffer.byteLength(output.source)
          : output.source.byteLength;
        if (unusedDracoSizes.has(size)) delete bundle[name];
      }
    },
  };
}

// Relative base so the built viewer loads its assets from the same folder.
export default defineConfig({
  base: './',
  plugins: [dropUnusedDraco()],
  build: {
    // The viewer runs from a local launcher, so a 1 MB entry chunk is an
    // acceptable trade-off: a vendor split would add requests without a
    // meaningful startup gain on localhost. Raise the limit to keep the build
    // quiet while still failing on a real regression.
    chunkSizeWarningLimit: 1100,
  },
});
