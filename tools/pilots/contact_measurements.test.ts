import {expect, test} from 'bun:test';
import {digest} from '../kitchen_demo/steering_policy';
import {encoderLever, loadedTurns} from './contact_measurements';

test('sole kinematics require the exact joint map and lever even at a fixed ankle', () => {
  const joint = '<joint name="hip" type="revolute"><parent link="base"/><child link="leg"/>' +
    '<origin xyz="0 0 -1" rpy="0 0 0"/><axis xyz="0 1 0"/></joint>';
  const fixed = '<joint name="sole" type="fixed"><parent link="leg"/><child link="foot"/>' +
    '<origin xyz="0 0 -1" rpy="0 0 0"/></joint>';
  const urdf = joint + fixed;
  const lever = encoderLever(urdf, 'base', 'foot', ['hip'], [0,0,-.1]);
  expect(lever(new Float64Array([0]))).toEqual([0,0,-2.1]);
  const bent = lever(new Float64Array([Math.PI/2]));
  expect(bent[0]).toBeCloseTo(-1.1, 12);
  expect(bent[2]).toBeCloseTo(-1, 12);
  const pivot = encoderLever(urdf, 'base', 'foot', ['hip'], [0,0,0]);
  expect(pivot(new Float64Array([Math.PI/2]))[0]-bent[0]).toBeCloseTo(.1,12);
  expect(() => lever(new Float64Array([NaN]))).toThrow('invalid encoders');
  expect(() => lever(new Float64Array([]))).toThrow('invalid encoders');
  expect(() => encoderLever(urdf,'base','foot',[],[0,0,0])).toThrow('missing or duplicate joint');
  expect(() => encoderLever(urdf,'base','foot',['hip','hip'],[0,0,0])).toThrow('missing or duplicate joint');
  expect(() => encoderLever(joint,'base','foot',['hip'],[0,0,0])).toThrow('incomplete leg chain');
});

type V = [number, number, number];
interface Sample {
  from: number;
  time: number;
  gyro: V;
  accel: V;
  support: {normal: number, lever: V, loaded: boolean}[];
}
interface Score {
  time: number;
  pose: [number,number,number,number,number,number,number];
  velocity: V;
  prop: V;
}

// Independent replay of one interval. R_start a + g gives the change
// of velocity. The body gyro is the log of q_start⁻¹ q_end divided by dt.
function errors(before: Score, after: Score, row: Sample, dt: number) {
  const [,,,w,x,y,z] = before.pose, [,,,a,b,c,d] = after.pose;
  const [h,j,k] = row.accel;
  const world = [
    (1-2*(y*y+z*z))*h + 2*(x*y-w*z)*j + 2*(x*z+w*y)*k,
    2*(x*y+w*z)*h + (1-2*(x*x+z*z))*j + 2*(y*z-w*x)*k,
    2*(x*z-w*y)*h + 2*(y*z+w*x)*j + (1-2*(x*x+y*y))*k - 9.80665,
  ];
  const dv = world.map((acc,i) => before.velocity[i]! + acc*dt - after.velocity[i]!);
  const scalar = w*a+x*b+y*c+z*d;
  const vector = [w*b-x*a-y*d+z*c,w*c-y*a-z*b+x*d,w*d-z*a-x*c+y*b];
  const norm = Math.hypot(...vector);
  const scale = norm ? 2*Math.atan2(norm*Math.sign(scalar),Math.abs(scalar))/(dt*norm) : 0;
  return {velocity:Math.hypot(...dv), gyro:Math.hypot(...vector.map((v,i) => v*scale-row.gyro[i]!))};
}

test('paired loaded 3D captures separate truth and agree at every supported and swinging endpoint', async () => {
  const sources = new Set<string>(), scenarios = new Set<string>(), bodies = new Map<string,string>();
  let checked = 0;
  for await (const {input,score,metrics} of loadedTurns()) {
    const doc = JSON.parse(input), target = JSON.parse(score);
    const rows: Sample[] = doc.inputs, truth: Score[] = target.truth;
    expect(Object.keys(doc).sort()).toEqual(['dt','gravity','id','inputs','mass','soles','urdf','wasm','wet','wrist']);
    expect(digest(input)).toBe(target.observations);
    expect(digest(score)).toBe(metrics.scores);
    expect(metrics.maxForceResidualN).toBeLessThan(1e-8);
    expect(metrics.maxLeverResidualM).toBeLessThan(1e-8);
    expect(metrics.maxSlipM).toBeGreaterThan(0);
    expect(metrics.minPropZ).toBeGreaterThan(.3);
    expect(metrics.changes).toBeGreaterThan(0);
    expect(metrics.minMu <= .3).toBe(metrics.wet);
    expect(doc.mass).toBe(1.2);
    expect(doc.dt).toBe(.004);
    expect(rows.length).toBe(1500);
    expect(truth.length).toBe(rows.length);
    sources.add(doc.wasm);
    if (bodies.has(doc.id)) expect(bodies.get(doc.id)).toBe(doc.urdf);
    bodies.set(doc.id,doc.urdf);
    scenarios.add(doc.id + (doc.wet ? '-wet' : '-dry'));
    let maxVelocity = 0, maxGyro = 0;
    for (let i = 0; i < rows.length; i++) {
      const row = rows[i]!, end = truth[i]!;
      if (Object.keys(row).sort().join() !== 'accel,from,gyro,support,time' ||
          row.support.length !== 2 || row.support.some(foot => foot.loaded !== (foot.normal > 20) ||
            Object.keys(foot).sort().join() !== 'lever,loaded,normal') ||
          row.time !== end.time || Math.abs(row.time-row.from-doc.dt)>1e-10 ||
          (i > 0 && truth[i-1]!.time !== row.from)) throw new Error('bad sample ' + i);
      if (i === 0) continue;
      const e = errors(truth[i-1]!,end,row,doc.dt);
      maxVelocity = Math.max(maxVelocity,e.velocity);
      maxGyro = Math.max(maxGyro,e.gyro);
      checked++;
    }
    expect(maxVelocity).toBeLessThan(1e-10);
    expect(maxGyro).toBeLessThan(1e-10);
  }
  expect(checked).toBe(5996);
  expect(sources.size).toBe(1);
  expect(new Set(bodies.values()).size).toBe(2);
  expect([...scenarios].sort()).toEqual(['g1-dry','g1-wet','optimus-dry','optimus-wet']);
}, 120_000);
