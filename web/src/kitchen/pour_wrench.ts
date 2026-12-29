import { Quaternion, Vector3 } from "three";
import type { RigidPose, Vec3 } from "./spatial_contacts";

export const POUR_GRAVITY_MPS2 = 9.80665;

/**
 * Explicit contact-capacity parameters for the vegetable carrier wrench check.
 *
 * `calibration: "modeled"` flags that pinch force, glove-on-stainless friction,
 * wrist torque, and soft-contact patch radius are explicit modeling assumptions
 * rather than values empirically measured by this simulation.
 */
export interface GraspCapacityLimits {
  /** Glove-pad-on-steel Coulomb friction coefficient (modeled sensitivity parameter). */
  padMu: number;
  /** Transverse tipping roller Coulomb friction coefficient (0 = frictionless free roller). */
  rollerMu: number;
  /** Maximum summed normal squeeze across one hand's active contact pads [N]. */
  maxPinchN: number;
  /** Maximum Euclidean resultant force per hand [N]. */
  maxHandForceN: number;
  /** Maximum Euclidean wrist torque magnitude about the hand's wrist joint [N·m]. */
  maxWristTorqueNm: number;
  /** Soft-contact torsional moment factor c_t in |tau_n| <= c_t * padMu * patchRadiusM * f_n (0 = pure point contact). */
  torsionalCoeff: number;
  /** Soft-contact pad patch radius [m] used only when torsionalCoeff > 0. */
  patchRadiusM: number;
  /** Maximum signed surface gap for a pad contact to transmit load [m]. */
  maxPadGapM: number;
  /** Maximum signed surface gap for a rigid steel rack support (roller / rear pad) to carry load [m]. */
  maxRollerGapM: number;
  /** Maximum compliant pad indentation before flagging past-give penetration [m]. */
  maxPadPenetrationM: number;
  /** Number of rays discretizing each Coulomb friction cone (inner inscribed polyhedron). */
  coneRays: number;
  /** Optional outer-cone scaling (1 / cos(pi / coneRays)) for upper/lower sensitivity bracketing. */
  outerCone?: boolean;
  /** Explicit provenance: modeled literature assumptions vs empirically calibrated measurements. */
  calibration: "modeled" | "calibrated";
  /** Human-readable provenance note for audit receipts. */
  note?: string;
}

/**
 * Modeled P50 human hand capacities for nitrile/knit glove on 304 stainless steel.
 * None of these capacities are measured by this simulation; callers and tests can
 * override any parameter to run sensitivity sweeps and negative controls.
 */
export const DEFAULT_P50_GRASP_CAPACITY: Readonly<GraspCapacityLimits> = Object.freeze({
  padMu: 0.60,
  rollerMu: 0.0,
  maxPinchN: 90,
  maxHandForceN: 85,
  maxWristTorqueNm: 6.0,
  torsionalCoeff: 0.0,
  patchRadiusM: 0.005,
  maxPadGapM: 0.0015,
  maxRollerGapM: 0.0020,
  maxPadPenetrationM: 0.00205,
  coneRays: 16,
  calibration: "modeled",
  note: "Modeled P50 pinch/wrist/friction assumptions (not empirically calibrated by simulation).",
});

export interface WrenchPadContact {
  hand: "R" | "L";
  link: string;
  /** Contact point in world kitchen axes [m] (z up). */
  point: Vec3;
  /** Unit normal pointing INTO the tray steel in kitchen axes. */
  normalIntoTray: Vec3;
  /** Signed surface gap [m]; negative is compliant compression, positive > maxPadGapM is separated. */
  gapM: number;
}

export interface WrenchSupportContact {
  /** Support point in world kitchen axes [m] (z up). */
  point: Vec3;
  /** Unit normal pointing INTO the tray steel in kitchen axes. */
  normalIntoTray: Vec3;
  /** Signed surface gap [m]. */
  gapM: number;
  /** Optional support friction coefficient override (defaults to capacity.rollerMu). */
  mu?: number;
}

export interface DynamicWrenchInput {
  massKg: number;
  comKitchen: Vec3;
  /** Symmetric 3x3 world-frame inertia tensor about comKitchen [kg·m^2]: [ixx, iyy, izz, ixy, ixz, iyz]. */
  inertiaWorld?: readonly [number, number, number, number, number, number];
  linearAccelKitchen?: Vec3;
  angularVelKitchen?: Vec3;
  angularAccelKitchen?: Vec3;
  gravityMps2?: number;
}

export interface GraspWrenchProblem {
  dynamics: DynamicWrenchInput;
  /** Active unilateral roller endpoint supports (empty when roller is absent or separated). */
  rollerSupports: readonly WrenchSupportContact[];
  /** Optional unilateral rear rack pad supports when seated on the rack. */
  rearPadSupports?: readonly WrenchSupportContact[];
  /** Measured pad contacts on right and/or left hand. */
  padContacts: readonly WrenchPadContact[];
  /** Actual wrist joint centres in world kitchen axes [m] for wrist-torque computation. */
  wrists: { R?: Vec3; L?: Vec3 };
  /** True during unconstrained free carry (no rack/roller expected); diagnoses true hand/friction cause instead of no-roller. */
  freeCarry?: boolean;
  capacity?: Partial<GraspCapacityLimits>;
}

export interface HandWrenchLoad {
  activeContacts: number;
  separatedContacts: number;
  pastGiveContacts: number;
  resultantForceN: Vec3;
  resultantForceMagN: number;
  summedPinchN: number;
  wristTorqueNm: Vec3;
  wristTorqueMagNm: number;
  spinTorqueSumNm: number;
  minGapM: number | null;
  maxGapM: number | null;
}

export type WrenchFailureReason =
  | "ok"
  | "separated-pads"
  | "past-give"
  | "no-roller"
  | "missing-support"
  | "pinch-exceeded"
  | "wrist-torque-exceeded"
  | "hand-force-exceeded"
  | "friction-slip"
  | "unbalanced";

export interface FreeCoupleBenchmark {
  freeCoupleNm: number;
  freeCoupleVecNm: Vec3;
  rollerNormalN: [number, number];
  rollerTotalN: number;
  handForceN: Vec3;
}

export interface WrenchFeasibility {
  feasible: boolean;
  reason: WrenchFailureReason;
  mode: "two-hand" | "single-hand" | "rack-only" | "unsupported";
  /** Post-verified Euclidean force residual ||sum(F) - F_req|| [N]. */
  forceResidualN: number;
  /** Post-verified Euclidean moment residual about reference point ||sum(M) - M_req|| [N·m]. */
  momentResidualNm: number;
  rollerNormalN: number[];
  rollerTotalN: number;
  rearPadNormalN: number[];
  hands: { R: HandWrenchLoad; L: HandWrenchLoad };
  saturation: {
    pinchR: number;
    pinchL: number;
    wristR: number;
    wristL: number;
    handForceR: number;
    handForceL: number;
    maxRatio: number;
  };
  /** Exact frictionless-roller single-hand minimum free couple at the right hand midpoint [N·m]. */
  minimumFreeCoupleNm: number | null;
  requiredForceN: Vec3;
  requiredMomentAtComNm: Vec3;
  capacity: GraspCapacityLimits;
}

/* ---------- Vector & Inertia Helpers ---------- */

const sub3 = (a: Vec3, b: Vec3): Vec3 => [a[0] - b[0], a[1] - b[1], a[2] - b[2]];
const add3 = (a: Vec3, b: Vec3): Vec3 => [a[0] + b[0], a[1] + b[1], a[2] + b[2]];
const scale3 = (a: Vec3, s: number): Vec3 => [a[0] * s, a[1] * s, a[2] * s];
const dot3 = (a: Vec3, b: Vec3) => a[0] * b[0] + a[1] * b[1] + a[2] * b[2];
const norm3 = (a: Vec3) => Math.hypot(a[0], a[1], a[2]);
const cross3 = (a: Vec3, b: Vec3): Vec3 => [
  a[1] * b[2] - a[2] * b[1],
  a[2] * b[0] - a[0] * b[2],
  a[0] * b[1] - a[1] * b[0],
];

function unit3(a: Vec3): Vec3 {
  const n = norm3(a);
  return n > 1e-12 ? [a[0] / n, a[1] / n, a[2] / n] : [0, 0, 1];
}

const isFiniteVec3 = (a: Vec3): boolean =>
  Number.isFinite(a[0]) && Number.isFinite(a[1]) && Number.isFinite(a[2]);

const hasValidNormal = (a: Vec3): boolean =>
  isFiniteVec3(a) && norm3(a) > 1e-12;

function mulSym3(I: readonly [number, number, number, number, number, number], v: Vec3): Vec3 {
  const [ixx, iyy, izz, ixy, ixz, iyz] = I;
  return [
    ixx * v[0] + ixy * v[1] + ixz * v[2],
    ixy * v[0] + iyy * v[1] + iyz * v[2],
    ixz * v[0] + iyz * v[1] + izz * v[2],
  ];
}

/**
 * Rotate a symmetric 3x3 inertia tensor from tray local kitchen axes to world kitchen axes:
 * I_world = R * I_local * R^T.
 */
export function rotateInertiaWorld(
  inertiaLocal: readonly [number, number, number, number, number, number],
  quatKitchen: readonly [number, number, number, number],
): [number, number, number, number, number, number] {
  const n = Math.hypot(quatKitchen[0], quatKitchen[1], quatKitchen[2], quatKitchen[3]) || 1;
  const x = quatKitchen[0] / n, y = quatKitchen[1] / n, z = quatKitchen[2] / n, w = quatKitchen[3] / n;
  const x2 = x + x, y2 = y + y, z2 = z + z;
  const xx = x * x2, xy = x * y2, xz = x * z2;
  const yy = y * y2, yz = y * z2, zz = z * z2;
  const wx = w * x2, wy = w * y2, wz = w * z2;
  const R = [
    [1 - (yy + zz), xy - wz, xz + wy],
    [xy + wz, 1 - (xx + zz), yz - wx],
    [xz - wy, yz + wx, 1 - (xx + yy)],
  ];
  const [ixx, iyy, izz, ixy, ixz, iyz] = inertiaLocal;
  const I = [
    [ixx, ixy, ixz],
    [ixy, iyy, iyz],
    [ixz, iyz, izz],
  ];
  const RI = [
    [0, 0, 0],
    [0, 0, 0],
    [0, 0, 0],
  ];
  for (let i = 0; i < 3; i++) {
    for (let j = 0; j < 3; j++) {
      RI[i]![j] = R[i]![0]! * I[0]![j]! + R[i]![1]! * I[1]![j]! + R[i]![2]! * I[2]![j]!;
    }
  }
  const out = (i: number, j: number) =>
    RI[i]![0]! * R[j]![0]! + RI[i]![1]! * R[j]![1]! + RI[i]![2]! * R[j]![2]!;
  return [out(0, 0), out(1, 1), out(2, 2), out(0, 1), out(0, 2), out(1, 2)];
}

/**
 * Estimate world linear velocity, angular velocity, linear acceleration, and angular acceleration
 * of a rigid body across a single step [from -> to] of duration dt.
 */
export function rigidStepKinematics(
  from: RigidPose,
  to: RigidPose,
  comLocalKitchen: Vec3,
  dt: number,
  priorLinearVel?: Vec3,
  priorAngularVel?: Vec3,
  accelDt?: number,
): {
  comFrom: Vec3;
  comTo: Vec3;
  linearVel: Vec3;
  angularVel: Vec3;
  linearAccel: Vec3;
  angularAccel: Vec3;
} {
  const q0 = new Quaternion(...from.q);
  const q1 = new Quaternion(...to.q);
  if (q0.dot(q1) < 0) q1.set(-q1.x, -q1.y, -q1.z, -q1.w);
  const c0v = new Vector3(...comLocalKitchen).applyQuaternion(q0);
  const c1v = new Vector3(...comLocalKitchen).applyQuaternion(q1);
  const comFrom: Vec3 = [from.p[0] + c0v.x, from.p[1] + c0v.y, from.p[2] + c0v.z];
  const comTo: Vec3 = [to.p[0] + c1v.x, to.p[1] + c1v.y, to.p[2] + c1v.z];
  if (!(dt > 1e-9)) {
    return {
      comFrom, comTo,
      linearVel: [0, 0, 0], angularVel: [0, 0, 0],
      linearAccel: [0, 0, 0], angularAccel: [0, 0, 0],
    };
  }
  const linearVel = scale3(sub3(comTo, comFrom), 1 / dt);
  const dq = q1.clone().multiply(q0.clone().invert()).normalize();
  const sinHalf = Math.hypot(dq.x, dq.y, dq.z);
  const angle = 2 * Math.atan2(sinHalf, Math.max(-1, Math.min(1, dq.w)));
  const angularVel: Vec3 = sinHalf > 1e-12
    ? [dq.x / sinHalf * angle / dt, dq.y / sinHalf * angle / dt, dq.z / sinHalf * angle / dt]
    : [0, 0, 0];
  const dtA = Math.max(dt, accelDt ?? dt);
  const linearAccel = priorLinearVel ? scale3(sub3(linearVel, priorLinearVel), 1 / dtA) : [0, 0, 0] as Vec3;
  const angularAccel = priorAngularVel ? scale3(sub3(angularVel, priorAngularVel), 1 / dtA) : [0, 0, 0] as Vec3;
  return { comFrom, comTo, linearVel, angularVel, linearAccel, angularAccel };
}

/**
 * Compute required net contact force and net contact moment (about refPoint and about COM)
 * to balance gravity plus rigid-body linear & rotational inertia.
 */
export function computeDynamicWrench(
  dyn: DynamicWrenchInput,
  refPoint: Vec3,
): { requiredForceN: Vec3; requiredMomentAtRefNm: Vec3; requiredMomentAtComNm: Vec3 } {
  const g = dyn.gravityMps2 ?? POUR_GRAVITY_MPS2;
  const a = dyn.linearAccelKitchen ?? [0, 0, 0];
  const w = dyn.angularVelKitchen ?? [0, 0, 0];
  const alpha = dyn.angularAccelKitchen ?? [0, 0, 0];
  // sum(F_contacts) + m * [0, 0, -g] = m * a  =>  sum(F_contacts) = m * (a + [0, 0, g])
  const requiredForceN: Vec3 = [
    dyn.massKg * a[0],
    dyn.massKg * a[1],
    dyn.massKg * (a[2] + g),
  ];
  let requiredMomentAtComNm: Vec3 = [0, 0, 0];
  if (dyn.inertiaWorld) {
    const Ialpha = mulSym3(dyn.inertiaWorld, alpha);
    const Iw = mulSym3(dyn.inertiaWorld, w);
    requiredMomentAtComNm = add3(Ialpha, cross3(w, Iw));
  }
  const requiredMomentAtRefNm = add3(
    cross3(sub3(dyn.comKitchen, refPoint), requiredForceN),
    requiredMomentAtComNm,
  );
  return { requiredForceN, requiredMomentAtRefNm, requiredMomentAtComNm };
}

/**
 * Exact 2-variable non-negative least squares benchmark matching wrench-balance.py `lower_bound(0)`:
 * Given a single point hand at `handPoint` (arbitrary 3D force + free couple) and an ideal frictionless
 * unilateral roller spanning `[R1, R2]` with normal `n` into the tray, find N1 >= 0, N2 >= 0 minimizing
 * ||(C - H) x F_req + M_com - N1 * (R1 - H) x n - N2 * (R2 - H) x n||_2.
 */
export function solveMinimumFreeCouple(
  dyn: DynamicWrenchInput,
  handPoint: Vec3,
  rollerEnds: readonly [Vec3, Vec3],
  rollerNormalIntoTray: Vec3,
): FreeCoupleBenchmark {
  const n = unit3(rollerNormalIntoTray);
  const { requiredForceN, requiredMomentAtRefNm: b } = computeDynamicWrench(dyn, handPoint);
  const a1 = cross3(sub3(rollerEnds[0], handPoint), n);
  const a2 = cross3(sub3(rollerEnds[1], handPoint), n);
  const g11 = dot3(a1, a1), g12 = dot3(a1, a2), g22 = dot3(a2, a2);
  const r1 = dot3(a1, b), r2 = dot3(a2, b);

  const candidates: [number, number][] = [[0, 0]];
  if (g11 > 1e-18 && r1 > 0) candidates.push([r1 / g11, 0]);
  if (g22 > 1e-18 && r2 > 0) candidates.push([0, r2 / g22]);
  const det = g11 * g22 - g12 * g12;
  if (det > 1e-18) {
    const n1 = (g22 * r1 - g12 * r2) / det;
    const n2 = (g11 * r2 - g12 * r1) / det;
    if (n1 >= 0 && n2 >= 0) candidates.push([n1, n2]);
  }
  let bestPair: [number, number] = [0, 0];
  let bestResSq = Infinity;
  let bestResidual: Vec3 = b;
  for (const [n1, n2] of candidates) {
    const res: Vec3 = [
      b[0] - n1 * a1[0] - n2 * a2[0],
      b[1] - n1 * a1[1] - n2 * a2[1],
      b[2] - n1 * a1[2] - n2 * a2[2],
    ];
    const sq = dot3(res, res);
    if (sq < bestResSq) {
      bestResSq = sq;
      bestPair = [n1, n2];
      bestResidual = res;
    }
  }
  const rollerTotalN = bestPair[0] + bestPair[1];
  const handForceN = sub3(requiredForceN, scale3(n, rollerTotalN));
  return {
    freeCoupleNm: Math.sqrt(bestResSq),
    freeCoupleVecNm: bestResidual,
    rollerNormalN: bestPair,
    rollerTotalN,
    handForceN,
  };
}

/* ---------- Exact Two-Phase Simplex Linear Program Solver ---------- */

interface LinearProgramResult {
  x: Float64Array;
  objective: number;
}

/**
 * Solve: minimize c^T x
 * subject to A_eq x = b_eq, A_le x <= b_le, x >= 0.
 * Returns null if infeasible or unbounded.
 */
export function solveLinearProgram(
  c: readonly number[],
  aEq: readonly (readonly number[])[],
  bEq: readonly number[],
  aLe: readonly (readonly number[])[],
  bLe: readonly number[],
): LinearProgramResult | null {
  const n = c.length;
  const mEq = aEq.length;
  const mLe = aLe.length;
  if (bEq.length !== mEq || bLe.length !== mLe) return null;
  for (let j = 0; j < n; j++) if (!Number.isFinite(c[j])) return null;
  for (let i = 0; i < mEq; i++) {
    const row = aEq[i]!;
    if (row.length !== n || !Number.isFinite(bEq[i])) return null;
    for (let j = 0; j < n; j++) if (!Number.isFinite(row[j])) return null;
  }
  for (let i = 0; i < mLe; i++) {
    const row = aLe[i]!;
    if (row.length !== n || !Number.isFinite(bLe[i])) return null;
    for (let j = 0; j < n; j++) if (!Number.isFinite(row[j])) return null;
  }
  const m = mEq + mLe;
  if (m === 0) {
    for (let j = 0; j < n; j++) if (c[j]! < -1e-12) return null;
    return { x: new Float64Array(n), objective: 0 };
  }

  // Count slacks (1 per inequality) and artificials (1 per equality + 1 per negative-RHS inequality).
  let nArt = mEq;
  const leFlip: boolean[] = new Array(mLe);
  for (let i = 0; i < mLe; i++) {
    const flip = bLe[i]! < -1e-12;
    leFlip[i] = flip;
    if (flip) nArt++;
  }
  const nSlack = mLe;
  const totalCols = n + nSlack + nArt;
  const rhsCol = totalCols;
  const width = totalCols + 1;
  // Tableau has m constraint rows + 1 objective row (row m).
  const T = new Float64Array((m + 1) * width);
  const basis = new Int32Array(m);

  let artIdx = n + nSlack;
  // Populate equality rows
  for (let i = 0; i < mEq; i++) {
    const sign = bEq[i]! < 0 ? -1 : 1;
    const rowOff = i * width;
    const row = aEq[i]!;
    for (let j = 0; j < n; j++) T[rowOff + j] = sign * row[j]!;
    T[rowOff + artIdx] = 1;
    T[rowOff + rhsCol] = sign * bEq[i]!;
    basis[i] = artIdx;
    artIdx++;
  }
  // Populate inequality rows
  for (let i = 0; i < mLe; i++) {
    const r = mEq + i;
    const rowOff = r * width;
    const row = aLe[i]!;
    const slackCol = n + i;
    if (!leFlip[i]) {
      for (let j = 0; j < n; j++) T[rowOff + j] = row[j]!;
      T[rowOff + slackCol] = 1;
      T[rowOff + rhsCol] = Math.max(0, bLe[i]!);
      basis[r] = slackCol;
    } else {
      for (let j = 0; j < n; j++) T[rowOff + j] = -row[j]!;
      T[rowOff + slackCol] = -1;
      T[rowOff + artIdx] = 1;
      T[rowOff + rhsCol] = -bLe[i]!;
      basis[r] = artIdx;
      artIdx++;
    }
  }

  const artStart = n + nSlack;
  const pivot = (pr: number, pc: number, activeCols: number) => {
    const pOff = pr * width;
    const pVal = T[pOff + pc]!;
    const inv = 1 / pVal;
    for (let j = 0; j < activeCols; j++) T[pOff + j]! *= inv;
    T[pOff + rhsCol]! *= inv;
    T[pOff + pc] = 1;
    for (let i = 0; i <= m; i++) {
      if (i === pr) continue;
      const iOff = i * width;
      const factor = T[iOff + pc]!;
      if (Math.abs(factor) < 1e-16) continue;
      for (let j = 0; j < activeCols; j++) T[iOff + j]! -= factor * T[pOff + j]!;
      T[iOff + rhsCol]! -= factor * T[pOff + rhsCol]!;
      T[iOff + pc] = 0;
    }
    basis[pr] = pc;
  };

  const runSimplex = (activeCols: number, maxIter: number): boolean => {
    const objOff = m * width;
    for (let iter = 0; iter < maxIter; iter++) {
      // Bland's rule: first column with reduced cost < -eps
      let enter = -1;
      let mostNeg = -1e-10;
      // Use Dantzig pricing initially, fall back to Bland after 200 pivots to avoid cycling.
      if (iter < 200) {
        for (let j = 0; j < activeCols; j++) {
          const rc = T[objOff + j]!;
          if (rc < mostNeg) {
            mostNeg = rc;
            enter = j;
          }
        }
      } else {
        for (let j = 0; j < activeCols; j++) {
          if (T[objOff + j]! < -1e-10) {
            enter = j;
            break;
          }
        }
      }
      if (enter < 0) return true; // Optimal!

      let leave = -1;
      let minRatio = Infinity;
      for (let i = 0; i < m; i++) {
        const a = T[i * width + enter]!;
        if (a <= 1e-11) continue;
        const ratio = T[i * width + rhsCol]! / a;
        if (ratio < minRatio - 1e-12 || (Math.abs(ratio - minRatio) <= 1e-12 && leave >= 0 && basis[i]! < basis[leave]!)) {
          minRatio = ratio;
          leave = i;
        }
      }
      if (leave < 0) return false; // Unbounded
      pivot(leave, enter, activeCols);
    }
    return false;
  };

  // Phase I: minimize sum of artificial variables.
  if (nArt > 0) {
    const objOff = m * width;
    for (let j = artStart; j < totalCols; j++) T[objOff + j] = 1;
    // Eliminate basic artificials from Phase I objective row
    for (let i = 0; i < m; i++) {
      if (basis[i]! >= artStart) {
        const iOff = i * width;
        for (let j = 0; j < totalCols; j++) T[objOff + j]! -= T[iOff + j]!;
        T[objOff + rhsCol]! -= T[iOff + rhsCol]!;
      }
    }
    if (!runSimplex(totalCols, 4000)) return null;
    // In this convention, objOff + rhsCol stores -Z, so Z = -T[objOff + rhsCol].
    const phase1Val = -T[objOff + rhsCol]!;
    if (!Number.isFinite(phase1Val) || phase1Val > 1e-6) return null;

    // Drive any degenerate zero-valued artificial variables out of the basis.
    for (let i = 0; i < m; i++) {
      if (basis[i]! < artStart) continue;
      const iOff = i * width;
      let bestCol = -1, bestAbs = 1e-10;
      for (let j = 0; j < artStart; j++) {
        const v = Math.abs(T[iOff + j]!);
        if (v > bestAbs) { bestAbs = v; bestCol = j; }
      }
      if (bestCol >= 0) pivot(i, bestCol, artStart);
    }
  }

  // Phase II: install true objective c over columns [0..artStart).
  const objOff = m * width;
  for (let j = 0; j < width; j++) T[objOff + j] = 0;
  for (let j = 0; j < n; j++) T[objOff + j] = c[j]!;
  for (let i = 0; i < m; i++) {
    const bCol = basis[i]!;
    if (bCol >= artStart) continue;
    const cb = bCol < n ? c[bCol]! : 0;
    if (Math.abs(cb) < 1e-16) continue;
    const iOff = i * width;
    for (let j = 0; j < artStart; j++) T[objOff + j]! -= cb * T[iOff + j]!;
    T[objOff + rhsCol]! -= cb * T[iOff + rhsCol]!;
  }
  if (!runSimplex(artStart, 4000)) return null;

  const values = new Float64Array(m);
  for (let i = 0; i < m; i++) values[i] = T[i * width + rhsCol]!;
  // Every pivot adds its rounding to the tableau, and a long solve can miss the equilibrium by a nanonewton. Correct
  // such a basis once against the rows as they were given.
  const drift = aEq.reduce((worst, row, i) => Math.max(worst, Math.abs(bEq[i]! -
    basis.reduce((sum, col, k) => col < n ? sum + row[col]! * values[k]! : sum, 0))), 0);
  if (drift > REFINE_ABOVE && basis.every(col => col < artStart)) refineBasis(values, basis, n, aEq, bEq, aLe, bLe);

  const x = new Float64Array(n);
  for (let i = 0; i < m; i++) {
    const bCol = basis[i]!;
    if (bCol < n) {
      const val = values[i]!;
      if (!Number.isFinite(val)) return null;
      x[bCol] = Math.max(0, val);
    }
  }
  // Independent residual verification (fail-closed on NaN / Infinity)
  for (let i = 0; i < mEq; i++) {
    let s = 0;
    const row = aEq[i]!;
    for (let j = 0; j < n; j++) s += row[j]! * x[j]!;
    if (!Number.isFinite(s) || !(Math.abs(s - bEq[i]!) <= 1e-5 * Math.max(1, Math.abs(bEq[i]!)))) return null;
  }
  for (let i = 0; i < mLe; i++) {
    let s = 0;
    const row = aLe[i]!;
    for (let j = 0; j < n; j++) s += row[j]! * x[j]!;
    if (!Number.isFinite(s) || !(s <= bLe[i]! + 1e-5 * Math.max(1, Math.abs(bLe[i]!)))) return null;
  }
  let objective = 0;
  for (let j = 0; j < n; j++) objective += c[j]! * x[j]!;
  if (!Number.isFinite(objective)) return null;
  return { x, objective };
}

/** Largest miss in an equality row a linear program is returned with uncorrected [the row's unit]. */
const REFINE_ABOVE = 1e-11;

/** One Newton step on `B x = b` for the simplex's final basis, whose columns are the given ones and the inequalities'
 * slacks. A slack has one entry, in its own row, so only the rows without a basic slack are solved, for the given columns
 * of the basis; each basic slack then takes up what its row is short of. A basis too close to singular, or a step that
 * would leave the feasible set, changes nothing. */
function refineBasis(x: Float64Array, basis: Int32Array, n: number, aEq: readonly (readonly number[])[], bEq: readonly number[],
  aLe: readonly (readonly number[])[], bLe: readonly number[]) {
  const given: number[] = [], slackOf = new Map<number, number>();
  basis.forEach((col, k) => { if (col < n) given.push(k); else slackOf.set(col - n, k); });
  /** What inequality `le` (an equality below 0) is short of its right-hand side. */
  const short = (le: number) => {
    const row = le < 0 ? aEq[le + aEq.length]! : aLe[le]!, slack = slackOf.get(le);
    let left = le < 0 ? bEq[le + aEq.length]! : bLe[le]!;
    for (const k of given) left -= row[basis[k]!]! * x[k]!;
    return slack === undefined ? left : left - x[slack]!;
  };
  const tight: number[] = [];
  for (let le = -aEq.length; le < aLe.length; le++) if (!slackOf.has(le)) tight.push(le);
  const m = tight.length, w = m + 1, M = new Float64Array(m * w);
  if (m !== given.length) return;
  tight.forEach((le, r) => {
    const row = le < 0 ? aEq[le + aEq.length]! : aLe[le]!;
    given.forEach((k, c) => { M[r * w + c] = row[basis[k]!]!; });
    M[r * w + m] = short(le);
  });
  for (let k = 0; k < m; k++) {
    let pivot = k;
    for (let i = k + 1; i < m; i++) if (Math.abs(M[i * w + k]!) > Math.abs(M[pivot * w + k]!)) pivot = i;
    if (Math.abs(M[pivot * w + k]!) < 1e-9) return;
    if (pivot !== k) for (let j = k; j < w; j++) [M[k * w + j], M[pivot * w + j]] = [M[pivot * w + j]!, M[k * w + j]!];
    for (let i = k + 1; i < m; i++) {
      const f = M[i * w + k]! / M[k * w + k]!;
      if (f !== 0) for (let j = k; j < w; j++) M[i * w + j]! -= f * M[k * w + j]!;
    }
  }
  const step = new Float64Array(x.length);
  for (let r = m - 1; r >= 0; r--) {
    let v = M[r * w + m]!;
    for (let c = r + 1; c < m; c++) v -= M[r * w + c]! * step[given[c]!]!;
    step[given[r]!] = v / M[r * w + r]!;
  }
  for (const [le, slack] of slackOf) step[slack] = given.reduce((left, k) => left - aLe[le]![basis[k]!]! * step[k]!, short(le));
  if (step.some((v, k) => !(x[k]! + v >= -1e-12))) return;
  for (let k = 0; k < x.length; k++) x[k]! += step[k]!;
}

/* ---------- Polyhedral Cone & Grasp Wrench Solver ---------- */

const NORM_DIRECTIONS: readonly Vec3[] = (() => {
  const dirs: Vec3[] = [
    [1, 0, 0], [-1, 0, 0], [0, 1, 0], [0, -1, 0], [0, 0, 1], [0, 0, -1],
  ];
  const d = 1 / Math.sqrt(3);
  for (const sx of [-1, 1]) for (const sy of [-1, 1]) for (const sz of [-1, 1]) {
    dirs.push([sx * d, sy * d, sz * d]);
  }
  return dirs;
})();

function coneRaysForNormal(normalIntoTray: Vec3, mu: number, rays: number, outerCone = false): Vec3[] {
  const n = unit3(normalIntoTray);
  if (!(mu > 1e-12)) return [n];
  const k = Math.max(4, Math.round(rays));
  const ref: Vec3 = Math.abs(n[1]) < 0.9 ? [0, 1, 0] : [1, 0, 0];
  const t = unit3(cross3(n, ref));
  const u = unit3(cross3(n, t));
  const scale = outerCone ? mu / Math.cos(Math.PI / k) : mu;
  const out: Vec3[] = [];
  for (let i = 0; i < k; i++) {
    const angle = (2 * Math.PI * i) / k;
    const ca = Math.cos(angle) * scale, sa = Math.sin(angle) * scale;
    out.push([
      n[0] + ca * t[0] + sa * u[0],
      n[1] + ca * t[1] + sa * u[1],
      n[2] + ca * t[2] + sa * u[2],
    ]);
  }
  return out;
}

function emptyHandSummary(): HandWrenchLoad {
  return {
    activeContacts: 0,
    separatedContacts: 0,
    pastGiveContacts: 0,
    resultantForceN: [0, 0, 0],
    resultantForceMagN: 0,
    summedPinchN: 0,
    wristTorqueNm: [0, 0, 0],
    wristTorqueMagNm: 0,
    spinTorqueSumNm: 0,
    minGapM: null,
    maxGapM: null,
  };
}

interface InternalSolveResult {
  feasible: boolean;
  forceResidualN: number;
  momentResidualNm: number;
  rollerNormalN: number[];
  rearPadNormalN: number[];
  hands: { R: HandWrenchLoad; L: HandWrenchLoad };
}

function solveWrenchCore(
  problem: GraspWrenchProblem,
  cap: GraspCapacityLimits,
  activePads: readonly WrenchPadContact[],
  activeRollers: readonly WrenchSupportContact[],
  activeRearPads: readonly WrenchSupportContact[],
  refPoint: Vec3,
  requiredForceN: Vec3,
  requiredMomentAtRefNm: Vec3,
): InternalSolveResult | null {
  interface ForceCol {
    kind: "pad" | "roller" | "rear";
    index: number;
    hand?: "R" | "L";
    point: Vec3;
    force: Vec3;
    spinMoment?: Vec3;
    isNormalWeight: boolean;
    cost: number;
  }

  const cols: ForceCol[] = [];
  const padRayRange: Array<{ start: number; end: number; spinPos?: number; spinNeg?: number }> = [];
  const rollerRayRange: Array<{ start: number; end: number }> = [];
  const rearRayRange: Array<{ start: number; end: number }> = [];

  for (let i = 0; i < activePads.length; i++) {
    const p = activePads[i]!;
    const rays = coneRaysForNormal(p.normalIntoTray, cap.padMu, cap.coneRays, cap.outerCone);
    const start = cols.length;
    for (const r of rays) {
      cols.push({ kind: "pad", index: i, hand: p.hand, point: p.point, force: r, isNormalWeight: true, cost: 1 });
    }
    const end = cols.length;
    const rec: { start: number; end: number; spinPos?: number; spinNeg?: number } = { start, end };
    if (cap.torsionalCoeff > 0 && cap.patchRadiusM > 0 && cap.padMu > 0) {
      const n = unit3(p.normalIntoTray);
      rec.spinPos = cols.length;
      cols.push({ kind: "pad", index: i, hand: p.hand, point: p.point, force: [0, 0, 0], spinMoment: n, isNormalWeight: false, cost: 1e-3 });
      rec.spinNeg = cols.length;
      cols.push({ kind: "pad", index: i, hand: p.hand, point: p.point, force: [0, 0, 0], spinMoment: scale3(n, -1), isNormalWeight: false, cost: 1e-3 });
    }
    padRayRange.push(rec);
  }
  for (let i = 0; i < activeRollers.length; i++) {
    const s = activeRollers[i]!;
    const mu = s.mu ?? cap.rollerMu;
    const rays = coneRaysForNormal(s.normalIntoTray, mu, cap.coneRays, cap.outerCone);
    const start = cols.length;
    for (const r of rays) {
      cols.push({ kind: "roller", index: i, point: s.point, force: r, isNormalWeight: true, cost: 1e-5 });
    }
    rollerRayRange.push({ start, end: cols.length });
  }
  for (let i = 0; i < activeRearPads.length; i++) {
    const s = activeRearPads[i]!;
    const mu = s.mu ?? cap.rollerMu;
    const rays = coneRaysForNormal(s.normalIntoTray, mu, cap.coneRays, cap.outerCone);
    const start = cols.length;
    for (const r of rays) {
      cols.push({ kind: "rear", index: i, point: s.point, force: r, isNormalWeight: true, cost: 1e-5 });
    }
    rearRayRange.push({ start, end: cols.length });
  }

  const nVars = cols.length;
  if (nVars === 0) return null;

  // 6 equality rows: Fx, Fy, Fz, Mx, My, Mz about refPoint.
  const aEq: number[][] = Array.from({ length: 6 }, () => new Array(nVars).fill(0));
  const bEq: number[] = [
    requiredForceN[0], requiredForceN[1], requiredForceN[2],
    requiredMomentAtRefNm[0], requiredMomentAtRefNm[1], requiredMomentAtRefNm[2],
  ];
  for (let j = 0; j < nVars; j++) {
    const col = cols[j]!;
    aEq[0]![j] = col.force[0];
    aEq[1]![j] = col.force[1];
    aEq[2]![j] = col.force[2];
    const m = col.spinMoment ?? cross3(sub3(col.point, refPoint), col.force);
    aEq[3]![j] = m[0];
    aEq[4]![j] = m[1];
    aEq[5]![j] = m[2];
  }

  const aLe: number[][] = [];
  const bLe: number[] = [];

  // Optional soft-contact torsional capacity bounds per pad: tau+ + tau- - tauLimit * sum(alpha_k) <= 0
  if (cap.torsionalCoeff > 0 && cap.patchRadiusM > 0 && cap.padMu > 0) {
    const tauPerN = cap.torsionalCoeff * cap.padMu * cap.patchRadiusM;
    for (const rec of padRayRange) {
      if (rec.spinPos === undefined || rec.spinNeg === undefined) continue;
      const row = new Array(nVars).fill(0);
      for (let j = rec.start; j < rec.end; j++) row[j] = -tauPerN;
      row[rec.spinPos] = 1;
      row[rec.spinNeg] = 1;
      aLe.push(row);
      bLe.push(0);
    }
  }

  const hasHand = (side: "R" | "L") => activePads.some(p => p.hand === side);
  const addHandForceCut = (side: "R" | "L", dir: Vec3, limit: number) => {
    const row = new Array(nVars).fill(0);
    for (let j = 0; j < nVars; j++) {
      if (cols[j]!.hand === side) row[j] = dot3(dir, cols[j]!.force);
    }
    aLe.push(row);
    bLe.push(limit);
  };
  const addWristTorqueCut = (side: "R" | "L", wrist: Vec3, dir: Vec3, limit: number) => {
    const row = new Array(nVars).fill(0);
    for (let j = 0; j < nVars; j++) {
      const col = cols[j]!;
      if (col.hand !== side) continue;
      const m = col.spinMoment ?? cross3(sub3(col.point, wrist), col.force);
      row[j] = dot3(dir, m);
    }
    aLe.push(row);
    bLe.push(limit);
  };

  for (const side of ["R", "L"] as const) {
    if (!hasHand(side)) continue;
    if (Number.isFinite(cap.maxPinchN)) {
      const row = new Array(nVars).fill(0);
      for (let j = 0; j < nVars; j++) {
        if (cols[j]!.hand === side && cols[j]!.isNormalWeight) row[j] = 1;
      }
      aLe.push(row);
      bLe.push(cap.maxPinchN);
    }
    if (Number.isFinite(cap.maxHandForceN)) {
      for (const d of NORM_DIRECTIONS) addHandForceCut(side, d, cap.maxHandForceN);
    }
    const wrist = problem.wrists[side];
    if (wrist && Number.isFinite(cap.maxWristTorqueNm)) {
      for (const d of NORM_DIRECTIONS) addWristTorqueCut(side, wrist, d, cap.maxWristTorqueNm);
    }
  }

  const c = cols.map(col => col.cost);

  // Cutting-plane loop (max 4 passes) to enforce exact Euclidean norm bounds on wrist torque and hand force.
  let sol: LinearProgramResult | null = null;
  let hands = { R: emptyHandSummary(), L: emptyHandSummary() };
  for (let pass = 0; pass < 4; pass++) {
    sol = solveLinearProgram(c, aEq, bEq, aLe, bLe);
    if (!sol) return null;
    hands = { R: emptyHandSummary(), L: emptyHandSummary() };
    for (let i = 0; i < activePads.length; i++) {
      const p = activePads[i]!, h = hands[p.hand];
      h.activeContacts++;
      h.minGapM = h.minGapM === null ? p.gapM : Math.min(h.minGapM, p.gapM);
      h.maxGapM = h.maxGapM === null ? p.gapM : Math.max(h.maxGapM, p.gapM);
    }
    for (let j = 0; j < nVars; j++) {
      const col = cols[j]!, xj = sol.x[j]!;
      if (col.kind !== "pad" || !col.hand || xj === 0) continue;
      const h = hands[col.hand];
      if (col.isNormalWeight) h.summedPinchN += xj;
      h.resultantForceN = add3(h.resultantForceN, scale3(col.force, xj));
      const wrist = problem.wrists[col.hand];
      if (wrist) {
        const m = col.spinMoment ?? cross3(sub3(col.point, wrist), col.force);
        h.wristTorqueNm = add3(h.wristTorqueNm, scale3(m, xj));
      }
      if (col.spinMoment) h.spinTorqueSumNm += xj;
    }
    let addedCut = false;
    for (const side of ["R", "L"] as const) {
      const h = hands[side];
      h.resultantForceMagN = norm3(h.resultantForceN);
      h.wristTorqueMagNm = norm3(h.wristTorqueNm);
      if (Number.isFinite(cap.maxHandForceN) && h.resultantForceMagN > cap.maxHandForceN * (1 + 1e-4)) {
        addHandForceCut(side, unit3(h.resultantForceN), cap.maxHandForceN);
        addedCut = true;
      }
      const wrist = problem.wrists[side];
      if (wrist && Number.isFinite(cap.maxWristTorqueNm) && h.wristTorqueMagNm > cap.maxWristTorqueNm * (1 + 1e-4)) {
        addWristTorqueCut(side, wrist, unit3(h.wristTorqueNm), cap.maxWristTorqueNm);
        addedCut = true;
      }
    }
    if (!addedCut) break;
  }
  if (!sol) return null;

  // Verify final Euclidean bounds strictly (fail-closed on non-finite values)
  for (const side of ["R", "L"] as const) {
    const h = hands[side];
    if (!Number.isFinite(h.summedPinchN) || !Number.isFinite(h.resultantForceMagN) || !Number.isFinite(h.wristTorqueMagNm)) {
      return null;
    }
    if (Number.isFinite(cap.maxPinchN) && !(h.summedPinchN <= cap.maxPinchN * (1 + 1e-3))) return null;
    if (Number.isFinite(cap.maxHandForceN) && !(h.resultantForceMagN <= cap.maxHandForceN * (1 + 1e-3))) return null;
    if (problem.wrists[side] && Number.isFinite(cap.maxWristTorqueNm) && !(h.wristTorqueMagNm <= cap.maxWristTorqueNm * (1 + 1e-3))) return null;
  }

  // Independently compute exact force and moment residuals from the solution vectors.
  let sumF: Vec3 = [0, 0, 0];
  let sumM: Vec3 = [0, 0, 0];
  for (let j = 0; j < nVars; j++) {
    const col = cols[j]!, xj = sol.x[j]!;
    if (xj === 0) continue;
    sumF = add3(sumF, scale3(col.force, xj));
    const m = col.spinMoment ?? cross3(sub3(col.point, refPoint), col.force);
    sumM = add3(sumM, scale3(m, xj));
  }
  const forceResidualN = norm3(sub3(sumF, requiredForceN));
  const momentResidualNm = norm3(sub3(sumM, requiredMomentAtRefNm));
  if (!Number.isFinite(forceResidualN) || !Number.isFinite(momentResidualNm)) return null;
  const rollerNormalN = rollerRayRange.map(r => {
    let s = 0;
    for (let j = r.start; j < r.end; j++) s += sol!.x[j]!;
    return s;
  });
  const rearPadNormalN = rearRayRange.map(r => {
    let s = 0;
    for (let j = r.start; j < r.end; j++) s += sol!.x[j]!;
    return s;
  });
  return {
    feasible: true,
    forceResidualN,
    momentResidualNm,
    rollerNormalN,
    rearPadNormalN,
    hands,
  };
}

/**
 * Evaluate full 6-DOF force and moment equilibrium for the vegetable carrier under
 * explicit unilateral support, Coulomb friction cones, finite pinch/force/wrist limits,
 * gravity, and rigid-body tray + food inertia.
 */
export function solveGraspWrench(problem: GraspWrenchProblem): WrenchFeasibility {
  const cap: GraspCapacityLimits = { ...DEFAULT_P50_GRASP_CAPACITY, ...problem.capacity };
  const validCap =
    Number.isFinite(cap.padMu) && cap.padMu >= 0 &&
    Number.isFinite(cap.rollerMu) && cap.rollerMu >= 0 &&
    cap.maxPinchN >= 0 && cap.maxHandForceN >= 0 && cap.maxWristTorqueNm >= 0 &&
    Number.isFinite(cap.torsionalCoeff) && cap.torsionalCoeff >= 0 &&
    Number.isFinite(cap.patchRadiusM) && cap.patchRadiusM >= 0 &&
    Number.isFinite(cap.maxPadGapM) && cap.maxPadGapM >= 0 &&
    Number.isFinite(cap.maxRollerGapM) && cap.maxRollerGapM >= 0 &&
    Number.isFinite(cap.maxPadPenetrationM) && cap.maxPadPenetrationM >= 0 &&
    Number.isFinite(cap.coneRays) && cap.coneRays > 0;
  const dyn = problem.dynamics;
  const validDyn =
    Number.isFinite(dyn.massKg) && dyn.massKg >= 0 &&
    isFiniteVec3(dyn.comKitchen) &&
    (dyn.inertiaWorld === undefined || dyn.inertiaWorld.every(Number.isFinite)) &&
    (dyn.linearAccelKitchen === undefined || isFiniteVec3(dyn.linearAccelKitchen)) &&
    (dyn.angularVelKitchen === undefined || isFiniteVec3(dyn.angularVelKitchen)) &&
    (dyn.angularAccelKitchen === undefined || isFiniteVec3(dyn.angularAccelKitchen)) &&
    (dyn.gravityMps2 === undefined || Number.isFinite(dyn.gravityMps2));
  const validWrists =
    (problem.wrists.R === undefined || isFiniteVec3(problem.wrists.R)) &&
    (problem.wrists.L === undefined || isFiniteVec3(problem.wrists.L));
  const validSupport = (s: WrenchSupportContact) =>
    Number.isFinite(s.gapM) &&
    isFiniteVec3(s.point) &&
    hasValidNormal(s.normalIntoTray) &&
    (s.mu === undefined || (Number.isFinite(s.mu) && s.mu >= 0));
  const rearSupports = problem.rearPadSupports ?? [];
  let invalidInput = !validCap || !validDyn || !validWrists ||
    problem.rollerSupports.some(s => !validSupport(s)) ||
    rearSupports.some(s => !validSupport(s));
  const activeRollers = problem.rollerSupports.filter(
    s => validSupport(s) && s.gapM <= cap.maxRollerGapM && s.gapM >= -cap.maxPadPenetrationM,
  );
  const activeRearPads = rearSupports.filter(
    s => validSupport(s) && s.gapM <= cap.maxRollerGapM && s.gapM >= -cap.maxPadPenetrationM,
  );

  const handsBase = { R: emptyHandSummary(), L: emptyHandSummary() };
  const activePads: WrenchPadContact[] = [];
  for (const p of problem.padContacts) {
    if (!Number.isFinite(p.gapM) || !isFiniteVec3(p.point) || !hasValidNormal(p.normalIntoTray)) {
      invalidInput = true;
      continue;
    }
    const h = handsBase[p.hand];
    h.minGapM = h.minGapM === null ? p.gapM : Math.min(h.minGapM, p.gapM);
    h.maxGapM = h.maxGapM === null ? p.gapM : Math.max(h.maxGapM, p.gapM);
    if (p.gapM > cap.maxPadGapM) {
      h.separatedContacts++;
      continue;
    }
    if (p.gapM < -cap.maxPadPenetrationM) {
      h.pastGiveContacts++;
      continue;
    }
    activePads.push(p);
    h.activeContacts++;
  }

  const rightPads = activePads.filter(p => p.hand === "R");
  const leftPads = activePads.filter(p => p.hand === "L");
  const mode: WrenchFeasibility["mode"] =
    rightPads.length > 0 && leftPads.length > 0 ? "two-hand" :
    rightPads.length > 0 || leftPads.length > 0 ? "single-hand" :
    activeRollers.length > 0 && activeRearPads.length > 0 ? "rack-only" :
    "unsupported";

  const rightMid: Vec3 | null = rightPads.length
    ? scale3(rightPads.reduce<Vec3>((acc, p) => add3(acc, p.point), [0, 0, 0]), 1 / rightPads.length)
    : null;
  const refPoint: Vec3 = rightMid ?? problem.dynamics.comKitchen;
  const { requiredForceN, requiredMomentAtRefNm, requiredMomentAtComNm } = computeDynamicWrench(problem.dynamics, refPoint);

  const minimumFreeCoupleNm =
    !invalidInput && rightMid && activeRollers.length === 2
      ? solveMinimumFreeCouple(
          problem.dynamics,
          rightMid,
          [activeRollers[0]!.point, activeRollers[1]!.point],
          activeRollers[0]!.normalIntoTray,
        ).freeCoupleNm
      : null;

  const baseFailure = (reason: WrenchFailureReason): WrenchFeasibility => ({
    feasible: false,
    reason,
    mode,
    forceResidualN: norm3(requiredForceN),
    momentResidualNm: norm3(requiredMomentAtRefNm),
    rollerNormalN: activeRollers.map(() => 0),
    rollerTotalN: 0,
    rearPadNormalN: activeRearPads.map(() => 0),
    hands: handsBase,
    saturation: {
      pinchR: Infinity, pinchL: Infinity, wristR: Infinity, wristL: Infinity,
      handForceR: Infinity, handForceL: Infinity, maxRatio: Infinity,
    },
    minimumFreeCoupleNm,
    requiredForceN,
    requiredMomentAtComNm,
    capacity: cap,
  });

  if (invalidInput) {
    return baseFailure("unbalanced");
  }

  if (handsBase.R.pastGiveContacts > 0 || handsBase.L.pastGiveContacts > 0) {
    return baseFailure("past-give");
  }
  if (activePads.length === 0 && activeRearPads.length === 0) {
    return baseFailure(problem.padContacts.length > 0 ? "separated-pads" : "unbalanced");
  }

  const solved = solveWrenchCore(
    problem, cap, activePads, activeRollers, activeRearPads,
    refPoint, requiredForceN, requiredMomentAtRefNm,
  );
  if (solved) {
    // Carry over separated/past-give counts from initial scan
    for (const side of ["R", "L"] as const) {
      solved.hands[side].separatedContacts = handsBase[side].separatedContacts;
      solved.hands[side].pastGiveContacts = handsBase[side].pastGiveContacts;
    }
    const sat = {
      pinchR: cap.maxPinchN > 0 ? solved.hands.R.summedPinchN / cap.maxPinchN : 0,
      pinchL: cap.maxPinchN > 0 ? solved.hands.L.summedPinchN / cap.maxPinchN : 0,
      wristR: cap.maxWristTorqueNm > 0 ? solved.hands.R.wristTorqueMagNm / cap.maxWristTorqueNm : 0,
      wristL: cap.maxWristTorqueNm > 0 ? solved.hands.L.wristTorqueMagNm / cap.maxWristTorqueNm : 0,
      handForceR: cap.maxHandForceN > 0 ? solved.hands.R.resultantForceMagN / cap.maxHandForceN : 0,
      handForceL: cap.maxHandForceN > 0 ? solved.hands.L.resultantForceMagN / cap.maxHandForceN : 0,
      maxRatio: 0,
    };
    sat.maxRatio = Math.max(sat.pinchR, sat.pinchL, sat.wristR, sat.wristL, sat.handForceR, sat.handForceL);
    const rollerTotalN = solved.rollerNormalN.reduce((a, b) => a + b, 0);
    return {
      feasible: true,
      reason: "ok",
      mode,
      forceResidualN: solved.forceResidualN,
      momentResidualNm: solved.momentResidualNm,
      rollerNormalN: solved.rollerNormalN,
      rollerTotalN,
      rearPadNormalN: solved.rearPadNormalN,
      hands: solved.hands,
      saturation: sat,
      minimumFreeCoupleNm,
      requiredForceN,
      requiredMomentAtComNm,
      capacity: cap,
    };
  }

  // Diagnose the limiting physical cause when infeasible
  if (!problem.freeCarry && activeRollers.length === 0 && activeRearPads.length === 0) {
    return baseFailure("no-roller");
  }
  if (handsBase.R.separatedContacts > 0 || handsBase.L.separatedContacts > 0) {
    if (activePads.length < 2) return baseFailure("separated-pads");
  }
  const tryRelax = (patch: Partial<GraspCapacityLimits>) =>
    solveWrenchCore(problem, { ...cap, ...patch }, activePads, activeRollers, activeRearPads, refPoint, requiredForceN, requiredMomentAtRefNm) !== null;
  if (problem.freeCarry) {
    if (cap.padMu <= 1e-12) return baseFailure("friction-slip");
    if (mode === "single-hand") return baseFailure("missing-support");
  }
  if (tryRelax({ maxPinchN: Infinity })) return baseFailure("pinch-exceeded");
  if (tryRelax({ maxWristTorqueNm: Infinity })) return baseFailure("wrist-torque-exceeded");
  if (tryRelax({ maxHandForceN: Infinity })) return baseFailure("hand-force-exceeded");
  if (tryRelax({ padMu: Math.max(cap.padMu * 5, 4.0), maxPinchN: Infinity, maxWristTorqueNm: Infinity, maxHandForceN: Infinity })) {
    return baseFailure("friction-slip");
  }
  return baseFailure("unbalanced");
}
