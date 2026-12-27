import test from 'node:test';
import assert from 'node:assert/strict';
import { createHash } from 'node:crypto';
import { mkdirSync, mkdtempSync, readFileSync, rmSync, statSync, writeFileSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { join } from 'node:path';
import { EyeTrajectoryWindows, replayReference, selectSafetyWorld, watchRuntimeErrors, writeCalibratedRecording } from './capture_eye_trajectory.mjs';
import { serve as serveQuantization } from './verify_badas_quantization.mjs';

const frame = Buffer.alloc(256 * 256 * 3, 12).toString('base64');
function sample(index, props = {}) {
  return {
    robot_id: 'optimus-01',
    generation: 1,
    exposure_tick: index * 4,
    capture_time_s: index / 8,
    x_m: 1,
    y_m: 2,
    yaw_rad: Math.PI / 2,
    sensor_speed_mps: 0,
    width: 256,
    height: 256,
    rgb_base64: frame,
    ...props,
  };
}
function start(w) {
  for (let i = 0; i < 16; i++) assert.equal(w.add(sample(i)), undefined);
}
function near(n, v) {
  assert(Math.abs(n - v) < 1e-10);
}

test('the 16 input images end at the reference pose and the first label is strictly later', () => {
  const windows = new EyeTrajectoryWindows(2);
  start(windows);
  assert.equal(windows.add(sample(16, { x_m: 0, y_m: 2, yaw_rad: Math.PI / 2 })), undefined);
  const clip = windows.add(sample(17, { x_m: 0, y_m: 4, yaw_rad: Math.PI }));
  assert.equal(clip.input.frames.length, 16);
  assert.equal(clip.input.frames[15].exposure_tick, 60);
  assert.equal(clip.label.origin.capture_time_s, 15 / 8);
  assert.equal(clip.input.frames[0].rgb_base64, frame);
  const [side, forward] = clip.label.future;
  assert.equal(side.dt_s, 1 / 8);
  near(side.forward_m, 0);
  near(side.left_m, 1);
  near(side.yaw_rad, 0);
  near(forward.forward_m, 2);
  near(forward.left_m, 1);
  near(forward.yaw_rad, Math.PI / 2);
  assert(!('rgb_base64' in forward));
  assert(!('x_m' in clip.input.frames[15]));
});

test('in-place yaw remains continuous through the angle boundary without fictitious travel', () => {
  const windows = new EyeTrajectoryWindows(2);
  for (let i = 0; i < 16; i++) windows.add(sample(i, { yaw_rad: Math.PI - .1 }));
  windows.add(sample(16, { yaw_rad: -Math.PI + .1 }));
  const clip = windows.add(sample(17, { yaw_rad: -Math.PI + .3 }));
  const [a, b] = clip.label.future;
  near(a.yaw_rad, .2);
  near(b.yaw_rad, .4);
  near(b.forward_m, 0);
  near(b.left_m, 0);
});

test('a missing tick, duplicate sample, other robot and stale generation never fill a clip', () => {
  const windows = new EyeTrajectoryWindows(1);
  start(windows);
  assert.equal(windows.add(sample(15)), undefined);
  assert.equal(windows.add(sample(16, { robot_id: 'quad-arm-01' })), undefined);
  assert.equal(windows.add(sample(17)), undefined);
  for (let i = 18; i < 31; i++) assert.equal(windows.add(sample(i)), undefined);
  assert.equal(windows.add(sample(31, { generation: 2 })), undefined);
  assert.equal(windows.add(sample(32, { generation: 1 })), undefined);
  for (let i = 32; i < 47; i++) assert.equal(windows.add(sample(i, { generation: 2 })), undefined);
  const a = windows.add(sample(47, { generation: 2 }));
  assert.equal(a.generation, 2);
  assert.equal(a.input.frames[0].exposure_tick, 31 * 4);
});

test('invalid dimensions, malformed bytes, clock, pose and horizon fail closed', () => {
  const windows = new EyeTrajectoryWindows(1);
  for (
    const f of [
      sample(0, { height: 3 }),
      sample(0, { rgb_base64: '@'.repeat(frame.length) }),
      sample(0, { yaw_rad: NaN }),
      sample(0, { capture_time_s: -1 }),
      sample(0, { sensor_speed_mps: -0.1 }),
    ]
  ) assert.throws(() => windows.add(f));
  assert.throws(() => new EyeTrajectoryWindows(0));
});

test('a backend change or skipped mechanics tick starts a new recording at that exposure', () => {
  for (const field of ['renderer', 'physics', 'camera_mode', 'scene', 'timing', 'camera_model', 'tick']) {
    const windows = new EyeTrajectoryWindows(1);
    const initial = {generation: 1, renderer: 'native', physics: 'world', camera_mode: 'browser-edge',
      camera_model: 'preview', scene: 'kitchen', timing: 'exposure'};
    let clip;
    for (let i = 0; i < 25; i++) {
      const source = field !== 'tick' && i >= 8 ? {...initial, [field]: 'changed'} : initial;
      const tick = 4*i + (field === 'tick' && i >= 8 ? 4 : 0);
      clip = windows.add(sample(i, {exposure_tick: tick}), source);
      if (i < 24) assert.equal(clip, undefined, field);
    }
    assert.equal(clip.input.frames[0].capture_time_s, 1, field);
    assert.equal(clip.label.future[0].exposure_tick, field === 'tick' ? 100 : 96, field);
    assert.equal(clip.source[field], field === 'tick' ? undefined : 'changed', field);
  }
  assert.throws(() => new EyeTrajectoryWindows(1).add(sample(0), {generation: 2}), /generation/);
});

test('paired patrols never mix exposures across a seed, hazard switch or family change', () => {
  const original = {seed:0, family_sha256:'a'.repeat(64), active_hazards:[]};
  for (const change of [{seed:1}, {active_hazards:['wet_floor']}, {family_sha256:'b'.repeat(64)}]) {
    const w = new EyeTrajectoryWindows(1);
    const next = {...original,...change};
    for (let i = 0; i < 24; i++) {
      assert.equal(w.add(sample(i), {generation:1, patrol_world:structuredClone(i < 8 ? original : next)}), undefined);
    }
    const clip = w.add(sample(24), {generation:1, patrol_world:next});
    assert.deepEqual(clip.source.patrol_world, next);
    assert.equal(clip.input.frames[0].exposure_tick, 32);
    assert.equal(clip.label.future[0].exposure_tick, 96);
    for (const frame of clip.input.frames) assert(!('patrol_world' in frame));
  }
});

test('safety observations follow their own sampled future exposure and stay outside the RGB inputs', () => {
  const w = new EyeTrajectoryWindows(1);
  start(w);
  const clip = w.add(
    sample(16, { shield_active: true, clearance_m: .02, bumper_force_n: 4, applied_frame_seq: 7 }),
  );
  assert.deepEqual(clip.label.future[0].sampled_safety, {
    shield_active: true,
    clearance_m: .02,
    bumper_force_n: 4,
    applied_frame_seq: 7,
  });
  assert(!('sampled_safety' in clip.input.frames[15]));
  assert.equal(clip.label.origin.sampled_safety, undefined);
  assert.throws(() => w.add(sample(17, { bumper_force_n: 4 })));
});

function cameraClip() {
  const w = new EyeTrajectoryWindows(1, true);
  let clip;
  for (let i = 0; i < 17; i++) {
    const q = i / 100;
    const rgb = Buffer.alloc(256 * 256 * 3, i);
    clip = w.add(sample(i, {rgb_base64: rgb.toString('base64'), calibration: {
      intrinsics: [170, 170, 127.5, 127.5], world_from_body: [i, 2, 1, 0, 0, 0, 1],
      body_from_camera: [.15, 0, 1.55, 0, Math.sin(q), 0, Math.cos(q)],
    }}));
  }
  return clip;
}

test('the private recording binds one set of 16 measured poses to its exact ordered NumPy RGB bytes', t => {
  const dir = mkdtempSync(join(tmpdir(), 'calibrated-camera-'));
  t.after(() => rmSync(dir, {recursive: true}));
  const {calibrations, ...clip} = cameraClip();
  const patrol = {seed:0, family_sha256:'a'.repeat(64), active_hazards:['speedrack_aisle']};
  clip.source = {patrol_world:patrol};
  const path = writeCalibratedRecording(dir, clip, calibrations, 'measured-room');
  const m = JSON.parse(readFileSync(path));
  assert.equal(m.source, 'simulation-camera');
  assert.deepEqual(m.patrol_world, patrol);
  assert.equal(m.replay_of_sha256, undefined);
  assert.equal(m.world_frame, 'measured-room');
  assert.equal(m.body_frame, 'base_link');
  assert.equal(m.speed_source, 'simulator-odometry');
  assert.equal(m.robot_id, 'optimus-01');
  assert.equal(m.exposures.length, 16);
  const rgbPath = join(dir, m.rgb.path), bytes = readFileSync(rgbPath);
  assert.equal(statSync(rgbPath).mode & 0o777, 0o600);
  assert.equal(statSync(path).mode & 0o777, 0o600);
  assert.equal(createHash('sha256').update(bytes).digest('hex'), m.rgb.sha256);
  assert.deepEqual([...bytes.subarray(0, 8)], [147, 78, 85, 77, 80, 89, 1, 0]);
  const start = 10 + bytes.readUInt16LE(8);
  assert.equal(start % 64, 0);
  assert.match(bytes.subarray(10, start).toString(), /'shape': \(16, 256, 256, 3\)/);
  for (const [i, row] of m.exposures.entries()) {
    assert.equal(row.time_s, i / 8);
    assert.deepEqual(row.body_from_camera, calibrations[i].body_from_camera);
    assert.equal(row.world_from_body[0], i);
    const size = 256 * 256 * 3;
    assert.deepEqual(bytes.subarray(start + i * size, start + (i + 1) * size), Buffer.from(clip.input.frames[i].rgb_base64, 'base64'));
  }
  assert.equal(bytes.length, start + 16 * 256 * 256 * 3);
  const replay = JSON.parse(readFileSync(writeCalibratedRecording(dir, clip, calibrations, 'measured-room', replayReference(path))));
  assert.equal(replay.source, 'simulation-replay');
  assert.notEqual(m.capture_id, replay.capture_id);
  assert.equal(replay.replay_of_sha256, createHash('sha256').update(readFileSync(path)).digest('hex'));
});

test('missing mount, invalid rotation, or mid-clip lens change refuses the calibrated export', () => {
  const {calibrations, ...clip} = cameraClip();
  for (const change of [
    c => { c[7] = undefined; },
    c => { c[7].world_from_body[6] = .5; },
    c => { c[7].intrinsics[0] *= 1.1; },
  ]) {
    const copy = structuredClone(calibrations);
    change(copy);
    assert.throws(() => writeCalibratedRecording('', clip, copy, 'room'), /calibration|odometry/);
  }
  const legacy = new EyeTrajectoryWindows(1);
  start(legacy);
  assert(!('calibrations' in legacy.add(sample(16))));
});

test('world training accepts only a matching original RGB sample with a complete native-time horizon', () => {
  function world(i, change = {}) {
    const f = sample(i), t = .5 + i * 4 * .032;
    return {...f, sensor_speed_mps: Math.hypot(-.2,.1), world_safety: {robot_id: f.robot_id, generation: f.generation, exposure_tick: f.exposure_tick,
      t, capture_time_s: f.capture_time_s, x: f.x_m, y: f.y_m, yaw: f.yaw_rad, vx: -.2, vy: .1, wz: 0,
      world_build: 1, fixture_geometry: 'fixture-boxes', reading_dt_s: .032, through_tick: f.exposure_tick + 200, through_s: f.capture_time_s + 6.25,
      through_world_s: t + 6.4, contact_n: 2, clearance_m: .1, future: Array.from({length: 64}, (_, k) => [-.02*(k+1), .01*(k+1), 0]),
      ...change}};
  }
  const win = new EyeTrajectoryWindows(1, false, true);
  for (const bad of [sample(0),world(0,{robot_id:'other'}), world(0,{t:.6}), world(0,{through_tick:201}),
    world(0,{through_world_s:6.8}), world(0,{future:[[0,0,0]]})]) assert.throws(() => win.add(bad), /world-safety/);
  for (let i = 0; i < 16; i++) assert.equal(win.add(world(i)), undefined);
  const clip = win.add(world(16));
  assert.equal(clip.world_safety.frames.length, 16);
  assert.equal(clip.world_safety.frames[15].exposure_tick, clip.input.frames[15].exposure_tick);
  assert.deepEqual(clip.world_safety.frames[0].future[63], [-1.28,.64,0]);
  assert(!('world_safety' in clip.input.frames[0]));
  assert.match(clip.world_safety.contacts, /outer bumper sample/);
  assert(!('moving_box_support' in clip.world_safety));
  assert(!('label_spec' in clip));
  const spec = {id: 'kitchen-safety-labels/3', b3: 'a'.repeat(64)};
  for (const label_spec of [null, {}, {...spec, id: 'unversioned'}, {...spec, id: 'kitchen-safety-labels/0'},
    {...spec, b3: 'a'.repeat(63)}, {...spec, b3: 'z'.repeat(64)}, {...spec, b3: [spec.b3]}]) {
    assert.throws(() => win.add(world(17, {label_spec})), /label specification/);
  }
  // A change at the very first future exposure invalidates all 16 buffered inputs.
  for (const [before, after] of [[spec, {...spec, id: 'kitchen-safety-labels/4'}],
    [spec, {...spec, b3: 'b'.repeat(64)}], [null, spec], [spec, null]]) {
    const buffer = new EyeTrajectoryWindows(1, false, true);
    const add = (i, tag) => buffer.add(world(i, tag ? {label_spec: {...tag}} : {}));
    for (let i = 0; i < 16; ++i) assert.equal(add(i, before), undefined);
    for (let i = 16; i < 32; ++i) assert.equal(add(i, after), undefined);
    const result = add(32, after);
    assert.equal(result.input.frames[0].exposure_tick, 64);
    assert.equal(result.reality, 'no-claim');
    assert.deepEqual(result.label_spec, after ?? undefined);
    for (const frame of result.world_safety.frames) assert.deepEqual(frame.label_spec, result.label_spec);
    assert(!('label_spec' in result.input.frames[0]));
  }
  const shared = {...spec};
  const stable = new EyeTrajectoryWindows(1, false, true);
  for (let i = 0; i < 16; ++i) stable.add(world(i, {label_spec: shared}));
  shared.b3 = 'c'.repeat(64);
  assert.equal(stable.add(world(16, {label_spec: shared})), undefined);
  const peak = {contact_peak_n: 25, contact_impulse_ns: .1, substep_s: .004, moving_box_support: false};
  const fixed = {generation: 1, world_physics: {moving_box_support: false, world_sha256: 'a'.repeat(64)}};
  assert.throws(() => win.add(world(17, peak), {generation: 1, world_physics: {moving_box_support: false}}), /WASM digest/);
  for (const bad of [{contact_n: -1}, {contact_peak_n: 1}, {contact_peak_n: NaN}, {contact_impulse_ns: -1},
    {substep_s: 0}, {substep_s: .1}, {moving_box_support: 1}, {moving_box_support: true}]) {
    assert.throws(() => win.add(world(17, {...peak, ...bad}), fixed), /bumper|moving fixture/);
  }
  // Impulse readings predate moving fixture metadata. Keep a peak-only recording separate.
  const force = {contact_peak_n: 25};
  const integrated = {...force, contact_impulse_ns: .1, substep_s: .004};
  for (const bad of [{...force, contact_impulse_ns: .1}, {...force, substep_s: .004},
    {contact_impulse_ns: .1, substep_s: .004}, {...integrated, contact_impulse_ns: -1},
    {...integrated, contact_impulse_ns: Infinity}, {...integrated, substep_s: 0}, {...integrated, substep_s: .04}]) {
    assert.throws(() => win.add(world(17, bad)), /bumper/);
  }
  for (const [before, after] of [[force, integrated], [integrated, force]]) {
    const buffer = new EyeTrajectoryWindows(1, false, true);
    assert.equal(buffer.add(world(0, before)), undefined);
    for (let i = 1; i <= 16; ++i) assert.equal(buffer.add(world(i, after)), undefined);
    const frames = buffer.add(world(17, after)).world_safety.frames;
    assert.equal(frames[0].exposure_tick, 4);
    assert(frames.every(f => f.contact_impulse_ns === after.contact_impulse_ns && f.substep_s === after.substep_s));
  }
  for (const change of ['module', 'support', 'peak', 'body']) {
    const buffer = new EyeTrajectoryWindows(1, false, true);
    const next = {generation: 1, world_physics: {...fixed.world_physics}};
    if (change === 'module') next.world_physics.world_sha256 = 'b'.repeat(64);
    if (change === 'support') next.world_physics.moving_box_support = true;
    for (let i = 0; i < 8; ++i) {
      assert.equal(change === 'peak' ? buffer.add(world(i)) : buffer.add(world(i, {...peak,
        ...(change === 'body' && {body_model: 'catalog-disc'})}), fixed), undefined);
    }
    const updated = change === 'peak' ? {contact_peak_n: 25} : {...peak, moving_box_support: next.world_physics.moving_box_support,
      ...(change === 'body' && {body_model: 'posed-solids', disc_clearance_m: .2, disc_ttc_s: null})};
    const metadata = change === 'peak' ? undefined : next;
    for (let i = 8; i < 24; ++i) assert.equal(buffer.add(world(i, updated), metadata), undefined);
    const result = buffer.add(world(24, updated), metadata);
    assert.equal(result.input.frames[0].exposure_tick, 32);
    assert.equal(result.world_safety.moving_box_support, metadata?.world_physics.moving_box_support);
    if (metadata) assert.match(result.world_safety.geometry, change === 'support' ? /supports the same moving boxes/ : /Legacy native/);
    assert.match(result.world_safety.contacts, /peak non-self/);
    assert.equal(result.world_safety.frames[0].contact_peak_n, 25);
    assert.equal(result.world_safety.frames[0].contact_n, 2);
    // A clip keeps one body model, and says which.
    assert.equal(result.world_safety.body_model, change === 'body' ? 'posed-solids' : undefined);
    assert.match(result.world_safety.geometry, change === 'body' ? /posed links and carried load/ : /^Robot and staff discs/);
  }
  assert.throws(() => win.add({...world(17), sensor_speed_mps: 0}), /world-safety/);
  const stance = {generation:1, speed_source:'odometry', speed_estimator:'stance-foot', speed_noise_std_mps:0,
    patrol_world:{seed:3}, speed_noise_seed:3};
  const noisy = new EyeTrajectoryWindows(1, false, true);
  for (const change of [{speed_source:'ground-truth'}, {speed_source:null}, {speed_estimator:'wheel'},
    {speed_noise_std_mps:-1}, {speed_noise_seed:4}, {speed_noise_seed:-1, patrol_world:{seed:-1}}]) {
    assert.throws(() => noisy.add(world(0), {...stance,...change}), /speed provenance/);
  }
  for (let i = 0; i < 8; i++) assert.equal(noisy.add(world(i)), undefined);
  for (let i = 8; i < 16; i++) assert.equal(noisy.add(world(i),stance), undefined);
  const source = {...stance,speed_noise_std_mps:.15};
  for (let i = 16; i < 32; i++) assert.equal(noisy.add({...world(i),sensor_speed_mps:.4},source), undefined);
  const measured = noisy.add(world(32), source);
  assert.equal(measured.input.frames[0].exposure_tick, 64);
  assert.equal(measured.input.frames[15].sensor_speed_mps, .4);
  assert.equal(measured.source.speed_noise_std_mps, .15);
  // A 32 Hz step consumes seven or eight whole solver periods. The
  // horizon ends on tick +205. Generate the fixture in integer units.
  function synced(i) {
    const at = (tick) => .5 + Math.floor((125*tick+8)/16) / 250;
    const tick = i*4, end = tick+205;
    return world(i, {world_clock:'rounded-4ms', t:at(tick), through_tick:end, through_s:end/32,
      through_world_s:at(end), reading_dt_s:at(end)-at(end-1)});
  }
  for (const bad of [{world_clock:'other'}, {world_clock:null}, {through_tick:204},
    {through_world_s:6.904}, {reading_dt_s:.028}]) {
    const row = synced(0);
    Object.assign(row.world_safety,bad);
    assert.throws(() => new EyeTrajectoryWindows(1,false,true).add(row), /world-safety/);
  }
  for (const change of ['missing step', 'clock switch']) {
    const buffer = new EyeTrajectoryWindows(1,false,true);
    let complete;
    for (let i=0; i<=24; i++) {
      const f = change === 'clock switch' && i < 8 ? world(i) : synced(i);
      if (change === 'missing step' && i >= 8) {
        f.world_safety.t -= .004;
        f.world_safety.through_world_s -= .004;
      }
      complete = buffer.add(f);
      if (i < 24) assert.equal(complete, undefined);
    }
    assert.equal(complete.input.frames[0].exposure_tick, 32);
    assert.equal(complete.world_safety.frames[0].world_clock, 'rounded-4ms');
  }
  for (const change of ['world clock', 'fixture geometry', 'world build']) {
    const reset = new EyeTrajectoryWindows(1, false, true);
    let restarted;
    for (let i = 0; i < 25; i++) {
      const row = world(i);
      if (i >= 8) {
        if (change === 'world clock') { row.world_safety.t += .032; row.world_safety.through_world_s += .032; }
        if (change === 'fixture geometry') row.world_safety.fixture_geometry = 'cad-twins';
        if (change === 'world build') row.world_safety.world_build++;
      }
      restarted = reset.add(row);
      if (i < 24) assert.equal(restarted, undefined, change);
    }
    assert.equal(restarted.input.frames[0].exposure_tick, 32, change);
  }
  const legacy = new EyeTrajectoryWindows(1);
  for (let i = 0; i < 16; i++) legacy.add(world(i));
  assert(!('world_safety' in legacy.add(world(16))));
  const url = new URL('http://localhost/kitchen/?robot=g1');
  selectSafetyWorld(url, 'g1-01');
  assert.equal(url.searchParams.get('physics'), 'world');
  assert.equal(url.searchParams.get('worldThread'), 'page');
  for (const query of ['physics=planar','worldThread=worker']) {
    assert.throws(() => selectSafetyWorld(new URL('http://localhost/?'+query),'g1-01'), /requires/);
  }
  assert.throws(() => selectSafetyWorld(url,''), /requires/);
});

test('watchRuntimeErrors surfaces both stats.error and stats.checkpointError and respects accepting flag', async () => {
  const seen = [];
  const fakePage = (stats) => ({
    async waitForFunction(fn) {
      const prev = globalThis.window;
      globalThis.window = { __KITCHEN_DEMO__: { getStats: () => stats } };
      try {
        const val = fn();
        return { async jsonValue() { return val; } };
      } finally {
        if (prev === undefined) delete globalThis.window;
        else globalThis.window = prev;
      }
    },
  });

  await watchRuntimeErrors(fakePage({ error: 'fatal sim error', checkpointError: null }), 1000, () => true, e => seen.push(e.message));
  await watchRuntimeErrors(fakePage({ error: null, checkpointError: 'BADAS device lost' }), 1000, () => true, e => seen.push(e.message));
  await watchRuntimeErrors(fakePage({ error: 'late error after stop', checkpointError: null }), 1000, () => false, e => seen.push(e.message));
  assert.deepEqual(seen, ['fatal sim error', 'BADAS device lost']);
});

test('verify_badas_quantization serve excludes 404s from transfers and survives mid-stream errors without throwing', async () => {
  const dir = mkdtempSync(join(tmpdir(), 'badas-quant-serve-'));
  const okPath = join(dir, 'ok.bin');
  writeFileSync(okPath, Buffer.alloc(1024, 7));
  const transfers = [];
  const server = serveQuantization({ candidate: dir }, transfers);
  try {
    await new Promise(resolve => server.listen(0, '127.0.0.1', resolve));
    const base = `http://127.0.0.1:${server.address().port}`;

    const miss = await fetch(`${base}/candidate/missing.bin`);
    assert.equal(miss.status, 404);
    await miss.arrayBuffer();
    assert.deepEqual(transfers, []);

    const hit = await fetch(`${base}/candidate/ok.bin`);
    assert.equal(hit.status, 200);
    const body = new Uint8Array(await hit.arrayBuffer());
    assert.equal(body.byteLength, 1024);
    assert.deepEqual(transfers, [{ root: 'candidate', url: 'ok.bin', bytes: 1024 }]);

    // Directory target fails on read after stream opens; must return 404 cleanly without polluting transfers.
    mkdirSync(join(dir, 'dir_entry'));
    const dirRes = await fetch(`${base}/candidate/dir_entry`);
    assert.equal(dirRes.status, 404);
    await dirRes.arrayBuffer();
    assert.equal(transfers.length, 1);
  } finally {
    server.close();
  }
});
