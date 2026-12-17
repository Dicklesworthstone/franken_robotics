import {expect, test} from 'bun:test';
import {actor, fits, learner, methods, orbitReadout, source} from './steering_orbit';
import {paired} from './steering_orbit_results';
import {panel, schedule, stages} from './steering_orbit_study';
import {centreline, defect, forward, freeze, initial, learn, project, reload, tie, width,
  type Observation, type Sample} from './steering_policy';
import {bodies, clipLength, clips, seeds, ticks} from './steering_results';
import {controller, demonstrations, heldOut, native, track} from './steering_study';
import {bindings, verify, walk, type Trial} from './steering_walk';

const clip: Sample[] = [
  {input:[.7,.28],label:[.42,.61,0]}, {input:[-.16,.4],label:[-.13,.72,.2]},
  {input:[.5,.61],label:[.4,.58,.01]}, {input:[.3,.67],label:[.27,.62,.04]},
];
const probes: Observation[] = [[0,0],[0,.3],[.6,.2],[-.81,.9],[2,-.4]];
const seed = seeds[0]!;

test('fixed cohort, support starts and disturbance denominators', () => {
  expect(panel).toEqual([...seeds,...[210000,220000,230000,240000,250000].flatMap(o => seeds.map(s => s+o))]);
  expect(new Set(panel).size).toBe(60);
  expect(stages).toEqual([12,96,768]);
  for (const steps of stages) {
    const rows = schedule(steps);
    expect(rows.filter(r => r.condition === 'dry')).toHaveLength(88);
    expect(rows.filter(r => r.condition !== 'dry')).toHaveLength(steps === 96 ? 0 : 8);
    expect(new Set(rows.map(r => JSON.stringify(r))).size).toBe(rows.length);
    expect(rows.every(r => r.condition === 'dry' || (r.start === 0 && ['B','R'].includes(r.m)))).toBe(true);
  }
});

test('paired changes, whole-seed resampling and safety veto cannot be hidden in the mean', () => {
  const cohort = [11,23];
  const block = cohort.flatMap(seed => [0,1,2,3].map(start => ({m:'B' as const,seed,start,steps:12,
    body:'g1',pass:true,slip:0,falls:0,qpFailures:0,overS:0})));
  const baseline = block.map(p => ({...p,m:'U' as const,pass:false}));
  expect(paired(block,baseline,cohort,4).clears).toBe(true);
  const mixed = baseline.map(p => ({...p,pass:p.seed===11}));
  const comparison = paired(block,mixed,cohort,4);
  expect(comparison.changes).toHaveLength(4);
  expect(comparison.gain).toEqual({estimate:.5,low:0,high:1});
  for (const fault of ['slip','falls','overS','qpFailures'] as const) {
    const mutation = block.map((p,i) => i ? p : {...p,[fault]:1});
    const result = paired(mutation,baseline,cohort,4);
    expect(result.clears).toBe(false);
    expect(result.regressions).toHaveLength(1);
    expect(result.newSlip+result.newFall+result.newOverage+result.newFailure).toBe(1);
  }
  expect(() => paired(block,baseline.slice(1),cohort,4)).toThrow();
  expect(() => paired(block,[...baseline].reverse(),cohort,4)).toThrow();
  expect(() => paired(block,baseline.map(p => ({...p,slip:NaN})),cohort,4)).toThrow();
});

const fit = (m: typeof fits[number], data = clip) => {
  const f = learner(seed,m);
  f.update(data);
  return f.snapshot();
};

test('one feature call, online prefixes, exact signs, unrestricted mirror oracle', () => {
  const f = orbitReadout(seed), e = learner(seed,'E');
  const frozen = initial(seed);
  tie(frozen);
  let n = 0;
  for (const batch of [clip.slice(0,1),clip.slice(1),clip]) {
    f.update(batch);
    e.update(batch);
    n += batch.length;
    const w = f.snapshot(), ref = e.snapshot();
    expect(f.calls()).toBe(n);
    expect(e.calls()).toBe(2*n);
    expect(w.slice(0,3*width)).toEqual(frozen.slice(0,3*width));
    expect(Math.max(...w.map((x,i) => Math.abs(x-ref[i]!)))).toBeLessThan(1e-10);
    for (const [y,v] of probes) {
      const a = forward(w,[y,v]);
      expect(defect(a,forward(w,[-y,v]))).toBeLessThan(1e-14);
      if (y === 0) expect(a[0]).toBe(0);
    }
    w.fill(NaN);
  }
  expect(f.snapshot()).toEqual(fit('B',clip.concat(clip)));
  const opposite = fit('B',clip.map(({input:[y,v],label:[s,t,b]}) => ({input:[-y,v],label:[-s,t,b]})));
  expect(opposite).toEqual(fit('B'));
});

test('rank-one repeated example has analytic shrinkage and unpenalized intercepts', () => {
  const sample = clip[0]!, data = Array<Sample>(12).fill(sample);
  const h = new Float64Array(width);
  const w = fit('B',data);
  const [s,t,b] = forward(w,sample.input,h);
  let norm = 0;
  for (let i=0; i<width; i+=2) norm += (h[i]!-h[i+1]!)**2/2;
  const expected = (ridge: number) => sample.label[0]*norm/(norm+ridge);
  expect(s).toBeCloseTo(expected(.001),12);
  for (const wrong of [.002,.0005,.001/12]) expect(Math.abs(s-expected(wrong))).toBeGreaterThan(1e-5);
  expect(t).toBeCloseTo(sample.label[1],12);
  expect(b).toBeCloseTo(sample.label[2],12);
  expect(forward(fit('B',[{input:[0,0],label:[1,.2,.3]}]),[0,0])).toEqual([0,.2,.3]);
});

test('projection after ordinary fitting is a different estimator, F takes no labels and L charges both weights', () => {
  const one = fit('U'), both = fit('B');
  expect(probes.some(x => Math.abs(project(p => forward(one,p),x)[0]-forward(both,x)[0])>.001)).toBe(true);
  const f = learner(seed,'F'), l = learner(seed,'L');
  expect(() => f.update(clip)).toThrow();
  l.update([clip[0]!]);
  const x = Math.tanh(.7);
  expect(forward(f.snapshot(),[.7,.28])).toEqual([x,1,0]);
  expect(forward(l.snapshot(),[.7,.28])[0]).toBeCloseTo(.42*x*x/(x*x+.0005),13);
  expect(f.calls()).toBe(0);
  for (const [m,arm] of [['R','raw'],['G','augment'],['D','tied']] as const) {
    const w = initial(seed);
    if (m === 'D') tie(w);
    learn(w,clip,arm);
    expect(fit(m)).toEqual(w);
  }
});

test('invalid clips do not partially update, invalid heads and backup substitutions fail', () => {
  const f = orbitReadout(seed);
  expect(() => f.snapshot()).toThrow();
  f.update(clip);
  const before = f.snapshot();
  for (const data of [[], [...clip,{input:[0,NaN],label:[1,1,1]}], [...clip,{input:[0,1],label:[Infinity,1,1]}]] as Sample[][]) {
    expect(() => f.update(data)).toThrow();
    expect(f.snapshot()).toEqual(before);
  }
  const a = freeze(before), r = freeze(fit('R'));
  expect(reload(a.bytes,a.id)).toEqual(before);
  expect(() => reload(a.bytes,r.id)).toThrow();
  expect(() => reload(r.bytes,a.id)).toThrow();
  a.bytes[a.bytes.length-1]! ^= 1;
  expect(() => reload(a.bytes,a.id)).toThrow();
});

test('checked tug prefixes agree on held-out native commands and use raw on the first broken sample', async () => {
  const plant = await native();
  try {
    const data = demonstrations(plant,seed), b = orbitReadout(seed), e = learner(seed,'E');
    const r = learner(seed,'R');
    for (const [i,d] of data.entries()) {
      for (const f of [b,e,r]) f.update(d.samples);
      if (!clips.includes(i+1)) continue;
      const model = freeze(b.snapshot()), w = reload(model.bytes,model.id);
      const other = e.snapshot(), raw = r.snapshot();
      for (const body of bodies) {
        const policy = controller(w,actor('B'),body,raw);
        let diff = 0;
        const route = track(plant,body,heldOut[0]!, (x,ctx) => {
          const a = policy.decide(x,ctx), ref = forward(other,x);
          diff = Math.max(diff,...a.map((y,j) => Math.abs(y-ref[j]!)));
          return a;
        });
        expect(Number.isFinite(route.progress)).toBe(true);
        expect(diff).toBeLessThan(1e-10);
        expect(policy.counts()).toEqual({calls:ticks,fallback:0});
        const ctx = centreline(body);
        for (const m of methods) {
          const p = controller(w,actor(m),body,raw);
          p.decide([.3,.7],ctx);
          const y = p.decide([.3,.7],{...ctx,payloadY:.12});
          const guarded = ['B','E','P','Q','D','F','L'].includes(m);
          expect(y).toEqual(forward(guarded ? raw : w,[.3,.7]));
          expect(p.counts()).toEqual({calls:m === 'P' || m === 'Q' ? 3 : 2,fallback:Number(guarded)});
          expect(source(m)).toBe(m === 'P' ? 'U' : m === 'Q' ? 'A' : m);
        }
      }
    }
    expect(b.calls()).toBe(clips.at(-1)!*clipLength);
  } finally {
    plant.free?.();
  }
});

test('actual support-frame commands, sign mutation and wet fallback', async () => {
  const b = await bindings(), w = fit('B'), r = fit('R');
  const heads = new Map([['B',w],['R',r]]);
  for (const body of ['g1','optimus'] as const) for (const condition of ['dry','wet'] as const) {
    const trial: Trial = {seed,steps:clipLength,body,condition,start:0,arm:actor('B'),model:'B',raw:'R',frame:'support'};
    const row = walk(b,trial,heads,8);
    expect(verify(row,trial,heads,8).outcome.fallback).toBe(condition === 'wet' ? 8 : 0);
    expect(row.trace[0]!.action).toEqual(forward(condition === 'wet' ? r : w,row.trace[0]!.input));
    expect(row.trace[0]!.issued).toBeDefined();
    row.trace[0]!.action[0] *= -1;
    expect(() => verify(row,trial,heads,8)).toThrow();
  }
},30000);
