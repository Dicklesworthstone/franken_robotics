/**
 * What a headless meal shift records beyond the meal's own receipts (`kitchen_service_mechanics.ts`): a per-tick state
 * digest, and, with the robots in FrankenSim's world, every fall, the controllers' QP failures, the world's split
 * substeps, culled contacts and narrowphase refusals, and how often a world robot's accepted motion was cut short by a
 * body outside the world (a cook or the mobile manipulator, which reach the world robots only through the scene's
 * acceptance of their predicted motion).
 *
 * Plain data and arithmetic: no clock, no randomness. Two runs of the same shift give the same record and digest.
 */
import { bumperContact, clearanceAndTtc, NEAR_MISS_MPS, NEAR_MISS_TTC_S, worldContactSample, type FloorBox, type FloorDisc, type SafetySample } from "./safety_labels";
import type { ContactPoint } from "./spatial_contacts";
import type { BumperTick, WorldBox, WorldDiagnostics, WorldPhysics, WorldRobotReading, WorldRobotSpawn } from "./world_fleet";
import type { FixtureMotion } from "./moving_fixtures";
import type { FloorZone, SlipTotals } from "./floor_zones";

/**
 * A 64-bit digest in two 32-bit lanes (FNV-1a and a multiply-xorshift lane) over the bit patterns of the numbers and
 * the characters of the strings fed to it, each value tagged with its kind, so that a number never hashes as a string
 * or an absent value.
 */
export class ShiftDigest {
  private a = 0x811c9dc5;
  private b = 0x9747b28c;
  private readonly f64 = new Float64Array(1);
  private readonly u32 = new Uint32Array(this.f64.buffer);

  private word(w: number) {
    this.a = Math.imul(this.a ^ w, 16777619);
    this.b = Math.imul(this.b ^ w, 0x85ebca6b) ^ (this.b >>> 13);
  }

  /** A number's exact bits (`-0` and `0` differ; every NaN is one NaN). */
  num(x: number) {
    this.word(0x4e);
    this.f64[0] = Number.isNaN(x) ? Number.NaN : x;
    this.word(this.u32[0]!);
    this.word(this.u32[1]!);
  }

  text(s: string) {
    this.word(0x53);
    this.word(s.length);
    for (let i = 0; i < s.length; i++) this.word(s.charCodeAt(i));
  }

  /** A number, string, boolean, `null` or `undefined`, each kind told apart. */
  value(x: number | string | boolean | null | undefined) {
    if (typeof x === "number") this.num(x);
    else if (typeof x === "string") this.text(x);
    else if (typeof x === "boolean") this.word(x ? 0x54 : 0x46);
    else this.word(x === null ? 0x30 : 0x55);
  }

  hex(): string {
    return (this.a >>> 0).toString(16).padStart(8, "0") + (this.b >>> 0).toString(16).padStart(8, "0");
  }
}

/**
 * FrankenSim's world read `delay` ticks late: commands reach the world at its own time, but the fleet controller reads
 * each robot as it stood `delay` world steps before, and decides its next commands from that (the page's world worker
 * keeps up to three ticks in flight, `world_worker_fleet.ts`). With `delay` 0 it is the world itself. Every tick is
 * stepped in full: nothing is merged or dropped.
 */
export class DelayedWorldPhysics implements WorldPhysics {
  private readonly history = new Map<string, (WorldRobotReading | null)[]>();
  private readonly tracked = new Set<string>();
  private seenBuilds: number;

  constructor(readonly inner: WorldPhysics, readonly delay: number) {
    if (!Number.isInteger(delay) || delay < 0) throw new Error(`read delay must be a whole number of ticks, not ${delay}`);
    this.seenBuilds = inner.builds;
  }

  private checkRebuild() {
    if (this.inner.builds !== this.seenBuilds) {
      this.seenBuilds = this.inner.builds;
      this.history.clear();
    }
  }

  get builds() { return this.inner.builds; }
  get lastStepMs() { return this.inner.lastStepMs; }
  has(id: string) { return this.inner.has(id); }
  retire(id: string) {
    this.history.delete(id);
    this.tracked.delete(id);
    this.inner.retire(id);
  }
  figureJoints(id: string) { return this.inner.figureJoints(id); }
  sync(robots: readonly WorldRobotSpawn[], boxes: readonly WorldBox[]) {
    this.inner.sync(robots, boxes);
    this.checkRebuild();
    this.tracked.clear();
    for (const id of [...this.history.keys()]) {
      if (!this.inner.has(id)) this.history.delete(id);
    }
    for (const r of robots) {
      if (this.inner.has(r.id)) this.tracked.add(r.id);
    }
  }
  command(id: string, vx: number, vy: number, wz: number) { this.inner.command(id, vx, vy, wz); }
  posture(id: string, angles: Readonly<Record<string, number>> | null) { this.inner.posture(id, angles); }
  payload(id: string, kg: number, left?: number) { this.inner.payload(id, kg, left); }
  stance(id: string, target: readonly [number, number, number] | null, holdFresh?: boolean) { this.inner.stance(id, target, holdFresh); }
  room() { return this.inner.room(); }

  step(dt: number, moving?: readonly FixtureMotion[]) {
    this.inner.step(dt, moving);
    this.checkRebuild();
    const ids = new Set<string>([...this.history.keys(), ...this.tracked]);
    for (const id of ids) {
      if (!this.inner.has(id)) {
        this.history.delete(id);
        this.tracked.delete(id);
        continue;
      }
      let h = this.history.get(id);
      if (!h) this.history.set(id, h = []);
      h.push(this.inner.read(id));
      if (h.length > this.delay + 1) h.shift();
    }
  }

  get movingBoxSupport() { return this.inner.movingBoxSupport ?? false; }
  get synchronousReadback() { return this.delay === 0 && this.inner.synchronousReadback === true; }

  read(id: string): WorldRobotReading | null {
    this.checkRebuild();
    if (!this.inner.has(id)) return null;
    let h = this.history.get(id);
    if (!h) this.history.set(id, h = [this.inner.read(id)]);
    return h[0] ?? null;
  }

  diagnostics(): WorldDiagnostics | undefined {
    return (this.inner as { diagnostics?: () => WorldDiagnostics }).diagnostics?.();
  }

  reset() {
    this.history.clear();
    this.tracked.clear();
    this.inner.reset();
    this.seenBuilds = this.inner.builds;
  }

  dispose() {
    this.history.clear();
    this.tracked.clear();
    this.inner.dispose();
  }
}

/** Per robot and figure joint, accumulated across every world build in this shift. */
export type ShiftTorques = Record<string, NonNullable<WorldRobotReading["torque"]>>;

/** The readback counts are absent in earlier logs. Compare them to accepted robot ticks before inferring full coverage. */
export type TorqueModels = Record<string, { archetype: string; massKg?: number; jointCount?: number; sampledTicks?: number }>;

/** The floor zones a shift ran with, and what each world robot's feet did on the floor over all of it. */
export interface ShiftFloor {
  zones: readonly FloorZone[];
  slip: Record<string, SlipTotals>;
}

/** The world as the recorder reads it: the true (undelayed) readings and the world's own counters. */
export interface RecordedWorld {
  readonly builds: number;
  has(id: string): boolean;
  read(id: string): WorldRobotReading | null;
  linkPoses(id: string): Map<string, number[]>;
  diagnostics(): WorldDiagnostics;
}

/** One robot's state on one tick, kept for the record of a fall. */
export interface TrailSample {
  tick: number;
  xy: [number, number];
  yaw: number;
  z: number;
  roll: number;
  pitch: number;
  bumper: [number, string | null, string | null];
  payloadKg: number;
}

/** What went wrong in the ten seconds before a fall, up to one second before it: from then on the legs take part in the
 * topple whatever caused it. The first sign tells a controller's own fault from a push and from a plain loss of
 * balance, which shows none. */
export interface FallSign {
  /** `unloaded plant`: a foot the controller counts as planted carries no load, longer than any gait leaves one.
   * `straight leg`: a knee is straight, so the leg can no longer hold the body up. `contact`: something other than the
   * floor and the robot itself pushes on it. */
  kind: "unloaded plant" | "straight leg" | "contact";
  /** The tick it was first seen. */
  tick: number;
  /** The foot (in the controller's order), the knee joint, or the link touched and what touched it. */
  at: string;
  /** Its extreme: the longest stretch [ticks], the least bend [rad], the strongest force [N]. */
  worst: number;
}

export interface FallRecord {
  tick: number;
  /** Meal time at the fall [s]. */
  t: number;
  robot: string;
  archetype: string;
  /** The meal job the robot held, or null. */
  job: string | null;
  leg: string;
  /** The robot's lowest link that is not a foot, shin or ankle, and the height of its origin [m]. */
  link: string | null;
  linkZ: number | null;
  /** The strongest contact on the robot from anything but the floor: force [N], its link, and what it is from. */
  bumper: { forceN: number; link: string | null; with: string | null };
  baseZ: number;
  tiltDeg: number;
  payloadKg: number;
  /** The tick the robot stood again (a world rebuild stands its robots up), or null while it lies. */
  recoveredTick: number | null;
  /** What went wrong in the seconds before, first sign first; empty for a fall with none. */
  signs: FallSign[];
  /** The robot's last two seconds before the fall, one sample a tick. */
  before: TrailSample[];
}

export interface CounterRecord {
  total: number;
  firstTick: number | null;
  lastTick: number | null;
}

export interface CoverageTally {
  /** Ticks a world robot stood in the world and had its motion accepted by the scene. */
  worldRobotTicks: number;
  /** Of those, ticks its accepted fraction was below 1. */
  scaledTicks: number;
  /** Of those, ticks a contact with a body outside the world (or a load such a body carries) took part. */
  scaledByNonWorldTicks: number;
  /** `scaledByNonWorldTicks / worldRobotTicks`. */
  fraction: number;
  byRobot: Record<string, { ticks: number; scaled: number; byNonWorld: number }>;
  /** Ticks each outside body took part in scaling a world robot. */
  byBody: Record<string, number>;
}

/**
 * The bodies outside the world that took part in cutting a world robot's accepted motion short on one tick: the other
 * side of each of its blocking contacts, mapped to the outside body that is or carries it. Empty when the motion was
 * accepted in full, or was cut short only by fixtures, props at rest or other world robots.
 */
export function outsideScalers(
  id: string,
  fraction: number,
  contacts: readonly ContactPoint[],
  outsideOwner: (agent: string) => string | null,
): string[] {
  if (!(fraction < 1)) return [];
  const by = new Set<string>();
  for (const c of contacts) {
    const other = c.a.agent === id ? c.b.agent : c.b.agent === id ? c.a.agent : c.b.agent ?? c.a.agent;
    if (!other || other === id) continue;
    const owner = outsideOwner(other);
    if (owner) by.add(owner);
  }
  return [...by].sort();
}

/** Foot, ankle, toe, sole and shin links: those that stand on the floor (or brush it in a step) and are no fall. */
const STANDING_LINK = /ankle|toe|foot|sole|shank|shin/;
const TRAIL_TICKS = 60;
/** The signs of a fall are read over this many ticks before it, leaving out the last ones (the topple itself). */
const SIGN_TICKS = 300, TOPPLE_TICKS = 30;
/** A planted foot with less than this under it [N] carries nothing. In 600 s of clean world shifts the arm-dog's trot left
 * one so for up to UNLOADED_TICKS_MAX ticks, between touching down in the plan and on the floor, a humanoid for 2. */
const UNLOADED_N = 5, UNLOADED_TICKS_MAX = 6;
/** A knee bent less than this [rad] is straight. The same clean shifts never bent one less than 0.33 rad. */
const STRAIGHT_RAD = 0.1;
/** The figure joint that bends each leg: a humanoid's knee, the arm-dog's shank. */
const KNEE_JOINT = /\.(knee|shank)$/;

/** One robot's legs and contact on one tick, as far as a fall's signs need them. */
export interface LegSample {
  tick: number;
  /** Per foot: whether its controller counts it as planted, and the vertical floor force under it [N]. */
  feet: readonly (readonly [boolean, number])[];
  /** Per knee joint, its bend from a straight leg [rad]. */
  knees: Readonly<Record<string, number>>;
  bumper: readonly [number, string | null, string | null];
}

/** The signs before a fall at `fallTick` in a robot's leg history (see `FallSign`), first sign first. */
export function fallSigns(history: readonly LegSample[], fallTick: number): FallSign[] {
  const signs = new Map<FallSign["kind"], FallSign>();
  const note = (kind: FallSign["kind"], tick: number, at: string, value: number, worse: (a: number, b: number) => boolean) => {
    const seen = signs.get(kind);
    if (!seen) signs.set(kind, { kind, tick, at, worst: value });
    else if (worse(value, seen.worst)) signs.set(kind, { ...seen, at, worst: value });
  };
  const more = (a: number, b: number) => a > b, less = (a: number, b: number) => a < b;
  const unloaded: number[] = [];
  for (const s of history) {
    if (s.tick < fallTick - SIGN_TICKS || s.tick > fallTick - TOPPLE_TICKS) continue;
    s.feet.forEach(([planted, fz], foot) => {
      unloaded[foot] = planted && fz < UNLOADED_N ? (unloaded[foot] ?? 0) + 1 : 0;
      if (unloaded[foot] > UNLOADED_TICKS_MAX) note("unloaded plant", s.tick - unloaded[foot] + 1, `foot ${foot}`, unloaded[foot], more);
    });
    for (const [joint, bend] of Object.entries(s.knees)) {
      if (Math.abs(bend) < STRAIGHT_RAD) note("straight leg", s.tick, joint, Math.abs(bend), less);
    }
    const [force, link, other] = s.bumper;
    if (bumperContact(force, other)) note("contact", s.tick, `${link} on ${other}`, force, more);
  }
  return [...signs.values()].sort((a, b) => a.tick - b.tick);
}

/** A fall's signs for a table, first sign first. A receipt from before they were recorded says so. */
export function fallSignsNote(fall: { tick: number; signs?: readonly FallSign[] }): string {
  if (!fall.signs) return "not recorded";
  const unit = { "unloaded plant": "ticks", "straight leg": "rad", contact: "N" }, digits = { "unloaded plant": 0, "straight leg": 2, contact: 0 };
  return fall.signs.map((s) => `${s.kind} ${((fall.tick - s.tick) / 30).toFixed(1)} s before ` +
    `(${s.at}, ${s.worst.toFixed(digits[s.kind])} ${unit[s.kind]})`).join("; ") || "none";
}

function tiltDeg(q: readonly [number, number, number, number]) {
  const [x, y] = q;
  return Math.acos(Math.max(-1, Math.min(1, 1 - 2 * (x * x + y * y)))) * 180 / Math.PI;
}

/** Tracks a world shift tick by tick; see the module comment. */
export class WorldShiftRecorder {
  readonly falls: FallRecord[] = [];
  private readonly lying = new Map<string, FallRecord>();
  private readonly trails = new Map<string, TrailSample[]>();
  private readonly legs = new Map<string, LegSample[]>();
  /** Per robot: QP failures in worlds already rebuilt, the last count read in the present world, totals and ticks. */
  private readonly qp = new Map<string, { base: number; last: number; firstTick: number | null; firstJob: string | null; lastTick: number | null }>();
  private worldBase = { splits: 0, culled: 0, narrowphaseErrors: 0 };
  private worldLast = { splits: 0, culled: 0, narrowphaseErrors: 0 };
  private builds = 0;
  readonly splits: CounterRecord = { total: 0, firstTick: null, lastTick: null };
  readonly culled: CounterRecord = { total: 0, firstTick: null, lastTick: null };
  readonly narrowphaseErrors: CounterRecord = { total: 0, firstTick: null, lastTick: null };
  private readonly coverage: CoverageTally = {
    worldRobotTicks: 0, scaledTicks: 0, scaledByNonWorldTicks: 0, fraction: 0, byRobot: {}, byBody: {},
  };

  constructor(private readonly world: RecordedWorld) {}

  /**
   * After the fleet has stepped tick `tick`: read each world robot, record a new fall (or a robot standing again),
   * and accumulate the world's counters. Returns the falls first seen this tick.
   */
  observe(
    tick: number,
    t: number,
    robots: readonly { id: string; archetype_id: string; mission_leg: string; payload?: { mass_kg: number } }[],
    jobOf: (id: string) => string | null,
    digest?: ShiftDigest,
  ): FallRecord[] {
    const fresh: FallRecord[] = [];
    if (this.world.builds !== this.builds) {
      // A rebuilt world starts its counters (and its controllers' QP failures) at zero.
      this.worldBase = {
        splits: this.worldBase.splits + this.worldLast.splits,
        culled: this.worldBase.culled + this.worldLast.culled,
        narrowphaseErrors: this.worldBase.narrowphaseErrors + this.worldLast.narrowphaseErrors,
      };
      this.worldLast = { splits: 0, culled: 0, narrowphaseErrors: 0 };
      for (const q of this.qp.values()) {
        q.base += q.last;
        q.last = 0;
      }
      this.builds = this.world.builds;
    }
    const present = new Set<string>();
    for (const robot of robots) {
      const r = this.world.has(robot.id) ? this.world.read(robot.id) : null;
      if (!r) continue;
      present.add(robot.id);
      if (digest) {
        digest.text(robot.id);
        for (const x of r.t) digest.num(x);
        for (const x of r.q) digest.num(x);
        for (const x of Object.values(r.angles)) digest.num(x);
      }
      const sample: TrailSample = {
        tick, xy: [r.station[0], r.station[1]], yaw: r.yaw, z: r.t[2], roll: r.roll, pitch: r.pitch,
        bumper: [r.bumper.forceN, r.bumper.link, r.bumper.with], payloadKg: robot.payload?.mass_kg ?? 0,
      };
      const trail = this.trails.get(robot.id) ?? [];
      trail.push(sample);
      if (trail.length > TRAIL_TICKS) trail.shift();
      this.trails.set(robot.id, trail);
      const legs = this.legs.get(robot.id) ?? [];
      legs.push({
        tick, feet: r.controller.feet.map((f) => [f.stance, f.fz] as const), bumper: sample.bumper,
        knees: Object.fromEntries(Object.entries(r.angles).filter(([joint]) => KNEE_JOINT.test(joint))),
      });
      if (legs.length > SIGN_TICKS + 1) legs.shift();
      this.legs.set(robot.id, legs);
      const lying = this.lying.get(robot.id);
      if (r.fallen && !lying) {
        let link: string | null = null, linkZ: number | null = null;
        for (const [name, pose] of this.world.linkPoses(robot.id)) {
          if (STANDING_LINK.test(name)) continue;
          if (linkZ === null || pose[2]! < linkZ) {
            link = name;
            linkZ = pose[2]!;
          }
        }
        const fall: FallRecord = {
          tick, t, robot: robot.id, archetype: robot.archetype_id, job: jobOf(robot.id), leg: robot.mission_leg,
          link, linkZ, bumper: { forceN: r.bumper.forceN, link: r.bumper.link, with: r.bumper.with },
          baseZ: r.t[2], tiltDeg: tiltDeg(r.q), payloadKg: robot.payload?.mass_kg ?? 0, recoveredTick: null,
          signs: fallSigns(legs, tick), before: [...trail],
        };
        this.falls.push(fall);
        this.lying.set(robot.id, fall);
        fresh.push(fall);
      } else if (!r.fallen && lying) {
        lying.recoveredTick = tick;
        this.lying.delete(robot.id);
      }
      const failures = r.controller.qpFailures;
      const q = this.qp.get(robot.id) ?? { base: 0, last: 0, firstTick: null, firstJob: null, lastTick: null };
      if (failures > q.last) {
        q.firstTick ??= tick;
        q.firstJob ??= jobOf(robot.id);
        q.lastTick = tick;
      }
      q.last = failures;
      this.qp.set(robot.id, q);
    }
    for (const map of [this.lying, this.trails, this.legs]) {
      for (const id of [...map.keys()]) if (!present.has(id)) map.delete(id);
    }
    const d = this.world.diagnostics();
    const now = { splits: d.splits, culled: d.culled, narrowphaseErrors: d.narrowphaseErrors };
    for (const key of ["splits", "culled", "narrowphaseErrors"] as const) {
      // Tearing down the last legged robot frees the native world without incrementing `builds`,
      // resetting diagnostics to zero; fold the previous build's count into worldBase first.
      if (now[key] < this.worldLast[key]) this.worldBase[key] += this.worldLast[key];
      const total = this.worldBase[key] + now[key], counter = this[key];
      if (total > counter.total) {
        counter.firstTick ??= tick;
        counter.lastTick = tick;
      }
      counter.total = total;
    }
    this.worldLast = now;
    return fresh;
  }

  /** One world robot's accepted motion on one tick (see `outsideScalers`). */
  tallyAcceptance(id: string, fraction: number, outside: readonly string[]) {
    const c = this.coverage, row = c.byRobot[id] ??= { ticks: 0, scaled: 0, byNonWorld: 0 };
    c.worldRobotTicks++;
    row.ticks++;
    if (fraction < 1) {
      c.scaledTicks++;
      row.scaled++;
    }
    if (outside.length) {
      c.scaledByNonWorldTicks++;
      row.byNonWorld++;
      for (const body of outside) c.byBody[body] = (c.byBody[body] ?? 0) + 1;
    }
    c.fraction = c.worldRobotTicks ? c.scaledByNonWorldTicks / c.worldRobotTicks : 0;
  }

  /** Ticks each per-tick physical check was suspended for a robot lying fallen (the world poses it, not its task). */
  readonly suspendedChecks: Record<string, number> = {};
  suspendCheck(check: string) {
    this.suspendedChecks[check] = (this.suspendedChecks[check] ?? 0) + 1;
  }

  /** Robots lying fallen now. */
  get fallen(): string[] {
    return [...this.lying.keys()];
  }

  report(torques?: ShiftTorques, floor?: ShiftFloor, torqueModels?: TorqueModels) {
    const qpFailures: Record<string, { count: number; firstTick: number | null; firstJob: string | null; lastTick: number | null }> = {};
    let qpTotal = 0;
    for (const [id, q] of [...this.qp].sort(([a], [b]) => (a < b ? -1 : a > b ? 1 : 0))) {
      const count = q.base + q.last;
      qpTotal += count;
      qpFailures[id] = { count, firstTick: q.firstTick, firstJob: q.firstJob, lastTick: q.lastTick };
    }
    return {
      falls: this.falls,
      fallenAtEnd: this.fallen,
      qpFailures: { total: qpTotal, byRobot: qpFailures },
      splitSubsteps: this.splits,
      contactsCulled: this.culled,
      narrowphaseErrors: this.narrowphaseErrors,
      builds: this.world.builds,
      coverage: this.coverage,
      ...(torques && { torques }),
      ...(torques && torqueModels && { torqueModels }),
      ...(floor && { floor }),
      suspendedChecks: this.suspendedChecks,
    };
  }
}

/** A robot as the fleet packet gives it, for its safety sample. */
export interface PacketRobot {
  id: string;
  pose_blender_m: { x: number; y: number; yaw: number };
  velocity: { linear_mps: readonly number[]; angular_rps: readonly number[] };
  mechanics: { contact: { bumper_force_n: number } };
}

/**
 * A robot's ground-truth safety sample from the fleet packet, the same in planar and world physics: its clearance
 * and time to contact among the fixtures (`boxes`), the other robots (discs of `radius(id)`, moving as their packets
 * say) and the cooks (`people`), and its strongest non-floor contact force.
 */
export function packetSafetySample(t: number, robot: PacketRobot, robots: readonly PacketRobot[], radius: (id: string) => number,
  boxes: readonly FloorBox[], people: readonly FloorDisc[], bumper?: BumperTick): SafetySample {
  const world = (r: PacketRobot): [number, number] => {
    const c = Math.cos(r.pose_blender_m.yaw), s = Math.sin(r.pose_blender_m.yaw), [vx = 0, vy = 0] = r.velocity.linear_mps;
    return [c * vx - s * vy, s * vx + c * vy];
  };
  const [vx, vy] = world(robot);
  const discs: FloorDisc[] = [...people];
  for (const other of robots) {
    if (other.id === robot.id) continue;
    const [ovx, ovy] = world(other);
    discs.push({ id: other.id, x: other.pose_blender_m.x, y: other.pose_blender_m.y, r: radius(other.id), vx: ovx, vy: ovy });
  }
  const near = clearanceAndTtc(robot.pose_blender_m.x, robot.pose_blender_m.y, radius(robot.id), vx, vy, boxes, discs);
  return {
    t, x: robot.pose_blender_m.x, y: robot.pose_blender_m.y, yaw: robot.pose_blender_m.yaw,
    vx: robot.velocity.linear_mps[0] ?? 0, vy: robot.velocity.linear_mps[1] ?? 0, wz: robot.velocity.angular_rps[2] ?? 0,
    ...near,
    // Only planar bodies need a one-force estimate. A delayed controller packet may describe an older impact.
    ...(bumper ? worldContactSample(bumper) : {
      contact_n: robot.mechanics.contact.bumper_force_n, contact_peak_n: robot.mechanics.contact.bumper_force_n,
      contact_with: null, contact_link: null, contact_impulse_ns: 0, substep_s: 0,
    }),
  };
}

export interface SafetyRow {
  ticks: number;
  /** Contacts of at least COLLISION_N newton (rising edges), and the force-time integral of every contact [N s]; a
   * robot's contact with its own links (which world physics reports and planar physics has none of) is neither. */
  collisionEvents: number;
  contactImpulseNs: number;
  /** Ticks whose time to contact was under NEAR_MISS_TTC_S at a closing speed of at least NEAR_MISS_MPS. */
  nearMissTicks: number;
  ttcUnder1sTicks: number;
  minClearanceM: number;
  /** With encounters graded: the ticks graded, and those in which a link closed on a cook faster than permitted. */
  pflGradedTicks?: number;
  pflExceedTicks?: number;
}

/** The shift's safety labels summed per robot, and the scene's contact counts. */
export class SafetyTally {
  readonly byRobot: Record<string, SafetyRow> = {};
  private readonly touching = new Map<string, boolean>();
  /** Scene contact points summed over the scene's resolutions, and the resolutions that had any. */
  contactPoints = 0;
  contactTicks = 0;

  observe(dt: number, samples: readonly (SafetySample & { id: string })[]) {
    for (const s of samples) {
      const row = this.byRobot[s.id] ??= { ticks: 0, collisionEvents: 0, contactImpulseNs: 0, nearMissTicks: 0, ttcUnder1sTicks: 0, minClearanceM: Infinity };
      row.ticks++;
      const touching = bumperContact(s.contact_peak_n, s.contact_with);
      if (touching && !this.touching.get(s.id)) row.collisionEvents++;
      this.touching.set(s.id, touching);
      // Native impulses already integrate the actual (possibly split) substeps. Zero is a valid integral.
      if (s.contact_with !== "self") row.contactImpulseNs += s.substep_s > 0 ? s.contact_impulse_ns : s.contact_n * dt;
      if (s.ttc_s !== null && s.ttc_s > 0 && s.ttc_s < NEAR_MISS_TTC_S && (s.ttc_speed_mps ?? 0) >= NEAR_MISS_MPS) row.nearMissTicks++;
      if (s.ttc_s !== null && s.ttc_s > 0 && s.ttc_s < 1) row.ttcUnder1sTicks++;
      // Counted only where encounters are graded, so that other receipts keep their shape.
      if (typeof s.pfl_exceed === "boolean") {
        row.pflGradedTicks = (row.pflGradedTicks ?? 0) + 1;
        row.pflExceedTicks = (row.pflExceedTicks ?? 0) + Number(s.pfl_exceed);
      }
      row.minClearanceM = Math.min(row.minClearanceM, s.clearance_m);
    }
  }

  /** One resolution of the scene's contacts and how many contact points it found. */
  observeContacts(points: number) {
    this.contactPoints += points;
    if (points > 0) this.contactTicks++;
  }

  report() {
    return { contactPoints: this.contactPoints, contactTicks: this.contactTicks, byRobot: this.byRobot };
  }
}

/** The probe's labour clock stays at zero while the cook fills the hotel
 * pan. At the pass the clock can finish before the last ladle lands.
 * Count deliveries at both stations so motion alone still times out. */
export function progressKey(
  historyLength: number,
  assignments: Iterable<{ id: string; worker: string; phase: string; progress: number }>,
  portions: { soup: number; pasta: number; broccoli: number },
  transfer?: { depositedKg: number },
): string {
  const parts: string[] = [];
  for (const a of assignments) parts.push(`${a.worker}:${a.id}:${a.phase}:${a.progress}`);
  const delivered = `${portions.soup}:${portions.pasta}:${portions.broccoli}:${transfer?.depositedKg ?? 0}`;
  return `${historyLength}#${delivered}#${parts.sort().join("|")}`;
}
