// bun tools/kitchen_demo/build_equipment.mjs [path to frankensim]
// Bake the donor's browser-only fixture builders into a portable ES module. Ordinary site builds
// use the checked-in module and do not depend on a particular layout of sibling checkouts.
import {execFileSync} from 'node:child_process';
import {mkdirSync, writeFileSync} from 'node:fs';
import {createRequire} from 'node:module';
import {dirname, resolve} from 'node:path';
import {fileURLToPath} from 'node:url';

const root = fileURLToPath(new URL('../..', import.meta.url));
const donor = resolve(process.argv[2] ?? resolve(root, '../frankensim'));
const tree = 'b7242056d5e64723ee9a455d130d1ed36dcac118'; // apps/kitchen-web/src/three/models
const license = execFileSync('git', ['-C', donor, 'cat-file', 'blob', '3d414da6ff83defe084707be6030866e8a7fb794'], {encoding: 'utf8'});
const require = createRequire(new URL('../../web/package.json', import.meta.url));
const esbuild = require('esbuild');
function source(path) {
  const input = execFileSync('git', ['-C', donor, 'show', `${tree}:${path}.ts`], {encoding: 'utf8'});
  if (path === 'cooking') {
    // Keep the one-inch griddle plate and its supports at this installation's measured cooking height.
    const original = "const top = 0.305; // the cooking surface";
    if (input.split(original).length !== 2) throw new Error('Unexpected donor griddle height');
    return input.replace(original, "const top = e.platenHeightM ?? 0.305; // the cooking surface");
  }
  if (path === 'ovens') {
    // The working combi's dressing bay occupies the original encoder position. Mount the donor's
    // intact dial, backing glass, USB cover and indicator on the steel below that opening.
    const original = 'const dialY = sTop - shh - 0.075;';
    if (input.split(original).length !== 2) throw new Error('Unexpected donor encoder placement');
    return input.replace(original, 'const dialY = e.dialHeightM ?? sTop - shh - 0.075;');
  }
  if (path !== 'cold') return input;
  // Commissary ingredients belong to the meal ledger. The source exhibit dresses its wire shelves
  // with baked cartons and cans; use its bare shelving option at both side-wall placements.
  const stock = ['stock: [s], fill:', 'stock: [wallR], fill:'];
  for (const option of stock) {
    if (input.split(option).length !== 2) throw new Error('Unexpected donor cold-room stock option: ' + option);
  }
  const pantry = 'wireShelving(s, e.w, e.d, e.h, { stock, fill: 0.8, seed: 11 });';
  if (input.split(pantry).length !== 2) throw new Error('Unexpected donor pantry shelf installation');
  return input.replace(stock[0], 'stock: null, fill:').replace(stock[1], 'stock: null, fill:')
    .replace(pantry, 'wireShelving(s, e.w, e.d, e.h, { stock: e.shelfTiersM ? undefined : stock, tiers: e.shelfTiersM, fill: 0.8, seed: 11 });');
}
const result = await esbuild.build({
  stdin: {
    contents: "import './hotline'; import './cooking'; import './ovens'; import './cold'; import './support'; export {buildFixture} from './index';",
    sourcefile: 'commissary-equipment.ts',
  },
  // The donor brushes its control dials and rating labels with Math.random. The robots' cameras see them, so every page
  // load must paint them alike or a seeded evaluation cannot repeat (frob-kitchen-closed-loop-paired-study-m4hun).
  define: {'Math.random': 'paintRandom'},
  banner: {js: `// Generated from FrankenSim kitchen-web models tree ${tree} by tools/kitchen_demo/build_equipment.mjs\n/*\n${license.trim()}\n*/
let paintState = 0;
function paintRandom() {
  paintState = paintState + 0x6d2b79f5 | 0;
  let t = Math.imul(paintState ^ paintState >>> 15, 1 | paintState);
  t = t + Math.imul(t ^ t >>> 7, 61 | t) ^ t;
  return ((t ^ t >>> 14) >>> 0) / 4294967296;
}`},
  bundle: true,
  write: false,
  format: 'esm',
  platform: 'browser',
  target: 'es2022',
  external: ['three', 'three/*'],
  plugins: [{
    name: 'frankensim-source',
    setup(build) {
      build.onResolve({filter: /^\.\/[\w]+$/}, ({path}) => ({path: path.slice(2), namespace: 'frankensim'}));
      build.onLoad({filter: /.*/, namespace: 'frankensim'}, ({path}) => ({
        contents: source(path),
        loader: 'ts',
      }));
    },
  }],
});
const destination = resolve(root, 'web/static/kitchen/fixtures/kitchen_web_models.mjs');
mkdirSync(dirname(destination), {recursive: true});
writeFileSync(destination, result.outputFiles[0].contents);
