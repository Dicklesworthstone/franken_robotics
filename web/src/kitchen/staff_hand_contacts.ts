import { Quaternion } from "three";
import { composePose, type Quat, type RigidPose, type Vec3 } from "./spatial_contacts";
import type { StaffBonePose, StaffFrame, StaffPreset } from "./kitchen_staff";
import models from "../../static/kitchen/staff/hand_contacts.json";

export type FingerPosture = "relax" | "flat" | "tool" | "claw" | "bar";
type HandBone = {
  name: string;
  parent: string;
  origin: Vec3;
  angles: Partial<Record<FingerPosture, Quat>>;
  vertices: Vec3[];
};
export type StaffHandModel = { basis: Record<"L" | "R", Quat>; bones: HandBone[] };

const handName = /^hand_[LR]$/;

const handModels = models as unknown as Record<StaffPreset, StaffHandModel>;
export function handShape(socket: string | null, gesture: StaffFrame["gesture"]): FingerPosture {
  if (!socket) return "relax";
  if (gesture === "wash") return "flat";
  if (socket === "claw_grip_L") return "claw";
  return socket === "pinch_grip_R" || socket === "pinch_grip_L" ? "tool" : "bar";
}
export const handModel = (preset: StaffPreset) => handModels[preset];
export type StaffDigitAngles = Record<string, Quat>;
export function handPoses(
  preset: StaffPreset,
  wrists: Record<string, StaffBonePose>,
  sockets: StaffFrame["hand_sockets"],
  gesture: StaffFrame["gesture"],
  angles: StaffDigitAngles,
  dt: number,
  openPinch = false,
  fingerFlex?: Partial<Record<"L" | "R", readonly [number, number]>>,
  openLeftPinch = false,
): Record<string, RigidPose> {
  const model = handModel(preset), poses: Record<string, RigidPose> = {};
  const left = openLeftPinch ? "flat" : handShape(sockets.left, gesture), right = openPinch ? "flat" : handShape(sockets.right, gesture);
  const from = new Quaternion(), to = new Quaternion();
  for (const b of model.bones) {
    const side = b.name.endsWith("_L") ? "L" : "R";
    if (handName.test(b.name)) {
      const wrist = wrists[b.name]!;
      poses[b.name] = {
        p: wrist.head,
        q: from.fromArray(wrist.q).multiply(to.fromArray(model.basis[side])).normalize().toArray(),
      };
    } else {
      let goal = b.angles[side === "L" ? left : right]!;
      const curl = fingerFlex?.[side];
      if (curl) {
        const thumb = b.name.startsWith("thumb");
        const mix = thumb ? curl[0] : curl[1];
        goal = from.fromArray(thumb ? b.angles.claw! : b.angles.flat!)
          .slerp(to.fromArray(goal), mix)
          .normalize()
          .toArray();
      }
      const prior = angles[b.name];
      angles[b.name] = prior
        ? from.fromArray(prior).rotateTowards(to.fromArray(goal), 8 * dt).normalize().toArray()
        : [...goal];
      poses[b.name] = composePose(poses[b.parent]!, { p: b.origin, q: angles[b.name]! });
    }
  }
  return poses;
}
