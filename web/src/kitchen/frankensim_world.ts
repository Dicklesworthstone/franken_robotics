/**
 * The kitchen's physical world on FrankenSim (`apps/kitchen_world_wasm`): robots imported from URDF as floating
 * articulated trees, props and hinged doors in one `fs-mbd` forest, contact by `fs-contact`'s convex narrowphase,
 * stepped by `fs-mbd`'s discrete-metric integrator with each robot's PD servos inside its implicit metric.
 *
 * Robots get whole-body controllers (`add_controller`, the crate's `src/control.rs`): each control period FrankenSim's
 * mass matrix, bias forces and dual active-set QP give joint torques and foot forces within friction and torque limits,
 * so a base moves only because its feet push on the floor. Humanoids walk by capture point, the quadruped trots.
 */
import type { RobotUrdf } from "./robot_urdf";

/** The wasm-bindgen class `apps/kitchen_world_wasm` exports (its `src/web.rs`). */
export interface KitchenWorldHandle {
  add_floor(height: number, mu: number): void;
  set_floor_spill(x0: number, y0: number, x1: number, y1: number, mu: number): void;
  /** Replace the floor's friction zones (`floor_zones.ts` `floorZoneRows`); none removes them. A spill is kept. */
  set_floor_zones?(rows: Float64Array): void;
  add_static_box(hx: number, hy: number, hz: number, px: number, py: number, pz: number, qw: number, qx: number, qy: number, qz: number, mu: number): number;
  /** Axis-aligned boxes, flat min/max sextets, each with its fixture's number. */
  add_static_boxes(boxes: Float64Array, groups: Uint32Array, mu: number): number;
  add_static_hull(points: Float64Array, mu: number): number;
  add_robot_urdf(id: string, xml: string, hullNames: string, hullCounts: Uint32Array, hullPoints: Float64Array,
    px: number, py: number, pz: number, qw: number, qx: number, qy: number, qz: number, mu: number): number;
  add_prop_box(id: string, mass: number, hx: number, hy: number, hz: number, px: number, py: number, pz: number,
    qw: number, qx: number, qy: number, qz: number, mu: number): number;
  add_prop_cylinder(id: string, mass: number, radius: number, halfLength: number, px: number, py: number, pz: number,
    qw: number, qx: number, qy: number, qz: number, mu: number): number;
  /** A convex-hull prop: points flat in its body frame, centre of mass at the origin, bounding-box inertia. */
  add_prop_hull(id: string, mass: number, points: Float64Array, px: number, py: number, pz: number,
    qw: number, qx: number, qy: number, qz: number, mu: number): number;
  add_door(id: string, hinge: Float64Array, half: Float64Array, offset: Float64Array, mass: number, lower: number,
    upper: number, stiffness: number, damping: number, closed: number, mu: number): number;
  set_joint_targets(id: string, qDes: Float64Array, kp: Float64Array, kd: Float64Array): void;
  set_feedforward(id: string, tau: Float64Array): void;
  grasp(robot: string, link: string, prop: string, on: boolean): void;
  place_on(id: string, z: number, clearance: number): void;
  step(dt: number): void;
  time(): number;
  link_poses(): Float64Array;
  link_names(): string[];
  link_range(id: string): Uint32Array;
  body_q(id: string): Float64Array;
  /** Links of a body (newline-separated) that never collide with one another, e.g. a hand's palm and fingers. */
  exclude_self_contacts(id: string, names: string): number;
  /** Set a body's configuration (as `body_q` gives it); before `add_controller`, its posture becomes the nominal one. */
  set_body_q(id: string, q: Float64Array): void;
  body_v(id: string): Float64Array;
  joint_names(id: string): string[];
  /** The joint behind each configuration coordinate after the root, in `body_q` order. */
  body_q_names(id: string): string[];
  /** The effective mass [kg] a contact at world point `(px, py, pz)` of a body's link meets along `(ux, uy, uz)`,
   * 1 / (J M⁻¹ Jᵀ) at the present state. Read-only; absent in packages built before it. */
  point_effective_mass?(id: string, link: string, px: number, py: number, pz: number, ux: number, uy: number, uz: number): number;
  contacts(): Float64Array;
  link_contact_forces(): Float64Array;
  /** A body's bumper over every substep since it was last taken, and a fresh one started (`BUMPER_FIELDS` values, see
   * `readBumper`). */
  take_bumper(id: string): Float64Array;
  /** Read back, from the next substep on, the torque every robot joint delivers (feedforward plus the world's servo);
   * `false` stops it. It only reads. */
  set_torque_readback(on: boolean): void;
  /** A robot's joint torques since they were last taken (see `readTorques`); empty while the readback is off. */
  take_torques(id: string): Float64Array;
  /** Optional until the corresponding world package has been built. Install before adding the controller. */
  install_drivetrains?(id: string, archetype: string, windingC: Float64Array): void;
  motor_names?(id: string): string[];
  motor_duty?(id: string): Float64Array;
  /** Read back, from the next substep on, what the robots' feet do on the floor; `false` stops it. It only reads. */
  set_slip_readback?(on: boolean): void;
  /** A controlled robot's stances since they were last taken (see `readStances`). */
  take_stances?(robot: string): Float64Array;
  /** Whole-body control (the crate's `src/control.rs`). */
  add_controller(robot: string): void;
  /** Keep a humanoid's feet in the twist box while it walks forward (`true`, every controller's default), or let them
   * twist with their whole friction (`false`). */
  set_twist_box?(robot: string, on: boolean): void;
  /** Forward and lateral speed [m/s] in the robot's heading frame, yaw rate [rad/s]. */
  set_base_command(robot: string, vx: number, vy: number, wz: number): void;
  /** Hand `side` (0 = left or the only arm) to a pose; `baseFrame` puts it in the robot's heading frame at floor level. */
  set_hand_target(robot: string, side: number, px: number, py: number, pz: number, qw: number, qx: number, qy: number,
    qz: number, baseFrame: boolean): void;
  clear_hand_target(robot: string, side: number): void;
  set_gripper(robot: string, side: number, closed: boolean): void;
  /** Command named joints (newline-separated) to angles [rad], tracked by the robot's own torques; `NaN` releases one.
   * Leg joints and unknown names are refused. */
  set_joint_posture(robot: string, names: string, q: Float64Array): void;
  /** A load [kg] carried at a point of a link that is not a body of the world; its weight acts there. 0 removes it. */
  set_link_load(id: string, link: string, px: number, py: number, pz: number, mass: number): void;
  /** A place for a quadruped to stand (the middle of its feet, heading); `on = false` clears it. */
  set_stance_target(robot: string, x: number, y: number, yaw: number, on: boolean): void;
  remove_controller(robot: string): void;
  /** A load held in a hand [kg], for the controller's dynamics (pair with `grasp`). */
  set_payload(robot: string, side: number, mass: number): void;
  hand_link(robot: string, side: number): string;
  /** Advance with every controller acting each 4 ms control period. */
  step_controlled(dt: number): void;
  /** Replace all kinematic boxes for this step, preserving the articulated world. */
  set_moving_boxes?(rows: Float64Array, duration: number, mu: number): void;
  controller_state(robot: string): Float64Array;
  /** Narrowphase queries FrankenSim refused so far; a refused pair has no contact that substep. */
  narrowphase_error_count(): number;
  /** Collider sample points in their links' frames, flat `[link index within the body, x, y, z]`. */
  geom_samples(id: string): Float64Array;
  /** Substeps redone as halves after a contact solve missed its tolerance, so far. */
  split_substeps(): number;
  /** Contacts dropped so far as more than eight between two things, or past the solver's row budget. */
  contacts_culled(): number;
  /** Contacts in the last substep. */
  contact_count(): number;
  last_narrowphase_error(): string;
  free(): void;
}

export interface KitchenWorldBindings {
  KitchenWorld: new (substep: number, gx: number, gy: number, gz: number) => KitchenWorldHandle;
}

let loading: Promise<KitchenWorldBindings> | null = null;

/** Load the world module the site serves at `/kitchen/world/`. */
export function loadKitchenWorld(url = "/kitchen/world/frob_kitchen_world.js"): Promise<KitchenWorldBindings> {
  loading ??= (async () => {
    const bindings = await import(/* @vite-ignore */ url);
    await bindings.default();
    return bindings as KitchenWorldBindings;
  })().catch((error) => {
    loading = null;
    throw error;
  });
  return loading;
}

export type Pose7 = [number, number, number, number, number, number, number];

/** Add a robot from its generated URDF at a floor pose (heading `yaw` about z), resting on the floor. */
export function addRobot(world: KitchenWorldHandle, id: string, robot: RobotUrdf, x: number, y: number, yaw: number, mu = 0.9) {
  const names = Object.keys(robot.hulls);
  const counts = Uint32Array.from(names.map((n) => robot.hulls[n]!.length));
  const points = Float64Array.from(names.flatMap((n) => robot.hulls[n]!.flat()));
  world.add_robot_urdf(id, robot.urdf, names.join("\n"), counts, points, x, y, 1.5, Math.cos(yaw / 2), 0, 0, Math.sin(yaw / 2), mu);
  world.place_on(id, 0, 0.001);
}

/** One contact of the last step. */
export interface WorldContact {
  /** World link index of each side, `-1` for the static world. */
  linkA: number;
  linkB: number;
  point: [number, number, number];
  /** From a toward b. */
  normal: [number, number, number];
  distance: number;
  /** Normal force and the two friction forces on b [N]. */
  force: [number, number, number];
}

export function readContacts(world: KitchenWorldHandle): WorldContact[] {
  const v = world.contacts(), out: WorldContact[] = [];
  for (let i = 0; i + 18 <= v.length; i += 18) {
    out.push({
      linkA: v[i]!, linkB: v[i + 1]!,
      point: [v[i + 2]!, v[i + 3]!, v[i + 4]!],
      normal: [v[i + 5]!, v[i + 6]!, v[i + 7]!],
      distance: v[i + 8]!,
      force: [v[i + 9]!, v[i + 10]!, v[i + 11]!],
    });
  }
  return out;
}

/**
 * A body's contacts over every substep since its bumper was last taken (the crate's `world::Bumper`). A pair is one of
 * its links and one other body (a link of another body, one of its own, or one fixture); the pair's force is the sum
 * of its contact forces over all its points. The floor and what it stands on are never counted.
 */
export interface WorldBumper {
  /** The strongest pair force with anything but the body itself [N], its link and the other side (world link indices,
   * `-1` for none and for the static world), the pair's point, and the substep it was read in [s] (an impact's peak
   * force scales as 1/substep; its impulse does not). */
  peakN: number;
  link: number;
  other: number;
  point: [number, number, number];
  substepS: number;
  /** The strongest such pair force in the reading's last substep [N]. */
  lastN: number;
  /** Contact impulse Σ F·h over every substep and pair with anything but the body itself [N·s]. */
  impulseNs: number;
  /** The strongest force between two of its own links [N], and those links. */
  selfPeakN: number;
  selfLink: number;
  selfOther: number;
  /** Simulated time [s] and substeps the reading covers, and the shortest of those substeps [s]. */
  spanS: number;
  substeps: number;
  minSubstepS: number;
}

export function readBumper(world: KitchenWorldHandle, id: string): WorldBumper {
  const v = world.take_bumper(id);
  return {
    peakN: v[0]!, link: v[1]!, other: v[2]!, point: [v[3]!, v[4]!, v[5]!], substepS: v[6]!, lastN: v[7]!, impulseNs: v[8]!,
    selfPeakN: v[9]!, selfLink: v[10]!, selfOther: v[11]!, spanS: v[12]!, substeps: v[13]!, minSubstepS: v[14]!,
  };
}

/** Cumulative physical motor readings for one build, including its placement interval.
 * Each G1 ankle reports both joint names and the motor (A or B) sharing their load. */
export function decodeMotorDuty(names: readonly string[], values: Float64Array) {
  if (!names.length || new Set(names).size !== names.length || values.length !== 6 * names.length ||
      !values.every(Number.isFinite)) throw new Error("Invalid kitchen motor readback");
  return names.map((motor, i) => {
    const k = 6 * i, timeS = values[k]!, windingC = values[k + 1]!, peakC = values[k + 2]!;
    const deratedS = values[k + 3]!, voltageLimitedS = values[k + 4]!, clippedS = values[k + 5]!;
    if (!motor || peakC < windingC || [deratedS, voltageLimitedS, clippedS].some(t => t < 0 || t > timeS)) {
      throw new Error(`Inconsistent duty for motor ${motor}`);
    }
    return { motor, timeS, windingC, peakC, deratedS, voltageLimitedS, clippedS };
  });
}

/** What one joint delivered over the substeps a torque readback covers (the crate's `world::TorqueReadback`). */
export interface JointTorque {
  /** Rated effort [N·m] (its URDF limit), the last substep's torque and the largest |torque| [N·m], its ratio to the
   * effort, the time above the effort [s], the mechanical energy Σ|τ·v|·h [J] and the largest mechanical power [W]. */
  effortNm: number;
  lastNm: number;
  peakNm: number;
  peakRatio: number;
  overS: number;
  energyJ: number;
  peakPowerW: number;
}

/** A robot's joint torques since they were last taken, by world joint name (`body_q_names` order), and the time they
 * cover [s]; null while the readback is off. */
export function readTorques(world: KitchenWorldHandle, id: string, joints: readonly string[]): { spanS: number; joints: Map<string, JointTorque> } | null {
  const v = world.take_torques(id);
  if (!v.length) return null;
  const n = v[0]!, out = new Map<string, JointTorque>();
  if (n !== joints.length || v.length !== 3 + 7 * n) {
    throw new Error(`${id}: ${n} torque joints, ${joints.length} named, ${v.length} readback values`);
  }
  for (let k = 0; k < n; k++) {
    const o = 3 + 7 * k;
    out.set(joints[k]!, { effortNm: v[o]!, lastNm: v[o + 1]!, peakNm: v[o + 2]!, peakRatio: v[o + 3]!, overS: v[o + 4]!,
      energyJ: v[o + 5]!, peakPowerW: v[o + 6]! });
  }
  return { spanS: v[1]!, joints: out };
}

/** World pose of every link, keyed by `<body>/<link>`. */
export function readLinkPoses(world: KitchenWorldHandle): Map<string, Pose7> {
  const names = world.link_names(), p = world.link_poses(), out = new Map<string, Pose7>();
  names.forEach((name, i) => out.set(name, Array.from(p.subarray(7 * i, 7 * i + 7)) as Pose7));
  return out;
}

/** A controller's last period, from `controller_state`. */
export interface ControllerState {
  com: [number, number, number];
  comVel: [number, number, number];
  /** Divergent component of motion (capture point), its reference, and the virtual repellent point the controller chose. */
  dcm: [number, number];
  dcmRef: [number, number];
  vrp: [number, number];
  standing: boolean;
  stepsTaken: number;
  qpFailures: number;
  /** Per foot: planted as planned, vertical floor force [N], the planned foothold while it swings, and where it is. */
  feet: { stance: boolean; fz: number; plan: [number, number, number] | null; at: [number, number] }[];
  /** Where the robot stands: where its body rests over its feet (a place to stand is this point) [m]. */
  station: [number, number];
}

export function readControllerState(world: KitchenWorldHandle, robot: string): ControllerState {
  const v = world.controller_state(robot), n = v[15]!;
  const feet: ControllerState["feet"] = [];
  for (let i = 0; i < n; i++) {
    const o = 16 + 7 * i;
    feet.push({ stance: v[o] === 1, fz: v[o + 1]!, plan: Number.isNaN(v[o + 2]!) ? null : [v[o + 2]!, v[o + 3]!, v[o + 4]!],
      at: [v[o + 5]!, v[o + 6]!] });
  }
  // After the feet: the docking telemetry (four values), then the station.
  const s = 16 + 7 * n + 4;
  return {
    com: [v[0]!, v[1]!, v[2]!], comVel: [v[3]!, v[4]!, v[5]!], dcm: [v[6]!, v[7]!], dcmRef: [v[8]!, v[9]!],
    vrp: [v[10]!, v[11]!], standing: v[12] === 1, stepsTaken: v[13]!, qpFailures: v[14]!, feet,
    station: [v[s]!, v[s + 1]!],
  };
}

/** One foot's time on the floor, from the step that planted it to the one that lifted it (the crate's `control::Stance`). */
export interface StanceReading {
  foot: number;
  /** Whether it is over; the last reading of a foot on the floor now is of the stance so far. */
  ended: boolean;
  /** World time it was first and last planted [s], and where (x, y) [m]. */
  fromS: number;
  toS: number;
  at: [number, number];
  /** The farthest the sole got from there [m], and the path its contact points slid on the floor [m] and for how long [s]. */
  slipM: number;
  slideM: number;
  slideS: number;
  /** Time the foot was loaded [s], its largest friction utilisation |f_t|/(μ·f_n) in a substep, and the lowest friction
   * under it (null when it was never loaded). */
  loadedS: number;
  peakUse: number;
  mu: number | null;
}

/** A robot's stances since they were last taken: those that ended, then each planted foot's present one. */
export function readStances(world: KitchenWorldHandle, robot: string): StanceReading[] {
  if (!world.take_stances) throw new Error("This kitchen world does not report its feet's slip");
  const v = world.take_stances(robot), n = v[1]!, out: StanceReading[] = [];
  if (v.length !== 2 + 12 * n) throw new Error(`${robot}: ${v.length} stance values for ${n} stances`);
  for (let k = 0; k < n; k++) {
    const s = v.subarray(2 + 12 * k, 14 + 12 * k);
    out.push({ foot: s[0]!, ended: s[1] === 1, fromS: s[2]!, toS: s[3]!, at: [s[4]!, s[5]!], slipM: s[6]!, peakUse: s[7]!,
      mu: Number.isNaN(s[8]!) ? null : s[8]!, slideM: s[9]!, slideS: s[10]!, loadedS: s[11]! });
  }
  return out;
}
