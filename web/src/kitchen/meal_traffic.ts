import {HEAVY_DUAL_HAND_THRESHOLD_KG, STAFF_FACING_WALK_MAX_M, type StaffFrame} from "./kitchen_staff";
import type {KitchenWalkMap} from "./meal_navigation";
import type {FloorPoint} from "./meal_service";
import {transformPoint, type FrameResolution, type RigidPose, type SolidShape, type Vec3} from "./spatial_contacts";

/**
 * Reactive service traffic for people and robots on the kitchen floor.
 *
 * Each frame the workcell reports everyone's measured floor footprint (the convex hull of their posed solids and any
 * carried load), what they are doing, and the contacts layer's blockers. Routes come from the same `KitchenWalkMap`
 * the workcell already uses, on a finer grid, with the other people and robots as obstacles:
 * - Working and withdrawing agents never move aside: their footprint, and the floor their hands, tool or load must
 *   sweep, are kept out of everyone else's routes.
 * - A goal where the footprint would not be clear of others (a busy station) is queued for at the nearest clear point
 *   off any single-file stretch.
 * - A moving agent sweeps its footprint along its route (through the whole of any single-file stretch ahead) and
 *   reacts to whoever is in it or is reported stopping it: it routes around someone standing still, or asks them to
 *   make way; against someone moving, the lower-ranked of the two (`outranks`: deterministic, and fair through a debt
 *   of times given way) detours off the other's corridor or steps off it and waits until the other has passed.
 * - An agent that makes no progress for `STALL_S` reacts to whoever stops it; if that is the one it gives way to (its
 *   way out is shut) the two swap roles.
 * Nothing here moves anyone or switches a collision off: plans are dispatched by the workcell (`trafficDispatch`) and
 * every motion still goes through the contacts layer.
 */

/** `down`: lying on the floor, a fallen robot or what it dropped. */
export type TrafficActivity = "idle" | "crossing" | "working" | "withdrawing" | "manual" | "down";
export type TrafficState = "go" | "detour" | "yield" | "make-way" | "queue" | "hold" | "blocked";

export interface TrafficAgent {
  /** Remaining waypoints the base controller is actually driving. */
  drivenRoute?: FloorPoint[];
  /** Nearest robot opposing this leg at the floor drive's current clearance. */
  shieldPeer?: string;
  id: string;
  kind: "person" | "robot";
  /** Measured root on the floor (kitchen frame) and facing [rad]. */
  position: FloorPoint;
  yaw: number;
  /** Floor footprint: the convex hull of the posed solids, carried load included (`staffFootprint`, `solidsFootprint`). */
  footprint: FloorPoint[];
  /** `working`/`withdrawing`: at a task, never asked to move. `idle`: parked, may be asked to make way. */
  activity: TrafficActivity;
  /** Mass carried [kg]; a two-handed load has the right of way over lighter traffic. */
  carrying_kg?: number;
  /** Outer radius of the held vessel about the chassis, measured at lift. */
  loadedTurnM?: number;
  /** How near the end of a route it counts as arrived [m] (default 0.12 for people, 0.25 for robots: the fleet's task tolerance). */
  stop_m?: number;
  /** Floor points the hands, tool or load of a working or withdrawing agent must sweep (kept clear). */
  reach?: FloorPoint[];
}

export interface TrafficBlocker {
  /** Share of the proposed motion the contacts layer accepted. */
  fraction: number;
  /** Other agents whose solids stopped it. */
  agents: string[];
  /** Per other agent, the floor direction away from its contacts (unit). */
  away?: Record<string, FloorPoint>;
  /** A fixed surface stopping the held vessel, and its outward floor normal. */
  cargoFixture?: {id: string; away: FloorPoint};
  /** A fixed equipment surface stopping an unladen body link, and its outward floor normal. */
  bodyFixture?: {id: string; away: FloorPoint; arm?: "L" | "R"; toe?: FloorPoint; toeOnSide?: boolean};
}

export interface TrafficPlan {
  id: string;
  state: TrafficState;
  /**
   * Floor waypoints from the agent's position, ending where it should stand: the goal for `go` and `detour`; a point
   * off another's corridor for `yield` and `make-way`; a clear point near the goal for `queue`; the current position
   * for `hold` and `blocked`.
   */
  route: FloorPoint[];
  /** The goal the agent was given. */
  goal: FloorPoint;
  /** Facing to take at the goal, when given. */
  goalYaw?: number;
  /** The agent it gives way to or waits on. */
  waitFor: string | null;
  /**
   * Walk the route holding this facing (kitchen yaw [rad]) instead of turning to it: a short backstep or sidestep out
   * of contact, at most `STAFF_FACING_WALK_MAX_M` long. A person walks it facing (`StaffDispatch.walk_facing_rad`); a
   * robot drives it holding this heading (its base strafes or reverses; turning would sweep whoever it touches).
   */
  facing?: number;
  /** Which unladen arm to hold steady against its shoulder while executing a facing-held step-off. */
  braceArm?: "L" | "R";
  reason: string;
  /** Increases whenever the plan changes: put it in the dispatch key. */
  revision: number;
}

export interface TrafficEvent {
  t: number;
  id: string;
  state: TrafficState;
  waitFor: string | null;
  reason: string;
  revision: number;
  at: FloorPoint;
}

export const TRAFFIC_CELL_M = 0.1;
/** Clearance kept between footprints [m]. */
export const TRAFFIC_MARGIN_M = 0.05;
/** Extra clearance around a working or withdrawing agent's reach [m]. */
export const TRAFFIC_REACH_MARGIN_M = 0.1;
/** Sweep ahead of a moving footprint [m]. */
const LOOKAHEAD_M = 1.0;
/** Single-file stretches starting this far ahead are swept to their end. */
const NARROW_SCAN_M = 4.0;
/** Centre-free width below which two people cannot pass [m]. */
const NARROW_WIDTH_M = 0.55;
export const TRAFFIC_STALL_S = 1.5;
const STALL_PROGRESS_M = 0.05;
/** A waiting agent replans regardless after this long [s]. */
const MAX_WAIT_S = 20;
const RECHECK_S = 0.25;
const ARRIVE_M = 0.12;
const ROBOT_ARRIVE_M = 0.25;
/** The workcell's native dock tolerance for a facing-held step out of measured contact. */
export const SEPARATION_DOCK_M = 0.045;
/** Arrival tolerance for a person's facing-held separation step, matching fittedStaffRetreatClear's verification. */
const STAFF_SEPARATION_ARRIVE_M = 0.06;
/** A route may end this far from a goal its own grid cell does not clear, on a straight line to it [m]. */
const GOAL_APRON_M = 0.3;
/** A standing agent that could not make way is not asked again (nor routed through) for this long [s]. */
const MAKE_WAY_RETRY_S = 5;
const stopRadius = (a: TrafficAgent) => a.stop_m ?? (a.kind === "robot" ? ROBOT_ARRIVE_M : ARRIVE_M);
const MIN_HALF_WIDTH_M = 0.2;
/** Route cost multiplier inside another's corridor. */
const CORRIDOR_COST = 20;
/** Route cost multiplier through someone standing who can make way. */
const MOVABLE_COST = 3;
/** A route around someone who can make way is taken when at most this much longer than through them [m]. */
const DETOUR_SLACK_M = 3;
/** A detour off another's corridor is at most DETOUR_FACTOR times the straight distance plus DETOUR_EXTRA_M. */
const DETOUR_FACTOR = 1.5;
const DETOUR_EXTRA_M = 6;
/** How far an escape or a queue point is searched for [m of walking]. */
const ESCAPE_SEARCH_M = 9;
/** Fallback escape radius when a fallen body closes the short exit around a prep table [m]. */
const ESCAPE_FALLBACK_SEARCH_M = 16;
/** A backstep out of contact walks at most this far [m]. */
const BACKSTEP_M = STAFF_FACING_WALK_MAX_M - 0.1;
/** A queue point is at most this far from the goal [m]. */
const QUEUE_RADIUS_M = 2.5;
const SQRT2 = Math.SQRT2;

/* ---------- Footprints ---------- */

const OCTAGON = Array.from({length: 8}, (_, i) => [Math.cos((i * Math.PI) / 4), Math.sin((i * Math.PI) / 4)] as const);
/** Circumscribes a circle of radius r with an octagon. */
const OCT_SCALE = 1 / Math.cos(Math.PI / 8);

function pushDisc(out: FloorPoint[], x: number, y: number, r: number) {
  if (r <= 0) {
    out.push([x, y]);
    return;
  }
  for (const [c, s] of OCTAGON) out.push([x + c * r * OCT_SCALE, y + s * r * OCT_SCALE]);
}

/** Convex hull, counter-clockwise (Andrew's monotone chain). */
export function convexHull(points: FloorPoint[]): FloorPoint[] {
  const pts = [...points].sort((a, b) => a[0] - b[0] || a[1] - b[1]);
  if (pts.length < 3) return pts;
  const cross = (o: FloorPoint, a: FloorPoint, b: FloorPoint) => (a[0] - o[0]) * (b[1] - o[1]) - (a[1] - o[1]) * (b[0] - o[0]);
  const lower: FloorPoint[] = [];
  for (const p of pts) {
    while (lower.length >= 2 && cross(lower[lower.length - 2]!, lower[lower.length - 1]!, p) <= 0) lower.pop();
    lower.push(p);
  }
  const upper: FloorPoint[] = [];
  for (let i = pts.length - 1; i >= 0; i--) {
    const p = pts[i]!;
    while (upper.length >= 2 && cross(upper[upper.length - 2]!, upper[upper.length - 1]!, p) <= 0) upper.pop();
    upper.push(p);
  }
  lower.pop();
  upper.pop();
  return lower.concat(upper);
}

/** Floor footprint of a posed person: the hull of the 15 capsules and the carried load. */
export function staffFootprint(frame: StaffFrame): FloorPoint[] {
  const pts: FloorPoint[] = [];
  for (const v of frame.volumes) {
    pushDisc(pts, v.p0[0], v.p0[1], v.radius_m);
    pushDisc(pts, v.p1[0], v.p1[1], v.radius_m);
  }
  const load = frame.carried;
  if (load) {
    for (const sx of [-1, 1]) for (const sy of [-1, 1]) for (const sz of [-1, 1]) {
      const p = [0, 1, 2].map(k => load.center[k]! + sx * load.half_m[0] * load.axes[0][k]! + sy * load.half_m[1] * load.axes[1][k]! + sz * load.half_m[2] * load.axes[2][k]!);
      pts.push([p[0]!, p[1]!]);
    }
  }
  return convexHull(pts);
}

/** Floor footprint of posed solids (a robot's CAD links, a cart), each in its link frame at `pose`. */
export function solidsFootprint(solids: Array<{shape: SolidShape; pose: RigidPose | null}>): FloorPoint[] {
  const pts: FloorPoint[] = [];
  const at = (pose: RigidPose | null, v: Vec3): Vec3 => (pose ? transformPoint(pose, v) : v);
  const local = (q: [number, number, number, number] | undefined, c: Vec3, v: Vec3): Vec3 =>
    q ? transformPoint({p: c, q}, v) : [c[0] + v[0], c[1] + v[1], c[2] + v[2]];
  for (const {shape: s, pose} of solids) {
    if (s.kind === "sphere") {
      const c = at(pose, s.c);
      pushDisc(pts, c[0], c[1], s.r);
    } else if (s.kind === "capsule") {
      for (const e of [s.a, s.b]) {
        const c = at(pose, e);
        pushDisc(pts, c[0], c[1], s.r);
      }
    } else if (s.kind === "box" || s.kind === "ellipsoid") {
      const r = s.kind === "box" ? s.r ?? 0 : 0;
      for (const sx of [-1, 1]) for (const sy of [-1, 1]) for (const sz of [-1, 1]) {
        const c = at(pose, local(s.q, s.c, [sx * s.half[0], sy * s.half[1], sz * s.half[2]]));
        pushDisc(pts, c[0], c[1], r);
      }
    } else if (s.kind === "cylinder") {
      for (let i = 0; i < 16; i++) {
        const a = (i * Math.PI) / 8;
        for (const [z, r] of [[s.halfHeight, s.rTop], [-s.halfHeight, s.rBottom]] as const) {
          const c = at(pose, local(s.q, s.c, [r * OCT_SCALE * Math.cos(a), r * OCT_SCALE * Math.sin(a), z]));
          pts.push([c[0], c[1]]);
        }
      }
    } else {
      for (const p of s.points) {
        const c = at(pose, p);
        pushDisc(pts, c[0], c[1], s.r ?? 0);
      }
    }
  }
  return convexHull(pts);
}

/** A person as traffic, from their accepted frame. */
export function staffTrafficAgent(frame: StaffFrame, activity: TrafficActivity, reach?: FloorPoint[]): TrafficAgent {
  return {
    id: frame.staff_id, kind: "person", position: [frame.root.x, frame.root.y], yaw: frame.root.yaw,
    footprint: staffFootprint(frame), activity, carrying_kg: frame.carried?.mass_kg ?? 0, reach,
  };
}

/** Inline staff loads from staffProposal carry their owner's ID in the contact name. */
function contactOwner(agent: string) {
  const k = agent.indexOf("/load/");
  return k < 0 ? agent : agent.slice(0, k);
}

/**
 * Per agent, the accepted fraction, the other agents named in its contacts (loads count as their carriers) and the
 * floor direction away from each.
 */
export function trafficBlockers(resolution: FrameResolution | null | undefined, movingFixtures?: ReadonlySet<string>): Map<string, TrafficBlocker> {
  const out = new Map<string, TrafficBlocker>();
  if (!resolution) return out;
  // Original cookware retains its own agent ID in contact witnesses. The
  // accepted carrier result records custody for this frame, including handoffs.
  const carriers = new Map<string, string>();
  for (const [id, result] of resolution.agents) {
    for (const vessel of Object.keys(result.carried)) carriers.set(vessel, contactOwner(id));
  }
  const ownerOf = (id: string | undefined) => id === undefined || movingFixtures?.has(id) ? undefined : carriers.get(id) ?? contactOwner(id);
  const sums = new Map<string, Map<string, FloorPoint>>();
  const cargoTois = new Map<string, number>();
  const bodyTois = new Map<string, number>();
  for (const [id, r] of resolution.agents) {
    if (movingFixtures?.has(id)) continue;
    const self = contactOwner(id);
    const prior = out.get(self);
    let cargoFixture = prior?.cargoFixture;
    let firstFixtureToi = cargoTois.get(self) ?? Infinity;
    let bodyFixture = prior?.bodyFixture;
    let firstBodyFixtureToi = bodyTois.get(self) ?? Infinity;
    const agents = new Set(prior?.agents ?? []);
    const sum = sums.get(self) ?? new Map<string, FloorPoint>();
    sums.set(self, sum);
    for (const c of r.contacts) {
      const fixedB = c.b.fixture ?? (c.b.agent && movingFixtures?.has(c.b.agent) ? c.b.agent : undefined);
      const fixed = fixedB ?? c.a.fixture ?? (c.a.agent && movingFixtures?.has(c.a.agent) ? c.a.agent : undefined);
      const load = fixedB ? c.a.agent : c.b.agent;
      // Resting on a worktop does not call for a lateral retreat. Only use an
      // rigid side contact on the vessel the actor actually holds.
      if (fixed && load && carriers.get(load) === self && !c.compliant && r.fraction < .98 &&
          Math.abs(c.normal[2]) < .7 && c.toi < firstFixtureToi) {
        const sign = fixedB ? 1 : -1, length = Math.hypot(c.normal[0], c.normal[1]);
        if (length > 1e-9) {
          cargoFixture = {id: fixed, away: [sign * c.normal[0] / length, sign * c.normal[1] / length]};
          firstFixtureToi = c.toi;
        }
      }
      if (fixed && fixed.startsWith("fx_") && load && contactOwner(load) === self && !carriers.has(load) &&
          !c.compliant && r.fraction < .98 && c.toi < firstBodyFixtureToi) {
        const sign = fixedB ? 1 : -1, length = Math.hypot(c.normal[0], c.normal[1]);
        // Side contacts (< 0.7 vertical), slanted lower-frame/caster contacts (horizontal >= 0.25),
        // and stalled toe bevel stops against walk-in thresholds (horizontal >= 0.08, fraction < 0.02)
        // all provide a clear horizontal escape direction away from the fixture while rejecting flat tops.
        const link = fixedB ? c.a.link : c.b.link;
        const isToe = link === "left.toe" || link === "right.toe";
        if (length >= (isToe && r.fraction < .02 ? 0.08 : 0.25)) {
          const isArmOrHand = Boolean(link && !/^(foot|shin|thigh|toe)_/.test(link));
          const arm: "L" | "R" | undefined = isArmOrHand
            ? (link!.endsWith("_L") ? "L" : link!.endsWith("_R") ? "R" : undefined)
            : undefined;
          bodyFixture = {id: fixed, away: [sign * c.normal[0] / length, sign * c.normal[1] / length], ...(arm ? {arm} : {}),
            ...(isToe ? {toe: [c.point[0], c.point[1]] as FloorPoint, toeOnSide: Math.abs(c.normal[2]) < .7} : {})};
          firstBodyFixtureToi = c.toi;
        }
      }
      const a = ownerOf(c.a.agent), b = ownerOf(c.b.agent);
      const aSelf = a === self;
      const owner = aSelf ? b : b === self ? a : undefined;
      if (!owner || owner === self) continue;
      agents.add(owner);
      // The normal points the way `a` separates from `b`.
      const s = aSelf ? 1 : -1;
      const acc = sum.get(owner) ?? [0, 0];
      sum.set(owner, [acc[0] + s * c.normal[0], acc[1] + s * c.normal[1]]);
    }
    const blocker: TrafficBlocker = {fraction: Math.min(prior?.fraction ?? 1, r.fraction), agents: [...agents].sort()};
    if (cargoFixture) { blocker.cargoFixture = cargoFixture; cargoTois.set(self, firstFixtureToi); }
    if (bodyFixture) { blocker.bodyFixture = bodyFixture; bodyTois.set(self, firstBodyFixtureToi); }
    out.set(self, blocker);
  }
  for (const [self, b] of out) {
    const away: Record<string, FloorPoint> = {};
    for (const [owner, v] of sums.get(self) ?? []) {
      const n = Math.hypot(v[0], v[1]);
      if (n > 1e-9) away[owner] = [v[0] / n, v[1] / n];
    }
    b.away = away;
  }
  return out;
}

/** How the workcell walks a plan: via points and the stand point, and whether that is the goal itself. */
export function trafficDispatch(plan: TrafficPlan, at: FloorPoint): {via: FloorPoint[]; stand: FloorPoint; yaw?: number; facing?: number; toGoal: boolean} {
  const route = plan.route.length ? plan.route : [at];
  const toGoal = plan.state === "go" || plan.state === "detour";
  return {via: route.slice(0, -1), stand: route[route.length - 1]!, yaw: toGoal ? plan.goalYaw : undefined, facing: plan.facing, toGoal};
}

/* ---------- Geometry ---------- */

function segDist(p: FloorPoint, a: FloorPoint, b: FloorPoint) {
  const dx = b[0] - a[0], dy = b[1] - a[1];
  const l2 = dx * dx + dy * dy;
  const t = l2 > 1e-12 ? Math.max(0, Math.min(1, ((p[0] - a[0]) * dx + (p[1] - a[1]) * dy) / l2)) : 0;
  return Math.hypot(p[0] - a[0] - t * dx, p[1] - a[1] - t * dy);
}

/** Distance from a point to a convex CCW polygon (0 inside). */
export function hullDistance(p: FloorPoint, hull: FloorPoint[]): number {
  if (hull.length === 0) return Infinity;
  if (hull.length === 1) return Math.hypot(p[0] - hull[0]![0], p[1] - hull[0]![1]);
  let inside = hull.length >= 3;
  let best = Infinity;
  for (let i = 0; i < hull.length; i++) {
    const a = hull[i]!, b = hull[(i + 1) % hull.length]!;
    if ((b[0] - a[0]) * (p[1] - a[1]) - (b[1] - a[1]) * (p[0] - a[0]) < 0) inside = false;
    best = Math.min(best, segDist(p, a, b));
  }
  return inside ? 0 : best;
}

function pathDistance(p: FloorPoint, path: FloorPoint[]) {
  if (path.length === 1) return Math.hypot(p[0] - path[0]![0], p[1] - path[0]![1]);
  let best = Infinity;
  for (let i = 0; i + 1 < path.length; i++) best = Math.min(best, segDist(p, path[i]!, path[i + 1]!));
  return best;
}

function pathLength(path: FloorPoint[]) {
  let s = 0;
  for (let i = 0; i + 1 < path.length; i++) s += Math.hypot(path[i + 1]![0] - path[i]![0], path[i + 1]![1] - path[i]![1]);
  return s;
}

/** The first `limit` metres of a polyline. */
function truncate(path: FloorPoint[], limit: number): FloorPoint[] {
  const out: FloorPoint[] = [path[0]!];
  let s = 0;
  for (let i = 0; i + 1 < path.length; i++) {
    const a = path[i]!, b = path[i + 1]!;
    const len = Math.hypot(b[0] - a[0], b[1] - a[1]);
    if (s + len >= limit) {
      const u = len > 1e-9 ? (limit - s) / len : 0;
      out.push([a[0] + (b[0] - a[0]) * u, a[1] + (b[1] - a[1]) * u]);
      return out;
    }
    out.push(b);
    s += len;
  }
  return out;
}

interface Sample {
  p: FloorPoint;
  s: number;
  dir: FloorPoint;
}
/** Points every `step` metres along a polyline (and its end), up to `limit`, with their distance along it. */
function samples(path: FloorPoint[], step: number, limit: number): Sample[] {
  const out: Sample[] = [];
  let s = 0;
  let dir: FloorPoint = [1, 0];
  for (let i = 0; i + 1 < path.length && s <= limit; i++) {
    const a = path[i]!, b = path[i + 1]!;
    const len = Math.hypot(b[0] - a[0], b[1] - a[1]);
    if (len < 1e-9) continue;
    dir = [(b[0] - a[0]) / len, (b[1] - a[1]) / len];
    const first = out.length ? out[out.length - 1]!.s + step - s : 0;
    for (let u = first; u <= len && s + u <= limit + 1e-9; u += step) out.push({p: [a[0] + dir[0] * u, a[1] + dir[1] * u], s: s + u, dir});
    s += len;
  }
  const end = path[path.length - 1];
  if (end && s <= limit && (!out.length || out[out.length - 1]!.s < s - 1e-9)) out.push({p: end, s, dir});
  return out;
}

/**
 * An obstacle zone: a hull or a path, grown by `inflate` (the clearance kept from it). As a soft zone, a route pays
 * `cost` (default CORRIDOR_COST) times the length it runs inside.
 */
interface Zone {
  owner: string;
  hull?: FloorPoint[];
  path?: FloorPoint[];
  inflate: number;
  box: [number, number, number, number];
  cost?: number;
}
function zone(owner: string, inflate: number, hull?: FloorPoint[], path?: FloorPoint[]): Zone {
  const pts = hull ?? path!;
  let x0 = Infinity, y0 = Infinity, x1 = -Infinity, y1 = -Infinity;
  for (const [x, y] of pts) {
    x0 = Math.min(x0, x); y0 = Math.min(y0, y); x1 = Math.max(x1, x); y1 = Math.max(y1, y);
  }
  return {owner, hull, path, inflate, box: [x0 - inflate, y0 - inflate, x1 + inflate, y1 + inflate]};
}
/** Signed clearance of a point (grown by `extra`) from a zone: negative inside. */
function clearance(p: FloorPoint, z: Zone, extra = 0) {
  const pad = extra + 1;
  if (p[0] < z.box[0] - pad || p[0] > z.box[2] + pad || p[1] < z.box[1] - pad || p[1] > z.box[3] + pad) return 1;
  return (z.hull ? hullDistance(p, z.hull) : pathDistance(p, z.path!)) - z.inflate - extra;
}
function minClearance(p: FloorPoint, zones: Zone[], extra: number) {
  let c = Infinity;
  for (const z of zones) c = Math.min(c, clearance(p, z, extra));
  return c;
}
/** Points on a footprint's boundary every 0.1 m. */
function boundary(hull: FloorPoint[]): FloorPoint[] {
  if (hull.length < 2) return hull;
  const out: FloorPoint[] = [];
  for (let i = 0; i < hull.length; i++) {
    const a = hull[i]!, b = hull[(i + 1) % hull.length]!;
    const n = Math.max(1, Math.ceil(Math.hypot(b[0] - a[0], b[1] - a[1]) / 0.1));
    for (let k = 0; k < n; k++) out.push([a[0] + ((b[0] - a[0]) * k) / n, a[1] + ((b[1] - a[1]) * k) / n]);
  }
  return out;
}

/* ---------- Agents ---------- */

interface Track {
  agent: TrafficAgent;
  velocity: FloorPoint;
  speed: number;
  goal: FloorPoint | null;
  goalYaw?: number;
  plan: TrafficPlan | null;
  /** The ordinary walk actually sent to a worker with different aisle clearance. */
  dispatchedRoute?: FloorPoint[];
  revision: number;
  /** Times it has given way: among equals, the one that gave way more often goes first. */
  debt: number;
  since: number;
  checked: number;
  progressAt: number;
  progressLeft: number;
  /** Closest measured approach on this plan when the drive uses a wider aisle. */
  bestGoalDistance?: number;
  /** Where the robot actually stood when this cook first held for its measured separation. */
  blockedYield?: { peer: string; at: FloorPoint; since: number };
  /** Failed to get clear when giving way: not asked to make way again before this time. */
  fixedUntil: number;
  /** Index of the next route waypoint not yet passed. */
  cursor: number;
  /** Continuous duration [s] this unladen person has been pinned at ~0 fraction against a rigid fixture. */
  fixturePinS: number;
  /** How long they have stood in a fixture's margin without touching a fixture [s]. */
  marginS: number;
  /** The hold it stands in: its last route search found nothing. */
  noRoute?: boolean;
}

const isProtected = (a: TrafficAgent) => a.activity === "working" || a.activity === "withdrawing" || a.activity === "manual" || a.activity === "down";
const workingCook = (a: TrafficAgent) => a.kind === "person" && a.activity === "working";
const loadClass = (a: TrafficAgent) => ((a.carrying_kg ?? 0) >= HEAVY_DUAL_HAND_THRESHOLD_KG ? 2 : (a.carrying_kg ?? 0) > 0 ? 1 : 0);

function halfWidth(a: TrafficAgent) {
  const left: FloorPoint = [-Math.sin(a.yaw), Math.cos(a.yaw)];
  let w = MIN_HALF_WIDTH_M;
  for (const p of a.footprint) w = Math.max(w, Math.abs((p[0] - a.position[0]) * left[0] + (p[1] - a.position[1]) * left[1]));
  return w;
}
function frontExtent(a: TrafficAgent) {
  const fwd: FloorPoint = [Math.cos(a.yaw), Math.sin(a.yaw)];
  let f = 0;
  for (const p of a.footprint) f = Math.max(f, (p[0] - a.position[0]) * fwd[0] + (p[1] - a.position[1]) * fwd[1]);
  return f;
}
/** Distance from the root to the farthest point of the footprint: the circle a turn in place sweeps. */
function turnRadius(a: TrafficAgent) {
  let r = Math.max(MIN_HALF_WIDTH_M, a.loadedTurnM ?? 0);
  for (const p of a.footprint) r = Math.max(r, Math.hypot(p[0] - a.position[0], p[1] - a.position[1]));
  return r;
}

/* ---------- Traffic ---------- */

export interface MealTrafficOptions {
  /** Grid cell [m] (default 0.1). */
  cell_m?: number;
  /** Cooks keep their path: they neither plan around robots nor give way to them. The robots still give way, and the
   * contact layer still keeps bodies apart. For measuring how often, and how fast, robots and cooks meet. */
  cooksKeepPath?: boolean;
  /** Accepted floor footprints of stationed equipment that projects into a worker's way out. */
  yieldObstacles?: () => Array<{id: string; footprint: FloorPoint[]}>;
  /** Verify a facing-held unladen cook retreat sweeps clear of the stationary peer and room solids. */
  admitStaffRetreat?: (cookId: string, peerId: string, goal: FloorPoint, facing: number, braceArm?: "L" | "R") => boolean;
}

export class MealTraffic {
  readonly cell: number;
  readonly events: TrafficEvent[] = [];
  private readonly cols: number;
  private readonly rows: number;
  private readonly open: Uint8Array;
  private readonly narrow: Uint8Array;
  private readonly tracks = new Map<string, Track>();
  private time = 0;

  constructor(private readonly walk: KitchenWalkMap, width_m: number, depth_m: number, private readonly options: MealTrafficOptions = {}) {
    this.cell = options.cell_m ?? TRAFFIC_CELL_M;
    this.cols = Math.ceil(width_m / this.cell);
    this.rows = Math.ceil(depth_m / this.cell);
    const n = this.cols * this.rows;
    this.open = new Uint8Array(n);
    for (let i = 0; i < n; i++) {
      const p = this.center(i);
      this.open[i] = Number(walk.clear(p, p));
    }
    // Single file: the open run through a cell, across the room in x and in y, is narrower than two people abreast.
    const runX = new Uint16Array(n), runY = new Uint16Array(n);
    for (let r = 0; r < this.rows; r++) {
      for (let c = 0; c < this.cols;) {
        if (!this.open[r * this.cols + c]) { c++; continue; }
        let e = c;
        while (e < this.cols && this.open[r * this.cols + e]) e++;
        for (let k = c; k < e; k++) runX[r * this.cols + k] = e - c;
        c = e;
      }
    }
    for (let c = 0; c < this.cols; c++) {
      for (let r = 0; r < this.rows;) {
        if (!this.open[r * this.cols + c]) { r++; continue; }
        let e = r;
        while (e < this.rows && this.open[e * this.cols + c]) e++;
        for (let k = r; k < e; k++) runY[k * this.cols + c] = e - r;
        r = e;
      }
    }
    this.narrow = new Uint8Array(n);
    const limit = NARROW_WIDTH_M / this.cell;
    for (let i = 0; i < n; i++) this.narrow[i] = Number(this.open[i] === 1 && Math.min(runX[i]!, runY[i]!) < limit);
  }

  private center(i: number): FloorPoint {
    return [((i % this.cols) + 0.5) * this.cell, (Math.floor(i / this.cols) + 0.5) * this.cell];
  }
  private index(p: FloorPoint) {
    const c = Math.floor(p[0] / this.cell), r = Math.floor(p[1] / this.cell);
    return c < 0 || r < 0 || c >= this.cols || r >= this.rows ? -1 : r * this.cols + c;
  }
  /** True where two people cannot pass abreast. */
  isNarrow(p: FloorPoint) {
    const i = this.index(p);
    return i >= 0 && this.narrow[i] === 1;
  }

  /** The plan of `id` (undefined before its first `plan`). */
  current(id: string): TrafficPlan | undefined {
    return this.tracks.get(id)?.plan ?? undefined;
  }
  /** Changes whenever `id`'s plan changes. */
  revision(id: string): number {
    return this.tracks.get(id)?.revision ?? 0;
  }
  /** Follow the worker's dispatched aisle while it still leads to the current goal. */
  dispatchedWalk(id: string, route: readonly FloorPoint[]) {
    const track = this.tracks.get(id);
    const plan = track?.plan;
    const end = route.at(-1);
    if (!track || plan?.state !== "go" || plan.waitFor || !end ||
        Math.hypot(end[0] - plan.goal[0], end[1] - plan.goal[1]) >= .02) return;
    const prior = track.dispatchedRoute ?? plan.route;
    if (prior.length === route.length && prior.every(([x, y], i) => x === route[i]![0] && y === route[i]![1])) return;
    track.dispatchedRoute = route.map(([x, y]) => [x, y]);
    track.cursor = 0;
    track.progressAt = this.time;
    track.progressLeft = Infinity;
  }
  /** Stop tracking `id` (it left the floor). */
  forget(id: string) {
    this.tracks.delete(id);
  }
  get now() {
    return this.time;
  }

  /**
   * The plan taking `id` from `from` to `goal`. A new goal is planned at once (around everyone as last observed); the
   * same goal returns the current plan, which `observe` revises.
   */
  plan(id: string, from: FloorPoint, goal: FloorPoint, goalYaw?: number): TrafficPlan {
    let t = this.tracks.get(id);
    if (!t) {
      t = this.track({id, kind: "person", position: [from[0], from[1]], yaw: 0, footprint: [], activity: "crossing"});
      this.tracks.set(id, t);
    }
    if (t.agent.activity === "down") {
      t.goal = [t.agent.position[0], t.agent.position[1]];
      t.goalYaw = t.agent.yaw;
      if (t.plan?.state !== "hold" || t.plan.reason !== "down") {
        this.setPlan(t, "hold", [t.agent.position], null, "down");
      }
      return t.plan!;
    }
    const same = t.plan && t.goal && Math.hypot(t.goal[0] - goal[0], t.goal[1] - goal[1]) < 0.02 && t.goalYaw === goalYaw;
    if (same) return t.plan!;
    t.goal = [goal[0], goal[1]];
    t.goalYaw = goalYaw;
    if (t.plan?.state === "yield" && t.plan.facing !== undefined && t.plan.waitFor?.startsWith("fx_") && !this.arrived(t)) {
      t.plan.goal = [goal[0], goal[1]];
      t.plan.goalYaw = goalYaw;
      return t.plan;
    }
    this.replan(t, "new goal");
    return t.plan!;
  }

  private track(agent: TrafficAgent): Track {
    return {agent, velocity: [0, 0], speed: 0, goal: null, plan: null, revision: 0, debt: 0, since: this.time, checked: -Infinity, progressAt: this.time, progressLeft: Infinity, fixedUntil: -Infinity, cursor: 0, fixturePinS: 0, marginS: 0};
  }

  /**
   * Measured state of everyone, once per frame after motion has been accepted, with the contacts layer's blockers
   * (`trafficBlockers`). Revises plans; their revisions say which.
   */
  observe(dt: number, agents: TrafficAgent[], blockers: Map<string, TrafficBlocker> = new Map()) {
    this.time += dt;
    const seen = new Set<string>();
    for (const a of [...agents].sort((x, y) => (x.id < y.id ? -1 : x.id > y.id ? 1 : 0))) {
      seen.add(a.id);
      let t = this.tracks.get(a.id);
      if (!t) {
        t = this.track(a);
        this.tracks.set(a.id, t);
      }
      if (dt > 0 && t.agent.footprint.length) {
        const v: FloorPoint = [(a.position[0] - t.agent.position[0]) / dt, (a.position[1] - t.agent.position[1]) / dt];
        t.velocity = v;
        t.speed = Math.hypot(v[0], v[1]);
      }
      t.agent = a;
      if (a.activity === "down") {
        if (t.plan && (t.plan.state !== "hold" || t.plan.reason !== "down")) {
          t.goal = [a.position[0], a.position[1]];
          t.goalYaw = a.yaw;
          this.setPlan(t, "hold", [a.position], null, "down");
        }
        continue;
      }
      // The arm and its load can reach a parked cook beside the drive waypoint.
      // Use the controller's actual aisle when their fitted footprints come together.
      if (a.drivenRoute && t.plan?.state === "go" && a.carrying_kg &&
          agents.some(peer => peer.kind === "person" && peer.activity === "idle" &&
            (a.footprint.some(p => hullDistance(p, peer.footprint) < TRAFFIC_MARGIN_M) ||
             peer.footprint.some(p => hullDistance(p, a.footprint) < TRAFFIC_MARGIN_M)))) {
        this.dispatchedWalk(a.id, a.drivenRoute);
      }
    }
    for (const [id, t] of [...this.tracks]) if (!seen.has(id) && t.plan === null) this.tracks.delete(id);
    const order = [...this.tracks.values()].filter(t => seen.has(t.agent.id)).sort((x, y) => (x.agent.id < y.agent.id ? -1 : 1));
    const handled = new Set<string>();
    for (const cook of order) {
      const peer = this.retreatFromStalledRobot(cook, blockers);
      if (peer) {
        handled.add(cook.agent.id);
        handled.add(peer.agent.id);
      }
    }
    // A stationary colleague can stop a loaded withdrawal or the final reach at
    // a station. Give the measured contact priority over the waiting route.
    for (const carrier of order) {
      if (handled.has(carrier.agent.id)) continue;
      const crossing = carrier.agent.activity === "crossing" && (carrier.agent.carrying_kg ?? 0) > 0;
      const atStation = workingCook(carrier.agent);
      if ((!crossing && !atStation && carrier.agent.activity !== "withdrawing") || !carrier.plan) continue;
      const blocked = blockers.get(carrier.agent.id);
      if (!blocked || blocked.fraction >= .98) continue;
      for (const id of blocked.agents) {
        const peer = this.tracks.get(id), away = blocked.away?.[id];
        if (!peer || !away || handled.has(id)) continue;
        // A pan can meet a parked cook's arm above a clear floor route. Hold whoever
        // carries it and have the idle colleague step off the measured contact.
        const parkedCook = peer.agent.kind === "person" && peer.agent.activity === "idle";
        // After an unsuccessful cook sidestep the carrier can be the one
        // stepping clear. Keep that facing-held retreat until it reaches its bay.
        if (crossing && parkedCook && this.givingWayTo(carrier, peer) && this.moving(carrier) &&
            peer.plan?.state === "hold" && peer.plan.waitFor === carrier.agent.id) continue;
        if (crossing && !parkedCook && !(carrier.plan.state === "hold" ||
            this.givingWay(carrier) && this.time - carrier.since >= TRAFFIC_STALL_S)) continue;
        // A colleague can receive their next station job while still standing in the
        // pan's withdrawal path. Keep their queue reservation while they step clear.
        const queuedHere = peer.plan?.waitFor === carrier.agent.id &&
          (peer.plan.state === "queue" || peer.plan.state === "hold" || peer.plan.state === "make-way");
        // A cook is protected on the last few centimetres of the approach.
        // The waiting cook's arm can still cross that reach from the queue.
        if (atStation && (!queuedHere || peer.agent.kind !== "person" || (peer.agent.carrying_kg ?? 0) > 0)) continue;
        if (peer.agent.activity !== "idle" && (isProtected(peer.agent) || !queuedHere)) continue;
        const leaving = this.givingWayTo(peer, carrier) && this.moving(peer);
        // The cook may have a route but no accepted motion. Let stalled() swap
        // their roles when both bodies still report the same blocking contact.
        const peerBlock = blockers.get(id);
        if (crossing && parkedCook && leaving && peerBlock && peerBlock.fraction < .98 &&
            peerBlock.agents.includes(carrier.agent.id) && this.time - peer.progressAt > TRAFFIC_STALL_S) continue;
        if (crossing && leaving && peer.agent.kind === "person" && peerBlock && peerBlock.fraction < .98 &&
            peerBlock.agents.includes(carrier.agent.id) && this.time - peer.progressAt > TRAFFIC_STALL_S) {
          // A new fingertip or rim can put the original escape waypoint on the wrong side of the contact.
          // If the waypoint is already on the separating side (or cannot be re-aimed), let stalled()
          // swap their roles so the waiting carrier steps off the contact.
          const at = peer.agent.position, next = peer.plan!.route[peer.cursor]!;
          if ((next[0]-at[0])*away[0] + (next[1]-at[1])*away[1] < 0 ||
              !this.separateWaitingPeer(carrier, peer, away)) continue;
        }
        if (!leaving && !this.separateWaitingPeer(carrier, peer, away)) continue;
        if (crossing) this.setPlan(carrier, "hold", [carrier.agent.position], id, `${id} stepping clear`, carrier.agent.yaw);
        handled.add(carrier.agent.id);
        if (!leaving) handled.add(id);
        break;
      }
    }
    for (const t of order) {
      if (!t.plan || handled.has(t.agent.id)) continue;
      this.progress(t);
      const blocked = blockers.get(t.agent.id);
      t.marginS = blocked?.bodyFixture || this.walk.clear(t.agent.position, t.agent.position) ? 0 : t.marginS + dt;
      if (this.options.cooksKeepPath && t.agent.kind === "person" && this.moving(t)) this.sendRobotAside(t, blocked, handled);
      const fixturePinned = Boolean(
        !isProtected(t.agent) && (t.agent.kind === "person" || t.agent.activity === "crossing") && !(t.agent.carrying_kg ?? 0) &&
        blocked && blocked.fraction < .02 && !blocked.agents.length && blocked.bodyFixture &&
        t.plan.waitFor !== blocked.bodyFixture.id,
      );
      t.fixturePinS = fixturePinned ? t.fixturePinS + dt : 0;
      if (isProtected(t.agent)) continue;
      // A laden sidestep can drift across the inside of a corner before the
      // next waypoint. Once the root leaves walkable floor even a route back
      // to the dock is refused. Allow one observation and the hold recheck
      // for braking. Leave directed contact separation to the fitted solver.
      if (dt > 0 && t.goal && t.plan.state === "make-way" && t.plan.waitFor && t.plan.facing === undefined &&
          t.agent.kind === "robot" && t.agent.carrying_kg && !blocked?.agents.length && this.moving(t)) {
        const at = t.agent.position, horizon = dt + RECHECK_S;
        const stop: FloorPoint = [at[0] + t.velocity[0] * horizon, at[1] + t.velocity[1] * horizon];
        if (this.walk.clear(at, at) && !this.walk.clear(at, stop)) {
          this.setPlan(t, "hold", [at], t.plan.waitFor, "stop before the fixture");
          continue;
        }
      }
      if (fixturePinned && t.fixturePinS >= TRAFFIC_STALL_S &&
          this.backOffFixture(t, blocked!.bodyFixture!, `step off ${blocked!.bodyFixture!.id}`)) {
        t.fixturePinS = 0;
        continue;
      }
      const state = t.plan.state;
      const parked = state === "hold" || state === "blocked" || ((state === "yield" || state === "make-way" || state === "queue") && this.arrived(t));
      // Parked agents, and anyone queueing (unless physically pinned against a peer), look again every RECHECK_S whether they may go.
      const pinnedQueue = state === "queue" && Boolean(blocked && blocked.fraction < 0.02 && blocked.agents.length);
      if ((parked || (state === "queue" && !pinnedQueue)) && this.time - t.checked >= RECHECK_S) {
        t.checked = this.time;
        this.release(t);
      }
      if (parked || this.arrived(t) || !this.moving(t)) continue;
      if (this.time - t.progressAt > TRAFFIC_STALL_S) {
        this.stalled(t, blocked, handled, blockers);
        continue;
      }
      const other = this.conflict(t, blocked);
      if (other) this.resolve(t, other, handled, blocked, blockers);
    }
  }

  /**
   * Has this agent stood in a fixture's margin long enough, touching no fixture? Braking for a colleague can end there,
   * and no leg from there is clear. Someone who touches the fixture steps off it along the contact first
   * (`backOffFixture`).
   */
  mayLeaveMargin(id: string) {
    return (this.tracks.get(id)?.marginS ?? 0) >= TRAFFIC_STALL_S;
  }

  /** True when `at` stands clear of every firm/fallen obstacle so adopting it as a parking bay will not queue immediately. */
  canPark(id: string, at: FloorPoint): boolean {
    const t = this.tracks.get(id);
    if (!t) return true;
    return this.standable(t, at, this.routeZones(t).firm);
  }

  /** True when an idle worker's parking bay is blocked by or trapped behind a fallen (`down`) obstacle. */
  parkBlockedByDown(id: string, parked: FloorPoint): boolean {
    const t = this.tracks.get(id);
    if (!t) return false;
    const down: Zone[] = [];
    for (const o of this.tracks.values()) {
      if (o !== t && o.agent.activity === "down" && o.agent.footprint.length) down.push(...this.bodyZones(o));
    }
    if (!down.length) return false;
    if (!this.standable(t, parked, down)) return true;
    const plan = t.plan;
    if (!plan) return false;
    if (plan.state === "queue" && plan.waitFor && this.tracks.get(plan.waitFor)?.agent.activity === "down") return true;
    if (plan.state === "hold" && t.noRoute) return true;
    return false;
  }

  /** Find an open, turn-clear parking bay away from fallen bodies and active station approaches. */
  clearParkingBay(id: string, avoidPoints: readonly FloorPoint[] = []): FloorPoint | null {
    const t = this.tracks.get(id);
    if (!t) return null;
    const hard = this.zonesFor(t).concat(this.yieldZones());
    const r = turnRadius(t.agent);
    const avoid = avoidPoints.map((p, k) => zone(`station-${k}`, r + 0.5, undefined, [p]));
    const route = this.escape(t, avoid, hard) ?? (avoid.length > 1 ? this.escape(t, avoid.slice(0, 1), hard) : null);
    return route?.length ? route[route.length - 1]! : null;
  }

  /** Per-agent state, for receipts. */
  snapshot() {
    return {
      t: this.time,
      agents: [...this.tracks.values()].map(t => ({
        id: t.agent.id, state: t.plan?.state ?? null, waitFor: t.plan?.waitFor ?? null, reason: t.plan?.reason ?? null,
        revision: t.revision, debt: t.debt, position: t.agent.position,
      })),
      events: this.events.length,
    };
  }

  /* ---------- Decisions ---------- */

  private arrived(t: Track) {
    const r = t.plan!.route;
    const g = r.length ? r[r.length - 1]! : t.agent.position;
    const facingStep = t.plan!.facing !== undefined && this.givingWay(t) &&
      (t.agent.kind === "robot" || Boolean(t.plan!.waitFor?.startsWith("fx_")));
    const staffSeparation = t.plan!.facing !== undefined &&
      (t.plan!.state === "make-way" || t.plan!.state === "yield") && t.agent.kind === "person";
    const tolerance = facingStep
      ? Math.min(SEPARATION_DOCK_M, stopRadius(t.agent))
      : staffSeparation
      ? Math.min(STAFF_SEPARATION_ARRIVE_M, stopRadius(t.agent))
      : stopRadius(t.agent);
    return Math.hypot(g[0] - t.agent.position[0], g[1] - t.agent.position[1]) <= tolerance;
  }
  private moving(t: Track) {
    if (!t.plan || isProtected(t.agent)) return false;
    const s = t.plan.state;
    return (s === "go" || s === "detour" || s === "yield" || s === "make-way" || s === "queue") && !this.arrived(t);
  }
  private givingWay(t: Track) {
    const s = t.plan?.state;
    return s === "yield" || s === "make-way" || (s === "detour" && t.plan!.waitFor !== null);
  }
  private givingWayTo(t: Track, o: Track) {
    return this.givingWay(t) && t.plan!.waitFor === o.agent.id;
  }
  /** The path still ahead of an agent, from where it stands (waypoints it has passed dropped). */
  private ahead(t: Track): FloorPoint[] {
    return [t.agent.position, ...(t.dispatchedRoute ?? t.plan!.route).slice(t.cursor)];
  }

  private progress(t: Track) {
    // A waypoint is passed once reached, or once the agent is past it toward the next.
    const r = t.dispatchedRoute ?? t.plan!.route;
    const p = t.agent.position;
    while (t.cursor < r.length - 1) {
      const a = r[t.cursor]!, b = r[t.cursor + 1]!;
      const reached = Math.hypot(p[0] - a[0], p[1] - a[1]) < 2 * ARRIVE_M;
      // A U-shaped detour can put the next two corners ahead of the same
      // perpendicular. Count a corner as passed only on its outgoing leg.
      const past = (p[0] - a[0]) * (b[0] - a[0]) + (p[1] - a[1]) * (b[1] - a[1]) > 0 &&
        segDist(p, a, b) <= 2 * ARRIVE_M;
      if (!reached && !past) break;
      t.cursor++;
    }
    const left = pathLength(this.ahead(t));
    if (left < t.progressLeft - STALL_PROGRESS_M || !this.moving(t)) {
      t.progressLeft = left;
      t.progressAt = this.time;
    }
    // The empty chassis can pass well outside the traffic map's next corner.
    // Credit a new best distance to its dock, never distance walked back and
    // forth. Keep the route minimum independent so neither can reset the other.
    if (t.agent.kind === "robot" && t.agent.activity === "crossing" && !t.agent.carrying_kg &&
        t.plan!.state === "go" && !t.dispatchedRoute && t.goal) {
      const distance = Math.hypot(p[0] - t.goal[0], p[1] - t.goal[1]);
      if (distance < (t.bestGoalDistance ?? Infinity) - STALL_PROGRESS_M) {
        t.bestGoalDistance = distance;
        t.progressAt = this.time;
      }
    }
  }

  /**
   * Deterministic right of way: at a task; already in a single-file stretch; heavier load; a person before a robot;
   * the one that has given way more often; then the smaller id.
   */
  private outranks(a: Track, b: Track) {
    if (this.keepsPath(a, b)) return true;
    if (this.keepsPath(b, a)) return false;
    const key = (t: Track) => [
      Number(isProtected(t.agent)),
      Number(this.moving(t) && this.isNarrow(t.agent.position)),
      loadClass(t.agent),
      Number(t.agent.kind === "person"),
      t.debt,
    ];
    const ka = key(a), kb = key(b);
    for (let i = 0; i < ka.length; i++) if (ka[i] !== kb[i]) return ka[i]! > kb[i]!;
    return a.agent.id < b.agent.id;
  }

  /** Is `t` a cook who keeps their path past the robot `o` (`cooksKeepPath`)? */
  private keepsPath(t: Track, o: Track | undefined) {
    return Boolean(this.options.cooksKeepPath) && t.agent.kind === "person" && o?.agent.kind === "robot" && o.agent.activity !== "down";
  }

  /** The nearest robot in the way of a cook who keeps their path steps aside, off the measured contact if they touch.
   * One with nowhere to go is asked again after MAKE_WAY_RETRY_S. */
  private sendRobotAside(cook: Track, blocked: TrafficBlocker | undefined, handled: Set<string>) {
    const robot = this.conflict(cook, blocked, o => this.keepsPath(cook, o));
    if (!robot || handled.has(robot.agent.id) || isProtected(robot.agent) || this.time < robot.fixedUntil) return;
    if (this.givingWayTo(robot, cook) && (this.moving(robot) || this.time - robot.since < RECHECK_S)) return;
    handled.add(robot.agent.id);
    const away = blocked && blocked.fraction < 0.98 ? blocked.away?.[robot.agent.id] : undefined;
    if (away && this.separateWaitingPeer(cook, robot, away)) return;
    if (!this.giveWay(robot, cook, this.moving(robot) ? "yield" : "make-way", `clear ${cook.agent.id}'s way`)) {
      robot.fixedUntil = this.time + MAKE_WAY_RETRY_S;
    }
  }

  /** Someone else's footprint, or its reach when at a task, as a zone. */
  private bodyZones(o: Track): Zone[] {
    const out = [zone(o.agent.id, TRAFFIC_MARGIN_M, o.agent.footprint)];
    if (isProtected(o.agent) && o.agent.reach?.length) {
      out.push(zone(o.agent.id, TRAFFIC_MARGIN_M + TRAFFIC_REACH_MARGIN_M, convexHull([...o.agent.footprint, ...o.agent.reach])));
    }
    return out;
  }

  /** The nearest agent in this one's way: in its footprint's sweep ahead, or reported stopping it by the contacts layer. */
  private conflict(t: Track, blocked: TrafficBlocker | undefined,
    counts: (o: Track) => boolean = o => !this.keepsPath(t, o)): Track | null {
    const a = t.agent;
    const path = this.ahead(t);
    // Sweep LOOKAHEAD_M beyond the front, and through to the end of any single-file stretch starting within NARROW_SCAN_M.
    let limit = LOOKAHEAD_M + frontExtent(a);
    let inNarrow = false;
    for (const {p, s} of samples(path, this.cell, NARROW_SCAN_M + LOOKAHEAD_M)) {
      const n = this.isNarrow(p);
      if (n && s <= NARROW_SCAN_M) inNarrow = true;
      if (!inNarrow) continue;
      limit = Math.max(limit, s + LOOKAHEAD_M);
      if (!n) break;
    }
    const r = halfWidth(a);
    let best: Track | null = null;
    let bestS = Infinity;
    const sweep = samples(path, this.cell, limit);
    // Leaving the range facing away from the first leg sweeps the pan
    // beside the robot. Once facing down the aisle, reserve its width
    // again so a robot beside the straight leg need not cross our path.
    const first = sweep[0]?.dir;
    const reversing = first && first[0] * Math.cos(a.yaw) + first[1] * Math.sin(a.yaw) < 0;
    const pivot = a.loadedTurnM && reversing ? turnRadius(a) : r;
    for (const o of this.tracks.values()) {
      if (o === t || !o.agent.footprint.length || !counts(o)) continue;
      const zones = this.bodyZones(o);
      for (const {p, s, dir} of sweep) {
        if (s >= bestS) break;
        if (minClearance(p, zones, s === 0 ? pivot : r) >= 0) continue;
        // Someone walking away along the same way is followed, not routed around.
        const away = o.speed > 0.15 && o.velocity[0] * dir[0] + o.velocity[1] * dir[1] > 0.6 * o.speed;
        if (!away) {
          best = o;
          bestS = s;
        }
        break;
      }
    }
    if (!best && blocked && blocked.fraction < 0.98) {
      for (const id of blocked.agents) {
        const o = this.tracks.get(id);
        if (o && counts(o)) return o;
      }
    }
    return best;
  }

  private resolve(
    t: Track,
    other: Track,
    handled: Set<string>,
    blocked: TrafficBlocker | undefined,
    blockers: ReadonlyMap<string, TrafficBlocker>,
  ) {
    // Already decided for this frame: look again next frame.
    if (handled.has(other.agent.id)) return;
    handled.add(t.agent.id);
    const pinned = Boolean(blocked && blocked.fraction < 0.98 && blocked.agents.includes(other.agent.id));
    const otherBlocked = blockers.get(other.agent.id);
    const otherPinned = Boolean(otherBlocked && otherBlocked.fraction < 0.02);
    if (this.givingWayTo(t, other)) {
      // Giving way round it, but pressed into it where it now stands (it stopped or is pinned): a short step straight out
      // of contact along the measured normal, holding the facing (a turn would sweep it), then on once it has gone.
      // (svc-mech-50: Optimus's detour, planned while chef-prep walked towards it, ran its hip into the chef's hand.)
      const away = blocked?.away?.[other.agent.id];
      const into = Boolean(away && this.headsInto(t, away));
      if (pinned && away && (!this.moving(other) || otherPinned) &&
          (into || ((t.agent.kind === "robot" || !(t.agent.carrying_kg ?? 0)) && t.plan!.facing === undefined))) {
        const fitted = Boolean(this.options.admitStaffRetreat) && t.agent.kind === "person" && !(t.agent.carrying_kg ?? 0);
        const back = this.stepBackWithArm(t, other, away, true, fitted);
        const facing = back ? this.holdStepFacing(t, back.route, away) : undefined;
        if (back && (into || facing !== undefined)) {
          this.setPlan(t, "yield", back.route, other.agent.id, `step back from ${other.agent.id}`, facing, back.braceArm);
          return;
        } else if (fitted && !back && !isProtected(other.agent) && (otherPinned || !this.moving(other))) {
          const otherAway = otherBlocked?.away?.[t.agent.id] ?? ([-away[0], -away[1]] as FloorPoint);
          const otherBack = this.stepBack(other, t, otherAway, true);
          const otherFacing = otherBack ? this.holdStepFacing(other, otherBack, otherAway) : undefined;
          if (otherBack && otherFacing !== undefined) {
            handled.add(other.agent.id);
            this.setPlan(t, "hold", [t.agent.position], other.agent.id, `${other.agent.id} stepping clear`);
            this.setPlan(other, "make-way", otherBack, t.agent.id, `separate from ${t.agent.id}`, otherFacing);
            return;
          }
        }
      }
      if (pinned && away && t.agent.kind === "person" && (t.agent.carrying_kg ?? 0) > 0 &&
          other.agent.kind === "robot" && !(other.agent.carrying_kg ?? 0) && !isProtected(other.agent) &&
          (!this.moving(other) || otherPinned) && !handled.has(other.agent.id) &&
          this.separateWaitingPeer(t, other, away)) {
        // A loaded cook pinned thigh-to-thigh against a stationary unladen robot cannot swing her tray
        // into the sink behind her; hold her stance while the empty robot steps off the measured contact.
        handled.add(other.agent.id);
        this.setPlan(t, "hold", [t.agent.position], other.agent.id, `${other.agent.id} stepping clear`, t.agent.yaw);
      }
      return;
    }
    if (this.givingWayTo(other, t)) {
      // Wait while it steps aside. Parked short of our way: around it (it is firm now), else back out of contact.
      if (this.moving(other)) {
        const otherAway = otherBlocked && otherBlocked.fraction < 0.98 && otherBlocked.agents.includes(t.agent.id)
          ? otherBlocked.away?.[t.agent.id]
          : undefined;
        if (otherAway && (other.agent.kind === "robot" || !(other.agent.carrying_kg ?? 0)) && other.plan!.facing === undefined) {
          const fitted = Boolean(this.options.admitStaffRetreat) && other.agent.kind === "person" && !(other.agent.carrying_kg ?? 0);
          const back = this.stepBackWithArm(other, t, otherAway, true, fitted);
          const facing = back ? this.holdStepFacing(other, back.route, otherAway) : undefined;
          if (back && facing !== undefined) {
            handled.add(other.agent.id);
            this.setPlan(other, "yield", back.route, t.agent.id, `step back from ${t.agent.id}`, facing, back.braceArm);
          } else if (fitted && !back && pinned) {
            // The yielding cook has no 3D-clear escape off the measured contact: let this agent step back while the cook holds.
            const away = blocked?.away?.[other.agent.id];
            const selfBack = away ? this.stepBack(t, other, away, true) : null;
            const selfFacing = selfBack ? this.holdStepFacing(t, selfBack, away) : undefined;
            if (selfBack && selfFacing !== undefined) {
              handled.add(other.agent.id);
              this.setPlan(other, "hold", [other.agent.position], t.agent.id, `${t.agent.id} stepping clear`);
              this.setPlan(t, "make-way", selfBack, other.agent.id, `separate from ${other.agent.id}`, selfFacing);
              return;
            }
          }
        }
        // Do not interrupt an active facing-held fixture step-off while a peer yields.
        if (!pinned && t.plan?.facing !== undefined && t.plan.waitFor?.startsWith("fx_")) return;
        this.setPlan(t, "hold", [t.agent.position], other.agent.id, `${other.agent.id} giving way`,
          other.plan?.facing !== undefined && t.agent.kind === "robot" ? t.agent.yaw : undefined);
        return;
      }
      if (!pinned && t.plan?.facing !== undefined && t.plan.waitFor?.startsWith("fx_")) return;
      // A robot can finish its sidestep short of the bay, or turn a
      // shoulder back into the aisle. The loaded carrier still has to
      // take the fitted bend, even if the grid finds a shorter way around.
      if (!pinned && t.agent.loadedTurnM && other.agent.kind === "robot" && other.plan?.state === "make-way" &&
          this.giveWay(other, t, "make-way", `clear ${t.agent.id}'s way`) && this.moving(other)) {
        handled.add(other.agent.id);
        this.setPlan(t, "hold", [t.agent.position], other.agent.id, `${other.agent.id} making way`);
        return;
      }
      if (!pinned && this.replan(t, `around ${other.agent.id}`, false)) return;
      const away = blocked?.away?.[other.agent.id];
      const back = pinned ? this.stepBack(t, other, away, Boolean(away)) : null;
      if (back) this.setPlan(t, "yield", back, other.agent.id, `step back from ${other.agent.id}`,
        this.holdStepFacing(t, back, away));
      else this.setPlan(t, "hold", [t.agent.position], other.agent.id, `waiting on ${other.agent.id}`);
      return;
    }
    if (!this.moving(other) || (pinned && otherPinned)) {
      if (this.givingWay(t)) {
        const away = blocked?.away?.[other.agent.id];
        if (pinned && away) {
          // Giving way to a third party while pinned against someone standing:
          // clear the measured contact first (holding heading, or letting the
          // stationary peer step clear) before resuming the corridor detour.
          const back = this.stepBack(t, other, away, true);
          const facing = back ? this.holdStepFacing(t, back, away) : undefined;
          if (back && facing !== undefined) {
            this.setPlan(t, "yield", back, other.agent.id, `step back from ${other.agent.id}`, facing);
            return;
          }
          if (!isProtected(other.agent) && !handled.has(other.agent.id) && this.separateWaitingPeer(t, other, away)) {
            this.setPlan(t, "hold", [t.agent.position], other.agent.id, `${other.agent.id} stepping clear`,
              t.agent.kind === "robot" ? t.agent.yaw : undefined);
            handled.add(other.agent.id);
            return;
          }
        }
        // Its way out runs into someone standing: find another, else wait.
        const w = this.tracks.get(t.plan!.waitFor!);
        const makeWay = t.plan!.state === "make-way";
        if (w && this.giveWay(t, w, makeWay ? "make-way" : "yield", makeWay ? `clear ${w.agent.id}'s way` : `oncoming ${w.agent.id}`)) return;
        this.setPlan(t, "hold", [t.agent.position], other.agent.id, `waiting on ${other.agent.id}`);
        return;
      }
      if (t.plan!.state === "queue") {
        if (pinned) {
          const away = blocked?.away?.[other.agent.id];
          const back = this.stepBack(t, other, away, Boolean(away));
          if (back) {
            this.setPlan(t, "yield", back, other.agent.id, `step back from ${other.agent.id}`,
              this.holdStepFacing(t, back, away));
            return;
          }
        }
        this.replan(t, `around ${other.agent.id}`);
        return;
      }
      // Standing still: route around them, unless that is much longer and they can make way. Pinned against them,
      // first step back until a turn in place clears them. Else they make way (unless at a task or giving way to
      // someone else), clearing our route and the circle we turn in; else wait for them.
      if (!pinned && t.goal) {
        const {firm, movable} = this.routeZones(t);
        const around = this.standable(t, t.goal, this.bodyZones(other))
          ? this.search(t, t.goal, firm.concat(movable), [])
          : null;
        // The traffic grid checks chassis clearance against fixtures.
        // When the pan would swing into steel, ask the idle peer to move
        // off the fitted aisle before attempting a turn around them.
        const radius = t.agent.loadedTurnM;
        // Nobody can ask what lies on the floor to move: with a load the tight way round has to do.
        const fits = !radius || other.agent.activity === "down" || around?.route.every((p, i, route) =>
          this.walk.clear(route[i - 1] ?? t.agent.position, p, {halfX: radius, halfY: radius}));
        if (around && fits && (!this.movable(other) || around.length <= pathLength(this.ahead(t)) + DETOUR_SLACK_M)) {
          // A peer can occupy the workcell's wide aisle while the original
          // traffic search still has a clear shortcut. Dispatch the new detour.
          // The workcell rebuilds a "go" route from the destination.
          // Keep the intermediate points around a parked robot too,
          // or an approaching walker aims straight through its legs.
          const hasBend = around.route.length > 1 && around.route.slice(0, -1).some(p =>
            Math.hypot(p[0] - t.agent.position[0], p[1] - t.agent.position[1]) > ARRIVE_M);
          const detour = Boolean(t.dispatchedRoute) ||
            t.plan?.state === "detour" ||
            (Boolean(t.agent.loadedTurnM) && hasBend) ||
            other.agent.activity === "down" && hasBend ||
            other.agent.activity === "idle" &&
            (t.agent.kind === "person" && other.agent.kind === "robot" && hasBend ||
              t.agent.kind === "robot" && (other.agent.kind === "person" ||
                t.agent.activity === "crossing" && !t.agent.carrying_kg && around.route.length > 1));
          this.setPlan(t, detour ? "detour" : "go", around.route, null, `around ${other.agent.id}`);
          return;
        }
      }
      if (pinned) {
        const away = blocked?.away?.[other.agent.id];
        const back = this.stepBack(t, other, away, Boolean(away));
        if (back) {
          // Keep heading on a measured contact step-back so turning does not sweep an arm or load into the peer.
          this.setPlan(t, "yield", back, other.agent.id, `step back from ${other.agent.id}`,
            this.holdStepFacing(t, back, away));
          return;
        }
        if (away && !isProtected(other.agent) && !handled.has(other.agent.id) &&
            this.separateWaitingPeer(t, other, away)) {
          handled.add(other.agent.id);
          this.setPlan(t, "hold", [t.agent.position], other.agent.id, `${other.agent.id} stepping clear`,
            t.agent.kind === "robot" || (t.agent.carrying_kg ?? 0) > 0 ? t.agent.yaw : undefined);
          return;
        }
      }
      if (this.movable(other)) {
        const turn = zone(t.agent.id, turnRadius(t.agent) + TRAFFIC_MARGIN_M, undefined, [t.agent.position]);
        if (this.giveWay(other, t, "make-way", `clear ${t.agent.id}'s way`, [turn])) {
          handled.add(other.agent.id);
          this.setPlan(t, "hold", [t.agent.position], other.agent.id, `${other.agent.id} making way`);
          return;
        }
        // Nowhere for it to go: route around it as if it were at a task, for a while.
        other.fixedUntil = this.time + MAKE_WAY_RETRY_S;
        if (t.goal && this.replan(t, `around ${other.agent.id}`, false)) return;
      }
      this.setPlan(t, "hold", [t.agent.position], other.agent.id, `waiting on ${other.agent.id}`);
      return;
    }
    // Both moving: the lower-ranked one gives way; if it cannot, the other does.
    // Never interrupt an active facing-held contact step-back with a corridor yield,
    // which would turn the limb back into contact and reset its stall timer.
    if (other.plan?.facing !== undefined && this.givingWay(other)) {
      this.setPlan(t, "hold", [t.agent.position], other.agent.id, `${other.agent.id} clearing contact`);
      return;
    }
    if (!pinned && t.plan?.facing !== undefined && this.givingWay(t) && !isProtected(other.agent)) {
      handled.add(other.agent.id);
      this.setPlan(other, "hold", [other.agent.position], t.agent.id, `${t.agent.id} clearing contact`);
      return;
    }
    const [winner, loser] = this.outranks(t, other) ? [t, other] : [other, t];
    handled.add(other.agent.id);
    const loserBlocked = blockers.get(loser.agent.id);
    const loserAway = loserBlocked && loserBlocked.fraction < 0.98 && loserBlocked.agents.includes(winner.agent.id)
      ? loserBlocked.away?.[winner.agent.id]
      : undefined;
    if (loserAway && (loser.plan?.facing === undefined || !this.givingWayTo(loser, winner))) {
      const fitted = Boolean(this.options.admitStaffRetreat) && loser.agent.kind === "person" && !(loser.agent.carrying_kg ?? 0);
      const back = this.stepBackWithArm(loser, winner, loserAway, true, fitted);
      const facing = back ? this.holdStepFacing(loser, back.route, loserAway) : undefined;
      if (back && facing !== undefined) {
        this.setPlan(loser, "yield", back.route, winner.agent.id, `step back from ${winner.agent.id}`, facing, back.braceArm);
        return;
      }
      if (fitted && !back && !isProtected(winner.agent)) {
        const winnerBlocked = blockers.get(winner.agent.id);
        const winnerAway = winnerBlocked?.away?.[loser.agent.id] ?? ([-loserAway[0], -loserAway[1]] as FloorPoint);
        const winnerBack = this.stepBack(winner, loser, winnerAway, true);
        const winnerFacing = winnerBack ? this.holdStepFacing(winner, winnerBack, winnerAway) : undefined;
        if (winnerBack && winnerFacing !== undefined) {
          this.setPlan(loser, "hold", [loser.agent.position], winner.agent.id, `${winner.agent.id} stepping clear`);
          this.setPlan(winner, "make-way", winnerBack, loser.agent.id, `separate from ${loser.agent.id}`, winnerFacing);
          return;
        }
      }
    }
    if (this.giveWay(loser, winner, "yield", `oncoming ${winner.agent.id}`)) return;
    if (this.giveWay(winner, loser, "yield", `${loser.agent.id} has no way out`)) return;
    this.setPlan(t, "blocked", [t.agent.position], other.agent.id, `no way past ${other.agent.id}`);
    this.setPlan(other, "blocked", [other.agent.position], t.agent.id, `no way past ${t.agent.id}`);
  }

  private stalled(
    t: Track,
    blocked: TrafficBlocker | undefined,
    handled: Set<string>,
    blockers: ReadonlyMap<string, TrafficBlocker>,
  ) {
    t.progressAt = this.time;
    t.progressLeft = pathLength(this.ahead(t));
    const by = blocked?.agents.map(id => this.tracks.get(id)).find((o): o is Track => Boolean(o) && !this.keepsPath(t, o));
    // The floor drive can come to rest before either hull contacts its peer. Use the
    // actual limiting body when the empty carrier has stopped making progress.
    const peer = t.agent.shieldPeer && this.tracks.get(t.agent.shieldPeer);
    if ((!blocked || blocked.fraction >= .98) && t.agent.kind === "robot" && t.agent.activity === "crossing" &&
        !t.agent.carrying_kg && peer && peer.agent.kind === "robot" && peer.agent.activity === "idle" &&
        !this.moving(peer) && this.movable(peer) && !handled.has(peer.agent.id)) {
      const dx = t.agent.position[0] - peer.agent.position[0], dy = t.agent.position[1] - peer.agent.position[1];
      const distance = Math.hypot(dx, dy);
      if (distance > 0 && this.separateWaitingPeer(t, peer, [dx / distance, dy / distance])) {
        this.setPlan(t, "hold", [t.agent.position], peer.agent.id, `${peer.agent.id} stepping clear`, t.agent.yaw);
        handled.add(t.agent.id);
        handled.add(peer.agent.id);
        return;
      }
    }
    const fixture = blocked?.bodyFixture, prior = t.plan!;
    if (!by && blocked && blocked.fraction < .02 && fixture?.toe && prior.state === "yield" &&
        prior.waitFor === fixture.id && prior.facing !== undefined &&
        !prior.reason.startsWith("turn toe clear of ") && prior.route.length === 1 &&
        this.turnToeClear(t, fixture, prior.route[0]!)) return;
    const wall = blocked?.cargoFixture;
    if (!by && wall && t.agent.activity === "crossing" && (t.agent.carrying_kg ?? 0) > 0 &&
        t.plan?.waitFor !== wall.id && this.backLoadOffFixture(t, wall)) return;
    if (by) {
      // A cook or robot backing out can be pinned between a colleague and a fixture.
      // If that colleague is waiting or idle, waiting longer cannot separate their
      // limbs. Let the waiting body step off the measured contact.
      const away = blocked?.away?.[by.agent.id];
      const holdingForUs = by.plan?.state === "hold" && by.plan.waitFor === t.agent.id;
      const queuedForUs = by.plan?.state === "queue" && by.plan.waitFor === t.agent.id;
      const parkedRobot = t.agent.kind === "person" && by.agent.kind === "robot" && by.agent.activity === "idle";
      const waitingRobot = t.agent.kind === "person" && by.agent.kind === "robot" && !this.moving(by) &&
        !(by.agent.carrying_kg ?? 0) && (by.plan?.state === "queue" || by.plan?.state === "hold");
      const parkedPerson = t.agent.kind === "robot" && by.agent.kind === "person" && !this.moving(by) &&
        (by.agent.activity === "idle" || queuedForUs);
      if (away && this.givingWayTo(t, by) && (holdingForUs || parkedRobot || waitingRobot || parkedPerson) &&
          !isProtected(by.agent) && !handled.has(by.agent.id) && this.separateWaitingPeer(t, by, away)) {
        this.setPlan(t, "hold", [t.agent.position], by.agent.id, `${by.agent.id} stepping clear`,
          t.agent.kind === "robot" || (t.agent.carrying_kg ?? 0) > 0 ? t.agent.yaw : undefined);
        handled.add(t.agent.id);
        handled.add(by.agent.id);
        return;
      }
      if (this.givingWayTo(by, t) && !this.moving(by) && !handled.has(by.agent.id)) {
        // It parked in our way after all: it steps off our corridor as it now runs.
        if (this.giveWay(by, t, by.plan!.state === "make-way" ? "make-way" : "yield", `still in ${t.agent.id}'s way`)) {
          handled.add(t.agent.id);
          handled.add(by.agent.id);
          return;
        }
      }
      if (this.givingWayTo(t, by) && this.moving(by) && !handled.has(by.agent.id)) {
        // Its way out is shut by the one it gives way to: they swap.
        if (this.giveWay(by, t, "yield", `${t.agent.id} cannot get clear`)) {
          handled.add(t.agent.id);
          handled.add(by.agent.id);
          this.clearToRest(t, `${by.agent.id} gives way`);
          return;
        }
      }
      this.resolve(t, by, handled, blocked, blockers);
      return;
    }
    if (this.givingWay(t)) {
      // Stuck stepping aside (a turn or a step the room does not allow): another way out, else it stays put and is
      // not asked to make way again for a while.
      const w = this.tracks.get(t.plan!.waitFor!);
      const revision = t.revision;
      const makeWay = t.plan!.state === "make-way";
      if (w && this.giveWay(t, w, makeWay ? "make-way" : "yield", makeWay ? `clear ${w.agent.id}'s way` : `oncoming ${w.agent.id}`) && t.revision !== revision) return;
      t.fixedUntil = this.time + MAX_WAIT_S;
      this.setPlan(t, "hold", [t.agent.position], w?.agent.id ?? null, "cannot get clear");
      return;
    }
    // Stopped by no one: plan afresh around everyone as now observed.
    this.replan(t, "stalled", false);
  }

  private backLoadOffFixture(t: Track, wall: NonNullable<TrafficBlocker["cargoFixture"]>) {
    return this.backOffFixture(t, wall, `back load off ${wall.id}`);
  }

  private turnToeClear(t: Track, fixture: NonNullable<TrafficBlocker["bodyFixture"]>, [ex, ey]: FloorPoint) {
    if (!fixture.toe || t.agent.kind !== "robot" || t.agent.activity !== "crossing" || t.agent.carrying_kg) return false;
    // Rotation must open the gap both at the start and at the end of the turn.
    const [x, y] = t.agent.position;
    const facing = Math.atan2(ey - y, ex - x);
    const rx = fixture.toe[0] - x, ry = fixture.toe[1] - y, [nx, ny] = fixture.away;
    const angle = facing - t.agent.yaw;
    const turning = (rx * ny - ry * nx) * Math.sin(angle);
    const opening = turning + (rx * nx + ry * ny) * (Math.cos(angle) - 1);
    const step: FloorPoint = [(x + ex) / 2, (y + ey) / 2];
    if (!(turning > 0 && opening > 0) || !this.standable(t, step, this.zonesFor(t).concat(this.yieldZones()))) return false;
    this.setPlan(t, "yield", [step], fixture.id, `turn toe clear of ${fixture.id}`, facing);
    return true;
  }

  private backOffFixture(t: Track, wall: NonNullable<TrafficBlocker["bodyFixture"]>, reason: string) {
    const from = t.agent.position, hard = this.zonesFor(t).concat(this.yieldZones());
    const extent = Math.min(BACKSTEP_M, turnRadius(t.agent)), normal = Math.atan2(wall.away[1], wall.away[0]);
    const fromInsideMargin = t.agent.kind === "person" && !this.walk.clear(from, from);
    const admit = t.agent.kind === "person" && !(t.agent.carrying_kg ?? 0) ? this.options.admitStaffRetreat : undefined;
    const clearanceOf = (p: FloorPoint) => {
      let best = Infinity;
      for (const pt of this.movedFootprint(t, p)) best = Math.min(best, minClearance(pt, hard, 0));
      return best;
    };
    const startClearance = clearanceOf(from);
    const tryCandidate = (dx: number, dy: number, distance: number, allowOpeningPeer: boolean, requireAdmit: boolean) => {
      const q: FloorPoint = [from[0] + dx * distance, from[1] + dy * distance];
      const arrivedFloor: FloorPoint = [q[0] - dx * SEPARATION_DOCK_M, q[1] - dy * SEPARATION_DOCK_M];
      const floorClear = this.walk.clear(from, q) ||
        (fromInsideMargin && this.walk.clear(q, q) && this.walk.clear(arrivedFloor, q) &&
          this.walk.clear(from, q, {halfX: 0.05, halfY: 0.05}));
      if (!floorClear) return false;
      const peerClear = this.footprintClear(t, q, hard) ||
        (allowOpeningPeer && startClearance < 0 && clearanceOf(q) >= startClearance + 0.02);
      if (!peerClear) return false;
      if (requireAdmit && (!admit || !admit(t.agent.id, wall.id, q, t.agent.yaw, wall.arm))) return false;
      // At a post, a full sidestep can lose the toe contact but strand the robot
      // facing the table. Bevels and casters still get the straight step first.
      if (wall.toeOnSide && this.turnToeClear(t, wall, q)) return true;
      this.setPlan(t, "yield", [q], wall.id, reason, t.agent.yaw, wall.arm);
      return true;
    };
    const normalAngles = [0, Math.PI / 6, -Math.PI / 6, Math.PI / 3, -Math.PI / 3, 5 * Math.PI / 12, -5 * Math.PI / 12];
    const wideAngles = [Math.PI / 2, -Math.PI / 2, 2 * Math.PI / 3, -2 * Math.PI / 3, 5 * Math.PI / 6, -5 * Math.PI / 6, Math.PI];
    // The normal opens the gap fastest. If a neighbor occupies that floor,
    // try oblique steps that still open the gap while holding the current facing.
    for (const angle of normalAngles) {
      const dx = Math.cos(normal + angle), dy = Math.sin(normal + angle);
      for (const scale of [1, .75, .5, .35, .25]) {
        const distance = extent * scale;
        if (distance * Math.cos(angle) < 2 * SEPARATION_DOCK_M) break;
        if (tryCandidate(dx, dy, distance, false, Boolean(admit && wall.arm))) return true;
      }
    }
    // A protruding knob or corner can report a tangential normal pointing into the fixture
    // or an adjacent peer. When the 3D swept retreat verifies clearance, allow wider escape directions.
    if (admit) {
      for (const angle of wideAngles) {
        const dx = Math.cos(normal + angle), dy = Math.sin(normal + angle);
        for (const scale of [1, .75, .5, .35, .25]) {
          const distance = extent * scale;
          if (distance < 2 * SEPARATION_DOCK_M) break;
          if (tryCandidate(dx, dy, distance, false, true)) return true;
        }
      }
      if (startClearance < 0) {
        for (const angle of [...normalAngles, ...wideAngles]) {
          const dx = Math.cos(normal + angle), dy = Math.sin(normal + angle);
          for (const scale of [1, .75, .5, .35, .25]) {
            const distance = extent * scale;
            if (distance < 2 * SEPARATION_DOCK_M) break;
            if (tryCandidate(dx, dy, distance, true, true)) return true;
          }
        }
      }
    }
    return false;
  }

  private clearToRest(t: Track, reason: string, settle = true) {
    if (!this.replan(t, reason, settle) && !t.goal) {
      this.setPlan(t, "go", [t.agent.position], null, reason);
    }
  }

  private release(t: Track) {
    const plan = t.plan!;
    const w = plan.waitFor ? this.tracks.get(plan.waitFor) : undefined;
    const expired = this.time - t.since > MAX_WAIT_S;
    if (plan.state === "yield" || plan.state === "make-way") {
      // Until the one given way to has passed or stopped (not merely paused to let this one clear).
      // An idle worker queueing on this spot needs this agent to leave rather than remain parked beside it.
      // One who still finds no route once this agent stands in its bay is kept out by the bay itself: staying there
      // until they have passed would hold both to the time limit.
      const shutOut = w?.plan?.state === "hold" && w.noRoute && !this.moving(t);
      const pausedForUs = w?.plan?.waitFor === t.agent.id && !shutOut &&
        (w.plan.state === "hold" || (w.plan.state === "queue" && w.agent.activity !== "idle"));
      if (!expired && w && (pausedForUs || (this.moving(w) && this.corridorCrosses(w, t)))) return;
      this.clearToRest(t, w ? `${w.agent.id} passed` : "clear");
      return;
    }
    // Waiting on someone stepping aside or clearing a contact: until they are clear.
    if (plan.state === "hold" && !expired && w &&
        (this.waitingForSeparation(w.agent.id) ||
          ((this.givingWayTo(w, t) || (w.plan?.facing !== undefined && this.givingWay(w))) && this.moving(w)))) return;
    // Queueing behind someone who gave way to this agent and then stopped on its goal (a detour that ended at their
    // own bay beside our stand): a giver counts as firm, so waiting longer cannot clear the goal. It makes way.
    if (plan.state === "queue" && w && t.goal && this.givingWayTo(w, t) && !this.moving(w) &&
        this.occupant(t, t.goal, this.routeZones(t).firm) === w.agent.id) {
      const stand = zone(t.agent.id, TRAFFIC_MARGIN_M, convexHull(this.movedFootprint(t, t.goal)));
      if (this.giveWay(w, t, "make-way", `clear ${t.agent.id}'s goal`, [stand])) return;
    }
    // Queueing: until the goal is clear to stand on.
    if (plan.state === "queue" && !expired && t.goal && !this.standable(t, t.goal, this.routeZones(t).firm)) return;
    this.clearToRest(t, plan.state === "queue" ? "station free" : "way clear", true);
  }

  /**
   * A short way out of contact with `other`, until a turn in place clears it: straight along the contacts' away
   * direction when the floor allows (a sideways step slides along the contact, which the contacts layer refuses), else
   * the nearest such point. At most BACKSTEP_M for a person, who walks it facing as they stand.
   */
  private stepBack(t: Track, other: Track, away: FloorPoint | undefined, short = false, fitted = false): FloorPoint[] | null {
    return this.stepBackWithArm(t, other, away, short, fitted)?.route ?? null;
  }

  private stepBackWithArm(
    t: Track,
    other: Track,
    away: FloorPoint | undefined,
    short = false,
    fitted = false,
  ): { route: FloorPoint[]; braceArm?: "L" | "R" } | null {
    if (this.keepsPath(t, other)) return null;
    const p = t.agent.position;
    const need = turnRadius(t.agent) + TRAFFIC_MARGIN_M;
    const limit = t.agent.kind === "person" || short ? BACKSTEP_M : ESCAPE_SEARCH_M;
    const parked = this.yieldZones();
    const others = this.zonesFor(t, other.agent.id).concat(parked);
    const checkRetreat = fitted && short && t.agent.kind === "person" && !(t.agent.carrying_kg ?? 0)
      ? this.options.admitStaffRetreat : undefined;
    const fromInsideMargin = Boolean(checkRetreat) && !this.walk.clear(p, p);
    const admit = (q: FloorPoint, dx: number, dy: number, braceArm?: "L" | "R") => {
      const arrivedFloor: FloorPoint = [q[0] - dx * SEPARATION_DOCK_M, q[1] - dy * SEPARATION_DOCK_M];
      const floorClear = this.walk.clear(p, q) ||
        (fromInsideMargin && this.walk.clear(q, q) && this.walk.clear(arrivedFloor, q) &&
          this.walk.clear(p, q, {halfX: 0.05, halfY: 0.05}));
      return floorClear && this.footprintClear(t, q, others) &&
        (!checkRetreat || checkRetreat(t.agent.id, other.agent.id, q, t.agent.yaw, braceArm));
    };
    if (away) {
      const now = hullDistance(p, other.agent.footprint);
      // A robot counts as there within its stop radius: aim that much further, so it really covers the distance.
      const overshoot = t.agent.kind === "robot" ? stopRadius(t.agent) : 0;
      const d = Math.min(limit, Math.max(1.5 * ARRIVE_M, need - now + this.cell) + overshoot);
      // A nearby table can exclude the full retreat yet leave room to take the
      // touching hand off the cook. Preserve the measured normal before trying
      // a grid detour whose first segment may skim that same torso.
      const minimum = short ? 2 * SEPARATION_DOCK_M : d;
      const angles = short
        ? (checkRetreat
          ? [0, Math.PI / 12, -Math.PI / 12, Math.PI / 6, -Math.PI / 6, Math.PI / 4, -Math.PI / 4,
             Math.PI / 3, -Math.PI / 3, 5 * Math.PI / 12, -5 * Math.PI / 12]
          : [0, Math.PI / 6, -Math.PI / 6, Math.PI / 3, -Math.PI / 3, 5 * Math.PI / 12, -5 * Math.PI / 12])
        : [0];
      const wideAngles = checkRetreat
        ? [Math.PI / 2, -Math.PI / 2, 7 * Math.PI / 12, -7 * Math.PI / 12, 2 * Math.PI / 3, -2 * Math.PI / 3,
           3 * Math.PI / 4, -3 * Math.PI / 4, 5 * Math.PI / 6, -5 * Math.PI / 6, Math.PI]
        : [];
      const normal = Math.atan2(away[1], away[0]);
      const distances: number[] = [];
      for (let distance = d; distance >= minimum; distance /= 2) distances.push(distance);
      if (checkRetreat && d > 0.35 + 1e-6 && 0.35 >= minimum && distances.every(v => Math.abs(v - 0.35) > 1e-3)) {
        distances.push(0.35);
        distances.sort((a, b) => b - a);
      }
      const leftSide = -Math.sin(t.agent.yaw) * (other.agent.position[0] - p[0]) +
        Math.cos(t.agent.yaw) * (other.agent.position[1] - p[1]) >= 0;
      const armModes: Array<undefined | "L" | "R"> = checkRetreat
        ? (leftSide ? [undefined, "L", "R"] : [undefined, "R", "L"])
        : [undefined];
      for (const braceArm of armModes) {
        for (const angle of angles) {
          const c = Math.cos(angle);
          const dx = Math.cos(normal + angle), dy = Math.sin(normal + angle);
          for (const distance of distances) {
            if (distance * c < minimum) continue;
            const q: FloorPoint = [p[0] + dx * distance, p[1] + dy * distance];
            if (admit(q, dx, dy, braceArm)) return braceArm ? { route: [q], braceArm } : { route: [q] };
          }
        }
      }
      // When the normal cone is blocked by a range or fixture, try wider escape directions
      // strictly gated by the full 3D swept retreat check.
      for (const braceArm of armModes) {
        for (const angle of wideAngles) {
          const dx = Math.cos(normal + angle), dy = Math.sin(normal + angle);
          for (const distance of distances) {
            if (distance < minimum) continue;
            const q: FloorPoint = [p[0] + dx * distance, p[1] + dy * distance];
            if (admit(q, dx, dy, braceArm)) return braceArm ? { route: [q], braceArm } : { route: [q] };
          }
        }
      }
      if (checkRetreat) return null;
    }
    const turnClear = zone(other.agent.id, need, other.agent.footprint);
    const back = this.escape(t, [], this.zonesFor(t).concat(parked), undefined, [turnClear]);
    if (!back || pathLength([p, ...back]) <= 1.5 * ARRIVE_M) return null;
    return { route: truncate([p, ...back], limit).slice(1) };
  }

  /** Hold current yaw for people and for single-step robot retreats that open the measured contact normal. */
  private holdStepFacing(t: Track, route: FloorPoint[], away: FloorPoint | undefined): number | undefined {
    if (t.agent.kind === "person") return t.agent.yaw;
    if (!away || route.length !== 1) return undefined;
    const dx = route[0]![0] - t.agent.position[0], dy = route[0]![1] - t.agent.position[1];
    return dx * away[0] + dy * away[1] > 0 ? t.agent.yaw : undefined;
  }

  /** Step the waiting body off the measured contact, keeping its current facing. */
  private separateWaitingPeer(t: Track, peer: Track, away: FloorPoint) {
    const checkFitted = Boolean(this.options.admitStaffRetreat) &&
      peer.agent.kind === "person" && !(peer.agent.carrying_kg ?? 0);
    const back = checkFitted
      ? this.stepBackWithArm(peer, t, [-away[0], -away[1]], true, true)
      : this.stepBackWithArm(peer, t, [-away[0], -away[1]], true);
    if (!back) return false;
    this.setPlan(peer, "make-way", back.route, t.agent.id, `separate from ${t.agent.id}`, peer.agent.yaw, back.braceArm);
    return true;
  }

  /** A commanded robot retreat may be pinned at a table corner. If the actual
   * contact persists without chassis progress, let the cook back off along
   * their side of that normal, with the parked robot holding its pose. */
  private retreatFromStalledRobot(cook: Track, blockers: ReadonlyMap<string, TrafficBlocker>) {
    const peerId = cook.plan?.waitFor, robot = peerId ? this.tracks.get(peerId) : undefined;
    const blocked = blockers.get(cook.agent.id), robotBlock = peerId ? blockers.get(peerId) : undefined;
    const cookAway = peerId && blocked && blocked.fraction < .98 ? blocked.away?.[peerId] : undefined;
    const robotAway = robotBlock && robotBlock.fraction < .98 ? robotBlock.away?.[cook.agent.id] : undefined;
    const away: FloorPoint | undefined = cookAway ?? (robotAway ? [-robotAway[0], -robotAway[1]] : undefined);
    // Two mutually yielding actors may both lose their entire step. Give the
    // cook a single outward route only when the unladen robot is actually stopped.
    const bothStopped = cook.plan?.state === "yield" && robot?.plan?.state === "yield" &&
      robot.speed === 0 && !robot.agent.carrying_kg && blocked?.fraction === 0 &&
      robotBlock?.fraction === 0 && robotBlock.agents.includes(cook.agent.id);
    // An idle unladen robot already holding for a cook whose facing-held retreat
    // is still pinned against it needs a fitted make-way step while the robot
    // keeps its stationary encoders.
    const heldRobotPinned = robot?.plan?.state === "hold" && robot.plan.waitFor === cook.agent.id &&
      robot.speed === 0 && !robot.agent.carrying_kg && Boolean(cookAway) &&
      (cook.plan?.state === "yield" ||
        (cook.plan?.state === "make-way" && this.time - cook.progressAt >= TRAFFIC_STALL_S));
    const holdingForStalledRobot = cook.plan?.state === "hold" && Boolean(robot) &&
      this.givingWayTo(robot!, cook) && !robot!.agent.carrying_kg && Boolean(cookAway || robotAway);
    if (cook.agent.kind !== "person" || cook.agent.activity !== "crossing" ||
        (!holdingForStalledRobot && !bothStopped && !heldRobotPinned) ||
        !robot || robot.agent.kind !== "robot" || robot.agent.activity !== "idle" || !away) {
      cook.blockedYield = undefined;
      return;
    }
    const [x,y] = robot.agent.position, last = cook.blockedYield;
    if (!bothStopped && !heldRobotPinned) {
      if (!last || last.peer !== robot.agent.id || Math.hypot(x-last.at[0], y-last.at[1]) > STALL_PROGRESS_M) {
        cook.blockedYield = {peer: robot.agent.id, at: [x,y], since: this.time};
        return;
      }
      if (this.time - last.since < TRAFFIC_STALL_S) return;
    }
    const prevRev = cook.revision;
    const back = this.stepBackWithArm(cook, robot, away, true, true);
    if (!back) return;
    if (heldRobotPinned && cook.plan?.state === "make-way" && cook.plan.route.length === 1 && back.route.length === 1 &&
        cook.plan.braceArm === back.braceArm &&
        Math.hypot(back.route[0]![0] - cook.plan.route[0]![0], back.route[0]![1] - cook.plan.route[0]![1]) < ARRIVE_M) {
      return;
    }
    this.setPlan(cook, "make-way", back.route, robot.agent.id, `back off stopped ${robot.agent.id}`, cook.agent.yaw, back.braceArm);
    if (heldRobotPinned && cook.revision === prevRev) return;
    this.setPlan(robot, "hold", [robot.agent.position], cook.agent.id, `wait for ${cook.agent.id} to separate`, robot.agent.yaw);
    cook.blockedYield = undefined;
    return robot;
  }

  /** Keep the carrier stationary until its neighbour has completed the short, facing-held step away. */
  waitingForSeparation(id: string): boolean {
    const carrier = this.tracks.get(id);
    if (!carrier || carrier.agent.activity !== "withdrawing" && !workingCook(carrier.agent) &&
        carrier.plan?.state !== "hold" && !(carrier.agent.kind === "person" && !this.moving(carrier))) return false;
    for (const peer of this.tracks.values()) {
      if ((peer.plan?.state === "make-way" || peer.plan?.state === "yield") && peer.plan.waitFor === id &&
          peer.plan.facing !== undefined && this.moving(peer)) return true;
    }
    return false;
  }

  /** Does the way ahead of `t` lead against `away` (into whoever it is in contact with)? */
  private headsInto(t: Track, away: FloorPoint) {
    const p = t.agent.position;
    const next = this.ahead(t).slice(1).find(q => Math.hypot(q[0] - p[0], q[1] - p[1]) > this.cell);
    return next !== undefined && (next[0] - p[0]) * away[0] + (next[1] - p[1]) * away[1] < 0;
  }

  /** Does `w`'s remaining corridor cross the way `t` would walk to its goal? */
  private corridorCrosses(w: Track, t: Track) {
    if (!t.goal) return false;
    const corridor = zone(w.agent.id, turnRadius(w.agent) + TRAFFIC_MARGIN_M, undefined, this.ahead(w));
    const {firm, movable} = this.routeZones(t, w.agent.id);
    const route = this.search(t, t.goal, firm, movable);
    if (!route) return true;
    const r = halfWidth(t.agent);
    for (const {p} of samples([t.agent.position, ...route.route], this.cell, NARROW_SCAN_M + LOOKAHEAD_M)) {
      if (clearance(p, corridor, r) < 0) return true;
    }
    return false;
  }

  /** The floor `w` will sweep: its remaining route (or where it stands) grown by its turn radius, the clearance it routes with. */
  private corridorOf(w: Track): Zone {
    return zone(w.agent.id, turnRadius(w.agent) + TRAFFIC_MARGIN_M, undefined, this.moving(w) ? this.ahead(w) : [w.agent.position]);
  }

  /** A parking request can arrive between the last withdrawal observation
   * and the next idle one. Leave a loaded robot on its final dock step in
   * place, even if its hold was just released to finish that step. */
  private finishingDelivery(carrier: Track, peer: Track) {
    const {agent, goal} = carrier;
    return (peer.agent.activity === "idle" || peer.agent.activity === "withdrawing" && !peer.agent.carrying_kg) &&
      agent.kind === "robot" && (agent.carrying_kg ?? 0) > 0 && goal !== null &&
      Math.hypot(agent.position[0] - goal[0], agent.position[1] - goal[1]) <= stopRadius(agent);
  }

  /** `t` gives way to `w`: detour to its goal off `w`'s corridor, or step off it (and any `extra` zone) and wait. */
  private giveWay(t: Track, w: Track, state: "yield" | "make-way", reason: string, extra: Zone[] = []): boolean {
    if (isProtected(t.agent) || this.keepsPath(t, w) || this.finishingDelivery(t, w)) return false;
    const corridor = this.corridorOf(w);
    // Already giving way to someone else: stay off their corridor too, and no detour home yet.
    const first = this.givingWay(t) && t.plan!.waitFor !== w.agent.id ? this.tracks.get(t.plan!.waitFor!) : undefined;
    if (first && this.moving(first)) extra = [...extra, this.corridorOf(first)];
    const parked = this.yieldZones();
    const hard = this.zonesFor(t).concat(parked);
    const avoid = [corridor, ...extra];
    let escape = this.escape(t, avoid, hard);
    // An idle cook may stop short on a facing-held sidestep. Prefer a
    // nearby bay that clears the turn at that tolerance. A fresh search
    // from the cook can send them across the aisle into the next transfer.
    if (escape && state === "make-way" && t.agent.kind === "person" && t.agent.activity === "idle" &&
        w.agent.kind === "robot" && extra.length && pathLength([t.agent.position, ...escape]) <= BACKSTEP_M) {
      const bay = escape.at(-1)!;
      const margin = Math.min(STAFF_SEPARATION_ARRIVE_M, stopRadius(t.agent));
      const buffered = avoid.map(z => zone(z.owner, z.inflate + margin, z.hull, z.path));
      if (margin > 0 && !this.footprintClear(t, bay, buffered)) {
        const next = this.escape(t, buffered, hard, bay);
        if (next && pathLength([t.agent.position, ...next]) <= BACKSTEP_M) escape = next;
      }
    }
    let detour: {route: FloorPoint[]; length: number} | null = null;
    if (state === "yield" && t.goal && !first) {
      // A detour enters the corridor at most to leave it.
      const {firm, movable} = this.routeZones(t, w.agent.id);
      const d = this.search(t, t.goal, firm.concat(movable, parked), [corridor]);
      // ... and does not wander off: at most DETOUR_FACTOR times the straight distance plus DETOUR_EXTRA_M.
      const cap = DETOUR_FACTOR * Math.hypot(t.goal[0] - t.agent.position[0], t.goal[1] - t.agent.position[1]) + DETOUR_EXTRA_M;
      if (d && d.length <= cap && d.inCorridor <= 2 * this.cell + this.exitLength(t, corridor, hard)) detour = d;
    }
    if (!escape && !detour) return false;
    const after = escape ? escape[escape.length - 1]! : t.agent.position;
    const waitCost = escape
      ? pathLength([t.agent.position, ...escape]) + Math.min(pathLength(this.ahead(w)), 6) + (t.goal ? Math.hypot(t.goal[0] - after[0], t.goal[1] - after[1]) : 0)
      : Infinity;
    if (!this.givingWayTo(t, w)) t.debt++;
    if (detour && detour.length <= waitCost) {
      this.setPlan(t, "detour", detour.route, w.agent.id, `${reason}: detour`);
      return true;
    }
    // A person steps a short way aside without turning (a load swung round would sweep the others or the counters).
    const sidestep = t.agent.kind === "person" && pathLength([t.agent.position, ...escape!]) <= BACKSTEP_M;
    this.setPlan(t, state, escape!, w.agent.id, reason, sidestep ? t.agent.yaw : undefined);
    return true;
  }

  /** Walking distance from `t` out of a corridor it stands in (0 outside). */
  private exitLength(t: Track, corridor: Zone, hard: Zone[]) {
    if (this.footprintClear(t, t.agent.position, [corridor])) return 0;
    const out = this.escape(t, [corridor], hard);
    return out ? pathLength([t.agent.position, ...out]) + this.cell : Infinity;
  }

  /**
   * Replan `t` to its goal. A goal where `t`'s footprint would not clear someone at a task (or giving way) is queued
   * for; anyone else standing there is asked to make way. The route leads around those standing, through someone who
   * can make way only when going around costs more. Without `settle`, false (and no change) when the goal is busy or
   * unreachable.
   */
  private replan(t: Track, reason: string, settle = true): boolean {
    if (!t.goal) return false;
    const {firm, movable} = this.routeZones(t);
    if (!this.standable(t, t.goal, firm)) {
      if (!settle) return false;
      this.queue(t, this.occupant(t, t.goal, firm));
      return true;
    }
    const onGoal = this.standable(t, t.goal, movable) ? undefined : this.tracks.get(this.occupant(t, t.goal, movable) ?? "");
    const found = this.search(t, t.goal, firm, movable);
    if (!found || (onGoal && !settle)) {
      if (!settle) return false;
      const keep = t.plan?.waitFor && this.tracks.has(t.plan.waitFor) ? t.plan.waitFor : null;
      this.setPlan(t, "hold", [t.agent.position], keep, "no route");
      t.noRoute = true;
      return true;
    }
    const downZones = firm.filter(z => this.tracks.get(z.owner)?.agent.activity === "down");
    let avoidsDown = false;
    if (downZones.length && found.route.length > 1) {
      const bare = this.walk.route(t.agent.position, t.goal);
      if (bare.length) {
        const r = halfWidth(t.agent);
        for (const {p} of samples([t.agent.position, ...bare], this.cell, Infinity)) {
          if (minClearance(p, downZones, r) < 0) {
            avoidsDown = true;
            break;
          }
        }
      }
    }
    this.setPlan(t, avoidsDown ? "detour" : "go", found.route, null, reason);
    if (onGoal) {
      // Someone idle or waiting stands where `t` will: they make way, clear of `t`'s route and its stand.
      const stand = zone(t.agent.id, TRAFFIC_MARGIN_M, convexHull(this.movedFootprint(t, t.goal)));
      if (!this.givingWayTo(onGoal, t) && !this.giveWay(onGoal, t, "make-way", `clear ${t.agent.id}'s goal`, [stand])) {
        onGoal.fixedUntil = this.time + MAKE_WAY_RETRY_S;
        this.queue(t, onGoal.agent.id);
      }
    }
    return true;
  }

  private queue(t: Track, occupant: string | null) {
    // A cook stepping out of a loaded carrier's way can stop on the
    // destination. Queue in place while they clear it. Sending the
    // carrier to another waiting spot starts and stops it under load.
    const peer = occupant && this.tracks.get(occupant);
    if (peer && t.plan?.state === "hold" && t.plan.waitFor === occupant &&
        t.agent.kind === "robot" && (t.agent.carrying_kg ?? 0) > 0 && this.givingWayTo(peer, t)) {
      this.setPlan(t, "queue", [t.agent.position], occupant, `${occupant} at the goal`);
      return;
    }
    const at = this.escape(t, [], this.zonesFor(t).concat(this.yieldZones()), t.goal!);
    this.setPlan(t, "queue", at ?? [t.agent.position], occupant, occupant ? `${occupant} at the goal` : "goal occupied");
  }

  private setPlan(t: Track, state: TrafficState, route: FloorPoint[], waitFor: string | null, reason: string, facing?: number, braceArm?: "L" | "R") {
    // A cook who keeps their path never holds, queues or yields for a robot.
    if (waitFor && this.keepsPath(t, this.tracks.get(waitFor))) return;
    const prev = t.plan;
    // Standing in place is the same plan however the body sways.
    const standing = state === "hold" || state === "blocked";
    const tolerance = standing ? 0.05 : 1e-9;
    const sameFacing = prev?.facing === facing ||
      (standing && prev?.facing !== undefined && facing !== undefined &&
        Math.abs(Math.atan2(Math.sin(prev.facing - facing), Math.cos(prev.facing - facing))) < 0.05);
    const same = prev && prev.state === state && prev.waitFor === waitFor && sameFacing && prev.braceArm === braceArm && prev.route.length === route.length &&
      prev.route.every((p, i) => Math.hypot(p[0] - route[i]![0], p[1] - route[i]![1]) < tolerance);
    if (same) return;
    t.noRoute = false;
    t.revision++;
    t.since = this.time;
    t.checked = this.time;
    t.progressAt = this.time;
    t.progressLeft = Infinity;
    t.bestGoalDistance = undefined;
    t.cursor = 0;
    t.dispatchedRoute = undefined;
    t.plan = {id: t.agent.id, state, route: route.map(p => [p[0], p[1]] as FloorPoint), goal: t.goal ?? t.agent.position,
      goalYaw: t.goalYaw, waitFor, facing, ...(braceArm ? {braceArm} : {}), reason, revision: t.revision};
    this.events.push({t: this.time, id: t.agent.id, state, waitFor, reason, revision: t.revision, at: [t.agent.position[0], t.agent.position[1]]});
  }

  private yieldZones(): Zone[] {
    return (this.options.yieldObstacles?.() ?? []).map(({id, footprint}) => zone(id, TRAFFIC_MARGIN_M, footprint));
  }

  /** Everyone else as obstacles for `t`: their footprints, and around those at a task their reach. */
  private zonesFor(t: Track, except?: string): Zone[] {
    const out: Zone[] = [];
    for (const o of this.tracks.values()) {
      if (o === t || o.agent.id === except || !o.agent.footprint.length) continue;
      out.push(...this.bodyZones(o));
    }
    return out;
  }

  /**
   * Obstacles for a route to a goal. Moving traffic is left out (the sweep meets it and one gives way). Of those
   * standing, agents at a task or giving way are `firm`; a route may lead through the rest (`movable`: idle, waiting,
   * arrived) at MOVABLE_COST, and they are asked to make way when it does.
   */
  private routeZones(t: Track, except?: string): {firm: Zone[]; movable: Zone[]} {
    const firm: Zone[] = [], movable: Zone[] = [];
    for (const o of this.tracks.values()) {
      if (o === t || o.agent.id === except || !o.agent.footprint.length || this.moving(o) || this.keepsPath(t, o)) continue;
      // Returning to a parking bay must not send a loaded carrier off its
      // aisle while it holds for someone else to clear the route.
      if (this.movable(o) && !(t.agent.activity === "idle" && o.agent.loadedTurnM) && !this.finishingDelivery(o, t)) {
        for (const z of this.bodyZones(o)) movable.push({...z, cost: MOVABLE_COST});
      } else firm.push(...this.bodyZones(o));
    }
    return {firm, movable};
  }
  private movable(o: Track) {
    return !isProtected(o.agent) && !this.givingWay(o) && !this.waitingForSeparation(o.agent.id) && this.time >= o.fixedUntil;
  }

  /** `t`'s footprint moved to stand at `p` (same facing). */
  private movedFootprint(t: Track, p: FloorPoint): FloorPoint[] {
    if (!t.agent.footprint.length) return [p];
    const dx = p[0] - t.agent.position[0], dy = p[1] - t.agent.position[1];
    return boundary(t.agent.footprint.map(q => [q[0] + dx, q[1] + dy] as FloorPoint));
  }
  private footprintClear(t: Track, p: FloorPoint, zones: Zone[]) {
    for (const q of this.movedFootprint(t, p)) if (minClearance(q, zones, 0) < 0) return false;
    return true;
  }
  /** Can `t` stand at `p`: on open floor, its footprint clear of everyone else. */
  private standable(t: Track, p: FloorPoint, hard: Zone[]) {
    if (!this.walk.clear(p, p)) return false;
    if (minClearance(p, hard, 0) < 0) return false;
    if (!this.footprintClear(t, p, hard)) return false;
    // A footprint can enclose a small zone without a boundary point inside it.
    const moved = convexHull(this.movedFootprint(t, p));
    for (const z of hard) if (z.hull && z.hull.some(q => hullDistance(q, moved) < z.inflate)) return false;
    return true;
  }
  private occupant(t: Track, p: FloorPoint, hard: Zone[]) {
    const moved = this.movedFootprint(t, p);
    const hull = convexHull(moved);
    let best: string | null = null;
    let worst = 0;
    for (const z of hard) {
      let c = Math.min(clearance(p, z), ...moved.map(q => clearance(q, z)));
      if (z.hull) for (const q of z.hull) c = Math.min(c, hullDistance(q, hull) - z.inflate);
      if (c < worst) { worst = c; best = z.owner; }
    }
    return best;
  }

  /* ---------- Search ---------- */

  /**
   * A* on the grid from `t`'s position to `goal`, with `t`'s half-width clear of `hard` zones; cells inside `soft`
   * zones cost CORRIDOR_COST times their length. The result is string-pulled with the walk map's clearance and never
   * shortcuts into a soft zone. `t` may walk out of a zone it already stands in, and out of a fixture's margin once
   * `mayLeaveMargin` says so.
   */
  private search(t: Track, goal: FloorPoint, hard: Zone[], soft: Zone[]) {
    const at = t.agent.position;
    const route = this.mayLeaveMargin(t.agent.id) && !this.walk.clear(at, at) ? this.walk.routeOffMargin(at, q => this.searchFrom(q, t, goal, hard, soft) ?? [])
      : this.searchFrom(at, t, goal, hard, soft);
    if (!route?.length) return null;
    const r = turnRadius(t.agent);
    let inCorridor = 0;
    if (soft.length) for (const {p} of samples([at, ...route], this.cell, Infinity)) if (minClearance(p, soft, r) < 0) inCorridor += this.cell;
    return {route, length: pathLength([at, ...route]), inCorridor};
  }

  private searchFrom(start: FloorPoint, t: Track, goal: FloorPoint, hard: Zone[], soft: Zone[]) {
    const ends = this.goalCells(goal);
    if (!ends.size) return null;
    const r = turnRadius(t.agent);
    const result = this.dijkstra(start, hard, soft, r, i => ends.has(i), i => Math.hypot(this.center(i)[0] - goal[0], this.center(i)[1] - goal[1]), Infinity);
    if (!result || result.found < 0) return null;
    const raw: FloorPoint[] = [...result.pathTo(result.found).map(i => this.center(i)), goal];
    return this.pull(start, raw, hard, soft, r);
  }

  /**
   * Cells a route to `goal` may end in. A stance at a counter is often only just clear of it (the workcell steps out
   * until it is), so its own cell's centre can lie inside the counter's clearance: then the open cells nearby with a
   * clear straight line to it, the last step of the route.
   */
  private goalCells(goal: FloorPoint): Set<number> {
    const ends = new Set<number>();
    const g = this.index(goal);
    if (g < 0 || !this.walk.clear(goal, goal)) return ends;
    if (this.open[g] && this.walk.clear(this.center(g), goal)) return ends.add(g);
    const c0 = g % this.cols, r0 = Math.floor(g / this.cols), k = Math.ceil(GOAL_APRON_M / this.cell);
    for (let dr = -k; dr <= k; dr++) for (let dc = -k; dc <= k; dc++) {
      const c = c0 + dc, r = r0 + dr;
      if (c < 0 || r < 0 || c >= this.cols || r >= this.rows) continue;
      const i = r * this.cols + c;
      const p = this.center(i);
      if (this.open[i] && Math.hypot(p[0] - goal[0], p[1] - goal[1]) <= GOAL_APRON_M && this.walk.clear(p, goal)) ends.add(i);
    }
    return ends;
  }

  /**
   * The shortest walk from `t` to where its footprint stands clear of `hard` and of every `avoid` zone, and its root
   * clear of every `rootAvoid` zone; off any single-file stretch when stepping off a corridor or queueing. With `near`
   * (queueing for a goal), the reachable such point nearest `near`.
   */
  private escape(t: Track, avoid: Zone[], hard: Zone[], near?: FloorPoint, rootAvoid: Zone[] = []): FloorPoint[] | null {
    const r = turnRadius(t.agent);
    // A robot stops up to its stop radius short of a path's end: the zones it steps off stay clear by that much more.
    const short = t.agent.kind === "robot" ? stopRadius(t.agent) : 0;
    if (short > 0) avoid = avoid.map(z => zone(z.owner, z.inflate + short, z.hull, z.path));
    const offNarrow = avoid.length > 0 || near !== undefined;
    // A robot can be sent on a new heading from a yielding bay. Its extremities
    // must clear the fixtures throughout that turn, including the docking tolerance.
    const turn = t.agent.kind === "robot" && avoid.length > 0 && !near
      ? {halfX: r + SEPARATION_DOCK_M, halfY: r + SEPARATION_DOCK_M} : undefined;
    const ok = (i: number) => {
      if (offNarrow && this.narrow[i]) return false;
      const p = this.center(i);
      if (turn && !this.walk.clear(p, p, turn)) return false;
      if (minClearance(p, avoid, 0) < 0 || minClearance(p, rootAvoid, 0) < 0) return false;
      return this.standable(t, p, hard) && this.footprintClear(t, p, avoid);
    };
    if (near) {
      const reach = this.dijkstra(t.agent.position, hard, [], r, () => false, () => 0, ESCAPE_SEARCH_M, true);
      if (!reach) return null;
      const candidates = reach.visited
        .map(i => ({i, d: Math.hypot(this.center(i)[0] - near[0], this.center(i)[1] - near[1])}))
        .filter(c => c.d <= QUEUE_RADIUS_M)
        .sort((a, b) => a.d - b.d || a.i - b.i);
      const best = candidates.find(c => ok(c.i));
      if (!best) return null;
      return this.pull(t.agent.position, reach.pathTo(best.i).map(i => this.center(i)), hard, [], r);
    }
    const here = this.index(t.agent.position);
    if (here >= 0 && !(offNarrow && this.narrow[here]) &&
      (!turn || this.walk.clear(t.agent.position, t.agent.position, turn)) &&
      minClearance(t.agent.position, avoid, 0) >= 0 && minClearance(t.agent.position, rootAvoid, 0) >= 0 &&
      this.standable(t, t.agent.position, hard) && this.footprintClear(t, t.agent.position, avoid)) {
      return [t.agent.position];
    }
    // Plain walking distance: the way out runs through the zones being left.
    let found = this.dijkstra(t.agent.position, hard, [], r, ok, () => 0, ESCAPE_SEARCH_M);
    if ((!found || found.found < 0) && !near && (avoid.length > 0 || rootAvoid.length > 0)) {
      // When a fallen body closes the short aisle, a long-chassis robot's nearest
      // turn-clear bay can lie just past ESCAPE_SEARCH_M around the prep tables.
      found = this.dijkstra(t.agent.position, hard, [], r, ok, () => 0, ESCAPE_FALLBACK_SEARCH_M);
    }
    if (!found || found.found < 0) return null;
    return this.pull(t.agent.position, found.pathTo(found.found).map(i => this.center(i)), hard, [], r);
  }

  private dijkstra(start: FloorPoint, hard: Zone[], soft: Zone[], extra: number, done: (i: number) => boolean, h: (i: number) => number, maxCost: number, collect = false) {
    const n = this.open.length;
    const blockedAt = new Int8Array(n).fill(-1);
    const softAt = new Float32Array(n).fill(-1);
    const startClear = Math.min(0, minClearance(start, hard, extra));
    const isBlocked = (i: number) => {
      if (blockedAt[i]! < 0) {
        const c = this.open[i] ? minClearance(this.center(i), hard, extra) : -Infinity;
        // Inside a zone only where no deeper than the start: an agent may walk out of a zone it stands in.
        blockedAt[i] = Number(!this.open[i] || (c < 0 && c < startClear - 0.02));
      }
      return blockedAt[i] === 1;
    };
    const softCost = (i: number) => {
      if (softAt[i]! < 0) {
        let c = 1;
        const p = this.center(i);
        for (const z of soft) if (clearance(p, z, extra) < 0) c = Math.max(c, z.cost ?? CORRIDOR_COST);
        softAt[i] = c;
      }
      return softAt[i]!;
    };
    let s = this.index(start);
    if (s < 0) return null;
    if (isBlocked(s) || !this.walk.clear(start, this.center(s))) {
      // Start from the nearest open cell in reach.
      let best = -1, bestD = Infinity;
      const c0 = s % this.cols, r0 = Math.floor(s / this.cols);
      for (let dr = -4; dr <= 4; dr++) for (let dc = -4; dc <= 4; dc++) {
        const c = c0 + dc, r = r0 + dr;
        if (c < 0 || r < 0 || c >= this.cols || r >= this.rows) continue;
        const i = r * this.cols + c;
        const p = this.center(i);
        const d = Math.hypot(p[0] - start[0], p[1] - start[1]);
        if (d < bestD && !isBlocked(i) && this.walk.clear(start, p)) { best = i; bestD = d; }
      }
      if (best < 0) return null;
      s = best;
    }
    const cost = new Float64Array(n).fill(Infinity);
    const parent = new Int32Array(n).fill(-1);
    const closed = new Uint8Array(n);
    const heap = new MinHeap();
    cost[s] = 0;
    heap.push(s, h(s));
    const visited: number[] = [];
    const pathTo = (i: number) => {
      const path: number[] = [];
      for (let k = i; k !== s && k >= 0; k = parent[k]!) path.push(k);
      path.push(s);
      return path.reverse();
    };
    let found = -1;
    while (heap.size) {
      const i = heap.pop();
      if (closed[i]) continue;
      closed[i] = 1;
      if (collect) visited.push(i);
      if (done(i)) {
        found = i;
        break;
      }
      if (cost[i]! > maxCost) continue;
      const c = i % this.cols, r = Math.floor(i / this.cols);
      for (let dr = -1; dr <= 1; dr++) for (let dc = -1; dc <= 1; dc++) {
        if (!dr && !dc) continue;
        const nc = c + dc, nr = r + dr;
        if (nc < 0 || nr < 0 || nc >= this.cols || nr >= this.rows) continue;
        const j = nr * this.cols + nc;
        if (closed[j] || isBlocked(j)) continue;
        // No corner cutting.
        if (dr && dc && (isBlocked(r * this.cols + nc) || isBlocked(nr * this.cols + c))) continue;
        const step = (dr && dc ? SQRT2 : 1) * this.cell * 0.5 * (softCost(i) + softCost(j));
        const next = cost[i]! + step;
        if (next < cost[j]!) {
          cost[j] = next;
          parent[j] = i;
          heap.push(j, next + h(j));
        }
      }
    }
    if (found < 0 && !collect) return null;
    return {found, visited, pathTo};
  }

  /** String-pull a grid path: straight legs the walk map clears, outside hard zones, no deeper into soft ones. */
  private pull(start: FloorPoint, raw: FloorPoint[], hard: Zone[], soft: Zone[], extra: number): FloorPoint[] | null {
    if (!raw.length) return [start];
    const startClear = Math.min(0, minClearance(start, hard, extra));
    const softOf = (p: FloorPoint) => soft.length > 0 && minClearance(p, soft, extra) < 0;
    const rawSoft = raw.map(softOf);
    const legClear = (a: FloorPoint, b: FloorPoint, from: number, to: number) => {
      if (!this.walk.clear(a, b)) return false;
      let allowSoft = softOf(a);
      for (let k = from; k <= to; k++) allowSoft ||= rawSoft[k]!;
      for (const {p} of samples([a, b], 0.05, Infinity)) {
        const c = minClearance(p, hard, extra);
        if (c < 0 && c < startClear - 0.02) return false;
        if (!allowSoft && softOf(p)) return false;
      }
      return true;
    };
    const out: FloorPoint[] = [];
    let origin = start;
    let i = 0;
    while (i < raw.length) {
      let far = i;
      while (far + 1 < raw.length && legClear(origin, raw[far + 1]!, i, far + 1)) far++;
      // The first grid step (from the root to its cell's neighbourhood) is taken as the grid gives it.
      if (far === i && i === 0 && !this.walk.clear(origin, raw[0]!)) return null;
      origin = raw[far]!;
      out.push(origin);
      i = far + 1;
    }
    return out;
  }
}

/** Binary min-heap of cell indices by key. */
class MinHeap {
  private keys: number[] = [];
  private items: number[] = [];
  get size() {
    return this.items.length;
  }
  push(item: number, key: number) {
    this.items.push(item);
    this.keys.push(key);
    let i = this.items.length - 1;
    while (i > 0) {
      const p = (i - 1) >> 1;
      if (this.keys[p]! <= this.keys[i]!) break;
      this.swap(i, p);
      i = p;
    }
  }
  pop(): number {
    const top = this.items[0]!;
    const lastItem = this.items.pop()!;
    const lastKey = this.keys.pop()!;
    if (this.items.length) {
      this.items[0] = lastItem;
      this.keys[0] = lastKey;
      let i = 0;
      for (;;) {
        const l = 2 * i + 1, r = l + 1;
        let m = i;
        if (l < this.items.length && this.keys[l]! < this.keys[m]!) m = l;
        if (r < this.items.length && this.keys[r]! < this.keys[m]!) m = r;
        if (m === i) break;
        this.swap(i, m);
        i = m;
      }
    }
    return top;
  }
  private swap(a: number, b: number) {
    [this.items[a], this.items[b]] = [this.items[b]!, this.items[a]!];
    [this.keys[a], this.keys[b]] = [this.keys[b]!, this.keys[a]!];
  }
}
