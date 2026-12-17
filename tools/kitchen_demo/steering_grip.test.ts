import {expect, test} from 'bun:test';
import type {KitchenWorldBindings} from '../../web/src/kitchen/frankensim_world';
import {crossing, gripBindings, limited, replay, wetRegions} from './steering_grip';
import {compare, match} from './steering_grip_study';
import {digest, freeze, initial, learn, reload, tie} from './steering_policy';
import {demonstrations, native} from './steering_study';
import {bindings, setup, walk, type Trial} from './steering_walk';

const limits = Float64Array.of(0,0,2,1,.30,0,.06,1);
test('anticipate a low-friction rectangle, then hold until the feet clear its edge', () => {
  const patch = wetRegions(limits);
  const at = (x:number,y:number,held=false) => limited('mapped','g1',patch,[x,y],held);
  expect(at(-.40,0)).toBeTrue();
  expect(at(-.400001,0)).toBeFalse();
  expect(at(1,.5)).toBeTrue();
  expect(at(2.5,.5)).toBeFalse();
  expect(at(2.5,.5,true)).toBeTrue();
  expect(at(-.65,0,true)).toBeTrue();
  expect(at(-.650001,0,true)).toBeFalse();
  expect(at(-.35,-.35)).toBeFalse();
  expect(at(-.35,-.35,true)).toBeTrue();
  const two = wetRegions(Float64Array.of(...limits, 5,5,6,6,.23,.2,.3,0));
  expect(limited('mapped','g1',two,[4.45,5],false)).toBeTrue();
  expect(limited('mapped','optimus',two,[0,0],false)).toBeFalse();
  expect(limited('stock','g1',two,[0,0],true)).toBeFalse();
  expect(limited('always','g1',[],[10,9],false)).toBeTrue();
  expect(wetRegions(limits.slice().fill(.31,4,5))).toHaveLength(0);
  expect(limited('mapped','g1',[],[0,0],true)).toBeFalse();
});

test('refuse unknown hardware, incomplete maps, invalid stations and unavailable native switches', () => {
  for (const rows of [limits.subarray(1),limits.slice().fill(NaN,2,3),limits.slice().fill(-1,4,5),
    limits.slice().fill(0,2,3),limits.slice().fill(-1,5,6),limits.slice().fill(2,7,8)]) {
    expect(() => wetRegions(rows)).toThrow('invalid native floor');
  }
  expect(() => limited('mapped','g1',[],[0,Infinity],false)).toThrow('station');
  expect(() => limited('always','optimus',[],[0,0],false)).toThrow('unsupported');
  expect(() => limited('mapped','quad' as 'g1',[],[0,0],false)).toThrow('unsupported');
  expect(() => limited('stale' as 'mapped','g1',[],[0,0],false)).toThrow('mode');
  expect(() => gripBindings({KitchenWorld:class {}} as unknown as KitchenWorldBindings,'g1','mapped'))
    .toThrow('lacks sole twist');
});

test('real native switch leaves the raw decision intact and every dry or Optimus command unchanged', async () => {
  const b = await bindings(), {wet} = setup({expected:'test'});
  const w = initial(23), tied = w.slice();
  tie(tied);
  const raw = freeze(w).id, model = freeze(tied).id;
  const heads = new Map([[raw,w],[model,tied]]);
  for (const body of ['g1','optimus'] as const) for (const condition of ['dry','wet','load'] as const) {
    const t: Trial = {body,start:0,arm:'tied',frame:'support',condition,seed:23,steps:0,raw,model};
    const n = 72;
    const stock = walk(b,t,heads,n);
    const a = crossing(b,t,heads,'stock',n);
    expect(replay(a,t,heads,'stock',wet,n).trace).toBe(stock.digest);
    const m = crossing(b,t,heads,'mapped',n);
    const before = replay(a,t,heads,'stock',wet,n);
    const after = replay(m,t,heads,'mapped',wet,n);
    expect(after.first).toBe(before.first);
    expect(after.outcome.fallback).toBe(condition==='wet' ? n : condition==='load' ? n-60 : 0);
    if (body==='g1' && condition==='wet') {
      expect(after.firstOn).toBe(0);
      expect(after.boxed).toBeGreaterThan(0);
      expect(after.trace).not.toBe(before.trace);
      expect(crossing(b,t,heads,'always',n).run.digest).toBe(after.trace);
      expect(() => replay(m,t,heads,'mapped',{...wet,mu:.4},n)).toThrow('mismatched');
      const rehash = () => {
        const {mode,floor,commands} = m;
        m.id = digest(JSON.stringify([m.run.digest,{mode,floor,commands}]));
      };
      m.commands[1]!.on = false;
      rehash();
      expect(() => replay(m,t,heads,'mapped',wet,n)).toThrow('motor command');
      m.commands[1]!.on = true;
      m.commands[2]!.station[0] += .01;
      rehash();
      expect(() => replay(m,t,heads,'mapped',wet,n)).toThrow('motor command');
    } else {
      expect(after.boxed).toBe(0);
      expect(after.trace).toBe(before.trace);
    }
  }
},60000);

test('match the original full walk and reject missing, relabelled or truncated controls', async () => {
  const b = await bindings(), {wet} = setup({expected:'test'});
  const w = initial(71), tied = w.slice();
  tie(tied);
  const raw = freeze(w).id, model = freeze(tied).id;
  const heads = new Map([[raw,w],[model,tied]]);
  const t: Trial = {body:'g1',start:1,arm:'tied',frame:'support',condition:'dry',seed:71,steps:0,raw,model};
  const run = (mode:'stock'|'mapped'|'always') => replay(crossing(b,t,heads,mode),t,heads,mode,wet);
  const stock = run('stock'), mapped = run('mapped'), always = run('always');
  const pair = match([mapped,always,stock]);
  expect(pair.stock.trace).toBe(pair.mapped.trace);
  expect(pair.always!.boxed).toBe(480);
  expect(() => match([stock,mapped])).toThrow('unmatched');
  expect(() => match([stock,mapped,always,mapped])).toThrow('unmatched');
  expect(() => match([stock,{...mapped,trial:{...t,start:2}},always])).toThrow('unmatched');
  expect(() => match([stock,{...mapped,first:'changed'},always])).toThrow('unmatched');
  expect(() => match([stock,{...mapped,trace:'changed'},always])).toThrow('inactive');
  expect(() => match([stock,{...mapped,boxed:1},always])).toThrow('inactive');
  expect(() => compare([pair],[71])).toThrow('incomplete');
  expect(() => compare([],[])).toThrow('incomplete');
},60000);

test('a frozen tug fallback crosses the slick patch and releases the twist limit in flight', async () => {
  const seed = 60011, plant = await native(), raw = initial(seed), tied = raw.slice();
  tie(tied);
  try {
    for (const d of demonstrations(plant,seed).slice(0,8)) {
      learn(raw,d.samples,'raw');
      learn(tied,d.samples,'tied');
    }
  } finally {
    plant.free?.();
  }
  const a = freeze(raw), b = freeze(tied);
  const heads = new Map([a,b].map(x => [x.id,reload(x.bytes,x.id)]));
  const t: Trial = {body:'g1',start:0,arm:'tied',frame:'support',condition:'wet',seed,steps:96,
    model:b.id,raw:a.id};
  const world = await bindings(), {wet} = setup({expected:'test'});
  const mapped = crossing(world,t,heads,'mapped'), always = crossing(world,t,heads,'always');
  const m = replay(mapped,t,heads,'mapped',wet), u = replay(always,t,heads,'always',wet);
  expect(m.outcome).toMatchObject({firstFallback:0,fallback:480,pass:true,fallen:false,qpFailures:0});
  expect(m.touched).toBeTrue();
  expect(m.outcome.progress).toBeGreaterThan(3);
  expect(m.firstOn).toBe(0);
  if (m.firstOff===null) throw new Error('did not release the sole restraint');
  expect(m.firstOff).toBeGreaterThan(0);
  expect(m.firstOff).toBeLessThan(480);
  expect(m.switches).toEqual([0,m.firstOff]);
  expect(m.boxed).toBe(m.firstOff);
  expect(mapped.run.trace.slice(0,m.boxed)).toEqual(always.run.trace.slice(0,m.boxed));
  expect(m.trace).not.toBe(u.trace);
  expect(u.firstOff).toBeNull();
  // A route pass does not certify effort. Re-read the delivered torque
  // at each step, including after release, and reconcile its entire span.
  const over = new Map<string,number>();
  let span = 0, moving = false;
  const watched = {KitchenWorld: class extends world.KitchenWorld {
    override set_base_command(id:string, x:number, y:number, w:number) {
      moving = true;
      super.set_base_command(id,x,y,w);
    }
    override take_torques(id:string) {
      const v = super.take_torques(id);
      if (moving) {
        span += v[1]!;
        this.body_q_names(id).forEach((name,i) => {
          const seconds = v[3+7*i+4]!;
          if (seconds>0) over.set(name,(over.get(name) ?? 0)+seconds);
        });
      }
      return v;
    }
  }};
  expect(crossing(watched,t,heads,'mapped').id).toBe(mapped.id);
  expect(span).toBeCloseTo(16,9);
  expect(over.size).toBe(m.outcome.overloaded);
  expect([...over.values()].reduce((s,n) => s+n,0)).toBeCloseTo(m.outcome.jointOverS,12);
},60000);
