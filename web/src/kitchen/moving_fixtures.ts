import type { RigidPose } from "./spatial_contacts";
import { floorRectGap, type FloorRect } from "./patrol_footprint";
import { BADAS_STEPS, BADAS_STEP_S, gapToBox, timeToBox, type FloorBox, type SafetySample } from "./safety_labels";

/** This order is the native moving-box group number. The planner still owns the full swept envelopes. */
const ids = ["hazard-speedrack-aisle", "hazard-walkin-door", "hazard-combi-door"] as const;
type Pivot = [number, number, number, number]; // x, y, z, yaw about kitchen z

export interface FixtureMotion {
  id: typeof ids[number];
  from: Pivot;
  to: Pivot;
  /** At the accepted velocity, how many more steps to the mechanical travel limit. */
  remaining: number;
  /** Local centre and half extents for each connected piece of steel, in metres. */
  parts: readonly (readonly [number, number, number, number, number, number])[];
}

export function fixtureMotion(id: FixtureMotion["id"], parts: FixtureMotion["parts"], a: RigidPose, b: RigidPose,
  previous: number, current: number, goal: number): FixtureMotion {
  const yaw = 2 * Math.atan2(a.q[2], a.q[3]);
  const turn = 2 * Math.atan2(b.q[2], b.q[3]) - yaw;
  // A quaternion sign change at +/- pi is not an extra revolution.
  const remaining = current === previous ? 0 : Math.max(0, (goal - current) / (current - previous));
  return { id, parts, remaining, from: [...a.p, yaw], to: [...b.p, yaw + Math.atan2(Math.sin(turn), Math.cos(turn))] };
}

/** Only the patrol CAD resolver supplies this layer. Box-only callers have no separate moving geometry. */
export function physicalFixtures<T extends { id: string }>(boxes: T[], sceneSweepsFixtures: boolean) {
  return sceneSweepsFixtures ? boxes.filter(b => !ids.some(id => id === b.id)) : boxes;
}

/** Packed for KitchenWorld.set_moving_boxes. All pieces on a hinge share one pivot and angular velocity. */
export function movingBoxRows(moving: readonly FixtureMotion[]): Float64Array {
  const rows = new Float64Array(15 * moving.reduce((n, m) => n + m.parts.length, 0));
  let i = 0;
  for (const m of moving) for (const [x, y, z, hx, hy, hz] of m.parts) {
    rows[i] = ids.indexOf(m.id);
    rows[i+1] = hx; rows[i+2] = hy; rows[i+3] = hz;
    rows[i+4] = x; rows[i+5] = y; rows[i+6] = z;
    rows.set(m.from, i+7);
    rows.set(m.to, i+11);
    i += 15;
  }
  return rows;
}

// The CAD resolver shares one immutable set of local boxes across poses. Even during a
// full turn every corner stays within this distance of the pivot.
const radii = new WeakMap<FixtureMotion["parts"], number>();
function pivotRadius(parts: FixtureMotion["parts"]) {
  const cached = radii.get(parts);
  if (cached !== undefined) return cached;
  let r = 0;
  for (const [x, y, , hx, hy] of parts) r = Math.max(r, Math.hypot(Math.abs(x) + hx, Math.abs(y) + hy));
  radii.set(parts, r);
  return r;
}

/** Instantaneous image label. World stations use discs and planar drives use oriented chassis.
 * Transform the probe once per assembly so a swinging panel never becomes its swept box. */
export function movingClearance(probe: FloorRect | {x: number; y: number; r: number}, height: number,
  moving: readonly FixtureMotion[] | undefined, nearest: number): number {
  if (!moving?.length) return nearest;
  const reach = "r" in probe ? probe.r : Math.hypot(probe.length, probe.width);
  for (const m of moving) {
    const [x, y, z, yaw] = m.to;
    const dx = probe.x - x, dy = probe.y - y;
    if (Math.hypot(dx, dy) > pivotRadius(m.parts) + reach + Math.max(0, nearest)) continue;
    const c = Math.cos(yaw), s = Math.sin(yaw);
    const px = c * dx + s * dy, py = c * dy - s * dx;
    const rect = "r" in probe ? null : {...probe, x: px, y: py,
      c: c * probe.c + s * probe.s, s: c * probe.s - s * probe.c};
    for (const [bx, by, bz, hx, hy, hz] of m.parts) {
      if (z + bz - hz >= height || z + bz + hz <= .002) continue;
      const limit = reach + Math.max(0, nearest);
      if (Math.abs(px - bx) > limit + hx || Math.abs(py - by) > limit + hy) continue;
      const gap = rect ? floorRectGap(rect, {x: bx, y: by, c: 1, s: 0, length: hx, width: hy}).gap
        : gapToBox(px, py, reach, {id: m.id, min: [bx - hx, by - hy], max: [bx + hx, by + hy]});
      nearest = Math.min(nearest, gap);
    }
  }
  return nearest;
}

function closestApproach(x: number, y: number, vx: number, vy: number, duration: number) {
  const vv = vx*vx + vy*vy;
  const t = vv > 0 ? Math.min(duration, Math.max(0, -(x*vx + y*vy) / vv)) : 0;
  return Math.hypot(x + vx*t, y + vy*t);
}

/** Add the accepted moving surfaces to a sample with the static room and peer clearances already measured.
 * Extrapolate measured velocity only as far as the physical travel limit, then hold the fixture there. */
export function includeMovingFixtures<T extends SafetySample>(sample: T, radius: number, height: number,
  moving: readonly FixtureMotion[] | undefined, dt: number): T {
  if (!moving?.length || !(dt > 0)) return sample;
  const out = { ...sample };
  const c = Math.cos(sample.yaw), s = Math.sin(sample.yaw);
  const vx = c * sample.vx - s * sample.vy, vy = s * sample.vx + c * sample.vy;
  const robotSpeed = Math.hypot(vx, vy);
  for (const m of moving) {
    const [x, y, z, yaw] = m.to;
    const ux = (x - m.from[0]) / dt, uy = (y - m.from[1]) / dt, omega = (yaw - m.from[3]) / dt;
    const dx = sample.x - x, dy = sample.y - y;
    const speed = Math.hypot(vx - ux, vy - uy), distance = Math.hypot(dx, dy);
    // Avoid thousands of part tests only when neither the current nearest surface
    // nor the earliest impact can change. After the stop only the robot travels.
    const reach = pivotRadius(m.parts) + radius + 1e-6;
    if (distance > reach + Math.max(0, out.clearance_m)) {
      const until = out.ttc_s ?? BADAS_STEP_S * BADAS_STEPS;
      const travel = Math.min(until, m.remaining * dt);
      if (closestApproach(dx, dy, vx - ux, vy - uy, travel) > reach &&
          (travel === until || closestApproach(dx + (vx - ux)*travel, dy + (vy - uy)*travel,
            vx, vy, until - travel) > reach)) continue;
    }
    const local = (t: number) => {
      const a = yaw + omega * t, ca = Math.cos(a), sa = Math.sin(a);
      const px = dx + (vx - ux) * t, py = dy + (vy - uy) * t;
      return { x: ca * px + sa * py, y: -sa * px + ca * py, ca, sa };
    };
    const p = local(0);
    for (const [bx, by, bz, hx, hy, hz] of m.parts) {
      if (z + bz - hz >= height || z + bz + hz <= .002) continue;
      const box: FloorBox = { id: m.id, min: [bx - hx, by - hy], max: [bx + hx, by + hy] };
      const horizon = out.ttc_s ?? BADAS_STEP_S * BADAS_STEPS;
      const stop = Math.min(horizon, m.remaining * dt);
      const gap = gapToBox(p.x, p.y, radius, box);
      if (gap < out.clearance_m) { out.clearance_m = gap; out.nearest = m.id; }
      if (!horizon) continue;
      // In the rotating frame the probe sweeps its own radius about the hinge. Both bounds
      // hold, so near the pivot a distant tip cannot force arbitrarily small steps.
      const boxOuterR = Math.hypot(Math.abs(bx) + hx, Math.abs(by) + hy);
      const arm = omega === 0 ? 0 : Math.min(boxOuterR, distance + speed * stop);
      const bound = speed + Math.abs(omega) * arm;
      if (gap > bound * stop + robotSpeed * (horizon - stop)) continue;
      let hit: number | null = gap <= 0 ? 0 : null;
      let relative = stop > 0 ? speed : robotSpeed;
      if (stop > 0 && (hit === null || omega !== 0)) {
        if (omega === 0) {
          hit = timeToBox(p.x, p.y, radius, p.ca * (vx - ux) + p.sa * (vy - uy),
            -p.sa * (vx - ux) + p.ca * (vy - uy), box, stop);
        } else if (closestApproach(dx, dy, vx - ux, vy - uy, stop) <= boxOuterR + radius) {
          // No surface point can close the current gap in less than gap / bound seconds.
          for (let t = 0, steps = 0; t <= stop && steps < 20_000; steps++) {
            const q = local(t);
            const g = gapToBox(q.x, q.y, radius, box);
            if (g <= 1e-7) {
              hit = t;
              const sx = Math.max(bx - hx, Math.min(bx + hx, q.x));
              const sy = Math.max(by - hy, Math.min(by + hy, q.y));
              relative = Math.hypot(vx - ux + omega * (q.sa * sx + q.ca * sy),
                vy - uy - omega * (q.ca * sx - q.sa * sy));
              break;
            }
            if (!bound) break;
            const next = t + g / bound;
            if (!(next > t)) break;
            t = next;
          }
        }
      }
      if (hit === null && stop < horizon) {
        const q = local(stop);
        const rest = timeToBox(q.x, q.y, radius, q.ca * vx + q.sa * vy, -q.sa * vx + q.ca * vy, box, horizon - stop);
        if (rest !== null) { hit = stop + rest; relative = robotSpeed; }
      }
      if (hit !== null && (out.ttc_s === null || hit < out.ttc_s)) {
        out.ttc_s = hit;
        out.ttc_with = m.id;
        out.ttc_speed_mps = relative;
      }
    }
  }
  return out;
}
