import {MathUtils, Quaternion, Vector3} from "three";
import {foot, makers, reach, TROT, type MotorAngles} from "../figures/bodies";
import type {LegSample} from "./stance_drive";
import {SOLE_FLOOR_MARGIN_M} from "./sole_contact";
import {bodyLinkShapes, solidGap} from "./spatial_contacts";

type Frame = {p: Vector3; q: Quaternion};
const axisX = new Vector3(1, 0, 0), axisZ = new Vector3(0, 0, 1), down = new Vector3(0, -1, 0);
const lever = new Vector3(), jointRotation = new Quaternion();

function makeRig() {
  const body = makers["quad-arm"]!(false);
  const legs = body.links.filter(link => link.name.endsWith(".hip")).map(hip => {
    const legName = hip.name.slice(0, -4);
    const thigh = body.links.find(link => link.name === legName + ".thigh")!;
    const shank = body.links.find(link => link.name === legName + ".shank")!;
    const paw = shank.parts.find(p => p.s === "ball" && p.m === "rubber")!;
    const collar = bodyLinkShapes({...shank, parts: shank.parts.filter(p => p.s === "ring")})[0];
    if (collar?.kind !== "cylinder") throw new Error(`${legName}: missing ankle collar`);
    // Express the fitted ring in the paw frame, whose origin is the rubber centre.
    const offset = new Vector3(...collar.c).sub(new Vector3(...paw.p));
    collar.c = offset.toArray();
    const reachM = offset.length() + Math.hypot(collar.halfHeight, Math.max(collar.rTop, collar.rBottom));
    const joints = [hip, thigh, shank];
    const dt = TROT.period / 256;
    let kneeMin = Infinity, kneeMax = -Infinity;
    const jointRates = joints.map(() => 0);
    for (let i = 0; i < 256; ++i) {
      const time = i * dt, knee = shank.turn!(time);
      kneeMin = Math.min(kneeMin, knee);
      kneeMax = Math.max(kneeMax, knee);
      joints.forEach((joint, j) => {
        jointRates[j] = Math.max(jointRates[j]!, Math.abs(joint.turn!(time + dt) - joint.turn!(time)) / dt);
      });
    }
    return {joints, hip: new Vector3(...hip.at), thigh: new Vector3(...thigh.at),
      shank: new Vector3(...shank.at), paw: new Vector3(...paw.p), radius: paw.d[0], kneeMin, kneeMax,
      collar, reachM, rate: Math.max(...jointRates), jointRates,
      // The chassis builder places diagonally opposite legs in the same support phase.
      phase: (hip.at[0] < 0) !== (hip.at[2] > 0) ? 0.5 : 0};
  });
  return {body, legs};
}
let rig: ReturnType<typeof makeRig> | undefined;
type PawLeg = ReturnType<typeof makeRig>["legs"][number];
export const quadStanceRig = () => rig ??= makeRig();

function angles(leg: PawLeg, sample: LegSample, nominal: boolean) {
  return leg.joints.map(j => (!nominal ? sample.angles?.[j.name] : undefined) ??
    MathUtils.lerp(j.turn!(0), j.turn!(sample.time), sample.blend));
}

export function nominalPawAngles(sample: LegSample): MotorAngles {
  const result: Record<string, number> = {};
  for (const leg of quadStanceRig().legs) {
    const q = angles(leg, sample, true);
    leg.joints.forEach((joint, i) => { result[joint.name] = q[i]!; });
  }
  return result;
}

function pawFrame(leg: PawLeg, base: Frame, joints: number[]): Frame {
  const p = leg.hip.clone().applyQuaternion(base.q).add(base.p), q = base.q.clone();
  for (const [i, segment] of [leg.thigh, leg.shank, leg.paw].entries()) {
    q.multiply(jointRotation.setFromAxisAngle(i === 0 ? axisX : axisZ, joints[i]!));
    p.add(lever.copy(segment).applyQuaternion(q));
  }
  return {p, q};
}

/** Initial paw displacement along a separating direction from each of the three
 * proposed motor increments. Common chassis motion cancels between paws. */
function pawJointMotionAlong(leg: PawLeg, base: Frame, old: number[], goal: MotorAngles, tip: Vector3, normal: Vector3) {
  const pivot = leg.hip.clone().applyQuaternion(base.q).add(base.p), rotation = base.q.clone();
  const axis = new Vector3(), radius = new Vector3();
  const terms = [0, 0, 0];
  for (const [i, segment] of [leg.thigh, leg.shank, leg.paw].entries()) {
    const jointAxis = i === 0 ? axisX : axisZ;
    axis.copy(jointAxis).applyQuaternion(rotation);
    terms[i] = (goal[leg.joints[i]!.name]! - old[i]!) * axis.cross(radius.subVectors(tip, pivot)).dot(normal);
    rotation.multiply(jointRotation.setFromAxisAngle(jointAxis, old[i]!));
    pivot.add(lever.copy(segment).applyQuaternion(rotation));
  }
  return terms;
}

function pawMotionAlong(leg: PawLeg, base: Frame, old: number[], goal: MotorAngles, tip: Vector3, normal: Vector3) {
  const [t0, t1, t2] = pawJointMotionAlong(leg, base, old, goal, tip, normal);
  return t0! + t1! + t2!;
}

function solvePaw(leg: PawLeg, base: Frame, target: Vector3, old: number[], maxStep: number) {
  const local = target.clone().sub(base.p).applyQuaternion(jointRotation.copy(base.q).invert()).sub(leg.hip);
  const arm = leg.thigh.z, depth = Math.sqrt(Math.max(0, local.y ** 2 + local.z ** 2 - arm ** 2));
  const roll = Math.atan2(local.z, local.y) - Math.atan2(arm, -depth);
  const l1 = -leg.shank.y, l2 = -leg.paw.y;
  // The modeled ball screw is sized for the fitted knee's original stroke.
  const knee = MathUtils.clamp(reach(l1, l2, local.x, -depth, leg.kneeMax > 0 ? 1 : -1)[1], leg.kneeMin, leg.kneeMax);
  const pitch = Math.atan2(local.x, depth) - Math.atan2(l2 * Math.sin(knee), l1 + l2 * Math.cos(knee));
  return [Math.atan2(Math.sin(roll), Math.cos(roll)), pitch, knee]
    .map((a, i) => old[i]! + MathUtils.clamp(a - old[i]!, -maxStep, maxStep));
}

// Preserve the support normal even when tangential traction is exhausted or
// a finite knee stroke makes a requested tangential position unreachable.
function obeyFloor(leg: PawLeg, base: Frame, q: number[], old: number[], maxStep: number) {
  for (let attempt = 0; attempt < 3; ++attempt) {
    const height = pawFrame(leg, base, q).p.y, correction = leg.radius - height;
    if (correction < 1e-7) break;
    const bounds = q.map((_, i) => [Math.max(old[i]! - maxStep, i === 2 ? leg.kneeMin : -Infinity),
      Math.min(old[i]! + maxStep, i === 2 ? leg.kneeMax : Infinity)] as const);
    const normal = q.map((a, i) => {
      const trial = q.slice();
      trial[i] = a + 1e-6;
      const dv = (pawFrame(leg, base, trial).p.y - height) * 1e6;
      return (dv > 0 && a >= bounds[i]![1]) || (dv < 0 && a <= bounds[i]![0]) ? 0 : dv;
    });
    const norm = normal.reduce((sum, v) => sum + v * v, 0);
    if (norm < 1e-10) break;
    q.forEach((a, i) => { q[i] = MathUtils.clamp(a + correction * normal[i]! / norm, ...bounds[i]!); });
  }
}

const cycloid = (s: number) => s - Math.sin(2 * Math.PI * s) / (2 * Math.PI);

/** Measured non-floor contact on one quadruped leg; `normal` is in kitchen axes pointing away from the obstacle. */
export type LegContactRelief = { leg: string; normal: readonly [number, number, number] };

/** Stance follows the last admitted rubber material point. Swing lands the
 * same paw on the signed chassis arc. A traction-limited drive keeps slipping. */
export function drivePaws(previous: LegSample, next: LegSample, from: Frame, to: Frame, dt: number,
  lostTraction: boolean, steerSwing: (p: Vector3, stride: number, along?: number) => number,
  legContact?: LegContactRelief): MotorAngles {
  const result: Record<string, number> = {}, legs = quadStanceRig().legs;
  const feet = legs.map(leg => {
    const q = angles(leg, previous, false);
    return {leg, q, paw: pawFrame(leg, from, q)};
  });
  for (const {leg, q: old, paw: oldPaw} of feet) {
    const nominal = angles(leg, next, true);
    const maxStep = leg.rate * Math.max(dt, next.time - previous.time);
    let q: number[];
    const contactRelief = legContact && leg.joints[0]!.name === legContact.leg + ".hip";
    if (contactRelief) {
      // Unload and retract only the blocked leg along the chassis step and measured 3D contact normal
      // while the other three legs keep their ordinary floor support.
      const nThree = new Vector3(legContact.normal[0], legContact.normal[2], -legContact.normal[1]);
      const nLen = nThree.length();
      if (nLen > 1e-6) nThree.divideScalar(nLen);
      const reliefM = Math.min(0.025, 0.45 * dt);
      const target = oldPaw.p.clone().add(to.p).sub(from.p).addScaledVector(nThree, reliefM);
      const liftFloor = leg.radius + SOLE_FLOOR_MARGIN_M + 0.008;
      target.y = nThree.y >= -0.15
        ? MathUtils.clamp(Math.max(target.y, oldPaw.p.y + 0.008, liftFloor), liftFloor, leg.radius + TROT.lift)
        : MathUtils.clamp(target.y, leg.radius + SOLE_FLOOR_MARGIN_M + 0.002, leg.radius + TROT.lift);
      const side = Math.sign(leg.hip.z), lateral = new Vector3(Math.sin(next.yaw), 0, Math.cos(next.yaw));
      const across = (target.x - next.x) * lateral.x + (target.z + next.y) * lateral.z;
      target.addScaledVector(lateral, side * Math.max(0, leg.radius - side * across));
      for (const other of feet) {
        if (Math.sign(other.leg.hip.z) === side) continue;
        const gap = leg.radius + other.leg.radius + SOLE_FLOOR_MARGIN_M;
        if (Math.abs(target.y - other.paw.p.y) >= gap) continue;
        const dx = target.x - other.paw.p.x, dz = target.z - other.paw.p.z;
        const forward = dx * lateral.z - dz * lateral.x;
        if (Math.abs(forward) >= gap) continue;
        const width = Math.sqrt(gap * gap - forward * forward);
        const outward = side * (dx * lateral.x + dz * lateral.z);
        target.addScaledVector(lateral, side * Math.max(0, width - outward));
      }
      q = solvePaw(leg, to, target, old, maxStep);
    } else if (lostTraction) {
      // Unload the old planted error over one swing. An airborne paw can
      // return to the commanded gait more directly as its load clears.
      // Without position feedback a braked turn drives the rear paw into
      // the front ankle. Keep the correction within each motor's rate.
      const prior = angles(leg, previous, true);
      const planted = -Math.expm1(-dt / (TROT.period * (1 - TROT.duty)));
      const lift = MathUtils.clamp((oldPaw.p.y - leg.radius) / TROT.lift, 0, 1);
      const settle = MathUtils.lerp(planted, 1, lift);
      q = old.map((a, i) => {
        const step = nominal[i]! - prior[i]! + settle * (prior[i]! - a);
        const limit = leg.jointRates[i]! * dt;
        return a + MathUtils.clamp(step, -limit, limit);
      });
      q[2] = MathUtils.clamp(q[2]!, leg.kneeMin, leg.kneeMax);
    } else {
      const proposed = pawFrame(leg, to, nominal);
      const u = next.time / TROT.period + leg.phase;
      const [stride, lift] = foot(u, TROT);
      const phase = u - Math.floor(u), support = phase < TROT.duty;
      const target = proposed.p.clone();
      target.y = leg.radius + lift * next.blend;
      const settling = next.blend < previous.blend && oldPaw.p.y < 2 * leg.radius && target.y <= oldPaw.p.y;
      if (support || settling || (oldPaw.p.y <= leg.radius + SOLE_FLOOR_MARGIN_M && target.y <= leg.radius + SOLE_FLOOR_MARGIN_M)) {
        // A sphere rolls as the shank rotates. Keep the same material point at
        // the midpoint of each interval and iterate the resulting three-axis IK.
        const oldDown = down.clone().applyQuaternion(jointRotation.copy(oldPaw.q).invert());
        let orientation = proposed.q;
        q = old;
        for (let i = 0; i < 3; ++i) {
          const point = down.clone().applyQuaternion(jointRotation.copy(orientation).invert()).add(oldDown).normalize().multiplyScalar(leg.radius);
          const step = point.clone().applyQuaternion(oldPaw.q).sub(point.applyQuaternion(orientation));
          target.x = oldPaw.p.x + step.x;
          target.z = oldPaw.p.z + step.z;
          q = solvePaw(leg, to, target, old, maxStep);
          orientation = pawFrame(leg, to, q).q;
        }
      } else {
        // A swing begins at the last accepted paw, including after a reversal
        // or a step shortened by a real obstacle. Predict touchdown from this
        // chassis twist and advance through the remaining part of the cycloid.
        const clock = next.time - previous.time;
        const prior = MathUtils.clamp((phase - TROT.duty - clock / TROT.period) / (1 - TROT.duty), 0, 1);
        const current = MathUtils.clamp((phase - TROT.duty) / (1 - TROT.duty), 0, 1);
        const gain = (cycloid(current) - cycloid(prior)) / Math.max(1e-9, 1 - cycloid(prior));
        const remaining = (1 - phase) * TROT.period;
        const touchdown = (TROT.stride * 0.5 + remaining * quadStanceRig().body.speed) * next.blend;
        steerSwing(target, stride * next.blend, touchdown);
        // Place the swinging paw on its own side. Once the rubber lands the
        // world-space contact stays planted while the chassis turns above it.
        const side = Math.sign(leg.hip.z), lateral = new Vector3(Math.sin(next.yaw), 0, Math.cos(next.yaw));
        const across = (target.x - next.x) * lateral.x + (target.z + next.y) * lateral.z;
        target.addScaledVector(lateral, side * Math.max(0, leg.radius - side * across));
        target.x = MathUtils.lerp(oldPaw.p.x, target.x, gain);
        target.z = MathUtils.lerp(oldPaw.p.z, target.z, gain);
        for (const other of feet) {
          if (Math.sign(other.leg.hip.z) === side) continue;
          const gap = leg.radius + other.leg.radius + SOLE_FLOOR_MARGIN_M;
          if (Math.abs(target.y - other.paw.p.y) >= gap) continue;
          const dx = target.x - other.paw.p.x, dz = target.z - other.paw.p.z;
          const forward = dx * lateral.z - dz * lateral.x;
          if (Math.abs(forward) >= gap) continue;
          const width = Math.sqrt(gap * gap - forward * forward);
          const outward = side * (dx * lateral.x + dz * lateral.z);
          target.addScaledVector(lateral, side * Math.max(0, width - outward));
        }
        q = solvePaw(leg, to, target, old, maxStep);
      }
    }
    obeyFloor(leg, to, q, old, maxStep);
    leg.joints.forEach((joint, i) => { result[joint.name] = q[i]!; });
  }
  const normal = new Vector3();
  for (let i = 0; i < feet.length; i++) for (let j = i + 1; j < feet.length; j++) {
    const a = feet[i]!, b = feet[j]!;
    normal.subVectors(a.paw.p, b.paw.p);
    const reach = Math.max(a.leg.reachM + b.leg.radius, b.leg.reachM + a.leg.radius);
    if (normal.lengthSq() > (reach + SOLE_FLOOR_MARGIN_M) ** 2) continue;
    let gap = normal.length() - a.leg.radius - b.leg.radius;
    let pointA = a.paw.p, pointB = b.paw.p;
    // A tucked paw can hit the opposite steel collar before the rubber
    // spheres meet. Use the actual witness point for the collar's lever.
    for (const [ankle, foot] of [[a, b], [b, a]] as const) {
      const {p, q} = ankle.paw, centre = foot.paw.p;
      const hit = solidGap(ankle.leg.collar, {p: p.toArray(), q: q.toArray()},
        {kind: "sphere", c: centre.toArray(), r: foot.leg.radius}, null);
      if (hit.gap >= gap) continue;
      gap = hit.gap;
      normal.fromArray(hit.n).multiplyScalar(ankle === a ? 1 : -1);
      pointA = ankle === a ? new Vector3(...hit.pa) : a.paw.p;
      pointB = ankle === b ? new Vector3(...hit.pa) : b.paw.p;
    }
    if (gap > SOLE_FLOOR_MARGIN_M) continue;
    const aTravel = pawMotionAlong(a.leg, from, a.q, result, pointA, normal);
    const bTravel = -pawMotionAlong(b.leg, from, b.q, result, pointB, normal);
    if (aTravel + bTravel >= 0) continue;
    // Near touching rubber, a safe end pose may still cross the neighbour
    // at the beginning of the motor sweep. Let the leg moving apart lead.
    let remainingTravel = aTravel + bTravel;
    const held = new Set<typeof a>();
    for (const [foot, travel] of [[a, aTravel], [b, bTravel]] as const) {
      const clearance = foot.leg.radius + SOLE_FLOOR_MARGIN_M;
      if (travel >= 0 || foot.paw.p.y <= clearance || pawFrame(foot.leg, to, foot.q).p.y <= clearance) continue;
      foot.leg.joints.forEach((joint, k) => { result[joint.name] = foot.q[k]!; });
      held.add(foot);
      remainingTravel -= travel;
    }
    // If grounded paw motion still closes the gap (e.g. fore/aft pitch unwinding faster
    // than lateral hip roll after a sidestep), hold only the closing joint axes while
    // allowing separating axes such as hip abduction to open the gap.
    if (remainingTravel < 0) {
      const opp = normal.clone().negate();
      for (const [foot, dir, point] of [[a, normal, pointA], [b, opp, pointB]] as const) {
        if (held.has(foot)) continue;
        const terms = pawJointMotionAlong(foot.leg, from, foot.q, result, point, dir);
        const q = foot.leg.joints.map((joint, k) => (terms[k]! < 0 ? foot.q[k]! : result[joint.name]!));
        const maxStep = foot.leg.rate * Math.max(dt, next.time - previous.time);
        obeyFloor(foot.leg, to, q, foot.q, maxStep);
        foot.leg.joints.forEach((joint, k) => { result[joint.name] = q[k]!; });
      }
    }
  }
  return result;
}
