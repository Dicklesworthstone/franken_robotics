/** Opt-in straight lane for the frozen tug planner. Only the reference line
 * moves. The context, measured body velocities and ground stay physical. */
import {loadActor, type Model} from './steering_compact';
import {breaker, type Body, type Context, type Observation} from './steering_policy';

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

export function lanePolicy(frame: Lane, body: Body, tied: Model, raw: Model) {
  const {observe} = lane(frame);
  const actor = loadActor('compact',body,tied,raw);
  return {
    at(tick: number, reading: Reading, ctx: Context) {
      const input = observe(tick,reading);
      const reason = breaker(ctx,body);
      const action = actor.at(tick,reading.tick,input,ctx);
      return {input,reason,action};
    },
    counts: actor.counts,
  };
}
