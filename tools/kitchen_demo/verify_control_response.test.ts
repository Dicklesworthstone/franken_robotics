/** Protocol fixtures only. Browser evidence comes from verify_weighted_camera.mjs --compare-motion. */
import {expect, test} from 'bun:test';
import {spawnSync} from 'node:child_process';
import {fileURLToPath} from 'node:url';

const program = fileURLToPath(new URL('./verify_control_response.ts', import.meta.url));
function windowAt(seq: number, delay: number, source: string) {
  const exposure = (seq - 1) * 4;
  return {
    robot_id: 'optimus-01', generation: 5, frame_seq: seq, exposure_tick: exposure,
    capture_time_s: exposure / 32, received_tick: exposure + delay,
    model_source: source, collision_risk: 0.08, latency_ms: 24, speed_source: 'sensor', speed_mps: 0.45,
    steering_rad: 0.24, accel_mps2: 0.1,
    control_plan: Array.from({length: 64}, () => ({
      steering_rad: 0.24, accel_mps2: 0.1, curvature_inv_m: 0.04, target_speed_mps: 0.5,
    })),
    candidate_trajectories: Array.from({length: 6}, (_, i) => ({
      id: 'mode_' + i, chosen: i === 3, risk: 0.08, steer_rad: 0.24,
      points: Array.from({length: 64}, (_, j) => [j / 10, i / 10]),
    })),
    mode_probabilities: [0.1, 0.1, 0.1, 0.5, 0.1, 0.1],
  };
}

function replay(predictions: object[]) {
  const input = {robot: 'optimus-01', archetype: 'optimus', backend: 'rust-wasm-delassus-frob-lie',
    preset: 'patrol', warmupSteps: 60, predictions};
  const result = spawnSync(process.execPath, [program], {
    input: JSON.stringify(input), encoding: 'utf8', timeout: 30_000,
  });
  if (result.error) throw result.error;
  return result;
}

for (const [source, delay] of [['badas3-webgpu', 0], ['badas3-webgpu', 64], ['badas3-mps', 0]] as const) {
  test('paired fixed-map patrol consumes two ' + source + ' windows with delay ' + delay, () => {
    const result = replay([windowAt(16, 0, source), windowAt(32, delay, source)]);
    expect(result.stderr).toBe('');
    expect(result.status).toBe(0);
    let out;
    try {
      out = JSON.parse(result.stdout);
    } catch (cause) {
      throw new Error('Expected a single patrol comparison, got ' + result.stdout.slice(0, 180), {cause});
    }
    expect(out.source).toBe(source);
    expect(out.warmupTicks).toBe(60);
    expect(out.windows).toEqual([{frame_seq: 16, exposure_tick: 60, received_tick: 60},
      {frame_seq: 32, exposure_tick: 124, received_tick: 124 + delay}]);
    expect(out.secondsWithModel).toBe(4 + delay / 32);
    expect(out.firstDifferentTick).toBeGreaterThan(60);
    expect(out.peakPositionM).toBeGreaterThan(1e-7);
  }, 35_000);
}

test('patrol refuses a missing window and a non-trained source even when both sources match', () => {
  const one = windowAt(16, 0, 'synthetic');
  const missing = replay([one]);
  expect(missing.status).not.toBe(0);
  expect(missing.stderr).toContain('exactly two camera windows');
  const synthetic = replay([one, windowAt(32, 0, 'synthetic')]);
  expect(synthetic.status).not.toBe(0);
  expect(synthetic.stderr).toContain('Expected a trained BADAS prediction');
});

for (const [name, change, error] of [
  ['missing trajectories', {candidate_trajectories: undefined}, 'candidate trajectories'],
  ['missing probabilities', {mode_probabilities: undefined}, 'mode probabilities'],
  ['wrong best mode', {mode_probabilities: [1, 0, 0, 0, 0, 0]}, 'mode probabilities'],
  ['empty control', {control_plan: []}, 'control plan'],
  ['no measured speed', {speed_source: undefined}, 'camera measurements'],
  ['mixed robot', {robot_id: 'g1-01'}, 'different robot'],
  ['mixed generation', {generation: 6}, 'Mixed camera'],
  ['mixed source', {model_source: 'badas3-mps'}, 'Mixed camera'],
  ['repeated sequence', {frame_seq: 16}, 'must advance'],
  ['stale receipt', {received_tick: 60}, 'must advance'],
  ['before exposure', {received_tick: 123}, 'exposure or receipt'],
  ['fractional tick', {received_tick: 124.25}, 'exposure or receipt'],
  ['shifted time', {capture_time_s: 3}, 'exposure or receipt'],
  ['expired between replies', {received_tick: 266}, 'expires before'],
] as const) {
  test('patrol refuses ' + name, () => {
    const result = replay([windowAt(16, 0, 'badas3-webgpu'), {...windowAt(32, 0, 'badas3-webgpu'), ...change}]);
    expect(result.status).not.toBe(0);
    expect(result.stdout.length).toBe(0);
    expect(result.stderr).toContain(error);
  });
}
