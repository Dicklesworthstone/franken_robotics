/** bun tools/pilots/contact_measurements.ts NEW_DIR
 * Simulated IMU at the base origin, link kinematics and measured support
 * forces for paired wrist-loaded turns. The scoring stream is separate.
 */
import {mkdirSync, readFileSync, writeFileSync} from 'node:fs';
import {join} from 'node:path';
import {readStances, type KitchenWorldHandle} from '../../web/src/kitchen/frankensim_world';
import {WorldFleet, WORLD_SUBSTEP_S as dt} from '../../web/src/kitchen/world_fleet';
import {worldRobotModels} from '../../web/src/kitchen/world_models';
import {digest} from '../kitchen_demo/steering_policy';
import {bindings} from '../kitchen_demo/steering_walk';

const ankles = {
  g1: ['left_ankle_roll_link', 'right_ankle_roll_link'],
  optimus: ['left.ankle.roll', 'right.ankle.roll'],
};
const gravity = 9.80665, mass = 1.2, ticks = 1500;
const wetZone = {id: 'left', bounds: [10.1, 12, 12, 13.4] as const,
  mu: .28, outer: .03, width: .06, smooth: true};

/** Body coordinates of a world vector, using scalar-first base orientation. */
function local(q: Float64Array, x: number, y: number, z: number) {
  const w = q[3]!, a = q[4]!, b = q[5]!, c = q[6]!;
  const u = 2*(b*z-c*y), v = 2*(c*x-a*z), t = 2*(a*y-b*x);
  return [x-w*u+b*t-c*v, y-w*v+c*u-a*t, z-w*t+a*v-b*u];
}

function record(dir: string, id: keyof typeof ankles, wet: boolean, world: KitchenWorldHandle) {
  const names = world.link_names();
  const index = (name: string) => {
    const i = names.indexOf(id + '/' + name);
    if (i < 0) throw new Error('missing sensor link ' + name);
    return i;
  };
  const feet = ankles[id].map(index);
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
  let mask = -1, changes = 0;
  for (let k = 0; k < ticks; k++) {
    const from = world.time();
    world.step_controlled(dt);
    const time = world.time(), next = world.body_q(id), nv = world.body_v(id);
    if (Math.abs(time - start - dt*(k+1)) > 1e-9) throw new Error('unmatched sensor clock');
    const accel = local(q, (nv[0]!-v[0]!)/dt, (nv[1]!-v[1]!)/dt, (nv[2]!-v[2]!)/dt + gravity);
    const gyro = Array.from(nv.slice(3,6));
    const links = world.link_poses(), forces = world.link_contact_forces();
    const support = feet.map(i => {
      const lever = local(next, links[7*i]!-next[0]!, links[7*i+1]!-next[1]!, links[7*i+2]!-next[2]!);
      const normal = forces[3*i+2]!;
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
  const prefix = id + (wet ? '-wet' : '-dry');
  const save = (kind: string, data: object) => {
    const bytes = JSON.stringify(data) + '\n';
    writeFileSync(join(dir, prefix + '-' + kind + '.json'), bytes, {flag: 'wx'});
    return digest(bytes);
  };
  const observations = save('observations', {id, wet, wrist, mass, dt, gravity, inputs});
  const scores = save('scores', {observations, truth, stance});
  return {id, wet, wrist, ticks, changes, observations, scores, minMu,
    maxSlipM: Math.max(...stance.map(s => s.slipM)), minPropZ: Math.min(...truth.map(r => r.prop[2]!))};
}

async function main() {
  const dir = process.argv[2];
  if (!dir) throw new Error('expected a fresh measurement directory');
  const b = await bindings(), models = worldRobotModels();
  const wasm = digest(readFileSync(join(import.meta.dir, '../../web/static/kitchen/world/frob_kitchen_world_bg.wasm')));
  mkdirSync(dir);
  for (const id of ['g1', 'optimus'] as const) for (const wet of [false, true]) {
    let world: KitchenWorldHandle | undefined;
    const fleet = new WorldFleet(b, models, null, {
      floorZones: wet ? [wetZone] : [], torqueReadback: true, slipReadback: true,
    }, w => { world = w; });
    try {
      fleet.sync([{archetype: id, id, x: 10, y: 12, yaw: 0}], []);
      fleet.step(dt);
      if (!world) throw new Error('missing world');
      console.log(JSON.stringify({wasm, urdf: digest(models[id]!.urdf), ...record(dir, id, wet, world)}));
    } finally {
      fleet.dispose();
    }
  }
}

if (import.meta.main) await main();
