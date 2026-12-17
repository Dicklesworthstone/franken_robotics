/** Straight lane for the offline frozen tug planner. Only the reference
 * line moves. Context, measured body velocities and ground stay physical. */
import {loadActor, type Model} from './steering_compact';
import {chassis, steeringPolicy, type Checkpoint, type Platform} from './steering_default';
import {breaker, type Body, type Context, type Observation} from './steering_policy';
export {loadCheckpoint} from './steering_default';

export interface Pose {x: number; y: number; yaw: number}
export interface Lane extends Pose {units: 'm,rad'; revision: number}
export interface Reading extends Pose {vxBody: number; revision: number; tick: number}

export function wrap(angle: number) {
  if (!Number.isFinite(angle)) throw new Error('nonfinite angle');
  return Math.abs(angle) <= Math.PI ? angle : Math.atan2(Math.sin(angle), Math.cos(angle));
}

function checked(p: Pose) {
  if (!p || ![p.x,p.y,p.yaw].every(Number.isFinite)) throw new Error('invalid pose');
  return p;
}

export function lane(frame: Lane) {
  const {x,y,yaw} = checked(frame);
  const {revision,units} = frame;
  if (units !== 'm,rad' || Math.abs(yaw) > Math.PI || !Number.isSafeInteger(revision) || revision < 1) {
    throw new Error('invalid lane frame');
  }
  const c = Math.cos(yaw), s = Math.sin(yaw);
  function world(pose: Pose) {
    const p = checked(pose);
    return checked({x:x + (c*p.x - s*p.y), y:y + (s*p.x + c*p.y), yaw:wrap(yaw + p.yaw)});
  }
  function local(pose: Pose) {
    const p = checked(pose);
    const dx = p.x - x, dy = p.y - y;
    return checked({x:c*dx + s*dy, y:c*dy - s*dx, yaw:wrap(p.yaw - yaw)});
  }
  function observe(tick: number, r: Reading): Observation {
    if (!Number.isSafeInteger(tick) || tick < 0 || !r || r.tick !== tick || r.revision !== revision) {
      throw new Error('stale lane or observation');
    }
    const p = local(r);
    // Same fixed 1.15 m lookahead and body-forward speed as steering_study.
    const lateral = -p.y*Math.cos(p.yaw) - 1.15*Math.sin(p.yaw);
    if (![lateral,r.vxBody].every(Number.isFinite)) throw new Error('invalid lane observation');
    return [lateral, r.vxBody];
  }
  return {world,local,observe};
}

/** Use lanePolicy(frame, platform, loadCheckpoint(dir, panelPin, seed, steps)).
 * Explicit tied/raw pairs keep the compact evaluator for historical replays.
 * The observation check precedes both inference and the raw backup. */
export function lanePolicy(frame: Lane, ...args: [Platform, Checkpoint] | [Body, Model, Model]) {
  const {observe} = lane(frame);
  const body = chassis(args[0]);
  const actor = args.length === 2 ? steeringPolicy(args[0],args[1]) : loadActor('compact',body,args[1],args[2]);
  return {
    at(tick: number, reading: Reading, ctx: Context) {
      const input = observe(tick,reading);
      const reason = breaker(ctx,body);
      const action = actor.decide(input,ctx);
      return {input,reason,action};
    },
    counts: actor.counts,
    calibrationCalls: 'calibrationCalls' in actor ? actor.calibrationCalls : 0,
  };
}
