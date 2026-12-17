import {expect,test} from 'bun:test';
import {centreline, forward, freeze, initial, tie, type Context, type Observation} from './steering_policy';
import {compactSize,denseSize,expand,loadActor,loadInference,pack,walkerActor} from './steering_compact';
import {order,pairedSavings} from './steering_compact_study';
import {heldOut,native,track} from './steering_study';
import {bindings,verify,walk,type Trial} from './steering_walk';

const base = initial(71), w = base.slice();
tie(w);
const model = freeze(w), raw = freeze(base);
const x: Observation = [.28,.63];

test('each method occupies each position twice and paired savings respect matched order', () => {
  const rotated = Array.from({length:6},(_,i) => order(i));
  expect(new Set(rotated.map(r => r.join('/'))).size).toBe(6);
  for (const method of ['compact','dense','fused']) for (let i = 0; i < 3; i++) {
    expect(rotated.filter(row => row[i]===method)).toHaveLength(2);
  }
  expect(pairedSavings([.5,5,50],[1,10,100])).toEqual({estimate:.5,low:.5,high:.5});
  expect(pairedSavings([.9,11,90],[1,10,100]).low).toBeLessThan(0);
  expect(() => pairedSavings([1,2],[1])).toThrow('unpaired');
  expect(() => pairedSavings([1],[0])).toThrow('unpaired');
  expect(() => pairedSavings([Infinity],[1])).toThrow('unpaired');
});

test('the dense C2 projector is orthogonal with trace 50 and its image round-trips bitwise', () => {
  expect(denseSize).toBe(99);
  expect(compactSize).toBe(50);
  const columns = Array.from({length:denseSize},(_,j) => {
    const e = new Float64Array(denseSize);
    e[j] = 1;
    tie(e);
    const f = e.slice();
    tie(f);
    expect(f).toEqual(e);
    expect(freeze(expand(pack(e))).bytes.equals(freeze(e).bytes)).toBeTrue();
    return e;
  });
  expect(columns.every((c,i) => c.every((v,j) => v===columns[j]![i]))).toBeTrue();
  expect(columns.reduce((rank,c,i) => rank+c[i]!,0)).toBe(compactSize);
  expect(pack(w).byteLength).toBe(400);
  expect(pack(w).byteLength+base.byteLength).toBe(1192);
  expect(freeze(expand(pack(w))).id).toBe(model.id);
});

test('do not silently project a corrupt bias, sign, hidden pair, header, ID or raw fallback', () => {
  for (const i of [0,1,16,17,18,19,48,51,52,67,68,83,84,98]) {
    const wrong = w.slice();
    wrong[i] = wrong[i]===0 ? 1e-18 : -wrong[i]!;
    expect(() => loadInference('compact',freeze(wrong))).toThrow('fixed subspace');
  }
  const changed = Buffer.from(model.bytes);
  const at = changed.indexOf('"shape":[16,2]');
  expect(at).toBeGreaterThan(0);
  changed[at+10] = 53;
  expect(() => loadInference('compact',{...model,bytes:changed})).toThrow('layout');
  expect(() => loadActor('compact','ackermann',model,{...raw,id:model.id})).toThrow('identity');
  expect(() => loadActor('compact','ackermann',{...model,id:raw.id},raw)).toThrow('identity');
  expect(() => pack(w.slice(1))).toThrow('dense');
  expect(() => expand(pack(w).fill(NaN,3,4))).toThrow('compact');
  expect(() => pack(w.slice().fill(Infinity,23,24))).toThrow('dense');
  expect(() => walkerActor('compact',model,raw)(w,'paired','ackermann',base)).toThrow('binding');
  expect(() => walkerActor('compact',model,raw)(w,'tied','ackermann',w)).toThrow('binding');
});

test('preserve arithmetic including signed inputs and isolate the compiled head from its caller', () => {
  const bytes = Buffer.from(model.bytes);
  const evals = (['dense','fused','compact'] as const).map(m => loadInference(m,{...model,bytes}));
  bytes.fill(255);
  for (const y of [-2,-.12,-Number.MIN_VALUE,-0,0,.24,1.21]) for (const v of [-.1,0,.4,1.15]) {
    const sample: Observation = [y,v];
    const reference = forward(w,sample);
    for (const run of evals) expect(run(sample).every((z,i) => Object.is(z,reference[i]))).toBeTrue();
  }
  for (const run of evals) {
    expect(() => run([NaN,.13])).toThrow('input');
    expect(() => run([1,Infinity])).toThrow('input');
  }
  const arbitrary = loadInference('fused',raw);
  expect(arbitrary(x)).toEqual(forward(base,x));
});

test('back out to a raw decision on context loss and reject incompatible or stale samples before counting', () => {
  const ctx = centreline('ackermann');
  const h = loadActor('compact','ackermann',model,raw);
  const invalid: Partial<Context>[] = [{calibration:'previous'},{sensorY:.1},{payloadY:-.1},{goalY:.2},
    {terrain:'patch'},{contact:'bumper'},{body:'diff-drive'}];
  expect(h.at(6,6,x,ctx)).toEqual(forward(w,x));
  expect(() => h.at(7,6,x,ctx)).toThrow('stale');
  expect(() => h.at(-1,-1,x,ctx)).toThrow('stale');
  expect(() => h.decide(x,{...ctx,sensorY:NaN})).toThrow('context');
  expect(() => h.decide(x,{...ctx,channels:['camera',...ctx.channels.slice(1)]})).toThrow('chiral');
  expect(() => h.decide(x,{...ctx,signs:[1,1,-1,1,1]})).toThrow('signed');
  expect(() => h.decide([.4,NaN],{...ctx,terrain:'patch'})).toThrow('input');
  expect(h.counts()).toEqual({calls:1,fallback:0});
  for (const changed of invalid) expect(h.decide(x,{...ctx,...changed})).toEqual(forward(base,x));
  expect(h.decide(x,ctx)).toEqual(forward(w,x));
  expect(h.counts()).toEqual({calls:invalid.length+2,fallback:invalid.length});
});

test('consume the compact action in two chassis and both real walker control loops', async () => {
  const plant = await native();
  try {
    for (const body of ['ackermann','diff-drive'] as const) for (const wet of [false,true]) {
      const a = loadActor('compact',body,model,raw);
      const r = track(plant,body,heldOut[0]!,a.decide,wet);
      expect(r).toEqual(track(plant,body,heldOut[0]!,z => forward(wet?base:w,z),wet));
      expect(a.counts()).toEqual({calls:150,fallback:wet?150:0});
    }
  } finally { plant.free?.(); }
  const b = await bindings(), heads = new Map([[model.id,w],[raw.id,base]]);
  for (const body of ['g1','optimus'] as const) {
    const t: Trial = {body,start:0,arm:'tied',condition:'load',frame:'support',
      seed:71,steps:0,model:model.id,raw:raw.id};
    const direct = walk(b,t,heads,72);
    const trial = walk(b,t,heads,72,walkerActor('compact',model,raw));
    expect(verify(trial,t,heads,72).digest).toBe(direct.digest);
    expect(trial.outcome.fallback).toBe(12);
    expect(trial.outcome.firstFallback).toBe(60);
  }
},60000);
