/** Frozen tug lane controller. The panel pin is supplied by the caller, never
 * learned from the files being loaded. Both policies come from the same row. */
import {readFileSync} from 'node:fs';
import {join} from 'node:path';
import {ARCHETYPE_CATALOG} from '../../web/src/kitchen/frankensim_physics';
import {breaker, digest, forward, project, reload, width, type Action, type Body,
  type Context, type Observation} from './steering_policy';
import {clipLength} from './steering_results';
import type {Walker} from './steering_support';

export type Platform = Body | Walker;
type Point = {seed: number; steps: number; augment: string; raw: string};

export function steeringPanel(bytes: Buffer, pin: string) {
  if (digest(bytes) !== pin) throw new Error('changed steering panel');
  const {points}: {points: Point[]} = JSON.parse(bytes.toString());
  if (!Array.isArray(points)) throw new Error('missing checkpoints');
  return (seed: number, steps: number, read: (file: string) => Buffer) => {
    const matches = points.filter(p => p.seed === seed && p.steps === steps);
    if (!Number.isSafeInteger(seed) || seed < 0 || ![96,768].includes(steps) || matches.length !== 1) {
      throw new Error('missing, unsupported or ambiguous checkpoint');
    }
    const {augment,raw} = matches[0]!;
    if (augment === raw) throw new Error('missing separate steering backup');
    const load = (arm: 'augment'|'raw', id: string) => {
      const bytes = read([seed,arm,steps/clipLength].join('-')+'.safetensors');
      return reload(bytes,id);
    };
    const primary = load('augment',augment), backup = load('raw',raw);
    return Object.freeze({seed,steps,augment,raw, weights: () => ({primary:primary.slice(), backup:backup.slice()})});
  };
}

export function loadCheckpoint(dir: string, pin: string, seed: number, steps: number) {
  return steeringPanel(readFileSync(join(dir,'panel.json')),pin)(seed,steps,file => readFileSync(join(dir,file)));
}
export type Checkpoint = ReturnType<typeof loadCheckpoint>;

/** drive() subtracts clamped brake from clamped throttle before the chassis
 * speed limit. Bound that net step relative to the measurement, in both
 * directions. 0.10 m/s over the first 1/60 s substep asks for at most
 * 6 m/s² longitudinally on the dry course. Never delay a stop request. */
export function wheelAction([angle,throttle,brake]: Action, speed: number, gain: number): Action {
  const steer = Math.min(.52,Math.max(-.52,gain*angle));
  const target = Math.min(1,Math.max(0,throttle)) - Math.min(1,Math.max(0,brake));
  if (target <= 0 || Math.abs(target-speed) <= .10) return [steer,throttle,brake];
  const limited = Math.min(1,Math.max(0,speed + Math.sign(target-speed)*.10));
  // Express the limited net command without double-charging the brake.
  return [steer,limited,0];
}

/** Match the tug's pure-pursuit small-error response at cruise. The two
 * measurements cost two forwards once at load. They need neither labels
 * from a rollout nor the destination body's pose or wheelbase. */
export function steeringGain(head: (x: Observation) => Action) {
  const probe = .01;
  const nominal = Math.atan2(2*ARCHETYPE_CATALOG.ackermann!.wheelbase_m*probe,1.15**2);
  const measured = project(head,[probe,.82])[0];
  if (!(measured > 0)) throw new Error('non-restoring steering response');
  return Math.min(3,nominal/measured);
}

export function chassis(platform: Platform): Body {
  switch (platform) {
    case 'g1': case 'optimus': return 'ackermann'; // source convention for twist()
    case 'ackermann': case 'diff-drive': return platform;
    default: throw new Error('unknown lane platform');
  }
}

export function steeringPolicy(platform: Platform, checkpoint: Checkpoint) {
  const body = chassis(platform), wheels = platform === body;
  const {primary,backup} = checkpoint.weights(), hidden = new Float64Array(width);
  let calls = 0, fallback = 0;
  const head = (x: Observation) => forward(primary,x,hidden);
  const gain = wheels ? steeringGain(head) : 1;
  function decide(x: Observation, ctx: Context): Action {
    if (x.length !== 2 || ![ctx.sensorY,ctx.payloadY,ctx.goalY].every(Number.isFinite)) {
      throw new Error('invalid steering observation or context');
    }
    if (breaker(ctx,body)) {
      const action = forward(backup,x,hidden);
      calls++;
      fallback++;
      return action;
    }
    // Remove the entire even steering component at the measured speed.
    // The walkers already have their own twist envelope and slew controller.
    const projected = project(head,x);
    calls += 2;
    return wheels ? wheelAction(projected,x[1],gain) : projected;
  }
  return {decide, calibrationCalls:wheels ? 2 : 0, counts: () => ({calls,fallback})};
}
