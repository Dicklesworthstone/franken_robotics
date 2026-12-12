/**
 * Robot clearance and time to contact from its posed link solids, against the same floor geometry as the safety
 * labels' disc model (`safety_labels.ts`): fixtures as their floor boxes, other robots and people as their floor discs.
 * Each obstacle is extruded into a tall vertical prism, so the 3D gap from a link solid to it is the gap between their
 * floor projections; an arm reaching over a counter is as close to it as its projection is
 * (frob-kitchen-safety-capsule-clearance-gate-7n1w2). Time to contact holds the robot's floor velocity, as the disc
 * model does, and advances conservatively on the projected gap.
 */
import {solidGap, type RigidPose, type SolidShape, type Vec3} from './spatial_contacts';
import {BADAS_STEP_S, BADAS_STEPS, clearanceAndTtc, type FloorBox, type FloorDisc} from './safety_labels';
import {ARCHETYPE_CATALOG} from './frankensim_physics';
import {physicalFixtures} from './moving_fixtures';
import type {KitchenAabb, RobotPacket} from './lie_fleet';

/** Half the height of the vertical prism a floor footprint becomes [m]: far beyond anything in the kitchen. */
const PRISM_HALF_M = 50;
/** Conservative advancement stops within this gap [m] of touching. */
const TOUCH_M = 1e-4;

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

function shifted(pose: RigidPose | null, dx: number, dy: number): RigidPose {
  const p = pose ?? {p: [0, 0, 0] as Vec3, q: [0, 0, 0, 1] as [number, number, number, number]};
  return {p: [p.p[0] + dx, p.p[1] + dy, p.p[2]], q: p.q};
}

/** The least floor-projected gap from the body, shifted by (dx, dy), to one prism [m], and the link that has it. */
export function bodyGap(body: readonly PosedSolid[], prism: SolidShape, dx = 0, dy = 0) {
  let gap = Infinity, link: string | null = null;
  for (const part of body) {
    const g = solidGap(part.solid, dx || dy ? shifted(part.pose, dx, dy) : part.pose, prism, null).gap;
    if (g < gap) {
      gap = g;
      link = part.link;
    }
  }
  return {gap, link};
}

/** When the body moving at (wx, wy) relative to a prism first touches it [s]: 0 if it touches now, null if not within
 * `horizonS`. The projected gap shrinks no faster than the relative speed, so each step of gap/speed stays short of
 * contact. */
export function bodyTimeTo(body: readonly PosedSolid[], prism: SolidShape, wx: number, wy: number, horizonS: number) {
  const speed = Math.hypot(wx, wy);
  let t = 0, {gap} = bodyGap(body, prism);
  if (gap <= TOUCH_M) return 0;
  if (speed < 1e-9) return null;
  for (let i = 0; i < 400; i++) {
    t += gap / speed;
    if (t > horizonS) return null;
    gap = bodyGap(body, prism, wx * t, wy * t).gap;
    if (gap <= TOUCH_M) return t;
  }
  return t <= horizonS ? t : null;
}

/** The same record as the disc model's `clearanceAndTtc`, for a posed body moving at (vx, vy) [m/s], plus the link
 * nearest to anything. */
export function posedClearanceAndTtc(body: readonly PosedSolid[], vx: number, vy: number, boxes: readonly FloorBox[],
  discs: readonly FloorDisc[], horizonS = BADAS_STEP_S * BADAS_STEPS) {
  const out = {clearance_m: Infinity, nearest: null as string | null, link: null as string | null,
    ttc_s: null as number | null, ttc_with: null as string | null, ttc_speed_mps: null as number | null};
  const consider = (id: string, prism: SolidShape, wx: number, wy: number) => {
    const near = bodyGap(body, prism);
    if (near.gap < out.clearance_m) {
      out.clearance_m = near.gap;
      out.nearest = id;
      out.link = near.link;
    }
    // Out of reach within the horizon at this closing speed: no contact time to find.
    if (near.gap > Math.hypot(wx, wy) * horizonS) return;
    const t = bodyTimeTo(body, prism, wx, wy, horizonS);
    if (t !== null && (out.ttc_s === null || t < out.ttc_s)) {
      out.ttc_s = t;
      out.ttc_with = id;
      out.ttc_speed_mps = Math.hypot(wx, wy);
    }
  };
  for (const b of boxes) consider(b.id, boxPrism(b), vx, vy);
  for (const d of discs) consider(d.id, discPrism(d), vx - d.vx, vy - d.vy);
  return out;
}

/** A robot's posed contact solids as the scene last committed them, and those of anything it carries. */
export function committedBody(world: {agentSolids(id: string): Array<{link: string; solid: SolidShape}>;
  committedPose(id: string): {links: Record<string, RigidPose>} | null}, id: string, carried: readonly string[] = []) {
  const out: PosedSolid[] = [];
  for (const agent of [id, ...carried]) {
    const pose = world.committedPose(agent);
    if (!pose) continue;
    for (const {link, solid} of world.agentSolids(agent)) {
      const at = pose.links[link];
      if (at) out.push({link: agent === id ? link : 'load:' + agent, solid, pose: at});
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
  people: readonly FloorDisc[], solids: readonly PosedSolid[]) {
  const [vx, vy] = floorVelocity(robot), {x, y} = robot.pose_blender_m;
  const discs: FloorDisc[] = [...people];
  for (const other of robots) {
    if (other.id === robot.id) continue;
    const [ovx, ovy] = floorVelocity(other);
    discs.push({id: other.id, x: other.pose_blender_m.x, y: other.pose_blender_m.y,
      r: ARCHETYPE_CATALOG[other.archetype_id]!.collision_radius_m, vx: ovx, vy: ovy});
  }
  const disc = clearanceAndTtc(x, y, ARCHETYPE_CATALOG[robot.archetype_id]!.collision_radius_m, vx, vy, boxes, discs);
  const posed = solids.length ? posedClearanceAndTtc(solids, vx, vy, boxes, discs) : null;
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
