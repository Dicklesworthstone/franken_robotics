/** Proprioception at a completed kitchen world step. The controller's
 * telemetry is sampled before that step (control.rs::step_controlled). */
import type {KitchenWorldHandle} from '../../web/src/kitchen/frankensim_world';
import {WORLD_SUBSTEP_S} from '../../web/src/kitchen/world_fleet';
import type {Walker} from './steering_support';

export const gravity = 9.80665;
export const switchN = 5;
const feet = {
  g1: ['left_ankle_roll_link', 'right_ankle_roll_link'],
  optimus: ['left.ankle.roll', 'right.ankle.roll'],
} as const;

export interface Layout {
  id: string;
  body: Walker;
  joints: readonly string[];
  feet: readonly string[];
}

/** Simulation-side data only. Keep q and v out of the estimator API. */
export interface SolvedStep {
  layout: Layout;
  time: number;
  q: Float64Array;
  v: Float64Array;
  fz: readonly number[];
}

function validate(s: SolvedStep, layout: Layout) {
  const {q,v,fz,time} = s;
  const {id,body,joints} = s.layout;
  if (!id || id!==layout.id || body!==layout.body || !feet[body] || s.layout.feet.length!==2 ||
      feet[body].some((name,i)=>name!==s.layout.feet[i]) ||
      !joints.length || joints.length!==layout.joints.length || new Set(joints).size!==joints.length ||
      Array.from(joints).some((name,i)=>typeof name!=='string' || !name || name!==layout.joints[i])) {
    throw new Error('invalid sensor layout');
  }
  if (!Number.isFinite(time) || time<0 || q.length!==7+joints.length || v.length!==6+joints.length ||
      !q.every(Number.isFinite) || !v.every(Number.isFinite) || fz.length!==2 ||
      !Number.isFinite(fz[0]) || !Number.isFinite(fz[1])) throw new Error('missing or invalid sensor data');
  if (Math.abs(Math.hypot(q[3]!,q[4]!,q[5]!,q[6]!)-1)>1e-8) throw new Error('invalid base rotation');
}

/** Interval-average specific force (Δv/Δt - g) expressed in the end
 * frame. The native gyro already uses body axes. No Euler derivatives. */
export function observe(previous: SolvedStep, current: SolvedStep) {
  validate(previous,previous.layout);
  validate(current,previous.layout);
  const {time,q,v,fz} = current;
  if (Math.abs(time-previous.time-WORLD_SUBSTEP_S)>1e-9) throw new Error('stale or gapped sensor time');
  const w=q[3]!, x=q[4]!, y=q[5]!, z=q[6]!;
  const dv = (i:number) => (v[i]!-previous.v[i]!)/WORLD_SUBSTEP_S;
  const a=dv(0), b=dv(1), c=dv(2)+gravity;
  // body_q stores the active body-to-world rotation as [w,x,y,z].
  const specificMps2 = [
    (1-2*(y*y+z*z))*a + 2*(x*y+w*z)*b + 2*(x*z-w*y)*c,
    2*(x*y-w*z)*a + (1-2*(x*x+z*z))*b + 2*(y*z+w*x)*c,
    2*(x*z+w*y)*a + 2*(y*z-w*x)*b + (1-2*(x*x+y*y))*c,
  ];
  if (!specificMps2.every(Number.isFinite)) throw new Error('nonfinite specific force');
  return {endS:time,gyroRadS:Array.from(v.subarray(3,6)),specificMps2,
    encodersRad:Array.from(q.subarray(7)),fzN:[...fz],switches:fz.map(n=>n>switchN)};
}

export type Observation = ReturnType<typeof observe>;

/** Independently sum the vertical components of contact forces on one
 * link. Each 18-value record gives the force on B in its contact basis,
 * with A bearing the opposite load (kitchen_world_wasm/src/web.rs). */
export function contactForceZ(records: Float64Array, link: number) {
  if (!Number.isInteger(link) || link<0 || records.length%18!==0 || !records.every(Number.isFinite)) {
    throw new Error('invalid contact record');
  }
  let total=0;
  for(let k=0;k<records.length;k+=18) {
    const sign=Number(records[k+1]===link)-Number(records[k]===link);
    total+=sign*(records[k+7]!*records[k+9]! + records[k+14]!*records[k+10]! + records[k+17]!*records[k+11]!);
  }
  if (!Number.isFinite(total)) throw new Error('nonfinite contact force');
  return total;
}

/** Use in the WorldFleet step callback. Resolve the robot and both
 * ankles from the very world that supplied the velocity sample. */
export function solvedStep(world:KitchenWorldHandle,id:string,body:Walker) {
  const time=world.time(), names=world.link_names(), range=world.link_range(id);
  const layout:Layout={id,body,joints:world.body_q_names(id),feet:[...feet[body]]};
  const contact=world.contacts(),forces=world.link_contact_forces();
  if (range.length!==2 || range[1]!>names.length || forces.length!==3*names.length ||
      contact.length!==18*world.contact_count()) throw new Error('incomplete world readback');
  let maxResidualN=0;
  const fz=layout.feet.map(foot=>{
    const name=id+'/'+foot, link=names.indexOf(name);
    if (link<range[0]! || link>=range[1]! || link!==names.lastIndexOf(name)) throw new Error('unknown foot link');
    const n=forces[3*link+2]!, check=contactForceZ(contact,link);
    maxResidualN=Math.max(maxResidualN,Math.abs(n-check));
    if (!(maxResidualN<=1e-8) || (n>switchN)!==(check>switchN)) throw new Error('inconsistent vertical force');
    return n;
  });
  const step:SolvedStep={layout,time,q:world.body_q(id),v:world.body_v(id),fz};
  if (world.time()!==time) throw new Error('world advanced during readback');
  validate(step,layout);
  return {step,maxResidualN};
}
