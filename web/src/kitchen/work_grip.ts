import { MathUtils, Object3D, Quaternion, Vector3 } from "three";
import type { Axis, Body, Link, Part } from "../figures/bodies";
import { solve6 } from "../figures/g1";
import { G1_JOINTS } from "../figures/g1_model";
import { QUAD_ARM, QUAD_ARM_JOINTS, quadArmOpeningForHandle, quadArmReach } from "../figures/quad-arm";
import { meshesReady, solid } from "../figures/three-kit";
import type { ContactPoint } from "./spatial_contacts";

export const HANDLE_TOLERANCE_M = 0.012;
/** A grip asked to open by more than this first opens about what it holds, before it moves (see `set`). */
const OPEN_FIRST_M = 0.001;
export type WorkToolKind = "pinch" | "palm-support";
type SurfaceStep = {contact: ContactPoint; travelM: number};
export interface WorkGripOptions {
  precision?: "approach" | "carry";
  /** On a released target, drive the working joints back to the current gait at their motor rates. */
  returnToGait?: boolean;
  /** Cartesian stopping tolerance for a tool with a short measured stroke. */
  positionToleranceM?: number;
  /** Desired wrist tool orientation in the Three.js world frame. */
  attitude?: Quaternion;
  /** The target is at most a few centimetres away and the hand has to go straight there: solve the arm's joints together. */
  shortStep?: boolean;
  /** The shoulder keeps its roll, so that the upper arm does not swing into the trunk. */
  keepRoll?: boolean;
  /** Measured contacts between two links of this robot at the last accepted step. */
  selfContacts?: readonly ContactPoint[];
  /** Measured rigid fixture contacts on links of this robot at the last accepted step. */
  fixtureContacts?: readonly ContactPoint[];
  /** Surface-normal travel requested at the accepted shell and two linings of an unloaded pinch. */
  seatContacts?: readonly [SurfaceStep, SurfaceStep, SurfaceStep];
  /** Hold Optimus's chest turn on its pelvis from this step until the grip has returned to the gait, at `chestTurn`
   * or square to the pelvis. A robot standing in FrankenSim's world is held so (`KitchenCadFleet.setWorkTarget`); a
   * drawn robot's chest is otherwise the gait's. */
  holdChest?: boolean;
  /** Optimus's held chest turn on its pelvis [rad], positive to its left. Without one the chest turns square to the
   * pelvis. */
  chestTurn?: number;
}
export interface WorkGripSnapshot {
  readonly rig: symbol;
  readonly hand: number;
  readonly activeMask: number;
  readonly freeClearMask?: number;
  readonly angles: readonly (readonly number[])[];
  readonly waistPitch?: number;
  readonly waistYaw?: number;
  readonly carryAttitude?: readonly [number, number, number, number];
  readonly letGo?: { readonly centre: readonly [number, number, number]; readonly across: readonly [number, number, number] };
}
export interface WorkJointMargin {
  readonly name: string;
  readonly angleRad: number;
  readonly lowRad: number;
  readonly highRad: number;
  readonly marginRad: number;
  readonly side: "low" | "high";
}
export interface WorkJointMargins {
  readonly hand: "right" | "left" | "arm";
  readonly active: boolean;
  readonly minMarginRad: number;
  readonly limitingJoint: string;
  readonly joints: readonly WorkJointMargin[];
}
type Side = "right" | "left";
type Posed = { link: Link; node: Object3D; set: Quaternion };
type Drive = { posed: Posed; axis: Vector3; low: number; high: number; speed: number; angle: number; gait: Quaternion };
const axes = {x: new Vector3(1, 0, 0), y: new Vector3(0, 1, 0), z: new Vector3(0, 0, 1)};
const rotation = new Quaternion();
const reachFrame = new Quaternion().setFromAxisAngle(axes.z, -Math.PI / 2);
const origin = new Vector3(), end = new Vector3(), aim = new Vector3(), toEnd = new Vector3();
const direction = new Vector3(), axis = new Vector3(), cross = new Vector3();
const leftPad = new Vector3(), rightPad = new Vector3(), centre = new Vector3();
const indexOffset = new Vector3(), thumbOffset = new Vector3();
const closing = new Vector3();

function driving(p: Posed, low: number, high: number, speed: number): Drive {
  return { posed: p, axis: axes[p.link.joint as Axis], low, high, speed, angle: 0, gait: new Quaternion() };
}

function apply(drive: Drive, angle: number) {
  drive.posed.node.quaternion.copy(drive.posed.set).multiply(rotation.setFromAxisAngle(drive.axis, angle));
}

function motorAngle(drive: Drive, pose = drive.posed.node.quaternion) {
  rotation.copy(drive.posed.set).invert().multiply(pose);
  return 2 * Math.atan2(rotation.x * drive.axis.x + rotation.y * drive.axis.y + rotation.z * drive.axis.z, rotation.w);
}

function slew(drive: Drive, desired: number, dt: number) {
  drive.angle += MathUtils.clamp(desired - drive.angle, -drive.speed * dt, drive.speed * dt);
  apply(drive, drive.angle);
}

/** Differential wrist motion at measured material points. Orthogonalize each contact row
 * against the preceding rows so seating one lining preserves the rigid clearance and the
 * other lining's support. Scale the whole step to the first actual motor limit. */
function seatFingertips(arm: Drive[], contacts: NonNullable<WorkGripOptions["seatContacts"]>, dt: number) {
  const delta = arm.map(() => 0), basis: number[][] = [];
  const dot = (a: number[], b: number[]) => a.reduce((sum, x, i) => sum + x * b[i]!, 0);
  const rows = contacts.map(({contact, travelM}) => {
    const [x, y, z] = contact.point, [nx, ny, nz] = contact.normal;
    return {point: new Vector3(x, z, -y), normal: new Vector3(nx, nz, -ny), travelM};
  });
  // The two local surface normals on the bar also measure its axial direction.
  // Keep the material grasp centre at its axial station while the wrist rolls.
  const along = new Vector3().crossVectors(rows[0]!.normal, rows[2]!.normal);
  if (along.lengthSq() > 1e-8) rows.push({
    point: rows[1]!.point.clone().lerp(rows[2]!.point, .5), normal: along.normalize(), travelM: 0,
  });
  for (const {point, normal, travelM} of rows) {
    const row = arm.map(drive => {
      drive.posed.node.getWorldPosition(origin);
      axis.copy(drive.axis).applyQuaternion(drive.posed.node.getWorldQuaternion(rotation));
      return normal.dot(cross.crossVectors(axis, aim.subVectors(point, origin)));
    });
    const free = row.slice();
    for (const q of basis) {
      const coefficient = dot(free, q);
      for (let i = 0; i < free.length; i++) free[i] = free[i]! - coefficient * q[i]!;
    }
    const norm = Math.sqrt(dot(free, free));
    if (norm < 1e-7) return;
    const q = free.map(x => x / norm), correction = (travelM - dot(row, delta)) / norm;
    for (let i = 0; i < delta.length; i++) delta[i] = delta[i]! + correction * q[i]!;
    basis.push(q);
  }
  let fraction = 1;
  for (const [i, d] of arm.entries()) {
    const angle = delta[i]!, room = angle > 0 ? d.high - d.angle : d.angle - d.low;
    if (angle) fraction = Math.min(fraction, Math.max(0, room) / Math.abs(angle), dt * d.speed / Math.abs(angle));
  }
  for (const [i, d] of arm.entries()) {
    d.angle += delta[i]! * fraction;
    apply(d, d.angle);
  }
}

const g1Limits = new Map(G1_JOINTS.filter(j => j.limit).map(j => {
  // Figure coordinates are (URDF x, z, -y).
  const sign = Math.sign(j.axis![0] || -j.axis![1] || j.axis![2]);
  const a = sign * j.limit!.lower, b = sign * j.limit!.upper;
  return [j.name.replace(/_joint$/, "").replace(/_/g, "."), [Math.min(a,b), Math.max(a,b), j.limit!.velocity] as const];
}));

function armLimits(kind: string, link: string, side: Side): [number, number, number] {
  const unitree = kind === "g1" ? g1Limits.get(link) : undefined;
  if (unitree) return [unitree[0], unitree[1], Math.min(unitree[2], 3.2)];
  // Conservative work rates and travel for the reconstructed Gen 2, without a published joint-limit table.
  const name = link.slice(side.length + 1);
  if (name === "shoulder.pitch") return [-1.75, 2.75, 2.2];
  if (name === "shoulder.roll") return side === "right" ? [-1.65, 0.75, 2.2] : [-0.75, 1.65, 2.2];
  if (name === "elbow") return [0.03, 2.55, 2.8];
  if (name === "wrist.yaw") return [-0.58, 0.58, 2.8];
  if (name === "wrist.pitch") return [-1.15, 1.15, 2.8];
  return [-1.65, 1.65, 2.6];
}

interface Contact {
  drives: Drive[];
  frame: (pos: Vector3, quat?: Quaternion, barAxis?: Vector3) => number;
  shape: (openingM: number, precision?: boolean) => number[];
}

/** Farthest point of the ellipsoidal fingertip in a contact plane's normal direction, relative to its centre. */
function padSupport(posed: Posed, pad: Part, normal: Vector3, offset: Vector3) {
  offset.copy(normal).applyQuaternion(posed.node.getWorldQuaternion(rotation).invert());
  const [x, y, z] = pad.d;
  const distance = Math.hypot(x * offset.x, y * offset.y, z * offset.z);
  if (distance === 0) return 0;
  offset.set(x * x * offset.x, y * y * offset.y, z * z * offset.z)
    .divideScalar(distance).applyQuaternion(rotation.invert());
  return distance;
}

function optimusPinch(nodes: Map<string, Posed>, side: Side): Contact {
  const sign = side === "right" ? 1 : -1;
  const wrist = nodes.get(side + ".wrist.yaw")!.node;
  const index = nodes.get(side + ".hand.index.pip")!, thumb = nodes.get(side + ".hand.thumb.ip")!;
  const indexPad = index.link.parts.find(p => p.m === "knit")!;
  const thumbPad = thumb.link.parts.find(p => p.m === "knit")!;
  const digits = [...nodes.values()].filter(p => p.link.name.startsWith(side + ".hand."));
  const drives = digits.map(p => {
    const coupling = p.link.name.endsWith(".pip") ? 1.15 : p.link.name.endsWith("thumb.ip") ? 1.2 : 1;
    return driving(p, -2.0, 2.0, 3.7 * coupling);
  });
  const frame = (out: Vector3, quat?: Quaternion, barAxis?: Vector3) => {
    index.node.localToWorld(leftPad.set(...indexPad.p));
    thumb.node.localToWorld(rightPad.set(...thumbPad.p));
    direction.subVectors(rightPad, leftPad);
    // The fingers may touch different points along a cylindrical handle. Its diameter
    // is measured across the bar; separation parallel to its axis adds no opening.
    if (barAxis) direction.projectOnPlane(barAxis);
    const length = direction.length();
    direction.divideScalar(length || 1);
    const ri = padSupport(index, indexPad, direction, indexOffset);
    const rt = padSupport(thumb, thumbPad, direction, thumbOffset);
    out.copy(leftPad).add(indexOffset).add(rightPad).sub(thumbOffset).multiplyScalar(0.5);
    if (quat) wrist.getWorldQuaternion(quat).multiply(reachFrame);
    return Math.max(0, length - ri - rt);
  };
  function flex(curl: number, precision: boolean) {
    const finger = 0.20 + 1.35 * curl, bend = 0.15 + 0.925 * curl;
    return digits.map(p => {
      const name = p.link.name;
      if (name.endsWith("thumb.cmc")) return sign * (0.35 + 0.62 * curl);
      if (name.endsWith("thumb.mcp")) return sign * bend;
      if (name.endsWith("thumb.ip")) return sign * 1.2 * bend;
      // Flex the spare fingers off the bar, leaving their rigid proximal shells
      // at least 1 mm from the fitted palm cover with both hands' coupled joints.
      const flexion = precision && !name.includes(".index.") ? 0.90 : finger;
      return sign * (name.endsWith(".pip") ? 1.15 * flexion : flexion);
    });
  }
  let lastWidth = NaN, lastPrecision = false, angles: number[] = [];
  return { drives, frame, shape: (width, precision = false) => {
    if (width !== lastWidth || precision !== lastPrecision) {
      let lo = 0, hi = 1;
      for (let i = 0; i < 11; i++) {
        const mid = (lo + hi) / 2;
        flex(mid, precision).forEach((a,j) => apply(drives[j]!, a));
        if (frame(end) > width) lo = mid; else hi = mid;
      }
      angles = flex((lo + hi) / 2, precision);
      lastWidth = width;
      lastPrecision = precision;
    }
    return angles;
  }};
}

function g1Palm(nodes: Map<string, Posed>, side: Side): Contact {
  const palm = nodes.get(side + ".hand")!;
  const part = palm.link.parts.find(p => p.m === "rubber")!;
  const verts = solid(part.s, part.d).getAttribute("position");
  // Pick a real point on the inside of the manufacturer's fixed rubber palm.
  const inside = new Vector3(0, 0, side === "right" ? -part.d[2]/2 : part.d[2]/2);
  const point = new Vector3(), candidate = new Vector3();
  let best = Infinity;
  for (let i = 0; i < verts.count; i++) {
    const d = candidate.fromBufferAttribute(verts, i).distanceToSquared(inside);
    if (d < best) { best = d; point.copy(candidate); }
  }
  point.add(new Vector3(...part.p));
  return { drives: [], shape: () => [], frame: (out, quat) => {
    palm.node.localToWorld(out.copy(point));
    if (quat) palm.node.getWorldQuaternion(quat);
    return 0;
  }};
}

function dogGrip(nodes: Map<string, Posed>): Contact {
  const fixed = nodes.get(QUAD_ARM.fixedPad)!.node, moving = nodes.get(QUAD_ARM.movingPad)!.node;
  const jaw = driving(nodes.get("arm.jaw")!, 0, Math.PI/2, 2.5);
  return { drives: [jaw], shape: width => [quadArmOpeningForHandle(width) * Math.PI / 2], frame: (out, quat) => {
    fixed.getWorldPosition(leftPad);
    moving.getWorldPosition(rightPad);
    out.copy(leftPad).lerp(rightPad, 0.5);
    if (quat) fixed.getWorldQuaternion(quat);
    return leftPad.distanceTo(rightPad);
  }};
}

const toolOrientation = new Quaternion(), angularError = new Quaternion(), jointTurn = new Quaternion();
/** Solve on the rigid link axes. Only joint rotations change, so inter-joint distances stay fixed. */
function solveArm(arm: Drive[], grip: Contact, target: Vector3, within = 0.002, attitude?: Quaternion, held?: Set<Drive>) {
  const angles = arm.map(d => d.angle);
  for (let pass = 0; pass < 28; pass++) {
    grip.frame(end, attitude && toolOrientation);
    if (end.distanceToSquared(target) < within ** 2 && (!attitude || toolOrientation.angleTo(attitude) < 0.004)) break;
    for (let j = arm.length - 1; j >= 0; j--) {
      const motor = arm[j]!, node = motor.posed.node;
      if (held?.has(motor)) continue;
      node.getWorldPosition(origin);
      axis.copy(motor.axis).applyQuaternion(node.getWorldQuaternion(rotation));
      aim.subVectors(target, origin);
      aim.addScaledVector(axis, -aim.dot(axis));
      toEnd.subVectors(end, origin);
      toEnd.addScaledVector(axis, -toEnd.dot(axis));
      let sine = axis.dot(cross.crossVectors(toEnd, aim)), cosine = toEnd.dot(aim);
      if (attitude) {
        // Fit the tool centre and three 20 cm wrist axes together. The signed sine/cosine terms
        // are the rotation about this motor that best aligns that triad with the loaded pose.
        angularError.copy(toolOrientation).invert().premultiply(attitude);
        const axial = angularError.x * axis.x + angularError.y * axis.y + angularError.z * axis.z;
        const leverSquared = 0.20 ** 2;
        sine += 4 * leverSquared * angularError.w * axial;
        cosine += 2 * leverSquared * (angularError.w ** 2 - axial ** 2);
      }
      const delta = Math.atan2(sine, cosine);
      const prev = angles[j]!;
      angles[j] = MathUtils.clamp(prev + MathUtils.clamp(delta, -0.45, 0.45), motor.low, motor.high);
      apply(motor, angles[j]!);
      end.sub(origin).applyAxisAngle(axis, angles[j]! - prev).add(origin);
      if (attitude) toolOrientation.premultiply(jointTurn.setFromAxisAngle(axis, angles[j]! - prev));
    }
  }
  return angles;
}

/** The arm's joints solved together, as `reach` in stance_drive.ts does for a leg, for a step of a few centimetres at most. Turning
 * one joint after another, `solveArm` can end more than 5 mm beside a target 9 mm away: the hand goes down where it was to go back. */
function solveShortStep(arm: Drive[], grip: Contact, target: Vector3, attitude: Quaternion, held?: Set<Drive>) {
  // The turn counts as motion at the end of the same 20 cm lever.
  const lever = 0.20, q = arm.map(d => d.angle);
  const dot = (a: number[], b: number[]) => a.reduce((sum, v, i) => sum + v * b[i]!, 0);
  for (let pass = 0; pass < 8; pass++) {
    grip.frame(end, toolOrientation);
    aim.subVectors(target, end);
    angularError.copy(toolOrientation).invert().premultiply(attitude);
    const turn = (angularError.w < 0 ? -2 : 2) * lever;
    const e = [aim.x, aim.y, aim.z, turn * angularError.x, turn * angularError.y, turn * angularError.z];
    if (Math.hypot(...e) < 1e-5) break;
    const j = arm.map(({posed, axis: local}) => {
      axis.copy(local).applyQuaternion(posed.node.getWorldQuaternion(rotation));
      cross.crossVectors(axis, toEnd.subVectors(end, posed.node.getWorldPosition(origin)));
      return [cross.x, cross.y, cross.z, axis.x * lever, axis.y * lever, axis.z * lever];
    });
    let free = arm.map((_, i) => i).filter(i => !held?.has(arm[i]!)), step: number[] = [];
    while (free.length) {
      step = solve6(free.map(i => free.map(k => dot(j[i]!, j[k]!) + (i === k ? 0.000025 : 0))), free.map(i => dot(j[i]!, e)));
      const inward = free.filter((i, k) => !(q[i]! <= arm[i]!.low + 1e-8 && step[k]! < 0) &&
        !(q[i]! >= arm[i]!.high - 1e-8 && step[k]! > 0));
      if (inward.length === free.length) break;
      free = inward;
    }
    for (const [k, i] of free.entries()) {
      q[i] = MathUtils.clamp(q[i]! + MathUtils.clamp(step[k]!, -0.24, 0.24), arm[i]!.low, arm[i]!.high);
      apply(arm[i]!, q[i]!);
    }
  }
  return q;
}

export function workToolForArchetype(kind: string): WorkToolKind | null {
  if (kind === "g1") return "palm-support";
  return kind === "optimus" || kind === "quad-arm" ? "pinch" : null;
}

export function buildWorkGrip(kind: string, body: Body, posed: Posed[], root: Object3D) {
  const tool = workToolForArchetype(kind);
  if (!tool) return undefined;
  if (kind === "g1" && !meshesReady(body)) return undefined;
  const nodes = new Map(posed.map(p => [p.link.name, p]));
  const dog = kind === "quad-arm";
  const dogShoulder = dog ? nodes.get("arm.shoulder.yaw")?.link.at : undefined;
  // The Gen 2 rig has a separate pitch joint above the pelvis. Keep both feet
  // planted during a low handoff; these conservative limits are scenario parameters.
  const trunk = kind === "optimus" ? driving(nodes.get("waist.pitch")!, -0.40, 0.08, 0.55) : undefined;
  // The arm is posed from the chest, so its turn is held as well. Left to the world's soft posture row, Optimus's chest
  // turned 0.28 rad in a quarter second as it stopped at the sink, and the produce tray it held out swung 13 cm across
  // the counter into the rinse trigger. The travel and rate are conservative work limits, as for the arms.
  const chest = kind === "optimus" ? driving(nodes.get("waist.yaw")!, -0.30, 0.30, 0.40) : undefined;
  const squareChest = chest?.posed.link.turn?.(0) ?? 0;
  let chestHeld = false;
  let neutralPitch = 0;
  const sides: Side[] = dog ? ["right"] : ["right", "left"];
  const hands = sides.map(side => {
    const contact = dog ? dogGrip(nodes) : kind === "g1" ? g1Palm(nodes, side) : optimusPinch(nodes, side);
    const names = dog ? QUAD_ARM_JOINTS.map(j => j.name) :
      ["shoulder.pitch", "shoulder.roll", "shoulder.yaw", "elbow", kind === "g1" ? "wrist.roll" : "forearm.roll", "wrist.pitch", "wrist.yaw"].map(j => side + "." + j);
    const arm = names.map(name => {
      const limits: [number, number, number] = dog ? [-Math.PI, Math.PI, 2.6] : armLimits(kind, name, side);
      return driving(nodes.get(name)!, ...limits);
    });
    const pinchDrives = kind === "optimus" ? contact.drives.filter(d => /\.hand\.(index|thumb)\./.test(d.posed.link.name)) : contact.drives;
    return { arm, contact, pinchDrives, all: [...arm, ...contact.drives] };
  });
  const rig = Symbol();
  let hand = hands[0]!, activeMask = 0, freeClearMask = 0;
  let carryAttitude: Quaternion | undefined;
  const rootAttitude = new Quaternion(), targetAttitude = new Quaternion();
  /**
   * The grip centre, and the direction across the pads, when the hand began to open about what it holds; null when
   * it is not letting go.
   */
  let letGo: { centre: Vector3; across: Vector3 } | null = null;
  const held = (i: number) => (activeMask & (1 << i)) !== 0;
  const below = (link: Object3D, joint: Object3D) => {
    for (let p: Object3D | null = link; p; p = p.parent) if (p === joint) return 1;
    return 0;
  };
  const redraw = () => {
    if (trunk && activeMask) apply(trunk, trunk.angle);
    if (chest && chestHeld && activeMask) apply(chest, chest.angle);
    hands.forEach((h, i) => { if (held(i)) for (const d of h.all) apply(d, d.angle); });
  };
  const returnDrive = (d: Drive, seconds: number) => {
    const target = motorAngle(d, d.gait);
    if (Math.abs(d.angle - target) > d.speed * seconds) {
      slew(d, target, seconds);
      return true;
    }
    d.posed.node.quaternion.copy(d.gait);
    d.angle = target;
    return false;
  };
  const reset = (seconds: number, keepMask = 0) => {
    let nextMask = keepMask;
    let trunkMoving = false;
    if (trunk && activeMask) trunkMoving = returnDrive(trunk, seconds);
    if (chest && chestHeld && activeMask && returnDrive(chest, seconds)) trunkMoving = true;
    hands.forEach((h, i) => {
      if (!held(i) || (keepMask & (1 << i))) return;
      let moving = false;
      for (const d of h.all) if (returnDrive(d, seconds)) moving = true;
      if (moving) nextMask |= 1 << i;
    });
    if (trunkMoving && !nextMask) nextMask = activeMask;
    activeMask = nextMask;
    if (!activeMask) chestHeld = false;
    freeClearMask = keepMask | (freeClearMask & nextMask);
    letGo = null;
    carryAttitude = undefined;
  };
  /** Pull any non-working hand off a rigid fixture contact along its outward normal using the arm Jacobian. */
  const clearFreeHands = (excludeIdx: number | null, fixtureContacts: readonly ContactPoint[] | undefined, step: number) => {
    let freeMask = 0;
    for (const [i, h] of hands.entries()) {
      if (i === excludeIdx || !h.arm.length) continue;
      const rootJoint = h.arm[0]!.posed.node;
      const hits = fixtureContacts?.filter(c => {
        if (c.compliant) return false;
        const external = Boolean(c.b.fixture?.startsWith("fx_") || (c.b.agent && c.b.agent !== c.a.agent));
        if (!external) return false;
        const linkNode = nodes.get(c.a.link ?? "")?.node;
        return Boolean(linkNode && below(linkNode, rootJoint));
      });
      if (hits?.length) {
        for (const d of h.all) apply(d, d.angle);
        const delta = h.arm.map(() => 0);
        for (const contact of hits) {
          const linkNode = nodes.get(contact.a.link ?? "")!.node;
          const [nx, ny, nz] = contact.normal, normal = new Vector3(nx, nz, -ny);
          const [x, y, z] = contact.point, point = new Vector3(x, z, -y);
          const gradient = h.arm.map(drive => {
            if (!below(linkNode, drive.posed.node)) return 0;
            drive.posed.node.getWorldPosition(origin);
            axis.copy(drive.axis).applyQuaternion(drive.posed.node.getWorldQuaternion(rotation));
            return normal.dot(cross.crossVectors(axis, aim.subVectors(point, origin)));
          });
          const norm = gradient.reduce((sum, g) => sum + g * g, 0);
          if (norm < 1e-12) continue;
          const clearance = Math.max(0.008, 0.015 - contact.gap_m);
          const gain = Math.max(0, (clearance - gradient.reduce((sum, g, k) => sum + g * delta[k]!, 0)) / norm);
          for (const [k, drive] of h.arm.entries()) {
            delta[k] = MathUtils.clamp(delta[k]! + gain * gradient[k]!,
              Math.max(drive.low - drive.angle, -step * drive.speed),
              Math.min(drive.high - drive.angle, step * drive.speed));
          }
        }
        for (const [k, drive] of h.arm.entries()) {
          drive.angle += delta[k]!;
          apply(drive, drive.angle);
        }
        freeMask |= 1 << i;
      } else if (excludeIdx !== null && held(i)) {
        let moving = false;
        for (const d of h.all) if (returnDrive(d, step)) moving = true;
        if (moving) freeMask |= 1 << i;
      }
    }
    return freeMask;
  };
  const meets = (target: Vector3, openingM: number, attitude?: Quaternion, barAxis?: Vector3) => {
    const gap = hand.contact.frame(end, attitude && toolOrientation, barAxis);
    return end.distanceTo(target) <= HANDLE_TOLERANCE_M && (kind === "g1" || Math.abs(gap - openingM) < 0.003) &&
      (!attitude || toolOrientation.angleTo(attitude) <= 0.035);
  };
  return {
    kind: tool,
    captureGait() {
      if (trunk) {
        trunk.gait.copy(trunk.posed.node.quaternion);
        neutralPitch = motorAngle(trunk);
        if (activeMask) apply(trunk, trunk.angle);
        else trunk.angle = neutralPitch;
      }
      if (chest) {
        chest.gait.copy(chest.posed.node.quaternion);
        if (chestHeld && activeMask) apply(chest, chest.angle);
        else chest.angle = motorAngle(chest);
      }
      for (const [i,h] of hands.entries()) for (const d of h.all) {
        d.gait.copy(d.posed.node.quaternion);
        if (held(i)) apply(d, d.angle);
        else d.angle = motorAngle(d);
      }
    },
    redraw,
    active: () => activeMask !== 0,
    meets,
    save(): WorkGripSnapshot {
      return { rig, hand: hands.indexOf(hand), activeMask, freeClearMask, angles: hands.map(h => h.all.map(d => d.angle)),
        waistPitch: trunk?.angle, waistYaw: chestHeld ? chest?.angle : undefined, carryAttitude: carryAttitude?.toArray(),
        letGo: letGo ? { centre: letGo.centre.toArray(), across: letGo.across.toArray() } : undefined };
    },
    restore(prior: WorkGripSnapshot, fraction: number, proposed?: WorkGripSnapshot) {
      if (prior.rig !== rig || (proposed && proposed.rig !== rig) || !Number.isFinite(fraction) || fraction < 0 || fraction > 1) return false;
      const endMask = proposed?.activeMask ?? activeMask;
      const endHand = proposed?.hand ?? hands.indexOf(hand);
      const priorFree = (prior.freeClearMask ?? 0) & prior.activeMask;
      const endFree = (proposed ? (proposed.freeClearMask ?? 0) : freeClearMask) & endMask;
      const workingPrior = prior.activeMask & ~priorFree;
      const workingEnd = endMask & ~endFree;
      hand = hands[fraction === 0 || !endMask ? prior.hand : endHand]!;
      activeMask = fraction === 0 ? prior.activeMask : fraction === 1 ? endMask : endMask | prior.activeMask;
      const workingNext = fraction === 0 ? workingPrior : fraction === 1 ? workingEnd : workingPrior | workingEnd;
      freeClearMask = activeMask & ~workingNext;
      if (fraction === 0 || proposed) {
        const attitude = (fraction === 0 ? prior : proposed)?.carryAttitude;
        carryAttitude = attitude ? (carryAttitude ?? new Quaternion()).fromArray(attitude) : undefined;
        const release = (fraction === 0 ? prior : proposed)?.letGo;
        letGo = release ? { centre: new Vector3(...release.centre), across: new Vector3(...release.across) } : null;
      } else if (fraction < 1) {
        letGo = prior.letGo ? { centre: new Vector3(...prior.letGo.centre), across: new Vector3(...prior.letGo.across) } : null;
      }
      if (trunk && prior.waistPitch !== undefined) {
        trunk.angle = MathUtils.lerp(prior.waistPitch, proposed?.waistPitch ?? trunk.angle, fraction);
        apply(trunk, trunk.angle);
      }
      if (chest) {
        // A snapshot without a chest turn was taken with the chest the gait's: from or to it, the turn is the gait's.
        const gaitTurn = motorAngle(chest, chest.gait);
        const from = prior.waistYaw, to = proposed ? proposed.waistYaw : chestHeld ? chest.angle : undefined;
        const hold = fraction === 0 ? from !== undefined : fraction === 1 ? to !== undefined : from !== undefined || to !== undefined;
        if (!hold) {
          if (chestHeld || from !== undefined || to !== undefined) {
            chest.posed.node.quaternion.copy(chest.gait);
            chest.angle = gaitTurn;
          }
          chestHeld = false;
        } else {
          chestHeld = true;
          chest.angle = MathUtils.lerp(from ?? gaitTurn, to ?? gaitTurn, fraction);
          apply(chest, chest.angle);
        }
      }
      for (const [i,h] of hands.entries()) for (const [j,d] of h.all.entries()) {
        d.angle = MathUtils.lerp(prior.angles[i]![j]!, proposed?.angles[i]?.[j] ?? d.angle, fraction);
        apply(d, d.angle);
      }
      return true;
    },
    armCommand() {
      return dog ? { angles: hand.arm.map(d => d.angle), opening: hand.contact.drives[0]!.angle * 2 / Math.PI } : undefined;
    },
    frame(out: Vector3, quat: Quaternion) { hand.contact.frame(out, quat); },
    /** These joint coordinates determine the pad geometry relative to the working wrist. */
    pinchConfiguration() {
      return {link: hand.arm.at(-1)!.posed.link.name, angles: hand.pinchDrives.map(d => motorAngle(d))};
    },
    /** Live active-arm (and waist) joint angles and distances to their physical stops [rad]. */
    jointMargins(): WorkJointMargins {
      const drives: Drive[] = [...hand.arm];
      if (trunk) drives.push(trunk);
      if (chest && chestHeld) drives.push(chest);
      const joints: WorkJointMargin[] = drives.map(d => {
        const lowMargin = d.angle - d.low, highMargin = d.high - d.angle;
        const side = lowMargin <= highMargin ? "low" : "high";
        return {
          name: d.posed.link.name,
          angleRad: d.angle,
          lowRad: d.low,
          highRad: d.high,
          marginRad: Math.min(lowMargin, highMargin),
          side,
        };
      });
      let limiting = joints[0]!;
      for (const j of joints) if (j.marginRad < limiting.marginRad) limiting = j;
      const side: "right" | "left" | "arm" = dog ? "arm" : hands.indexOf(hand) === 1 ? "left" : "right";
      return {
        hand: side,
        active: activeMask !== 0,
        minMarginRad: limiting.marginRad,
        limitingJoint: limiting.name,
        joints,
      };
    },
    clearFreeHandContacts(contacts: readonly ContactPoint[] | undefined, dt: number) {
      if (!activeMask || !Number.isFinite(dt) || dt <= 0) return;
      const step = Math.min(dt, 0.15);
      const workingMask = activeMask & ~freeClearMask;
      const activeIdx = workingMask ? hands.indexOf(hand) : null;
      const otherHeldMask = clearFreeHands(activeIdx, contacts, step);
      freeClearMask = otherHeldMask;
      activeMask = workingMask | otherHeldMask;
    },
    levelLoad(upInWrist: Vector3, dt: number, liftM = 0, leftM = 0) {
      if (!trunk || !activeMask || !(Math.abs(upInWrist.lengthSq() - 1) < 1e-6) || !Number.isFinite(dt) || dt <= 0) return;
      const carrying = held(hands.indexOf(hand)), stepS = Math.min(dt, .15);
      const shoulder = hand.arm[0]!, elbow = hand.arm[3]!, startPitch = shoulder.angle;
      // Bend the two pitch hinges in opposition to raise or lower a walking load.
      // Use their measured vertical Jacobian at the grip. Moving the pair
      // together leaves the finger and wrist motors out of the lift.
      if (carrying && Number.isFinite(liftM) && liftM !== 0) {
        hand.contact.frame(end);
        const rise = (drive: Drive) => {
          drive.posed.node.getWorldPosition(origin);
          axis.copy(drive.axis).applyQuaternion(drive.posed.node.getWorldQuaternion(rotation));
          return cross.crossVectors(axis, aim.subVectors(end, origin)).y;
        };
        const gain = rise(shoulder) - rise(elbow);
        if (gain > .01) {
          const step = Math.min(.35, shoulder.speed, elbow.speed) * stepS;
          const downRoom = Math.max(0, Math.min(step, shoulder.angle - shoulder.low, elbow.high - elbow.angle));
          const upRoom = Math.max(0, Math.min(step, shoulder.high - shoulder.angle, elbow.angle - elbow.low));
          const bend = MathUtils.clamp(liftM / gain, -downRoom, upRoom);
          if (bend * liftM > 0) {
            slew(shoulder, shoulder.angle + bend, stepS);
            slew(elbow, elbow.angle - bend, stepS);
          }
        }
      }
      // Swing the load about world up to keep the outboard yoke off the
      // supply pipe. Resolve that rotation in the three live shoulder axes.
      // A single scale at the nearest motor limit preserves their ratio.
      if (carrying && Number.isFinite(leftM) && leftM > 0) {
        const joints = hand.arm.slice(0, 3);
        const worldAxis = (d: Drive) => d.axis.clone().applyQuaternion(d.posed.node.getWorldQuaternion(rotation));
        const a = worldAxis(shoulder), b = worldAxis(joints[1]!), c = worldAxis(joints[2]!);
        const det = a.dot(cross.crossVectors(b, c));
        hand.contact.frame(end);
        shoulder.posed.node.getWorldPosition(origin);
        const reach = Math.hypot(end.x - origin.x, end.z - origin.z);
        if (Math.abs(det) > .1 && reach > .1) {
          const ratio = [cross.crossVectors(b, c).y / det, cross.crossVectors(c, a).y / det, cross.crossVectors(a, b).y / det];
          let yaw = Math.min(leftM / reach, .45 * stepS);
          for (const [i, d] of joints.entries()) {
            const rate = ratio[i]!;
            if (!rate) continue;
            // The vertical correction already used some of this motor's travel.
            const remaining = stepS * d.speed - (d === shoulder ? Math.abs(d.angle - startPitch) : 0);
            const room = rate > 0 ? d.high - d.angle : d.angle - d.low;
            yaw = Math.min(yaw, Math.min(remaining, room) / Math.abs(rate));
          }
          if (yaw > 0) for (const [i, d] of joints.entries()) slew(d, d.angle + yaw * ratio[i]!, stepS);
        }
      }
      hand.contact.frame(end, toolOrientation);
      axis.copy(trunk.axis).applyQuaternion(trunk.posed.node.getWorldQuaternion(rotation));
      toEnd.copy(upInWrist).applyQuaternion(toolOrientation).projectOnPlane(axis);
      aim.copy(axes.y).projectOnPlane(axis);
      const delta = Math.atan2(axis.dot(cross.crossVectors(toEnd, aim)), toEnd.dot(aim));
      slew(trunk, MathUtils.clamp(trunk.angle + delta, trunk.low, trunk.high), stepS);
    },
    set(target: Vector3 | null, openingM: number, dt: number, waistPitch = neutralPitch, options?: WorkGripOptions) {
      if (!target) {
        if (options?.returnToGait && !(Number.isFinite(dt) && dt >= 0)) return false;
        const step = Number.isFinite(dt) && dt >= 0 ? Math.min(dt, .15) : 0;
        const cleared = options?.returnToGait && step > 0 ? clearFreeHands(null, options?.fixtureContacts, step) : 0;
        reset(options?.returnToGait ? step : Infinity, cleared);
        return false;
      }
      if (![target.x, target.y, target.z, openingM, dt, waistPitch, options?.chestTurn ?? 0].every(Number.isFinite) ||
        openingM < 0 || dt < 0) return false;
      const precision = options?.precision, attitude = options?.attitude;
      const positionToleranceM = options?.positionToleranceM ?? 0.002;
      if (!Number.isFinite(positionToleranceM) || positionToleranceM <= 0) return false;
      if (attitude && (!Number.isFinite(attitude.lengthSq()) || Math.abs(attitude.lengthSq() - 1) > 1e-6)) return false;
      const workingMask = activeMask & ~freeClearMask;
      if (!workingMask && hands.length > 1) {
        hand = hands.reduce((a, b) => a.arm[0]!.posed.node.getWorldPosition(origin).distanceToSquared(target) <=
          b.arm[0]!.posed.node.getWorldPosition(origin).distanceToSquared(target) ? a : b);
      }
      const step = Math.min(dt, 0.15);
      const activeIdx = hands.indexOf(hand);
      const otherHeldMask = clearFreeHands(activeIdx, options?.fixtureContacts, step);
      freeClearMask = otherHeldMask;
      activeMask = (workingMask & (1 << activeIdx)) | otherHeldMask;
      if (hand.arm[0]!.posed.node.getWorldPosition(origin).distanceTo(target) > (dog ? 1.05 : kind === "g1" ? 0.57 : 0.75)) return false;
      const carrying = precision === "carry" && (workingMask & (1 << activeIdx)) !== 0;
      if (carrying) {
        root.getWorldQuaternion(rootAttitude);
        if (!carryAttitude) {
          hand.contact.frame(end, targetAttitude);
          carryAttitude = rootAttitude.clone().invert().multiply(targetAttitude);
        }
        targetAttitude.multiplyQuaternions(rootAttitude, carryAttitude);
      } else carryAttitude = undefined;
      if (options?.seatContacts?.length) {
        seatFingertips(hand.arm, options.seatContacts, step);
        return false;
      }
      // An elbow or wrist on its own hard stop can still move the pan using
      // the upstream arm. Re-solve the tool pose on those free motor axes.
      const held = new Set<Drive>(options?.keepRoll && !dog ? [hand.arm[1]!] : []);
      if (carrying) for (const contact of options?.selfContacts ?? []) {
        const a = nodes.get(contact.a.link ?? '')?.node, b = nodes.get(contact.b.link ?? '')?.node;
        if (!a || !b || !below(a, hand.arm[0]!.posed.node) || !below(b, hand.arm[0]!.posed.node)) continue;
        for (const drive of hand.arm) if (below(a, drive.posed.node) !== below(b, drive.posed.node)) held.add(drive);
      }
      // Synchronize arrival at a joint-space waypoint. Independent clipping can initially
      // drive the loaded pinch down into its shelf while the slower shoulder catches up.
      const driveArm = (desired: readonly number[]) => {
        let fraction = 1;
        for (const [i, a] of desired.entries()) {
          const drive = hand.arm[i]!, delta = Math.abs(a - drive.angle);
          if (delta > 0) fraction = Math.min(fraction, step * drive.speed / delta);
        }
        const delta = desired.map((a, i) => (a - hand.arm[i]!.angle) * fraction);
        if (options?.selfContacts?.length) {
          // The IK trial left the nodes at its solution. The contact Jacobian is defined
          // at the accepted joint angles, before the blocked forearm has entered the body.
          for (const drive of hand.arm) apply(drive, drive.angle);
          for (const contact of options.selfContacts) {
            const a = nodes.get(contact.a.link ?? '')?.node, b = nodes.get(contact.b.link ?? '')?.node;
            if (!a || !b) continue;
            const [nx, ny, nz] = contact.normal, normal = new Vector3(nx, nz, -ny);
            const [x, y, z] = contact.point, point = new Vector3(x, z, -y);
            const computeGradient = (skipHeld: boolean) => hand.arm.map(drive => {
              if (skipHeld && held.has(drive)) return 0;
              const {posed, axis: local} = drive;
              const sign = below(a, posed.node) - below(b, posed.node);
              if (!sign) return 0;
              posed.node.getWorldPosition(origin);
              axis.copy(local).applyQuaternion(posed.node.getWorldQuaternion(rotation));
              return sign * normal.dot(cross.crossVectors(axis, aim.subVectors(point, origin)));
            });
            let gradient = computeGradient(true);
            // Project a closing command onto a separating motion at the contact,
            // with the speed and travel bounds of each actual motor.
            let norm = gradient.reduce((sum, g) => sum + g * g, 0);
            if (norm < 1e-12) {
              // Every drive separating this intra-arm hard stop was held by IK; back it
              // off gently by the small clearance so the joint leaves zero-gap lock.
              gradient = computeGradient(false);
              norm = gradient.reduce((sum, g) => sum + g * g, 0);
            }
            if (norm < 1e-12) continue;
            // A carried tray constrains wrist attitude. Clear a close joint
            // gently during the lift; an unloaded hand can retract farther.
            const clearance = carrying ? Math.max(0, Math.min(.0005, .02 * step) - contact.gap_m) : .003;
            const gain = Math.max(0, (clearance - gradient.reduce((sum, g, i) => sum + g * delta[i]!, 0)) / norm);
            for (const [i, drive] of hand.arm.entries()) delta[i] = MathUtils.clamp(delta[i]! + gain * gradient[i]!,
              Math.max(drive.low - drive.angle, -step * drive.speed), Math.min(drive.high - drive.angle, step * drive.speed));
          }
        }
        for (const [i, drive] of hand.arm.entries()) {
          drive.angle += delta[i]!;
          apply(drive, drive.angle);
        }
      };
      if (!carrying && workingMask && hand.contact.drives.length && hand.contact.frame(centre) < openingM - OPEN_FIRST_M) {
        // Let go before moving away. A grip asked to open wider first opens about what it holds, the waist held: the
        // arm follows the opening digits so that the grip centre keeps the place across the pads it had when the hand
        // began to open, and every pad leaves the handle. Along the pads the centre goes where the digits take it; the
        // arm is not pushed after it. Opening with the arm still would leave one pad on the handle; moving while closed
        // drags the pads through it. A hand already as open as it goes moves on at that opening.
        closing.subVectors(rightPad, leftPad).normalize();
        const open = hand.contact.shape(openingM, Boolean(precision));
        if (open.some((a, i) => Math.abs(a - hand.contact.drives[i]!.angle) > 1e-9)) {
          letGo ??= { centre: centre.clone(), across: closing.clone() };
          open.forEach((a, i) => slew(hand.contact.drives[i]!, a, step));
          hand.contact.frame(end);
          centre.subVectors(letGo.centre, end).projectOnVector(letGo.across).add(end);
          const hold = dog
            ? quadArmReach(root.worldToLocal(aim.copy(centre)).toArray(), hand.contact.drives[0]!.angle * 2 / Math.PI, dogShoulder)?.angles
            : solveArm(hand.arm, hand.contact, centre, 0.0005, attitude);
          if (hold) driveArm(hold);
          else for (const d of hand.arm) apply(d, d.angle);
          return false;
        }
      }
      letGo = null;
      const closesSelfContact = (drive: Drive, desired: number) => {
        const deltaAngle = MathUtils.clamp(desired - drive.angle, -drive.speed * step, drive.speed * step);
        if (!deltaAngle || !options?.selfContacts?.length) return false;
        drive.posed.node.getWorldPosition(origin);
        axis.copy(drive.axis).applyQuaternion(drive.posed.node.getWorldQuaternion(rotation));
        for (const contact of options.selfContacts) {
          const a = nodes.get(contact.a.link ?? "")?.node, b = nodes.get(contact.b.link ?? "")?.node;
          if (!a || !b) continue;
          const sign = below(a, drive.posed.node) - below(b, drive.posed.node);
          if (!sign) continue;
          const [nx, ny, nz] = contact.normal;
          const [x, y, z] = contact.point;
          direction.set(nx, nz, -ny);
          end.set(x, z, -y);
          const grad = sign * direction.dot(cross.crossVectors(axis, aim.subVectors(end, origin)));
          if (grad * deltaAngle < -1e-9) return true;
        }
        return false;
      };
      if (trunk) {
        const targetPitch = MathUtils.clamp(waistPitch, trunk.low, trunk.high);
        if (!closesSelfContact(trunk, targetPitch)) slew(trunk, targetPitch, step);
      }
      if (options?.holdChest) chestHeld = true;
      if (chest && chestHeld) {
        const targetYaw = MathUtils.clamp(options?.chestTurn ?? squareChest, chest.low, chest.high);
        if (!closesSelfContact(chest, targetYaw)) slew(chest, targetYaw, step);
      }
      // The solid handle stops the digits at their accepted angles while the arm carries the load.
      const width = carrying ? hand.contact.drives.map(d => d.angle) : hand.contact.shape(openingM, Boolean(precision));
      width.forEach((a,i) => apply(hand.contact.drives[i]!, a));
      let desired: number[] | undefined;
      if (dog) {
        desired = quadArmReach(root.worldToLocal(aim.copy(target)).toArray(), quadArmOpeningForHandle(openingM), dogShoulder)?.angles;
      } else if (options?.shortStep && (attitude || carrying)) desired = solveShortStep(hand.arm, hand.contact, target, attitude ?? targetAttitude, held);
      else desired = solveArm(hand.arm, hand.contact, target, positionToleranceM, attitude ?? (carrying ? targetAttitude : undefined), held);
      if (!desired) {
        for (const d of hand.all) apply(d, d.angle);
        return false;
      }
      activeMask = (1 << activeIdx) | otherHeldMask;
      driveArm(desired);
      width.forEach((a,i) => slew(hand.contact.drives[i]!, a, step));
      return meets(target, openingM, attitude);
    },
  };
}
