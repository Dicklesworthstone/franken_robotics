import { Matrix4, Object3D, Quaternion, Vector3 } from "three";
import type { StaffFrame } from "./kitchen_staff";
import {
  DEFAULT_P50_GRASP_CAPACITY,
  rigidStepKinematics,
  rotateInertiaWorld,
  solveGraspWrench,
  type GraspCapacityLimits,
  type WrenchFailureReason,
  type WrenchFeasibility,
  type WrenchPadContact,
  type WrenchSupportContact,
} from "./pour_wrench";
import type { SymInertia3 } from "./produce_load";
import { kitchenLocalPoseFromThreeMatrix, type LinkMotion, type RigidPose, type Vec3 } from "./spatial_contacts";

const up = new Vector3(0, 1, 0), unit = new Vector3(1, 1, 1);
const gripToleranceM = 0.015;
type BilateralHands = Pick<StaffFrame["sockets"], "pinch_grip_R" | "pinch_grip_L">;
const worldPoint = (v: readonly [number, number, number]) => new Vector3(v[0], v[2], -v[1]);

export type ProduceCarryLeg = "loaded" | "empty" | "raw";

export interface FreeCarryDynamics {
  kg: number;
  comLocalKitchen: Vec3;
  inertiaLocal: SymInertia3;
}

export interface ProduceCarryLegAudit {
  evaluatedSteps: number;
  feasibleSteps: number;
  refusedSteps: number;
  twoHandSteps: number;
  opposedRightSteps: number;
  opposedLeftSteps: number;
  feasible: boolean;
  reason: WrenchFailureReason;
  peakPinchRN: number;
  peakPinchLN: number;
  peakWristRNm: number;
  peakWristLNm: number;
  peakHandForceRN: number;
  peakHandForceLN: number;
  peakLinearAccelMps2: number;
  peakAngularAccelRps2: number;
  peakForceResidualN: number;
  peakMomentResidualNm: number;
  maxSaturation: number;
  capacity: GraspCapacityLimits;
  lastStep: WrenchFeasibility | null;
}

export interface ProduceCarryWrenchAudit {
  loaded: ProduceCarryLegAudit;
  empty: ProduceCarryLegAudit;
  raw: ProduceCarryLegAudit;
}

export interface ProduceFreeCarryStepInput {
  leg: ProduceCarryLeg;
  dynamics: FreeCarryDynamics;
  padContacts: readonly WrenchPadContact[];
  wrists: { R?: Vec3; L?: Vec3 };
  opposedRight: boolean;
  opposedLeft: boolean;
  /** Optional real measured unilateral rack supports (non-empty only when the carrier physically touches the rack). */
  rackSupports?: { roller: readonly WrenchSupportContact[]; rear: readonly WrenchSupportContact[] };
  capacity?: Partial<GraspCapacityLimits>;
}

function emptyLegAudit(capacity?: Partial<GraspCapacityLimits>): ProduceCarryLegAudit {
  return {
    evaluatedSteps: 0,
    feasibleSteps: 0,
    refusedSteps: 0,
    twoHandSteps: 0,
    opposedRightSteps: 0,
    opposedLeftSteps: 0,
    feasible: true,
    reason: "ok",
    peakPinchRN: 0,
    peakPinchLN: 0,
    peakWristRNm: 0,
    peakWristLNm: 0,
    peakHandForceRN: 0,
    peakHandForceLN: 0,
    peakLinearAccelMps2: 0,
    peakAngularAccelRps2: 0,
    peakForceResidualN: 0,
    peakMomentResidualNm: 0,
    maxSaturation: 0,
    capacity: { ...DEFAULT_P50_GRASP_CAPACITY, ...capacity },
    lastStep: null,
  };
}

/**
 * Bilateral free-carry kinematics and finite-force wrench enforcement for the cook's
 * off-center produce GN carrier (`frob-3kmgq`).
 *
 * Keeps the carrier rigidly aligned to both `pinch_grip_R` (`meal_grip_cook`) and
 * `pinch_grip_L` (`meal_grip_cook_carry_left`) throughout unconstrained travel, and
 * audits/enforces 6-DOF equilibrium with zero rack/roller support separately from the
 * explicitly supported tipping-rest pour (`VegetablePour`).
 */
export class ProduceBilateralCarry {
  private readonly rightLocal: Vector3;
  private readonly leftLocal: Vector3;
  private readonly centreLocal: Vector3;
  private readonly nominalSpanM: number;
  private readonly basis: Quaternion;
  private lastKinematics?: { pose: RigidPose; linearVel: Vec3; angularVel: Vec3; dt: number };
  private readonly lastRefusalReason = new Map<ProduceCarryLeg, WrenchFailureReason>();
  private audit: ProduceCarryWrenchAudit = {
    loaded: emptyLegAudit(),
    empty: emptyLegAudit(),
    raw: emptyLegAudit(),
  };

  constructor(private readonly tray: Object3D) {
    const rightObj = tray.getObjectByName("meal_grip_cook");
    const leftObj = tray.getObjectByName("meal_grip_cook_carry_left");
    if (!rightObj || !leftObj) {
      throw new Error("Missing bilateral cook carry handles on produce carrier");
    }
    this.rightLocal = rightObj.position.clone();
    this.leftLocal = leftObj.position.clone();
    this.centreLocal = this.leftLocal.clone().add(this.rightLocal).multiplyScalar(0.5);
    this.nominalSpanM = this.rightLocal.distanceTo(this.leftLocal);
    this.basis = this.orientation(this.rightLocal.clone().sub(this.leftLocal)).invert();
  }

  private orientation(axis: Vector3) {
    const a = axis.clone().normalize();
    const cross = a.clone().cross(up).normalize();
    return new Quaternion().setFromRotationMatrix(
      new Matrix4().makeBasis(a, cross.clone().cross(a), cross),
    );
  }

  reset() {
    this.lastKinematics = undefined;
    this.lastRefusalReason.clear();
    this.audit = {
      loaded: emptyLegAudit(),
      empty: emptyLegAudit(),
      raw: emptyLegAudit(),
    };
  }

  clearKinematics() {
    this.lastKinematics = undefined;
  }

  lastSpeedMps() {
    const v = this.lastKinematics?.linearVel;
    return v ? Math.hypot(v[0], v[1], v[2]) : 0;
  }

  grips() {
    this.tray.updateWorldMatrix(true, false);
    return {
      right: this.tray.localToWorld(this.rightLocal.clone()),
      left: this.tray.localToWorld(this.leftLocal.clone()),
    };
  }

  gripsAt(origin: Vector3, q: Quaternion) {
    return {
      right: this.rightLocal.clone().applyQuaternion(q).add(origin),
      left: this.leftLocal.clone().applyQuaternion(q).add(origin),
    };
  }

  gripErrorM(s: BilateralHands) {
    const g = this.grips();
    return Math.max(
      g.right.distanceTo(worldPoint(s.pinch_grip_R)),
      g.left.distanceTo(worldPoint(s.pinch_grip_L)),
    );
  }

  atGrip(f: { sockets: BilateralHands }) {
    return this.gripErrorM(f.sockets) <= gripToleranceM;
  }

  /**
   * Align the rigid produce tray to both accepted cook pinch sockets.
   * Refuses to move the tray when either hand loses its knob or the hand span breaks.
   */
  motion(p: { sockets_from: BilateralHands; sockets_to: BilateralHands }): LinkMotion {
    this.tray.updateWorldMatrix(true, false);
    const from = kitchenLocalPoseFromThreeMatrix(this.tray.matrixWorld);
    const gripErr = this.gripErrorM(p.sockets_from);
    if (!Number.isFinite(gripErr) || gripErr > gripToleranceM) return { from, to: from };
    const left = worldPoint(p.sockets_to.pinch_grip_L);
    const right = worldPoint(p.sockets_to.pinch_grip_R);
    const axis = right.clone().sub(left);
    const span = axis.length();
    const horiz = Math.hypot(axis.x, axis.z);
    if (
      !Number.isFinite(span) ||
      !Number.isFinite(horiz) ||
      Math.abs(span - this.nominalSpanM) > 2 * gripToleranceM ||
      horiz < 0.05
    ) {
      return { from, to: from };
    }
    const q = this.orientation(axis).multiply(this.basis);
    const origin = left.add(right).multiplyScalar(0.5).sub(this.centreLocal.clone().applyQuaternion(q));
    return { from, to: kitchenLocalPoseFromThreeMatrix(new Matrix4().compose(origin, q, unit)) };
  }

  /** Evaluate 6-DOF unconstrained free-carry equilibrium (zero rack/roller support). */
  evaluateStep(
    from: RigidPose,
    to: RigidPose,
    dt: number,
    input: ProduceFreeCarryStepInput,
    contactFrame: "from" | "to" = "from",
  ): { feasibility: WrenchFeasibility; linearAccelMps2: number; angularAccelRps2: number } {
    const kin = rigidStepKinematics(
      from,
      to,
      input.dynamics.comLocalKitchen,
      dt,
      this.lastKinematics?.linearVel,
      this.lastKinematics?.angularVel,
      this.lastKinematics?.dt ?? dt,
    );
    const poseAtContacts = contactFrame === "to" ? to : from;
    const comAtContacts = contactFrame === "to" ? kin.comTo : kin.comFrom;
    const inertiaWorld = rotateInertiaWorld(input.dynamics.inertiaLocal, poseAtContacts.q);
    const feasibility = solveGraspWrench({
      dynamics: {
        massKg: input.dynamics.kg,
        comKitchen: comAtContacts,
        inertiaWorld,
        linearAccelKitchen: kin.linearAccel,
        angularVelKitchen: kin.angularVel,
        angularAccelKitchen: kin.angularAccel,
      },
      rollerSupports: input.rackSupports?.roller ?? [],
      rearPadSupports: input.rackSupports?.rear ?? [],
      padContacts: input.padContacts,
      wrists: input.wrists,
      freeCarry: true,
      capacity: input.capacity,
    });
    const linearAccelMps2 = Math.hypot(kin.linearAccel[0], kin.linearAccel[1], kin.linearAccel[2]);
    const angularAccelRps2 = Math.hypot(kin.angularAccel[0], kin.angularAccel[1], kin.angularAccel[2]);
    return { feasibility, linearAccelMps2, angularAccelRps2 };
  }

  /**
   * Gate a proposed free-carry motion under finite glove/wrist/friction limits.
   * Returns `{ from, to: from }` when unconstrained equilibrium fails rather than
   * advancing the tray on a single-hand or over-capacity grip.
   */
  gateMotion(
    proposed: LinkMotion,
    dt: number,
    input: ProduceFreeCarryStepInput,
  ): { motion: LinkMotion; feasibility: WrenchFeasibility; refused: boolean } {
    const { feasibility } = this.evaluateStep(proposed.from, proposed.to, dt, input);
    if (!feasibility.feasible) {
      this.lastRefusalReason.set(input.leg, feasibility.reason);
      return { motion: { from: proposed.from, to: proposed.from }, feasibility, refused: true };
    }
    this.lastRefusalReason.delete(input.leg);
    return { motion: proposed, feasibility, refused: false };
  }

  /** Record one accepted free-carry step and advance kinematic velocity history from the accepted pose. */
  observeAccepted(
    acceptedPose: RigidPose,
    dt: number,
    input: ProduceFreeCarryStepInput,
    refused = false,
  ): WrenchFeasibility {
    const prior = this.lastKinematics?.pose ?? acceptedPose;
    const { feasibility, linearAccelMps2, angularAccelRps2 } = this.evaluateStep(prior, acceptedPose, dt, input, "to");
    const kin = rigidStepKinematics(
      prior,
      acceptedPose,
      input.dynamics.comLocalKitchen,
      dt,
      this.lastKinematics?.linearVel,
      this.lastKinematics?.angularVel,
      this.lastKinematics?.dt ?? dt,
    );
    if (dt > 0) {
      this.lastKinematics = {
        pose: acceptedPose,
        linearVel: kin.linearVel,
        angularVel: kin.angularVel,
        dt,
      };
    }
    const gatedReason = refused ? this.lastRefusalReason.get(input.leg) : undefined;
    this.lastRefusalReason.delete(input.leg);
    this.record(
      input.leg,
      feasibility,
      input.opposedRight,
      input.opposedLeft,
      linearAccelMps2,
      angularAccelRps2,
      refused || !feasibility.feasible,
      gatedReason,
    );
    return feasibility;
  }

  private record(
    leg: ProduceCarryLeg,
    res: WrenchFeasibility,
    opposedRight: boolean,
    opposedLeft: boolean,
    linearAccelMps2: number,
    angularAccelRps2: number,
    refused: boolean,
    gatedReason?: WrenchFailureReason,
  ) {
    const a = this.audit[leg];
    a.evaluatedSteps++;
    a.capacity = res.capacity;
    a.lastStep = res;
    if (opposedRight) a.opposedRightSteps++;
    if (opposedLeft) a.opposedLeftSteps++;
    if (refused) {
      a.refusedSteps++;
      a.feasible = false;
      if (!res.feasible) {
        a.reason = res.reason;
      } else if (a.reason === "ok") {
        a.reason = gatedReason ?? "unbalanced";
      }
    }
    if (res.feasible) {
      if (!refused) a.feasibleSteps++;
      if (res.mode === "two-hand") a.twoHandSteps++;
      a.peakPinchRN = Math.max(a.peakPinchRN, res.hands.R.summedPinchN);
      a.peakPinchLN = Math.max(a.peakPinchLN, res.hands.L.summedPinchN);
      a.peakWristRNm = Math.max(a.peakWristRNm, res.hands.R.wristTorqueMagNm);
      a.peakWristLNm = Math.max(a.peakWristLNm, res.hands.L.wristTorqueMagNm);
      a.peakHandForceRN = Math.max(a.peakHandForceRN, res.hands.R.resultantForceMagN);
      a.peakHandForceLN = Math.max(a.peakHandForceLN, res.hands.L.resultantForceMagN);
      a.peakLinearAccelMps2 = Math.max(a.peakLinearAccelMps2, linearAccelMps2);
      a.peakAngularAccelRps2 = Math.max(a.peakAngularAccelRps2, angularAccelRps2);
      a.peakForceResidualN = Math.max(a.peakForceResidualN, res.forceResidualN);
      a.peakMomentResidualNm = Math.max(a.peakMomentResidualNm, res.momentResidualNm);
      a.maxSaturation = Math.max(a.maxSaturation, res.saturation.maxRatio);
      if (a.refusedSteps === 0) {
        a.feasible = true;
        a.reason = "ok";
      }
    } else {
      a.feasible = false;
      a.reason = res.reason;
    }
  }

  snapshot(): ProduceCarryWrenchAudit {
    return {
      loaded: { ...this.audit.loaded },
      empty: { ...this.audit.empty },
      raw: { ...this.audit.raw },
    };
  }
}
