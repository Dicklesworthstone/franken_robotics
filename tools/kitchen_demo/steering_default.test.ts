import {expect,test} from 'bun:test';
import {steeringPanel,steeringPolicy} from './steering_default';
import {comparison} from './steering_default_study';
import {lane,lanePolicy,type Lane} from './steering_lane';
import {centreline,defect,digest,forward,freeze,initial,learn,project,type Context,type Observation} from './steering_policy';
import {bodies,seeds,ticks} from './steering_results';
import {demonstrations,drive,heldOut,native,teacher,track} from './steering_study';

// Known-answer head with adjustable steering response and a spurious bias.
function planted(scale = .4, throttle = .8, brake = .05) {
  const w = initial(11).fill(0);
  w[16] = 1;
  w[48] = .12;
  w[49] = throttle;
  w[50] = brake;
  w[51] = scale;
  return w;
}

function archive(w = planted(), backup = initial(11), seed = 11) {
  const a = freeze(w), b = freeze(backup);
  const point = {seed,steps:96,augment:a.id,raw:b.id};
  const bytes = Buffer.from(JSON.stringify({points:[point]}));
  const read = (file: string) => {
    if (file === seed+'-augment-8.safetensors') return a.bytes;
    if (file === seed+'-raw-8.safetensors') return b.bytes;
    throw new Error('wrong prefix');
  };
  const load = steeringPanel(bytes,digest(bytes));
  return {point,bytes,a,b,read,load,cp:load(seed,96,read)};
}

test('bind the exact augmented and backup heads to one unambiguous pinned checkpoint',() => {
  const {point,bytes,a,b,read,load,cp} = archive();
  expect(() => steeringPanel(bytes,digest('other'))).toThrow('changed');
  expect(() => load(11,768,read)).toThrow('missing');
  expect(() => load(12,96,read)).toThrow('missing');
  expect(() => load(11,96,() => b.bytes)).toThrow('identity');
  expect(() => load(11,96,() => a.bytes)).toThrow('identity');
  const repeated = Buffer.from(JSON.stringify({points:[point,point]}));
  expect(() => steeringPanel(repeated,digest(repeated))(11,96,read)).toThrow('ambiguous');
  cp.weights().primary.fill(0);
  a.bytes.fill(0);
  expect(cp.weights().primary).toEqual(planted());
});

test('calibrate the centre response once, preserve reflection and bound dry wheel demand in both directions',() => {
  for (const body of bodies) {
    const ctx = centreline(body);
    for (const scale of [.304,.7]) {
      const actor = steeringPolicy(body,archive(planted(scale)).cp);
      expect(actor.calibrationCalls).toBe(2);
      expect(actor.decide([.01,.82],ctx)[0]).toBeCloseTo(teacher([.01,.82])[0],14);
      for (const v of [0,.3,.82,.93]) {
        const a = actor.decide([.4,v],ctx), b = actor.decide([-.4,v],ctx);
        expect(defect(a,b)).toBe(0);
        expect(Math.abs(drive(body,a).vx-v)).toBeLessThanOrEqual(.1+1e-15);
        expect(actor.decide([0,v],ctx)[0]).toBe(0);
      }
      expect(actor.counts()).toEqual({calls:26,fallback:0});
    }
    const stop = steeringPolicy(body,archive(planted(.4,.1,.4)).cp);
    expect(drive(body,stop.decide([.7,.82],ctx))).toEqual({vx:0,omega:0});
    expect(() => steeringPolicy(body,archive(planted(-.4)).cp)).toThrow('non-restoring');
    expect(() => steeringPolicy(body,archive(planted(0)).cp)).toThrow('non-restoring');
  }
});

test('bypass calibration, steering and speed limits together on the first invalid sample',() => {
  const cp = archive().cp, ctx = centreline('ackermann'), x: Observation = [.15,.05];
  const actor = steeringPolicy('ackermann',cp), good = actor.decide(x,ctx);
  const lost: Partial<Context>[] = [{goalY:.1},{payloadY:.1},{sensorY:.1},{terrain:'patch'},{contact:'bumper'},
    {calibration:'old'},{body:'diff-drive'}];
  for (const fault of lost) expect(actor.decide(x,{...ctx,...fault})).toEqual(forward(cp.weights().backup,x));
  expect(actor.decide(x,ctx)).toEqual(good);
  expect(() => actor.decide(x,{...ctx,signs:[1,1,1,1,1]})).toThrow('signed');
  expect(() => actor.decide(x,{...ctx,channels:['camera',...ctx.channels.slice(1)]})).toThrow('chiral');
  expect(() => actor.decide(x,{...ctx,payloadY:NaN})).toThrow('invalid');
  expect(() => actor.decide([0,NaN],ctx)).toThrow('invalid');
  expect(actor.counts()).toEqual({calls:4+lost.length,fallback:lost.length});
});

test('G1 and Optimus retain the projected tug action before support transport',() => {
  const cp = archive().cp, x: Observation = [.15,.03];
  for (const body of ['g1','optimus'] as const) {
    const actor = steeringPolicy(body,cp);
    expect(actor.calibrationCalls).toBe(0);
    expect(actor.decide(x,centreline('ackermann'))).toEqual(project(o => forward(planted(),o),x));
    expect(actor.counts()).toEqual({calls:2,fallback:0});
  }
});

test('the default lane uses local measurements and never applies a wheel gain to either walker',() => {
  const frame: Lane = {x:5,y:7,yaw:.91,revision:3,units:'m,rad'};
  const cp = archive().cp;
  const reading = {...lane(frame).world({x:.5,y:-.01,yaw:0}),vxBody:0,revision:3,tick:6};
  for (const platform of ['ackermann','diff-drive','g1','optimus'] as const) {
    const wheels = platform === 'ackermann' || platform === 'diff-drive';
    const actor = lanePolicy(frame,platform,cp), ctx = centreline(wheels ? platform : 'ackermann');
    const {action,input,reason} = actor.at(6,reading,ctx);
    expect(reason).toBeNull();
    expect(input[0]).toBeCloseTo(.01,14);
    expect(actor.calibrationCalls).toBe(wheels ? 2 : 0);
    if (wheels) {
      expect(action[0]).toBeCloseTo(teacher([.01,.82])[0],14);
      expect(drive(ctx.body,action).vx).toBe(.1);
    } else expect(action).toEqual(project(x => forward(planted(),x),input));
    const invalid = {...ctx,terrain:'patch' as const};
    expect(() => actor.at(7,reading,invalid)).toThrow('stale');
    expect(() => actor.at(6,{...reading,revision:2},ctx)).toThrow('stale');
    const backup = actor.at(6,reading,invalid);
    expect(backup.reason).toBe('terrain');
    expect(backup.action).toEqual(forward(cp.weights().backup,input));
    expect(actor.counts()).toEqual({calls:3,fallback:1});
  }
});

test('a curved lane keeps the projected head and skips curvature on the first raw fallback',()=>{
  const frame: Lane = {x:0,y:0,yaw:0,revision:1,units:'m,rad',curve:{kind:'arc',curvaturePerM:.25}};
  const r = {x:0,y:0,yaw:0,vxBody:.2,tick:0,revision:1};
  const {cp} = archive();
  for (const platform of ['ackermann','diff-drive','g1','optimus'] as const) {
    const body = platform === 'diff-drive' ? platform : 'ackermann';
    const actor = lanePolicy(frame,platform,cp), ctx = centreline(body);
    const dry = drive(body,actor.at(0,r,ctx).action);
    expect(dry.omega/dry.vx).toBeCloseTo(.25,12);
    const lost = actor.at(0,r,{...ctx,payloadY:.12});
    expect(lost.action).toEqual(forward(cp.weights().backup,lost.input));
    expect(actor.counts()).toEqual({calls:3,fallback:1});
    const stop = lanePolicy(frame,platform,archive(planted(.4,.1,.4)).cp);
    expect(drive(body,stop.at(0,r,ctx).action).vx).toBe(0);
  }
});

test('recover the weak steering checkpoint on both native chassis and replay the raw wet course',async () => {
  const plant = await native(), seed = 350127;
  try {
    const w = initial(seed), backup = w.slice();
    for (const clip of demonstrations(plant,seed).slice(0,8)) {
      learn(w,clip.samples,'augment');
      learn(backup,clip.samples,'raw');
    }
    const {cp} = archive(w,backup,seed);
    for (const body of bodies) {
      for (const start of heldOut) {
        const actor = steeringPolicy(body,cp);
        const base = track(plant,body,start,x => forward(w,x));
        const result = track(plant,body,start,actor.decide);
        expect(result.pass).toBeTrue();
        expect(result.slip).toBeLessThanOrEqual(base.slip);
        expect(actor.counts()).toEqual({calls:2*ticks,fallback:0});
      }
      const wet = steeringPolicy(body,cp);
      const raw = track(plant,body,heldOut[0]!,x => forward(backup,x),true);
      expect(track(plant,body,heldOut[0]!,wet.decide,true)).toEqual(raw);
      expect(wet.counts()).toEqual({calls:ticks,fallback:ticks});
    }
  } finally {
    plant.free?.();
  }
});

test('one lost finish or slip increase vetoes gains elsewhere and an incomplete course is refused',() => {
  // Synthetic outcomes solely for testing the paired decision rule.
  const rows: Parameters<typeof comparison>[0] = [];
  for (const offset of [410000,420000,430000,440000,450000]) for (const seed of seeds) {
    for (const method of ['augment','center30','measured','reflect','fixed','corrected'] as const) {
      for (let start = 0; start < 8; start++) {
        rows.push({body:'ackermann',steps:96,seed:offset+seed,course:'launch',method,start,
          pass:start > 0 || method === 'corrected',progress:4,error:0,heading:0,peak:0,force:0,slip:0,minMu:.78,split:0,
          calls:['augment','center30'].includes(method) ? ticks : 2*ticks,calibration:method === 'corrected' ? 2 : 0,
          fallback:0,digest:'test'});
      }
    }
  }
  const assess = () => comparison(rows,'ackermann',96,'launch');
  expect(assess().clean).toBeTrue();
  const last = rows.at(-1)!;
  last.pass = false;
  expect(assess().clean).toBeFalse();
  last.pass = true;
  last.slip = Number.EPSILON;
  expect(assess().clean).toBeFalse();
  last.slip = 0;
  last.force = 1;
  expect(assess().clean).toBeFalse();
  last.start = 0;
  expect(assess).toThrow('mispaired');
});
