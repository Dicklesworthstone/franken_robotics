/** Offline tug and walker steering. The lane is expressed in its initial
 * tangent frame. Sensors, body velocities and ground stay physical. */
import {ARCHETYPE_CATALOG} from '../../web/src/kitchen/frankensim_physics';
import {loadActor, type Model} from './steering_compact';
import {compoundProfile, type Compound} from './steering_compound';
import {chassis, steeringPolicy, type Checkpoint, type Platform} from './steering_default';
import {breaker, type Action, type Body, type Context, type Observation} from './steering_policy';
export {loadCheckpoint} from './steering_default';

export interface Pose {x: number; y: number; yaw: number}
export type Curve = {kind: 'arc'; curvaturePerM: number} |
  {kind: 'sine'; amplitudeM: number; wavelengthM: number};
export interface Lane extends Pose {units: 'm,rad'; revision: number; curve?: Curve | Compound}
export interface Reading extends Pose {vxBody: number; revision: number; tick: number}

export function wrap(angle: number) {
  if (!Number.isFinite(angle)) throw new Error('nonfinite angle');
  return Math.abs(angle) <= Math.PI ? angle : Math.atan2(Math.sin(angle), Math.cos(angle));
}

function checked(p: Pose) {
  if (!p || ![p.x,p.y,p.yaw].every(Number.isFinite)) throw new Error('invalid pose');
  return p;
}

// Project onto the nearest point of the reference line. Positive offset
// and curvature both point left. Snapshot the geometry at this revision.
function projection(curve?: Lane['curve']) {
  const straight = (p: Pose) => ({offset:p.y, heading:p.yaw, curvature:0});
  if (curve === undefined) return straight;
  if (curve?.kind === 'compound') {
    const {foot} = compoundProfile(curve);
    return ({x,y,yaw}: Pose) => {
      const {offset,tangent,curvature} = foot(x,y);
      return {offset,heading:wrap(yaw-tangent),curvature};
    };
  }
  if (curve?.kind === 'arc') {
    const k = curve.curvaturePerM;
    if (!Number.isFinite(k) || Math.abs(k) > .5) throw new Error('invalid lane curvature');
    if (k === 0) return straight;
    return ({x,y,yaw}: Pose) => {
      const a = k*x, b = 1-k*y, radius = Math.hypot(a,b);
      if (radius < 1e-7) throw new Error('ambiguous arc centre');
      // Rationalize (1-radius)/k to avoid cancellation near a straight.
      return {offset:(2*y-k*(x*x+y*y))/(1+radius), heading:wrap(yaw-Math.atan2(a,b)), curvature:k};
    };
  }
  if (curve?.kind !== 'sine') throw new Error('unknown lane curve');
  const {amplitudeM:a,wavelengthM} = curve;
  const w = 2*Math.PI/wavelengthM, peak = Math.abs(a*w*w);
  if (!(wavelengthM > 0) || ![a,wavelengthM,w,peak].every(Number.isFinite) || peak > .5) {
    throw new Error('invalid sinusoidal lane');
  }
  return ({x,y,yaw}: Pose) => {
    // f(u) = a(1-cos(wu)). At the foot the displacement is normal to
    // the tangent. Require a strictly convex squared distance so residual(u)
    // is strictly increasing on (-inf, +inf) with unique root inside [x-span, x+span].
    const dMax = Math.abs(y-a)+Math.abs(a);
    if (dMax*peak >= 1) throw new Error('ambiguous lane projection');
    const span = dMax*Math.abs(a*w);
    let lo = x-span, hi = x+span, u = x;
    for (let i=0;i<56;i++) {
      const c = Math.cos(w*u), slope = a*w*Math.sin(w*u), d = y-a*(1-c);
      const bend = a*w*w*c, norm2 = 1+slope*slope;
      const residual = u-x-d*slope;
      if (Math.abs(residual) < 1e-12) {
        return {offset:d*Math.sqrt(norm2),heading:wrap(yaw-Math.atan(slope)),curvature:bend/norm2**1.5};
      }
      if (residual > 0) hi = u; else lo = u;
      const next = u-residual/(norm2-d*bend);
      u = next > lo && next < hi ? next : (lo+hi)/2;
    }
    throw new Error('lane projection did not converge');
  };
}

export function lane(frame: Lane) {
  const {x,y,yaw} = checked(frame);
  const {revision,units} = frame;
  if (units !== 'm,rad' || Math.abs(yaw) > Math.PI || !Number.isSafeInteger(revision) || revision < 1) {
    throw new Error('invalid lane frame');
  }
  const c = Math.cos(yaw), s = Math.sin(yaw);
  const project = projection(frame.curve);
  function world(pose: Pose) {
    const p = checked(pose);
    return checked({x:x + (c*p.x - s*p.y), y:y + (s*p.x + c*p.y), yaw:wrap(yaw + p.yaw)});
  }
  function local(pose: Pose) {
    const p = checked(pose);
    const dx = p.x - x, dy = p.y - y;
    return checked({x:c*dx + s*dy, y:c*dy - s*dx, yaw:wrap(p.yaw - yaw)});
  }
  function measure(tick: number, r: Reading) {
    if (!Number.isSafeInteger(tick) || tick < 0 || !r || r.tick !== tick || r.revision !== revision) {
      throw new Error('stale lane or observation');
    }
    const {offset,heading,curvature} = project(local(r));
    // Same fixed 1.15 m lookahead and body-forward speed as steering_study.
    const lateral = -offset*Math.cos(heading) - 1.15*Math.sin(heading);
    if (![lateral,r.vxBody,curvature].every(Number.isFinite)) throw new Error('invalid lane observation');
    const input: Observation = [lateral,r.vxBody];
    return {input,curvature};
  }
  const observe = (tick: number, r: Reading) => measure(tick,r).input;
  return {world,local,observe,measure};
}

/** With no weights use the fixed feedback law. A pinned checkpoint uses
 * the projected head. Explicit tied/raw pairs retain compact inference. */
export function lanePolicy(frame: Lane, ...args: [Platform] | [Platform, Checkpoint] | [Body, Model, Model]) {
  const body = chassis(args[0]);
  const actor = args.length === 1 ? null : args.length === 2
    ? steeringPolicy(args[0],args[1]) : loadActor('compact',body,args[1],args[2]);
  return laneFeedback(frame,args[0],actor);
}

export interface LaneActor {
  decide: (input: Observation, ctx: Context) => Action;
  counts: () => {calls:number;fallback:number};
  calibrationCalls?: number;
}

/** Share the curvature adapter with the offline frozen-head comparison.
 * The actor receives only the two observations and the context guard. */
export function laneFeedback(frame: Lane, platform: Platform, actor: LaneActor | null) {
  const {measure} = lane(frame);
  const body = chassis(platform), wheels = body === platform;
  const wheelbase = ARCHETYPE_CATALOG.ackermann?.wheelbase_m;
  if (!wheelbase || wheelbase <= 0 || !Number.isFinite(wheelbase)) throw new Error('invalid tug wheelbase');
  let stops = 0;
  return {
    at(tick: number, reading: Reading, ctx: Context) {
      const {input,curvature} = measure(tick,reading);
      if (![ctx.sensorY,ctx.payloadY,ctx.goalY].every(Number.isFinite)) throw new Error('invalid lane context');
      const reason = breaker(ctx,body);
      let action: Action;
      if (actor) action = actor.decide(input,ctx);
      else if (reason) {
        // Without a raw checkpoint there is no admitted backup to drive.
        stops++;
        action = [0,0,1];
      } else {
        const speed = wheels ? Math.min(1,Math.max(0,input[1]+.10)) : 1;
        action = [Math.tanh(input[0]),speed,0];
      }
      if (!reason && curvature !== 0) {
        // Add curvatures, not steering angles. drive() and twist() both
        // interpret the angle at the source tug's wheelbase.
        const delta = Math.max(-.52,Math.min(.52,action[0]));
        const angle = Math.atan(Math.tan(delta)+wheelbase*curvature);
        action = [Math.max(-.52,Math.min(.52,angle)),action[1],action[2]];
      }
      return {input,reason,action};
    },
    counts: actor?.counts ?? (() => ({calls:0,fallback:stops})),
    calibrationCalls: actor?.calibrationCalls ?? 0,
  };
}
