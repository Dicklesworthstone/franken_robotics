import { Euler, Matrix4, Quaternion, Vector3 } from "three";
import { makers, type Body } from "../figures/bodies";
import { spotBody } from "./spot_body";
import { ownPlace, placed } from "../figures/envelope";
import { solid } from "../figures/three-kit";
import type {LegAngles} from "./stance_drive";

// Each sampled direction defines an outward support plane in the body's forward/left frame.
const directions = Array.from({ length: 24 }, (_, i) => {
  const angle = i * 2 * Math.PI / 24;
  return [Math.cos(angle), Math.sin(angle)] as const;
});
const skin = 0.003;
const xAxis = new Vector3(1, 0, 0), yAxis = new Vector3(0, 1, 0), zAxis = new Vector3(0, 0, 1);
const unit = new Vector3(1, 1, 1);

export interface ContactPose {
  time: number; phase: number; speed: number; roll: number; pitch: number;
  yawRate: number; gazeYaw: number; gazePitch: number; bumperForce: number;
  gaitBlend?: number; impactBrace?: number; legAngles?: LegAngles; waistYaw?: number;
}

/** Counterturn requested on the waist while the chassis is steering. */
export const waistTurn = (yawRate: number) => yawRate * 0.08;

let optimusBody: Body | undefined;
/** Free arms need clearance from the moving hip castings while a cook or a table constrains foot placement. */
export function kitchenRobotBody(kind: string, options?: { armDogBody?: "authored" | "spot" }): Body {
  if (kind === "quad-arm" && options?.armDogBody === "spot") return spotBody(false);
  const body = (makers[kind] ?? makers.ackermann!)(false);
  if (kind === 'optimus' || kind === 'g1') {
    const roll = kind === 'g1' ? .22 : .13;
    for (const link of body.links) {
      if (link.name === 'left.shoulder.roll') link.turn = () => roll;
      if (link.name === 'right.shoulder.roll') link.turn = () => -roll;
    }
  }
  return body;
}
function articulatedBody(): Body { return optimusBody ??= kitchenRobotBody('optimus'); }

const gaitBlend = (pose: ContactPose) => pose.gaitBlend ?? Math.min(1, pose.speed / 0.14);
const impactBrace = (pose: ContactPose) => pose.impactBrace ?? Math.min(0.28, pose.bumperForce / 650);
const approach = (from: number, to: number, limit: number) => Math.abs(to - from) <= limit
  ? to : from + Math.sign(to - from) * limit;

/** A unit-range sinusoid of the authored gait period has maximum slope pi / period. */
export function advanceGaitBlend(previous: number, groundSpeed: number, dt: number, periodS: number) {
  return approach(previous, Math.min(1, groundSpeed / 0.14), dt * Math.PI / periodS);
}

/** Sample the joint command before rigid-body contact. A contact impulse changes the next servo sample. */
export function advanceContactStance(previous: ContactPose, sampled: ContactPose, dt: number, periodS = articulatedBody().cycle!): ContactPose {
  return { ...sampled,
    gaitBlend: advanceGaitBlend(gaitBlend(previous), sampled.speed, dt, periodS),
    impactBrace: approach(impactBrace(previous), Math.min(0.28, sampled.bumperForce / 650), dt * Math.PI / periodS * 0.28),
  };
}
export { advanceContactStance as advanceOptimusStance };

function projectedRig(body: Body) {
  const bounds = new Map<string, { center: Vector3; half: Vector3 }>();
  const partsByLink = body.links.map((link) => link.parts.filter((part) => !part.coarse).map((part) => {
    const key = part.s + ":" + part.d.join(",");
    let box = bounds.get(key);
    if (!box) {
      const geometry = solid(part.s, part.d);
      if (!geometry.boundingBox) geometry.computeBoundingBox();
      const b = geometry.boundingBox!;
      box = { center: b.getCenter(new Vector3()), half: b.getSize(new Vector3()).multiplyScalar(0.5) };
      bounds.set(key, box);
    }
    return { part, own: ownPlace(part), ...box };
  }));
  const links = body.links.map((link) => ({
    at: new Vector3(...link.at), set: link.set ? new Quaternion().setFromEuler(new Euler(...link.set)) : new Quaternion(),
    axis: link.joint === "x" ? xAxis : link.joint === "y" ? yAxis : link.joint === "z" ? zAxis : null,
    rest: link.turn?.(0) ?? 0, world: new Matrix4(),
  }));
  const baseRest = body.base?.(0) ?? {};
  const center = new Vector3(), scale = new Vector3(), position = new Vector3();
  const local = new Matrix4(), partMatrix = new Matrix4(), matrix = new Matrix4();
  const turn = new Quaternion(), extra = new Quaternion(), lean = new Euler();
  return (pose: ContactPose) => {
    const { time, phase, roll, pitch, yawRate, gazeYaw, gazePitch } = pose;
    const blend = gaitBlend(pose), brace = impactBrace(pose);
    const base = body.base?.(time) ?? {};
    const offset = (key: "x" | "y" | "z" | "roll" | "yaw" | "pitch") =>
      (baseRest[key] ?? 0) + ((base[key] ?? 0) - (baseRest[key] ?? 0)) * blend;
    const support = directions.map(() => -Infinity);
    for (const [i, link] of body.links.entries()) {
      const rigid = links[i]!;
      if (link.parent < 0) {
        position.set(offset("x"), body.height + offset("y"), offset("z"));
        turn.setFromEuler(lean.set(offset("roll") + roll, offset("yaw"), offset("pitch") + pitch + brace * 0.22));
        rigid.world.compose(position, turn, unit);
      } else {
        turn.copy(rigid.set);
        if (rigid.axis && link.turn) {
          const angle = pose.legAngles?.[link.name] ?? rigid.rest + (link.turn(time) - rigid.rest) * blend;
          turn.multiply(extra.setFromAxisAngle(rigid.axis, angle));
        }
        // These are the kitchen rig's gaze, torso and arm commands applied after its gait rotation.
        if (link.name === "neck.yaw") turn.multiply(extra.setFromAxisAngle(yAxis, gazeYaw * 0.65));
        if (link.name === "neck.pitch") turn.multiply(extra.setFromAxisAngle(zAxis, gazePitch * 0.65));
        if (link.name === "waist.yaw") turn.multiply(extra.setFromAxisAngle(yAxis, pose.waistYaw ?? waistTurn(yawRate)));
        if (link.name === "waist.pitch") turn.multiply(extra.setFromAxisAngle(zAxis, -pitch * 0.35 + brace * 0.35));
        if (link.name.endsWith(".shoulder.pitch") || link.name.endsWith(".elbow")) {
          const side = link.name.startsWith("left") ? 1 : -1;
          const swing = link.name.endsWith(".elbow") ? -0.22 - 0.18 * blend : 0.24 * side * blend * Math.sin(phase);
          turn.multiply(extra.setFromAxisAngle(zAxis, swing + brace * 0.45));
        }
        rigid.world.multiplyMatrices(links[link.parent]!.world, local.compose(rigid.at, turn, unit));
      }
      for (const p of partsByLink[i]!) {
        const length = placed(p.part, p.own, time, partMatrix, pose.legAngles);
        matrix.multiplyMatrices(rigid.world, partMatrix);
        if (p.part.span && p.part.d[1]) matrix.scale(scale.set(1, length / p.part.d[1], 1));
        center.copy(p.center).applyMatrix4(matrix);
        const e = matrix.elements;
        for (const [j, [x, left]] of directions.entries()) {
          const z = -left;
          const h = x * center.x + z * center.z
            + Math.abs(x * e[0]! + z * e[2]!) * p.half.x
            + Math.abs(x * e[4]! + z * e[6]!) * p.half.y
            + Math.abs(x * e[8]! + z * e[10]!) * p.half.z;
          support[j] = Math.max(support[j]!, h);
        }
      }
    }
    return support;
  };
}

let optimusRig: ReturnType<typeof projectedRig> | undefined;

/** Append a convex outline for the current articulated pose as id, vertex count, then local x/y pairs. */
export function appendOptimusFootprint(out: number[], id: number, pose: ContactPose, nextPose?: ContactPose): void {
  const rig = optimusRig ??= projectedRig(articulatedBody());
  const support = rig(pose);
  if (nextPose) {
    const nextSupport = rig(nextPose);
    for (let i = 0; i < support.length; i++) support[i] = Math.max(support[i]!, nextSupport[i]!);
  }
  out.push(id, directions.length);
  for (const [i, [x, y]] of directions.entries()) {
    const j = (i + 1) % directions.length;
    const [u, v] = directions[j]!;
    const det = x * v - y * u;
    const h = support[i]! + skin, nextH = support[j]! + skin;
    out.push((h * v - y * nextH) / det, (x * nextH - h * u) / det);
  }
}
