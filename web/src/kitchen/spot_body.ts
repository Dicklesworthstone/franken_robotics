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
 * - `assumed`: the mass reconciliation below.
 *
 * The URDF's masses contradict Boston Dynamics' figures. Its body link alone is 32.86 kg, about the whole robot's
 * published net weight, and its legs add 4 × 4.37 kg on top: 50.34 kg against 32.5 kg. Its arm links sum to 6.011 kg
 * against the arm's published 8 kg. The body inertia is an isotropic 0.13144 kg m², a placeholder. `spotMassModel`
 * keeps the per-link leg and arm masses. It gives the body the remainder of the published 32.5 kg (as a uniform box of
 * its collision bounds) and puts the arm's missing 1.989 kg in its shoulder base (`arm_link_sh0`, inertia scaled
 * with its mass). The result is 32.5 kg plus the 8 kg arm.
 */

import { Maker, ball, box as cadBox, cyl, taper, trunk, type Body, type V3 as FigV3 } from "../figures/bodies";
import { QUAD_ARM, SPOT_ARM_SHOULDER, quadArm } from "../figures/quad-arm";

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

/**
 * Menagerie's link names and the arm-dog's (`quadArmUrdf`). The world's controller, the grips and the fleet find legs,
 * arm joints and the jaw by the arm-dog's names, so the URDF carries those; each joint takes its child link's name.
 */
export const SPOT_WORLD_LINK: Readonly<Record<string, string>> = {
  body: "base",
  ...Object.fromEntries(([["fl", "fore.left"], ["fr", "fore.right"], ["hl", "hind.left"], ["hr", "hind.right"]] as const)
    .flatMap(([m, w]) => ([["hip", "hip"], ["uleg", "thigh"], ["lleg", "shank"]] as const).map(([a, b]) => [`${m}_${a}`, `${w}.${b}`]))),
  arm_link_sh0: "arm.shoulder.yaw", arm_link_sh1: "arm.shoulder.pitch", arm_link_hr0: "arm.upper",
  arm_link_el0: "arm.elbow.pitch", arm_link_el1: "arm.elbow.roll", arm_link_wr0: "arm.wrist.pitch",
  arm_link_wr1: "arm.wrist.roll", arm_link_fngr: "arm.jaw",
};

const jointLink = (joint: string) => MENAGERIE_SPOT_ARM_LINKS.find((l) => l.joint?.name === joint)!;

/** The world's name of a Menagerie joint: its child link's. */
export const spotWorldJoint = (joint: string): string => SPOT_WORLD_LINK[jointLink(joint).name]!;

/** The arm-dog's pitch joints turn about -y, Menagerie's about +y: the URDF takes the arm-dog's sense. */
const isPitch = (j: SpotJoint) => j.axis[1] === 1;

/** A Menagerie joint angle in the world's convention: the knees from `SPOT_KNEE_ZERO`, every pitch joint reversed. */
export function spotWorldAngle(joint: string, q: number): number {
  const turned = isKnee(joint) ? q - SPOT_KNEE_ZERO : q;
  return isPitch(jointLink(joint).joint!) && turned !== 0 ? -turned : turned;
}

/**
 * Boston Dynamics' published motor limits for Spot (Spot SDK 5.2.0, Joint Control, Supplemental Data,
 * https://dev.bostondynamics.com/docs/concepts/joint_control/supplemental_data): per joint, its gear ratio and its motor's
 * largest torque [N m at the motor; the table gives no unit, and the knee table below confirms it: 1.50 x its ratio is its
 * printed output torque]. A joint's limit is their product. SH1 and EL0 share two motors through a coupling, so each is
 * given the ratio of one; together they can hold less than both limits at once.
 */
export const BD_SPOT_MOTORS: Readonly<Record<string, { ratio: number; motorNm: number }>> = {
  hx: { ratio: 51, motorNm: 0.88 }, hy: { ratio: 51, motorNm: 0.88 }, kn: { ratio: NaN, motorNm: 1.50 },
  arm_sh0: { ratio: 101, motorNm: 0.89 }, arm_sh1: { ratio: 101, motorNm: 0.89 }, arm_el0: { ratio: 101, motorNm: 0.89 },
  arm_el1: { ratio: 101, motorNm: 0.23 }, arm_wr0: { ratio: 101, motorNm: 0.23 }, arm_wr1: { ratio: 101, motorNm: 0.23 },
  arm_f1x: { ratio: 56.55, motorNm: 0.20 },
};

/**
 * The knee's ball-screw and push-rod give it a ratio that varies with its angle, so its torque limit does too: Boston
 * Dynamics' table (https://dev.bostondynamics.com/docs/concepts/joint_control/knee_torque_limits), as printed: knee angle
 * [rad, Menagerie's convention], transmission ratio (in/out), largest output torque [N m]. 101 rows, -2.7929 to -0.2471.
 */
export const BD_SPOT_KNEE_TABLE: readonly (readonly [number, number, number])[] = [
  [-2.792900, -24.776718, 37.165077],
  [-2.767442, -26.290108, 39.435162],
  [-2.741984, -27.793369, 41.690054],
  [-2.716526, -29.285997, 43.928996],
  [-2.691068, -30.767536, 46.151304],
  [-2.665610, -32.237423, 48.356134],
  [-2.640152, -33.695168, 50.542751],
  [-2.614694, -35.140221, 52.710331],
  [-2.589236, -36.572052, 54.858078],
  [-2.563778, -37.990086, 56.985128],
  [-2.538320, -39.393730, 59.090595],
  [-2.512862, -40.782406, 61.173609],
  [-2.487404, -42.155487, 63.233231],
  [-2.461946, -43.512371, 65.268557],
  [-2.436488, -44.852371, 67.278557],
  [-2.411030, -46.174873, 69.262310],
  [-2.385572, -47.479156, 71.218735],
  [-2.360114, -48.764549, 73.146824],
  [-2.334656, -50.030334, 75.045502],
  [-2.309198, -51.275761, 76.913641],
  [-2.283740, -52.500103, 78.750154],
  [-2.258282, -53.702587, 80.553881],
  [-2.232824, -54.882442, 82.323664],
  [-2.207366, -56.038860, 84.058290],
  [-2.181908, -57.171028, 85.756542],
  [-2.156450, -58.278133, 87.417200],
  [-2.130992, -59.359314, 89.038971],
  [-2.105534, -60.413738, 90.620607],
  [-2.080076, -61.440529, 92.160793],
  [-2.054618, -62.438812, 93.658218],
  [-2.029160, -63.407692, 95.111538],
  [-2.003702, -64.346268, 96.519402],
  [-1.978244, -65.253670, 97.880505],
  [-1.952786, -66.128944, 99.193417],
  [-1.927328, -66.971176, 100.456764],
  [-1.901870, -67.779457, 101.669186],
  [-1.876412, -68.552864, 102.829296],
  [-1.850954, -69.290451, 103.935677],
  [-1.825496, -69.991325, 104.986988],
  [-1.800038, -70.654541, 105.981812],
  [-1.774580, -71.279190, 106.918785],
  [-1.749122, -71.864319, 107.796478],
  [-1.723664, -72.409088, 108.613632],
  [-1.698206, -72.912567, 109.368851],
  [-1.672748, -73.373871, 110.060806],
  [-1.647290, -73.792130, 110.688194],
  [-1.621832, -74.166512, 111.249767],
  [-1.596374, -74.496147, 111.744221],
  [-1.570916, -74.780251, 112.170376],
  [-1.545458, -75.017998, 112.526997],
  [-1.520000, -75.208656, 112.812984],
  [-1.494542, -75.351448, 113.027172],
  [-1.469084, -75.445686, 113.168530],
  [-1.443626, -75.490677, 113.236015],
  [-1.418168, -75.485771, 113.228657],
  [-1.392710, -75.430344, 113.145515],
  [-1.367252, -75.323830, 112.985744],
  [-1.341794, -75.165688, 112.748531],
  [-1.316336, -74.955406, 112.433109],
  [-1.290878, -74.692551, 112.038826],
  [-1.265420, -74.376694, 111.565041],
  [-1.239962, -74.007477, 111.011215],
  [-1.214504, -73.584579, 110.376869],
  [-1.189046, -73.107742, 109.661613],
  [-1.163588, -72.576752, 108.865128],
  [-1.138130, -71.991455, 107.987183],
  [-1.112672, -71.351707, 107.027561],
  [-1.087214, -70.657486, 105.986229],
  [-1.061756, -69.908813, 104.863220],
  [-1.036298, -69.105721, 103.658581],
  [-1.010840, -68.248337, 102.372505],
  [-0.985382, -67.336861, 101.005291],
  [-0.959924, -66.371513, 99.557270],
  [-0.934466, -65.352615, 98.028923],
  [-0.909008, -64.280533, 96.420799],
  [-0.883550, -63.155693, 94.733540],
  [-0.858092, -61.978588, 92.967882],
  [-0.832634, -60.749775, 91.124662],
  [-0.807176, -59.469845, 89.204767],
  [-0.781718, -58.139503, 87.209255],
  [-0.756260, -56.759487, 85.139231],
  [-0.730802, -55.330616, 82.995924],
  [-0.705344, -53.853729, 80.780594],
  [-0.679886, -52.329796, 78.494694],
  [-0.654428, -50.759762, 76.139643],
  [-0.628970, -49.144699, 73.717049],
  [-0.603512, -47.485737, 71.228605],
  [-0.578054, -45.784004, 68.676006],
  [-0.552596, -44.040764, 66.061146],
  [-0.527138, -42.257267, 63.385900],
  [-0.501680, -40.434883, 60.652325],
  [-0.476222, -38.574947, 57.862421],
  [-0.450764, -36.678982, 55.018473],
  [-0.425306, -34.748432, 52.122648],
  [-0.399848, -32.784836, 49.177254],
  [-0.374390, -30.789810, 46.184715],
  [-0.348932, -28.764952, 43.147428],
  [-0.323474, -26.711969, 40.067954],
  [-0.298016, -24.632576, 36.948864],
  [-0.272558, -22.528547, 33.792821],
  [-0.247100, -20.401667, 30.602500],
];

/** The knee's largest torque at Menagerie angle `q` [N m], interpolated in Boston Dynamics' table (its ends outside it). */
export function spotKneeLimitNm(q: number): number {
  const t = BD_SPOT_KNEE_TABLE;
  if (q <= t[0]![0]) return t[0]![2];
  for (let i = 1; i < t.length; i++) {
    if (q <= t[i]![0]) {
      const [q0, , y0] = t[i - 1]!, [q1, , y1] = t[i]!;
      return y0 + (y1 - y0) * (q - q0) / (q1 - q0);
    }
  }
  return t[t.length - 1]![2];
}

/**
 * Joint efforts [N m]. The legs take Boston Dynamics' published limits (`BD_SPOT_MOTORS`): 44.88 at each hip. The world
 * takes one effort per joint, so the knee carries its limit at Menagerie's home bend (-1.8 rad, 106.0 N m); over the
 * bends a trot uses it is 90 to 113 N m, and it falls to 31 N m at the straight end and 37 at the folded end. The arm's
 * and wrist's are the Spot Arm URDF's effort limits, as Menagerie's forceranges carry them (published-anchor); the
 * supplemental table gives less for the forearm roll and wrist (23.2 N m) and the gripper (11.3 N m against Menagerie's
 * class value of 30, assumed), a disagreement between the two published sources that is recorded, not settled, here.
 */
export function spotEffort(joint: string): number {
  const leg = joint.match(/^(?:fl|fr|hl|hr)_(hx|hy|kn)$/);
  if (leg?.[1] === "kn") return spotKneeLimitNm(SPOT_KNEE_ZERO);
  const motor = leg ? BD_SPOT_MOTORS[leg[1]!] : undefined;
  if (motor) return motor.ratio * motor.motorNm;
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

/**
 * The URDF the world imports: reconciled masses, Menagerie frames and ranges, box and foot-sphere colliders, in the
 * arm-dog's names and joint senses (`SPOT_WORLD_LINK`, `spotWorldAngle`).
 */
export function spotUrdf(): string {
  const { links } = spotMassModel();
  const out = ['<robot name="spot">'];
  for (const l of links) {
    const i = l.inertia;
    let xml = `<link name="${SPOT_WORLD_LINK[l.name]}"><inertial>${origin(l.com)}<mass value="${f(l.mass)}"/><inertia ixx="${f(i[0])}" ` +
      `ixy="${f(i[1])}" ixz="${f(i[2])}" iyy="${f(i[3])}" iyz="${f(i[4])}" izz="${f(i[5])}"/></inertial>`;
    for (const b of l.boxes) {
      xml += `<collision>${origin(b.center)}<geometry><box size="${vs(b.half.map((h) => 2 * h))}"/></geometry></collision>`;
    }
    for (const s of l.spheres) xml += `<collision>${origin(s.center)}<geometry><sphere radius="${f(s.radius)}"/></geometry></collision>`;
    out.push(xml + "</link>");
  }
  for (const l of links) {
    if (!l.parent) continue;
    const j = l.joint, zero = j && isKnee(j.name) ? SPOT_KNEE_ZERO : 0, name = SPOT_WORLD_LINK[l.name]!;
    const ends = `<parent link="${SPOT_WORLD_LINK[l.parent]}"/><child link="${name}"/>${origin(l.xyz, zero)}`;
    if (!j) {
      out.push(`<joint name="${name}" type="fixed">${ends}</joint>`);
      continue;
    }
    const [lower, upper] = [spotWorldAngle(j.name, j.lower), spotWorldAngle(j.name, j.upper)].sort((x, y) => x - y);
    out.push(`<joint name="${name}" type="revolute">${ends}<axis xyz="${vs(isPitch(j) ? j.axis.map((x) => -x) : j.axis)}"/>` +
      `<limit lower="${f(lower!)}" upper="${f(upper!)}" effort="${f(spotEffort(j.name))}" velocity="12"/></joint>`);
  }
  out.push("</robot>");
  return out.join("");
}

/**
 * CAD body matching Menagerie Spot (`MENAGERIE_SPOT_ARM_LINKS`) with the Spot Arm mounted at `SPOT_ARM_SHOULDER`
 * (`[0.292, 0.188, 0]` in figure x-forward, y-up, z-right). Uses Spot's real 0.32/0.3365 m backward-bending legs and
 * 0.892 x 0.256 x 0.205 m chassis so the scene's CAD contact and grasp checks match the world's `spotUrdf()` without
 * forcing Spot's 1.8 rad knee bend onto the authored 0.25 m forward-bending figure.
 */
export function spotBody(idle = false): Body {
  const mk = new Maker();
  const bodyBox = MENAGERIE_SPOT_ARM_LINKS[0]!.boxes[0]!;
  const toFig = (v: V3): FigV3 => [v[0], v[2], -v[1]];
  mk.add(trunk([
    cadBox([2 * bodyBox.half[0], 2 * bodyBox.half[2], 2 * bodyBox.half[1]], toFig(bodyBox.center), "amber"),
  ]));
  const legSpecs = [
    ["fore.left", "fl_hip", "fl_uleg", "fl_lleg"],
    ["fore.right", "fr_hip", "fr_uleg", "fr_lleg"],
    ["hind.left", "hl_hip", "hl_uleg", "hl_lleg"],
    ["hind.right", "hr_hip", "hr_uleg", "hr_lleg"],
  ] as const;
  const byName = new Map(MENAGERIE_SPOT_ARM_LINKS.map((l) => [l.name, l]));
  const restThigh = spotWorldAngle("fl_hy", SPOT_HOME.fl_hy!);
  const restShank = -SPOT_KNEE_ZERO;
  for (const [prefix, hipName, thighName, shankName] of legSpecs) {
    const hipLink = byName.get(hipName)!, thighLink = byName.get(thighName)!, shankLink = byName.get(shankName)!;
    const footSphere = shankLink.spheres[0]!;
    const hip = mk.add({
      name: `${prefix}.hip`,
      parent: 0,
      at: toFig(hipLink.xyz),
      joint: "x",
      turn: () => 0,
      parts: [],
    });
    const thigh = mk.add({
      name: `${prefix}.thigh`,
      parent: hip,
      at: toFig(thighLink.xyz),
      joint: "z",
      turn: () => restThigh,
      // Slender Spot upper leg (0.046 m wide at y = ±0.1658 m -> 14.6 mm clear of the 0.256 m chassis; stops 60 mm above
      // the knee pivot so the shank clears past Spot's 2.79 rad flexion limit).
      parts: [
        cyl(0.044, 0.046, [0, 0, 0], "dark", "z"),
        cadBox([0.070, 0.230, 0.046], [0, -0.145, 0], "amber"),
      ],
    });
    mk.add({
      name: `${prefix}.shank`,
      parent: thigh,
      at: toFig(shankLink.xyz),
      joint: "z",
      turn: () => restShank,
      parts: [
        cyl(0.030, 0.040, [0, 0, 0], "steel", "z"),
        taper([0, -0.025, 0], [0, -0.305, 0], 0.022, 0.015, "dark"),
        ball(footSphere.radius, toFig(footSphere.center), "rubber"),
      ],
    });
  }
  const base: Body = {
    links: mk.links,
    height: 0.46,
    speed: 0,
    cycle: QUAD_ARM.cycle,
    size: BD_SPOT_PUBLISHED.lengthM,
  };
  return quadArm(base, idle, SPOT_ARM_SHOULDER);
}
