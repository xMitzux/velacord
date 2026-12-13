import { build } from 'esbuild';
import { readFile } from 'node:fs/promises';

const FIX = ['ensureClassInitialized(env, classHandle);', "if (!name.startsWith('[')) ensureClassInitialized(env, classHandle);"];
const patchBridge = {
  name: 'patch-java-bridge',
  setup(b) {
    b.onLoad({ filter: /frida-java-bridge[\\/]lib[\\/]class-factory\.js$/ }, async (args) => {
      const src = await readFile(args.path, 'utf8');
      if (!src.includes(FIX[0])) throw new Error('frida-java-bridge changed: re-check the array-class fix');
      return { contents: src.replace(FIX[0], FIX[1]), loader: 'js' };
    });
  },
};

await build({
  entryPoints: ['bootstrap.js'],
  bundle: true,
  format: 'iife',
  platform: 'neutral',
  mainFields: ['module', 'main'],
  alias: { buffer: '@frida/buffer' },
  minifyWhitespace: true,
  minifySyntax: true,
  legalComments: 'none',
  plugins: [patchBridge],
  outfile: '../web/plugins/frida-bootstrap.js',
  logLevel: 'info',
});
