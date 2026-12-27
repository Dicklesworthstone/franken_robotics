/**
 * Optimus, Tesla's humanoid, in its second-generation form (December 2023): white moulded shells over a black frame,
 * a glossy black head with a lit visor outline, a knit black neck and waist, exposed black hip housings, roller-screw
 * rams behind the calves and in the forearms, and eleven-joint hands with black fingertip pads.
 *
 * The joint layout is a reconstruction from what Tesla has shown. 28 body actuators (AI Day, 2022): 14 rotary
 * (waist yaw and pitch; per side shoulder pitch, roll and yaw, forearm roll, hip yaw and roll) and 14 linear (per side
 * elbow, two at the wrist, hip pitch, knee, two at the ankle). Tesla showed a two-axis neck, articulated toes and
 * faster 11-DoF hands with fingertip sensing in December 2023. This rig assigns six motors to each hand and couples
 * the other finger joints. The two neck axes and twelve hand motors bring the modeled actuator count to 42.
 *
 * The simulation uses the 5 ft 8 in scale of the 2021 Tesla Bot concept (1.73 m rounded). Proportions come from
 * photographs of Tesla's Gen 2 action figure. At this scale the shoulder caps span 0.53 m, the knees span 0.29 m,
 * and the 0.15 m wide head narrows to 0.13 m at the jaw. Generation-specific references:
 * https://www.youtube.com/watch?v=j0z4FweCy4M (2021 concept)
 * https://www.youtube.com/watch?v=ODSJsviD_SU&t=1877s (2022 hardware and battery)
 * https://www.youtube.com/watch?v=cpraXaw7dyc (Gen 2) and https://shop.tesla.com/product/tesla-bot-action-figure
 *
 * Axes as everywhere in the figures: x forward, y up, z to the right. A positive turn about z swings a hanging limb
 * forward, a positive turn about x swings it towards −z.
 *
 * This module imports the drawing kit from bodies.ts, which imports `optimus` back to list it among the makers, so
 * nothing here may touch the kit while the module loads: every use is inside a function.
 */
import { shoulderBlank, shoulderDrive, seatFloor, type ShoulderTrim } from "./optimus-socket";
import {
  actuator,
  add,
  aim,
  cable,
  cyl,
  eggRadius,
  fine,
  foot,
  gap,
  Maker,
  mid,
  POD_BELLY,
  podDome,
  reach,
  rot,
  scale,
  seam,
  still,
  TAU,
  trunk,
  type Body,
  type Mat,
  type Part,
  type Step,
  type V3,
} from "./bodies";

/** A part of one of the new solids, in its link. */
const ovoid = (r: V3, p: V3, m: Mat, turn?: V3): Part => ({ s: "ovoid", d: r, p, m, r: turn });
const panel = (d: V3, p: V3, m: Mat, turn?: V3): Part => ({ s: "panel", d, p, m, r: turn });
const pillow = (d: V3, p: V3, m: Mat, turn?: V3): Part => ({ s: "pillow", d, p, m, r: turn });
/** A limb shell from a, radius ra, to b, radius rb. */
const pod = (a: V3, b: V3, ra: number, rb: number, m: Mat): Part => ({ s: "pod", d: [rb, Math.hypot(...gap(a, b)), ra], p: mid(a, b), r: aim(gap(a, b)), m });
/**
 * How far a pod from a, radius ra, to b, radius rb, stands from its axis at distance d from a: the outline the renderer
 * turns (podProfile in three-kit.ts), domed 0.7 of a radius at each end, with a belly between.
 */
function podRadius(ra: number, rb: number, len: number, d: number) {
  const h = podDome(rb, len, ra);
  const [y0, y1] = [h * ra, len - h * rb];
  if (d < y0) return ra * Math.sqrt(Math.max(0, 1 - ((y0 - d) / (h * ra)) ** 2));
  if (d > y1) return rb * Math.sqrt(Math.max(0, 1 - ((d - y1) / (h * rb)) ** 2));
  const u = (d - y0) / (y1 - y0);
  return ra + (rb - ra) * u * u * (3 - 2 * u) + POD_BELLY * Math.min(ra, rb) * Math.sin(Math.PI * u) ** 2;
}
/** A panel line down a pod's side, on the side `out` points to, from fraction f0 to f1 of the way from a to b. */
function podSeam(a: V3, b: V3, ra: number, rb: number, out: V3, f0: number, f1: number): Part[] {
  const len = Math.hypot(...gap(a, b));
  const pts = Array.from({ length: 9 }, (_, k) => {
    const f = f0 + ((f1 - f0) * k) / 8;
    return add(add(a, scale(gap(a, b), f)), scale(out, podRadius(ra, rb, len, f * len) + 0.0003));
  });
  return cable(pts, 0.0009, "satin");
}

/* ---------- Proportions, metres ---------- */

/** The upper arm's shell, in the frame of the shoulder's roll: from the top of the shoulder to just above the elbow. */
const ARM_TOP: V3 = [0, 0.05, 0];
const ARM_END: V3 = [0, -0.275, 0];
// Seat the cover 3 mm farther along the same journal and remove those 3 mm
// from its radius. The outside shoulder span and the pitch pivot stay in place.
const ARM_CAP_RADIUS = 0.052;
const armRadius = (y: number) => podRadius(ARM_CAP_RADIUS, 0.043, ARM_TOP[1] - ARM_END[1], ARM_TOP[1] - y);

/** Hip centre above the floor while walking, and standing. */
const HIP = 0.9;
const HIP_IDLE = 0.912;
/** The base, the pelvis, sits this far above the hip centres. */
const PELVIS = 0.075;
/** Hip centre to knee, knee to ankle, ankle to the sole. */
const THIGH = 0.42;
const SHIN = 0.425;
const ANKLE = 0.092;
/** Half the distance between the hips, and between the shoulder pivots. */
const HIP_Z = 0.095;
const WALK_SWAY_M = 0.019;
/** Lateral body travel over a planted foot after the full sideways pelvis excursion. */
export const OPTIMUS_LATERAL_STANCE_M = HIP_Z - 2 * WALK_SWAY_M;
/** The shoulder's turn out from the side of the chest, and the upper arm and forearm. */
const SHOULDER_OUT = 0.05;
const UPPER_ARM = 0.28;
const FOREARM = 0.255;
/** The head: an egg 0.196 deep, 0.225 tall and 0.152 wide. */
const HEAD: V3 = [0.098, 0.1125, 0.076];

/** The fingers, front to back: where each knuckle is across the palm, and how long its two segments are. */
const FINGERS = [
  ["index", 0.027, 0.042, 0.04],
  ["middle", 0.009, 0.046, 0.044],
  ["ring", -0.009, 0.043, 0.041],
  ["little", -0.026, 0.034, 0.032],
] as const;

/**
 * A point on the egg of the head, from the egg's centre: at height y (−1 to 1 of its half-height) and `round` radians
 * round from straight ahead towards +z, lifted off the surface by `off`. The egg narrows below its middle as the
 * renderer draws it, by the kit's eggRadius.
 */
function onHead(y: number, round: number, off: number): V3 {
  const r = Math.sqrt(Math.max(0, 1 - y * y)) * eggRadius(y);
  const [a, b, c] = HEAD;
  const p: V3 = [a * r * Math.cos(round), b * y, c * r * Math.sin(round)];
  const n = Math.hypot(p[0] / a ** 2, p[1] / b ** 2, p[2] / c ** 2) || 1;
  return [p[0] + (off * p[0]) / a ** 2 / n, p[1] + (off * p[1]) / b ** 2 / n, p[2] + (off * p[2]) / c ** 2 / n];
}

export const OPTIMUS_GAIT: Step = { period: 1.1, duty: 0.62, stride: 0.41, lift: 0.07 };

export function optimus(idle: boolean): Body {
  const mk = new Maker();
  const g = idle ? still(OPTIMUS_GAIT) : OPTIMUS_GAIT;
  const hip = idle ? HIP_IDLE : HIP;
  const phase = (t: number, side: number) => t / g.period + (side < 0 ? 0 : 0.5);
  // The pelvis rides highest over the planted foot at mid-stance and shifts sideways over it.
  const bob = (t: number) => (idle ? 0.004 : 0.011) * Math.cos(2 * TAU * (t / g.period - 0.3));
  const sway = (t: number) => -(idle ? 0.008 : WALK_SWAY_M) * Math.cos(TAU * (t / g.period - 0.3));
  const twist = (t: number) => (idle ? 0.015 : 0.055) * Math.sin(TAU * phase(t, -1));

  /* The pelvis: a glossy black shell over the hip drives, broad at the waist and narrowing to the fork. */
  mk.add(
    trunk([
      ovoid([0.094, 0.066, 0.132], [0.002, -0.006, 0], "gloss"),
    ]),
  );

  /* The waist turns the chest against the swing of the hips, and pitches it a little forward. */
  const yaw = mk.add({
    name: "waist.yaw",
    parent: 0,
    at: [0, 0.045, 0],
    joint: "y",
    turn: twist,
    parts: [cyl(0.065, 0.04, [0, 0, 0], "satin"), pod([0, -0.02, 0], [0, 0.12, 0], 0.088, 0.098, "knit")],
  });
  const chest = mk.add({
    name: "waist.pitch",
    parent: yaw,
    at: [0, 0.055, 0],
    joint: "z",
    turn: () => -0.035,
    parts: [
      // The chest shell, one moulding broad over the ribs and narrowing to the waist, and the black yoke over the
      // shoulders that the neck rises from.
      { s: "optimus-chest", d: [0.228, 0.31, 0.324], p: [0.006, 0.205, 0], m: "pearl" },
      ovoid([0.09, 0.042, 0.105], [-0.008, 0.358, 0], "knit"),
      // The neck straps and side frames share the clearance cut around each drive.
      ...(["optimus-strap-left", "optimus-strap-right", "optimus-flank-left", "optimus-flank-right"] as const)
        .map((s: ShoulderTrim): Part => {
          const { d, p, r } = shoulderBlank(s);
          return { s, d, p, r, m: "gloss" };
        }),
      // A stationary thrust face supports the inboard end of each motor.
      ...([-1, 1] as const).map(side => ({
        ...cyl(.024, shoulderDrive.running, [0, shoulderDrive.y, side * (seatFloor + shoulderDrive.running / 2)], "steel", "z"),
        bearingMates: [side < 0 ? "left.shoulder.pitch" : "right.shoulder.pitch"],
      })),
    ],
  });

  /* The neck turns the head against the waist, so that the cameras hold their line, and tips it to the floor ahead. */
  const neckYaw = mk.add({
    name: "neck.yaw",
    parent: chest,
    at: [0.004, 0.375, 0],
    joint: "y",
    turn: (t) => -twist(t),
    parts: [pod([0, -0.02, 0], [0, 0.07, 0], 0.05, 0.043, "knit"), cyl(0.04, 0.02, [0, -0.005, 0], "satin")],
  });
  const neckPitch = mk.add({
    name: "neck.pitch",
    parent: neckYaw,
    at: [0, 0.045, 0],
    joint: "z",
    turn: (t) => (idle ? -0.05 : -0.1) + 0.012 * Math.cos(2 * TAU * (t / g.period - 0.3)),
    parts: [cyl(0.022, 0.07, [0, 0, 0], "satin", "z"), pod([0, -0.01, 0], [0.008, 0.05, 0], 0.041, 0.036, "knit")],
  });
  const eggAt: V3 = [0, 0.108, 0];
  const led = (s: number) =>
    // The lit outline of the visor: up the cheek on each side from under the chin, where the two sides meet.
    Array.from({ length: 13 }, (_, k) => {
      const u = (k / 12) * 0.82 * Math.PI;
      return add(eggAt, onHead(-0.1 - 0.62 * Math.cos(u), s * 0.98 * Math.sin(u), 0.0012));
    });
  mk.add({
    name: "head",
    parent: neckPitch,
    at: [0.012, 0.012, 0],
    joint: "fixed",
    parts: [
      { s: "egg", d: HEAD, p: eggAt, m: "gloss" },
      // Two cameras behind the visor, set just inside the glass.
      ...[-1, 1].map((s): Part => ({ s: "ball", d: [0.008, 0.008, 0.008], p: add(eggAt, [0.078, 0.005, s * 0.03]), m: "lens" })),
      ...cable(led(-1), 0.0024, "glow"),
      ...cable(led(1), 0.0024, "glow"),
    ],
  });

  for (const side of [-1, 1] as const) {
    const n = side < 0 ? "left" : "right";
    const s = side;
    const shellOffset: V3 = [0, 0, s * 0.003];
    const shellTop = add(ARM_TOP, shellOffset), shellEnd = add(ARM_END, shellOffset);
    // Arms swing against the legs, the elbow and the hand following a little behind the shoulder.
    const swing = (t: number) => -(idle ? 0.05 : 0.24) * Math.cos(TAU * (phase(t, side) - 0.04));
    const lag = (t: number) => -(idle ? 0.05 : 0.24) * Math.cos(TAU * (phase(t, side) - 0.12));
    const elbow = (t: number) => 0.38 + 0.18 * (1 + lag(t) / 0.24) * (idle ? 0.25 : 1);
    const wristPitch = (t: number) => 0.06 - 0.25 * lag(t);
    const wristYaw = s * 0.05;

    let p = mk.add({
      name: `${n}.shoulder.pitch`,
      parent: chest,
      at: [0, shoulderDrive.y, s * shoulderDrive.pivotZ],
      joint: "z",
      turn: swing,
      parts: [cyl(shoulderDrive.radius, shoulderDrive.length, [0, 0, -s * shoulderDrive.offset], "satin", "z"), { ...cyl(0.034, 0.006, [0, 0, s * 0.023], "steel", "z"), fine: true }],
    });
    p = mk.add({
      name: `${n}.shoulder.roll`,
      parent: p,
      at: [0, 0, s * SHOULDER_OUT],
      joint: "x",
      turn: () => -s * 0.09,
      // The upper arm's shell is one moulding from the round of the shoulder to above the elbow. It is round about
      // the arm's own axis, so it can ride here: the yaw below turns inside it without showing, except at the groove
      // where the two halves of the shell meet.
      parts: [
        { ...pod(shellTop, shellEnd, ARM_CAP_RADIUS, 0.043, "pearl"), bearingMates: [`${n}.shoulder.pitch`, `${n}.elbow`] },
        cyl(0.04, 0.03, [0, 0, -s * 0.034], "satin", "z"),
        { s: "ring", d: [armRadius(-0.07) - 0.0004, 0.0011, armRadius(-0.07) - 0.0004], p: [0, -0.07, shellOffset[2]], m: "satin", fine: true },
      ],
    });
    p = mk.add({
      name: `${n}.shoulder.yaw`,
      parent: p,
      at: [0, -0.07, 0],
      joint: "y",
      turn: () => s * 0.04,
      parts: podSeam(add(shellTop, [0, 0.07, 0]), add(shellEnd, [0, 0.07, 0]), ARM_CAP_RADIUS, 0.043, [1, 0, 0], 0.4, 0.8),
    });
    p = mk.add({
      name: `${n}.elbow`,
      parent: p,
      at: [0, -(UPPER_ARM - 0.07), 0],
      joint: "z",
      turn: elbow,
      parts: [
        // The black elbow: the joint, and the lever the ram in the upper arm pushes on.
        ovoid([0.046, 0.05, 0.044], [-0.004, -0.004, 0], "gloss"),
        cyl(0.026, 0.094, [0, 0, 0], "satin", "z"),
        pod([0, -0.02, 0], [0.002, -0.07, 0], 0.042, 0.04, "gloss"),
      ],
    });
    p = mk.add({
      name: `${n}.forearm.roll`,
      parent: p,
      at: [0, -0.05, 0],
      joint: "y",
      turn: () => 0,
      parts: [
        pod([0.004, 0.0, 0], [0.002, -0.15, 0], 0.041, 0.031, "pearl"),
        cyl(0.029, 0.03, [0, -0.168, 0], "gloss"),
        ...podSeam([0.004, 0.0, 0], [0.002, -0.15, 0], 0.041, 0.031, [0, 0, s], 0.25, 0.75),
        // The two wrist rams, their screws inside the forearm and their rods out to the back of the hand: pushed
        // together they bend the wrist, against each other they turn it aside.
        ...[-1, 1].flatMap((e) =>
          actuator(
            [e * 0.013, -0.06, -s * 0.004],
            (t, motors) => {
              const pitch = motors?.[n + ".wrist.pitch"] ?? wristPitch(t);
              const yaw = motors?.[n + ".wrist.yaw"] ?? wristYaw;
              return add([0, -(FOREARM - 0.05), 0], rot([0, 0, pitch], rot([yaw, 0, 0], [e * 0.016, -0.012, -s * 0.004])));
            },
            0.0055,
            g.period * 2,
          ),
        ),
      ],
    });
    p = mk.add({
      name: `${n}.wrist.pitch`,
      parent: p,
      at: [0, -(FOREARM - 0.05), 0],
      joint: "z",
      turn: wristPitch,
      parts: [cyl(0.018, 0.04, [0, 0, 0], "satin", "z")],
    });
    // The hand at rest: palm to the body, fingers down and curled a little, the thumb along the front of the palm.
    const hand = mk.add({
      name: `${n}.wrist.yaw`,
      parent: p,
      at: [0, 0, 0],
      joint: "x",
      turn: () => wristYaw,
      parts: [
        panel([0.082, 0.1, 0.03], [0.002, -0.062, 0], "pearl"),
        pillow([0.074, 0.084, 0.008], [0.002, -0.066, -s * 0.0155], "knit"),
        pillow([0.05, 0.02, 0.026], [0, -0.012, 0], "satin"),
        ...fine([seam([0.03, -0.03, s * 0.0152], [0.03, -0.1, s * 0.0152]), seam([-0.03, -0.03, s * 0.0152], [-0.03, -0.1, s * 0.0152])]),
      ],
    });
    const curl = (t: number) => (idle ? 0.22 : 0.26) + 0.04 * Math.sin(TAU * (phase(t, side) - 0.2));
    for (const [finger, x, l1, l2] of FINGERS) {
      const flex = (t: number) => s * curl(t) * (finger === "index" ? 0.8 : 1);
      const knuckle = mk.add({
        name: `${n}.hand.${finger}.mcp`,
        parent: hand,
        at: [x, -0.113, 0],
        joint: "x",
        turn: flex,
        parts: [
          cyl(0.0085, 0.017, [0, 0, 0], "satin", "x"),
          // The closest knuckles are 17 mm apart. Leave running clearance at the
          // widest part of the domed shell while the neighbouring finger flexes.
          pod([0, -0.006, 0], [0, -l1 + 0.006, 0], 0.008, 0.0073, "pearl"),
        ],
      });
      mk.add({
        name: `${n}.hand.${finger}.pip`,
        parent: knuckle,
        at: [0, -l1, 0],
        joint: "x",
        passive: true,
        turn: (t) => 1.15 * flex(t),
        parts: [
          cyl(0.0078, 0.0155, [0, 0, 0], "satin", "x"),
          pod([0, -0.005, 0], [0, -l2 + 0.008, 0], 0.0078, 0.0068, "pearl"),
          // The fingertip's tactile pad, on the palm side.
          ovoid([0.0062, 0.011, 0.0042], [0, -l2 + 0.011, -s * 0.0042], "knit"),
          ...fine([{ s: "box", d: [0.012, 0.0016, 0.013], p: [0, -l2 * 0.48, 0], m: "satin" }]),
        ],
      });
    }
    // The thumb's frame leans forward 30° from straight down, so that each of its joints is a plain turn.
    const cmc = mk.add({
      name: `${n}.hand.thumb.cmc`,
      parent: hand,
      at: [0.036, -0.032, -s * 0.009],
      set: [0, 0, 0.52],
      joint: "y",
      turn: (t) => s * (0.42 + 0.06 * Math.sin(TAU * (phase(t, side) - 0.2))),
      parts: [ovoid([0.014, 0.022, 0.012], [0, -0.012, 0], "satin"), pod([0, -0.008, 0], [0, -0.042, 0], 0.0105, 0.0095, "pearl")],
    });
    const thumb = mk.add({
      name: `${n}.hand.thumb.mcp`,
      parent: cmc,
      at: [0, -0.046, 0],
      joint: "x",
      turn: (t) => s * (0.2 + 0.5 * (curl(t) - 0.22)),
      parts: [cyl(0.009, 0.018, [0, 0, 0], "satin", "x"), pod([0, -0.006, 0], [0, -0.034, 0], 0.0092, 0.0085, "pearl")],
    });
    mk.add({
      name: `${n}.hand.thumb.ip`,
      parent: thumb,
      at: [0, -0.038, 0],
      joint: "x",
      passive: true,
      turn: (t) => s * 1.2 * (0.2 + 0.5 * (curl(t) - 0.22)),
      parts: [cyl(0.0085, 0.017, [0, 0, 0], "satin", "x"), pod([0, -0.005, 0], [0, -0.026, 0], 0.0085, 0.0074, "pearl"), ovoid([0.0068, 0.011, 0.0045], [0, -0.02, -s * 0.0046], "knit")],
    });

    /*
     * The leg: hip yaw, roll and pitch about one centre, then the knee, then the ankle's pitch and roll about another,
     * and a toe. The ankle goes where the foot belongs under a pelvis that bobs and shifts over the planted foot.
     * Seen from the front the leg is a plane rolled about the hip; within it, the hip and knee bend as two links reach
     * the ankle, the ankle pitches back what they turned so the sole stays level, and rolls back what the hip rolled.
     * In the air the foot leaves toe down and lands heel first, tipped by no more than keeps its toe and heel off the
     * floor; on the floor it lies flat, and the floor holds it still.
     */
    let memo = NaN;
    let angles = [0, 0, 0, 0, 0, 0];
    const solve = (t: number) => {
      if (t !== memo) {
        memo = t;
        const ph = phase(t, side);
        const [X, up] = foot(ph, g, 0.012);
        const Y = -(hip - ANKLE + bob(t)) + up;
        const Z = -sway(t);
        const roll = Math.atan2(-Z, -Y);
        const [pitch, knee] = reach(THIGH, SHIN, X, -Math.hypot(Y, Z), -1);
        const u = ph - Math.floor(ph);
        const air = u < g.duty ? 0 : (u - g.duty) / (1 - g.duty);
        const tip = -((0.8 * up) / 0.19) * Math.cos(Math.PI * air);
        angles = [roll, pitch, knee, -(pitch + knee) + tip, -roll, Math.max(0, -tip) * 0.8];
      }
      return angles;
    };
    let q = mk.add({
      name: `${n}.hip.yaw`,
      parent: 0,
      at: [0, -(PELVIS - 0.045), s * HIP_Z],
      joint: "y",
      turn: () => 0,
      parts: [cyl(0.05, 0.04, [0, 0.0, 0], "satin")],
    });
    q = mk.add({
      name: `${n}.hip.roll`,
      parent: q,
      at: [0, -0.045, 0],
      joint: "x",
      turn: (t) => solve(t)[0]!,
      // The roll drive, its round cover on the outside of the hip.
      parts: [cyl(0.044, 0.12, [-0.008, 0, 0], "satin", "x"), cyl(0.05, 0.026, [-0.004, 0.0, s * 0.072], "gloss", "z")],
    });
    q = mk.add({
      name: `${n}.hip.pitch`,
      parent: q,
      at: [0, 0, 0],
      joint: "z",
      turn: (t) => solve(t)[1]!,
      parts: [
        // The hip's black housing over the top of the thigh, then the thigh: a white shell, broad at the hip and
        // narrowing to the knee, over the knee's ram.
        pod([0, 0.05, s * 0.004], [0.004, -0.11, s * 0.004], 0.076, 0.068, "gloss"),
        pod([0.006, -0.085, 0], [0.01, -0.355, 0], 0.066, 0.05, "pearl"),
        // The thigh fork carries the transverse knee bearing between its two cheeks.
        ...[-1, 1].map((side) => pod([-0.004, -0.31, side * 0.021], [0, -THIGH, side * 0.027], 0.021, 0.015, "satin")),
        ...fine([
          ...podSeam([0.006, -0.085, 0], [0.01, -0.355, 0], 0.066, 0.05, [0, 0, 1], 0.22, 0.85),
          ...podSeam([0.006, -0.085, 0], [0.01, -0.355, 0], 0.066, 0.05, [0, 0, -1], 0.22, 0.85),
          // The knee's ram, its rod out of the bottom of the shell to the lever behind the knee.
          ...actuator(
            [-0.03, -0.14, 0],
            (t, motors) => add([0, -THIGH, 0], rot([0, 0, motors?.[n + ".knee"] ?? solve(t)[2]!], [-0.036, 0.034, 0])),
            0.012,
            g.period * 2,
          ),
        ]),
      ],
    });
    q = mk.add({
      name: `${n}.knee`,
      parent: q,
      at: [0, -THIGH, 0],
      joint: "z",
      turn: (t) => solve(t)[2]!,
      parts: [
        cyl(0.04, 0.094, [0, 0, 0], "satin", "z"),
        // Seat the anterior cover ahead of the thigh cheeks when the knee straightens.
        ovoid([0.022, 0.034, 0.032], [0.033, 0.006, 0], "gloss"),
        // The hinge turns with the shin. Its central web runs inside the calf fairing.
        pod([0, 0.008, 0], [0.008, -0.12, 0], 0.033, 0.027, "satin"),
        // The shin: a white shell down to just above the ankle.
        pod([0.012, -0.05, 0], [0.016, -0.3, 0], 0.048, 0.035, "pearl"),
        // The ankle's two rams sit behind the calf, black, their rods on the heel either side of the joint: pushed
        // together they pitch the foot, pushed against each other they roll it.
        { ...pillow([0.034, 0.25, 0.056], [-0.052, -0.245, 0], "satin"), coarse: true },
        ...[-1, 1].flatMap((e) =>
          actuator(
            [-0.05, -0.135, e * 0.021],
            (t, motors) => {
              const pitch = motors?.[n + ".ankle.pitch"] ?? solve(t)[3]!;
              const roll = motors?.[n + ".ankle.roll"] ?? solve(t)[4]!;
              return add([0, -SHIN, 0], rot([0, 0, pitch], rot([roll, 0, 0], [-0.052, 0.012, e * 0.021])));
            },
            0.0105,
            g.period * 2,
          ),
        ),
        ...podSeam([0.012, -0.05, 0], [0.016, -0.3, 0], 0.048, 0.035, [0, 0, s], 0.2, 0.82),
      ],
    });
    q = mk.add({ name: `${n}.ankle.pitch`, parent: q, at: [0, -SHIN, 0], joint: "z", turn: (t) => solve(t)[3]!, parts: [cyl(0.026, 0.07, [0, 0, 0], "satin", "z")] });
    const sole = mk.add({
      name: `${n}.ankle.roll`,
      parent: q,
      at: [0, 0, 0],
      joint: "x",
      turn: (t) => solve(t)[4]!,
      parts: [
        // The heel cup rises around the ankle, then falls continuously towards the toe hinge.
        { s: "optimus-shoe", d: [0.19, 0.105, 0.094], p: [0.03, -ANKLE + 0.105 / 2, 0], m: "rubber" },
        cyl(0.034, 0.03, [0, -0.012, 0], "gloss"),
        ...fine([...[-1, 1].map((e): Part => ({ s: "box", d: [0.016, 0.016, 0.012], p: [-0.052, 0.012, e * 0.021], m: "steel" }))]),
      ],
    });
    mk.add({
      name: `${n}.toe`,
      parent: sole,
      at: [0.125, -ANKLE + 0.022, 0],
      joint: "z",
      passive: true,
      turn: (t) => solve(t)[5]!,
      parts: [{ s: "optimus-toe", d: [0.071, 0.052, 0.09], p: [0.026, 0.004, 0], m: "rubber" }],
    });
  }

  const speed = idle ? 0 : g.stride / (g.duty * g.period);
  return {
    links: mk.links,
    height: hip + PELVIS,
    speed,
    base: (t) => ({ y: bob(t), z: sway(t) }),
    travel: idle ? undefined : (t) => ({ x: speed * t, z: 0, yaw: 0 }),
    cycle: g.period,
    size: 1.3,
  };
}

/* ---------- The physics card ---------- */

/** One of Tesla's actuator classes from AI Day 2022: what it gives, and what it weighs. */
export interface ActuatorClass {
  kind: "rotary" | "linear";
  /** N·m for a rotary actuator, N for a linear one. */
  rated: number;
  massKg: number;
}
export interface Segment {
  name: string;
  massKg: number;
  /** Centre in the standing pose, from the floor point under the pelvis: forward, up, right. */
  at: V3;
  /** Radius of gyration about its own vertical axis. */
  gyration: number;
}
export interface OptimusCard {
  id: "optimus";
  badge: string;
  /** Model scale, in metres, chosen from the 2021 concept height. */
  heightM: number;
  /**
   * Tesla has published no mass for Gen 2 beyond its being 10 kg lighter than the robot it replaced; 63 kg is the
   * mass this simulation assumes.
   */
  massKg: number;
  segments: Segment[];
  /** Yaw inertia about the vertical through the centre of mass, standing, from the segments. */
  inertiaYaw: number;
  centreOfMassM: V3;
  /** The fastest gait Tesla showed (February 2024), and the cap the simulation sets. */
  nominalSpeed: number;
  maxSpeed: number;
  actuators: Record<string, ActuatorClass>;
  /** Which class drives each actuated joint; the names are the body's links, `*` either side. */
  joints: Record<string, string>;
  hand: { joints: number; motors: number; tactile: string[] };
  /** Capacity and nominal voltage of the pack Tesla showed at AI Day 2022. */
  battery: { kWh: number; volts: number };
  telemetry: string[];
}

const SEGMENTS: Segment[] = [
  { name: "head", massKg: 3.2, at: [0.012, 1.615, 0], gyration: 0.07 },
  { name: "neck", massKg: 0.8, at: [0.004, 1.48, 0], gyration: 0.035 },
  { name: "torso", massKg: 22.5, at: [-0.008, 1.27, 0], gyration: 0.12 },
  { name: "pelvis", massKg: 8.1, at: [-0.004, 0.95, 0], gyration: 0.1 },
  ...[-1, 1].flatMap((s) => [
    { name: `${s < 0 ? "left" : "right"}.upper_arm`, massKg: 2.4, at: [0, 1.26, s * 0.225] as V3, gyration: 0.03 },
    { name: `${s < 0 ? "left" : "right"}.forearm`, massKg: 1.6, at: [0.03, 1.0, s * 0.235] as V3, gyration: 0.026 },
    { name: `${s < 0 ? "left" : "right"}.hand`, massKg: 0.9, at: [0.06, 0.8, s * 0.24] as V3, gyration: 0.03 },
    { name: `${s < 0 ? "left" : "right"}.thigh`, massKg: 5.2, at: [0.006, 0.7, s * 0.095] as V3, gyration: 0.045 },
    { name: `${s < 0 ? "left" : "right"}.shin`, massKg: 3.1, at: [0.0, 0.3, s * 0.095] as V3, gyration: 0.035 },
    { name: `${s < 0 ? "left" : "right"}.foot`, massKg: 1.0, at: [0.035, 0.05, s * 0.095] as V3, gyration: 0.075 },
  ]),
];
const MASS = SEGMENTS.reduce((m, s) => m + s.massKg, 0);
const COM = SEGMENTS.reduce<V3>((c, s) => [c[0] + (s.massKg * s.at[0]) / MASS, c[1] + (s.massKg * s.at[1]) / MASS, c[2] + (s.massKg * s.at[2]) / MASS], [0, 0, 0]);

export const optimusCard: OptimusCard = {
  id: "optimus",
  badge: "OPT",
  heightM: 1.73,
  massKg: MASS,
  segments: SEGMENTS,
  inertiaYaw: SEGMENTS.reduce((i, s) => i + s.massKg * (s.gyration ** 2 + (s.at[0] - COM[0]) ** 2 + (s.at[2] - COM[2]) ** 2), 0),
  centreOfMassM: COM,
  nominalSpeed: 0.6,
  maxSpeed: 0.9,
  actuators: {
    "rotary-20": { kind: "rotary", rated: 20, massKg: 0.55 },
    "rotary-110": { kind: "rotary", rated: 110, massKg: 1.62 },
    "rotary-180": { kind: "rotary", rated: 180, massKg: 2.26 },
    "linear-500": { kind: "linear", rated: 500, massKg: 0.36 },
    "linear-3900": { kind: "linear", rated: 3900, massKg: 0.93 },
    "linear-8000": { kind: "linear", rated: 8000, massKg: 2.2 },
  },
  joints: {
    "waist.yaw": "rotary-180",
    "waist.pitch": "rotary-180",
    "neck.yaw": "rotary-20",
    "neck.pitch": "rotary-20",
    "*.shoulder.pitch": "rotary-180",
    "*.shoulder.roll": "rotary-180",
    "*.shoulder.yaw": "rotary-110",
    "*.elbow": "linear-3900",
    "*.forearm.roll": "rotary-20",
    "*.wrist.pitch": "linear-500",
    "*.wrist.yaw": "linear-500",
    "*.hip.yaw": "rotary-110",
    "*.hip.roll": "rotary-180",
    "*.hip.pitch": "linear-8000",
    "*.knee": "linear-8000",
    "*.ankle.pitch": "linear-3900",
    "*.ankle.roll": "linear-3900",
  },
  hand: { joints: 11, motors: 6, tactile: ["thumb", "index", "middle", "ring", "little"] },
  battery: { kWh: 2.3, volts: 52 },
  telemetry: ["joint.angle", "joint.velocity", "actuator.current", "actuator.temperature", "foot.force", "foot.torque", "fingertip.pressure", "imu.orientation", "imu.rate", "battery.soc"],
};
