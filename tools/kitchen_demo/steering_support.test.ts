import {expect, test} from 'bun:test';
import {digest, freeze, initial, tie, type Arm} from './steering_policy';
import {arms, clipLength, clips, seeds} from './steering_results';
import {bindings, schedule, verify, walk, type Trial} from './steering_walk';
import {controller} from './steering_study';
import {plans} from './steering_frames';
import {pricedPlan} from './steering_backup';
import {transport, type Soles} from './steering_support';

const q = (yaw: number) => [Math.cos(yaw/2), 0, 0, Math.sin(yaw/2)];
const soles = (a: number,b = a): Soles => ({body: 'g1', build: 1, q: [q(a),q(b)], time: 1, fallen: false, slips: 0});
const both = [[1,110],[1,90]];
const request = {vx: .24, omega: .12};
const issue = (now: Soles, feet = both, yaw = .12, why: string|null = null) =>
  transport('support', request, why, 0, soles(0), now, 1, yaw, feet);

test('the CLI flushes a complete multi-megabyte analysis through a pipe', async () => {
  const child = Bun.spawn([process.execPath, '-e', `
    import {writeAnalysis} from "./steering_frames";
    const scores = Array.from({length:2400},(_,i) => ({i,trial:"ρ".repeat(512)}));
    await writeAnalysis({scores,end:"complete"});
  `], {cwd:import.meta.dir,stdout:'pipe',stderr:'inherit'});
  const result = await new Response(child.stdout).text();
  expect(await child.exited).toBe(0);
  expect(result.endsWith('\n')).toBeTrue();
  const {scores,end} = JSON.parse(result);
  expect(end).toBe('complete');
  expect(scores).toHaveLength(2400);
  expect(scores.at(-1)).toEqual({i:2399,trial:'ρ'.repeat(512)});
},30000);

test('reconstruct the commanded world velocity, conserve norm and commute with reflection across the cut', () => {
  for (const g of [0, .58, -2.71, Math.PI, -Math.PI]) {
    const a = transport('support',request,null,g,soles(g),soles(g+.06,g-.04),1,g+.12,both);
    const b = transport('support',{vx: .24,omega: -.12},null,-g,soles(-g),soles(-g+.04,-g-.06),1,-g-.12,both);
    expect(a.mask).toBe(3);
    expect(a.angle).toBeCloseTo(.11,13);
    expect(Math.hypot(a.vx,a.vy)).toBeCloseTo(request.vx,14);
    const c = Math.cos(g+.01), s = Math.sin(g+.01);
    expect(c*a.vx-s*a.vy).toBeCloseTo(.24*Math.cos(g+.12),14);
    expect(s*a.vx+c*a.vy).toBeCloseTo(.24*Math.sin(g+.12),14);
    expect(b.vx).toBeCloseTo(a.vx,14);
    expect(b.vy).toBeCloseTo(-a.vy,14);
    expect(b.omega).toBe(-a.omega);
    const negative = transport('wrong-sign',request,null,g,soles(g),soles(g+.06,g-.04),1,g+.12,both);
    expect(negative.vy).toBe(-a.vy);
  }
});

test('respect loaded stance, quaternion double cover, tilted reference and a common change of coordinates', () => {
  const now = soles(.06,-.04);
  const left = issue(now,[[1,100],[1,0]]);
  expect(left.mask).toBe(1);
  expect(left.angle).toBeCloseTo(.06,14);
  expect(issue(now,[[0,120],[1,90]]).angle).toBeCloseTo(.16,14);
  expect(issue({...now,q: now.q.map(a => a.map(v => -v))})).toEqual(issue(now));
  // A constant pitch offset in the joint frame cancels with calibration.
  const tilt = (a: number) => {
    const c = Math.cos(a/2), s = Math.sin(a/2);
    return [c*.8, -s*.6, c*.6, s*.8];
  };
  for (const g of [0,1.7,-2.1]) {
    const ref = {...soles(g), q: [tilt(g),tilt(g)]};
    const current = {...now,q:[tilt(g+.06),tilt(g-.04)]};
    const result = transport('support', request, null, g, ref, current, 1, g+.12, both);
    expect(result.angle).toBeCloseTo(.11,14);
  }
});

test('bad or unsupported soles preserve the original bounded command on that sample', () => {
  const now = soles(.1);
  for (const [reading, expected] of [
    [{...now,time: .992},'stale'], [{...now,build: 2},'stale'], [{...now,body: 'optimus'},'stale'],
    [{...now,slips: 1},'contact'], [{...now,fallen: true},'contact'], [{...now,q: []},'missing'],
    [{...now,q: [q(.2),[]]},'orientation'], [{...now,q: [q(NaN),q(0)]},'orientation'],
    [{...now,q: [[Math.SQRT1_2,0,Math.SQRT1_2,0],q(0)]},'orientation'],
    [soles(0,Math.PI),'ambiguous'], [soles(-1),'envelope'],
  ] as [Soles,string][]) {
    expect(issue(reading)).toEqual({...request, vy: 0, mask: 0, why: expected, angle: 0});
  }
  expect(issue(now,[[1,0],[0,100]]).why).toBe('unloaded');
  expect(issue(now,[[1,NaN],[1,2]]).why).toBe('support');
  for (const reason of ['terrain','payload','goal','sensor','contact','stale']) {
    expect(issue(now,both,.2,reason)).toEqual({...request, vy: 0, mask: 0, why: reason, angle: 0});
  }
  expect(() => transport('support',{vx: .3, omega: .4},null,0,now,now,1,0,both)).toThrow('invalid');
});

test('match whole seed blocks, reuse paired weights and never select a checkpoint above the CPU cap', () => {
  const grid = (seed: number) => arms.flatMap((arm,i) => clips.map(n => {
    const steps = n*clipLength;
    return {kind: 'point' as const, seed, steps, arm, model: (arm==='paired'?'raw':arm)+n,
      passes: {ackermann: 0, 'diff-drive': 0}, cpu_us: n*(i+1),
      cost: {acquire_us: n, train_us: n*i, test_us: 0, mirrored_examples: arm==='augment'?steps:0,
        forward: 0, backward: 0, test_forward: 0}};
  }));
  const rows = grid(seeds[0]!+60000);
  const trials = plans(rows,0);
  expect(trials).toHaveLength(192);
  expect(plans(grid(seeds[0]!+70000),10)).toHaveLength(128);
  expect(trials.filter(t => t.split==='cpu').every(t => t.used <= t.cap)).toBeTrue();
  expect(trials.filter(t => t.trial.arm==='paired').every(t => t.trial.model===t.trial.raw)).toBeTrue();
  expect(trials.filter(t => t.split==='extra').every(t => t.trial.start>=4)).toBeTrue();
  expect(() => plans(rows.slice(1),0)).toThrow('incomplete');
  expect(() => plans(rows,-1)).toThrow('seed');
  rows.at(-1)!.model = 'switched';
  expect(() => plans(rows,0)).toThrow('curve');
});

test('charge the raw fallback once, retain an unaffordable cell and reuse the same dry comparisons', () => {
  const data = arms.flatMap(arm => clips.map(n => ({
    kind: 'point' as const, seed: seeds[0]!+60000, steps: n*clipLength, arm,
    model: (arm==='paired'?'raw':arm)+n, passes: {ackermann: 0, 'diff-drive': 0}, cpu_us: n+100,
    cost: {acquire_us:n, train_us:4, test_us:96, mirrored_examples:arm==='augment'?n*clipLength:0,
      forward:0, backward:0, test_forward:0},
  })));
  const {cells,extra} = pricedPlan(data,0);
  expect(cells).toHaveLength(48);
  expect(extra).toHaveLength(32);
  expect(new Set(extra.map(t => JSON.stringify(t))).size).toBe(32);
  for (const c of cells) {
    expect(c.raw.steps).toBe(c.stage);
    expect(c.augment.steps).toBe(c.stage);
    if (c.charge === 'validate') {
      expect(c.chosen).toBeNull();
      expect(c.used).toBeNull();
    } else {
      expect(c.chosen?.steps).toBe(c.charge==='primary' ? c.stage : c.stage/2);
      expect(c.chosen?.raw).toBe('raw'+c.chosen!.steps/clipLength);
      expect(c.used!).toBeLessThanOrEqual(c.cap);
      if (c.charge==='train' && c.stage===96) expect(c.used).toBe(c.cap);
    }
  }
  data[0]!.cost.acquire_us++;
  data[0]!.cost.test_us--;
  expect(() => pricedPlan(data,0)).toThrow('inconsistent source costs');
});

test('the real walkers consume the rotation, cold replay and refuse a changed request even after rehash', async () => {
  const b = await bindings(), heads = new Map<string,Float64Array>();
  for (const body of ['g1','optimus'] as const) {
    const trial: Trial = {body, start: 2, seed: 0, steps: 0, arm: 'teacher', condition: 'dry', raw: null, model: null};
    const withFrame = {...trial,frame: 'support' as const};
    const base = walk(b,trial,heads), row = walk(b,withFrame,heads);
    const {outcome,trace} = row;
    expect(base.outcome.pass).toBeFalse();
    expect(verify(row,withFrame,heads).outcome.pass).toBeTrue();
    expect(outcome.overloaded + outcome.qpFailures).toBe(0);
    expect(Math.abs(outcome.error)).toBeLessThan(.025);
    expect(outcome.supportChanges).toBeGreaterThan(20);
    expect(row.digest).toBe(walk(b,withFrame,heads).digest);
    expect(trace.some(t => Math.abs(t.issued!.vy)>.01)).toBeTrue();
    const t = trace[300]!;
    const check = () => verify({...row, digest: digest(JSON.stringify({trial: withFrame,outcome,trace}))},withFrame,heads);
    const original = t.issued!.vy;
    t.issued!.vy = original + .001;
    expect(check).toThrow('unverified support');
    t.issued!.vy = original;
    expect(check().digest).toBe(row.digest);
    t.soles!.time -= .004;
    expect(check).toThrow('unverified support');
  }
},60000);

test('replay detects a real drive that silently used the raw actor on a dry tied trial', async () => {
  const b = await bindings(), raw = initial(47), tied = raw.slice();
  tie(tied);
  const model = freeze(tied).id, fallback = freeze(raw).id;
  const heads = new Map([[model,tied],[fallback,raw]]);
  const t: Trial = {body: 'g1', start: 0, seed: 47, steps: 0, arm: 'tied',
    condition: 'dry', model, raw: fallback, frame: 'support'};
  const substituted = walk(b,t,heads,4,(_w,_arm,body,w) => controller(w,'raw',body,w));
  expect(substituted.outcome.calls).toBe(4);
  expect(substituted.outcome.fallback).toBe(0);
  expect(() => verify(substituted,t,heads,4)).toThrow('actuation');
});

test('a load at tick 60 or wet ground at tick zero stops both projection and transport immediately', async () => {
  const b = await bindings(), raw = initial(11), tied = raw.slice();
  tie(tied);
  const heads = new Map([raw,tied].map(w => [freeze(w).id,w]));
  const id = (_s: number,_n: number,a: Arm) => freeze(a === 'tied' ? tied : raw).id;
  for (const t of schedule(id,'controls').filter(t => t.arm==='tied'||t.arm==='paired')) {
    const trial = {...t,frame: 'support' as const};
    const row = walk(b,trial,heads,64);
    const first = t.condition === 'load' ? 60 : 0;
    expect(verify(row,trial,heads,64).outcome.firstFallback).toBe(first);
    expect(row.trace.slice(0,first).every(s => s.issued!.mask!==0)).toBeTrue();
    expect(row.trace.slice(first).every(s => s.issued!.vy===0 && s.issued!.vx===s.request.vx &&
      s.issued!.why===s.reason && s.issued!.mask===0)).toBeTrue();
  }
},30000);
