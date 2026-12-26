import {expect,test} from 'bun:test';
import {readFileSync} from 'node:fs';
import {lane,lanePolicy,wrap,type Lane,type Pose} from './steering_lane';
import {centreline,forward,freeze,initial,reload,type Context} from './steering_policy';
import {drive} from './steering_study';
import {defaultStudy} from './steering_lane_study';

const frame: Lane = {x:15,y:15,yaw:.731,revision:7,units:'m,rad'};
const pose = {x:2.8,y:-.37,yaw:.21};
const origin = new URL('../../crates/frob-verbs/tests/fixtures/',import.meta.url);
const tied = {id:JSON.parse(readFileSync(new URL('tug-xray.json',origin),'utf8')).head.weight_id as string,
  bytes:readFileSync(new URL('tug-100011-tied-8.safetensors',origin))};
const actual = reload(tied.bytes,tied.id);
// A deliberately distinct backup for the guard unit tests. The native
// study loads each checkpoint's real archived raw SGD sibling.
const backup = initial(123), raw = freeze(backup);

function same(p: Pose,q: Pose) {
  expect(p.x).toBeCloseTo(q.x,12);
  expect(p.y).toBeCloseTo(q.y,12);
  expect(Math.abs(wrap(p.yaw-q.yaw))).toBeLessThan(1e-12);
}

test('the default follows a signed arc in any launch frame without a checkpoint',()=>{
  for (const k of [-.5,-.25,.25,.5]) for (const yaw of [0,.731,Math.PI,-Math.PI]) {
    const curve = {kind:'arc' as const,curvaturePerM:k};
    const arc = {...frame,yaw,curve}, path = lane(arc);
    const theta = k*3, tangent = {x:Math.sin(theta)/k,y:(1-Math.cos(theta))/k,yaw:theta};
    const reading = {...path.world(tangent),vxBody:.2,tick:4,revision:frame.revision};
    for (const platform of ['ackermann','diff-drive','g1','optimus'] as const) {
      const walker = platform === 'g1' || platform === 'optimus';
      const body = walker ? 'ackermann' : platform;
      const actor = lanePolicy(arc,platform);
      const {action,input,reason} = actor.at(4,reading,centreline(body));
      expect(input[0]).toBeCloseTo(0,12);
      expect(reason).toBeNull();
      const {vx,omega} = drive(body,action);
      expect(vx).toBeCloseTo(walker ? 1 : .3,12);
      expect(omega/vx).toBeCloseTo(k,12);
      expect(actor.counts()).toEqual({calls:0,fallback:0});
    }
    curve.curvaturePerM = -k;
    expect(path.measure(4,reading).curvature).toBe(k);
  }
});

test('the S bend projects a displaced reading onto the normal and reverses turn at the crest',()=>{
  const curve = {kind:'sine' as const,amplitudeM:2/Math.PI**2,wavelengthM:4};
  const path = lane({...frame,curve});
  for (const u of [0,.25,1,2,3,3.9]) {
    const phase = Math.PI*u/2, tangent = Math.atan(Math.sin(phase)/Math.PI);
    const centre = curve.amplitudeM*(1-Math.cos(phase));
    for (const d of [-.7,0,.5]) {
      const p = path.world({x:u-d*Math.sin(tangent),y:centre+d*Math.cos(tangent),yaw:tangent+.1});
      const {input,curvature} = path.measure(0,{...p,vxBody:.1,tick:0,revision:frame.revision});
      expect(input[0]).toBeCloseTo(-d*Math.cos(.1)-1.15*Math.sin(.1),10);
      expect(curvature).toBeCloseTo(.5*Math.cos(phase)*Math.cos(tangent)**3,10);
    }
  }
  // Near-guard points inside the strict-convexity domain must converge instead of overshooting Newton.
  const steep = {kind:'sine' as const,amplitudeM:.5,wavelengthM:2*Math.PI/Math.sqrt(.49/.5)};
  const steepPath = lane({x:0,y:0,yaw:0,revision:1,units:'m,rad',curve:steep});
  for (const [x,y] of [[.16,2.02041],[-.16,2.02041],[.35,-1.02],[1.4,2.02]]) {
    const m = steepPath.measure(0,{x,y,yaw:0,vxBody:.5,revision:1,tick:0});
    expect(Number.isFinite(m.input[0])).toBe(true);
    expect(Number.isFinite(m.curvature)).toBe(true);
    expect(Math.abs(m.curvature)).toBeLessThanOrEqual(.5);
  }
});

test('decline singular or stale geometry and stop the untrained controller on the triggering tick',()=>{
  for (const curve of [{kind:'arc',curvaturePerM:Infinity},{kind:'arc',curvaturePerM:.51},
    {kind:'sine',amplitudeM:1,wavelengthM:0},{kind:'sine',amplitudeM:NaN,wavelengthM:4},
    {kind:'other'},null]) {
    expect(()=>lanePolicy({...frame,curve} as Lane,'ackermann')).toThrow();
  }
  const arc: Lane = {...frame,curve:{kind:'arc',curvaturePerM:.5}};
  const actor = lanePolicy(arc,'ackermann'), ctx = centreline('ackermann');
  const reading = (y: number) => ({...lane(frame).world({x:0,y,yaw:0}),vxBody:.5,tick:1,revision:7});
  expect(()=>actor.at(1,reading(2),ctx)).toThrow('ambiguous');
  expect(()=>actor.at(2,reading(.2),ctx)).toThrow('stale');
  expect(()=>actor.at(1,reading(.2),{...ctx,sensorY:NaN})).toThrow('invalid');
  expect(()=>actor.at(1,reading(0),{...ctx,signs:[]})).toThrow('channel');
  const good = actor.at(1,reading(.2),ctx);
  expect(good.action[1]).toBe(.6);
  for (const fault of [{terrain:'patch'},{contact:'bumper'},{payloadY:.1},{calibration:'old'}] as const) {
    const bad = actor.at(1,reading(.2),{...ctx,...fault});
    expect(bad.reason).not.toBeNull();
    expect(bad.action).toEqual([0,0,1]);
    expect(actor.at(1,reading(.2),ctx)).toEqual(good);
  }
  expect(actor.counts()).toEqual({calls:0,fallback:4});
});

test('native wheel defaults finish straight, signed circles and S bends and stop on the spill',async ()=>{
  for (const body of ['ackermann','diff-drive'] as const) {
    const result = await defaultStudy(body);
    expect(result.count).toBe(196);
    expect(result.passes).toBe(result.count);
    expect(result.clean).toBeTrue();
    expect(result.controls.map(c=>[c.firstFallback,c.fallback])).toEqual([[0,150]]);
  }
});

test('SE(2) round trips, composition and body twist across the heading cut',()=>{
  const base = lane(frame);
  const input = [-pose.y*Math.cos(pose.yaw)-1.15*Math.sin(pose.yaw),.63] as const;
  const expected = forward(actual,[...input]);
  for (const yaw of [0,Math.PI/6,-1.1,Math.PI/2,Math.PI,-Math.PI,-Math.PI+1e-6,.731]) {
    const other = {...frame,x:3,y:-2,yaw}, path = lane(other);
    same(path.local(path.world(pose)),pose);
    same(path.world(path.local(pose)),pose);
    const composed = lane({...frame,...base.world(other)});
    same(composed.world(pose),base.world(path.world(pose)));
    same(composed.local(pose),path.local(base.local(pose)));
    for (const body of ['ackermann','diff-drive'] as const) {
      const r = {...path.world(pose),vxBody:input[1],revision:7,tick:8};
      const sample = lanePolicy(other,body,tied,raw).at(8,r,centreline(body));
      expect(sample.input[0]).toBeCloseTo(input[0],12);
      expect(sample.input[1]).toBe(input[1]);
      expect(sample.reason).toBeNull();
      const given = drive(body,sample.action), wanted = drive(body,expected);
      expect(given.vx).toBeCloseTo(wanted.vx,12);
      expect(given.omega).toBeCloseTo(wanted.omega,12);
    }
  }
  expect(wrap(Math.PI+1e-6)).toBeCloseTo(-Math.PI+1e-6,12);
  expect(wrap(-Math.PI-1e-6)).toBeCloseTo(Math.PI-1e-6,12);
});

test('conjugated reflection preserves throttle and brake and reverses steering',()=>{
  const path = lane(frame);
  const mirror = (p: Pose) => {
    const t = path.local(p);
    return path.world({x:t.x,y:-t.y,yaw:-t.yaw});
  };
  const world = path.world(pose), reflected = mirror(world);
  same(mirror(reflected),world);
  const actor = lanePolicy(frame,'ackermann',tied,raw);
  const run = (p: Pose) => actor.at(9,{...p,tick:9,revision:7,vxBody:.3},centreline('ackermann'));
  const a = run(world), b = run(reflected);
  expect(a.input[0]).toBeCloseTo(-b.input[0],12);
  expect(Math.abs(a.action[0])).toBeGreaterThan(.01);
  expect(a.action[0]).toBeCloseTo(-b.action[0],12);
  expect(a.action[1]).toBeCloseTo(b.action[1],12);
  expect(a.action[2]).toBeCloseTo(b.action[2],12);
});

test('refuse missing frames, wrong units, stale observations and corrupt checkpoints before inference',()=>{
  for (const bad of [undefined,null,{}, {...frame,units:'cm,deg'}, {...frame,units:undefined},
    {...frame,x:NaN},{...frame,y:Infinity},{...frame,yaw:90},{...frame,yaw:undefined},
    {...frame,revision:0},{...frame,revision:1.1}]) {
    expect(()=>lane(bad as Lane)).toThrow();
  }
  const actor = lanePolicy(frame,'ackermann',tied,raw), ctx = centreline('ackermann');
  const r = {...pose,tick:8,revision:7,vxBody:.3};
  for (const bad of [{...r,tick:7},{...r,revision:8},{...r,vxBody:NaN},{...r,x:Infinity},{...r,yaw:NaN}]) {
    expect(()=>actor.at(8,bad,ctx)).toThrow();
  }
  expect(actor.counts()).toEqual({calls:0,fallback:0});
  expect(()=>lanePolicy(frame,'ackermann',{...tied,id:raw.id},raw)).toThrow('identity');
  expect(()=>lanePolicy(frame,'ackermann',tied,{...raw,id:tied.id})).toThrow('identity');
  expect(()=>lanePolicy(frame,'ackermann',raw,tied)).toThrow('fixed subspace');
});

test('a lane change cannot rotate a payload, sensor, goal, obstruction or wet patch out of context',()=>{
  const ctx = centreline('ackermann');
  const cases: [Partial<Context>,string][] = [[{terrain:'patch'},'terrain'],[{payloadY:.12},'payload'],
    [{goalY:.01},'goal'],[{sensorY:-.02},'sensor'],[{contact:'bumper'},'contact'],[{calibration:'old'},'stale']];
  for (const [problem,reason] of cases) {
    const actor = lanePolicy(frame,'ackermann',tied,raw);
    const at = (tick: number, current: Context) => actor.at(tick,
      {...lane(frame).world(pose),tick,revision:7,vxBody:.30},current);
    const before = at(0,ctx), lost = at(1,{...ctx,...problem}), restored = at(2,ctx);
    expect(before.action).toEqual(forward(actual,before.input));
    expect(lost.reason).toBe(reason);
    expect(lost.action).toEqual(forward(backup,lost.input));
    expect(lost.action).not.toEqual(before.action);
    expect(restored.action).toEqual(before.action);
    expect(actor.counts()).toEqual({calls:3,fallback:1});
  }
});
