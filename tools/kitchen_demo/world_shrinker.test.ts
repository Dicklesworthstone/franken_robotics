import {expect, test} from 'bun:test';
import {spawnSync} from 'node:child_process';
import {mkdtempSync, readFileSync, writeFileSync} from 'node:fs';
import {join} from 'node:path';
import {BUILTIN_COMMISSARY} from '../../web/src/kitchen/lie_fleet';
import {ARCHETYPE_CATALOG} from '../../web/src/kitchen/frankensim_physics';
import {gapToBox} from '../../web/src/kitchen/safety_labels';
import {
  NonDeterministicPredicateError, ReplayBudgetError, attributeCausalBlame, canonicalJson,
  createHindsightLog, parseHindsightLog, replayHindsight, shrinkScenario,
  type PredicateFn, type ShrinkableScenario,
} from './world_shrinker';

const verdict = (reproduced: boolean, failureSignature = 'arm/rack') =>
  ({reproduced, failureSignature, metrics: {gap: reproduced ? -0.01 : 0.01}});

function shift(): ShrinkableScenario {
  return {
    meta: {room: 'test', hz: 32}, seed: 2026, timeWindow: [0, 199],
    robots: Array.from({length: 12}, (_, i) => ({id: 'r' + i})),
    hazards: Array.from({length: 40}, (_, i) => ({id: 'h' + i})),
    commands: Array.from({length: 200}, (_, tick) => ({
      tick, robotId: 'r' + (tick % 12), speed: 0.75, yaw: 0.43,
    })),
  };
}

const collision: PredicateFn = s => {
  const hit = s.commands.some(c => c.tick === 137 && c.robotId === 'r5' && Number(c.speed) >= 0.5)
    && s.hazards.some(h => h.id === 'h23') && s.robots.some(r => r.id === 'r5');
  // Losing the target collision can still reproduce a different, earlier failure.
  return verdict(hit || s.commands.length > 0, hit ? 'r5/h23' : 'other/door');
};

test('isolates a collision in 12 robots, 40 hazards and 200 commands without changing its signature', async () => {
  const scene = shift();
  let calls = 0;
  const result = await shrinkScenario(scene, (s, signal) => {
    calls++;
    for (const c of s.commands) {
      expect(c.tick >= s.timeWindow[0] && c.tick <= s.timeWindow[1]).toBe(true);
      expect(s.robots.some(r => r.id === c.robotId)).toBe(true);
    }
    const out = collision(s, signal);
    s.commands.length = 0; // A consuming predicate must never corrupt the witness.
    return out;
  });
  expect(scene).toEqual(shift());
  expect(result.budgetExhausted).toBe(false);
  expect(result.failureSignature).toBe('r5/h23');
  expect(result.scenario).toEqual({meta: scene.meta, seed: 2026, timeWindow: [137, 137],
    robots: [{id: 'r5'}], hazards: [{id: 'h23'}], commands: [{tick: 137, robotId: 'r5', speed: 1, yaw: 0}]});
  expect(result.stats.evaluations).toBe(calls);
  expect(calls).toBeLessThan(60);
  expect(result.stats.reductionRatio).toBeGreaterThanOrEqual(0.9);
  expect(result.stats.initialSize).toBe(452);
  expect(result.stats.minimalSize).toBe(4);
  console.log('synthetic collision', result.stats);
});

test('keeps same-tick ordering, both bodies and the two commands needed for a handoff', async () => {
  const scene = shift();
  scene.commands = [{tick: 42, robotId: 'r7', op: 'lift'}, {tick: 42, robotId: 'r1', op: 'noise'},
    {tick: 42, robotId: 'r4', op: 'drop'}];
  const result = await shrinkScenario(scene, s => verdict(s.commands[0]?.op === 'lift' && s.commands.at(-1)?.op === 'drop'));
  expect(result.scenario.robots).toEqual([{id: 'r4'}, {id: 'r7'}]);
  expect(result.scenario.hazards).toEqual([]);
  expect(result.scenario.commands).toEqual([scene.commands[0]!, scene.commands[2]!]);
});

test('a simplified command can free an earlier factor for removal', async () => {
  const scene: ShrinkableScenario = {meta: {}, seed: 1, timeWindow: [0, 0], robots: [{id: 'g1'}],
    hazards: [{id: 'wall'}], commands: [{tick: 0, speed: 0.2, payload: 3.5}]};
  const result = await shrinkScenario(scene, s => verdict(s.commands.length > 0 &&
    (s.commands[0]?.speed === 0 || s.hazards.length > 0)));
  expect(result.scenario.hazards).toEqual([]);
  expect(result.scenario.commands).toEqual([{tick: 0, speed: 0, payload: 3.5}]);
});

test('rejects changing outcomes, changing signatures, clean runs and malformed verdicts', async () => {
  for (const second of [verdict(false), verdict(true, 'other')]) {
    let calls = 0;
    await expect(shrinkScenario(shift(), () => ++calls === 1 ? verdict(true) : second))
      .rejects.toBeInstanceOf(NonDeterministicPredicateError);
    expect(calls).toBe(2);
  }
  await expect(shrinkScenario(shift(), () => verdict(false))).rejects.toThrow('did not reproduce');
  await expect(shrinkScenario(shift(), () => verdict(true, ''))).rejects.toThrow('Malformed');
  await expect(shrinkScenario(shift(), () => ({...verdict(true), metrics: {gap: NaN}}))).rejects.toThrow('Malformed');
  await expect(shrinkScenario(shift(), () => { throw new Error('solver stopped'); })).rejects.toThrow('solver stopped');
});

test('invalid or dangling inputs never reach the checker', async () => {
  let calls = 0;
  for (const edit of [{robots: []}, {seed: NaN}, {timeWindow: [9, 7]}, {commands: [{tick: 200}]},
    {commands: [{tick: 3}, {tick: 2}]}, {commands: [{tick: 0, robotId: 'absent'}]},
    {commands: [{tick: 0, hazardId: 'absent'}]}, {robots: [{id: 'a'}, {id: 'a'}]}]) {
    await expect(shrinkScenario({...shift(), ...edit} as ShrinkableScenario, () => { calls++; return verdict(true); }))
      .rejects.toThrow();
  }
  expect(calls).toBe(0);
});

test('five evaluations return the smallest accepted time window, never the last rejected trial', async () => {
  const visited: number[] = [];
  const result = await shrinkScenario(shift(), (s, signal) => {
    visited.push(s.timeWindow[1]);
    return collision(s, signal);
  }, {maxEvaluations: 5, maxWallMs: 5000});
  expect(visited).toEqual([199, 199, 99, 149, 124]);
  expect(result.stats.evaluations).toBe(5);
  expect(result.budgetExhausted).toBe(true);
  expect(result.scenario.timeWindow).toEqual([0, 149]);
  expect(result.scenario.commands).toHaveLength(150);
  expect(await replayHindsight(canonicalJson(createHindsightLog(result)), collision)).toMatchObject({budgetExhausted: true});
});

test('wall deadline aborts an outstanding checker and distinguishes an unverified baseline', async () => {
  let calls = 0, aborted = 0;
  const pending: PredicateFn = (_, signal) => new Promise(() => {
    signal.onabort = () => aborted++;
  });
  const budget = {maxEvaluations: 10, maxWallMs: 100};
  const result = await shrinkScenario(shift(), (s, signal) => ++calls <= 2 ? verdict(true) : pending(s, signal), budget);
  expect(result.budgetExhausted).toBe(true);
  expect(result.scenario).toEqual(shift());
  expect(calls).toBe(3);
  expect(aborted).toBe(1);
  await expect(shrinkScenario(shift(), pending, budget)).rejects.toBeInstanceOf(ReplayBudgetError);
  expect(aborted).toBe(2);
  await expect(shrinkScenario(shift(), pending, {...budget, maxEvaluations: 1})).rejects.toThrow('two evaluations');
});

test('canonical witness survives round trip, rejects changed content and replays only its named failure', async () => {
  const result = await shrinkScenario(shift(), collision);
  const log = createHindsightLog(result);
  const text = canonicalJson(log);
  expect(log.sha256).toMatch(/^[a-f0-9]{64}$/);
  expect(parseHindsightLog(text)).toEqual(log);
  expect(canonicalJson(await replayHindsight(text, collision))).toBe(text);
  const reordered = shift();
  reordered.meta = {hz: 32, room: 'test'};
  expect(canonicalJson(createHindsightLog(await shrinkScenario(reordered, collision)))).toBe(text);
  await expect(replayHindsight(text, () => verdict(true, 'wrong'))).rejects.toThrow('different failure');
  result.scenario.commands[0]!.speed = 0;
  expect(log.scenario.commands[0]!.speed).toBe(1);
  log.scenario.seed++;
  expect(() => parseHindsightLog(JSON.stringify(log))).toThrow('digest');
});

test('necessary robot, disjunctive blockers, unrelated command and incomplete pair search', async () => {
  const scene: ShrinkableScenario = {meta: {}, seed: 1, timeWindow: [4, 4], robots: [{id: 'tug'}],
    hazards: [{id: 'door'}, {id: 'tray'}, {id: 'lamp'}], commands: [{tick: 4, op: 'light'}]};
  const check: PredicateFn = s => verdict(s.robots.length === 1 && s.hazards.some(h => h.id !== 'lamp'));
  const blame = await attributeCausalBlame(scene, check);
  expect(blame.necessaryCauses).toEqual(['robot:tug']);
  expect(blame.jointCauses).toEqual([['hazard:door', 'hazard:tray']]);
  expect(blame.nonCausalNoise).toEqual(['hazard:lamp', 'command:0']);
  expect(blame.ranked.map(x => x.responsibility)).toEqual([1, 0.5, 0.5]);
  expect(blame.evaluations).toBe(13);
  expect(blame.fixture).toContain('arm/rack');
  const partial = await attributeCausalBlame(scene, check, {maxEvaluations: 7, maxWallMs: 5000});
  expect(partial.budgetExhausted).toBe(true);
  expect(partial.nonCausalNoise).toEqual([]);
  expect(partial.unresolved).toHaveLength(4);
  expect(partial.jointCauses).toEqual([]);
});

test('time interventions remove elapsed waits without erasing, reordering or orphaning events', async () => {
  const scene: ShrinkableScenario = {meta: {}, seed: 1, timeWindow: [0, 9], robots: [{id: 'tug'}],
    hazards: [], commands: [{tick: 3}, {tick: 9}]};
  const blame = await attributeCausalBlame(scene, s => {
    expect(s.commands.every(c => c.tick >= 0 && c.tick <= s.timeWindow[1])).toBe(true);
    return verdict(s.timeWindow[1] > 0);
  });
  expect(blame.jointCauses).toEqual([['time:0-3', 'time:3-9']]);
  expect(blame.nonCausalNoise).toEqual(['robot:tug', 'command:0', 'command:1']);
});

const cli = (...args: string[]) => spawnSync(process.execPath,
  [join(import.meta.dir, 'world_shrinker.ts'), ...args], {encoding: 'utf8', timeout: 15_000});
const scratch = () => mkdtempSync(join(process.env.BIG_SCRATCH ?? process.env.TMPDIR ?? '/tmp', 'frob-shrink-'));

test('CLI shrinks and replays a combi dock overshoot against the kitchen clearance model', () => {
  const dir = scratch(), path = join(dir, 'shift.json'), out = join(dir, 'minimal.json');
  const checker = join(dir, 'dock clearance.mjs');
  const [x, y] = BUILTIN_COMMISSARY.waypoints.find(w => w.node === 'combi_rollin_1_dock')!.pos_m;
  const radius = ARCHETYPE_CATALOG.optimus!.collision_radius_m;
  const boxes = BUILTIN_COMMISSARY.static_aabbs.map(b => ({
    id: b.id, min: [b.min_m[0], b.min_m[1]] as const, max: [b.max_m[0], b.max_m[1]] as const,
  }));
  const oven = boxes.find(b => b.id === 'combi-rollin-1')!;
  // The actual catalog disc has 10 mm clearance at the waypoint. A 20 mm
  // overshoot plants an overlap in the floor projection, not a force reading.
  expect(gapToBox(x, y, radius, oven)).toBeCloseTo(0.01, 10);
  expect(gapToBox(x + 0.02, y, radius, oven)).toBeCloseTo(-0.01, 10);
  const dock = {tick: 3, robotId: 'optimus', position: [x + 0.02, y]};
  const scene: ShrinkableScenario = {
    meta: {scene: BUILTIN_COMMISSARY.scene_id}, seed: 99, timeWindow: [0, 6],
    robots: [{id: 'optimus', radius}, {id: 'g1', radius: ARCHETYPE_CATALOG.g1!.collision_radius_m}],
    hazards: boxes,
    commands: [{tick: 1, robotId: 'g1', position: [x, y]}, dock, {tick: 6, robotId: 'optimus', position: [x, y]}],
  };
  writeFileSync(path, canonicalJson(scene));
  const model = join(import.meta.dir, '../../web/src/kitchen/safety_labels.ts');
  writeFileSync(checker, `
    import {clearanceAndTtc} from ${JSON.stringify(model)};
    const s = await Bun.stdin.json();
    let failureSignature = '';
    for (const c of s.commands) {
      const robot = s.robots.find(r => r.id === c.robotId);
      const near = clearanceAndTtc(...c.position, robot.radius, 0, 0, s.hazards, []);
      if (near.clearance_m < 0) { failureSignature = robot.id + '/' + near.nearest; break; }
    }
    console.log(JSON.stringify({reproduced: !!failureSignature, failureSignature, metrics: {ticks: s.commands.length}}));
  `);
  const cmd = ['--check-cmd', JSON.stringify([process.execPath, checker])];
  const run = cli('--scenario', path, '--out-hindsight', out, ...cmd);
  expect(run.status, run.stderr).toBe(0);
  expect(readFileSync(out, 'utf8')).toBe(run.stdout);
  const log = parseHindsightLog(run.stdout);
  expect(log.failureSignature).toBe('optimus/combi-rollin-1');
  expect(log.scenario).toEqual({...scene, timeWindow: [3, 3], robots: [scene.robots[0]!], hazards: [oven], commands: [dock]});
  expect(log.budgetExhausted).toBe(false);
  const replay = cli('--replay', out, ...cmd);
  expect(replay.status, replay.stderr).toBe(0);
  expect(JSON.parse(replay.stdout)).toMatchObject({reproduced: true, sha256: log.sha256});
  const blame = cli('--replay', out, '--blame', ...cmd);
  expect(blame.status, blame.stderr).toBe(0);
  expect(JSON.parse(blame.stdout).necessaryCauses).toEqual(['robot:optimus', 'hazard:combi-rollin-1', 'command:0']);
  const limited = cli('--scenario', path, '--max-evals', '5', ...cmd);
  expect(limited.status, limited.stderr).toBe(0);
  expect(parseHindsightLog(limited.stdout)).toMatchObject({budgetExhausted: true, stats: {evaluations: 5}});
  const repeat = cli('--scenario', path, '--max-evals', '2', '--out-hindsight', out, ...cmd);
  expect(repeat.status).toBe(1);
  expect(readFileSync(out, 'utf8')).toBe(run.stdout);
  console.log('combi dock', log.stats, log.sha256);
}, 30_000);

test('CLI selftest, stderr, checker exit status and rejection of a broken checker', () => {
  const self = cli('--selftest');
  expect(self.status, self.stderr).toBe(0);
  expect(JSON.parse(self.stdout).selftest).toBe('pass');
  const dir = scratch(), input = join(dir, 'input.json'), checker = join(dir, 'problem.mjs');
  writeFileSync(input, canonicalJson(shift()));
  writeFileSync(checker, "console.error('simulation unavailable'); process.exit(17);");
  const failed = cli('--scenario', input, '--check-cmd', JSON.stringify([process.execPath, checker]));
  expect(failed.status, failed.stderr).toBe(17);
  expect(failed.stderr).toContain('simulation unavailable');
  expect(failed.stdout).toBe('');
  const invalid = cli('--scenario', input, '--check-cmd', 'echo invalid-json');
  expect(invalid.status).toBe(1);
  expect(invalid.stdout).toBe('');
  const timeout = cli('--scenario', input, '--max-wall-ms', '100', '--check-cmd', 'sleep 10');
  expect(timeout.status, timeout.stderr).toBe(1);
  expect(timeout.stderr).toMatch(/Replay deadline expired|Replay budget exhausted/);
  expect(timeout.stdout).toBe('');
});
