/** Frozen tug steering interventions. Train and seal every source before any walker is launched.
 * bun steering_center.ts fit NEW_DIR ORIGINAL_STEERING_STUDY_DIR
 * bun steering_center.ts walk DIR PANEL_BLAKE3 FROM TO    (seed indices, half open)
 * bun steering_center.ts cold DIR PANEL_BLAKE3           (first and last seeds, fresh process)
 * See steering_center_study.ts for wheel replay and paired analysis. */
import {appendFileSync, mkdirSync, readFileSync, writeFileSync} from 'node:fs';
import {join} from 'node:path';
import {digest, forward, freeze, reload, withSteeringBias, type Arm} from './steering_policy';
import {clipLength, seeds, summarize, type Point} from './steering_results';
import {native, train} from './steering_study';
import {bindings, extraStarts, setup, source, verify, walk, type Trial} from './steering_walk';

export const hash = (x: unknown) => digest(JSON.stringify(x));
const original = 'bac545549e0c3abfa2a509aa54bc4f0afe9be527c90147cffad9cd0687e3a178';
const offsets = [160000, 170000, 180000, 190000, 200000];
export const panel = offsets.flatMap(offset => seeds.map(seed => offset + seed));
export const stages = [96, 768] as const;
export const methods = ['augment', 'center30', 'center82', 'reflect', 'tied'] as const;
export type Method = typeof methods[number];
type Edit = 'center30' | 'center82';
type Model = ReturnType<typeof freeze>;
const speeds = {center30: .30, center82: .82};

/** Only output.bias[0] changes in the tensor payload. The header must change too:
 * the archive names the digest of the new tensors. Never estimate a bias from a robot. */
export function center(parent: Model, method: Edit) {
  if (!Object.hasOwn(speeds, method)) throw new Error('unknown calibration speed');
  const weights = reload(parent.bytes, parent.id), speed = speeds[method];
  const bias = forward(weights, [0, speed])[0];
  const edited = freeze(withSteeringBias(weights, -bias));
  return {parent: parent.id, speed, bias, id: edited.id, bytes: edited.bytes};
}

export function checkEdit(parent: Model, edit: ReturnType<typeof center>, method: Edit) {
  const expected = center(parent, method);
  if (edit.parent !== parent.id || edit.speed !== expected.speed || edit.bias !== expected.bias ||
      edit.id !== expected.id || !edit.bytes.equals(expected.bytes)) throw new Error('stale or incorrect steering edit');
  const weights = reload(edit.bytes, edit.id);
  const offset = 8 + Number(parent.bytes.readBigUInt64LE());
  const header = JSON.parse(parent.bytes.subarray(8, offset).toString());
  const start = offset + header['output.bias'].data_offsets[0];
  if (!parent.bytes.subarray(offset, start).equals(edit.bytes.subarray(offset, start)) ||
      !parent.bytes.subarray(start + 8).equals(edit.bytes.subarray(start + 8)) ||
      edit.bytes.readDoubleLE(start) !== parent.bytes.readDoubleLE(start) - edit.bias ||
      Math.abs(forward(weights, [0, edit.speed])[0]) > 1e-14) throw new Error('non-scalar steering edit');
  return weights;
}

function protocol() {
  const files = ['steering_center.ts', 'steering_support.ts', 'steering_policy.ts', 'steering_study.ts', 'steering_results.ts',
    '../../web/src/kitchen/frankensim_physics.ts', '../../web/src/kitchen/badas_edge.ts',
    '../../web/static/kitchen/pkg/frob_kitchen_wasm.js', '../../web/static/kitchen/pkg/frob_kitchen_wasm_bg.wasm'];
  return {original, panel, stages, methods, speeds, extraStarts, world: setup({expected: original}),
    hashes: files.map(file => [file, digest(readFileSync(join(import.meta.dir, file)))])};
}

const path = (dir: string, seed: number, steps: number, name: string) =>
  join(dir, [seed, name, steps / clipLength].join('-') + '.safetensors');
const read = (file: string, id: string) => ({bytes: readFileSync(file), id});
const manifest = (dir: string) => join(dir, 'panel.json');
type RecordPoint = {seed: number; steps: number; raw: string; tied: string; augment: string;
  edits: Record<Edit, Omit<ReturnType<typeof center>, 'bytes'>>; passes: Record<'augment' | 'tied', Point['passes']>};

async function fit(dir: string, base: string) {
  source(base, original);
  const fixed = protocol(), plant = await native(), points: RecordPoint[] = [];
  const slots = seeds.slice();
  mkdirSync(dir);
  const save = (name: string, bytes: Buffer) => writeFileSync(join(dir, name), bytes, {flag: 'wx'});
  try {
    for (const offset of offsets) {
      // The unmodified trainer rotates its evaluation order by position in the cohort.
      seeds.splice(0, seeds.length, ...slots.map(s => s + offset));
      const cohort = seeds.map(seed => train(plant, seed, save, event =>
        appendFileSync(join(dir, 'source.jsonl'), JSON.stringify(event) + '\n')));
      summarize(cohort.flatMap(r => r.rows));
      for (const {rows, valid} of cohort) {
        if (!valid) throw new Error('failed source control for ' + rows[0]!.seed);
        for (const steps of stages) {
          const pick = (arm: Arm) => rows.find(p => p.steps === steps && p.arm === arm)!;
          const {seed, model: augment} = pick('augment');
          const parent = read(path(dir, seed, steps, 'augment'), augment);
          const edit = (method: Edit) => {
            const {bytes, ...metadata} = center(parent, method);
            const file = path(dir, seed, steps, method);
            writeFileSync(file, bytes, {flag: 'wx'});
            checkEdit(parent, {...metadata, bytes: readFileSync(file)}, method);
            return metadata;
          };
          points.push({seed, steps, raw: pick('raw').model, tied: pick('tied').model, augment,
            edits: {center30: edit('center30'), center82: edit('center82')},
            passes: {augment: pick('augment').passes, tied: pick('tied').passes}});
        }
      }
      console.log('frozen', offset, points.length);
    }
  } finally {
    seeds.splice(0, seeds.length, ...slots);
    plant.free?.();
  }
  const bytes = JSON.stringify({protocol: fixed, points});
  writeFileSync(manifest(dir), bytes, {flag: 'wx'});
  console.log(JSON.stringify({pin: digest(bytes), original, points: points.length, world: fixed.world.wasm}));
}

export function open(dir: string, pin: string): RecordPoint[] {
  const bytes = readFileSync(manifest(dir));
  if (digest(bytes) !== pin) throw new Error('changed panel');
  const data = JSON.parse(bytes.toString()), points: RecordPoint[] = data.points;
  if (hash(data.protocol) !== hash(protocol()) || points.length !== panel.length * stages.length ||
      points.some((p, i) => p.seed !== panel[Math.floor(i / stages.length)] || p.steps !== stages[i % stages.length])) {
    throw new Error('incompatible experiment or seed order');
  }
  return points;
}

export function headsFor(dir: string, p: RecordPoint) {
  const file = (name: string) => path(dir, p.seed, p.steps, name);
  const parent = read(file('augment'), p.augment);
  const heads = new Map<string, Float64Array>();
  for (const m of ['augment', 'tied', 'raw'] as const) heads.set(p[m], reload(readFileSync(file(m)), p[m]));
  for (const m of ['center30', 'center82'] as const) {
    heads.set(p.edits[m].id, checkEdit(parent, {...p.edits[m], bytes: readFileSync(file(m))}, m));
  }
  return heads;
}

/** The original controller calls its guarded single-forward path 'tied'. Use that path
 * for a scalar edit too, so losing context takes the exact same raw backup on that tick.
 * The experiment method and digest distinguish this from tied training in every record. */
export function dispatch(p: RecordPoint, method: Method) {
  const arm: Arm = method === 'augment' ? 'augment' : method === 'reflect' ? 'paired' : 'tied';
  const model = method === 'reflect' ? p.augment : method === 'center30' || method === 'center82'
    ? p.edits[method].id : p[method];
  return {arm, model, raw: p.raw};
}

export function* trials(p: RecordPoint) {
  const i = panel.indexOf(p.seed);
  if (i < 0) throw new Error('unregistered seed');
  for (const body of ['g1', 'optimus'] as const) {
    for (let start = 0; start < (i < seeds.length ? 8 : 4); start++) {
      for (let j = 0; j < methods.length; j++) {
        const method = methods[(i + start + j) % methods.length]!;
        const trial: Trial = {seed: p.seed, steps: p.steps, body, start, condition: 'dry', frame: 'support',
          ...dispatch(p, method)};
        yield {method, trial};
      }
    }
  }
}

export const shard = (dir: string, seed: number, cold = false) =>
  join(dir, (cold ? 'cold-' : 'walk-') + seed + '.jsonl');

async function run(dir: string, pin: string, indices: number[], cold: boolean) {
  const points = open(dir, pin), b = await bindings();
  for (const index of indices) {
    const seed = panel[index]!, file = shard(dir, seed, cold);
    writeFileSync(file, '', {flag: 'wx'});
    const ids = [];
    for (const p of points.filter(p => p.seed === seed)) {
      const heads = headsFor(dir, p);
      for (const {method, trial} of trials(p)) {
        const row = walk(b, trial, heads);
        ids.push(verify(row, trial, heads).digest);
        appendFileSync(file, JSON.stringify({pin, method, row}) + '\n');
      }
    }
    console.log(JSON.stringify({seed, cold, runs: ids.length, digest: hash(ids)}));
  }
}

if (import.meta.main) {
  const [op, dir, pin, from, to, ...extra] = process.argv.slice(2);
  if (!dir || !pin || extra.length) throw new Error('expected fit DIR SOURCE or walk DIR PIN FROM TO or cold DIR PIN');
  if (op === 'fit' && !from) await fit(dir, pin);
  else if (op === 'cold' && !from) await run(dir, pin, [0, panel.length - 1], true);
  else if (op === 'walk' && from && to && Number.isInteger(+from) && Number.isInteger(+to) &&
      +from >= 0 && +to <= panel.length && +from < +to) {
    await run(dir, pin, Array.from({length: +to - +from}, (_, i) => +from + i), false);
  } else throw new Error('invalid steering centering operation or seed range');
}
