import {ARCHETYPE_CATALOG} from './frankensim_physics';
import type {RobotPacket} from './lie_fleet';
import {patrolDraw} from './patrol_world_family';
import {WORLD_ARCHETYPES, type WorldFleet, type WorldRobotReading} from './world_fleet';

type Foot = {at: readonly number[]; fz: number};
type Base = Pick<WorldRobotReading, 'yaw'> & {controller: {com: readonly number[]; feet: readonly Foot[]}};
type Wheel = Pick<RobotPacket['joints'], 'left_wheel_rad' | 'right_wheel_rad' | 'mecanum_side_rad'>;
type Observation = {time: number; yaw: number; feet: {x: number; y: number; load: number}[]};

/** Express simulated encoders in the gravity-levelled base frame. The measured
 * point is the mass centre (including payload), as in WorldFleet.read. Use
 * the controller's simultaneous joint geometry for both ends of the vector:
 * the root pose returned by the integrator is one substep newer. No absolute
 * translation or simulator velocity enters the difference between samples. */
function observe(base: Base, time: number): Observation {
  const c = Math.cos(base.yaw), s = Math.sin(base.yaw);
  return {time, yaw: base.yaw, feet: base.controller.feet.map(foot => {
    const dx = foot.at[0]! - base.controller.com[0]!, dy = foot.at[1]! - base.controller.com[1]!;
    return {x: c * dx + s * dy, y: c * dy - s * dx, load: foot.fz};
  })};
}

/** Use only feet bearing weight across both samples. Remove the IMU heading
 * change before differencing or turning in place looks like forward motion.
 * A slipping sole biases this estimate, as it does on hardware. */
function stanceSpeed(old: Observation, now: Observation): number | undefined {
  const dt = now.time - old.time;
  if (!(dt > 0) || now.feet.length !== old.feet.length) return undefined;
  const c = Math.cos(old.yaw - now.yaw), s = Math.sin(old.yaw - now.yaw);
  let x = 0, y = 0, total = 0;
  for (const [i, foot] of now.feet.entries()) {
    const was = old.feet[i]!;
    const load = Math.min(foot.load, was.load);
    if (load < 20) continue; // Ignore a brushing toe and the unloaded leg during transfer.
    x += load * (c * was.x - s * was.y - foot.x);
    y += load * (s * was.x + c * was.y - foot.y);
    total += load;
  }
  return total > 0 ? Math.hypot(x, y) / (total * dt) : undefined;
}

/** The planar drive has already advanced the encoders by its slip factor.
 * Average the two sides to remove yaw and retain the mecanum lateral channel. */
export function wheelSpeed(old: Wheel, now: Wheel, radiusM: number, dt: number) {
  const forward = ((now.left_wheel_rad - old.left_wheel_rad) + (now.right_wheel_rad - old.right_wheel_rad)) / 2;
  const left = (now.mecanum_side_rad ?? 0) - (old.mecanum_side_rad ?? 0);
  return Math.hypot(forward, left) * radiusM / dt;
}

export function encoderKind(archetype: string, world: boolean) {
  if (world && WORLD_ARCHETYPES.has(archetype)) return 'stance-foot';
  const spec = ARCHETYPE_CATALOG[archetype];
  if (!spec || spec.motionClass === 'legged' || spec.motionClass === 'snake') return 'unsupported';
  return 'wheel';
}

/** Each camera generation owns its own state. The world settles a new body at rest.
 * During a short flight phase use the last supported estimate, never a truth sample. */
export class SpeedOdometry {
  private last?: Observation;
  private supportedAt = 0;
  private wheels?: {joints: Wheel; time: number};
  private build = -1;
  speed = 0;

  stance(base: Base, time: number, build: number) {
    const now = observe(base, time);
    if (!this.last || this.build !== build || time <= this.last.time) {
      this.speed = 0;
      this.supportedAt = time;
    } else {
      const speed = stanceSpeed(this.last, now);
      if (speed !== undefined) {
        this.speed = speed;
        this.supportedAt = time;
      } else if (time - this.supportedAt > .125) {
        this.speed = NaN;
      }
    }
    this.last = now;
    this.build = build;
    return this.speed;
  }

  update(robot: RobotPacket, world: WorldFleet | undefined, time: number) {
    const kind = encoderKind(robot.archetype_id, !!world);
    if (kind === 'stance-foot') {
      const base = world!.read(robot.id), t = world!.timeS;
      if (base && t !== null) this.stance(base, t, world!.builds);
      else this.speed = NaN;
    } else if (kind === 'wheel') {
      const radius = Math.max(.05, ARCHETYPE_CATALOG[robot.archetype_id]!.wheel_radius_m);
      this.speed = this.wheels && time > this.wheels.time ?
        wheelSpeed(this.wheels.joints, robot.joints, radius, time - this.wheels.time) : 0;
      this.wheels = {joints: robot.joints, time};
    } else this.speed = NaN;
  }
}

/** The speed sent to BADAS: ground truth or the odometry estimate, with optional seeded readout noise (standard
 * deviation [m/s]) and a multiplicative bias (a fraction: +0.1 reads 10 % fast). Both default to off. */
export function speedSettings(query: URLSearchParams) {
  const source = query.get('speed_source') ?? 'ground-truth';
  if (source !== 'ground-truth' && source !== 'odometry') throw Error('Unknown kitchen speed source');
  const raw = query.get('speed_noise_std_mps') ?? '0', sigma = Number(raw);
  if (!raw.trim() || !Number.isFinite(sigma) || sigma < 0 || sigma > 1) {
    throw Error('Speed noise needs a standard deviation from 0 to 1 m/s');
  }
  const rawBias = query.get('speed_bias') ?? '0', bias = Number(rawBias);
  if (!rawBias.trim() || !Number.isFinite(bias) || bias < -.5 || bias > .5) {
    throw Error('Speed bias is a fraction from -0.5 to 0.5');
  }
  return {source, sigma, bias} as const;
}

/** Counter-addressed Gaussian readout noise on a biased reading. Camera order cannot change a draw, and with neither
 * noise nor bias the reading is the speed itself. */
export function noisySpeed(speed: number, sigma: number, seed: number, tick: number, id: string, bias = 0) {
  if (!sigma && !bias) return speed;
  const biased = speed * (1 + bias);
  if (!sigma) return Math.max(0, biased);
  const key = 'speed/' + id + '/' + tick;
  const z = Math.sqrt(-2 * Math.log(1 - patrolDraw(seed, key + '/u'))) *
    Math.cos(2 * Math.PI * patrolDraw(seed, key + '/v'));
  return Math.max(0, biased + sigma * z);
}
