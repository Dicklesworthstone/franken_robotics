/** bun tools/pilots/contact_measurements.ts NEW_DIR
 * Simulated IMU at the base origin, link kinematics and measured support
 * forces for paired wrist-loaded turns. The scoring stream is separate.
 */
import {mkdirSync, readFileSync, writeFileSync} from 'node:fs';
import {join} from 'node:path';
import {readStances, type KitchenWorldHandle} from '../../web/src/kitchen/frankensim_world';
import {WorldFleet, WORLD_SUBSTEP_S as dt} from '../../web/src/kitchen/world_fleet';
import {worldRobotModels} from '../../web/src/kitchen/world_models';
import {solvedStep} from '../kitchen_demo/contact_sensors';
import {digest} from '../kitchen_demo/steering_policy';
import {bindings} from '../kitchen_demo/steering_walk';

const ankles = {
  g1: ['left_ankle_roll_link', 'right_ankle_roll_link'],
  optimus: ['left.ankle.roll', 'right.ankle.roll'],
};
const gravity = 9.80665, mass = 1.2, ticks = 1500;
const wetZone = {id: 'left', bounds: [10.1, 12, 12, 13.4] as const,
  mu: .28, outer: .03, width: .06, smooth: true};

type V = [number, number, number];
type Joint = {parent: string, index: number, axis: V, xyz: V, rpy: V};

function axisTurn([a,b,c]: V, angle: number, [x,y,z]: V): V {
  const s = Math.sin(angle), k = Math.cos(angle), d = (1-k)*(a*x+b*y+c*z);
  return [k*x+s*(b*z-c*y)+a*d, k*y+s*(c*x-a*z)+b*d, k*z+s*(a*y-b*x)+c*d];
}

// Decode only the fixed/revolute chains emitted by robot_urdf.ts. Missing
// joints fail capture. Ground truth poses never enter this measurement.
export function encoderLever(urdf: string, root: string, ankle: string, names: readonly string[], sole: V) {
  const joints = new Map<string, Joint>();
  const triple = (s: string): V => {
    const v = s.trim().split(/\s+/).map(Number);
    if (v.length !== 3 || !v.every(Number.isFinite)) throw new Error('invalid joint vector');
    return [v[0]!,v[1]!,v[2]!];
  };
  for (const m of urdf.matchAll(/<joint name="([^"]+)" type="(revolute|fixed)"><parent link="([^"]+)"\/><child link="([^"]+)"\/><origin xyz="([^"]+)" rpy="([^"]+)"\/>(?:<axis xyz="([^"]+)"\/>)?/g)) {
    const index = m[2] === 'fixed' ? -1 : names.indexOf(m[1]!);
    if (joints.has(m[4]!) || (m[2] !== 'fixed' && (index < 0 || index !== names.lastIndexOf(m[1]!) || !m[7]))) {
      throw new Error('missing or duplicate joint ' + m[1]);
    }
    const axis = triple(m[7] ?? '0 0 1'), norm = Math.hypot(...axis);
    if (Math.abs(norm-1) > 1e-6) throw new Error('non-unit axis');
    joints.set(m[4]!, {parent: m[3]!, index, axis: [axis[0]/norm,axis[1]/norm,axis[2]/norm],
      xyz: triple(m[5]!), rpy: triple(m[6]!)});
  }
  const chain: Joint[] = [];
  for (let name = ankle; name !== root;) {
    const joint = joints.get(name);
    if (!joint || chain.length >= joints.size) throw new Error('incomplete leg chain ' + name);
    chain.push(joint);
    name = joint.parent;
  }
  if (!chain.length) throw new Error('empty leg chain');
  return (encoders: Float64Array) => {
    if (encoders.length !== names.length || !encoders.every(Number.isFinite)) throw new Error('invalid encoders');
    let v = sole;
    for (const {index, axis, xyz, rpy} of chain) {
      if (index >= 0) v = axisTurn(axis, encoders[index]!, v);
      v = axisTurn([1,0,0], rpy[0], v);
      v = axisTurn([0,1,0], rpy[1], v);
      v = axisTurn([0,0,1], rpy[2], v);
      v = [v[0]+xyz[0],v[1]+xyz[1],v[2]+xyz[2]];
    }
    return v;
  };
}

/** Both pilot bipeds have flat soles in the ankle-roll frame. Use the
 * centre of the support rectangle, not the ankle pivot above the floor. */
function soleCentre(samples: Float64Array, link: number): V {
  const points: V[] = [];
  for (let i = 0; i < samples.length; i += 4) {
    if (samples[i] === link) points.push([samples[i+1]!, samples[i+2]!, samples[i+3]!]);
  }
  const z = Math.min(...points.map(p => p[2])), low = points.filter(p => p[2] < z+.004);
  if (low.length < 3) throw new Error('missing sole geometry');
  const centre = (axis: number) => {
    const values = low.map(p => p[axis]!);
    return .5*(Math.min(...values) + Math.max(...values));
  };
  return [centre(0), centre(1), z];
}

/** Body coordinates of a world vector, using scalar-first base orientation. */
function local(q: Float64Array, x: number, y: number, z: number) {
  const w = q[3]!, a = q[4]!, b = q[5]!, c = q[6]!;
  const u = 2*(b*z-c*y), v = 2*(c*x-a*z), t = 2*(a*y-b*x);
  return [x-w*u+b*t-c*v, y-w*v+c*u-a*t, z-w*t+a*v-b*u];
}

function record(id: keyof typeof ankles, wet: boolean, world: KitchenWorldHandle, model: string, wasm: string) {
  const names = world.link_names();
  const index = (name: string) => {
    const i = names.indexOf(id + '/' + name);
    if (i < 0) throw new Error('missing sensor link ' + name);
    return i;
  };
  const feet = ankles[id].map(index);
  const startLink = world.link_range(id)[0]!, root = names[startLink]!.slice(id.length+1);
  const joints = world.body_q_names(id), points = world.geom_samples(id);
  const soles = feet.map(i => soleCentre(points, i-startLink));
  const fk = ankles[id].map((name,i) => encoderLever(model, root, name, joints, soles[i]!));
  const wrist = world.hand_link(id, 0), j = index(wrist)*7, pose = world.link_poses();
  // The prop has its own inertia and a compliant grasp. set_payload informs
  // the controller of the added mass but cannot create the physical load.
  world.add_prop_box('load', mass, .03, .03, .03,
    pose[j]!, pose[j+1]! + .16, pose[j+2]!, 1, 0, 0, 0, .3);
  world.grasp(id, wrist, 'load', true);
  world.set_payload(id, 0, mass);
  world.step_controlled(.5);
  readStances(world, id);
  world.set_base_command(id, .18, 0, .22);
  const start = world.time(), inputs = [], truth = [];
  let q = world.body_q(id), v = world.body_v(id);
  let mask = -1, changes = 0, maxLeverResidualM = 0, maxForceResidualN = 0;
  for (let k = 0; k < ticks; k++) {
    const from = world.time();
    world.step_controlled(dt);
    const {step, maxResidualN} = solvedStep(world, id, id);
    const {time, q:next, v:nv, fz} = step;
    maxForceResidualN = Math.max(maxForceResidualN, maxResidualN);
    if (step.layout.joints.some((name,i) => name !== joints[i])) throw new Error('encoder order changed');
    if (Math.abs(time - start - dt*(k+1)) > 1e-9) throw new Error('unmatched sensor clock');
    const accel = local(q, (nv[0]!-v[0]!)/dt, (nv[1]!-v[1]!)/dt, (nv[2]!-v[2]!)/dt + gravity);
    const gyro = Array.from(nv.slice(3,6));
    const links = world.link_poses();
    const support = feet.map((i, side) => {
      const lever = fk[side]!(next.subarray(7));
      // Audit against the simulator's world poses independently. Discrepancy
      // aborts capture and can never be used to correct the measured lever.
      const p = links.slice(7*i,7*i+7);
      p[3] = -p[3]!;
      const offset = local(p, ...soles[side]!);
      const check = local(next, p[0]!+offset[0]!-next[0]!, p[1]!+offset[1]!-next[1]!, p[2]!+offset[2]!-next[2]!);
      maxLeverResidualM = Math.max(maxLeverResidualM, Math.hypot(...lever.map((x,j) => x-check[j]!)));
      if (!(maxLeverResidualM < 1e-8)) throw new Error('invalid sole kinematics ' + maxLeverResidualM);
      const normal = fz[side]!;
      return {lever, normal, loaded: normal > 20};
    });
    const now = support.reduce((bits, f, i) => bits | (Number(f.loaded) << i), 0);
    if (mask !== -1 && now !== mask) changes++;
    mask = now;
    const prop = Array.from(world.body_q('load').slice(0,3));
    if (![...accel,...gyro,...support.flatMap(f => [...f.lever,f.normal]),...next,...nv,...prop].every(Number.isFinite)) {
      throw new Error('invalid sensor or score');
    }
    inputs.push({from, time, accel, gyro, support});
    truth.push({time, pose: Array.from(next.slice(0,7)), velocity: Array.from(nv.slice(0,3)), prop});
    q = next;
    v = nv;
  }
  const stance = readStances(world, id);
  const minMu = Math.min(...stance.map(s => s.mu ?? Infinity));
  if (!changes || !Number.isFinite(minMu) || (wet && minMu > .3)) throw new Error('unexercised support or floor');
  const urdf = digest(model);
  const input = JSON.stringify({id, wet, wrist, mass, dt, gravity, wasm, urdf, soles, inputs}) + '\n';
  const observations = digest(input);
  const score = JSON.stringify({observations, truth, stance}) + '\n';
  const metrics = {id, wet, wrist, ticks, changes, observations, scores: digest(score), minMu, wasm, urdf,
    maxLeverResidualM, maxForceResidualN, maxSlipM: Math.max(...stance.map(s => s.slipM)),
    minPropZ: Math.min(...truth.map(r => r.prop[2]!))};
  if (!(metrics.maxSlipM > 0 && metrics.minPropZ > .3)) throw new Error('unexercised slip or dropped load');
  return {input, score, metrics};
}

export async function* loadedTurns() {
  const b = await bindings(), models = worldRobotModels();
  const wasm = digest(readFileSync(join(import.meta.dir, '../../web/static/kitchen/world/frob_kitchen_world_bg.wasm')));
  for (const id of ['g1', 'optimus'] as const) for (const wet of [false, true]) {
    let world: KitchenWorldHandle | undefined;
    const fleet = new WorldFleet(b, models, null, {
      floorZones: wet ? [wetZone] : [], torqueReadback: true, slipReadback: true,
    }, w => { world = w; });
    try {
      fleet.sync([{archetype: id, id, x: 10, y: 12, yaw: 0}], []);
      fleet.step(dt);
      if (!world) throw new Error('missing world');
      yield record(id, wet, world, models[id]!.urdf, wasm);
    } finally {
      fleet.dispose();
    }
  }
}

if (import.meta.main) {
  const dir = process.argv[2];
  if (!dir) throw new Error('expected a fresh measurement directory');
  mkdirSync(dir);
  for await (const {input, score, metrics} of loadedTurns()) {
    const prefix = metrics.id + (metrics.wet ? '-wet' : '-dry');
    writeFileSync(join(dir, prefix + '-observations.json'), input, {flag: 'wx'});
    writeFileSync(join(dir, prefix + '-scores.json'), score, {flag: 'wx'});
    console.log(JSON.stringify(metrics));
  }
}
