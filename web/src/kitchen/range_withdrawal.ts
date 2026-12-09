import type { KitchenAabb } from "./lie_fleet";
import { crossesCookware, type KitchenWalkMap } from "./meal_navigation";
import type { FloorPoint } from "./meal_service";
import { solidGap, transformPoint, type GapResult, type RigidPose, type SolidShape, type Vec3 } from "./spatial_contacts";

export type FittedCookware = KitchenAabb & {solid: SolidShape};

interface RangeDeparture {
  stance: FloorPoint;
  yaw: number;
  load: KitchenAabb;
  pose: RigidPose;
  parts: readonly SolidShape[];
  parked: readonly FittedCookware[];
  tolerance: number;
  floor: Pick<KitchenWalkMap, "clear">;
  skinM?: number;
}

interface Polytope {
  vertices: Vec3[];
  radius: number;
  bounds: KitchenAabb;
}

function polytope(shape: SolidShape, pose?: RigidPose): Polytope | undefined {
  let vertices: Vec3[];
  if (shape.kind === "hull") {
    vertices = shape.points;
  } else if (shape.kind === "box") {
    const local: RigidPose = {p: shape.c, q: shape.q ?? [0, 0, 0, 1]};
    vertices = [];
    for (const x of [-1, 1]) for (const y of [-1, 1]) for (const z of [-1, 1]) {
      vertices.push(transformPoint(local, [x * shape.half[0], y * shape.half[1], z * shape.half[2]]));
    }
  } else {
    return;
  }
  if (pose) vertices = vertices.map(v => transformPoint(pose, v));
  const radius = shape.r ?? 0, min_m: Vec3 = [Infinity, Infinity, Infinity], max_m: Vec3 = [-Infinity, -Infinity, -Infinity];
  for (const v of vertices) for (const i of [0, 1, 2] as const) {
    min_m[i] = Math.min(min_m[i], v[i] - radius);
    max_m[i] = Math.max(max_m[i], v[i] + radius);
  }
  return {vertices, radius, bounds: {id: "", min_m, max_m}};
}

function dot(v: Vec3, n: Vec3) {
  return v[0] * n[0] + v[1] * n[1] + v[2] * n[2];
}

/** A fixed plane separates the entire swept solid if it separates its two end
 * supports. The measured start has one pose. The other end includes the entire
 * Cartesian docking tolerance. Their convex hull also covers linear interpolation. */
function separates(part: Polytope, obstacle: Polytope, n: Vec3, dx: number, dy: number, tolerance: number) {
  let moving = Infinity, fixed = -Infinity;
  for (const v of part.vertices) moving = Math.min(moving, dot(v, n));
  for (const v of obstacle.vertices) fixed = Math.max(fixed, dot(v, n));
  const before = moving - part.radius - fixed - obstacle.radius;
  const after = before + dx*n[0] + dy*n[1] - tolerance*(Math.abs(n[0]) + Math.abs(n[1]) + Math.abs(n[2]));
  return Math.min(before, after) > 1e-8;
}

function departureHull(part: Polytope, dx: number, dy: number, tolerance: number): SolidShape {
  const points = [...part.vertices], offsets = [-tolerance, tolerance];
  for (const v of part.vertices) for (const x of offsets) for (const y of offsets) for (const z of offsets) {
    points.push([v[0] + dx + x, v[1] + dy + y, v[2] + z]);
  }
  return {kind: "hull", points, r: part.radius};
}

/** Select a short, fixed-heading step from the actual loaded wrist and body position.
 * Only a cookware box overlapping the measured load's starting bounds can use a
 * fitted proof. Elsewhere the usual swept bounds and their tracking allowance apply.
 * The ordinary contact solver still arbitrates every actual motor and cargo movement. */
export function fittedRangeDeparture({
  stance, yaw, load, pose, parts, parked, tolerance, floor, skinM = .0015,
}: RangeDeparture): FloorPoint | undefined {
  if (!parts.length || !(tolerance > 0 && Number.isFinite(tolerance))) return;
  const reach = 6*tolerance;
  const nearby = parked.filter(box => crossesCookware(load, box, 0, 0, 0, reach));
  if (!nearby.some(box => crossesCookware(load, box, 0, 0, 0, skinM))) return;
  const moving = parts.map(shape => ({shape, poly: polytope(shape, pose), gaps: new Map<FittedCookware, GapResult>()}));
  const fixed = new Map<FittedCookware, Polytope | undefined>();
  const cos = Math.cos(yaw), sin = Math.sin(yaw);

  function clear(dx: number, dy: number) {
    const allowanceAt = Math.min(1, tolerance / Math.hypot(dx, dy));
    const crosses = (box: KitchenAabb, obstacle: KitchenAabb) =>
      crossesCookware(box, obstacle, 0, 0, 0, skinM) || crossesCookware(box, obstacle, dx, dy, 0, 0) ||
      crossesCookware(box, obstacle, dx, dy, allowanceAt, tolerance);
    const end: RigidPose = {p: [pose.p[0] + dx, pose.p[1] + dy, pose.p[2]], q: pose.q};
    const hulls = new Map<Polytope, SolidShape>();
    return nearby.every(obstacle => {
      if (!crosses(load, obstacle)) return true;
      if (!crossesCookware(load, obstacle, 0, 0, 0, skinM)) return false;
      if (!fixed.has(obstacle)) fixed.set(obstacle, polytope(obstacle.solid));
      const wall = fixed.get(obstacle);
      if (!wall) return false;
      return moving.every(({shape, poly, gaps}) => {
        if (!poly) return false;
        if (!crosses(poly.bounds, obstacle)) return true;
        let first = gaps.get(obstacle);
        if (!first) {
          first = solidGap(shape, pose, obstacle.solid, null);
          gaps.set(obstacle, first);
        }
        if (first.gap < 1e-8 || (first.gap <= skinM && dx*first.n[0] + dy*first.n[1] < -1e-8)) return false;
        const proves = (n: Vec3) => separates(poly, wall, n, dx, dy, tolerance);
        if (proves(first.n) || proves(solidGap(shape, end, obstacle.solid, null).n)) return true;
        let hull = hulls.get(poly);
        if (!hull) {
          hull = departureHull(poly, dx, dy, tolerance);
          hulls.set(poly, hull);
        }
        const continuous = solidGap(hull, null, obstacle.solid, null);
        return continuous.gap > 1e-8 && proves(continuous.n);
      });
    });
  }

  for (const back of [0, tolerance, 2*tolerance]) for (const width of [2*tolerance, 3*tolerance, 4*tolerance]) {
    for (const side of [-width, width]) {
      const dx = -back*cos - side*sin, dy = -back*sin + side*cos;
      const goal: FloorPoint = [stance[0] + dx, stance[1] + dy];
      if (floor.clear(stance, goal) && clear(dx, dy)) return goal;
    }
  }
}
