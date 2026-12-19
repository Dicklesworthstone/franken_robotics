/** A single explicitly requested, measured wheel maneuver in the fleet.
 * A rejected run keeps commanding a stop until its task is replaced. */
import {ArcCalibration, arcScopeKey, type ArcCommand, type ArcScope, type ArcState} from './arc_response';
import {vehicleGeometryFromArchetype, wrapAngleRad, type BracketPose2D} from './bracket_shift';
import {ARCHETYPE_CATALOG, surfaceFrictionAt} from './frankensim_physics';
import {floorRectGap, type FloorRect} from './patrol_footprint';

export interface SidestepIntent {
  units: 'm-rad-s';
  calibration: ArcCalibration;
  scope: ArcScope;
  displacementM: number;
  budgetS: number;
  clearanceM: number;
  observedTick: number;
  allowReverse: boolean;
}

export interface SweepScene {
  width: number;
  depth: number;
  solids: FloorRect[];
}

type WheelState = Pick<ArcState, 'x' | 'y' | 'yawRad' | 'vx' | 'vy' | 'omega' | 'pitch' | 'roll' | 'heave' | 'steer'>;

export interface SidestepFrame extends WheelState {
  tick: number;
  timeS: number;
  dt: number;
  body: string;
  backend: ArcScope['backend'];
  goal: BracketPose2D;
  eligibleTask: boolean;
  blocked: boolean;
  wet: boolean;
  loaded: boolean;
  rollRate: number;
  pitchRate: number;
  grip: number;
  slip: number;
  bumper: number;
  scene: SweepScene;
}

export type SidestepReason = 'scope' | 'reverse' | 'units' | 'clock' | 'deadline' | 'load' | 'grip' | 'context'
  | 'stale' | 'clearance' | 'tracking' | 'contact' | 'shield' | 'unsettled' | 'interrupted';

const stop: ArcCommand = Object.freeze({phase: -1, vx: 0, omega: 0});

/** Include the room's 40 mm inner walls. This is the same oriented
 * rectangle distance used by the fleet's physical clearance check. */
export function sidestepGap(r: FloorRect, scene: SweepScene): number {
  const dx = Math.abs(r.c) * r.length + Math.abs(r.s) * r.width;
  const dy = Math.abs(r.s) * r.length + Math.abs(r.c) * r.width;
  let gap = Math.min(r.x - dx, scene.width - r.x - dx, r.y - dy, scene.depth - r.y - dy) - 0.04;
  for (const other of scene.solids) {
    if (!(other.length >= 0 && other.width >= 0 && Math.abs(Math.hypot(other.c, other.s) - 1) < 1e-8)) return -Infinity;
    gap = Math.min(gap, floorRectGap(r, other).gap);
  }
  return gap;
}

/** Maximum displacement of any hull point along a translated and
 * rotated segment. This includes a corner extremum between samples. */
export function hullTravel(a: FloorRect, b: FloorRect) {
  const angle = Math.abs(Math.atan2(a.c * b.s - a.s * b.c, a.c * b.c + a.s * b.s));
  return Math.hypot(a.x - b.x, a.y - b.y) + Math.hypot(a.length, a.width) * angle;
}

function dryAt(rect: FloorRect): boolean {
  // Include the complete frost apron, even if its centre misses the wheelbase.
  return floorRectGap(rect, {x: 4.425, y: 6.7, c: 1, s: 0, length: 0.625, width: 1.8}).gap > 0 &&
    surfaceFrictionAt(rect.x, rect.y, false) === 0.78;
}

interface Reference {
  hull: FloorRect;
  state: Readonly<ArcState>;
}

export class SidestepRun {
  private readonly key: string | null;
  private readonly clearance: number;
  private readonly duration: number;
  private readonly budget: number;
  private readonly displacement: number;
  private readonly requestedTick: number;
  private readonly calibration: ArcCalibration;
  private readonly path: Reference[] = [];
  private player?: ReturnType<ArcCalibration['playback']>;
  private lastScene = '';
  private issued = 0;
  private sampled = 0;
  private minGap = Infinity;
  private sweepGap = Infinity;
  private last: ArcCommand = stop;
  private failure: {reason: SidestepReason; tick: number} | null = null;
  private finished = false;

  constructor(private readonly intent: SidestepIntent, private readonly start: BracketPose2D, private readonly startS: number) {
    const {scope, clearanceM, budgetS, displacementM, observedTick, calibration} = intent;
    this.key = arcScopeKey(scope);
    this.clearance = clearanceM;
    this.budget = budgetS;
    this.displacement = displacementM;
    this.requestedTick = observedTick;
    this.calibration = calibration;
    const entry = this.key && calibration instanceof ArcCalibration && calibration.current(scope, Math.abs(displacementM));
    this.duration = entry ? entry.durationS : Infinity;
    if (!entry || !displacementM) return;
    const route = entry.paths[displacementM > 0 ? 1 : -1];
    if (!route || route.length !== entry.positive.length * scope.substeps) return;
    const hull = vehicleGeometryFromArchetype(scope.body);
    // The TS contact solver places overlapping circles along the chassis.
    // For a short differential base one such circle can exceed both extents.
    const radius = scope.backend === 'ts' ? Math.max(0.16, ARCHETYPE_CATALOG[scope.body]!.collision_radius_m) : 0;
    const length = Math.max(hull.hullHalfLengthM, radius), width = Math.max(hull.hullHalfWidthM, radius);
    const c = Math.cos(start.yawRad), s = Math.sin(start.yawRad);
    this.path.push({hull: {x: start.x, y: start.y, c, s, length, width}, state: {
      ...start, vx: 0, vy: 0, omega: 0, steer: scope.backend === 'ts' ? 0 : null,
      pitch: 0, roll: 0, heave: 0, pitchRate: 0, rollRate: 0, heaveRate: 0,
    }});
    for (const p of route) {
      const yaw = p.yawRad + start.yawRad;
      this.path.push({
        hull: {x: start.x + p.x * c - p.y * s, y: start.y + p.x * s + p.y * c,
          c: Math.cos(yaw), s: Math.sin(yaw), length, width},
        state: p,
      });
    }
    this.player = calibration.playback(scope, displacementM);
  }

  status() {
    return {issued: this.issued, substeps: this.sampled, command: this.last, durationS: this.duration,
      minGapM: this.minGap, sweptMarginM: this.sweepGap, complete: this.finished,
      failure: this.failure && {...this.failure}, model: this.key};
  }

  interrupt(reason: SidestepReason, tick: number) {
    this.failure ??= {reason, tick};
    this.last = stop;
    this.finished = false;
    return stop;
  }

  private inspect(scene: SweepScene): SidestepReason | null {
    const revision = JSON.stringify(scene);
    if (revision === this.lastScene) return null;
    this.lastScene = revision;
    for (let i = this.sampled; i < this.path.length; i++) {
      const {hull, state} = this.path[i]!;
      if (!dryAt(hull)) return 'grip';
      const next = this.path[i + 1] ?? this.path[i]!;
      // Reserve a half-second of current corner speed for coasting to
      // rest (the dry TS velocity loop has a 1/4.8 s time constant).
      const brake = 0.5 * (Math.max(Math.hypot(state.vx, state.vy), Math.hypot(next.state.vx, next.state.vy)) +
        Math.max(Math.abs(state.omega), Math.abs(next.state.omega)) * Math.hypot(hull.length, hull.width));
      const margin = sidestepGap(hull, scene) - this.clearance - hullTravel(hull, next.hull) - brake;
      this.sweepGap = Math.min(this.sweepGap, margin);
      if (!Number.isFinite(margin) || margin <= 0) return 'clearance';
    }
    return null;
  }

  private tracked(p: WheelState) {
    const expected = this.path[this.sampled];
    if (!expected) return false;
    const {hull: r, state: a} = expected;
    return Math.hypot(p.x - r.x, p.y - r.y) <= 0.002 &&
      Math.abs(wrapAngleRad(p.yawRad - Math.atan2(r.s, r.c))) <= 0.002 &&
      Math.hypot(p.vx - a.vx, p.vy - a.vy, p.omega - a.omega) < 0.005 &&
      Math.hypot(p.roll - a.roll, p.pitch - a.pitch, p.heave - a.heave) < 0.002 &&
      (a.steer === null ? p.steer === null : p.steer !== null && Math.abs(p.steer - a.steer) < 0.002);
  }

  next(f: SidestepFrame): ArcCommand {
    if (this.failure || this.finished) return stop;
    const reject = (reason: SidestepReason) => this.interrupt(reason, f.tick);
    const {intent} = this, s = intent.scope;
    if (intent.units !== 'm-rad-s') return reject('units');
    if (intent.allowReverse !== true || s?.allowReverse !== true) return reject('reverse');
    if (f.loaded) return reject('load');
    if (!this.player || !this.key || this.key !== arcScopeKey(s) || this.calibration !== intent.calibration ||
        s.body !== f.body || s.backend !== f.backend || intent.displacementM !== this.displacement) return reject('scope');
    if (Math.abs(f.dt * s.controlHz - 1) > 1e-10 || !Number.isFinite(f.dt) ||
        (s.backend === 'ts' ? s.substeps !== 4 : s.substeps !== 2)) return reject('clock');
    if (f.tick !== this.requestedTick + this.issued || intent.observedTick !== this.requestedTick ||
        this.issued * s.substeps !== this.sampled || !Number.isFinite(f.timeS) ||
        Math.abs(f.timeS - this.startS - this.issued / s.controlHz) > 1e-7) return reject('stale');
    if (intent.budgetS !== this.budget || !Number.isFinite(this.budget) ||
        this.duration > this.budget || (this.issued + 1) / s.controlHz > this.budget) return reject('deadline');
    if (intent.clearanceM !== this.clearance || !Number.isFinite(this.clearance) || this.clearance < 0.04) return reject('clearance');
    const goal = this.path.at(-1)!.hull;
    if (!f.eligibleTask || !(Math.hypot(goal.x - f.goal.x, goal.y - f.goal.y) < 0.001) ||
        !(Math.abs(wrapAngleRad(this.start.yawRad - f.goal.yawRad)) < 0.001)) return reject('context');
    if (f.slip !== 0 || f.wet || !(Math.abs(f.grip - s.friction) <= 1e-10)) return reject('grip');
    if (f.bumper !== 0) return reject('contact');
    if (!this.issued && !(Math.hypot(f.vx, f.vy, f.omega, f.roll, f.pitch, f.heave,
        f.rollRate, f.pitchRate, f.steer ?? 0) < 1e-8)) return reject('unsettled');
    if (!this.tracked(f)) return reject('tracking');
    // Native suspension rates live in the plant. Only the TS controller
    // reads its public rates back as inputs to the next integration step.
    const expected = this.path[this.sampled]!.state;
    if (s.backend === 'ts' && !(Math.hypot(f.rollRate - expected.rollRate,
        f.pitchRate - expected.pitchRate) < 0.005)) return reject('tracking');
    const unsafe = this.inspect(f.scene);
    if (unsafe) return reject(unsafe);
    if (f.blocked) return reject('shield');
    this.last = this.player.next(s, f.slip, false);
    if (this.player.aborted() || this.last.phase < 0) return reject('stale');
    this.issued++;
    return this.last;
  }

  /** Called at the native or TS integration rate before the next command. */
  observe(tick: number, p: WheelState, grip: number, slip: number, impact: number, scene: SweepScene) {
    if (this.failure || this.finished) return;
    this.sampled++;
    const speed = Math.hypot(p.vx, p.vy);
    const hull = this.path[0]!.hull;
    const gap = sidestepGap({...hull, x: p.x, y: p.y, c: Math.cos(p.yawRad), s: Math.sin(p.yawRad)}, scene);
    this.minGap = Math.min(gap, this.minGap);
    if (slip !== 0 || !(Math.abs(grip - this.intent.scope.friction) <= 1e-10)) this.interrupt('grip', tick);
    else if (impact !== 0) this.interrupt('contact', tick);
    else if (!(gap >= this.clearance)) this.interrupt('clearance', tick);
    else if (!this.tracked(p)) this.interrupt('tracking', tick);
    else if (this.sampled === this.path.length - 1 && this.player?.complete()) {
      if (Math.hypot(speed, p.omega) >= 1e-8) this.interrupt('unsettled', tick);
      else this.finished = true;
    }
  }
}
