import assert from 'node:assert/strict';
import { execFile } from 'node:child_process';
import { existsSync } from 'node:fs';
import { readFile } from 'node:fs/promises';
import test from 'node:test';
import { fileURLToPath } from 'node:url';
import { promisify } from 'node:util';
import {
  DEFAULT_LOCK_PATH, DEFAULT_REPO_ROOT, detectPlatform, parseBrowsersLock, resolveLockedBinary, resolveLockedNode,
} from '../../../viewer/build/browser.mjs';
import { runClosedLoopGym } from '../gym_loop.mjs';

const cli = fileURLToPath(new URL('../gym_loop.mjs', import.meta.url));
const workerProbe = fileURLToPath(new URL('./gym_worker_probe.py', import.meta.url));
const run = promisify(execFile);

test('gym CLI refuses ambiguous, missing and non-finite inputs before creating scratch', async () => {
  // A file cannot contain a scratch directory. Reaching mkdtemp would mask the option error.
  const env = { ...process.env, TMPDIR: cli };
  for (const [args, message] of [
    [['--mode', 'nexar-hff', '--ticks', '1'], /--mode must be/],
    [['--mode', 'synthetic', '--ticks', '1.5', '--dt', 'NaN'], /--ticks must be/],
    [['--ticks', '1.0000000000000001'], /--ticks must be/],
    [['--dt', 'NaN'], /--dt must be/],
    [['--speed', '1e999'], /--speed must be/],
    [['--target-speed', ''], /missing value/],
    [['--mode', '--ticks', '1'], /missing value/],
    [['--mode', 'nexar-hf', '--mode', 'synthetic'], /duplicate option/],
    [['--out'], /missing value/],
    [['--unknown'], /unknown option/],
  ]) {
    await assert.rejects(run(process.execPath, [cli, ...args], { env, timeout: 10000 }), error => {
      assert.equal(error.code, 1, args.join(' '));
      assert.equal(error.stdout, '');
      assert.match(error.stderr, message);
      return true;
    });
  }
});

test('gym API validates the complete request with the worker and rollout limits', async () => {
  for (const [options, message] of [
    [{ mode: 'nexar-hff' }, /--mode/],
    [{ mode: 'nexar-hf' }, /--model-dir/],
    [{ mode: 'nexar-hf', modelDir: cli }, /--model-dir/],
    [{ modelDir: DEFAULT_REPO_ROOT }, /--model-dir requires/],
    [{ mode: 'nexar-hf', modelDir: DEFAULT_REPO_ROOT, device: 'cuda:abc' }, /--device/],
    [{ device: 'cuda' }, /--device/],
    [{ browser: 'chrome' }, /--browser/],
    [{ tick: 1 }, /unknown gym option/],
    ...[0, -1, 1.5, 1_000_001, NaN, Infinity, '1'].map(ticks => [{ ticks }, /--ticks/]),
    ...[0, -1, NaN, Infinity, '0.1'].map(dtSec => [{ dtSec }, /--dt/]),
    ...[0, 1.2, Infinity, 2 ** 22].map(latentDim => [{ latentDim }, /--latent-dim|array limit/]),
    [{ initialSpeedMps: -1 }, /--speed/],
    [{ targetSpeedMps: NaN }, /--target-speed/],
    [{ wheelbaseM: 0 }, /wheelbaseM/],
    [{ mu: Infinity }, /mu/],
  ]) {
    await assert.rejects(runClosedLoopGym(options), message);
  }
});

async function pinnedNode(t) {
  const platform = detectPlatform();
  const lock = parseBrowsersLock(await readFile(DEFAULT_LOCK_PATH, 'utf8'));
  const row = lock.browsers.find(entry => entry.name === 'chromium' && entry.platform === platform);
  if (!row || row.status !== 'available' || !existsSync(resolveLockedBinary(DEFAULT_REPO_ROOT, row))
      || !existsSync(resolveLockedNode(DEFAULT_REPO_ROOT, lock, platform))) {
    return t.skip("requires the project's pinned Chromium and Node binaries");
  }
  return resolveLockedNode(DEFAULT_REPO_ROOT, lock, platform);
}

test('gym consumes predictions without retaining advertised activation files', { timeout: 60000 }, async t => {
  const node = await pinnedNode(t);
  if (!node) return;
  const { stdout } = await run(node, [cli, '--mode', 'synthetic', '--ticks', '3'], {
    env: { ...process.env, FROB_WM_PYTHON: workerProbe }, timeout: 40000,
  });
  const report = JSON.parse(stdout);
  assert.equal(report.ticks_completed, 3);
  assert.equal(report.trace.length, 3);
  for (const step of report.trace) {
    assert.ok(Number.isFinite(step.wm.speed_mps) && Number.isFinite(step.wm.collision_risk));
    assert.ok(step.next_pose.x_m > step.pose.x_m);
  }
});

for (const [fault, diagnostic] of [
  ['exit', /nexar_wm_worker exited \(7/],
  ['renderer', /serve-gym exited \(7/],
  ['refusal', /injected shutdown refusal/],
  ['trailer', /unexpected worker output/],
  ['stall', /worker shutdown timed out/],
]) {
  test(`gym rejects a failed shutdown before reporting a rollout: ${fault}`, { timeout: 120000 }, async t => {
    const node = await pinnedNode(t);
    if (!node) return;
    const env = { ...process.env, FROB_WM_PYTHON: workerProbe, FROB_GYM_PROBE_FAULT: fault };
    if (fault === 'renderer') {
      // Run the normal renderer through quit, then fail its process exit.
      const hook = "if (process.argv[1]?.endsWith('/capture.mjs') && process.argv[2] === 'serve-gym') process.exitCode = 7;";
      env.NODE_OPTIONS = `--import=data:text/javascript,${encodeURIComponent(hook)}`;
    }
    await assert.rejects(run(node, [cli, '--ticks', '1'], { env, timeout: 110000 }), error => {
      assert.equal(error.code, 1);
      assert.equal(error.stdout, '');
      assert.match(error.stderr, diagnostic);
      return true;
    });
  });
}

test('gym keeps the rollout error when shutdown also fails', { timeout: 90000 }, async t => {
  const node = await pinnedNode(t);
  if (!node) return;
  const env = { ...process.env, FROB_WM_PYTHON: workerProbe, FROB_GYM_PROBE_FAULT: 'refusal' };
  await assert.rejects(run(node, [cli, '--ticks', '1', '--dt', String(Number.MAX_VALUE),
    '--target-speed', '50'], { env, timeout: 80000 }), error => {
    assert.equal(error.code, 1);
    assert.equal(error.stdout, '');
    assert.match(error.stderr, /non-finite gym trajectory at tick 0/);
    return true;
  });
});

test('gym reports a failed worker start without waiting for shutdown', async () => {
  const env = { ...process.env, FROB_WM_PYTHON: `${cli}/missing` };
  await assert.rejects(run(process.execPath, [cli, '--ticks', '1'], { env, timeout: 10000 }), error => {
    assert.equal(error.code, 1);
    assert.equal(error.stdout, '');
    assert.match(error.stderr, /ENOENT|ENOTDIR/);
    return true;
  });
});

test('offline gym replays three synthetic ticks and refuses an overflowing plant', { timeout: 120000 }, async t => {
  const node = await pinnedNode(t);
  if (!node) return;
  const { stdout } = await run(node, [cli, '--mode', 'synthetic', '--ticks', '3'], { timeout: 40000 });
  const report = JSON.parse(stdout);
  assert.equal(report.schema, 'frob.wm.gym_loop/1');
  assert.equal(report.mode, 'synthetic');
  assert.equal(report.renderer, 'webgl2-plain');
  assert.equal(report.browser, 'chromium');
  assert.deepEqual(report.render_size, [256, 144]);
  assert.equal(report.num_frames, 8);
  assert.equal(report.ticks_completed, 3);
  assert.equal(report.trace.length, 3);
  assert.equal(report.network_requests, 0);
  assert.equal(report.console_errors, 0);
  assert.deepEqual(report.authorization, {
    execution_authorized: false, hardware_safety_signoff: false, sim_to_real_certified: false,
  });
  let expected = { x_m: 0, y_m: 0.35, yaw_rad: 0.02, speed_mps: 4 };
  for (const [index, step] of report.trace.entries()) {
    assert.equal(step.tick, index);
    assert.deepEqual(step.pose, expected);
    assert.match(step.frame_digest, /^[a-f0-9]{64}$/);
    assert.equal(step.wm.model_mode, report.mode);
    assert.ok([step.wm.speed_mps, step.wm.collision_risk, step.command.steer_rad, step.command.brake,
      step.command.throttle, ...Object.values(step.next_pose)].every(Number.isFinite));
    assert.ok(step.next_pose.x_m > step.pose.x_m);
    expected = step.next_pose;
  }
  assert.deepEqual(report.final_pose, expected);
  assert.deepEqual(await runClosedLoopGym({ ticks: 3 }), report);
  await assert.rejects(run(node, [cli, '--ticks', '1', '--dt', String(Number.MAX_VALUE),
    '--target-speed', '50'], { timeout: 40000 }), error => {
    assert.equal(error.code, 1);
    assert.equal(error.stdout, '');
    assert.match(error.stderr, /non-finite gym trajectory at tick 0/);
    return true;
  });
});
