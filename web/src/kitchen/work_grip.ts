import { MathUtils, Object3D, Quaternion, Vector3 } from "three";
import type { Axis, Body, Link, Part } from "../figures/bodies";
import { G1_JOINTS } from "../figures/g1_model";
import { QUAD_ARM, QUAD_ARM_JOINTS, quadArmOpeningForHandle, quadArmReach } from "../figures/quad-arm";
import { meshesReady, solid } from "../figures/three-kit";

export const HANDLE_TOLERANCE_M = 0.012;
/** A grip asked to open by more than this first opens about what it holds, before it moves (see `set`). */
const OPEN_FIRST_M = 0.001;
export type WorkToolKind = "pinch" | "palm-support";
export interface WorkGripSnapshot {
  readonly rig: symbol;
  readonly hand: number;
  readonly activeMask: number;
  readonly angles: readonly (readonly number[])[];
  readonly waistPitch?: number;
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

function motorAngle(drive: Drive) {
  rotation.copy(drive.posed.set).invert().multiply(drive.posed.node.quaternion);
  return 2 * Math.atan2(rotation.x * drive.axis.x + rotation.y * drive.axis.y + rotation.z * drive.axis.z, rotation.w);
}

function slew(drive: Drive, desired: number, dt: number) {
  drive.angle += MathUtils.clamp(desired - drive.angle, -drive.speed * dt, drive.speed * dt);
  apply(drive, drive.angle);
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
  if (name === "wrist.yaw") return [-0.65, 0.65, 2.8];
  if (name === "wrist.pitch") return [-1.15, 1.15, 2.8];
  return [-1.65, 1.65, 2.6];
}

interface Contact {
  drives: Drive[];
  frame: (pos: Vector3, quat?: Quaternion) => number;
  shape: (openingM: number) => number[];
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
  const frame = (out: Vector3, quat?: Quaternion) => {
    index.node.localToWorld(leftPad.set(...indexPad.p));
    thumb.node.localToWorld(rightPad.set(...thumbPad.p));
    direction.subVectors(rightPad, leftPad);
    const length = direction.length();
    direction.divideScalar(length || 1);
    const ri = padSupport(index, indexPad, direction, indexOffset);
    const rt = padSupport(thumb, thumbPad, direction, thumbOffset);
    out.copy(leftPad).add(indexOffset).add(rightPad).sub(thumbOffset).multiplyScalar(0.5);
    if (quat) wrist.getWorldQuaternion(quat).multiply(reachFrame);
    return Math.max(0, length - ri - rt);
  };
  function flex(curl: number) {
    const finger = 0.20 + 1.35 * curl, bend = 0.15 + 0.925 * curl;
    return digits.map(p => {
      const name = p.link.name;
      if (name.endsWith("thumb.cmc")) return sign * (0.35 + 0.62 * curl);
      if (name.endsWith("thumb.mcp")) return sign * bend;
      if (name.endsWith("thumb.ip")) return sign * 1.2 * bend;
      return sign * (name.endsWith(".pip") ? 1.15 * finger : finger);
    });
  }
  let lastWidth = NaN, angles: number[] = [];
  return { drives, frame, shape: width => {
    if (width !== lastWidth) {
      let lo = 0, hi = 1;
      for (let i = 0; i < 11; i++) {
        const mid = (lo + hi) / 2;
        flex(mid).forEach((a,j) => apply(drives[j]!, a));
        if (frame(end) > width) lo = mid; else hi = mid;
      }
      angles = flex((lo + hi) / 2);
      lastWidth = width;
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

/** Solve on the rigid link axes. Only joint rotations change, so inter-joint distances stay fixed. */
function solveArm(arm: Drive[], grip: Contact, target: Vector3, within = 0.002) {
  const angles = arm.map(d => d.angle);
  for (let pass = 0; pass < 28; pass++) {
    grip.frame(end);
    if (end.distanceToSquared(target) < within ** 2) break;
    for (let j = arm.length - 1; j >= 0; j--) {
      const motor = arm[j]!, node = motor.posed.node;
      node.getWorldPosition(origin);
      axis.copy(motor.axis).applyQuaternion(node.getWorldQuaternion(rotation));
      aim.subVectors(target, origin);
      aim.addScaledVector(axis, -aim.dot(axis));
      toEnd.subVectors(end, origin);
      toEnd.addScaledVector(axis, -toEnd.dot(axis));
      const delta = Math.atan2(axis.dot(cross.crossVectors(toEnd, aim)), toEnd.dot(aim));
      const prev = angles[j]!;
      angles[j] = MathUtils.clamp(prev + MathUtils.clamp(delta, -0.45, 0.45), motor.low, motor.high);
      apply(motor, angles[j]!);
      end.sub(origin).applyAxisAngle(axis, angles[j]! - prev).add(origin);
    }
  }
  return angles;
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
  // The Gen 2 rig has a separate pitch joint above the pelvis. Keep both feet
  // planted during a low handoff; these conservative limits are scenario parameters.
  const trunk = kind === "optimus" ? driving(nodes.get("waist.pitch")!, -0.40, 0.08, 0.55) : undefined;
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
    return { arm, contact, all: [...arm, ...contact.drives] };
  });
  const rig = Symbol();
  let hand = hands[0]!, activeMask = 0;
  /**
   * The grip centre, and the direction across the pads, when the hand began to open about what it holds; null when
   * it is not letting go.
   */
  let letGo: { centre: Vector3; across: Vector3 } | null = null;
  const held = (i: number) => (activeMask & (1 << i)) !== 0;
  const redraw = () => {
    if (trunk && activeMask) apply(trunk, trunk.angle);
    hands.forEach((h, i) => { if (held(i)) for (const d of h.all) apply(d, d.angle); });
  };
  const reset = () => {
    if (trunk && activeMask) {
      trunk.posed.node.quaternion.copy(trunk.gait);
      trunk.angle = neutralPitch;
    }
    hands.forEach((h, i) => {
      if (held(i)) for (const d of h.all) {
        d.posed.node.quaternion.copy(d.gait);
        d.angle = motorAngle(d);
      }
    });
    activeMask = 0;
    letGo = null;
  };
  const meets = (target: Vector3, openingM: number) => {
    const gap = hand.contact.frame(end);
    return end.distanceTo(target) <= HANDLE_TOLERANCE_M && (kind === "g1" || Math.abs(gap - openingM) < 0.003);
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
      return { rig, hand: hands.indexOf(hand), activeMask, angles: hands.map(h => h.all.map(d => d.angle)),
        waistPitch: trunk?.angle };
    },
    restore(prior: WorkGripSnapshot, fraction: number, proposed?: WorkGripSnapshot) {
      if (prior.rig !== rig || (proposed && proposed.rig !== rig) || !Number.isFinite(fraction) || fraction < 0 || fraction > 1) return false;
      const endMask = proposed?.activeMask ?? activeMask;
      const endHand = proposed?.hand ?? hands.indexOf(hand);
      hand = hands[fraction === 0 || !endMask ? prior.hand : endHand]!;
      activeMask = fraction === 0 ? prior.activeMask : fraction === 1 ? endMask : endMask | prior.activeMask;
      if (trunk && prior.waistPitch !== undefined) {
        trunk.angle = MathUtils.lerp(prior.waistPitch, proposed?.waistPitch ?? trunk.angle, fraction);
        apply(trunk, trunk.angle);
      }
      for (const [i,h] of hands.entries()) for (const [j,d] of h.all.entries()) {
        d.angle = MathUtils.lerp(prior.angles[i]![j]!, proposed?.angles[i]![j] ?? d.angle, fraction);
        apply(d, d.angle);
      }
      return true;
    },
    armCommand() {
      return dog ? { angles: hand.arm.map(d => d.angle), opening: hand.contact.drives[0]!.angle * 2 / Math.PI } : undefined;
    },
    frame(out: Vector3, quat: Quaternion) { hand.contact.frame(out, quat); },
    set(target: Vector3 | null, openingM: number, dt: number, waistPitch = neutralPitch) {
      if (!target) { reset(); return false; }
      if (![target.x, target.y, target.z, openingM, dt, waistPitch].every(Number.isFinite) || openingM < 0 || dt < 0) return false;
      if (!activeMask && hands.length > 1) {
        hand = hands.reduce((a, b) => a.arm[0]!.posed.node.getWorldPosition(origin).distanceToSquared(target) <=
          b.arm[0]!.posed.node.getWorldPosition(origin).distanceToSquared(target) ? a : b);
      }
      if (hand.arm[0]!.posed.node.getWorldPosition(origin).distanceTo(target) > (dog ? 1.05 : kind === "g1" ? 0.57 : 0.75)) return false;
      const step = Math.min(dt, 0.15);
      // Synchronize arrival at a joint-space waypoint. Independent clipping can initially
      // drive the loaded pinch down into its shelf while the slower shoulder catches up.
      const driveArm = (desired: readonly number[]) => {
        let fraction = 1;
        for (const [i, a] of desired.entries()) {
          const drive = hand.arm[i]!, delta = Math.abs(a - drive.angle);
          if (delta > 0) fraction = Math.min(fraction, step * drive.speed / delta);
        }
        for (const [i, a] of desired.entries()) {
          const drive = hand.arm[i]!;
          drive.angle += (a - drive.angle) * fraction;
          apply(drive, drive.angle);
        }
      };
      if (activeMask && hand.contact.drives.length && hand.contact.frame(centre) < openingM - OPEN_FIRST_M) {
        // Let go before moving away. A grip asked to open wider first opens about what it holds, the waist held: the
        // arm follows the opening digits so that the grip centre keeps the place across the pads it had when the hand
        // began to open, and every pad leaves the handle. Along the pads the centre goes where the digits take it; the
        // arm is not pushed after it. Opening with the arm still would leave one pad on the handle; moving while closed
        // drags the pads through it. A hand already as open as it goes moves on at that opening.
        closing.subVectors(rightPad, leftPad).normalize();
        const open = hand.contact.shape(openingM);
        if (open.some((a, i) => Math.abs(a - hand.contact.drives[i]!.angle) > 1e-9)) {
          letGo ??= { centre: centre.clone(), across: closing.clone() };
          open.forEach((a, i) => slew(hand.contact.drives[i]!, a, step));
          hand.contact.frame(end);
          centre.subVectors(letGo.centre, end).projectOnVector(letGo.across).add(end);
          const hold = dog
            ? quadArmReach(root.worldToLocal(aim.copy(centre)).toArray(), hand.contact.drives[0]!.angle * 2 / Math.PI)?.angles
            : solveArm(hand.arm, hand.contact, centre, 0.0005);
          if (hold) driveArm(hold);
          else for (const d of hand.arm) apply(d, d.angle);
          return false;
        }
      }
      letGo = null;
      if (trunk) slew(trunk, MathUtils.clamp(waistPitch, trunk.low, trunk.high), Math.min(dt, 0.15));
      const width = hand.contact.shape(openingM);
      width.forEach((a,i) => apply(hand.contact.drives[i]!, a));
      let desired: number[] | undefined;
      if (dog) {
        desired = quadArmReach(root.worldToLocal(aim.copy(target)).toArray(), quadArmOpeningForHandle(openingM))?.angles;
      } else desired = solveArm(hand.arm, hand.contact, target);
      if (!desired) {
        for (const d of hand.all) apply(d, d.angle);
        return false;
      }
      activeMask = 1 << hands.indexOf(hand);
      driveArm(desired);
      width.forEach((a,i) => slew(hand.contact.drives[i]!, a, step));
      return meets(target, openingM);
    },
  };
}
