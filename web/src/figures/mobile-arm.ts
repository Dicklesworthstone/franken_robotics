import type { Axis, V3 } from "./bodies";

/**
 * Authored seven-axis serial arm (KUKA iiwa roll/pitch alternation) and parallel gripper
 * mounted on the catalog `mobile-manipulator` wheeled base.
 *
 * This module is the single source of truth shared by the CAD definition (`figures/bodies.ts`),
 * landing-page and kitchen renderers (`figures/stage.ts`, `figures/lineup.ts`, `kitchen/body_mesh.ts`),
 * and the fleet controller / motion projection (`kitchen/lie_fleet.ts`).
 */
export type MobileArmAngles = [number, number, number, number, number, number, number];

export interface MobileArmJointSpec {
  readonly name: `arm${1 | 2 | 3 | 4 | 5 | 6 | 7}`;
  readonly axis: Axis;
  readonly at: V3;
  readonly lengthM: number;
  readonly restRad: number;
}

export const MOBILE_ARM = {
  wheelRadiusM: 0.1,
  jointSpacingM: 0.03,
  gripperLink: "gripper",
  gripperOffset: [0, 0.1, 0] as V3,
  gripperOpenMotor: "gripper.open",
  gripperReachM: 0.026,
  gripperMaxLeanRad: 0.48,
  gripperIdleLeanRad: 0.2,
  gripperInnerPinY: 0.047,
  gripperInnerPinZ: 0.012,
  gripperPadMidOffsetY: 0.021,
  cycle: (Math.PI * 2) / 0.7,
} as const;

export const MOBILE_ARM_JOINTS: readonly MobileArmJointSpec[] = [
  { name: "arm1", axis: "y", at: [0.14, 0.22, 0.1], lengthM: 0.14, restRad: 0.4 },
  { name: "arm2", axis: "z", at: [0, 0.17, 0], lengthM: 0.2, restRad: -0.5 },
  { name: "arm3", axis: "y", at: [0, 0.23, 0], lengthM: 0.16, restRad: 0.2 },
  { name: "arm4", axis: "z", at: [0, 0.19, 0], lengthM: 0.18, restRad: -1.1 },
  { name: "arm5", axis: "y", at: [0, 0.21, 0], lengthM: 0.13, restRad: 0.1 },
  { name: "arm6", axis: "z", at: [0, 0.16, 0], lengthM: 0.1, restRad: -0.9 },
  { name: "arm7", axis: "y", at: [0, 0.13, 0], lengthM: 0.07, restRad: 0 },
];

export const MOBILE_ARM_DOF = MOBILE_ARM_JOINTS.length;
export const MOBILE_ARM_REST: readonly [number, number, number, number, number, number, number] = [
  0.4, -0.5, 0.2, -1.1, 0.1, -0.9, 0,
];

const jointIndex = new Map<string, number>(MOBILE_ARM_JOINTS.map((j, i) => [j.name, i]));

function add3(a: V3, b: V3): V3 {
  return [a[0] + b[0], a[1] + b[1], a[2] + b[2]];
}

function rotateAxis(axis: Axis, angle: number, v: V3): V3 {
  const c = Math.cos(angle);
  const s = Math.sin(angle);
  const [x, y, z] = v;
  if (axis === "x") return [x, c * y - s * z, s * y + c * z];
  if (axis === "y") return [c * x + s * z, y, -s * x + c * z];
  return [c * x - s * y, s * x + c * y, z];
}

/** Authored cycle command shared by the landing-page showcase and unloaded kitchen patrol. */
export function mobileArmCommand(t: number): { angles: MobileArmAngles; opening: number } {
  const angles = MOBILE_ARM_JOINTS.map((j, i) => j.restRad + 0.22 * Math.sin(t * 0.7 + i * 1.3)) as MobileArmAngles;
  const opening = 0.5 - 0.5 * Math.cos(1.4 * t);
  return { angles, opening };
}

/**
 * Parallel-finger linkage lean angle in radians.
 * Uses normalized `opening` in [0, 1] when finite, otherwise matches the authored time law.
 */
export function mobileArmGripperLean(opening: number | undefined, fallbackT: number, idle = false): number {
  if (opening !== undefined && Number.isFinite(opening)) {
    return Math.max(0, Math.min(1, opening)) * MOBILE_ARM.gripperMaxLeanRad;
  }
  return idle ? MOBILE_ARM.gripperIdleLeanRad : 0.24 - 0.24 * Math.cos(1.4 * fallbackT);
}

/** Mirrored four-bar linkages with one driven opening and two parallel gripping faces. */
export const MOBILE_JAWS = [
  { inner: "jaw.left.inner", outer: "jaw.left.outer", finger: "jaw.left.finger", side: -1 },
  { inner: "jaw.right.inner", outer: "jaw.right.outer", finger: "jaw.right.finger", side: 1 },
] as const;

const jawDrive = new Map(MOBILE_JAWS.flatMap(({ inner, outer, finger, side }) =>
  [[inner, side], [outer, side], [finger, -side]] as [string, number][]));

export function mobileJawAngle(link: string, opening: number | undefined, time: number): number | undefined {
  const sign = jawDrive.get(link);
  return sign === undefined ? undefined : sign * mobileArmGripperLean(opening, time);
}

/**
 * Normalize a 7-axis or supported legacy (e.g. 6-axis) `arm_joints_rad` array into 7 finite joint angles.
 * Missing trailing axes fall back deterministically to the authored rest pose (arm7 rest = 0 rad).
 * Returns `undefined` when no finite joint command is present (empty / uninitialized packet).
 */
export function resolveMobileArmAngles(angles: readonly number[] | undefined): MobileArmAngles | undefined {
  if (!angles || angles.length === 0 || !angles.slice(0, MOBILE_ARM_DOF).some(Number.isFinite)) return undefined;
  return MOBILE_ARM_JOINTS.map((j, i) => {
    const v = angles[i];
    return v !== undefined && Number.isFinite(v) ? v : j.restRad;
  }) as MobileArmAngles;
}

/** Resolve one authored joint (`arm1`..`arm7`) from an accepted native 7-axis or legacy packet. */
export function mobileArmLinkAngle(name: string, angles: readonly number[] | undefined): number | undefined {
  const idx = jointIndex.get(name);
  if (idx === undefined) return undefined;
  return resolveMobileArmAngles(angles)?.[idx];
}

/** Midpoint between the two parallel rubber grip pads in the `gripper` link frame. */
export function mobileArmGripperPadCenterLocal(opening = 0): V3 {
  const lean = mobileArmGripperLean(opening, 0);
  return [
    0,
    MOBILE_ARM.gripperInnerPinY + MOBILE_ARM.gripperReachM * Math.cos(lean) + MOBILE_ARM.gripperPadMidOffsetY,
    0,
  ];
}

/**
 * Seven-link forward kinematics from the `gripper` link frame into the chassis (base link 0)
 * Three.js frame (`x` forward, `y` up, `z` right).
 */
export function mobileArmPointLocal(angles: readonly number[] | undefined, pointInGripper: V3 = [0, 0, 0]): V3 {
  const q = resolveMobileArmAngles(angles) ?? MOBILE_ARM_REST;
  let p = add3(MOBILE_ARM.gripperOffset, pointInGripper);
  for (let i = MOBILE_ARM_JOINTS.length - 1; i >= 0; i--) {
    const j = MOBILE_ARM_JOINTS[i]!;
    p = add3(j.at, rotateAxis(j.axis, q[i]!, p));
  }
  return p;
}

/** Gripper link origin (`[0, 0, 0]` in `gripper` frame) in chassis-local Three.js coordinates. */
export function mobileArmGripperOriginLocal(angles: readonly number[] | undefined): V3 {
  return mobileArmPointLocal(angles, [0, 0, 0]);
}

/** Midpoint between the two parallel rubber grip pads in chassis-local Three.js coordinates. */
export function mobileArmGripLocal(angles: readonly number[] | undefined, opening = 0): V3 {
  return mobileArmPointLocal(angles, mobileArmGripperPadCenterLocal(opening));
}
