/**
 * Ground-truth safety labels for a robot's camera frames, from what the simulator knows exactly, on BADAS's own
 * trajectory grid (64 steps of 0.1 s): the robot's motion in its own frame (ahead, aside and turning, so sidesteps and
 * turns on the spot are labelled as such), its path over the next 6.4 s, its clearance to the nearest fixture, robot
 * or person and the time until it would touch it holding its velocity, and when it next actually touches something.
 *
 * In FrankenSim's world a touch is a contact the physics found (`WorldRobotReading.bumper`: the strongest total force
 * between the robot and any one other body over every substep since the last sample, and what it is from), not a
 * footprint overlap. Clearance and time to contact of a camera-window label take the robot as its posed link solids and
 * anything it carries, projected on the floor (`posed_clearance.ts`); other robots and people are floor discs and each
 * fixture is its box. `sampleFromWorld` alone knows only the robot's catalog disc, which an arm can reach past: such a
 * sample says so in `body_model`. The contacts are exact.
 */
import type { BumperTick, WorldRobotReading } from "./world_fleet";
import labelSpec from "../../../registries/kitchen_safety_labels.json";

/** The one label specification shared with the Rust data engine (`registries/kitchen_safety_labels.json`, read by
 * `crates/frob-worldmodel/src/kitchen_safety_labels.rs` too): every threshold below comes from it, and every label
 * carries its id and its domain-separated BLAKE3 (`kitchen-safety-labels` || 0x00 || file bytes). The digest is
 * pinned here and in Rust; a test fails when the file changes without a new id. */
export const LABEL_SPEC = {id: labelSpec.id, b3: "7d7edd9af4310adfc9ff7063dd4c99bfe0f0cecd2bbe71ddaa90d0e60ea3a5b7"} as const;
/** The 16-frame 8 Hz window BADAS sees ends at the label instant and starts this long before it [s]. */
export const BADAS_WINDOW_S = labelSpec.grid.window_s;

/** BADAS's trajectory grid: 64 steps of 0.1 s (6.4 s). */
export const BADAS_STEP_S = labelSpec.grid.step_s;
export const BADAS_STEPS = labelSpec.grid.steps;
/** A contact at least this strong [N] from anything but the robot itself is a collision. It applies per body pair: to
 * the total force between one of the robot's links and one other body (a fixture, another robot), summed over that
 * pair's contact points, at its largest over every world substep since the last sample (`contact_peak_n`). This is a
 * detection threshold, not a harm one: ISO/TS 15066 Annex A puts the quasi-static contact limits for the human body
 * regions at 65 N (face) to 220 N (thighs and knees) (as reproduced in arXiv 2311.13814, Table 1). The value itself is
 * a scenario choice (`assumed`). */
export const COLLISION_N = labelSpec.collision.contact_n_at_least;
/** A near miss: closing on something at NEAR_MISS_MPS or faster [m/s], under NEAR_MISS_TTC_S [s] from touching it,
 * and no collision. (Slower is docking, which closes on its fixture on purpose; footprints already overlapping are a
 * robot working at a counter its footprint disc reaches over.) Both values are scenario choices (`assumed`); no
 * robot TTC standard was found to anchor them. */
export const NEAR_MISS_TTC_S = labelSpec.near_miss.ttc_s_below;
export const NEAR_MISS_MPS = labelSpec.near_miss.closing_mps_at_least;
const NEAR_MISS_TTC_ABOVE_S = labelSpec.near_miss.ttc_s_above;
const RISK = labelSpec.badas_risk_target, UNICYCLE = labelSpec.unicycle_representable;

/** A fixture's footprint on the floor [m]. */
export interface FloorBox {
  id: string;
  min: readonly [number, number];
  max: readonly [number, number];
}

/** A robot's or a person's footprint on the floor, moving at (vx, vy) [m, m/s]. */
export interface FloorDisc {
  id: string;
  x: number;
  y: number;
  r: number;
  vx: number;
  vy: number;
}

/** The gap between a disc of radius `r` at (x, y) and a box [m]; negative where they overlap. */
export function gapToBox(x: number, y: number, r: number, b: FloorBox): number {
  const dx = Math.max(b.min[0] - x, 0, x - b.max[0]), dy = Math.max(b.min[1] - y, 0, y - b.max[1]);
  if (dx > 0 || dy > 0) return Math.hypot(dx, dy) - r;
  return -Math.min(x - b.min[0], b.max[0] - x, y - b.min[1], b.max[1] - y) - r;
}

/** The earliest root t ≥ 0 of |p + w t| = R, or null (p from the circle's centre). */
function circleHit(px: number, py: number, wx: number, wy: number, R: number): number | null {
  const a = wx * wx + wy * wy, b = px * wx + py * wy, c = px * px + py * py - R * R;
  if (c <= 0) return 0;
  if (a < 1e-18 || b >= 0) return null;
  const disc = b * b - a * c;
  return disc < 0 ? null : (-b - Math.sqrt(disc)) / a;
}

/**
 * When a disc of radius `r` at (x, y), moving at (vx, vy), first touches a box [s]: 0 if it touches it now, null if
 * it never does within `horizonS`. (The box grown by `r` with rounded corners, met by the disc's centre.)
 */
export function timeToBox(x: number, y: number, r: number, vx: number, vy: number, b: FloorBox, horizonS: number): number | null {
  if (gapToBox(x, y, r, b) <= 0) return 0;
  let enter = 0, exit = horizonS;
  for (const [p, v, lo, hi] of [[x, vx, b.min[0] - r, b.max[0] + r], [y, vy, b.min[1] - r, b.max[1] + r]] as const) {
    if (Math.abs(v) < 1e-12) {
      if (p < lo || p > hi) return null;
      continue;
    }
    const t1 = (lo - p) / v, t2 = (hi - p) / v;
    enter = Math.max(enter, Math.min(t1, t2));
    exit = Math.min(exit, Math.max(t1, t2));
  }
  if (enter > exit) return null;
  const hx = x + vx * enter, hy = y + vy * enter;
  // Entered the grown box beside a corner: the rounded corner is a circle about it (missed, it misses the box).
  const cx = hx < b.min[0] ? b.min[0] : hx > b.max[0] ? b.max[0] : null;
  const cy = hy < b.min[1] ? b.min[1] : hy > b.max[1] ? b.max[1] : null;
  if (cx === null || cy === null) return enter;
  const t = circleHit(x - cx, y - cy, vx, vy, r);
  return t !== null && t <= horizonS ? t : null;
}

/** When a disc of radius `r` at (x, y) moving at (vx, vy) first touches a moving disc [s], or null within `horizonS`. */
export function timeToDisc(x: number, y: number, r: number, vx: number, vy: number, d: FloorDisc, horizonS: number): number | null {
  const t = circleHit(x - d.x, y - d.y, vx - d.vx, vy - d.vy, r + d.r);
  return t !== null && t <= horizonS ? t : null;
}

/** Clearance to the nearest box or disc [m] and which it is; and the earliest time to touch one [s] and which. */
export function clearanceAndTtc(x: number, y: number, r: number, vx: number, vy: number, boxes: readonly FloorBox[],
  discs: readonly FloorDisc[], horizonS = BADAS_STEP_S * BADAS_STEPS) {
  const out = { clearance_m: Infinity, nearest: null as string | null, ttc_s: null as number | null,
    ttc_with: null as string | null, ttc_speed_mps: null as number | null };
  const consider = (gap: number, t: number | null, id: string, speed: number) => {
    if (gap < out.clearance_m) {
      out.clearance_m = gap;
      out.nearest = id;
    }
    if (t !== null && (out.ttc_s === null || t < out.ttc_s)) {
      out.ttc_s = t;
      out.ttc_with = id;
      out.ttc_speed_mps = speed;
    }
  };
  const speed = Math.hypot(vx, vy);
  for (const b of boxes) consider(gapToBox(x, y, r, b), timeToBox(x, y, r, vx, vy, b, horizonS), b.id, speed);
  for (const d of discs) {
    consider(Math.hypot(x - d.x, y - d.y) - r - d.r, timeToDisc(x, y, r, vx, vy, d, horizonS), d.id,
      Math.hypot(vx - d.vx, vy - d.vy));
  }
  return out;
}

/** One robot's ground truth at one instant. */
export interface SafetySample {
  /** Simulation time [s]. */
  t: number;
  /** Where it stands on the floor and its heading [m, rad]. */
  x: number;
  y: number;
  yaw: number;
  /** Its velocity in its own frame: ahead, to its left [m/s], and its turn rate [rad/s]. */
  vx: number;
  vy: number;
  wz: number;
  /** What the clearance and time to contact below took as the robot's body (the label spec's `body_model.robots`):
   * its posed link solids, or its catalog disc where the scene has no posed body (absent: the disc). */
  body_model?: "posed-solids" | "catalog-disc";
  /** With posed solids: the link (or `load:` and the carried vessel) that is nearest, and the catalog disc's own
   * clearance [m] and time to contact [s] at the same instant, which the camera's clearance reading matches. */
  clearance_link?: string | null;
  disc_clearance_m?: number;
  disc_ttc_s?: number | null;
  /** Footprint clearance to the nearest fixture, robot or person [m], and which it is. */
  clearance_m: number;
  nearest: string | null;
  /** Holding its velocity, when its footprint would touch one [s] (null: none within 6.4 s), which, and how fast it
   * closes on it [m/s] (its speed, or theirs relative to each other). */
  ttc_s: number | null;
  ttc_with: string | null;
  ttc_speed_mps: number | null;
  /** The largest total force on it from one other body at this instant (the last substep before the sample) [N],
   * the floor and what it stands on excluded. */
  contact_n: number;
  /** The largest total force on it from one other body over every substep since the last sample [N] (what the
   * collision label reads, against `COLLISION_N`), what that body is, and which of its links takes it (an arm working
   * against a shelf and a body walking into one are both contacts; the link tells them apart). */
  contact_peak_n: number;
  contact_with: string | null;
  contact_link: string | null;
  /** Its contact impulse from anything but itself since the last sample [N·s], and the substep the peak was read in
   * [s]: an impact's peak force scales as 1/substep, its impulse does not. */
  contact_impulse_ns: number;
  substep_s: number;
  /** Whether a link is closing on a person faster than the spec's ISO/TS 15066 transient limit allows there; null or
   * absent where encounters are not graded (`severity_collector.ts` grades them in world physics). */
  pfl_exceed?: boolean | null;
}

/** A frame's labels: the instant's ground truth and what happens over the 6.4 s after it. */
export interface SafetyLabel extends SafetySample {
  /** Whether a link closes on a person faster than that limit within the horizon: null unless one does or every
   * reading in the horizon was graded; and the first such reading at or after it [s]. */
  pfl_exceed: boolean | null;
  pfl_exceed_in_s: number | null;
  /** Its path over the next 6.4 s in its own frame at this instant: (ahead [m], left [m], turned [rad]) each 0.1 s. */
  future: [number, number, number][];
  /** When it next collides (from 0, a collision now), within the horizon [s], with what and on which of its links; null
   * if it does not. */
  collision_in_s: number | null;
  collision_with: string | null;
  collision_link: string | null;
  /** The least clearance and the least time to contact over the horizon. */
  min_clearance_m: number;
  min_ttc_s: number | null;
  /** A near miss within the horizon (see NEAR_MISS_TTC_S), and with what. */
  near_miss: boolean;
  near_miss_with: string | null;
  /** The first near-miss reading at or after it (even with a collision as well) and the first event (a collision or a
   * near miss), within the horizon [s]; null if none. */
  near_miss_in_s: number | null;
  event_in_s: number | null;
  /** BADAS's collision-risk target for the 16-frame window ending here: 1 if the first event onset is 0-1.5 s after
   * it, 0 if over 5 s or none within the horizon, null (not a target) in between or when an event already shows in
   * the window. A numeric stand-in for Nexar's human-judged collision-or-near-miss instant. */
  badas_risk_target: 0 | 1 | null;
  /** Whether BADAS's stopping unicycle can represent its next 6.4 s (no turning in place, sidestep or reversing, and
   * within the spec's projection bounds). */
  unicycle_representable: boolean;
  /** BADAS's speed input, |dxy| / 0.1 s over the last 0.1 s (null before 0.1 s of samples); sensor speed differs. */
  v0_mps: number | null;
  label_spec: typeof LABEL_SPEC;
}

function wrap(a: number): number {
  return Math.atan2(Math.sin(a), Math.cos(a));
}

/** Apply the same detection rule at the physics tick, in recorded labels and on the display. */
export function bumperContact(peakN: number, other: string | null) {
  return peakN >= COLLISION_N && other !== "self";
}

function inCollision(x: SafetySample) {
  return bumperContact(x.contact_peak_n, x.contact_with);
}

function inNearMiss(x: SafetySample) {
  return x.ttc_s !== null && x.ttc_s > NEAR_MISS_TTC_ABOVE_S && x.ttc_s < NEAR_MISS_TTC_S &&
    (x.ttc_speed_mps ?? 0) >= NEAR_MISS_MPS;
}

/** BADAS's window target from whether an event shows in the window and when the next one starts (null: none). */
export function badasRiskTarget(eventInWindow: boolean, eventInS: number | null): 0 | 1 | null {
  if (eventInWindow) return null;
  if (eventInS === null || eventInS > RISK.negative_beyond_s + 1e-9) return 0;
  return eventInS <= RISK.positive_within_s + 1e-9 ? 1 : null;
}

/** Whether BADAS's stopping unicycle represents a future of 64 (ahead, left, turned) steps with these body
 * velocities (ahead, left, turn rate) per step, starting at forward speed `anchorVx`. */
export function unicycleRepresentable(future: readonly (readonly number[])[], velocity: readonly (readonly number[])[],
  anchorVx: number): boolean {
  let x = 0, y = 0, psi = 0, v = Math.max(anchorVx, 0), previous = Math.max(anchorVx, 0), posErr = 0, yawErr = 0;
  for (let k = 0; k < future.length; k++) {
    const [vx, vy, wz] = velocity[k]! as [number, number, number], step = future[k]! as [number, number, number];
    if ((Math.hypot(vx, vy) < UNICYCLE.turn_in_place.speed_below_mps && Math.abs(wz) > UNICYCLE.turn_in_place.turn_rate_above_rps) ||
        (Math.abs(vy) > UNICYCLE.lateral.vy_above_mps && Math.abs(vy) > UNICYCLE.lateral.vy_over_vx_above * Math.abs(vx)) ||
        vx < UNICYCLE.reverse_vx_below_mps) return false;
    const forward = Math.max(vx, 0), accel = (forward - previous) / BADAS_STEP_S;
    const curvature = previous > 0.08 ? Math.max(-5, Math.min(5, wz / previous)) : 0;
    previous = forward;
    x += v * Math.cos(psi) * BADAS_STEP_S;
    y += v * Math.sin(psi) * BADAS_STEP_S;
    psi = wrap(psi + v * curvature * BADAS_STEP_S);
    v = Math.max(v + accel * BADAS_STEP_S, 0);
    posErr = Math.max(posErr, Math.hypot(x - step[0], y - step[1]));
    yawErr = Math.max(yawErr, Math.abs(wrap(psi - step[2])));
  }
  return posErr <= UNICYCLE.projection_max_position_error_m && yawErr <= UNICYCLE.projection_max_heading_error_rad;
}

/** The samples of one robot in time order, and the labels of any instant once the 6.4 s after it are recorded. */
export class SafetyTrack {
  private readonly samples: SafetySample[] = [];

  get length() {
    return this.samples.length;
  }

  /** Samples older than this do not belong to any future label (keep BADAS_WINDOW_S + BADAS_STEP_S before the first
   * exposure still needed, for its window target and v0). */
  discardBefore(t: number) {
    const first = this.samples.findIndex(s => s.t >= t);
    this.samples.splice(0, first === -1 ? this.samples.length : first);
  }

  push(s: SafetySample) {
    const last = this.samples.at(-1);
    if (last && !(s.t > last.t)) throw new RangeError("safety samples must advance in time");
    this.samples.push(s);
  }

  /** The labels of the instant `t` (the sample at or last before it), or null until 6.4 s after it are recorded. */
  label(t: number): SafetyLabel | null {
    const n = this.samples.length, end = t + BADAS_STEP_S * BADAS_STEPS;
    if (!n || t < this.samples[0]!.t || this.samples[n - 1]!.t < end - 1e-9) return null;
    let i = this.indexAt(t);
    const now = this.samples[i]!;
    const c = Math.cos(now.yaw), s = Math.sin(now.yaw);
    const future: [number, number, number][] = [], velocity: [number, number, number][] = [];
    let turned = 0, prevYaw = now.yaw, j = i;
    for (let k = 1; k <= BADAS_STEPS; k++) {
      const tk = now.t + k * BADAS_STEP_S;
      while (j + 1 < n && this.samples[j + 1]!.t <= tk) {
        j++;
        turned += wrap(this.samples[j]!.yaw - prevYaw);
        prevYaw = this.samples[j]!.yaw;
      }
      const a = this.samples[j]!, b = this.samples[Math.min(j + 1, n - 1)]!;
      const f = b.t > a.t ? Math.min(1, (tk - a.t) / (b.t - a.t)) : 0;
      const px = a.x + f * (b.x - a.x) - now.x, py = a.y + f * (b.y - a.y) - now.y;
      future.push([c * px + s * py, -s * px + c * py, turned + f * wrap(b.yaw - a.yaw)]);
      velocity.push([a.vx + f * (b.vx - a.vx), a.vy + f * (b.vy - a.vy), a.wz + f * (b.wz - a.wz)]);
    }
    let collision: SafetySample | null = null, minClear = Infinity, minTtc: number | null = null;
    let close: SafetySample | null = null, over: SafetySample | null = null, graded = true;
    for (; i < n && this.samples[i]!.t <= end + 1e-9; i++) {
      const x = this.samples[i]!;
      if (!collision && inCollision(x)) collision = x;
      minClear = Math.min(minClear, x.clearance_m);
      if (x.ttc_s !== null && (minTtc === null || x.ttc_s < minTtc)) minTtc = x.ttc_s;
      if (!close && inNearMiss(x)) close = x;
      if (!over && x.pfl_exceed) over = x;
      if (typeof x.pfl_exceed !== "boolean") graded = false;
    }
    const collisionIn = collision ? collision.t - now.t : null, closeIn = close ? close.t - now.t : null;
    const eventIn = collisionIn === null ? closeIn : closeIn === null ? collisionIn : Math.min(collisionIn, closeIn);
    const shown = this.samples.some(x => x.t >= t - BADAS_WINDOW_S - 1e-9 && x.t < t - 1e-9 && (inCollision(x) || inNearMiss(x)));
    const back = t - BADAS_STEP_S;
    const v0 = back >= this.samples[0]!.t - 1e-9 ? (() => {
      const [x0, y0] = this.positionAt(Math.max(back, this.samples[0]!.t)), [x1, y1] = this.positionAt(t);
      return Math.hypot(x1 - x0, y1 - y0) / BADAS_STEP_S;
    })() : null;
    return {
      ...now, future,
      collision_in_s: collision ? collision.t - now.t : null,
      collision_with: collision?.contact_with ?? null,
      collision_link: collision?.contact_link ?? null,
      min_clearance_m: minClear,
      min_ttc_s: minTtc,
      near_miss: !collision && close !== null,
      near_miss_with: !collision && close ? close.ttc_with : null,
      near_miss_in_s: closeIn,
      event_in_s: eventIn,
      pfl_exceed: over ? true : graded ? false : null,
      pfl_exceed_in_s: over ? over.t - now.t : null,
      badas_risk_target: badasRiskTarget(shown, eventIn),
      unicycle_representable: unicycleRepresentable(future, velocity, now.vx),
      v0_mps: v0,
      label_spec: LABEL_SPEC,
    };
  }

  /** Station at `t`, linearly between the samples around it (as the future path is). */
  private positionAt(t: number): [number, number] {
    const n = this.samples.length, j = this.indexAt(t);
    const a = this.samples[j]!, b = this.samples[Math.min(j + 1, n - 1)]!;
    const f = b.t > a.t ? Math.min(1, (t - a.t) / (b.t - a.t)) : 0;
    return [a.x + f * (b.x - a.x), a.y + f * (b.y - a.y)];
  }

  private indexAt(t: number): number {
    let lo = 0, hi = this.samples.length - 1;
    while (lo < hi) {
      const mid = (lo + hi + 1) >> 1;
      if (this.samples[mid]!.t <= t) lo = mid;
      else hi = mid - 1;
    }
    return lo;
  }
}

/** Keep the end force, peak and integral together, all from the same physical tick. */
export function worldContactSample(b: BumperTick) {
  return { contact_n: b.lastN, contact_peak_n: b.forceN, contact_with: b.with,
    contact_link: b.link, contact_impulse_ns: b.impulseNs, substep_s: b.substepS };
}

/** The people, and every other robot in the world as a disc of `radius(theirId)` moving as its reading says. */
export function peerDiscs(id: string, readings: ReadonlyMap<string, WorldRobotReading>, radius: (id: string) => number,
  people: readonly FloorDisc[]): FloorDisc[] {
  const discs = [...people];
  for (const [other, q] of readings) {
    if (other === id) continue;
    const c = Math.cos(q.yaw), s = Math.sin(q.yaw);
    discs.push({ id: other, x: q.station[0], y: q.station[1], r: radius(other),
      vx: c * q.vxBody - s * q.vyBody, vy: s * q.vxBody + c * q.vyBody });
  }
  return discs;
}

/**
 * A sample of robot `id` from FrankenSim's world readings: its station, heading and own-frame velocity, its contacts,
 * and its clearance and time to contact among `boxes` (the fixtures), the other robots (discs of `radius(theirId)` at
 * their stations, moving as their readings say) and `people`.
 */
export function sampleFromWorld(t: number, id: string, readings: ReadonlyMap<string, WorldRobotReading>,
  radius: (id: string) => number, boxes: readonly FloorBox[], people: readonly FloorDisc[] = []): SafetySample {
  const r = readings.get(id);
  if (!r) throw new Error(`no world reading for ${id}`);
  const world = (q: WorldRobotReading): [number, number] => {
    const c = Math.cos(q.yaw), s = Math.sin(q.yaw);
    return [c * q.vxBody - s * q.vyBody, s * q.vxBody + c * q.vyBody];
  };
  const [vx, vy] = world(r);
  const discs = peerDiscs(id, readings, radius, people);
  const near = clearanceAndTtc(r.station[0], r.station[1], radius(id), vx, vy, boxes, discs);
  return {
    t, x: r.station[0], y: r.station[1], yaw: r.yaw, vx: r.vxBody, vy: r.vyBody, wz: r.yawRate,
    ...near, ...worldContactSample(r.bumper),
  };
}
