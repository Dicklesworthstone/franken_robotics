/**
 * Spot with its arm, from vendor-published parameters, as a world body to replace the authored arm-dog
 * (frob-kitchen-armdog-spot-parameters-yup2o, first slice: the body, and a native standing test).
 *
 * Sources and their labels:
 * - `published-anchor` (vendor): Boston Dynamics, "About Spot" (dev.bostondynamics.com/docs/concepts/about_spot,
 *   Spot Gamma, read 2026-12-12). Net weight 32.5 kg; length 1100 mm, width 500 mm, standing height 840 mm, sitting
 *   height 191 mm; payload 14 kg; range of motion hip X ±45°, hip Y ±91° with a 50° bias, knee 14-160°. Spot Arm:
 *   8 kg (spot-sdk docs/concepts/arm/arm_specification.md, as `QUAD_ARM.armMassKg` cites).
 * - `published-anchor` (geometry and link inertials): MuJoCo Menagerie boston_dynamics_spot/spot_arm.xml at
 *   526cc497b73413ecd990200b926be9357c6e6b26 (BSD-3-Clause, Copyright (c) 2021 Clearpath Robotics Inc.). Menagerie
 *   derives it from bdaiinstitute/spot_ros2's spot_simple.urdf.xacro and spot_arm_macro.urdf. It supplies the joint
 *   frames, axes and ranges, link masses, centres of mass, inertias and collision meshes (reduced here to each link's
 *   bounding box), and the 0.036 m foot spheres. Its arm armature and every position gain are heuristic (its README),
 *   and the ±1000 N m leg force range is a placeholder; none of those is used.
 * - `assumed`: the mass reconciliation below, and the leg efforts.
 *
 * The URDF's masses contradict Boston Dynamics' figures. Its body link alone is 32.86 kg, about the whole robot's
 * published net weight, and its legs add 4 × 4.37 kg on top: 50.34 kg against 32.5 kg. Its arm links sum to 6.011 kg
 * against the arm's published 8 kg. The body inertia is an isotropic 0.13144 kg m², a placeholder. `spotMassModel`
 * keeps the per-link leg and arm masses. It gives the body the remainder of the published 32.5 kg (as a uniform box of
 * its collision bounds) and puts the arm's missing 1.989 kg in its shoulder base (`arm_link_sh0`, inertia scaled
 * with its mass). The result is 32.5 kg plus the 8 kg arm.
 */

type V3 = [number, number, number];
export interface SpotJoint {
  name: string;
  axis: V3;
  lower: number;
  upper: number;
  /** Menagerie's heuristic arm armature (not identified from hardware); recorded, not used. */
  armatureHeuristic?: number;
}
export interface SpotLink {
  name: string;
  parent: string | null;
  /** The joint origin in the parent's frame (no rotation in this model) [m]. */
  xyz: V3;
  joint: SpotJoint | null;
  mass: number;
  com: V3;
  /** [ixx, ixy, ixz, iyy, iyz, izz] about the centre of mass, in the link frame [kg m²]. */
  inertia: [number, number, number, number, number, number];
  boxes: { center: V3; half: V3 }[];
  spheres: { radius: number; center: V3 }[];
}

export const BD_SPOT_PUBLISHED = {
  netKg: 32.5, armKg: 8, payloadKg: 14, lengthM: 1.1, widthM: 0.5, standingHeightM: 0.84, sittingHeightM: 0.191,
  hipXDeg: 45, hipYDeg: 91, hipYBiasDeg: 50, kneeDeg: [14, 160] as const,
} as const;

/** Menagerie's `home` keyframe: legs (hx, hy, kn) = (0, 1.04, -1.8), the arm stowed. */
export const SPOT_HOME: Readonly<Record<string, number>> = {
  fl_hx: 0, fl_hy: 1.04, fl_kn: -1.8, fr_hx: 0, fr_hy: 1.04, fr_kn: -1.8,
  hl_hx: 0, hl_hy: 1.04, hl_kn: -1.8, hr_hx: 0, hr_hy: 1.04, hr_kn: -1.8,
  arm_sh0: 0, arm_sh1: -3.14, arm_el0: 3.06, arm_el1: 0, arm_wr0: 0, arm_wr1: 0, arm_f1x: 0,
};

/**
 * The world's zero for each knee, in Menagerie's angle [rad]: its home bend. The world imports a body at zero joint
 * angles and refuses one outside a joint's range, and Spot's knee range (-2.7929 to about -0.25) excludes 0. The URDF
 * therefore turns each knee's joint frame by this pitch about the knee axis and shifts the range by the same amount.
 * Both rotations are about y, so R_y(zero) · R_y(q - zero) = R_y(q) and the geometry is Menagerie's exactly.
 */
export const SPOT_KNEE_ZERO = -1.8;
const isKnee = (joint: string) => /_kn$/.test(joint);

/** A Menagerie joint angle in the world's convention (`SPOT_KNEE_ZERO`). */
export function spotWorldAngle(joint: string, q: number): number {
  return isKnee(joint) ? q - SPOT_KNEE_ZERO : q;
}

/**
 * Joint efforts [N m]. The arm's and wrist's are the Spot Arm URDF's effort limits, as Menagerie's forceranges carry
 * them (published-anchor). Boston Dynamics publishes no leg torques, and Menagerie's ±1000 is a placeholder. The legs
 * keep the arm-dog's 48 N m estimate (assumed), so the swap changes only the body. The gripper's 30 N m is Menagerie's
 * class value (assumed).
 */
export function spotEffort(joint: string): number {
  if (/^(fl|fr|hl|hr)_(hx|hy|kn)$/.test(joint)) return 48;
  if (/^arm_(sh0|sh1|el0|el1)$/.test(joint)) return 90;
  return 30;
}

// Generated from MuJoCo Menagerie boston_dynamics_spot/spot_arm.xml (sha256 21dc1937f9c926162020616429d4b330ace498d8d09a70a19a4082baf07378cb) and its collision OBJs.
export const MENAGERIE_SPOT_ARM_LINKS: readonly SpotLink[] = [
  {"name": "body", "parent": null, "xyz": [0.0, 0.0, 0.75], "joint": null, "mass": 32.86, "com": [0.0063944, -9.81216e-05, 0.000911379], "inertia": [0.13144, 0.0, 0.0, 0.13144, 0.0, 0.13144], "boxes": [{"center": [0.006368, -4.4e-05, 0.000483], "half": [0.445831, 0.128149, 0.102484]}], "spheres": []},
  {"name": "fl_hip", "parent": "body", "xyz": [0.29785, 0.055, 0.0], "joint": {"name": "fl_hx", "axis": [1.0, 0.0, 0.0], "lower": -0.785398, "upper": 0.785398}, "mass": 1.68, "com": [-0.00537435, 0.0128418, 9.87523e-05], "inertia": [0.00211474, 0.0, 0.0, 0.00181296, 0.0, 0.00226544], "boxes": [], "spheres": []},
  {"name": "fl_uleg", "parent": "fl_hip", "xyz": [0.0, 0.1108, 0.0], "joint": {"name": "fl_hy", "axis": [0.0, 1.0, 0.0], "lower": -0.898845, "upper": 2.29511}, "mass": 2.34, "com": [0.00514237, -0.00243237, -0.121009], "inertia": [0.0275596, 0.0, 0.0, 0.0273549, 0.0, 0.00284815], "boxes": [{"center": [-0.000148, -0.008447, -0.135169], "half": [0.060418, 0.075273, 0.218882]}], "spheres": []},
  {"name": "fl_lleg", "parent": "fl_uleg", "xyz": [0.025, 0.0, -0.32], "joint": {"name": "fl_kn", "axis": [0.0, 1.0, 0.0], "lower": -2.7929, "upper": -0.254402}, "mass": 0.35, "com": [0.00225794, 4.6076e-05, -0.180082], "inertia": [0.00399902, 0.0, 0.0, 0.00405032, 0.0, 0.00014934], "boxes": [{"center": [0.002205, 0.001115, -0.138024], "half": [0.037076, 0.022914, 0.191976]}], "spheres": [{"radius": 0.036, "center": [0.0, 0.0, -0.3365]}]},
  {"name": "fr_hip", "parent": "body", "xyz": [0.29785, -0.055, 0.0], "joint": {"name": "fr_hx", "axis": [1.0, 0.0, 0.0], "lower": -0.785398, "upper": 0.785398}, "mass": 1.68, "com": [-0.00537435, -0.0128418, -9.87523e-05], "inertia": [0.00211474, 0.0, 0.0, 0.00181296, 0.0, 0.00226544], "boxes": [], "spheres": []},
  {"name": "fr_uleg", "parent": "fr_hip", "xyz": [0.0, -0.1108, 0.0], "joint": {"name": "fr_hy", "axis": [0.0, 1.0, 0.0], "lower": -0.898845, "upper": 2.24363}, "mass": 2.34, "com": [0.00514237, 0.00243237, -0.121009], "inertia": [0.0275596, 0.0, 0.0, 0.0273549, 0.0, 0.00284815], "boxes": [{"center": [-0.000218, 0.008446, -0.13503], "half": [0.060374, 0.075331, 0.218848]}], "spheres": []},
  {"name": "fr_lleg", "parent": "fr_uleg", "xyz": [0.025, 0.0, -0.32], "joint": {"name": "fr_kn", "axis": [0.0, 1.0, 0.0], "lower": -2.7929, "upper": -0.255648}, "mass": 0.35, "com": [0.00225794, 4.6076e-05, -0.180082], "inertia": [0.00399902, 0.0, 0.0, 0.00405032, 0.0, 0.00014934], "boxes": [{"center": [0.001992, -0.002136, -0.138071], "half": [0.037192, 0.022923, 0.191929]}], "spheres": [{"radius": 0.036, "center": [0.0, 0.0, -0.3365]}]},
  {"name": "hl_hip", "parent": "body", "xyz": [-0.29785, 0.055, 0.0], "joint": {"name": "hl_hx", "axis": [1.0, 0.0, 0.0], "lower": -0.785398, "upper": 0.785398}, "mass": 1.68, "com": [0.00537435, 0.0128418, -9.87523e-05], "inertia": [0.00211474, 0.0, 0.0, 0.00181296, 0.0, 0.00226544], "boxes": [], "spheres": []},
  {"name": "hl_uleg", "parent": "hl_hip", "xyz": [0.0, 0.1108, 0.0], "joint": {"name": "hl_hy", "axis": [0.0, 1.0, 0.0], "lower": -0.898845, "upper": 2.29511}, "mass": 2.34, "com": [0.00514237, -0.00243237, -0.121009], "inertia": [0.0275596, 0.0, 0.0, 0.0273549, 0.0, 0.00284815], "boxes": [{"center": [-0.000148, -0.008447, -0.135169], "half": [0.060418, 0.075273, 0.218882]}], "spheres": []},
  {"name": "hl_lleg", "parent": "hl_uleg", "xyz": [0.025, 0.0, -0.32], "joint": {"name": "hl_kn", "axis": [0.0, 1.0, 0.0], "lower": -2.7929, "upper": -0.247067}, "mass": 0.35, "com": [0.00225794, 4.6076e-05, -0.180082], "inertia": [0.00399902, 0.0, 0.0, 0.00405032, 0.0, 0.00014934], "boxes": [{"center": [0.002205, 0.001115, -0.138024], "half": [0.037076, 0.022914, 0.191976]}], "spheres": [{"radius": 0.036, "center": [0.0, 0.0, -0.3365]}]},
  {"name": "hr_hip", "parent": "body", "xyz": [-0.29785, -0.055, 0.0], "joint": {"name": "hr_hx", "axis": [1.0, 0.0, 0.0], "lower": -0.785398, "upper": 0.785398}, "mass": 1.68, "com": [0.00537435, -0.0128418, 9.87523e-05], "inertia": [0.00211474, 0.0, 0.0, 0.00181296, 0.0, 0.00226544], "boxes": [], "spheres": []},
  {"name": "hr_uleg", "parent": "hr_hip", "xyz": [0.0, -0.1108, 0.0], "joint": {"name": "hr_hy", "axis": [0.0, 1.0, 0.0], "lower": -0.898845, "upper": 2.29511}, "mass": 2.34, "com": [0.00514237, 0.00243237, -0.121009], "inertia": [0.0275596, 0.0, 0.0, 0.0273549, 0.0, 0.00284815], "boxes": [{"center": [-0.000218, 0.008446, -0.13503], "half": [0.060374, 0.075331, 0.218848]}], "spheres": []},
  {"name": "hr_lleg", "parent": "hr_uleg", "xyz": [0.025, 0.0, -0.32], "joint": {"name": "hr_kn", "axis": [0.0, 1.0, 0.0], "lower": -2.7929, "upper": -0.248282}, "mass": 0.35, "com": [0.00225794, 4.6076e-05, -0.180082], "inertia": [0.00399902, 0.0, 0.0, 0.00405032, 0.0, 0.00014934], "boxes": [{"center": [0.001992, -0.002136, -0.138071], "half": [0.037192, 0.022923, 0.191929]}], "spheres": [{"radius": 0.036, "center": [0.0, 0.0, -0.3365]}]},
  {"name": "arm_link_sh0", "parent": "body", "xyz": [0.292, 0.0, 0.188], "joint": {"name": "arm_sh0", "axis": [0.0, 0.0, 1.0], "lower": -2.61799, "upper": 3.14159, "armatureHeuristic": 0.01}, "mass": 2.3364, "com": [-0.0123727, -4.52114e-05, -0.021032], "inertia": [0.0090143, 0.0, 0.0, 0.0058351, 0.0, 0.00778748], "boxes": [{"center": [-0.013, -0.0005, -0.0275], "half": [0.066, 0.1055, 0.0795]}], "spheres": []},
  {"name": "arm_link_sh1", "parent": "arm_link_sh0", "xyz": [0.0, 0.0, 0.0], "joint": {"name": "arm_sh1", "axis": [0.0, 1.0, 0.0], "lower": -3.14159, "upper": 0.523599, "armatureHeuristic": 0.01}, "mass": 0.2596, "com": [2.41764e-05, 2.41161e-06, -1.00591e-05], "inertia": [0.000202928, 0.0, 0.0, 0.000170786, 0.0, 0.00020385], "boxes": [], "spheres": []},
  {"name": "arm_link_hr0", "parent": "arm_link_sh1", "xyz": [0.0, 0.0, 0.0], "joint": null, "mass": 1e-06, "com": [0.17047, -0.0019251, 4.48389e-05], "inertia": [6.31263e-10, 0.0, 0.0, 1.14871e-08, 0.0, 1.16111e-08], "boxes": [{"center": [0.169123, -0.001715, -4.5e-05], "half": [0.199209, 0.041215, 0.03305]}], "spheres": []},
  {"name": "arm_link_el0", "parent": "arm_link_hr0", "xyz": [0.3385, 0.0, 0.0], "joint": {"name": "arm_el0", "axis": [0.0, 1.0, 0.0], "lower": 0.0, "upper": 3.14159, "armatureHeuristic": 0.01}, "mass": 0.725, "com": [0.0553741, 0.000236034, 0.048272], "inertia": [0.000821537, 0.0, 0.0, 0.00200479, 0.0, 0.00197228], "boxes": [{"center": [0.054931, 0.0, 0.04319], "half": [0.08282, 0.04622, 0.07088]}], "spheres": []},
  {"name": "arm_link_el1", "parent": "arm_link_el0", "xyz": [0.4033, 0.0, 0.075], "joint": {"name": "arm_el1", "axis": [1.0, 0.0, 0.0], "lower": -2.79253, "upper": 2.79253, "armatureHeuristic": 0.01}, "mass": 0.725, "com": [-0.125784, -0.0136845, 0.000101579], "inertia": [0.000625481, 0.0, 0.0, 0.00440245, 0.0, 0.00451592], "boxes": [{"center": [-0.115371, -0.015125, 0.0], "half": [0.148629, 0.053125, 0.039]}], "spheres": []},
  {"name": "arm_link_wr0", "parent": "arm_link_el1", "xyz": [0.0, 0.0, 0.0], "joint": {"name": "arm_wr0", "axis": [0.0, 1.0, 0.0], "lower": -1.8326, "upper": 1.8326}, "mass": 0.98, "com": [0.00821068, -0.012051, 3.14348e-05], "inertia": [0.000985132, 0.0, 0.0, 0.000891615, 0.0, 0.00123549], "boxes": [{"center": [0.004495, -0.013775, 1.6e-05], "half": [0.049505, 0.053375, 0.038724]}], "spheres": []},
  {"name": "arm_link_wr1", "parent": "arm_link_wr0", "xyz": [0.0, 0.0, 0.0], "joint": {"name": "arm_wr1", "axis": [1.0, 0.0, 0.0], "lower": -2.87979, "upper": 2.87979}, "mass": 0.785, "com": [0.125168, 0.000101374, -0.013998], "inertia": [0.000767414, 0.0, 0.0, 0.00176281, 0.0, 0.00168181], "boxes": [{"center": [0.145577, 0.0, -0.011127], "half": [0.090077, 0.041972, 0.049524]}], "spheres": []},
  {"name": "arm_link_fngr", "parent": "arm_link_wr1", "xyz": [0.11745, 0.0, 0.01482], "joint": {"name": "arm_f1x", "axis": [0.0, 1.0, 0.0], "lower": -1.57, "upper": 0.0, "armatureHeuristic": 0.005}, "mass": 0.2, "com": [0.0478787, -0.000206768, -0.0162879], "inertia": [0.000143996, 0.0, 0.0, 0.000300713, 0.0, 0.000391278], "boxes": [{"center": [0.054255, 0.0, -0.021937], "half": [0.070753, 0.048485, 0.038541]}], "spheres": []},
];

const box = (m: number, h: V3): SpotLink["inertia"] =>
  [m / 3 * (h[1] ** 2 + h[2] ** 2), 0, 0, m / 3 * (h[0] ** 2 + h[2] ** 2), 0, m / 3 * (h[0] ** 2 + h[1] ** 2)];

/** The links with the reconciled masses (see the module comment), and what was changed. */
export function spotMassModel() {
  const links = MENAGERIE_SPOT_ARM_LINKS.map((l) => ({ ...l, com: [...l.com] as V3, inertia: [...l.inertia] as SpotLink["inertia"] }));
  const isArm = (l: SpotLink) => l.name.startsWith("arm_");
  const legKg = links.filter((l) => l.parent !== null && !isArm(l)).reduce((s, l) => s + l.mass, 0);
  const armKg = links.filter(isArm).reduce((s, l) => s + l.mass, 0);
  const body = links.find((l) => l.parent === null)!, shoulder = links.find((l) => l.name === "arm_link_sh0")!;
  const urdfBodyKg = body.mass, urdfArmKg = armKg;
  body.mass = BD_SPOT_PUBLISHED.netKg - legKg;
  body.inertia = box(body.mass, body.boxes[0]!.half);
  const addKg = BD_SPOT_PUBLISHED.armKg - armKg, scale = (shoulder.mass + addKg) / shoulder.mass;
  shoulder.mass += addKg;
  shoulder.inertia = shoulder.inertia.map((x) => x * scale) as SpotLink["inertia"];
  return { links, urdfBodyKg, urdfArmKg, legKg, bodyKg: body.mass, addedArmKg: addKg };
}

const f = (n: number) => (Math.abs(n) < 1e-12 ? "0" : Number(n.toPrecision(9)).toString());
const vs = (v: readonly number[]) => v.map(f).join(" ");
const origin = (xyz: readonly number[], pitch = 0) => `<origin xyz="${vs(xyz)}" rpy="0 ${f(pitch)} 0"/>`;

/** The URDF the world imports: reconciled masses, Menagerie frames and ranges, box and foot-sphere colliders. */
export function spotUrdf(): string {
  const { links } = spotMassModel();
  const out = ['<robot name="spot">'];
  for (const l of links) {
    const i = l.inertia;
    let xml = `<link name="${l.name}"><inertial>${origin(l.com)}<mass value="${f(l.mass)}"/><inertia ixx="${f(i[0])}" ` +
      `ixy="${f(i[1])}" ixz="${f(i[2])}" iyy="${f(i[3])}" iyz="${f(i[4])}" izz="${f(i[5])}"/></inertial>`;
    for (const b of l.boxes) {
      xml += `<collision>${origin(b.center)}<geometry><box size="${vs(b.half.map((h) => 2 * h))}"/></geometry></collision>`;
    }
    for (const s of l.spheres) xml += `<collision>${origin(s.center)}<geometry><sphere radius="${f(s.radius)}"/></geometry></collision>`;
    out.push(xml + "</link>");
  }
  for (const l of links) {
    if (!l.parent) continue;
    const j = l.joint, zero = j && isKnee(j.name) ? SPOT_KNEE_ZERO : 0;
    out.push(j
      ? `<joint name="${j.name}" type="revolute"><parent link="${l.parent}"/><child link="${l.name}"/>${origin(l.xyz, zero)}` +
        `<axis xyz="${vs(j.axis)}"/><limit lower="${f(spotWorldAngle(j.name, j.lower))}" upper="${f(spotWorldAngle(j.name, j.upper))}" ` +
        `effort="${spotEffort(j.name)}" velocity="12"/></joint>`
      : `<joint name="${l.name}_fixed" type="fixed"><parent link="${l.parent}"/><child link="${l.name}"/>${origin(l.xyz)}</joint>`);
  }
  out.push("</robot>");
  return out.join("");
}
