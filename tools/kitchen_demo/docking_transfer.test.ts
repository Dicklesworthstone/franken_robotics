import {expect, test} from 'bun:test';
import {manifest, summarize, sweep, type Delivery} from './docking_transfer';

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
}, 60_000);
