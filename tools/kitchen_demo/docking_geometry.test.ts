import {expect, test} from 'bun:test';
import {quatFromRpy, trackingError, type Se3Pose, type Vec3} from '../../web/src/kitchen/lie_fleet';
import {summarize, sweep} from './docking_geometry';

function close(v: Vec3, expected: Vec3) {
  for (const [axis, x] of expected.entries()) expect(v[axis]!).toBeCloseTo(x, 11);
}

test('all laws agree at identity and on straight motion', () => {
  for (const t of [[0, 0, 0], [2, 0, 0]] satisfies Vec3[]) {
    for (const law of ['log', 'body', 'half-angle'] as const) {
      const error = trackingError({t, q: quatFromRpy(0, 0, 0)}, law);
      close(error.position, t);
      close(error.twist.angular, [0, 0, 0]);
    }
  }
});

test('mirrored and near-cut rotations keep the log scale and telemetry distinct from the command', () => {
  for (const yaw of [-Math.PI + 1e-8, -Math.PI / 2, Math.PI / 2, Math.PI - 1e-8]) {
    const g: Se3Pose = {t: [2, 0, 0], q: quatFromRpy(0, 0, yaw)};
    const log = trackingError(g);
    close(log.position, [yaw / Math.tan(yaw / 2), -yaw, 0]);
    close(log.twist.angular, [0, 0, yaw]);
    expect(log).toEqual(trackingError(g, 'log'));
    const body = trackingError(g, 'body'), half = trackingError(g, 'half-angle');
    close(body.position, g.t);
    close(half.position, [2 * Math.cos(yaw / 2), -2 * Math.sin(yaw / 2), 0]);
    expect(body.twist).toEqual(log.twist);
    expect(half.twist).toEqual(log.twist);
    expect(half.chart).toBe(log.chart);
  }
});

test('tilted approach couples lateral translation and height only in the full log', () => {
  const g: Se3Pose = {t: [0, 2, 0], q: quatFromRpy(Math.PI / 2, 0, 0)};
  close(trackingError(g).position, [0, Math.PI / 2, -Math.PI / 2]);
  close(trackingError(g, 'half-angle').position, g.t);
  close(trackingError(g, 'body').position, g.t);
});

test('native docking replay pairs all starts, preserves failures and detects a disconnected law', async () => {
  const rows = await sweep();
  expect(rows.length).toBe(864);
  const groups = summarize(rows);
  expect(groups).toHaveLength(12);
  for (const group of groups) {
    expect(group.attempts).toBe(72);
    expect(group.docked + group.timeouts).toBe(72);
    expect(group.docked).toBeGreaterThan(0);
    expect(group.trials_with_bumper_force).toBe(0);
  }
  // At 90° the tug saturates and the log and half-angle paths coincide.
  // Distinguish every pair of laws over the sweep, allowing local ties.
  const tug = rows.filter(r => r.body === 'ackermann');
  for (const [a, b] of [['log', 'half-angle'], ['log', 'body'], ['body', 'half-angle']] as const) {
    const other = new Map(tug.filter(r => r.law === b).map(r => [r.heading_deg, r.peak_lateral_m]));
    const differences = tug.filter(r => r.law === a).map(r => Math.abs(r.peak_lateral_m - other.get(r.heading_deg)!));
    expect(Math.max(...differences)).toBeGreaterThan(.01);
  }
  expect(await sweep()).toEqual(rows);

  expect(() => summarize(rows.slice(1))).toThrow('Missing trial');
  expect(() => summarize([...rows, rows[0]!])).toThrow('Duplicate trial');
  expect(() => summarize([{...rows[0]!, peak_lateral_m: NaN}, ...rows.slice(1)])).toThrow('Invalid trial');
  const censored = rows.map(r => r.body === 'mecanum' && r.law === 'log' ? {...r, docked: false, ticks: 900} : r);
  const summary = summarize(censored);
  expect(summary.find(g => g.body === 'mecanum' && g.law === 'log')).toMatchObject({
    timeouts: 72, docked: 0, mean_docked_s: null, p95_docked_s: null,
  });
  expect(summary.find(g => g.body === 'mecanum' && g.law === 'body')).toMatchObject({
    paired_docked: 0, mean_paired_delta_vs_log_s: null,
  });
}, 30_000);
