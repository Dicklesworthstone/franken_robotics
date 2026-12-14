import { Maker, add, bolts, box, cap, cyl, mid, ring, rot, slab, strut, type Axis, type Body, type Part, type V3 } from "./bodies";

// Boston Dynamics' arm specification and the dimensioned side elevation in Figure 2:
// https://github.com/boston-dynamics/spot-sdk/blob/master/docs/concepts/arm/arm_specification.md
// The chassis, saddle, elbow offset and joint zero conventions belong to this simulation.
export const QUAD_ARM = {
  massKg: 32, // shared simulated trotter, 24 kg, plus the 8 kg arm and gripper
  armMassKg: 8,
  continuousPayloadKg: 5, // at 0.5 m extension and 22 °C
  jawDepthM: 0.09,
  upperM: 0.33850,
  foreM: 0.40330,
  wristM: 0.11745,
  fingerM: 0.12482,
  elbowOffsetM: 0.072,
  cycle: 6.2, // ten strides of the shared trotter
  fixedPad: "arm.pad.fixed",
  movingPad: "arm.pad.moving",
  wristCamera: "arm.hand.camera",
} as const;

const shoulder: V3 = [0.018, 0.198, 0];
/** Spot Arm shoulder origin in figure coordinates (x forward, y up, z right), from Menagerie `arm_link_sh0` [0.292, 0, 0.188]. */
export const SPOT_ARM_SHOULDER: V3 = [0.292, 0.188, 0];
const elbowCrankM = 0.080;
const contactX = QUAD_ARM.fingerM - 0.020;
const jawPivotY = 0.019;
const jawPivot: V3 = [0, jawPivotY, 0];
const fixedContact: V3 = [contactX, 0, 0];
const movingContact: V3 = [contactX, -jawPivotY, 0];
const origin: V3 = [0, 0, 0];
const joint = (name: string, axis: Axis, at: V3) => ({ name, axis, at });
export const QUAD_ARM_JOINTS = [
  joint("arm.shoulder.yaw", "y", shoulder),
  joint("arm.shoulder.pitch", "z", origin),
  joint("arm.elbow.pitch", "z", [QUAD_ARM.upperM, 0, 0]),
  joint("arm.elbow.roll", "x", [elbowCrankM, QUAD_ARM.elbowOffsetM, 0]),
  joint("arm.wrist.pitch", "z", [QUAD_ARM.foreM - elbowCrankM, 0, 0]),
  joint("arm.wrist.roll", "x", [QUAD_ARM.wristM, 0, 0]),
];
const jawLink = "arm.jaw";
const jointIndex = new Map(QUAD_ARM_JOINTS.map((j, i) => [j.name, i]));
const jawAngle = (opening: number) => Math.max(0, Math.min(1, opening)) * Math.PI / 2;

/** Normalised jaw travel for a requested separation between the two CAD contact points, in metres. */
export function quadArmOpeningForHandle(diameterM: number) {
  const radius = Math.hypot(contactX, jawPivotY);
  return (4 / Math.PI) * Math.asin(Math.min(Math.SQRT1_2, Math.max(0, diameterM) / (2 * radius)));
}

/** Landing-stage reach and return; the kitchen can command the same axes independently of the gait clock. */
export function quadArmCommand(t: number) {
  const phase = t * 2 * Math.PI / QUAD_ARM.cycle;
  const folded = Math.cos(phase);
  const shoulderPitch = 1.67 + 0.43 * folded;
  const elbow = -2.07 - 0.43 * folded;
  return {
    angles: [0.22 * Math.sin(phase), shoulderPitch, elbow, 0.13 * Math.sin(phase), -shoulderPitch - elbow, 0.20 * Math.sin(phase)],
    opening: quadArmOpeningForHandle(0.020 + 0.050 * (1 - folded)),
  };
}

/** Resolve an authored landing joint or a kitchen command using the very same CAD link names. */
export function quadArmLinkAngle(name: string, angles: readonly number[], opening: number): number | undefined {
  if (name === jawLink) return Number.isFinite(opening) ? jawAngle(opening) : undefined;
  const i = jointIndex.get(name);
  const angle = i === undefined ? undefined : angles[i];
  return Number.isFinite(angle) ? angle : undefined;
}

const rotate = (axis: Axis, angle: number, point: V3) =>
  rot(axis === "x" ? [angle, 0, 0] : axis === "y" ? [0, angle, 0] : [0, 0, angle], point);

/** Midpoint of the two inner grip faces in the chassis link's forward/up/right coordinates, in metres. */
export function quadArmGripLocal(angles: readonly number[], opening: number, shoulderPos: V3 = shoulder): V3 {
  let p = mid(fixedContact, add(jawPivot, rotate("z", jawAngle(opening), movingContact)));
  for (let i = QUAD_ARM_JOINTS.length - 1; i >= 0; i--) {
    const j = QUAD_ARM_JOINTS[i]!;
    const at = i === 0 ? shoulderPos : j.at;
    p = add(at, rotate(j.axis, angles[i]!, p));
  }
  return p;
}

/**
 * Place the grip centre on a chassis-local handle with the lower jaw horizontal. Elbow-up branch keeps the
 * forearm clear of the deck. An unreachable target has no joint command; the base must move closer first.
 */
export function quadArmReach(target: V3, opening: number, shoulderPos: V3 = shoulder) {
  const dx = target[0] - shoulderPos[0];
  const dz = target[2] - shoulderPos[2];
  const yaw = Math.atan2(-dz, dx);
  const contact = mid(fixedContact, add(jawPivot, rotate("z", jawAngle(opening), movingContact)));
  const x = Math.hypot(dx, dz) - QUAD_ARM.wristM - contact[0];
  const y = target[1] - shoulderPos[1] - contact[1];
  const fore = Math.hypot(QUAD_ARM.foreM, QUAD_ARM.elbowOffsetM);
  const cosElbow = (x * x + y * y - QUAD_ARM.upperM ** 2 - fore ** 2) / (2 * QUAD_ARM.upperM * fore);
  if (Math.abs(cosElbow) > 1 || !Number.isFinite(cosElbow)) return null;
  const effectiveElbow = -Math.acos(cosElbow);
  const shoulderPitch = Math.atan2(y, x) - Math.atan2(fore * Math.sin(effectiveElbow), QUAD_ARM.upperM + fore * cosElbow);
  const elbow = effectiveElbow - Math.atan2(QUAD_ARM.elbowOffsetM, QUAD_ARM.foreM);
  const wrist = -shoulderPitch - elbow;
  // Conservative joint limits within the published sweeps, in this model's zero convention.
  if (Math.abs(yaw) > 165 * Math.PI / 180 || shoulderPitch < -0.55 || shoulderPitch > 2.85 ||
      elbow < -Math.PI || elbow > 0 || Math.abs(wrist) > 105 * Math.PI / 180) return null;
  return { angles: [yaw, shoulderPitch, elbow, 0, wrist, 0], opening: Math.max(0, Math.min(1, opening)) };
}

/**
 * A reduction housing, output shaft and retaining screws on both faces of a pitch joint. The screws are sunk 0.5 mm into
 * the satin cover, so that their socket floors, half way down the heads, stand 0.6 mm clear of its face.
 */
function pitchDrive(radius: number, width: number): Part[] {
  const parts = [cyl(radius, width, origin, "graphite", "z")];
  for (const side of [-1, 1]) {
    const face: V3 = [0, 0, side * width / 2];
    parts.push(cyl(radius * 0.82, 0.006, face, "satin", "z"), ring(radius * 0.66, 0.0017, face, "steel", "z"),
      bolts(radius * 0.48, 0.002, 6, [0, 0, face[2] + side * 0.0036], side > 0 ? "z" : "-z"));
  }
  return parts;
}

function cowl(length: number, radius: number): Part[] {
  return [
    cap(radius, length - 2 * radius, [length / 2, 0, 0], "amber", "x"),
    { s: "pillow", d: [length * 0.72, radius * 0.75, radius * 1.80], p: [length / 2, -radius * 0.52, 0], m: "graphite" },
    ...[0.22, 0.78].map((f) => ring(radius * 0.99, 0.0015, [length * f, 0, 0], "satin", "x")),
  ];
}

/** Boston Dynamics' arm proportions on a four-legged chassis. All 19 motors own actual link frames. */
export function quadArm(base: Body, idle = false, shoulderPos: V3 = shoulder): Body {
  const mk = new Maker();
  mk.links.push(...base.links);
  const makeFixed = (name: string, parent: number, at: V3, parts: Part[]) => mk.add({ name, parent, at, joint: "fixed", parts });
  makeFixed("arm.saddle", 0, [shoulderPos[0], shoulderPos[1] - 0.095, shoulderPos[2]], [
    { s: "panel", d: [0.220, 0.023, 0.145], p: [0, 0.011, 0], m: "graphite" },
    cyl(0.062, 0.044, [0, 0.044, 0], "satin"), ring(0.059, 0.003, [0, 0.060, 0], "steel"),
    ...[-1, 1].flatMap((x) => [-1, 1].map((z) => bolts(0, 0.004, 1, [x * 0.085, 0.024, z * 0.052], "y"))),
  ]);
  const handCameraOffset: V3 = [0.0405, -0.011, 0.026];
  const parts: Part[][] = [
    [
      cyl(0.060, 0.032, [0, -0.024, 0], "graphite"),
      ...[-1, 1].map((z) => strut([0, -0.030, z * 0.033], [0, 0.008, z * 0.043], 0.013, "satin")),
    ],
    [...pitchDrive(0.055, 0.102), ...cowl(QUAD_ARM.upperM, 0.036)],
    [...pitchDrive(0.043, 0.078),
      strut([0, 0, 0], [elbowCrankM, QUAD_ARM.elbowOffsetM, 0], 0.037, "graphite")],
    [cyl(0.039, 0.039, [0.012, 0, 0], "satin", "x"), ...cowl(QUAD_ARM.foreM - elbowCrankM, 0.030)],
    [...pitchDrive(0.036, 0.067), ...cowl(QUAD_ARM.wristM, 0.028)],
    [
      cyl(0.035, 0.032, [-0.014, 0, 0], "graphite", "x"), ring(0.033, 0.0025, [-0.030, 0, 0], "steel", "x"),
      { s: "panel", d: [0.052, 0.061, 0.061], p: [0.007, 0, 0], m: "satin" },
      slab([0.019, -0.020, 0], [QUAD_ARM.fingerM, -0.014, 0], 0.013, 0.034, "amber"),
      cyl(0.012, 0.063, jawPivot, "steel", "z"),
    ],
  ];
  let parent = 0;
  for (const [i, j] of QUAD_ARM_JOINTS.entries()) {
    parent = mk.add({ name: j.name, parent, at: i === 0 ? shoulderPos : j.at, joint: j.axis,
      turn: (t) => quadArmCommand(idle ? 0 : t).angles[i]!, parts: parts[i]! });
  }
  const jaw = mk.add({ name: jawLink, parent, at: jawPivot, joint: "z", turn: (t) => jawAngle(quadArmCommand(idle ? 0 : t).opening),
    parts: [
      { ...slab(origin, [0.050, 0.009, 0], 0.019, 0.038, "amber"), machinedContactEdges: true },
      slab([0.050, 0.009, 0], [QUAD_ARM.fingerM, -0.006, 0], 0.015, 0.035, "amber"),
    ],
  });
  for (const [name, host, centre, sign] of [
    [QUAD_ARM.fixedPad, parent, fixedContact, -1], [QUAD_ARM.movingPad, jaw, movingContact, 1],
  ] as const) {
    makeFixed(name, host, centre, [box([QUAD_ARM.jawDepthM, 0.009, 0.030], [-0.025, sign * 0.0045, 0], "rubber")]);
  }
  makeFixed(QUAD_ARM.wristCamera, parent, handCameraOffset, [
    cyl(0.0075, 0.008, [-0.005, 0, 0], "satin", "x"), cyl(0.0053, 0.002, [-0.001, 0, 0], "lens", "x"),
  ]);
  return { ...base, links: mk.links, cycle: QUAD_ARM.cycle, size: Math.max(base.size, 1.0) };
}
