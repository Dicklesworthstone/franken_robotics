import type { ArchetypePhysicsSpec } from "./frankensim_physics";
import type { CommissaryManifest, KitchenAabb } from "./lie_fleet";
import type { FloorPoint } from "./meal_service";
import type { ContactPoint, SpatialContactWorld } from "./spatial_contacts";

export const COOK_SWING_CLEARANCE_M = .34;

/** Back a cook away from a seated vessel before continuing across the range.
 * Every solid along the proposed path supplies a separating plane at the last accepted pose.
 * Actual gait and finger motions still pass through the articulated solver. */
export function clearLadleExit(
  id: string,
  from: FloorPoint,
  exit: FloorPoint,
  yaw: number,
  hit: ContactPoint,
  world: SpatialContactWorld,
  floor: Pick<KitchenWalkMap, "clear">,
  maxTravelM: number,
) {
  const across: FloorPoint = [exit[0] - from[0], exit[1] - from[1]];
  const distance = Math.hypot(...across), normal = hit.normal;
  if (hit.a.agent !== id || !hit.b.fixture?.startsWith("vessel:") ||
      across[0] * normal[0] + across[1] * normal[1] >= -world.skin) return;
  const back: FloorPoint = [-Math.cos(yaw), -Math.sin(yaw)];
  if (back[0] * normal[0] + back[1] * normal[1] <= 0) return;
  const steps = [.20, .28, .35].filter(d => d + distance <= maxTravelM - 1e-6);
  for (const length of steps) {
    const dx = length * back[0], dy = length * back[1];
    const via: FloorPoint = [from[0] + dx, from[1] + dy], goal: FloorPoint = [exit[0] + dx, exit[1] + dy];
    if (!floor.clear(from, via) || !floor.clear(via, goal)) continue;
    if (world.translationClear(id, [[dx, dy, 0], [dx + across[0], dy + across[1], 0]])) return { via, goal };
  }
}

/** A cook turns with a full stride and then walks facing the range to its tool.
 * Along a bank of cabinets the open turning space can lie sideways from the
 * nominal approach. Keep the actual tool stance and the supported facing-walk length. */
export function rangeTurnApron(nominal: FloorPoint, stance: FloorPoint, yaw: number,
  transit: KitchenWalkMap, approach: KitchenWalkMap, maxWalkM: number): FloorPoint {
  if (transit.clear(nominal, nominal)) return nominal;
  const tangent: FloorPoint = [-Math.sin(yaw), Math.cos(yaw)];
  for (let d = .10; d < maxWalkM; d += .10) {
    for (const sign of [-1, 1]) {
      const p: FloorPoint = [nominal[0] + sign*d*tangent[0], nominal[1] + sign*d*tangent[1]];
      if (Math.hypot(p[0]-stance[0], p[1]-stance[1]) <= maxWalkM &&
          transit.clear(p, p) && approach.clear(p, stance)) return p;
    }
  }
  return nominal;
}

/** Sweep the lifted cargo bounds through a translation, optionally including the controller's tracking allowance. */
export function crossesCookware(load: KitchenAabb, box: KitchenAabb, dx: number, dy: number, start: number, pad: number) {
  if (
    !Number.isFinite(dx) || !Number.isFinite(dy) || !Number.isFinite(start) || !Number.isFinite(pad) ||
    !load.min_m.every(Number.isFinite) || !load.max_m.every(Number.isFinite) ||
    !box.min_m.every(Number.isFinite) || !box.max_m.every(Number.isFinite)
  ) return true;
  if (load.max_m[2] + pad < box.min_m[2] || load.min_m[2] - pad > box.max_m[2]) return false;
  let enter = start, leave = 1;
  for (const axis of [0, 1] as const) {
    const lo = box.min_m[axis] - load.max_m[axis] - pad, hi = box.max_m[axis] - load.min_m[axis] + pad;
    const d = axis === 0 ? dx : dy;
    if (Math.abs(d) < 1e-10) {
      if (lo > 0 || hi < 0) return false;
    } else {
      enter = Math.max(enter, Math.min(lo / d, hi / d));
      leave = Math.min(leave, Math.max(lo / d, hi / d));
    }
  }
  return enter <= leave;
}

/** Keep the loaded wrist facing the range while the feet back out or sidestep away from parked cookware. */
export function loadedRangeExit(stance: FloorPoint, yaw: number, distances: readonly number[],
  load: KitchenAabb, parked: readonly KitchenAabb[], tolerance: number, floor: KitchenWalkMap,
  afterContactSkinM?: number): FloorPoint | undefined {
  const c = Math.cos(yaw), s = Math.sin(yaw);
  const width = Math.abs(s) * (load.max_m[0] - load.min_m[0]) + Math.abs(c) * (load.max_m[1] - load.min_m[1]);
  const reach = Math.hypot(Math.max(0, ...distances), width) + tolerance;
  const nearby = parked.filter(box => box.max_m[2] >= load.min_m[2] - tolerance && box.min_m[2] <= load.max_m[2] + tolerance &&
    box.max_m[0] >= load.min_m[0] - reach && box.min_m[0] <= load.max_m[0] + reach &&
    box.max_m[1] >= load.min_m[1] - reach && box.min_m[1] <= load.max_m[1] + reach);
  // After a stopped motor, stay with the fitted separation step until the accepted
  // load has settled completely outside the contact skin of every parked fitting.
  if (afterContactSkinM !== undefined && nearby.some(box => crossesCookware(load, box, 0, 0, 0, afterContactSkinM))) return;
  for (const back of distances) {
    for (const side of rangeExitOffsets(width)) {
      const dx = -back * c - side * s, dy = -back * s + side * c;
      const exit: FloorPoint = [stance[0] + dx, stance[1] + dy];
      if (!floor.clear(stance, exit)) continue;
      // The load starts in its measured grip. Once it has moved one docking
      // tolerance, allow that much position error on either side of the planned sweep.
      const moving = Math.min(1, tolerance / Math.hypot(dx, dy));
      if (nearby.every(box => !crossesCookware(load, box, dx, dy, 0, 0) &&
          !crossesCookware(load, box, dx, dy, moving, tolerance))) return exit;
    }
  }
}

/** Try a direct step first, then bisect the lateral interval. Two real pots
 * can leave only a few millimetres of feasible end positions. Every proposal
 * still undergoes the continuous sweep with its full tracking allowance. */
function* rangeExitOffsets(width: number) {
  yield 0;
  if (!(width > 0 && Number.isFinite(width))) return;
  for (let parts = 1; parts <= 1024; parts *= 2) {
    for (let i = 1; i <= parts; i += 2) {
      const offset = i * width / parts;
      yield offset;
      yield -offset;
    }
    if (width / parts <= .001) return;
  }
}

/** Lead a forward-held pan around the first bend from a short apron into
 * a narrow aisle. Walking right up to the corner before turning pushes the
 * rim past the far counter. Keep both endpoints and check each new leg
 * against the same fixtures and crew that admitted the apron. */
export function loadedAisleEntry(route: FloorPoint[], radius: number, floor: KitchenWalkMap): FloorPoint[] {
  const [apron, corner, aisle] = route;
  if (!apron || !corner || !aisle) return route;
  const dx = aisle[0] - corner[0], dy = aisle[1] - corner[1];
  const length = Math.hypot(dx, dy);
  const lead = Math.hypot(apron[0] - corner[0], apron[1] - corner[1]);
  if (!(lead > 0 && lead <= radius && length > radius)) return route;
  // A quadratic tangent to the two legs starts at the apron and finishes
  // the same distance down the aisle. The staff controller walks chords.
  const turn: FloorPoint[] = [apron];
  for (const t of [.25, .5, .75, 1]) {
    const back = (1 - t) ** 2, ahead = t * t * lead / length;
    const point: FloorPoint = [
      corner[0] + back * (apron[0] - corner[0]) + ahead * dx,
      corner[1] + back * (apron[1] - corner[1]) + ahead * dy,
    ];
    if (!floor.clear(turn.at(-1)!, point)) return route;
    turn.push(point);
  }
  return [...turn, ...route.slice(2)];
}

/** Envelope the dispatcher reserves around a robot while a colleague walks by its extremities. */
export function trafficChassisFootprint(yaw: number, body: ArchetypePhysicsSpec) {
  const c = Math.abs(Math.cos(yaw)), s = Math.abs(Math.sin(yaw));
  const length = body.hull_half_len_m + .12, width = body.hull_half_wid_m + .10;
  return {halfX: length * c + width * s, halfY: length * s + width * c, turnRadius: Math.hypot(length, width)};
}

/** Support of the floor solver's chassis over the accepted dock heading and placement allowance. */
export function dockedChassisFootprint(yaw: number, body: ArchetypePhysicsSpec, placementM = .008) {
  const length = Math.max(body.hull_half_len_m, body.wheelbase_m * .48);
  const width = Math.max(body.hull_half_wid_m, body.track_width_m * .52);
  const c = Math.abs(Math.cos(yaw)), s = Math.abs(Math.sin(yaw));
  const x = length * c + width * s, y = length * s + width * c;
  const turn = Math.sin(.035);
  return {halfX: x + y * turn + placementM, halfY: y + x * turn + placementM};
}

function chassisTurnRadius(body: ArchetypePhysicsSpec) {
  return Math.hypot(Math.max(body.hull_half_len_m, body.wheelbase_m * .48),
    Math.max(body.hull_half_wid_m, body.track_width_m * .52));
}

/** A backstep can free the gripper while leaving the hind legs beside a
 * cabinet. Move away from the counter without yawing until the whole
 * chassis can turn. Return null if no aligned escape fits. */
export function clearDockTurn(from: FloorPoint, yaw: number, body: ArchetypePhysicsSpec,
  floor: KitchenWalkMap, tolerance: number): FloorPoint | null | undefined {
  const radius = chassisTurnRadius(body);
  // Keep the placement allowance at handoff too. The first walking
  // turn can start a few ticks after the last measured foot placement.
  const pivot = {halfX: radius + tolerance, halfY: radius + tolerance};
  if (floor.clear(from, from, pivot)) return;
  const aligned = dockedChassisFootprint(yaw, body, tolerance);
  // Minimise travel while the empty arm is still extended. At equal
  // distances prefer backing diagonally away from the next workstation.
  for (let d = .10; d <= 2 * radius; d += .05) {
    for (const angle of [Math.PI / 4, -Math.PI / 4, Math.PI / 2, -Math.PI / 2, 0]) {
      const dx = -Math.cos(yaw + angle), dy = -Math.sin(yaw + angle);
      const point: FloorPoint = [from[0] + d * dx, from[1] + d * dy];
      if (!floor.clear(point, point, pivot)) continue;
      if (!floor.clear(from, point) || !floor.clear(from, point, aligned)) continue;
      // Use measured, sub-reach steps so the legged controller stays in
      // foot placement instead of switching to a turning trot.
      const step = Math.min(d, .22);
      return [from[0] + step * dx, from[1] + step * dy];
    }
  }
  return null;
}

/** A yielding carrier can retrace its aisle when the chassis has room to
 * pivot but the load would swing over an occupied counter. Leave cross-aisle
 * moves and open turns to the normal path follower. */
export function backOutWithLoad(from: FloorPoint, bay: FloorPoint, yaw: number, body: ArchetypePhysicsSpec,
  radius: number, floor: KitchenWalkMap, tolerance: number): boolean {
  const dx = bay[0] - from[0], dy = bay[1] - from[1];
  const c = Math.cos(yaw), s = Math.sin(yaw);
  if (body.motionClass !== "legged" || dx * c + dy * s >= 0 ||
      Math.abs(dx * s - dy * c) > body.hull_half_wid_m) return false;
  return !floor.clear(from, from, {halfX: radius, halfY: radius}) &&
    floor.clear(from, bay, dockedChassisFootprint(yaw, body, tolerance));
}

/** Drive straight out of a fitted aisle before turning, and enter a tight station facing along its aisle. */
export function observationStationRoute(room: CommissaryManifest, body: ArchetypePhysicsSpec, from: FloorPoint,
  yaw: number, goal: FloorPoint): FloorPoint[] {
  const radius = chassisTurnRadius(body) + .04;
  const floor = new KitchenWalkMap(room.room_width_m, room.room_depth_m, room.static_aabbs, radius, body.height_m);
  const aligned = dockedChassisFootprint(yaw, body, .04);
  const dx = goal[0] - from[0], dy = goal[1] - from[1];
  if ((Math.hypot(dx, dy) < 1e-9 || Math.cos(Math.atan2(dy, dx) - yaw) >= Math.cos(.035)) &&
      floor.clear(from, goal, aligned)) return [goal];

  const turnSpace = (end: FloorPoint, heading: number, sign: number): FloorPoint | undefined => {
    if (floor.clear(end, end)) return end;
    const footprint = dockedChassisFootprint(heading, body, .04);
    // Work outwards from the end, stopping at the first obstructed sweep.
    for (let d = .1; ; d += .1) {
      const p: FloorPoint = [end[0] + sign * d * Math.cos(heading), end[1] + sign * d * Math.sin(heading)];
      if (!floor.clear(end, p, footprint)) return;
      if (floor.clear(p, p)) return p;
    }
  };
  const exit = turnSpace(from, yaw, 1);
  if (!exit) return [];
  // The commissary's fitted counters run along the two room axes.
  for (const heading of [Math.atan2(dy, dx), 0, Math.PI / 2, Math.PI, -Math.PI / 2]) {
    const entry = turnSpace(goal, heading, -1);
    if (!entry) continue;
    const route = floor.route(exit, entry);
    if (route.length) return [...(exit === from ? [] : [exit]), ...route, ...(entry === goal ? [] : [goal])];
    if (entry === goal) break;
  }
  return [];
}

/** Find room to rotate the chassis and then approach the handle at the requested heading. */
export function robotDockApron(nominal: FloorPoint, dock: FloorPoint, yaw: number,
  body: ArchetypePhysicsSpec, floor: KitchenWalkMap): FloorPoint | undefined {
  const radius = chassisTurnRadius(body) + .035;
  const pivot = {halfX: radius, halfY: radius};
  // The final motor target is a point next to the fixture. Sweep the aligned
  // body to that point. The floor solver owns the actual placement error.
  const squared = dockedChassisFootprint(yaw, body, 0);
  const fits = (p: FloorPoint) => floor.clear(p, p, pivot) && floor.clear(p, dock, squared);
  if (fits(nominal)) return nominal;
  // The opposite worktop can occupy the nominal turning point. Use the middle
  // of the first free interval so position control has clearance on either side.
  const dx = dock[0] - nominal[0], dy = dock[1] - nominal[1];
  const steps = Math.ceil(Math.hypot(dx, dy) / .035);
  let first: FloorPoint | undefined, last: FloorPoint | undefined;
  for (let i = 1; i < steps; i++) {
    const t = i / steps;
    const p: FloorPoint = [nominal[0] + t * dx, nominal[1] + t * dy];
    if (fits(p)) {
      first ??= p;
      last = p;
    } else if (first) break;
  }
  if (first && last) {
    const middle: FloorPoint = [(first[0] + last[0]) / 2, (first[1] + last[1]) / 2];
    return fits(middle) ? middle : first;
  }
}

/** Centre lines of the narrow aisles on both sides of the serving table.
 * A tall cook can walk between the tables, but the remaining clearance is
 * narrower than a cell of the general walking grid. */
export function servingPassAisles(obstacles: readonly KitchenAabb[], passId: string, prepId: string) {
  const pass = obstacles.find(box => box.id === passId), prep = obstacles.find(box => box.id === prepId);
  if (!pass || !prep) return;
  const row = obstacles.filter(box => box.id.startsWith("preptable-prep-") &&
    box.min_m[0] < pass.max_m[0] && box.max_m[0] > pass.min_m[0]);
  const north = row.filter(box => box.min_m[1] > pass.max_m[1]).sort((a, b) => a.min_m[1] - b.min_m[1])[0];
  const south = row.filter(box => box.max_m[1] < pass.min_m[1]).sort((a, b) => b.max_m[1] - a.max_m[1])[0];
  if (!north || !south) return;
  const northY = (pass.max_m[1] + north.min_m[1]) / 2, southY = (pass.min_m[1] + south.max_m[1]) / 2;
  const eastX = pass.max_m[0] + northY - pass.max_m[1];
  const halfAisle = pass.min_m[1] - southY;
  const onServingFrontage = (p: FloorPoint) => p[1] > southY && p[1] < pass.min_m[1] &&
    p[0] >= pass.min_m[0] - halfAisle && p[0] <= pass.max_m[0] + halfAisle;
  return {
    onServingFrontage,
    /** Lower the empty arms on the centreline, clear of both steel worktops. */
    backFromRack(stance: FloorPoint): FloorPoint | undefined {
      if (onServingFrontage(stance)) {
        return [stance[0], southY];
      }
    },
    /** Keep idle hands out of the serving cook's reach along the five bowls. */
    waitingBay(parked: FloorPoint): FloorPoint | undefined {
      if (parked[0] >= pass.min_m[0] - halfAisle && parked[0] <= pass.max_m[0] + halfAisle &&
        Math.abs(parked[1] - southY) < halfAisle) return [(prep.min_m[0] + prep.max_m[0]) / 2, southY];
    },
    /** Leave the turn from the hot side to the ladles clear, even at the near edge of the robot's parking tolerance. */
    robotWaitingBay(parked: FloorPoint, body: ArchetypePhysicsSpec, tolerance: number): FloorPoint | undefined {
      const radius = trafficChassisFootprint(0, body).turnRadius;
      const clearance = halfAisle + COOK_SWING_CLEARANCE_M + radius + tolerance;
      if (parked[0] >= pass.max_m[0] && parked[0] < eastX + clearance &&
        parked[1] >= southY - radius && parked[1] <= northY + radius) {
        return [eastX + clearance, (pass.min_m[1] + pass.max_m[1]) / 2];
      }
    },
    /** After leaving the hot GN on the north edge, round the free east end
     * before approaching the flatware on the south. */
    rackRoute(from: FloorPoint, goal: FloorPoint): FloorPoint[] | undefined {
      const [x, y] = from;
      if (goal[1] >= pass.min_m[1] || y >= north.min_m[1] || x < pass.min_m[0] - halfAisle) return;
      const above = y > pass.max_m[1] + .04;
      if (!above && (x <= pass.max_m[0] + .04 || y <= southY + .04)) return;
      const points: FloorPoint[] = [];
      if (above && x < eastX - .04) points.push([x, northY], [eastX, northY]);
      else if (x < eastX - .04) points.push([eastX, y]);
      points.push([eastX, southY], [goal[0], southY], goal);
      return points;
    },
  };
}

interface Block {
  loX: number;
  hiX: number;
  loY: number;
  hiY: number;
}

/** Someone inside a fixture's margin steps back onto open floor from no closer to the fixture than this [m]. */
const MARGIN_STAND_M = 0.20;
/** ... and at most this far. */
const MARGIN_STEP_M = 0.30;

/** Route a standing worker to an actual fixture socket; an unreachable socket has no path. */
export class KitchenWalkMap {
  private readonly blocks: Block[];
  private readonly size = 0.20;
  private readonly xs: number[];
  private readonly ys: number[];
  private readonly cols: number;
  private readonly rows: number;
  private readonly open: Uint8Array;

  constructor(
    private width: number,
    private depth: number,
    obstacles: KitchenAabb[],
    private radius: number,
    height: number,
    fitAisles = false,
    private roomEdgeM = 0,
  ) {
    this.blocks = obstacles.filter((b) => b.min_m[2] < height && b.max_m[2] > 0.025).map((b) => ({
      loX: b.min_m[0],
      hiX: b.max_m[0],
      loY: b.min_m[1],
      hiY: b.max_m[1],
    }));
    this.xs = this.samples(width, "loX", "hiX", "loY", "hiY", fitAisles);
    this.ys = this.samples(depth, "loY", "hiY", "loX", "hiX", fitAisles);
    this.cols = this.xs.length;
    this.rows = this.ys.length;
    this.open = new Uint8Array(this.rows * this.cols);
    for (let i = 0; i < this.open.length; i++) {
      const p = this.point(i);
      this.open[i] = Number(this.clear(p, p));
    }
  }
  private samples(
    extent: number, low: keyof Block, high: keyof Block, crossLow: keyof Block, crossHigh: keyof Block, fit: boolean,
  ) {
    const samples = Array.from({length: Math.ceil(extent / this.size)}, (_, i) => (i + .5) * this.size);
    if (!fit) return samples;
    // Add the middle of a physically usable corridor only when the regular grid misses it.
    // Both opposing fixtures must span the same part of the floor.
    for (const a of this.blocks) for (const b of this.blocks) {
      const start = a[high] + this.radius, end = b[low] - this.radius;
      if (end <= start || end - start >= this.size ||
        a[crossHigh] < b[crossLow] || b[crossHigh] < a[crossLow] ||
        samples.some(p => p > start && p < end)) continue;
      samples.push((start + end) / 2);
    }
    return samples.sort((a, b) => a - b);
  }
  private point(i: number): FloorPoint {
    return [this.xs[i % this.cols]!, this.ys[Math.floor(i / this.cols)]!];
  }
  /** Find the first fitted turning aisle on the final straight walk to a worktop. */
  turnOnApproach(nominal: FloorPoint, stance: FloorPoint, approach: KitchenWalkMap): FloorPoint | undefined {
    if (this.clear(nominal, nominal) && approach.clear(nominal, stance)) return nominal;
    const dx = stance[0] - nominal[0], dy = stance[1] - nominal[1];
    const axis = Math.abs(dx) >= Math.abs(dy) ? 0 : 1, span = axis === 0 ? dx : dy;
    if (Math.abs(span) < 1e-9) return;
    let best = 1, turn: FloorPoint | undefined;
    for (const sample of axis === 0 ? this.xs : this.ys) {
      const u = (sample - nominal[axis]) / span;
      if (u <= 0 || u >= best) continue;
      const point: FloorPoint = [nominal[0] + u * dx, nominal[1] + u * dy];
      if (this.clear(point, point) && approach.clear(point, stance)) {
        best = u;
        turn = point;
      }
    }
    return turn;
  }
  clear(a: FloorPoint, b: FloorPoint, footprint?: {halfX: number; halfY: number}): boolean {
    const halfX = footprint?.halfX ?? this.radius, halfY = footprint?.halfY ?? this.radius;
    if (
      !Number.isFinite(a[0]) || !Number.isFinite(a[1]) ||
      !Number.isFinite(b[0]) || !Number.isFinite(b[1]) ||
      !Number.isFinite(halfX) || !Number.isFinite(halfY) ||
      halfX < 0 || halfY < 0
    ) return false;
    const wallX = Math.max(halfX, this.roomEdgeM), wallY = Math.max(halfY, this.roomEdgeM);
    for (const p of [a, b]) {
      if (!(p[0] >= wallX && p[0] <= this.width - wallX && p[1] >= wallY && p[1] <= this.depth - wallY)) return false;
    }
    for (const block of this.blocks) {
      let enter = 0, leave = 1;
      for (const i of [0, 1] as const) {
        const lo = i === 0 ? block.loX - halfX : block.loY - halfY;
        const hi = i === 0 ? block.hiX + halfX : block.hiY + halfY, d = b[i] - a[i];
        if (Math.abs(d) < 1e-10) {
          if (a[i] < lo || a[i] > hi) {
            leave = -1;
            break;
          }
        } else {
          const t0 = (lo - a[i]) / d, t1 = (hi - a[i]) / d;
          enter = Math.max(enter, Math.min(t0, t1));
          leave = Math.min(leave, Math.max(t0, t1));
        }
      }
      if (enter <= leave) return false;
    }
    return true;
  }
  /** Pick a backstep away from the work surface and from the nearest crew, without sweeping into a fixture. */
  retreat(from: FloorPoint, stance: FloorPoint, yaw: number, crew: readonly FloorPoint[],
    footprint?: {halfX: number; halfY: number}): FloorPoint | undefined {
    let best: FloorPoint | undefined, bestScore = -Infinity;
    for (const distance of [0.46, 0.38, 0.29]) {
      for (const angle of [0, -Math.PI / 4, Math.PI / 4, -Math.PI / 2, Math.PI / 2]) {
        const dx = -distance * Math.cos(yaw + angle), dy = -distance * Math.sin(yaw + angle);
        const exit: FloorPoint = [stance[0] + dx, stance[1] + dy];
        if (!this.clear(from, exit, footprint)) continue;
        let score = distance - 0.04 * Math.abs(angle);
        for (const p of crew) {
          const x = stance[0] - p[0], y = stance[1] - p[1];
          // Clear the current arm or shoulder contact before turning toward the aisle.
          const t = Math.max(0, Math.min(1, -(x * dx + y * dy) / (distance * distance)));
          const gap = Math.hypot(x + dx * t, y + dy * t);
          score -= 4 * Math.max(0, 0.85 - gap) + 2 * Math.max(0, 0.95 - Math.hypot(x + dx, y + dy));
        }
        if (score > bestScore) {
          best = exit;
          bestScore = score;
        }
      }
    }
    return best;
  }
  /**
   * The route of someone who stands inside the margin of a fixture or wall: braking for a colleague can end a few centimetres
   * past the open floor, and from there no leg is clear, so every search would refuse for as long as they stand
   * there. `onward` plans from the nearest open floor they can step to without getting closer to any fixture than
   * they are. Empty on open floor, and when they stand too close to a fixture for that step.
   */
  routeOffMargin(from: FloorPoint, onward: (start: FloorPoint) => FloorPoint[]): FloorPoint[] {
    let gap = Math.min(from[0], this.width - from[0], from[1], this.depth - from[1]);
    for (const b of this.blocks) {
      gap = Math.min(gap, Math.max(b.loX - from[0], from[0] - b.hiX, b.loY - from[1], from[1] - b.hiY));
    }
    if (!(gap >= MARGIN_STAND_M && gap <= this.radius)) return [];
    const held = {halfX: gap - 1e-6, halfY: gap - 1e-6};
    const step = (dx: number, dy: number, d: number): FloorPoint => [from[0] + d * dx, from[1] + d * dy];
    const opens = (p: FloorPoint, next: FloorPoint) => this.clear(p, next) && this.clear(from, p, held);
    for (let d = 0.02; d <= MARGIN_STEP_M; d += 0.02) {
      for (let i = 0; i < 16; i++) {
        const q = step(Math.cos(i * Math.PI / 8), Math.sin(i * Math.PI / 8), d);
        if (!opens(q, q)) continue;
        const rest = onward(q);
        if (!rest.length) return [];
        // Walk straight on, without a first small step, when that leg leaves the margin just as well.
        const [x, y] = rest[0]!, length = Math.hypot(x - from[0], y - from[1]);
        for (let s = 0.02; s <= Math.min(length, MARGIN_STEP_M); s += 0.02) {
          if (opens(step((x - from[0]) / length, (y - from[1]) / length, s), rest[0]!)) return rest;
        }
        return [q, ...rest];
      }
    }
    return [];
  }
  private nearby(p: FloorPoint) {
    const baseX = Math.floor(p[0] / this.size), baseY = Math.floor(p[1] / this.size);
    const col = this.xs.findIndex(x => x >= (baseX - 1.5) * this.size - 1e-9);
    const row = this.ys.findIndex(y => y >= (baseY - 1.5) * this.size - 1e-9);
    if (col < 0 || row < 0) return -1;
    let nearest = -1, best = Infinity;
    for (let y = row; y < this.rows && this.ys[y]! <= (baseY + 2.5) * this.size + 1e-9; y++) {
      for (let x = col; x < this.cols && this.xs[x]! <= (baseX + 2.5) * this.size + 1e-9; x++) {
        const i = y * this.cols + x;
        if (!this.open[i]) continue;
        const q = this.point(i), d = Math.hypot(p[0] - q[0], p[1] - q[1]);
        if (d < best && this.clear(p, q)) {
          nearest = i;
          best = d;
        }
      }
    }
    return nearest;
  }
  route(start: FloorPoint, goal: FloorPoint): FloorPoint[] {
    if (this.clear(start, goal)) return [goal];
    const first = this.nearby(start), last = this.nearby(goal);
    if (first < 0 || last < 0) return [];
    // Grid edges have equal length. Mark when enqueuing so each cell enters at most once.
    const parent = new Int32Array(this.open.length).fill(-1), queue = new Int32Array(this.open.length);
    queue[0] = first;
    parent[first] = first;
    let read = 0, write = 1;
    while (read < write && parent[last] === -1) {
      const at = queue[read++]!, x = at % this.cols, y = Math.floor(at / this.cols);
      for (const [nx, ny] of [[x - 1, y], [x + 1, y], [x, y - 1], [x, y + 1]] as const) {
        if (nx < 0 || nx >= this.cols || ny < 0 || ny >= this.rows) continue;
        const i = ny * this.cols + nx;
        if (parent[i] === -1 && this.open[i] && this.clear(this.point(at), this.point(i))) {
          parent[i] = at;
          queue[write++] = i;
        }
      }
    }
    if (parent[last] === -1) return [];
    const raw: FloorPoint[] = [goal];
    for (let i = last; i !== first; i = parent[i]!) raw.push(this.point(i));
    raw.push(this.point(first));
    raw.reverse();
    const turns: FloorPoint[] = [];
    let origin = start;
    for (let i = 0; i < raw.length;) {
      let furthest = i;
      while (furthest + 1 < raw.length && this.clear(origin, raw[furthest + 1]!)) furthest++;
      origin = raw[furthest]!;
      turns.push(origin);
      i = furthest + 1;
    }
    return turns;
  }
}
