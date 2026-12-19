import {expect, test} from 'bun:test';
import {initKitchenWasm} from '../../web/src/kitchen/badas_edge';
import {BUILTIN_COMMISSARY, CommissaryFleetController, quatFromRpy, type Vec3} from '../../web/src/kitchen/lie_fleet';
import {fallbackEgress, manifest, sideBay, sideIntent, summarize, sweep, sweepSidesteps, type Delivery} from './docking_transfer';
import {hullTravel, sidestepGap} from '../../web/src/kitchen/sidestep';
import {measureSignedShift, studyScope} from './arc_response_study';
import {createDryEmptyWasmPlant} from './bracket_shift_study';

const idleWheel = {source: 'idle', frame_seq: 0, latency_ms: 0, speed_mps: 0, steering_rad: 0, accel_mps2: 0, collision_risk: 0};

test('a turning corner can clip an obstruction missed at both endpoint attitudes', () => {
  const scene = {width: 10, depth: 10,
    solids: [{x: 5.65, y: 5.65, length: 0.04, width: 0.04, c: 1, s: 0}]};
  const hull = (yaw: number) => ({x: 5, y: 5, c: Math.cos(yaw), s: Math.sin(yaw), length: 1, width: 0.2});
  const a = hull(0), b = hull(Math.PI / 2);
  expect(sidestepGap(a, scene)).toBeGreaterThan(0);
  expect(sidestepGap(b, scene)).toBeGreaterThan(0);
  expect(sidestepGap(hull(Math.PI / 4), scene)).toBeLessThan(0);
  expect(sidestepGap(a, scene) - hullTravel(a, b)).toBeLessThan(0);
  expect(sidestepGap({...a, x: 1.03}, scene)).toBeLessThan(0);
  expect(sidestepGap({...a, x: 1.03, length: 0.55}, scene)).toBeGreaterThan(0);
});

test('a fleet sidestep refuses stale or mixed calibration, missing clearance, a changed load and a late supervisor stop', async () => {
  const plant = await createDryEmptyWasmPlant();
  try {
    for (const body of ['ackermann', 'diff-drive'] as const) {
      const scope = studyScope(body, ['ts', 30, 4]);
      const {calibration, fitted} = measureSignedShift(plant, scope, 0.06, []);
      for (const reason of ['units', 'reverse', 'deadline', 'clock', 'scope', 'stale', 'clearance',
        'load', 'grip', 'tracking', 'context', 'shield', 'contact'] as const) {
        const {fleet, robot, goal} = sideBay(scope, 0, 0.06, false);
        const request = sideIntent(calibration, scope, 0.06);
        fleet.setTaskPath(robot.id, [goal], 'offset', {yaw: 0, toleranceM: 0.05, sidestep: request});
        for (let i = 0; i < 5; i++) fleet.step(1 / 30, idleWheel);
        expect(fleet.sidestepStatus(robot.id)?.issued).toBe(5);
        switch (reason) {
          case 'units': Object.assign(request, {units: 'mm-deg-s'}); break;
          case 'reverse': request.allowReverse = false; break;
          case 'deadline': request.budgetS = fitted.durationS - 1 / 30; break;
          case 'scope': request.scope = {...scope, version: 'old'}; break;
          case 'stale': request.observedTick--; break;
          case 'clearance': request.clearanceM /= 2; break;
          case 'load': fleet.setPayload(robot.id, 1, [0, 0.2, 0]); break;
          case 'grip': fleet.toggleHazard('wet_floor', true); break;
          case 'tracking': robot.pose.t[1] += 0.01; break;
          case 'contact': robot.mechanics.contact.bumper_force_n = 0.1; break;
          case 'context': robot.goal_pos_m[0] += 0.2; break;
        }
        fleet.step(reason === 'clock' ? 1 / 60 : 1 / 30,
          reason === 'shield' ? {...idleWheel, source: 'manual', collision_risk: 1} : idleWheel);
        expect(fleet.sidestepStatus(robot.id)?.failure).toEqual({reason, tick: 5});
        expect(fleet.lastDriveRequest(robot.id)).toEqual({vx: 0, vy: 0, omega: 0});
        expect(fleet.isTaskDocked(robot.id)).toBe(false);
        fleet.reset();
        expect(fleet.sidestepStatus(robot.id)).toBeUndefined();
      }
      const {fleet, robot, goal} = sideBay(scope, 0, 0.32, false);
      const large = measureSignedShift(plant, scope, 0.32, []);
      expect(large.fitted.durationS).toBeGreaterThan(30);
      fleet.setTaskPath(robot.id, [goal], 'too long', {yaw: 0, toleranceM: 0.05,
        sidestep: sideIntent(large.calibration, scope, 0.32)});
      fleet.step(1 / 30, idleWheel);
      expect(fleet.sidestepStatus(robot.id)).toMatchObject({issued: 0, failure: {reason: 'deadline', tick: 0}});
    }
  } finally {
    plant.free?.();
  }
}, 30_000);

test('interruption in every phase stops issued commands without snapping the pose or resurrecting a task', async () => {
  const plant = await createDryEmptyWasmPlant();
  try {
    for (const engine of ['ts', 'wasm'] as const)
    for (const body of ['ackermann', 'diff-drive'] as const) for (const hz of [30, 60] as const) {
      const scope = studyScope(body, [engine, hz, engine === 'ts' ? 4 : 2]);
      const {calibration, fitted} = measureSignedShift(plant, scope, 0.06, []);
      for (let phase = 0; phase < 9; phase++) {
        const {fleet, robot, goal} = sideBay(scope, -0.37, -0.06, false);
        try {
          fleet.setTaskPath(robot.id, [goal], 'offset', {yaw: -0.37, toleranceM: 0.05, sidestep: sideIntent(calibration, scope, -0.06)});
          const ticks = fitted.negative.findIndex(c => c.phase === phase) +
            Math.floor(fitted.negative.filter(c => c.phase === phase).length / 2);
          for (let i = 0; i < ticks; i++) fleet.step(1 / hz, idleWheel);
          expect(fleet.sidestepStatus(robot.id)?.command.phase).toBe(phase);
          const position: Vec3 = [...robot.pose.t];
          fleet.stopSidestep(robot.id);
          expect(robot.pose.t).toEqual(position);
          let peakTravel = 0;
          for (let i = 0; i < 3 * hz; i++) {
            fleet.step(1 / hz, idleWheel);
            peakTravel = Math.max(peakTravel, Math.hypot(robot.pose.t[0] - position[0], robot.pose.t[1] - position[1]));
            const command = fleet.lastDriveRequest(robot.id)!;
            const contact = robot.mechanics.contact;
            if (command.vx || command.vy || command.omega || contact.bumper_force_n ||
                contact.step_peak_slip_ratio !== 0 || contact.slip_ratio !== 0) {
              throw new Error('stale command, slip or contact after stop ' + JSON.stringify({engine, body, hz, phase, i, command, contact}));
            }
          }
          expect(peakTravel).toBeLessThan(0.05);
          expect(Math.hypot(...robot.linear_vel_mps, robot.angular_vel_rps[2])).toBeLessThan(1e-8);
          expect(fleet.isTaskDocked(robot.id)).toBe(false);
          expect(fleet.sidestepStatus(robot.id)).toMatchObject({issued: ticks, failure: {reason: 'interrupted', tick: ticks}});
          fleet.setTaskPath(robot.id, [goal], 'new task', {yaw: -0.37, toleranceM: 0.05});
          expect(fleet.sidestepStatus(robot.id)).toBeUndefined();
          fleet.step(1 / hz, idleWheel);
          expect(fleet.lastDriveRequest(robot.id)).toEqual({vx: 0, vy: 0, omega: 0});
        } finally {
          fleet['wasmPhysics']?.free?.();
        }
      }
    }
  } finally {
    plant.free?.();
  }
}, 60_000);

test('measured shifts dock on both clocks and both plants, rejecting intervening posts before launch', async () => {
  const {trials, costs, summary} = await sweepSidesteps();
  expect(summary).toMatchObject({passed: true, total: 192, clear: 48, refused: 48});
  expect(summary.clearGained).toBeGreaterThan(0);
  expect(summary.clearLost).toBe(0);
  expect(summary.blockedOrdinarySuccess).toBeGreaterThan(0);
  expect(costs).toHaveLength(8);
  for (const cost of costs) {
    expect(cost.probes).toBeGreaterThan(2);
    expect(cost.verificationTicks).toBeGreaterThan(0);
    expect(cost.calibrationS).toBeGreaterThan(0);
    const rows = trials.filter(t => t.body === cost.body && t.backend === cost.engine && t.hz === cost.hz);
    expect(rows).toHaveLength(24);
    for (const d of [0.06, -0.06]) {
      const measured = rows.filter(t => t.calibrated && t.displacementM === d);
      expect(measured).toHaveLength(6);
      for (const row of measured) {
        expect(row.contacts).toBe(0);
        expect(row.slip).toBe(0);
        expect(row.endpointGapM).toBeGreaterThan(0);
        expect(row.measured).toBe(row.steps * row.integrationHz / cost.hz);
        if (row.narrow) {
          expect(row.issued).toBe(0);
          expect(row.chargedS).toBe(30);
          expect(row.failure).toEqual({reason: 'clearance', tick: 0});
          expect(row.settledS).toBeNull();
        } else {
          expect(row.settledS).toBe(23.5);
          expect(row.headingRad).toBeLessThan(0.035);
          expect(row.positionM).toBeLessThan(0.05);
          expect(row.sweptMarginM!).toBeGreaterThan(0);
          expect(row.workJ).toBeGreaterThan(0);
          expect(new Set(row.commands.map(c => c[2])).size).toBe(9);
          expect(row.shieldTicks).toBe(0);
        }
      }
    }
  }
}, 60_000);

test('a moved peer or changed fixture revokes a clear swept route on the same tick', async () => {
  const plant = await createDryEmptyWasmPlant();
  try {
    const scope = studyScope('ackermann', ['ts', 30, 4]);
    const {calibration} = measureSignedShift(plant, scope, 0.06, []);
    for (const change of ['peer', 'fixture', 'slip', 'shield', 'velocity', 'tilt', 'steering',
      'surface', 'instantaneous', 'peer-load'] as const) {
      const {fleet, robot, goal, fixtures, point} = sideBay(scope, 0, 0.06, false);
      const peerId = fleet.addRobot('diff-drive', 'passing-peer', {position: point(4, 0), yaw: 0});
      const peer = fleet.robots.find(r => r.id === peerId)!;
      fleet.setTaskPath(peerId, [peer.pose.t], 'hold', {yaw: 0, toleranceM: 0.05});
      fleet.setTaskPath(robot.id, [goal], 'offset', {yaw: 0, toleranceM: 0.05, sidestep: sideIntent(calibration, scope, 0.06)});
      for (let i = 0; i < 116; i++) fleet.step(1 / 30, idleWheel);
      expect(fleet.lastDriveRequest(robot.id)!.vx).toBeGreaterThan(0);
      if (change === 'peer') {
        peer.pose.t = point(0.98, 0);
        peer.linear_vel_mps[0] = -0.1;
      } else if (change === 'fixture') {
        fixtures.push({id: 'closing bay', min_m: point(0.86, -0.12), max_m: [12.91, 12.2, 1]});
      } else if (change === 'slip') robot.mechanics.contact.step_peak_slip_ratio = 0.001;
      else if (change === 'velocity') robot.linear_vel_mps[0] *= -1;
      else if (change === 'tilt') robot.pitch_rad += 0.02;
      else if (change === 'steering') robot.joints.steer_rad *= -1;
      else if (change === 'surface') robot.mechanics.contact.mu_floor -= 0.1;
      else if (change === 'instantaneous') robot.mechanics.contact.slip_ratio = 0.001;
      else if (change === 'peer-load') fleet.setPayload(peer.id, 2, [-0.4, 0.1, 0]);
      else fleet.setMotionAcceptance(() => new Map([[robot.id, 0]]));
      fleet.step(1 / 30, idleWheel);
      const reason = ['slip', 'surface', 'instantaneous'].includes(change) ? 'grip' :
        ['velocity', 'tilt', 'steering'].includes(change) ? 'tracking' :
        change === 'peer-load' ? 'load' : change === 'shield' ? 'shield' : 'clearance';
      expect(fleet.sidestepStatus(robot.id)?.failure).toEqual({reason, tick: 116});
      if (change !== 'shield') expect(fleet.lastDriveRequest(robot.id)).toEqual({vx: 0, vy: 0, omega: 0});
      fleet.step(1 / 30, idleWheel);
      expect(fleet.lastDriveRequest(robot.id)).toEqual({vx: 0, vy: 0, omega: 0});
      expect(fleet.isTaskDocked(robot.id)).toBe(false);
    }
  } finally {
    plant.free?.();
  }
}, 30_000);

// Constructed times isolate denominator and veto logic from the E2E run below.
function paired(): Delivery[] {
  const rows: Delivery[] = [];
  for (const {scene, seed, route} of manifest) {
    for (const body of ['ackermann', 'mecanum', 'quad-mammal', 'mobile-manipulator']) {
      for (const hz of [30, 60]) for (const law of ['log', 'body', 'half-angle'] as const) {
        const seconds = law === 'log' ? 6 : 5;
        rows.push({scene, route, seed, body, hz, law, ticks: hz * seconds, settled_s: seconds,
          min_clearance_m: .1, peak_slip: .2, peak_bumper_n: 0, contacts: 0, shield_ticks: 0,
          longest_stall_s: 0, reverse_m: 0, min_mu: .7, positive_drive_j: 10});
      }
    }
  }
  return rows;
}

function censor(row: Delivery) {
  row.ticks = row.hz * 30;
  row.settled_s = null;
}

const candidate = (rows: Delivery[]) => summarize(rows).find(g => g.body === 'ackermann' && g.law === 'body')!;

test('each law needs all 72 specified deliveries per body, with truthful timeouts', () => {
  const rows = paired();
  expect(rows).toHaveLength(864);
  expect(candidate(rows).eligible).toBe(true);
  expect(() => summarize([...rows, rows[0]!])).toThrow('Duplicate');
  expect(() => summarize(rows.slice(1))).toThrow('Missing');
  expect(() => summarize([{...rows[0]!, settled_s: null}, ...rows.slice(1)])).toThrow('Invalid');
  expect(() => summarize([{...rows[0]!, peak_slip: NaN}, ...rows.slice(1)])).toThrow('Invalid');
  rows.forEach(censor);
  const group = candidate(rows);
  expect(group.eligible).toBe(false);
  expect(group.layouts[0]).toMatchObject({matched: 0, censored: 36, p95_s: null, drive_j_per_delivery: null});
});

test('a gain cannot cancel a loss or erase work on a failed attempt', () => {
  const rows = paired();
  censor(rows[1]!);
  censor(rows[3]!);
  const group = candidate(rows);
  expect(group.layouts[0]).toMatchObject({lost: 1, gained: 1, matched: 34, delivered: 35, median_delta_s: -1});
  expect(group.layouts[0]!.drive_j_per_delivery).toBeCloseTo(360 / 35);
  expect(group.eligible).toBe(false);
});

test('a holdout safety regression, tied median or worse matched tail vetoes promotion', () => {
  for (const mode of ['safety', 'tie', 'tail']) {
    const rows = paired();
    const holdout = rows.filter(r => r.body === 'ackermann' && r.law === 'body' && r.scene === 'holdout');
    if (mode === 'safety') holdout[0]!.min_clearance_m -= .01;
    else for (const r of holdout.slice(0, mode === 'tail' ? 2 : 36)) {
      r.settled_s = mode === 'tail' ? 7 : 6;
      r.ticks = r.hz * r.settled_s;
    }
    const group = candidate(rows);
    expect(group.layouts.map(l => l.passes)).toEqual([true, false]);
    expect(group.eligible).toBe(false);
  }
});

test('native fleet exercises each transfer condition at both clocks and keeps all outcomes', async () => {
  const rows = await sweep();
  expect(rows).toHaveLength(864);
  const groups = summarize(rows);
  expect(groups).toHaveLength(12);
  for (const group of groups) for (const l of group.layouts) {
    expect(l.attempts).toBe(36);
    expect(l.delivered + l.censored).toBe(l.attempts);
    expect(l.matched).toBeGreaterThan(0);
    expect(l.drive_j_per_delivery).toBeGreaterThan(0);
    if (l.lost || l.regressions) expect(group.eligible).toBe(false);
  }
  for (const c of manifest) {
    const trials = rows.filter(r => r.seed === c.seed && r.route === c.route);
    expect(trials).toHaveLength(24);
    if (c.route === 'wet') expect(trials.every(r => r.min_mu < .2)).toBe(true);
    if (c.route === 'egress') expect(trials.some(r => r.reverse_m > 1)).toBe(true);
    if (c.route === 'tilted') expect(Math.abs(c.rpy[0] * c.rpy[1])).toBeGreaterThan(0);
    if (c.route === 'loaded') {
      expect(Math.abs(c.load!.offset[1])).toBeGreaterThan(0);
      expect(trials.some(r => r.settled_s !== null)).toBe(true);
    }
  }
  expect(rows.some(r => r.shield_ticks > 0)).toBe(true);
  expect(rows.some(r => r.contacts > 0)).toBe(true);
  expect(rows.some(r => r.law !== 'log' && r.ticks !== rows.find(b => b.seed === r.seed && b.route === r.route &&
    b.body === r.body && b.hz === r.hz && b.law === 'log')!.ticks)).toBe(true);
  const reverse = await sweep(true);
  expect(reverse).toHaveLength(rows.length);
  let exits = 0;
  for (const [i, original] of rows.entries()) {
    const backed = reverse[i]!;
    if (original.route !== 'egress' || !['ackermann', 'mobile-manipulator'].includes(original.body)) {
      expect(backed).toEqual(original);
      continue;
    }
    exits++;
    expect(backed.settled_s).not.toBeNull();
    expect(backed.reverse_m).toBeGreaterThan(1.9);
    expect(backed.contacts).toBe(0);
    expect(backed.min_clearance_m).toBeGreaterThan(0);
  }
  expect(exits).toBe(72);
}, 60_000);

test('TS fallback settles every reverse approach with clearance and the requested heading', () => {
  const rows = fallbackEgress();
  const keys = rows.map(r => [r.body, r.scene, r.seed, r.hz, r.law, r.lateralSign, r.headingSign].join('/'));
  expect(new Set(keys).size).toBe(216);
  expect(rows).toHaveLength(216);
  for (const body of ['ackermann', 'diff-drive', 'mobile-manipulator']) {
    const trials = rows.filter(r => r.body === body);
    expect(trials).toHaveLength(body === 'ackermann' ? 144 : 36);
    expect(trials.filter(r => r.lateralSign === 1 && r.headingSign === 1)).toHaveLength(36);
  }
  for (const r of rows) {
    expect(r.backend).toBe('ts-delassus-se3-fallback');
    expect(r.settled_s).not.toBeNull();
    expect(r.ticks).toBeGreaterThan(0);
    expect(r.ticks).toBeLessThanOrEqual(30 * r.hz);
    expect(r.reverse_m).toBeGreaterThan(r.distance_m - .10);
    expect(r.error_m).toBeLessThanOrEqual(.05);
    // Ackermann is exempt from the controller's own dock heading check.
    expect(Math.abs(r.yaw_error_rad)).toBeLessThan(.035);
    expect(r.speed_mps).toBeLessThan(.025);
    expect(Math.abs(r.yaw_rate_rps)).toBeLessThan(.055);
    expect(r.min_clearance_m).toBeGreaterThan(0);
    expect(r.peak_slip).toBe(0);
    expect(r.contacts).toBe(0);
    expect(r.peak_bumper_n).toBe(0);
  }
}, 60_000);

test('explicit reverse mirrors steering, backs to new rear goals and resets on a forward path', async () => {
  if (!(await initKitchenWasm())?.WasmKitchenPhysics) throw new Error('Native mechanics required');
  const fleet = new CommissaryFleetController({...BUILTIN_COMMISSARY, room_width_m: 24, room_depth_m: 24, static_aabbs: []});
  if (!fleet.initializeNativeMechanics()) throw new Error('Native ABI unavailable');
  const idle = {source: 'idle', frame_seq: 0, latency_ms: 0, speed_mps: 0, steering_rad: 0, accel_mps2: 0, collision_risk: 0};
  try {
    const omni = fleet.robots.find(r => r.archetype_id === 'mecanum')!;
    const oldPath = omni.active_path;
    expect(() => fleet.setTaskPath(omni.id, [[8, 8, 0]], 'Unsupported', {reverseApproach: true, toleranceM: .05}))
      .toThrow('reverse approach requires');
    expect(omni.active_path).toBe(oldPath);
    for (const body of ['mobile-manipulator', 'ackermann']) {
      const steer: number[] = [];
      for (const sign of [-1, 1]) {
        fleet.reset();
        const robot = fleet.robots.find(r => r.archetype_id === body)!;
        for (const peer of [...fleet.robots]) if (peer !== robot) fleet.removeRobot(peer.id);
        robot.pose = {t: [12, 12, 0], q: quatFromRpy(0, 0, 0)};
        robot.yaw_rad = 0;
        const goal: Vec3 = [10.45, 12 + sign * .12, 0];
        fleet.setTaskPath(robot.id, [[13, 12, 0], goal], 'Forward then back', {reverseApproach: true, toleranceM: .04});
        expect(robot.task?.reverseWaypoint).toBe(1);
        fleet.setTaskPath(robot.id, [goal], 'Rear mark', {reverseApproach: true, toleranceM: .04});
        let reverse = 0;
        for (let i = 0; i < 600 && !fleet.isTaskDocked(robot.id); i++) {
          const frame = fleet.step(1 / 30, idle);
          expect(frame.engine_backend).toBe('rust-wasm-delassus-frob-lie');
          expect(frame.robots[0]!.mechanics.contact.bumper_force_n).toBe(0);
          reverse += Math.max(0, -robot.linear_vel_mps[0]) / 30;
          if (i === 12) steer.push(robot.angular_vel_rps[2]);
        }
        expect(fleet.isTaskDocked(robot.id)).toBe(true);
        expect(reverse).toBeGreaterThan(1.45);
        fleet.setTaskPath(robot.id, [[12, 12, 0]], 'Return', {toleranceM: .04});
        for (let i = 0; i < 15; i++) fleet.step(1 / 30, idle);
        expect(robot.linear_vel_mps[0]).toBeGreaterThan(0);
      }
      expect(steer).toHaveLength(2);
      expect(steer[0]!).toBeGreaterThan(0);
      expect(steer[1]!).toBeCloseTo(-steer[0]!, 8);
    }
  } finally {
    fleet['wasmPhysics']?.free?.();
  }
});
