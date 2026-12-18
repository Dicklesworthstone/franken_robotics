import {expect, test} from 'bun:test';
import {initKitchenWasm} from '../../web/src/kitchen/badas_edge';
import {BUILTIN_COMMISSARY, CommissaryFleetController, quatFromRpy, type Vec3} from '../../web/src/kitchen/lie_fleet';
import {fallbackEgress, manifest, summarize, sweep, type Delivery} from './docking_transfer';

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
