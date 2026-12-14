import {Euler, MathUtils, Quaternion, Vector3} from "three";
import {foot, makers, type Axis, type Body, type Link, type Step, type MotorAngles} from "../figures/bodies";
import {ownPlace} from "../figures/envelope";
import {G1_GAIT, g1Legs, solve6} from "../figures/g1";
import {OPTIMUS_GAIT, OPTIMUS_LATERAL_STANCE_M} from "../figures/optimus";
import {meshesReady, solid} from "../figures/three-kit";
import {SOLE_FLOOR_MARGIN_M} from "./sole_contact";
import {bodyLinkShapes, interpolatePose, quatAngle, rigidLinkClearance, solidGap, transformPoint, type LinkMotion, type RigidPose, type SolidShape} from "./spatial_contacts";
import {drivePaws, nominalPawAngles, quadStanceRig, type LegContactRelief} from "./quad_stance";
export type {LegContactRelief} from "./quad_stance";

export type LegAngles = MotorAngles;
export interface LegSample {
  x: number; y: number; z: number; roll: number; pitch: number; yaw: number;
  time: number; blend: number; brace: number; angles?: LegAngles;
}

const axes = {x: new Vector3(1, 0, 0), y: new Vector3(0, 1, 0), z: new Vector3(0, 0, 1)};
const up = axes.y;
const bounded = MathUtils.clamp;
const shoeRadius = 0.12;
const floorSolveToleranceM = 1e-6;
type Band = readonly [low: number, high: number, velocity: number];
// Operating bounds for this Gen 2 reconstruction. Tesla has not published its joint ROM/rate table.
const optimusBand: Record<string, Band> = {
  "hip.yaw": [-0.9, 0.9, 3.2], "hip.roll": [-0.6, 0.6, 4.5], "hip.pitch": [-1.1, 1.65, 6],
  knee: [-2.3, 0, 8], "ankle.pitch": [-0.9, 1.0, 6], "ankle.roll": [-0.48, 0.48, 4.5],
};

function leg(body: Body, kind: string, side: "left" | "right") {
  const names = new Map<string, Band>();
  if (kind === "optimus") {
    // As the knee swings outward the roll cap approaches the yaw housing.
    // At 0.145 rad, their drawn surfaces still have 1.17 mm of running clearance.
    names.set(side + ".hip.roll", side === "left" ? [-0.6, 0.145, 4.5] : [-0.145, 0.6, 4.5]);
  }
  if (kind === "g1") for (const axle of g1Legs.legAxles(side === "left" ? -1 : 1)) {
    const {lower, upper, velocity} = axle.urdf.limit!;
    const a = axle.sign * lower, b = axle.sign * upper;
    names.set(axle.urdf.name.replace(/_joint$/, "").replaceAll("_", "."), [Math.min(a, b), Math.max(a, b), velocity]);
  }
  const links: Link[] = [];
  let index = body.links.findIndex(l => l.name === side + ".ankle.roll");
  while (index >= 0 && body.links[index]!.parent >= 0) {
    const link = body.links[index]!;
    links.unshift(link);
    index = link.parent;
  }
  return links.map(link => ({
    link, rest: link.turn!(0), at: new Vector3(...link.at), axis: axes[link.joint as Axis],
    set: link.set ? new Quaternion().setFromEuler(new Euler(...link.set)) : new Quaternion(),
    band: names.get(link.name) ?? optimusBand[link.name.slice(side.length + 1)]!,
    origin: new Vector3(), worldAxis: new Vector3(), linearAxis: new Vector3(),
  }));
}
type Leg = ReturnType<typeof leg>;
type Frame = {p: Vector3; q: Quaternion};
const frame = (): Frame => ({p: new Vector3(), q: new Quaternion()});
const scratch = new Vector3(), rotation = new Quaternion(), euler = new Euler();

function pelvis(body: Body, s: LegSample): Frame {
  const neutral = body.base?.(0) ?? {}, gait = body.base?.(s.time) ?? {};
  const value = (k: keyof typeof gait) => MathUtils.lerp(neutral[k] ?? 0, gait[k] ?? 0, s.blend);
  const q = new Quaternion().setFromAxisAngle(up, s.yaw);
  const p = new Vector3(value("x"), body.height + value("y"), value("z")).applyQuaternion(q);
  p.add(scratch.set(s.x, s.z, -s.y));
  q.multiply(rotation.setFromEuler(euler.set(value("roll") + s.roll, value("yaw"), value("pitch") + s.pitch + 0.22 * s.brace)));
  return {p, q};
}

function angles(chain: Leg, s: LegSample, nominal = false) {
  return chain.map(({link, rest}) => (!nominal ? s.angles?.[link.name] : undefined) ??
    MathUtils.lerp(rest, link.turn!(s.time), s.blend));
}

function forward(chain: Leg, pelvis: Frame, values: number[], out: Frame) {
  out.p.copy(pelvis.p);
  out.q.copy(pelvis.q);
  for (const [i, j] of chain.entries()) {
    out.p.add(scratch.copy(j.at).applyQuaternion(out.q));
    out.q.multiply(j.set);
    j.origin.copy(out.p);
    j.worldAxis.copy(j.axis).applyQuaternion(out.q);
    out.q.multiply(rotation.setFromAxisAngle(j.axis, values[i]!));
  }
  return out;
}

function heading(orientation: Quaternion) {
  const forward = scratch.copy(axes.x).applyQuaternion(orientation);
  return Math.atan2(-forward.z, forward.x);
}

interface SoleSurface {vertices: Vector3[]; toe?: Link; hull?: SolidShape}
function soleSurfaces(body: Body, side: "left" | "right") {
  const surfaces: SoleSurface[] = [];
  for (const name of ["ankle.roll", "toe"]) {
    const link = body.links.find(l => l.name === side + "." + name);
    if (!link) continue;
    for (const p of link.parts.filter(p => p.s === "optimus-shoe" || p.s === "optimus-toe" || p.s === "mesh:g1/" + side + "_ankle_roll_link")) {
      const raw = solid(p.s, p.d).getAttribute("position"), local = ownPlace(p);
      // The triangulated CAD repeats vertices along edges and UV seams. Preserve
      // each distinct material position exactly, including the rockers at heel and toe.
      const unique = new Map<string, Vector3>();
      for (let i = 0; i < raw.count; i++) {
        const v = new Vector3().fromBufferAttribute(raw, i);
        const key = v.x + "," + v.y + "," + v.z;
        if (!unique.has(key)) unique.set(key, v.applyMatrix4(local));
      }
      surfaces.push({vertices: [...unique.values()], toe: name === "toe" ? link : undefined});
    }
  }
  return surfaces;
}

function surfaceFrame(ankle: Frame, s: LegSample, toe?: Link): Frame {
  if (!toe) return ankle;
  const toeAngle = MathUtils.lerp(toe.turn!(0), toe.turn!(s.time), s.blend);
  return {p: new Vector3(...toe.at).applyQuaternion(ankle.q).add(ankle.p),
    q: ankle.q.clone().multiply(rotation.setFromAxisAngle(axes.z, toeAngle))};
}

// Use the same material at the midpoint of the roll, even when the heel gives way to the toe.
function solePivot(surfaces: SoleSurface[], a: Frame, b: Frame, previous: LegSample, next: LegSample) {
  let ga = Infinity, gb = Infinity, low = Infinity;
  const before = new Vector3(), after = new Vector3(), down = new Vector3(), downNext = new Vector3();
  for (const {vertices, toe} of surfaces) {
    const old = surfaceFrame(a, previous, toe), goal = surfaceFrame(b, next, toe);
    down.copy(up).applyQuaternion(rotation.copy(old.q).invert());
    downNext.copy(up).applyQuaternion(rotation.copy(goal.q).invert());
    for (const v of vertices) {
      const y0 = old.p.y + down.dot(v), y1 = goal.p.y + downNext.dot(v);
      ga = Math.min(ga, y0);
      gb = Math.min(gb, y1);
      if (y0 + y1 >= low) continue;
      low = y0 + y1;
      before.copy(v).applyQuaternion(old.q).add(old.p);
      after.copy(v).applyQuaternion(goal.q).add(goal.p);
    }
  }
  return {ga, gb, before, after};
}

// The Unitree tread is rigidly attached to the ankle-roll frame.
function rigidSoleGap(surfaces: SoleSurface[], ankle: Frame) {
  const normal = scratch.copy(up).applyQuaternion(rotation.copy(ankle.q).invert());
  let lowest = Infinity;
  for (const {vertices} of surfaces) for (const vertex of vertices) lowest = Math.min(lowest, normal.dot(vertex));
  return ankle.p.y + lowest;
}

/** Farthest material point across the heel and independently pitching toe along an axis. */
function shoeSupport(surfaces: SoleSurface[], ankle: Frame, sample: LegSample, axis: Vector3, sign: number) {
  const best = new Vector3(), local = new Vector3(), inverse = new Quaternion();
  let extent = -Infinity;
  for (const surface of surfaces) {
    const pose = surfaceFrame(ankle, sample, surface.toe);
    local.copy(axis).applyQuaternion(inverse.copy(pose.q).invert()).multiplyScalar(sign);
    const offset = sign * axis.dot(pose.p);
    let farthest: Vector3 | undefined;
    for (const v of surface.vertices) {
      const distance = offset + local.dot(v);
      if (distance > extent) { extent = distance; farthest = v; }
    }
    if (farthest) best.copy(farthest).applyQuaternion(pose.q).add(pose.p);
  }
  return best;
}

/** At an actuator limit the requested ankle position and orientation may be incompatible.
 * Use the remaining joint travel to support the lowest material point on the shoe or toe. */
function supportShoeNormal(chain: Leg, sole: SoleSurface[], pelvis: Frame, sample: LegSample,
  seed: number[], bounds: ReturnType<typeof motorBounds>) {
  const tip = frame();
  const lowest = (q: number[]) => shoeSupport(sole, forward(chain, pelvis, q, tip), sample, up, -1);
  let motor = seed;
  for (let iteration = 0; iteration < 12; iteration++) {
    const foot = lowest(motor);
    if (foot.y >= -floorSolveToleranceM) break;
    const gradient = chain.map(({origin, worldAxis}, i) => {
      // Vertical component of axis × (contact point − joint origin).
      const dy = worldAxis.z * (foot.x - origin.x) - worldAxis.x * (foot.z - origin.z);
      const [lo, hi] = bounds[i]!;
      if ((dy > 0 && motor[i]! >= hi - 1e-9) || (dy < 0 && motor[i]! <= lo + 1e-9)) return 0;
      return dy;
    });
    const normSquared = gradient.reduce((sum, dy) => sum + dy * dy, 0);
    if (normSquared < 1e-14) break;
    const start = motor;
    motor = start.map((q, i) => bounded(q - foot.y * gradient[i]! / normSquared, ...bounds[i]!));
    if (lowest(motor).y <= floorSolveToleranceM) continue;
    // Rotation can carry the sole past the floor. Find first contact along the bounded move.
    const interpolate = (fraction: number) => start.map((q, i) => q + fraction * (motor[i]! - q));
    let below = 0, above = 1;
    for (let step = 0; step < 13; step++) {
      const mid = (below + above) / 2;
      if (lowest(interpolate(mid)).y < 0) below = mid;
      else above = mid;
    }
    return interpolate(above);
  }
  return motor;
}

/** During dry double support, when the leading shoe already anchors the body on the slab
 * and the trailing leg reaches a joint limit that would drag its sole, unload and lift the
 * trailing shoe clear of the slab through its real bounded motors before toe-off. */
function exchangeSaturatedSupport(chains: Leg[], soles: SoleSurface[][], gait: Step, from: Frame, to: Frame,
  previous: LegSample, next: LegSample, dt: number, motors: Record<string, number>) {
  const apexPhase = (gait.duty + 1) / 2;
  for (let side = 0; side < 2; side++) {
    const u = next.time / gait.period + side / 2, phase = u - Math.floor(u);
    if (phase < 0.5 || phase >= apexPhase) continue;
    const other = 1 - side, support = chains[other]!, supportSole = soles[other]!;
    const supportBefore = forward(support, from, angles(support, previous), frame());
    const supportAfter = forward(support, to, support.map(j => motors[j.link.name]!), frame());
    const anchor = solePivot(supportSole, supportBefore, supportAfter, previous, next);
    if (anchor.ga > SOLE_FLOOR_MARGIN_M || anchor.gb > SOLE_FLOOR_MARGIN_M) continue;
    if (Math.hypot(anchor.after.x - anchor.before.x, anchor.after.z - anchor.before.z) > 1e-4) continue;

    const chain = chains[side]!, sole = soles[side]!, old = angles(chain, previous);
    const current = chain.map(j => motors[j.link.name]!);
    const before = forward(chain, from, old, frame()), after = forward(chain, to, current, frame());
    const trailing = solePivot(sole, before, after, previous, next);
    if (trailing.gb > SOLE_FLOOR_MARGIN_M) continue;
    const dragging = trailing.ga <= SOLE_FLOOR_MARGIN_M &&
      Math.hypot(trailing.after.x - trailing.before.x, trailing.after.z - trailing.before.z) > 1e-4;
    const dipping = trailing.ga > SOLE_FLOOR_MARGIN_M;
    if (!dragging && !dipping) continue;

    const clearance = SOLE_FLOOR_MARGIN_M + 0.001;
    const goal = {p: after.p.clone(), q: after.q.clone()};
    let lifted = current, gap = trailing.gb;
    for (let n = 0; n < 3 && gap < clearance - floorSolveToleranceM; n++) {
      goal.p.y += clearance - gap;
      const candidate = reach(chain, to, goal, old, lifted, dt, true);
      const nextGap = shoeSupport(sole, forward(chain, to, candidate, frame()), next, up, -1).y;
      if (nextGap <= gap) break;
      lifted = candidate;
      gap = nextGap;
    }
    if (gap > SOLE_FLOOR_MARGIN_M) chain.forEach((j, i) => { motors[j.link.name] = lifted[i]!; });
    return;
  }
}

/** A grounded swing foot can run into the other shoe when hip roll reaches its travel limit.
 * Preserve the supporting leg's command. Move the closing shoe's actual material off the contact
 * plane and out of the slab with the same joint position and rate limits as the walking servo. */
function clearClosingShoes(chains: Leg[], soles: SoleSurface[][], gait: Step, from: Frame, to: Frame,
  previous: LegSample, next: LegSample, dt: number, motors: Record<string, number>, tractionLost: boolean) {
  const u = next.time / gait.period, left = u - Math.floor(u), right = u + .5 - Math.floor(u + .5);
  // In double stance the incoming foot can still adjust while the other one carries the body.
  const side = left >= gait.duty ? 0 : right >= gait.duty ? 1 : left < right ? 0 : 1;
  const swing = chains[side]!, support = chains[1 - side]!, moving = soles[side]!, standing = soles[1 - side]!;
  if (!moving.length || !standing.length) return;
  const old = angles(swing, previous), q = swing.map(j => motors[j.link.name]!);
  const start = forward(swing, from, old, frame()), other = forward(support, from, angles(support, previous), frame());
  const axis = start.p.clone().sub(other.p).normalize();
  const clearance = (a: Frame, b: Frame, sample: LegSample, normal: Vector3) =>
    shoeSupport(moving, a, sample, normal, -1).sub(shoeSupport(standing, b, sample, normal, 1)).dot(normal);
  const otherNext = forward(support, to, support.map(j => motors[j.link.name]!), frame());
  const end = forward(swing, to, q, frame());
  if (clearance(start, other, previous, axis) > SOLE_FLOOR_MARGIN_M &&
      clearance(end, otherNext, next, axis) > SOLE_FLOOR_MARGIN_M) return;

  // Measure the closest pair from the same drawn vertices, with each toe at its actual angle.
  const shape = (s: SoleSurface): SolidShape => s.hull ??= {kind: "hull", points: s.vertices.map(v => v.toArray())};
  const pose = (f: Frame): RigidPose => ({p: f.p.toArray(), q: f.q.toArray()});
  let gap = Infinity;
  for (const a of moving) for (const b of standing) {
    const hit = solidGap(shape(a), pose(surfaceFrame(start, previous, a.toe)),
      shape(b), pose(surfaceFrame(other, previous, b.toe)));
    if (hit.gap < gap) { gap = hit.gap; axis.fromArray(hit.n); }
  }
  const supportPlane = shoeSupport(standing, otherNext, next, axis, 1).dot(axis);
  const requested = shoeSupport(moving, end, next, axis, -1).dot(axis) - supportPlane;
  if (requested >= Math.min(gap, SOLE_FLOOR_MARGIN_M)) return;
  const normalTravel = (next.x - previous.x) * axis.x - (next.y - previous.y) * axis.z;
  const margin = Math.max(SOLE_FLOOR_MARGIN_M, Math.abs(normalTravel));
  // A slipping shoe may clear the other foot while its hip yaw keeps the open-loop drive.
  const bounds = motorBounds(swing, old, q, dt, tractionLost);
  // Project the normal error through each revolute joint's point Jacobian. Saturated
  // axes cannot contribute further in that direction; the other motors remain available.
  const project = (point: Vector3, normal: Vector3, error: number) => {
    if (error <= 0) return;
    const row = swing.map(({origin, worldAxis}, i) => {
      const derivative = normal.dot(new Vector3().crossVectors(worldAxis, point.clone().sub(origin)));
      return (derivative < 0 && q[i]! <= bounds[i]![0]) || (derivative > 0 && q[i]! >= bounds[i]![1]) ? 0 : derivative;
    });
    const normSq = row.reduce((sum, v) => sum + v * v, 0);
    if (normSq < 1e-12) return;
    for (let i = 0; i < q.length; i++) q[i] = bounded(q[i]! + row[i]! * error / normSq, ...bounds[i]!);
  };
  for (let i = 0; i < 12; i++) {
    const sole = shoeSupport(moving, forward(swing, to, q, frame()), next, axis, -1);
    const error = margin - (sole.dot(axis) - supportPlane);
    project(sole, axis, error);
    const floor = shoeSupport(moving, forward(swing, to, q, frame()), next, up, -1);
    if (error <= floorSolveToleranceM && floor.y >= -floorSolveToleranceM) break;
    project(floor, up, -floor.y);
  }
  const corrected = forward(swing, to, q, frame());
  if (shoeSupport(moving, corrected, next, axis, -1).dot(axis) - supportPlane < Math.min(gap, margin) ||
      shoeSupport(moving, corrected, next, up, -1).y < Math.min(0, shoeSupport(moving, start, previous, up, -1).y) - floorSolveToleranceM) return;
  swing.forEach((j, i) => { motors[j.link.name] = q[i]!; });
}

function poseErrorSquared(tip: Frame, goal: Frame) {
  const cos = tip.q.dot(goal.q);
  return tip.p.distanceToSquared(goal.p) + (2 * shoeRadius) ** 2 * Math.max(0, 1 - cos * cos);
}

function motorBounds(chain: Leg, old: number[], seed: number[], dt: number, holdHipYaw: boolean) {
  return chain.map(({link, band: [lo, hi, speed]}, i) => {
    if (holdHipYaw && link.name.endsWith(".hip.yaw")) return [seed[i]!, seed[i]!] as const;
    return [Math.max(lo, old[i]! - speed * dt), Math.min(hi, old[i]! + speed * dt)] as const;
  });
}

// A damped SE(3) leg servo. Both the endpoint and columns of its geometric Jacobian come from
// the same six drawn rigid links. Limits bound the absolute motor position, including during swing.
function reach(chain: Leg, pelvis: Frame, goal: Frame, old: number[], seed: number[], dt: number,
  backtrack = false, holdHipYaw = false) {
  const bounds = motorBounds(chain, old, seed, dt, holdHipYaw);
  const q = seed.map((v, i) => bounded(v, ...bounds[i]!));
  // Express orientation error as motion at the outside of the foot, in metres,
  // so that an inadmissible yaw cannot drag a whole stance foot through the floor.
  const tip = frame();
  for (let iter = 0; iter < 7; iter++) {
    forward(chain, pelvis, q, tip);
    const d = scratch.subVectors(goal.p, tip.p);
    const er = rotation.copy(tip.q).invert().premultiply(goal.q);
    const sign = er.w < 0 ? -2 : 2;
    const e = [d.x, d.y, d.z, sign * er.x * shoeRadius, sign * er.y * shoeRadius, sign * er.z * shoeRadius];
    if (Math.hypot(...e) < 0.00001) break;
    const j = chain.map(({worldAxis, origin, linearAxis}) => {
      linearAxis.subVectors(tip.p, origin).crossVectors(worldAxis, linearAxis);
      return [linearAxis.x, linearAxis.y, linearAxis.z, worldAxis.x * shoeRadius, worldAxis.y * shoeRadius, worldAxis.z * shoeRadius];
    });
    const dot = (a: number[], b: number[]) => a.reduce((sum, v, i) => sum + v * b[i]!, 0);
    let free = j.map((_, i) => i);
    let step: number[];
    while (true) {
      const normal = free.map(i => free.map(k => dot(j[i]!, j[k]!) + (i === k ? 0.000025 : 0)));
      step = solve6(normal, free.map(i => dot(j[i]!, e)));
      const inward = free.filter((i, k) => !(q[i]! <= bounds[i]![0] + 1e-8 && step[k]! < 0) &&
        !(q[i]! >= bounds[i]![1] - 1e-8 && step[k]! > 0));
      if (inward.length === free.length) break;
      free = inward;
    }
    const before = backtrack ? q.slice() : undefined;
    let change = 0;
    for (const [k, i] of free.entries()) {
      const delta = step[k]!;
      const value = bounded(q[i]! + bounded(delta, -0.24, 0.24), ...bounds[i]!);
      change += Math.abs(value - q[i]!);
      q[i] = value;
    }
    if (before) {
      // Near a straight knee the constrained Newton step can cross the singularity.
      // Shorten that step until the actual endpoint is closer to the requested pose.
      const previousError = e.reduce((sum, value) => sum + value * value, 0);
      while (poseErrorSquared(forward(chain, pelvis, q, tip), goal) > previousError) {
        if (change < 0.000001) return before;
        for (let i = 0; i < q.length; i++) q[i] = (q[i]! + before[i]!) / 2;
        change /= 2;
      }
    }
    if (change < 0.000001) break;
  }
  return q;
}

/** The fitted kitchen's running clearance [m]. */
const RUNNING_CLEARANCE_M = .0015;

/** A ball around a link's solid, in the link's frame, and the farthest the ball reaches from the link's origin. */
function solidBall(s: SolidShape) {
  const ball = (c: readonly number[], r: number) => ({c: [c[0]!, c[1]!, c[2]!] as [number, number, number], r, reach: Math.hypot(...c) + r});
  switch (s.kind) {
    case "sphere": return ball(s.c, s.r);
    case "capsule": return ball(s.a.map((v, i) => (v + s.b[i]!) / 2), Math.hypot(...s.a.map((v, i) => v - s.b[i]!)) / 2 + s.r);
    case "box": return ball(s.c, Math.hypot(...s.half) + (s.r ?? 0));
    case "cylinder": return ball(s.c, Math.hypot(s.halfHeight, Math.max(s.rTop, s.rBottom)));
    case "ellipsoid": return ball(s.c, Math.max(...s.half));
    case "hull": {
      const c = [0, 1, 2].map(i => s.points.reduce((sum, v) => sum + v[i]!, 0) / s.points.length);
      return ball(c, Math.max(...s.points.map(v => Math.hypot(...v.map((x, i) => x - c[i]!)))) + (s.r ?? 0));
    }
  }
}

/** Do two links keep the running clearance throughout a step, each moving as the scene sweeps it? Solids already closer
 * than that may only part. The gap cannot close faster than the links' relative travel plus the arc of each one's turn at
 * the solid's reach, so each stride covers as much of the step as the present gap allows. */
function sweptClearance(a: readonly SolidShape[], b: readonly SolidShape[]) {
  const balls = (shapes: readonly SolidShape[]) => shapes.map(shape => ({shape, ...solidBall(shape)}));
  const first = balls(a), second = balls(b);
  return (mine: LinkMotion, other: LinkMotion): boolean => {
    const slide = Math.hypot(...[0, 1, 2].map(i =>
      mine.to.p[i]! - mine.from.p[i]! - other.to.p[i]! + other.from.p[i]!));
    const turnA = quatAngle(mine.from.q, mine.to.q), turnB = quatAngle(other.from.q, other.to.q);
    const there = second.map(y => transformPoint(other.from, y.c));
    for (const x of first) {
      const here = transformPoint(mine.from, x.c);
      for (const [n, y] of second.entries()) {
        const travel = slide + turnA * x.reach + turnB * y.reach, at = there[n]!;
        // Balls this far apart cannot meet within the step.
        if (Math.hypot(here[0] - at[0], here[1] - at[1], here[2] - at[2]) - x.r - y.r - travel > RUNNING_CLEARANCE_M) continue;
        const gapAt = (t: number) => solidGap(x.shape, interpolatePose(mine, t), y.shape, interpolatePose(other, t)).gap;
        let t = 0, gap = gapAt(0);
        for (let stride = 0; t < 1 && gap - RUNNING_CLEARANCE_M <= travel * (1 - t); stride++) {
          // Solids that slide along each other all step long do not count as clear.
          if (stride === 400) return false;
          // Inside the clearance, look again after a quarter of the gap.
          t = Math.min(1, t + Math.max(gap - RUNNING_CLEARANCE_M, gap / 4, 1e-5) / travel);
          const next = gapAt(t);
          if (next < RUNNING_CLEARANCE_M && next < gap - 1e-7) return false;
          gap = next;
        }
      }
    }
    return true;
  };
}

function kneeHousings(chains: Leg[], soles: SoleSurface[][]) {
  const parts = (leg: Leg, sole: SoleSurface[]) => {
    const knee = leg.findIndex(j => j.link.name.endsWith(".knee"));
    const hinge = leg[knee]!, bearing = leg.at(-2)!, shoe = leg.at(-1)!;
    const toe = sole.find(surface => surface.toe)?.toe;
    return {leg, chain: leg.slice(0, knee + 1), pitchIndex: leg.findIndex(j => j.link.name.endsWith(".hip.pitch")),
      pitchChain: leg.slice(0, -1), toe, shapes: {
        shin: bodyLinkShapes(hinge.link), bearing: bodyLinkShapes(bearing.link),
        heel: bodyLinkShapes(shoe.link), toe: toe ? bodyLinkShapes(toe) : [],
      }};
  };
  const left = parts(chains[0]!, soles[0]!), right = parts(chains[1]!, soles[1]!);
  // The heel and pitch bearing share a pivot but rotate on different axes.
  // Cache the same cross-leg solid pairs the scene can hit through the turn.
  const links = ["shin", "bearing", "heel", "toe"] as const;
  const pairs = links.flatMap((a, i) => links.map((b, j) => ({
    a, b, rightFirst: j > i,
    clear: rigidLinkClearance(left.shapes[a], right.shapes[b], RUNNING_CLEARANCE_M),
    swept: sweptClearance(left.shapes[a], right.shapes[b]),
  })));
  const knees = pairs[0]!;
  return {legs: [left, right] as const, clear: knees.clear, swept: knees.swept, pairs};
}
type KneeHousings = ReturnType<typeof kneeHousings>;

// On a slip the gait clock can enter double support while the heel is still
// passing the other shin. Check both paths even in that part of the step.
function clearSlippingShin(body: Body, knees: KneeHousings, soles: SoleSurface[][], previous: LegSample, next: LegSample,
  from: Frame, to: Frame, dt: number, motors: Record<string, number>) {
  const pose = (f: Frame): RigidPose => ({p: f.p.toArray(), q: f.q.toArray()});
  const motion = ({leg, chain, pitchIndex, pitchChain, toe}: KneeHousings["legs"][number]) => {
    const old = angles(leg, previous), q = leg.map(j => motors[j.link.name]!);
    const ankle = forward(leg, from, old, frame());
    const start = (segment: Leg) => pose(forward(segment, from, old, frame()));
    const shin = start(chain), bearing = start(pitchChain), heel = pose(ankle);
    const toeStart = pose(surfaceFrame(ankle, previous, toe));
    const path = (foot: Frame) => ({
      shin: {from: shin, to: pose(forward(chain, to, q, frame()))},
      bearing: {from: bearing, to: pose(forward(pitchChain, to, q, frame()))},
      heel: {from: heel, to: pose(foot)},
      toe: {from: toeStart, to: pose(surfaceFrame(foot, next, toe))},
    });
    return {leg, pitchIndex, kneeIndex: chain.length - 1, old, q, ankle, path, ...path(forward(leg, to, q, frame()))};
  };
  const left = motion(knees.legs[0]), right = motion(knees.legs[1]);
  const blocked = knees.pairs.find(({a, b, swept}) => !swept(left[a], right[b]));
  if (!blocked) return;
  const touching = !blocked.clear(left[blocked.a].from, right[blocked.b].from);
  // Try hip pitch first. When the ankles already touch near a roll stop,
  // bending the knee can still separate them without moving a planted foot.
  const order = blocked.rightFirst ? [right, left] : [left, right];
  for (const joint of ["pitchIndex", "kneeIndex"] as const) for (const moving of order) {
    const {leg, old, q, ankle} = moving;
    const sole = soles[moving === left ? 0 : 1]!;
    const startGap = shoeSupport(sole, ankle, previous, up, -1).y;
    // A clipped step can leave the fitted sole below the slab. Only
    // continue an already requested lift out of that penetration.
    const lifting = touching && startGap < -floorSolveToleranceM &&
      shoeSupport(sole, forward(leg, to, q, frame()), next, up, -1).y > SOLE_FLOOR_MARGIN_M;
    if (startGap <= 0 && !lifting) continue;
    const index = moving[joint], motor = leg[index]!, [lo, hi, rate] = motor.band;
    const desired = q[index]!, start = old[index]!;
    const pitch = leg.length - 2, ankleTarget = q[pitch]!;
    const safe = (angle: number) => {
      q[index] = angle;
      if (lifting) {
        // Counter the pitch correction at the ankle. An otherwise clear
        // knee sweep can drive the toe farther into the floor on the way up.
        const [low, high, speed] = leg[pitch]!.band;
        q[pitch] = bounded(ankleTarget + desired - angle,
          Math.max(low, old[pitch]! - speed * dt), Math.min(high, old[pitch]! + speed * dt));
        for (let i = 1; i < 16; ++i) {
          const u = i / 16, sample = {...previous};
          // Translation along the floor and heading cannot change sole height.
          for (const key of ["z", "roll", "pitch", "time", "blend", "brace"] as const) {
            sample[key] = MathUtils.lerp(previous[key], next[key], u);
          }
          const part = forward(leg, pelvis(body, sample), old.map((x, k) => MathUtils.lerp(x, q[k]!, u)), frame());
          if (shoeSupport(sole, part, sample, up, -1).y < startGap) return false;
        }
      }
      const foot = forward(leg, to, q, frame());
      if (shoeSupport(sole, foot, next, up, -1).y < (lifting ? SOLE_FLOOR_MARGIN_M : 0)) return false;
      const adjusted = moving.path(foot);
      const a = moving === left ? adjusted : left, b = moving === right ? adjusted : right;
      return knees.pairs.every(pair => pair.swept(a[pair.a], b[pair.b]));
    };
    const limits = [Math.max(lo, start - dt * rate), Math.min(hi, start + dt * rate)];
    for (const limit of limits.sort((a, b) => Math.abs(a - desired) - Math.abs(b - desired))) {
      if (!safe(limit)) continue;
      let open = limit, closed = desired;
      // Depart an existing contact at the available rate. A grazing step
      // there can be indistinguishable from closing under the scene sweep.
      for (let n = 0; !touching && n < 9; n++) {
        const mid = (open + closed) / 2;
        if (safe(mid)) open = mid;
        else closed = mid;
      }
      motors[motor.link.name] = open;
      if (lifting) motors[leg[pitch]!.link.name] = q[pitch]!;
      return;
    }
    q[index] = desired;
    q[pitch] = ankleTarget;
  }
}

/** A swing knee can run into the supporting shin while the yawed pelvis passes over the stance foot.
 * Trim the swing hip's pitch within its actual motor travel and leave the load-bearing leg commanded as before.
 * The motion from the accepted pose to the next one counts as well as its end: in a fast turn the swing knee can start
 * on one clear side of the supporting knee and end on the other, and the scene refuses the step that passes through it. */
function clearSwingKnee(knees: KneeHousings, soles: SoleSurface[][], gait: Step, previous: LegSample, next: LegSample,
  from: Frame, to: Frame, dt: number, motors: Record<string, number>) {
  const u = next.time / gait.period, leftPhase = u - Math.floor(u), rightPhase = (u + .5) % 1;
  const side = leftPhase >= gait.duty ? 0 : rightPhase >= gait.duty ? 1 : -1;
  if (side === -1) return;
  const swing = knees.legs[side], stance = knees.legs[1 - side]!;
  const pose = (f: Frame): RigidPose => ({p: f.p.toArray(), q: f.q.toArray()});
  // Relative housing clearance is independent of the translation and turn of their shared pelvis.
  const pelvisFrame = frame();
  const stancePose = pose(forward(stance.chain, pelvisFrame, stance.chain.map(j => motors[j.link.name]!), frame()));
  const target = swing.chain.map(j => motors[j.link.name]!);
  const index = swing.pitchIndex, pitch = swing.chain[index]!;
  const kneeClear = (angle: number) => {
    target[index] = angle;
    const moving = pose(forward(swing.chain, pelvisFrame, target, frame()));
    return side === 0 ? knees.clear(moving, stancePose) : knees.clear(stancePose, moving);
  };
  const swingFrom = pose(forward(swing.chain, from, angles(swing.chain, previous), frame()));
  const stood = {from: pose(forward(stance.chain, from, angles(stance.chain, previous), frame())),
    to: pose(forward(stance.chain, to, stance.chain.map(j => motors[j.link.name]!), frame()))};
  const touching = !(side === 0 ? knees.clear(swingFrom, stood.from) : knees.clear(stood.from, swingFrom));
  const passes = (angle: number) => {
    target[index] = angle;
    const swung = {from: swingFrom, to: pose(forward(swing.chain, to, target, frame()))};
    return side === 0 ? knees.swept(swung, stood) : knees.swept(stood, swung);
  };
  const desired = target[index]!;
  if (kneeClear(desired) && passes(desired)) return;
  // A scheduled swing still belongs to the floor until its actual heel and toe have lifted.
  const shoe = soles[side]!, ankle = frame();
  const before = forward(swing.leg, from, angles(swing.leg, previous), ankle);
  if (shoeSupport(shoe, before, previous, up, -1).y <= 0) return;
  const legTarget = swing.leg.map(j => motors[j.link.name]!);
  const safe = (angle: number) => {
    if (!kneeClear(angle) || !passes(angle)) return false;
    legTarget[index] = angle;
    return shoeSupport(shoe, forward(swing.leg, to, legTarget, ankle), next, up, -1).y >= 0;
  };
  const old = angles(swing.chain, previous)[index]!, [lo, hi, rate] = pitch.band;
  const alternatives = [Math.max(lo, old - rate * dt), Math.min(hi, old + rate * dt)];
  let best = desired, distance = Infinity;
  for (const limit of alternatives) {
    if (!safe(limit)) continue;
    let open = limit, closed = desired;
    // Knees that touch already part as fast as the hip can. The nearest pitch that still parts them would leave along the
    // contact, where rounding decides whether the scene takes the step.
    for (let i = touching ? 9 : 0; i < 9; i++) {
      const mid = (open + closed) / 2;
      if (safe(mid)) open = mid;
      else closed = mid;
    }
    if (Math.abs(open - desired) < distance) {
      best = open;
      distance = Math.abs(open - desired);
    }
  }
  motors[pitch.link.name] = best;
}

function hipHousings(body: Body, chains: Leg[]) {
  const base = bodyLinkShapes(body.links.find(link => link.name === "base")!);
  return chains.map(chain => {
    // The G1 roll housing moves with the hip's pitch and roll, upstream of yaw.
    const pair = chain.slice(0, 2);
    const free = rigidLinkClearance(base, bodyLinkShapes(pair[1]!.link), .000375);
    const neutral = frame(), posed = frame();
    const fixed: RigidPose = {p: [0, 0, 0], q: [0, 0, 0, 1]};
    return (pitch: number, roll: number) => {
      forward(pair, neutral, [pitch, roll], posed);
      return free(fixed, {p: posed.p.toArray(), q: posed.q.toArray()});
    };
  });
}

/** Keep the pelvis clear while turning over a planted leg. With hip pitch and roll
 * fixed at a clear configuration, the other four motors seek the original ankle target. */
function clearPelvis(hipFree: (pitch: number, roll: number) => boolean, chain: Leg, sole: SoleSurface[],
  pelvis: Frame, sample: LegSample, motor: number[], old: number[], dt: number, tractionLost: boolean) {
  const pitch = motor[0]!, desired = motor[1]!;
  if (hipFree(pitch, desired)) return motor;
  const [lo, hi, rate] = chain[1]!.band;
  let free = bounded(0, Math.max(lo, old[1]! - rate * dt), Math.min(hi, old[1]! + rate * dt));
  if (!hipFree(pitch, free)) return motor;
  let closed = desired;
  for (let n = 0; n < 10; n++) {
    const trial = (free + closed) / 2;
    if (hipFree(pitch, trial)) free = trial;
    else closed = trial;
  }
  const target = forward(chain, pelvis, motor, frame()), seed = motor.slice();
  seed[1] = free;
  const fixed = chain.map((joint, i) => i > 1 ? joint : {...joint, band: [seed[i]!, seed[i]!, joint.band[2]] as Band});
  const fitted = reach(fixed, pelvis, target, old, seed, dt, true, tractionLost);
  if (rigidSoleGap(sole, forward(chain, pelvis, fitted, frame())) >= -floorSolveToleranceM) return fitted;
  return supportShoeNormal(fixed, sole, pelvis, sample, fitted, motorBounds(fixed, old, fitted, dt, tractionLost));
}
const rigs = new Map<string, {body: Body; gait: Step; chains: Leg[]; surfaces?: SoleSurface[][];
  knees?: KneeHousings; hips?: ReturnType<typeof hipHousings>}>();
function rig(kind: string) {
  let r = rigs.get(kind);
  if (!r) {
    const body = makers[kind]!(false);
    r = {body, gait: kind === "g1" ? G1_GAIT : OPTIMUS_GAIT, chains: [leg(body, kind, "left"), leg(body, kind, "right")]};
    rigs.set(kind, r);
  }
  if (!r.surfaces && meshesReady(r.body)) {
    r.surfaces = [soleSurfaces(r.body, "left"), soleSurfaces(r.body, "right")];
    if (kind === "optimus") r.knees = kneeHousings(r.chains, r.surfaces);
    if (kind === "g1") r.hips = hipHousings(r.body, r.chains);
  }
  return r;
}

export function nominalLegAngles(kind: string, s: LegSample): LegAngles {
  if (kind === "quad-arm") return nominalPawAngles(s);
  const result: Record<string, number> = {};
  for (const chain of rig(kind).chains) {
    const q = angles(chain, s);
    chain.forEach((j, i) => { result[j.link.name] = q[i]!; });
  }
  return result;
}

/** A stance foot retains its horizontal position and heading through the measured chassis step.
 * Swing follows the authored height, pitch and toe action and lands along the measured turn.
 * Saturated tangential motion follows the open-loop drive. The G1 still supports its soles vertically. */
export function driveStance(kind: string, previous: LegSample, next: LegSample, dt: number, tractionLost: boolean,
  legContact?: LegContactRelief): LegAngles {
  const body = kind === "quad-arm" ? quadStanceRig().body : rig(kind).body;
  const from = pelvis(body, previous), to = pelvis(body, next);
  const clock = next.time - previous.time;
  const da = Math.atan2(Math.sin(next.yaw - previous.yaw), Math.cos(next.yaw - previous.yaw));
  // SE(2) logarithm of the actual root increment in the old chassis frame.
  const mid = previous.yaw + da / 2, dx = next.x - previous.x, dy = next.y - previous.y;
  const sinc = (x: number) => Math.abs(x) < 1e-7 ? 1 : Math.sin(x) / x;
  const fwd = (Math.cos(mid) * dx + Math.sin(mid) * dy) / sinc(da / 2);
  const left = (-Math.sin(mid) * dx + Math.cos(mid) * dy) / sinc(da / 2);
  // Replace the straight swing by the same phase on the measured SE(2) arc,
  // including the different radii of the inside and outside feet.
  const steerSwing = (target: Vector3, stride: number, along = stride) => {
    if (clock <= 1e-8) return 0;
    const denom = Math.max(body.speed * clock, Math.hypot(fwd, left));
    if (denom <= 1e-8) return 0;
    const ticksAhead = along / denom, turn = bounded(da * ticksAhead, -Math.PI / 2, Math.PI / 2);
    const half = turn / 2, extent = ticksAhead * sinc(half);
    const offsetX = extent * (fwd * Math.cos(half) - left * Math.sin(half));
    const offsetLeft = extent * (fwd * Math.sin(half) + left * Math.cos(half));
    const local = scratch.copy(target).sub(new Vector3(next.x, next.z, -next.y)).applyAxisAngle(up, -next.yaw);
    local.x -= stride;
    local.applyAxisAngle(up, turn);
    local.x += offsetX;
    local.z -= offsetLeft;
    local.applyAxisAngle(up, next.yaw);
    target.x = next.x + local.x;
    target.z = -next.y + local.z;
    return turn;
  };
  if (kind === "quad-arm") return drivePaws(previous, next, from, to, dt, tractionLost, steerSwing, legContact);
  const {gait, chains, surfaces, knees, hips} = rig(kind);
  const lateral = new Vector3(Math.sin(next.yaw), 0, Math.cos(next.yaw));
  const result: Record<string, number> = {};
  for (const [side, chain] of chains.entries()) {
    const old = angles(chain, previous), nominal = angles(chain, next, true);
    let motor: number[];
    if (tractionLost) {
      const was = angles(chain, previous, true);
      motor = old.map((v, i) => {
        const [lo, hi, speed] = chain[i]!.band;
        return bounded(v + bounded(nominal[i]! - was[i]!, -speed * dt, speed * dt), lo, hi);
      });
    } else {
      const goal = forward(chain, to, nominal, frame());
      const u = next.time / gait.period + side / 2, prior = previous.time / gait.period + side / 2;
      const phase = u - Math.floor(u);
      const planned = Math.floor(u) === Math.floor(prior) && prior - Math.floor(prior) < gait.duty && phase < gait.duty;
      const planted = forward(chain, from, old, frame()), nominalQ = goal.q.clone();
      goal.q.premultiply(rotation.setFromAxisAngle(up, heading(planted.q) - heading(goal.q)));
      const pivot = surfaces ? solePivot(surfaces[side]!, planted, goal, previous, next) : undefined;
      if (planned || (pivot && pivot.ga <= SOLE_FLOOR_MARGIN_M)) {
        goal.p.x += (pivot?.before ?? planted.p).x - (pivot?.after ?? goal.p).x;
        goal.p.z += (pivot?.before ?? planted.p).z - (pivot?.after ?? goal.p).z;
        // A stance target can meet the surveyed slab by rotating its real motors. When
        // lifting, keep the material from scraping sideways until the sole actually clears it.
        if (pivot && pivot.ga <= SOLE_FLOOR_MARGIN_M) {
          // While braking, even an authored swing can aim an articulated toe below the slab.
          const throughFloor = kind === "optimus" && pivot.gb < 0;
          if (throughFloor || (phase < gait.duty && Math.abs(pivot.gb) <= 0.025)) goal.p.y -= pivot.gb;
        }
      } else if (clock > 1e-8) {
        goal.q.copy(nominalQ);
        const stride = foot(u, gait)[0] * next.blend;
        const track = goal.p.dot(lateral);
        let turn = steerSwing(goal.p, stride);
        // A sidestep can leave the planted ankle off its nominal track. Keep
        // this phase's gait width between the swing target and that actual ankle.
        const outward = side === 0 ? -1 : 1, other = chains[1 - side]!;
        const supportPose = forward(other, from, angles(other, previous), frame());
        const support = supportPose.p.dot(lateral);
        const nominalSupport = forward(other, to, angles(other, next, true), frame()).p.dot(lateral);
        const width = outward * (track - nominalSupport);
        const steeredTrack = goal.p.dot(lateral);
        let shortfall = 0;
        if (kind === "optimus" && outward * left > 0 && Math.floor(u) !== Math.floor(prior)) {
          // As the body moves away from the trailing hip, the planted ankle must
          // cover the next stance's lateral displacement within its roll stop.
          // The chord of the remaining hip rotation bounds that ankle travel.
          const hipRoll = chain[1]!, rollStop = hipRoll.band[side === 0 ? 1 : 0];
          const remainingTravel = 2 * hipRoll.origin.distanceTo(planted.p) * Math.sin(Math.abs(old[1]! - rollStop) / 2);
          const stanceTravel = Math.min(OPTIMUS_LATERAL_STANCE_M, Math.abs(left / clock) * gait.period * gait.duty);
          shortfall = stanceTravel - remainingTravel;
        }
        const missing = Math.max(outward * track, outward * support + width) - outward * goal.p.dot(lateral);
        if (missing > 0) goal.p.addScaledVector(lateral, outward * missing);
        if (kind === "g1") {
          // Use the peak foot speed of this same gait as the limit on a lateral
          // correction. A new turn can move the landing site in one controller
          // tick, but the airborne ankle has to travel there over the swing.
          const travel = (1 + 1 / gait.duty) * gait.stride * clock / ((1 - gait.duty) * gait.period);
          const across = goal.p.dot(lateral) - planted.p.dot(lateral);
          goal.p.addScaledVector(lateral, bounded(across, -travel, travel) - across);
          if (outward * (planted.p.dot(lateral) - support) < width) {
            // Extract the shoe sideways before rotating its toe past the supporting shin.
            turn = heading(planted.q) - heading(goal.q);
          } else if (outward * turn > 0) turn = 0;
        }
        if (kind === "optimus" && da) {
          // The standing leg turns across the body as the pelvis rotates over
          // its planted shoe. Allow for the lateral sweep of half a stride
          // from landing to midstance when choosing the other shoe's track.
          const halfStanceTurn = Math.min(Math.PI / 2, Math.abs(da / clock) * gait.duty * gait.period / 2);
          const turnWidth = gait.stride / 2 * Math.sin(halfStanceTurn);
          const turnClearance = turnWidth - outward * (goal.p.dot(lateral) - track);
          if (turnClearance > 0) goal.p.addScaledVector(lateral, outward * turnClearance);
          // Toe-out remains possible. Pointing the arriving shoe across the
          // other knee would put its flexed shin inside the supporting leg.
          if (outward * turn > 0) turn = 0;
        }
        goal.q.premultiply(rotation.setFromAxisAngle(up, turn));
        if (shortfall > 0 && surfaces) {
          // The trailing shoe must follow the chassis across the aisle before it
          // lands. Forcing it to the nominal outboard track consumes the stance
          // hip's roll travel. Keep real shoe clearance at the steered touchdown.
          const outside = shoeSupport(surfaces[1 - side]!, supportPose, previous, lateral, outward);
          const inside = shoeSupport(surfaces[side]!, goal, next, lateral, -outward);
          const clearance = outward * inside.sub(outside).dot(lateral);
          const correction = Math.min(shortfall, clearance - SOLE_FLOOR_MARGIN_M, outward * (goal.p.dot(lateral) - steeredTrack));
          if (correction > 0) goal.p.addScaledVector(lateral, -outward * correction);
        }
      } else goal.q.copy(nominalQ);
      motor = reach(chain, to, goal, old, nominal, dt, true);
      if (kind === "g1" && pivot) {
        // A nearly extended knee has two local IK branches. Try continuity
        // from the accepted motors when the authored seed misses its target.
        const error = (q: number[]) => poseErrorSquared(forward(chain, to, q, frame()), goal);
        const miss = error(motor);
        if (miss > 1e-8) {
          const continuation = reach(chain, to, goal, old, old, dt, true);
          if (error(continuation) < miss) motor = continuation;
        }
      }
    }
    if (kind === "optimus" && surfaces && legContact?.leg === (side === 0 ? "left.toe" : "right.toe")) {
      // An elevated toe can catch a caster while the chassis is already trying to
      // withdraw. Move the swing foot off that surface before resuming its arc.
      const held = forward(chain, from, old, frame());
      if (shoeSupport(surfaces[side]!, held, previous, up, -1).y > SOLE_FLOOR_MARGIN_M) {
        const [x, y, z] = legContact.normal;
        const away = new Vector3(x, z, -y);
        held.p.addScaledVector(away, Math.min(.01, body.speed * dt));
        motor = reach(chain, to, held, old, old, dt, true, tractionLost);
      }
    }
    if (surfaces) {
      const sole = surfaces[side]!, tip = forward(chain, to, motor, frame());
      const surfaceGap = () => kind === "g1" ? rigidSoleGap(sole, tip) : shoeSupport(sole, tip, next, up, -1).y;
      let gap = surfaceGap();
      if (gap < -floorSolveToleranceM) {
        // A sliding shoe still carries normal load. Lift its lowest CAD point
        // through the real joints, retaining its free tangential pose and,
        // under lost traction, the hip yaw supplied by the open-loop drive.
        const goal = {p: tip.p.clone(), q: tip.q.clone()};
        for (let n = 0; n < 3 && gap < -floorSolveToleranceM; n++) {
          goal.p.y -= gap;
          const supported = reach(chain, to, goal, old, motor, dt, true, tractionLost);
          forward(chain, to, supported, tip);
          const nextGap = surfaceGap();
          if (nextGap <= gap) break;
          motor = supported;
          gap = nextGap;
        }
        if (kind === "optimus" && gap < -floorSolveToleranceM)
          motor = supportShoeNormal(chain, sole, to, next, motor, motorBounds(chain, old, motor, dt, tractionLost));
      }
    }
    if (hips && surfaces) motor = clearPelvis(hips[side]!, chain, surfaces[side]!, to, next, motor, old, dt, tractionLost);
    chain.forEach((j, i) => { result[j.link.name] = motor[i]!; });
  }
  if (kind === "optimus" && surfaces && !tractionLost && clock > 1e-8)
    exchangeSaturatedSupport(chains, surfaces, gait, from, to, previous, next, dt, result);
  if (kind === "optimus" && surfaces && clock > 1e-8)
    clearClosingShoes(chains, surfaces, gait, from, to, previous, next, dt, result, tractionLost);
  if (knees && surfaces && clock > 1e-8) clearSwingKnee(knees, surfaces, gait, previous, next, from, to, dt, result);
  if (knees && surfaces && tractionLost && clock > 1e-8)
    clearSlippingShin(body, knees, surfaces, previous, next, from, to, dt, result);
  return result;
}
