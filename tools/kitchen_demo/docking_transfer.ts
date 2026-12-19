/** bun tools/kitchen_demo/docking_transfer.ts [--reverse-egress | --ts-egress]
 * Keep the straight 2 m calibration in docking_geometry.ts separate. The second
 * layout, seeds, horizon and comparison rules are fixed before running either. */
import {execFileSync} from 'node:child_process';
import {createHash} from 'node:crypto';
import {initKitchenWasm} from '../../web/src/kitchen/badas_edge';
import {ARCHETYPE_CATALOG} from '../../web/src/kitchen/frankensim_physics';
import {BUILTIN_COMMISSARY, CommissaryFleetController, quatFromRpy,
  type KitchenAabb, type PlanarSubstep, type TranslationLaw, type Vec3} from '../../web/src/kitchen/lie_fleet';
import {floorRectGap} from '../../web/src/kitchen/patrol_footprint';
import type {ArcCalibration, ArcScope} from '../../web/src/kitchen/arc_response';
import type {SidestepIntent} from '../../web/src/kitchen/sidestep';

const laws: TranslationLaw[] = ['log', 'body', 'half-angle'];
const bodies = ['ackermann', 'mecanum', 'quad-mammal', 'mobile-manipulator'];
const routes = ['aisle', 'pallet', 'egress', 'loaded', 'tilted', 'wet'] as const;
const scenes = ['north', 'holdout'] as const;
const clocks = [30, 60];
const horizon = 30, toleranceM = .05, side = 24;
const backend = 'rust-wasm-delassus-frob-lie';
const idle = {source: 'idle', frame_seq: 0, latency_ms: 0, speed_mps: 0, steering_rad: 0, accel_mps2: 0, collision_risk: 0};

interface Course {
  scene: typeof scenes[number];
  seed: number;
  route: typeof routes[number];
  start: Vec3;
  rpy: Vec3;
  path: Vec3[];
  yaw: number;
  fixtures: KitchenAabb[];
  load?: {kg: number; offset: Vec3};
}

// Holdout has a shorter entry, opposite turn, different aisle width, docking
// face and approach angles. The wet lane crosses the native spill in both maps.
function course(scene: Course['scene'], seed: number, route: Course['route']): Course {
  const second = scene === 'holdout', sign = second ? -1 : 1;
  const jitter = ((Math.imul(seed, 1664525) + 1013904223) >>> 0) / 2 ** 32 - .5;
  const x = second ? 15 : 12, y = second ? 14 : 10;
  const p = (u: number, v: number): Vec3 => [x + u, y + sign * v, 0];
  const box = (id: string, a: number, b: number, c: number, d: number): KitchenAabb =>
    ({id, min_m: p(a, second ? d : b), max_m: [x + c, y + sign * (second ? b : d), 1.4]});
  const start = p(second ? -1.7 : -2.2, .2 * jitter), yaw = sign * (second ? .52 : .32) + .25 * jitter;
  const common = {scene, seed, route, start, rpy: [0, 0, yaw] as Vec3, yaw: 0};
  const w = second ? .92 : 1.06;
  switch (route) {
    case 'aisle':
    case 'loaded':
      return {...common, path: [p(0, 0), p(0, second ? 2.6 : 2)], yaw: sign * Math.PI / 2,
        fixtures: [box('inner', -3, w, -w, 3), box('end', w, -1.4, w + .4, 3), box('edge', -3, -1.4, w, -w)],
        ...(route === 'loaded' ? {load: {kg: 8, offset: [.32, .23 * sign, .7] as Vec3}} : {})};
    case 'pallet':
      return {...common, start: p(-1.8, second ? .75 : .5), rpy: [0, 0, -yaw], path: [p(0, .1 * jitter)],
        fixtures: [box('pallet', w, -.6, w + 1, .6), box('rack', -.9, -1.5, 1, -1.1)]};
    case 'egress':
      return {...common, start: p(0, .08 * jitter), rpy: [0, 0, .12 * jitter], path: [p(second ? -2.6 : -2, 0)],
        fixtures: [box('bay', .94, -1, 1.3, 1), box('left', -1, .78, 1, 1.2), box('right', -1, -1.2, 1, -.78)]};
    case 'tilted':
      return {...common, rpy: [.09 * sign, -.07, 2 * yaw], path: [p(.4, .25)], fixtures: [box('island', -.6, -2, 1, -1.2)]};
    case 'wet':
      return {...common, start: [5.55, 8.7 + .5 * jitter, 0], path: [[9.5, 8.7 + .7 * sign, 0]],
        fixtures: [box('sink', 6.6 - x, sign * (8.7 - y) - 2.2, 8.2 - x, sign * (8.7 - y) - 1.6)]};
  }
}

export const manifest = scenes.flatMap(scene => (scene === 'north' ? [37, 983, 1729] : [257, 1193, 1891])
  .flatMap(seed => routes.map(route => course(scene, seed, route))));

interface Key extends Pick<Course, 'scene' | 'seed' | 'route'> {
  body: string;
  hz: number;
  law: TranslationLaw;
}
export interface Delivery extends Key {
  ticks: number;
  settled_s: number | null;
  min_clearance_m: number;
  peak_slip: number;
  peak_bumper_n: number;
  contacts: number;
  shield_ticks: number;
  longest_stall_s: number;
  reverse_m: number;
  min_mu: number;
  positive_drive_j: number;
}

function hullClearance(course: Pick<Course, 'fixtures'>, length: number, width: number, margin: number) {
  const fixtures = course.fixtures.map(({min_m: a, max_m: b}) => ({x: (a[0] + b[0]) / 2, y: (a[1] + b[1]) / 2,
    c: 1, s: 0, length: (b[0] - a[0]) / 2, width: (b[1] - a[1]) / 2}));
  return (x: number, y: number, yaw: number) => {
    const c = Math.cos(yaw), s = Math.sin(yaw);
    const dx = length * Math.abs(c) + width * Math.abs(s), dy = width * Math.abs(c) + length * Math.abs(s);
    return Math.min(Math.min(x, side - x) - dx - margin, Math.min(y, side - y) - dy - margin,
      ...fixtures.map(f => floorRectGap({x, y, c, s, length, width}, f).gap));
  };
}

function drive(fleet: CommissaryFleetController, c: Course, body: string, hz: number, law: TranslationLaw, reverseEgress: boolean): Delivery {
  fleet.reset();
  const robot = fleet.robots.find(r => r.archetype_id === body);
  if (!robot) throw new Error('Missing robot ' + body);
  for (const other of [...fleet.robots]) if (other !== robot) fleet.removeRobot(other.id);
  [robot.roll_rad, robot.pitch_rad, robot.yaw_rad] = c.rpy;
  robot.pose = {t: [...c.start], q: quatFromRpy(...c.rpy)};
  if (c.load) fleet.setPayload(robot.id, c.load.kg, c.load.offset);
  if (c.route === 'wet') fleet.toggleHazard('wet_floor', true);
  fleet.setTaskPath(robot.id, c.path, c.route, {yaw: c.yaw, toleranceM,
    reverseApproach: reverseEgress && c.route === 'egress' && (body === 'ackermann' || body === 'mobile-manipulator'),
    faceDockOnApproach: c.route === 'egress' ? 'throughout' : false});
  const spec = ARCHETYPE_CATALOG[body]!;
  const length = Math.max(spec.hull_half_len_m, .48 * spec.wheelbase_m);
  const width = Math.max(spec.hull_half_wid_m, .52 * spec.track_width_m);
  // Sample the accepted hull, including both endpoints. Bumper and slip peaks
  // also include the intermediate solver substep.
  const gap = hullClearance(c, length, width, .04);
  const clearance = () => gap(robot.pose.t[0], robot.pose.t[1], robot.yaw_rad);
  const row: Delivery = {scene: c.scene, seed: c.seed, route: c.route, body, hz, law, ticks: 0, settled_s: null,
    min_clearance_m: clearance(), peak_slip: 0, peak_bumper_n: 0, contacts: 0, shield_ticks: 0,
    longest_stall_s: 0, reverse_m: 0, min_mu: Infinity, positive_drive_j: 0};
  let stationary = 0, touching = false;
  while (row.ticks < hz * horizon) {
    const frame = fleet.step(1 / hz, idle, undefined, law);
    if (frame.engine_backend !== backend) throw new Error('Native mechanics unavailable');
    const packet = frame.robots[0]!, contact = packet.mechanics.contact;
    if (c.load && (packet.payload?.mass_kg !== c.load.kg || packet.mass_kg !== spec.mass_kg + c.load.kg ||
        packet.inertia_zz_kgm2 <= spec.inertia_zz_kgm2)) throw new Error('Missing offset load in chassis dynamics');
    const slip = contact.step_peak_slip_ratio, force = contact.bumper_force_n;
    if (slip == null || ![...robot.pose.t, ...robot.pose.q, ...robot.linear_vel_mps, ...robot.angular_vel_rps,
      ...packet.lie_control.xi_error_6d, force, slip, contact.mu_floor].every(Number.isFinite)) {
      throw new Error('Incomplete native step ' + JSON.stringify(row));
    }
    row.ticks++;
    row.min_clearance_m = Math.min(row.min_clearance_m, clearance());
    row.min_mu = Math.min(row.min_mu, contact.mu_floor);
    row.peak_slip = Math.max(row.peak_slip, slip);
    row.peak_bumper_n = Math.max(row.peak_bumper_n, force);
    if (!touching && force > 0) row.contacts++;
    touching = force > 0;
    if (packet.wm_fusion.shield_active) row.shield_ticks++;
    row.reverse_m += Math.max(0, -robot.linear_vel_mps[0]) / hz;
    // Sampled positive mechanical work per axis. Excludes regeneration, battery and idle losses.
    for (const axis of packet.mechanics.actuators) row.positive_drive_j += Math.max(0, axis.power_w) / hz;
    if (fleet.isTaskDocked(robot.id)) {
      row.settled_s = row.ticks / hz;
      break;
    }
    stationary = Math.hypot(...robot.linear_vel_mps) < .025 && Math.abs(robot.angular_vel_rps[2]) < .055 ? stationary + 1 : 0;
    row.longest_stall_s = Math.max(row.longest_stall_s, stationary / hz);
  }
  return row;
}

export async function sweep(reverseEgress = false): Promise<Delivery[]> {
  if (!(await initKitchenWasm())?.WasmKitchenPhysics) throw new Error('Native kitchen WASM required');
  const rows: Delivery[] = [];
  for (const c of manifest) {
    const fleet = new CommissaryFleetController({...BUILTIN_COMMISSARY, room_width_m: side, room_depth_m: side, static_aabbs: c.fixtures});
    if (!fleet.initializeNativeMechanics()) throw new Error('Native kitchen ABI unavailable');
    try {
      for (const body of bodies) for (const hz of clocks) for (const law of laws) rows.push(drive(fleet, c, body, hz, law, reverseEgress));
    } finally {
      fleet['wasmPhysics']?.free?.();
    }
  }
  return rows;
}

// The TS fallback resolves four substeps and drives a steering rack. Keep
// its correlated perturbations separate from the native comparison panel.
const tsBackend = 'ts-delassus-se3-fallback';
function backOut(c: Course, body: string, hz: number, law: TranslationLaw, lateralSign: number, headingSign: number) {
  const fleet = new CommissaryFleetController({...BUILTIN_COMMISSARY, room_width_m: side, room_depth_m: side,
    static_aabbs: c.fixtures}, 'patrol', undefined, false);
  if (body === 'diff-drive' && !fleet.robots.some(r => r.archetype_id === body)) {
    const slot = fleet.robots.find(r => r.archetype_id === 'mobile-manipulator');
    if (!slot) throw new Error('Missing replacement slot for diff-drive');
    fleet.setRobotArchetype(slot.id, body);
  }
  const r = fleet.robots.find(r => r.archetype_id === body);
  if (!r) throw new Error('Missing egress body ' + body);
  for (const other of [...fleet.robots]) if (other !== r) fleet.removeRobot(other.id);
  const goal = c.path[0]!;
  const start: Vec3 = [...c.start];
  if (lateralSign < 0) start[1] = 2 * goal[1] - start[1];
  const rpy: Vec3 = [...c.rpy];
  rpy[2] *= headingSign;
  [r.roll_rad, r.pitch_rad, r.yaw_rad] = rpy;
  r.pose = {t: start, q: quatFromRpy(...rpy)};
  fleet.setTaskPath(r.id, c.path, 'egress', {yaw: c.yaw, toleranceM, reverseApproach: true, faceDockOnApproach: 'throughout'});
  const s = ARCHETYPE_CATALOG[body]!;
  const width = Math.max(.16, s.hull_half_wid_m, .52 * s.track_width_m, s.collision_radius_m);
  const gap = hullClearance(c, Math.max(width, s.hull_half_len_m, .48 * s.wheelbase_m), width, .05);
  const trace: PlanarSubstep[] = [], digest = createHash('sha256');
  const distance = Math.hypot(start[0] - goal[0], start[1] - goal[1]);
  let clearance = gap(start[0], start[1], r.yaw_rad), ticks = 0, reverse = 0, contacts = 0, slip = 0, force = 0;
  let turn: PlanarSubstep | undefined;
  while (ticks < hz * horizon && !fleet.isTaskDocked(r.id)) {
    trace.length = 0;
    const frame = fleet.step(1 / hz, idle, undefined, law, trace);
    if (frame.engine_backend !== tsBackend || trace.length !== 4) throw new Error('Missing TS substeps');
    const contact = frame.robots[0]!.mechanics.contact;
    if (contact.step_peak_slip_ratio !== Math.max(...trace.map(t => t.slip)) ||
        contact.bumper_force_n !== Math.max(...trace.map(t => t.forceN))) throw new Error('Incorrect frame peak');
    for (const [index, t] of trace.entries()) {
      if (t.index !== index || t.robotId !== r.id || ![t.x, t.y, t.yaw, t.vxBody, t.requestedYawRate, t.yawRate,
        t.steering, t.contacts, t.forceN, t.slip].every(Number.isFinite)) throw new Error('Invalid TS sample');
      reverse += Math.max(0, -t.vxBody) / (4 * hz);
      contacts += t.contacts;
      force = Math.max(force, t.forceN);
      slip = Math.max(slip, t.slip);
      clearance = Math.min(clearance, gap(t.x, t.y, t.yaw));
      if (!turn || Math.abs(t.requestedYawRate) > Math.abs(turn.requestedYawRate)) turn = t;
    }
    digest.update(JSON.stringify(trace));
    ticks++;
  }
  const delta = r.yaw_rad - c.yaw;
  return {backend: tsBackend, body, scene: c.scene, seed: c.seed, hz, law, lateralSign, headingSign, ticks,
    settled_s: fleet.isTaskDocked(r.id) ? ticks / hz : null, distance_m: distance, reverse_m: reverse,
    error_m: Math.hypot(r.pose.t[0] - goal[0], r.pose.t[1] - goal[1]), yaw_error_rad: Math.atan2(Math.sin(delta), Math.cos(delta)),
    speed_mps: Math.hypot(...r.linear_vel_mps), yaw_rate_rps: r.angular_vel_rps[2], min_clearance_m: clearance,
    peak_slip: slip, peak_bumper_n: force, contacts, peak_turn: turn, trace_sha256: digest.digest('hex')};
}

export function fallbackEgress() {
  const rows = [];
  for (const c of manifest.filter(c => c.route === 'egress')) {
    for (const hz of clocks) for (const law of laws) {
      for (const y of [1, -1]) for (const a of [1, -1]) rows.push(backOut(c, 'ackermann', hz, law, y, a));
      for (const body of ['diff-drive', 'mobile-manipulator']) rows.push(backOut(c, body, hz, law, 1, 1));
    }
  }
  return rows;
}

/** The paired wheel-only experiment has its own roster. No entry of the
 * original four-body, 864-start transfer study is replaced. */
export function sideBay(scope: ArcScope, yaw: number, displacementM: number, narrow: boolean) {
  const c = Math.cos(yaw), s = Math.sin(yaw);
  const point = (x: number, y: number): Vec3 => [12 + c * x - s * y, 12 + s * x + c * y, 0];
  const goal = point(0, displacementM);
  const box = (id: string, x: number, y: number, half: number): KitchenAabb => {
    const p = point(x, y);
    return {id, min_m: [p[0] - half, p[1] - half, 0], max_m: [p[0] + half, p[1] + half, 1.4]};
  };
  const fixtures = [box('left post', 0.35, 2.1, 0.22), box('right post', 0.35, -2.1, 0.22)];
  // A post outside both dock footprints but inside the forward sweep.
  if (narrow) fixtures.push(box('intervening post', scope.body === 'ackermann' ? 0.68 : 0.57, 0, 0.048));
  const native = scope.backend === 'wasm';
  const fleet = new CommissaryFleetController({
    ...BUILTIN_COMMISSARY, room_width_m: side, room_depth_m: side, static_aabbs: fixtures,
  }, 'patrol', undefined, native);
  if (native && !fleet.initializeNativeMechanics()) throw new Error('Missing native docking mechanics');
  if (scope.body === 'diff-drive' && !fleet.robots.some(r => r.archetype_id === scope.body)) {
    const slot = fleet.robots.find(r => r.archetype_id === 'mobile-manipulator');
    if (!slot) throw new Error('No slot to install differential drive');
    fleet.setRobotArchetype(slot.id, scope.body);
  }
  const robot = fleet.robots.find(r => r.archetype_id === scope.body);
  if (!robot) throw new Error('Missing wheel chassis');
  for (const peer of [...fleet.robots]) if (peer !== robot) fleet.removeRobot(peer.id);
  robot.yaw_rad = yaw;
  robot.pose = {t: point(0, 0), q: quatFromRpy(0, 0, yaw)};
  const spec = ARCHETYPE_CATALOG[scope.body]!;
  const radius = native ? 0 : Math.max(0.16, spec.collision_radius_m);
  const gap = hullClearance({fixtures}, Math.max(radius, spec.hull_half_len_m, 0.48 * spec.wheelbase_m),
    Math.max(radius, spec.hull_half_wid_m, 0.52 * spec.track_width_m), 0.04);
  return {fleet, robot, goal, gap, fixtures, point};
}

export function sideIntent(calibration: ArcCalibration, scope: ArcScope, displacementM: number): SidestepIntent {
  return {calibration, scope, displacementM, units: 'm-rad-s', clearanceM: 0.08,
    budgetS: horizon, observedTick: 0, allowReverse: true};
}

function attemptSideBay(scope: ArcScope, yaw: number, displacementM: number, narrow: boolean, calibration?: ArcCalibration) {
  const {fleet, robot, goal, gap} = sideBay(scope, yaw, displacementM, narrow);
  const hz = scope.controlHz;
  try {
    const sidestep = calibration && sideIntent(calibration, scope, displacementM);
    fleet.setTaskPath(robot.id, [goal], 'lateral dock', {yaw, toleranceM, sidestep});
    let minGapM = gap(robot.pose.t[0], robot.pose.t[1], yaw);
    const endpointGapM = Math.min(minGapM, gap(goal[0], goal[1], yaw));
    let steps = 0, measured = 0, workJ = 0, contacts = 0, slip = 0, shieldTicks = 0;
    let settledS: number | null = null;
    let positionM = Infinity, headingRad = Infinity;
    const commands: Array<[number, number, number, number, number]> = [];
    const h = createHash('sha256');
    const trace: PlanarSubstep[] = [];
    while (steps < hz * horizon) {
      trace.length = 0;
      const frame = fleet.step(1 / hz, idle, undefined, 'log', trace);
      if (frame.engine_backend !== (scope.backend === 'wasm' ? backend : tsBackend) || trace.length !== scope.substeps) {
        throw new Error('Unexpected backend or substep count');
      }
      const packet = frame.robots[0]!;
      const status = fleet.sidestepStatus(robot.id);
      const request = fleet.lastDriveRequest(robot.id)!;
      const phase = status?.command.phase ?? -1;
      const last = commands.at(-1);
      if (last && last[2] === phase && last[3] === request.vx && last[4] === request.omega) last[1]++;
      else commands.push([steps, 1, phase, request.vx, request.omega]);
      for (const [index, p] of trace.entries()) {
        if (p.robotId !== robot.id || p.index !== index ||
            ![p.x, p.y, p.yaw, p.vxBody, p.requestedYawRate, p.yawRate, p.contacts, p.forceN, p.slip].every(Number.isFinite)) {
          throw new Error('Missing drive readback');
        }
        if (status && !status.failure &&
            (p.requestedVx !== status.command.vx || p.requestedYawRate !== status.command.omega)) {
          throw new Error('Command disconnected from wheel plant');
        }
        const substepGap = gap(p.x, p.y, p.yaw);
        minGapM = Math.min(minGapM, substepGap);
        h.update(JSON.stringify([p, substepGap]));
        slip = Math.max(slip, p.slip);
        contacts += Number(p.contacts > 0 || p.forceN > 0);
        measured++;
      }
      steps++;
      for (const motor of packet.mechanics.actuators) workJ += Math.max(0, motor.power_w) / hz;
      if (packet.wm_fusion.shield_active) shieldTicks++;
      positionM = Math.hypot(robot.pose.t[0] - goal[0], robot.pose.t[1] - goal[1]);
      const angle = robot.yaw_rad - yaw;
      headingRad = Math.abs(Math.atan2(Math.sin(angle), Math.cos(angle)));
      if (fleet.isTaskDocked(robot.id) && positionM <= toleranceM && headingRad < 0.035 &&
          Math.hypot(...robot.linear_vel_mps) < 0.025 && Math.abs(robot.angular_vel_rps[2]) < 0.055) {
        settledS = steps / hz;
        break;
      }
    }
    const status = fleet.sidestepStatus(robot.id);
    if (![minGapM, endpointGapM, workJ, positionM, headingRad].every(Number.isFinite)) throw new Error('Invalid dock metrics');
    return {body: scope.body, backend: scope.backend, hz, integrationHz: hz * scope.substeps,
      version: scope.version, yaw, displacementM, narrow, calibrated: !!calibration,
      measured, steps, chargedS: settledS ?? horizon, settledS, positionM, headingRad, workJ, contacts, slip, shieldTicks,
      minGapM, endpointGapM, durationS: status?.durationS, sweptMarginM: status?.sweptMarginM, issued: status?.issued,
      failure: status?.failure, commands, traceSha256: h.digest('hex')};
  } finally {
    fleet['wasmPhysics']?.free?.();
  }
}

export async function sweepSidesteps() {
  const {measureSignedShift, studyScope} = await import('./arc_response_study');
  const {createDryEmptyWasmPlant} = await import('./bracket_shift_study');
  const plant = await createDryEmptyWasmPlant();
  const trials = [], costs = [];
  let gained = 0, lost = 0, blockedOrdinarySuccess = 0;
  try {
    for (const engine of ['ts', 'wasm'] as const) for (const body of ['ackermann', 'diff-drive'] as const) {
      for (const hz of [30, 60] as const) {
        const scope = studyScope(body, [engine, hz, engine === 'ts' ? 4 : 2]);
        const t0 = process.cpuUsage();
        const {fitted, calibration} = measureSignedShift(plant, scope, 0.06, []);
        const elapsed = process.cpuUsage(t0);
        costs.push({body, engine, hz, probeTicks: fitted.probeTicks, verificationTicks: fitted.verificationTicks,
          probes: fitted.probeCount, calibrationS: (fitted.probeTicks + fitted.verificationTicks) / hz,
          cpuUs: elapsed.user + elapsed.system, model: fitted.key});
        for (const yaw of [0, 1.03, -2.86]) for (const d of [0.06, -0.06]) for (const narrow of [false, true]) {
          const ordinary = attemptSideBay(scope, yaw, d, narrow);
          const selected = attemptSideBay(scope, yaw, d, narrow, calibration);
          trials.push(ordinary, selected);
          if (!narrow) {
            gained += Number(ordinary.settledS === null && selected.settledS !== null);
            lost += Number(ordinary.settledS !== null && selected.settledS === null);
          } else blockedOrdinarySuccess += Number(ordinary.settledS !== null);
        }
      }
    }
  } finally {
    plant.free?.();
  }
  const candidates = trials.filter(t => t.calibrated);
  const clear = candidates.filter(t => !t.narrow && t.settledS !== null && t.settledS <= horizon &&
    t.settledS === t.durationS && t.issued === t.steps && t.shieldTicks === 0 && t.minGapM >= 0.08 && !t.failure);
  const refused = candidates.filter(t => t.narrow && t.endpointGapM > 0 && t.issued === 0 &&
    t.failure?.reason === 'clearance' && t.failure.tick === 0 && t.settledS === null && t.workJ === 0);
  const passed = clear.length === 48 && refused.length === 48 &&
    candidates.every(t => t.measured === t.steps * t.integrationHz / t.hz && !t.contacts && !t.slip);
  const hash = createHash('sha256').update(JSON.stringify({trials, costs}, (k, v) => k === 'cpuUs' ? undefined : v)).digest('hex');
  return {trials, costs, summary: {hash, passed, clearGained: gained, clearLost: lost, blockedOrdinarySuccess,
    total: trials.length, clear: clear.length, refused: refused.length}};
}

function key(k: Key) {
  return [k.body, k.scene, k.route, k.seed, k.hz, k.law].join('/');
}

function quantile(values: number[], p: number) {
  if (!values.length) return null;
  const v = values.toSorted((a, b) => a - b);
  if (p === .5 && v.length % 2 === 0) return (v[v.length / 2 - 1]! + v[v.length / 2]!) / 2;
  return v[Math.ceil(v.length * p) - 1]!;
}

export function summarize(rows: Delivery[]) {
  const index = new Map<string, Delivery>();
  for (const r of rows) {
    const id = key(r);
    if (index.has(id)) throw new Error('Duplicate delivery ' + id);
    if (!Number.isInteger(r.ticks) || r.ticks < 1 || r.ticks > horizon * r.hz ||
        (r.settled_s === null ? r.ticks !== horizon * r.hz : r.settled_s !== r.ticks / r.hz) ||
        !Number.isInteger(r.contacts) || !Number.isInteger(r.shield_ticks) ||
        r.contacts > r.ticks || r.shield_ticks > r.ticks || r.longest_stall_s > r.ticks / r.hz ||
        !Number.isFinite(r.min_clearance_m) || ![r.peak_slip, r.peak_bumper_n, r.contacts, r.shield_ticks,
          r.longest_stall_s, r.reverse_m, r.min_mu, r.positive_drive_j].every(v => Number.isFinite(v) && v >= 0)) {
      throw new Error('Invalid delivery ' + id);
    }
    index.set(id, r);
  }
  const groups = bodies.flatMap(body => laws.map(law => {
    const layouts = scenes.map(scene => {
      let attempts = 0, delivered = 0, lost = 0, gained = 0, regressions = 0, joules = 0;
      const times: number[] = [], baseline: number[] = [], deltas: number[] = [];
      for (const c of manifest) {
        if (scene !== c.scene) continue;
        for (const hz of clocks) {
          const id = key({...c, body, hz, law});
          const row = index.get(id), ref = index.get(key({...c, body, hz, law: 'log'}));
          if (!row || !ref) throw new Error('Missing delivery in ' + id);
          attempts++;
          joules += row.positive_drive_j;
          // Compare each pair, including censored attempts. An extra success
          // on one course must never cancel a lost delivery on another.
          if (row.contacts > ref.contacts || row.peak_bumper_n > ref.peak_bumper_n ||
              row.peak_slip > ref.peak_slip || row.min_clearance_m < ref.min_clearance_m ||
              row.shield_ticks > ref.shield_ticks || row.longest_stall_s > ref.longest_stall_s) regressions++;
          if (row.settled_s === null) {
            if (ref.settled_s !== null) lost++;
            continue;
          }
          delivered++;
          if (ref.settled_s === null) {
            gained++;
            continue;
          }
          times.push(row.settled_s);
          baseline.push(ref.settled_s);
          deltas.push(row.settled_s - ref.settled_s);
        }
      }
      const median_delta_s = quantile(deltas, .5), p95_s = quantile(times, .95), log_p95_s = quantile(baseline, .95);
      return {scene, attempts, delivered, censored: attempts - delivered, lost, gained, regressions,
        matched: times.length, median_delta_s, p95_s, log_p95_s, drive_j_per_delivery: delivered ? joules / delivered : null,
        passes: lost === 0 && regressions === 0 && median_delta_s !== null && median_delta_s < 0 &&
          p95_s !== null && log_p95_s !== null && p95_s <= log_p95_s};
    });
    return {body, law, layouts, eligible: law !== 'log' && layouts.every(l => l.passes)};
  }));
  if (index.size !== bodies.length * laws.length * clocks.length * manifest.length) throw new Error('Unexpected delivery');
  return groups;
}

if (import.meta.main) {
  const git = (...args: string[]) => execFileSync('git', args, {cwd: import.meta.dir, encoding: 'utf8'}).trim();
  const revision = git('rev-parse', 'HEAD');
  const changes = git('status', '--porcelain', '--', 'docking_transfer.ts', '../../web/src/kitchen',
    '../../web/src/figures', '../../web/static/kitchen/pkg');
  const reverseEgress = process.argv.includes('--reverse-egress');
  if (process.argv.includes('--sidestep')) {
    const {trials, costs, summary} = await sweepSidesteps();
    const expected = process.argv.find(arg => arg.startsWith('--expect='))?.slice(9);
    console.log(JSON.stringify({kind: 'setup', revision, changes, horizon, toleranceM, costs,
      commandColumns: ['tick', 'count', 'phase', 'vx_mps', 'omega_rps']}));
    for (const trial of trials) console.log(JSON.stringify({kind: 'sidestep', ...trial}));
    console.log(JSON.stringify({kind: 'summary', ...summary}));
    if (!summary.passed || (expected !== undefined && expected !== summary.hash)) process.exitCode = 1;
  } else if (process.argv.includes('--ts-egress')) {
    if (reverseEgress) throw new Error('Run the two backends separately');
    console.log(JSON.stringify({kind: 'setup', revision, changes, backend: tsBackend, side, horizon, clocks, toleranceM,
      manifest: manifest.filter(c => c.route === 'egress')}));
    for (const row of fallbackEgress()) console.log(JSON.stringify({kind: 'egress', ...row}));
  } else {
    const rows = await sweep(reverseEgress);
    const groups = summarize(rows);
    console.log(JSON.stringify({kind: 'setup', revision, changes, backend, side, horizon, clocks, toleranceM, manifest, reverseEgress,
      clearance: 'minimum sampled hull gap (m)', energy: 'positive actuator work including failed attempts (J)'}));
    for (const row of rows) console.log(JSON.stringify({kind: 'delivery', ...row}));
    for (const group of groups) console.log(JSON.stringify({kind: 'comparison', ...group}));
  }
}
