/** Convert the steering planner's base-frame translation into the frame
 * used to lay out a biped's next footprint (control.rs, biped plan).
 * These are two bases at the same point. A change of point would also
 * require a lever-arm term. No assumption of left/right joint symmetry. */
import type {WorldFleet, WorldRobotReading} from '../../web/src/kitchen/world_fleet';

const links = {
  g1: ['left_ankle_roll_link', 'right_ankle_roll_link'],
  optimus: ['left.ankle.roll', 'right.ankle.roll'],
} as const;
export type Walker = keyof typeof links;
export type Mode = 'support' | 'wrong-sign';
export interface Soles {
  body: Walker;
  build: number;
  time: number;
  // Scalar-first rotations in controller order, left then right.
  q: number[][];
  slips: number;
  fallen: boolean;
}

export function sample(fleet: WorldFleet, body: Walker, reading: WorldRobotReading): Soles {
  const poses = fleet.linkPoses(body);
  return {body, time: fleet.timeS ?? -1, build: fleet.builds,
    q: links[body].map(key => poses.get(key)?.slice(3) ?? []),
    slips: reading.slip?.slips ?? -1, fallen: reading.fallen};
}

function unit(q: number[] | undefined): q is [number, number, number, number] {
  return q?.length === 4 && q.every(Number.isFinite) && Math.abs(Math.hypot(...q) - 1) <= 1e-6;
}

// Carry the calibrated forward axis through R(now) R(start)^T before
// projecting it onto the floor. Subtracting Euler yaw angles loses the
// ankle tilt and can change the answer under a global yaw relabelling.
function heading(ref: number[], q: number[], yaw: number): [number, number] | null {
  if (!unit(ref) || !unit(q)) return null;
  const [a, b, c, d] = ref, [w, x, y, z] = q;
  const W = w*a+x*b+y*c+z*d, X = x*a-w*b-y*d+z*c;
  const Y = y*a-w*c-z*b+x*d, Z = z*a-w*d-x*c+y*b;
  const f = Math.cos(yaw), l = Math.sin(yaw);
  const u = (W*W+X*X-Y*Y-Z*Z)*f + 2*(X*Y-W*Z)*l;
  const v = 2*(X*Y+W*Z)*f + (W*W-X*X+Y*Y-Z*Z)*l;
  const length = Math.hypot(u,v);
  return length > .5 ? [u/length,v/length] : null;
}

export function transport(mode: Mode, request: {vx: number; omega: number}, reason: string | null,
  launchYaw: number, ref: Soles, now: Soles, time: number, yaw: number, feet: readonly number[][]) {
  const {vx, omega} = request;
  if ((mode !== 'support' && mode !== 'wrong-sign') ||
      !Number.isFinite(vx) || !Number.isFinite(omega) || vx < 0 ||
      Math.abs(omega) > .5 + 1e-15 || vx > .30 * (1 - Math.abs(omega)) + 1e-15) {
    throw new Error('invalid base command');
  }
  const bypass = (why: string) => ({vx, vy: 0, omega, why, mask: 0, angle: 0});
  if (reason !== null) return bypass(reason);
  if (ref.body !== now.body || !(ref.body === 'g1' || ref.body === 'optimus') ||
      ref.build !== now.build || !Number.isSafeInteger(ref.build) || ref.build < 1 ||
      ![launchYaw, yaw, ref.time, now.time, time].every(Number.isFinite) ||
      ref.time < 0 || ref.time > now.time || Math.abs(now.time-time) > 1e-8) return bypass('stale');
  if (now.fallen !== false || ref.fallen !== false || now.slips !== 0 || ref.slips !== 0) return bypass('contact');
  if (feet.length !== 2 || ref.q.length !== 2 || now.q.length !== 2) return bypass('missing');
  let x = 0, y = 0, mask = 0;
  for (const [i, foot] of feet.entries()) {
    const [stance, fz] = foot;
    if ((stance !== 0 && stance !== 1) || !Number.isFinite(fz)) return bypass('support');
    if (!stance || fz! <= 0) continue;
    const axis = heading(ref.q[i]!, now.q[i]!, launchYaw);
    if (!axis) return bypass('orientation');
    if (mask && x*axis[0] + y*axis[1] <= 0) return bypass('ambiguous');
    x += axis[0];
    y += axis[1];
    mask |= 1 << i;
  }
  if (!mask) return bypass('unloaded');
  // The normalized sum of two loaded unit headings bisects the short arc.
  const a = yaw - Math.atan2(y, x);
  const angle = Math.atan2(Math.sin(a), Math.cos(a));
  const vy = vx * Math.sin(angle) * (mode === 'support' ? 1 : -1);
  if (Math.cos(angle) <= 0 || Math.abs(vy) > .10) return bypass('envelope');
  return {vx: vx * Math.cos(angle), vy, omega, why: null, mask, angle};
}
