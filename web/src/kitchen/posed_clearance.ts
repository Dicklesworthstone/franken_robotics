/**
 * Robot clearance and time to contact from its posed link solids, against the same floor geometry as the safety
 * labels' disc model (`safety_labels.ts`): fixtures as their floor boxes, other robots and people as their floor discs.
 * Each obstacle is extruded into a tall vertical prism, so the 3D gap from a link solid to it is the gap between their
 * floor projections; an arm reaching over a counter is as close to it as its projection is
 * (frob-kitchen-safety-capsule-clearance-gate-7n1w2). Time to contact holds the robot's floor velocity, as the disc
 * model does, and advances conservatively on the projected gap. Moving fixtures keep their measured motion up to their
 * travel limit, as in `moving_fixtures.ts`.
 */
import {composePose, quatFromYaw, solidGap, transformPoint,
  type GapResult, type RigidPose, type SolidShape, type Vec3} from './spatial_contacts';
import {BADAS_STEP_S, BADAS_STEPS, clearanceAndTtc, type FloorBox, type FloorDisc} from './safety_labels';
import {ARCHETYPE_CATALOG} from './frankensim_physics';
import {includeMovingFixtures, physicalFixtures, type FixtureMotion} from './moving_fixtures';
import type {KitchenAabb, RobotPacket} from './lie_fleet';

/** Half the height of the vertical prism a floor footprint becomes [m]: far beyond anything in the kitchen. */
const PRISM_HALF_M = 50;
/** Conservative advancement stops within this gap [m] of touching. */
const TOUCH_M = 1e-4;
/** The circles around the solids stand in for them until they come this close [m]. */
const COARSE_M = 0.01;

export interface PosedSolid {
  /** The link (or carried load) the solid belongs to. */
  link: string;
  solid: SolidShape;
  pose: RigidPose | null;
}

export function boxPrism(b: FloorBox): SolidShape {
  return {kind: 'box', c: [(b.min[0] + b.max[0]) / 2, (b.min[1] + b.max[1]) / 2, 0],
    half: [(b.max[0] - b.min[0]) / 2, (b.max[1] - b.min[1]) / 2, PRISM_HALF_M]};
}

export function discPrism(d: Pick<FloorDisc, 'x' | 'y' | 'r'>): SolidShape {
  return {kind: 'capsule', a: [d.x, d.y, -PRISM_HALF_M], b: [d.x, d.y, PRISM_HALF_M], r: d.r};
}

/** A floor circle around one posed solid: [x, y, r] in metres. No part of the solid is nearer to anything than it is. */
function solidCircle({solid, pose}: PosedSolid): [number, number, number] {
  const [points, round]: [readonly Vec3[], number] = solid.kind === 'capsule' ? [[solid.a, solid.b], solid.r]
    : solid.kind === 'hull' ? [solid.points, solid.r ?? 0]
    : solid.kind === 'sphere' ? [[solid.c], solid.r]
    : solid.kind === 'box' ? [[solid.c], Math.hypot(...solid.half) + (solid.r ?? 0)]
    : solid.kind === 'cylinder' ? [[solid.c], Math.hypot(solid.halfHeight, Math.max(solid.rTop, solid.rBottom))]
    : [[solid.c], Math.max(...solid.half)];
  const at = points.map(p => pose ? transformPoint(pose, p) : p);
  let x0 = Infinity, x1 = -Infinity, y0 = Infinity, y1 = -Infinity;
  for (const [x, y] of at) { x0 = Math.min(x0, x); x1 = Math.max(x1, x); y0 = Math.min(y0, y); y1 = Math.max(y1, y); }
  const x = (x0 + x1) / 2, y = (y0 + y1) / 2;
  return [x, y, at.reduce((r, p) => Math.max(r, Math.hypot(p[0] - x, p[1] - y)), 0) + round];
}

/** One thing the body could touch: its prism, its floor footprint (a rectangle with rounded corners of radius `r`) in
 * the same frame, and the motion between them. Up to `stop` [s] the gap closes no faster than `closing` [m/s]; then
 * the obstacle stands and it closes no faster than `after`. */
interface Obstacle {
  id: string;
  prism: SolidShape;
  cx: number; cy: number; hx: number; hy: number; r: number;
  /** The body's velocity in the obstacle's reference [m/s]. */
  wx: number; wy: number;
  closing: number; after: number; stop: number;
  /** A moving fixture's pivot, heading and rates; absent for one that stands (or a disc, whose motion is in w). */
  pivot?: {x: number; y: number; yaw: number; ux: number; uy: number; omega: number};
}

const standing = (id: string, prism: SolidShape, at: Pick<Obstacle, 'cx' | 'cy' | 'hx' | 'hy' | 'r'>, wx: number, wy: number): Obstacle =>
  ({id, prism, ...at, wx, wy, closing: 0, after: Math.hypot(wx, wy), stop: 0});

/** How a fixture stands `t` seconds on: where it pivots, and its heading. */
function pivotAt(o: Obstacle, t: number) {
  const p = o.pivot!, moved = Math.min(t, o.stop);
  return {x: p.x + p.ux * moved, y: p.y + p.uy * moved, yaw: p.yaw + p.omega * moved};
}

/** The least gap `t` seconds on from any solid's circle to the footprint [m], never more than the body's own gap, and
 * each solid's in `each`. */
function circleGap(circles: readonly (readonly [number, number, number])[], o: Obstacle, t: number, each?: number[]): number {
  let c = 1, s = 0, ox = 0, oy = 0, least = Infinity;
  if (o.pivot) {
    const p = pivotAt(o, t);
    c = Math.cos(p.yaw); s = Math.sin(p.yaw); ox = p.x; oy = p.y;
  }
  for (let i = 0; i < circles.length; i++) {
    const [x, y, r] = circles[i]!, dx = x + o.wx * t - ox, dy = y + o.wy * t - oy;
    const px = Math.abs(c * dx + s * dy - o.cx) - o.hx, py = Math.abs(c * dy - s * dx - o.cy) - o.hy;
    const gap = (px > 0 || py > 0 ? Math.hypot(Math.max(px, 0), Math.max(py, 0)) : Math.max(px, py)) - o.r - r;
    if (each) each[i] = gap;
    if (gap < least) least = gap;
  }
  return least;
}

/** The body's own gap `t` seconds on [m], the link that has it and its witness points, from the solids' exact shapes.
 * A solid whose circle is no nearer than the gap already found cannot change it. */
function bodyGap(body: readonly PosedSolid[], circles: readonly (readonly [number, number, number])[], o: Obstacle, t: number) {
  const lows: number[] = [], least = circleGap(circles, o, t, lows), p = o.pivot && pivotAt(o, t);
  const pose: RigidPose | null = p ? {p: [p.x, p.y, 0], q: quatFromYaw(p.yaw)} : null;
  const dx = o.wx * t, dy = o.wy * t;
  let gap = Infinity, link: string | null = null, at: GapResult | null = null;
  const measure = (i: number) => {
    const {solid, pose: own, link: name} = body[i]!;
    const shifted: RigidPose | null = dx || dy
      ? {p: [(own?.p[0] ?? 0) + dx, (own?.p[1] ?? 0) + dy, own?.p[2] ?? 0], q: own?.q ?? [0, 0, 0, 1]} : own;
    const g = solidGap(solid, shifted, o.prism, pose);
    if (g.gap < gap) { gap = g.gap; link = name; at = g; }
  };
  const first = lows.indexOf(least);
  measure(first);
  for (let i = 0; i < body.length; i++) if (i !== first && lows[i]! < gap) measure(i);
  return {gap, link, at: at as GapResult | null, pose};
}

/** The latest time at which a gap of `gap` metres at `t` cannot yet have closed [s]. */
function advance(o: Obstacle, t: number, gap: number): number {
  const speed = t < o.stop ? o.closing : o.after, next = speed > 1e-9 ? t + gap / speed : Infinity;
  return t < o.stop ? Math.min(next, o.stop) : next;
}

export interface PosedNear {
  clearance_m: number;
  nearest: string | null;
  link: string | null;
  ttc_s: number | null;
  ttc_with: string | null;
  ttc_speed_mps: number | null;
}

/** The fitted moving fixtures (the rack being pushed in, a swinging door) at their accepted poses, for a robot of this
 * height, over the step `dt` that took them there. */
export interface MovingSteel {
  fixtures: readonly FixtureMotion[] | undefined;
  heightM: number;
  dt: number;
}

/** The same record as the disc model's `clearanceAndTtc`, for a posed body moving at (vx, vy) [m/s], plus the link
 * nearest to anything. A rack is over a thousand pieces of steel and a robot some twenty solids: obstacles are taken
 * nearest first by the circles around the solids, and the solids' exact shapes are measured only where a circle could
 * change the answer. */
export function posedClearanceAndTtc(body: readonly PosedSolid[], vx: number, vy: number, boxes: readonly FloorBox[],
  discs: readonly FloorDisc[], horizonS = BADAS_STEP_S * BADAS_STEPS, moving?: MovingSteel): PosedNear {
  const out: PosedNear = {clearance_m: Infinity, nearest: null, link: null, ttc_s: null, ttc_with: null, ttc_speed_mps: null};
  if (!body.length) return out;
  const circles = body.map(solidCircle), obstacles: Obstacle[] = [];
  for (const b of boxes) {
    obstacles.push(standing(b.id, boxPrism(b), {cx: (b.min[0] + b.max[0]) / 2, cy: (b.min[1] + b.max[1]) / 2,
      hx: (b.max[0] - b.min[0]) / 2, hy: (b.max[1] - b.min[1]) / 2, r: 0}, vx, vy));
  }
  for (const d of discs) obstacles.push(standing(d.id, discPrism(d), {cx: d.x, cy: d.y, hx: 0, hy: 0, r: d.r}, vx - d.vx, vy - d.vy));
  if (moving?.fixtures && moving.dt > 0) for (const m of moving.fixtures) {
    const [x, y, z, yaw] = m.to, dt = moving.dt;
    const pivot = {x, y, yaw, ux: (x - m.from[0]) / dt, uy: (y - m.from[1]) / dt, omega: (yaw - m.from[3]) / dt};
    const relative = Math.hypot(vx - pivot.ux, vy - pivot.uy), robot = Math.hypot(vx, vy);
    for (const [cx, cy, bz, hx, hy, hz] of m.parts) {
      if (z + bz - hz >= moving.heightM || z + bz + hz <= .002) continue;
      // Its farthest corner sweeps at most this fast about the pivot.
      const sweep = Math.abs(pivot.omega) * Math.hypot(Math.abs(cx) + hx, Math.abs(cy) + hy);
      obstacles.push({id: m.id, prism: {kind: 'box', c: [cx, cy, 0], half: [hx, hy, PRISM_HALF_M]}, cx, cy, hx, hy, r: 0,
        wx: vx, wy: vy, closing: relative + sweep, after: robot, stop: m.remaining * dt, pivot});
    }
  }
  const ranked = obstacles.map(o => ({o, low: circleGap(circles, o, 0)})).sort((a, b) => a.low - b.low);
  for (const {o, low} of ranked) {
    let hit = null as ReturnType<typeof bodyGap> | null;
    if (low < out.clearance_m) {
      hit = bodyGap(body, circles, o, 0);
      if (hit.gap < out.clearance_m) { out.clearance_m = hit.gap; out.nearest = o.id; out.link = hit.link; }
    }
    // Nothing touches before the circles do: march on them first, then on the solids from there.
    const until = out.ttc_s ?? horizonS;
    let t = 0;
    for (let i = 0, gap = low; i < 100 && gap > COARSE_M; i++) {
      t = advance(o, t, gap);
      if (t > until) break;
      gap = circleGap(circles, o, t);
    }
    if (t > until) continue;
    if (t > 0 || !hit) hit = bodyGap(body, circles, o, t);
    // A glancing pass that has not settled after this many steps is within a hair of touching.
    for (let i = 0; i < 400 && hit.gap > TOUCH_M; i++) {
      t = advance(o, t, hit.gap);
      if (t > until) break;
      hit = bodyGap(body, circles, o, t);
    }
    if (t > until || hit.gap > TOUCH_M || (out.ttc_s !== null && t >= out.ttc_s)) continue;
    out.ttc_s = t;
    out.ttc_with = o.id;
    out.ttc_speed_mps = o.after;
    if (o.pivot && t < o.stop) {
      // The surface the body meets moves with the fixture until the fixture stops.
      const {x, y} = pivotAt(o, t), [px, py] = hit.at!.pb;
      out.ttc_speed_mps = Math.hypot(vx - o.pivot.ux + o.pivot.omega * (py - y), vy - o.pivot.uy - o.pivot.omega * (px - x));
    }
  }
  return out;
}

/** A robot's posed contact solids as the scene last committed them, and those of anything it carries. The scene
 * commits the pose it accepted for a tick; a world robot's reading is where its feet then took it, so `at` (its station
 * and heading in the sample) carries the committed body there. */
export function committedBody(world: {agentSolids(id: string): Array<{link: string; solid: SolidShape}>;
  committedPose(id: string): {root: RigidPose; links: Record<string, RigidPose>} | null}, id: string,
carried: readonly string[] = [], at?: {x: number; y: number; yaw: number}) {
  const out: PosedSolid[] = [], root = at && world.committedPose(id)?.root;
  let place = (pose: RigidPose) => pose;
  if (at && root) {
    const turn = quatFromYaw(at.yaw - 2 * Math.atan2(root.q[2], root.q[3]));
    const move = composePose({p: [at.x, at.y, 0], q: turn}, {p: [-root.p[0], -root.p[1], 0], q: [0, 0, 0, 1]});
    place = pose => composePose(move, pose);
  }
  for (const agent of [id, ...carried]) {
    const pose = world.committedPose(agent);
    if (!pose) continue;
    for (const {link, solid} of world.agentSolids(agent)) {
      const posed = pose.links[link];
      if (posed) out.push({link: agent === id ? link : 'load:' + agent, solid, pose: place(posed)});
    }
  }
  return out;
}

type Room = {room_width_m: number; room_depth_m: number};
type PacketBody = Pick<RobotPacket, 'id' | 'archetype_id' | 'pose_blender_m' | 'velocity'>;

/** The disc model's floor geometry: stationary physical fixtures below the robot's height, and the room's walls. */
export function floorBoxes(obstacles: readonly KitchenAabb[], room: Room, heightM: number, movingSwept: boolean): FloorBox[] {
  const w = room.room_width_m, d = room.room_depth_m;
  const boxes: FloorBox[] = physicalFixtures([...obstacles], movingSwept).filter(b => b.max_m[2] > .002 && b.min_m[2] < heightM)
    .map(b => ({id: b.id, min: [b.min_m[0], b.min_m[1]], max: [b.max_m[0], b.max_m[1]]}));
  boxes.push({id: 'wall-south', min: [0, 0], max: [w, 0]}, {id: 'wall-north', min: [0, d], max: [w, d]},
    {id: 'wall-west', min: [0, 0], max: [0, d]}, {id: 'wall-east', min: [w, 0], max: [w, d]});
  return boxes;
}

function floorVelocity(r: PacketBody): [number, number] {
  const c = Math.cos(r.pose_blender_m.yaw), s = Math.sin(r.pose_blender_m.yaw);
  const [vx = 0, vy = 0] = r.velocity.linear_mps;
  return [c * vx - s * vy, s * vx + c * vy];
}

/** Both body models of one robot against the same floor geometry: its catalog disc and its posed solids. People are
 * discs in both (they already enclose their limbs); other robots are their discs. */
export function bodyModels(robot: PacketBody, robots: readonly PacketBody[], boxes: readonly FloorBox[],
  people: readonly FloorDisc[], solids: readonly PosedSolid[], moving?: MovingSteel) {
  const [vx, vy] = floorVelocity(robot), {x, y, yaw} = robot.pose_blender_m;
  const radius = ARCHETYPE_CATALOG[robot.archetype_id]!.collision_radius_m;
  const discs: FloorDisc[] = [...people];
  for (const other of robots) {
    if (other.id === robot.id) continue;
    const [ovx, ovy] = floorVelocity(other);
    discs.push({id: other.id, x: other.pose_blender_m.x, y: other.pose_blender_m.y,
      r: ARCHETYPE_CATALOG[other.archetype_id]!.collision_radius_m, vx: ovx, vy: ovy});
  }
  let disc = clearanceAndTtc(x, y, radius, vx, vy, boxes, discs);
  if (moving?.fixtures?.length && moving.dt > 0) {
    const [bvx = 0, bvy = 0] = robot.velocity.linear_mps;
    const sample = {
      t: 0, x, y, yaw, vx: bvx, vy: bvy, wz: 0,
      ...disc,
      contact_n: 0, contact_peak_n: 0, contact_with: null, contact_link: null, contact_impulse_ns: 0, substep_s: moving.dt,
    };
    disc = includeMovingFixtures(sample, radius, moving.heightM, moving.fixtures, moving.dt);
  }
  const posed = solids.length ? posedClearanceAndTtc(solids, vx, vy, boxes, discs, undefined, moving) : null;
  return {speed_mps: Math.hypot(vx, vy), solids: solids.length,
    disc: {clearance_m: disc.clearance_m, nearest: disc.nearest, ttc_s: disc.ttc_s, ttc_with: disc.ttc_with,
      ttc_speed_mps: disc.ttc_speed_mps},
    posed: posed && {clearance_m: posed.clearance_m, nearest: posed.nearest, link: posed.link, ttc_s: posed.ttc_s,
      ttc_with: posed.ttc_with, ttc_speed_mps: posed.ttc_speed_mps}};
}

/** A cook's floor footprint for the robots' clearance and time to contact [m] (as the headless shift's labels). */
export const STAFF_DISC_M = 0.25;

/** The label spec's clearance bins [m]: below 0.15, 0.15-0.30, 0.30-0.60, above 0.60. */
export const CLEARANCE_BINS_M = [0.15, 0.30, 0.60] as const;
export function clearanceBin(clearanceM: number): 0 | 1 | 2 | 3 {
  return clearanceM < CLEARANCE_BINS_M[0] ? 0 : clearanceM < CLEARANCE_BINS_M[1] ? 1 : clearanceM < CLEARANCE_BINS_M[2] ? 2 : 3;
}
