/** Record real robot-eye RGB inputs and later executed motion at the same camera clock. */
import { createHash, randomUUID } from 'node:crypto';
import { closeSync, mkdirSync, openSync, readFileSync, statSync, writeFileSync } from 'node:fs';
import { createRequire } from 'node:module';
import { join, resolve } from 'node:path';
import { pathToFileURL } from 'node:url';
import { isDeepStrictEqual, parseArgs } from 'node:util';

const fps = 8, clipLength = 16, width = 256, height = 256;
const rgbLength = width * height * 3;
const usage = [
  'Record RGB and future accepted chassis motion from a running FrankenRobotics kitchen.',
  'From the repository root, run (cd web && bun install --frozen-lockfile) and install Google Chrome.',
  'Start the local kitchen using the instructions in web/README.md, or pass its existing URL.',
  'node tools/kitchen_demo/capture_eye_trajectory.mjs --out clips.jsonl [--url <kitchen-url>] [--seed N] [--robot-id <exact-id>] [--clips 1] [--future-frames 8] [--timeout-s SECONDS]',
  'Each JSONL record contains 16 original 256x256 RGB frames at 8 Hz, followed by the requested number of future poses in the final input chassis frame.',
  'Add --calibration-dir DIR for a private paired-replay JSON manifest and NumPy RGB per clip. For an actual replay add --replay-of REFERENCE.json.',
  'Add --world-safety --robot-id ID to collect signed 6.4-second paths, footprint clearance and sampled bumper contacts for each input frame. This selects synchronized in-page FrankenSim world physics.',
  'Add --speed-source odometry to measure loaded-foot or wheel motion. With --robot-id it selects that camera in lockstep.',
  'Optional --speed-noise-std-mps S adds seeded odometry noise. Default speed is ground truth.',
  'The default timeout is 300 seconds with --world-safety and 120 seconds otherwise. A timeout keeps complete records in the new output file and exits with failure.',
].join('\n');

function positiveInteger(value, name, limit) {
  const n = Number(value);
  if (!Number.isSafeInteger(n) || n < 1 || n > limit) {
    throw new Error(name + ' must be an integer from 1 to ' + limit);
  }
  return n;
}

function sampledSafety(frame) {
  const { shield_active, clearance_m, bumper_force_n, applied_frame_seq } = frame;
  if ([shield_active, clearance_m, bumper_force_n, applied_frame_seq].every((v) => v === undefined)) return;
  if (
    typeof shield_active !== 'boolean' || !Number.isFinite(clearance_m) || !Number.isFinite(bumper_force_n) ||
    !Number.isSafeInteger(applied_frame_seq)
  ) throw new Error('Invalid sampled kitchen safety metadata');
  return { shield_active, clearance_m, bumper_force_n, applied_frame_seq };
}

// Older sites expose just the last solver sample. Never mix it with substep peaks in one input window.
function checkBumper(s) {
  const hasPeak = 'contact_peak_n' in s;
  const integrated = 'contact_impulse_ns' in s || 'substep_s' in s;
  if (s.contact_n < 0 || (hasPeak && (!Number.isFinite(s.contact_peak_n) || s.contact_peak_n < s.contact_n)) ||
      ('moving_box_support' in s && (typeof s.moving_box_support !== 'boolean' || !integrated)) ||
      (integrated && (!hasPeak || !Number.isFinite(s.contact_impulse_ns) || s.contact_impulse_ns < 0 ||
        !Number.isFinite(s.substep_s) || s.substep_s <= 0 || s.substep_s > s.reading_dt_s))) {
    throw new Error('Invalid world-safety bumper or moving fixture metadata');
  }
}

function futureTrajectory(origin, frames) {
  const cos = Math.cos(origin.yaw_rad), sin = Math.sin(origin.yaw_rad);
  let previous = origin.yaw_rad, turn = 0;
  return frames.map((f) => {
    const dx = f.x_m - origin.x_m, dy = f.y_m - origin.y_m;
    turn += Math.atan2(Math.sin(f.yaw_rad - previous), Math.cos(f.yaw_rad - previous));
    previous = f.yaw_rad;
    return {
      exposure_tick: f.exposure_tick,
      capture_time_s: f.capture_time_s,
      dt_s: f.capture_time_s - origin.capture_time_s,
      forward_m: dx * cos + dy * sin,
      left_m: -dx * sin + dy * cos,
      yaw_rad: turn,
      sampled_safety: sampledSafety(f),
    };
  });
}

// Match web/src/kitchen/world_clock.ts. The native origin includes settling
// and can change on rebuild, so compare elapsed times within one build.
function worldBoundary(s) {
  return Math.floor((s + 1e-10) * 250 + .5) / 250;
}

function completeWorldClock(s) {
  const ticks = s.through_tick - s.exposure_tick, elapsed = s.through_world_s - s.t;
  if (s.t < 0 || ticks <= 0 || Math.abs(s.through_s - s.capture_time_s - ticks / 32) > 1e-9 ||
      elapsed < 6.4 - 1e-9 || elapsed >= 6.4 + s.reading_dt_s - 1e-9) return false;
  if (s.world_clock === undefined) {
    return Math.abs(s.reading_dt_s - 1/32) <= .002000001 && Math.abs(elapsed - ticks*s.reading_dt_s) <= 1e-7;
  }
  const end = worldBoundary(s.through_s);
  return s.world_clock === 'rounded-4ms' &&
    Math.abs(end - worldBoundary(s.through_s - 1/32) - s.reading_dt_s) <= 1e-9 &&
    Math.abs(end - worldBoundary(s.capture_time_s) - elapsed) <= 1e-7;
}

function consecutiveWorldClock(last, now) {
  if (now.world_clock !== last.world_clock) return false;
  if (now.world_clock === undefined) {
    return Math.abs(now.reading_dt_s - last.reading_dt_s) <= 1e-9 &&
      Math.abs(now.t - last.t - 4 * now.reading_dt_s) <= 1e-7;
  }
  const elapsed = worldBoundary(now.capture_time_s) - worldBoundary(last.capture_time_s);
  return Math.abs(now.t - last.t - elapsed) <= 1e-7;
}

export class EyeTrajectoryWindows {
  constructor(futureFrames = 8, calibrated = false, worldSafety = false) {
    this.futureFrames = positiveInteger(futureFrames, 'future frames', 128);
    this.calibrated = calibrated;
    this.worldSafety = worldSafety;
    this.cameras = new Map();
  }

  add(f, source) {
    if (
      !f || typeof f.robot_id !== 'string' || !f.robot_id || !Number.isSafeInteger(f.generation) ||
      f.generation < 0 ||
      !Number.isSafeInteger(f.exposure_tick) || f.exposure_tick < 0 ||
      ![f.capture_time_s, f.x_m, f.y_m, f.yaw_rad, f.sensor_speed_mps].every(Number.isFinite) ||
      f.capture_time_s < 0 || f.sensor_speed_mps < 0 ||
      f.width !== width || f.height !== height || typeof f.rgb_base64 !== 'string' ||
      f.rgb_base64.length !== 4 * rgbLength / 3 || Buffer.from(f.rgb_base64, 'base64').length !== rgbLength
    ) {
      throw new Error('Invalid RGB exposure, accepted pose, or exposure clock');
    }
    sampledSafety(f);
    const odometry = source?.speed_source === 'odometry';
    if (odometry ? !['wheel', 'stance-foot'].includes(source.speed_estimator) ||
        !Number.isFinite(source.speed_noise_std_mps) || source.speed_noise_std_mps < 0 ||
        !Number.isInteger(source.speed_noise_seed) || source.speed_noise_seed < 0 || source.speed_noise_seed > 0xffffffff ||
        source.speed_noise_seed !== (source.patrol_world?.seed ?? 0) ||
        this.worldSafety && source.speed_estimator !== 'stance-foot'
      : (source?.speed_source !== undefined && source.speed_source !== 'ground-truth') ||
        source?.speed_estimator !== undefined || source?.speed_noise_std_mps !== undefined || source?.speed_noise_seed !== undefined) {
      throw new Error('Invalid camera speed provenance');
    }
    if (this.worldSafety) {
      const s = f.world_safety;
      if (!s || s.robot_id !== f.robot_id || s.generation !== f.generation || s.exposure_tick !== f.exposure_tick ||
          !['cad-twins', 'fixture-boxes'].includes(s.fixture_geometry) ||
          s.capture_time_s !== f.capture_time_s || s.x !== f.x_m || s.y !== f.y_m || Math.abs(s.yaw - f.yaw_rad) > 1e-9 ||
          !Number.isSafeInteger(s.world_build) || s.world_build < 1 || !Number.isSafeInteger(s.through_tick) ||
          ![s.t, s.yaw, s.through_s, s.through_world_s, s.reading_dt_s, s.contact_n, s.clearance_m, s.vx, s.vy, s.wz].every(Number.isFinite) ||
          !completeWorldClock(s) ||
          (!odometry && Math.abs(f.sensor_speed_mps - Math.hypot(s.vx, s.vy)) > 1e-6) ||
          !Array.isArray(s.future) || s.future.length !== 64 || !s.future.every(p => finiteVector(p, 3))) {
        throw new Error('--world-safety requires a supported synchronous world robot and a complete matching 6.4-second safety horizon');
      }
      checkBumper(s);
      if ('label_spec' in s) {
        const spec = s.label_spec;
        if (typeof spec?.id !== 'string' || !/^kitchen-safety-labels\/[1-9][0-9]*$/.test(spec.id) ||
            typeof spec.b3 !== 'string' || !/^[0-9a-f]{64}$/.test(spec.b3)) {
          throw new Error('Invalid safety label specification');
        }
        // A producer can reuse its metadata object. Snapshot it at the exposure.
        f = {...f, world_safety: {...s, label_spec: {id: spec.id, b3: spec.b3}}};
      }
      if (source?.world_physics?.moving_box_support !== s.moving_box_support) {
        throw new Error('World source and exposure disagree about moving fixture support');
      }
      const digest = source?.world_physics?.world_sha256;
      if (('moving_box_support' in s || digest !== undefined) &&
          (typeof digest !== 'string' || !/^[0-9a-f]{64}$/.test(digest))) {
        throw new Error('Missing or invalid world WASM digest');
      }
    }
    if (source && source.generation !== f.generation) throw new Error('Camera source generation differs from its exposure');
    let stream = this.cameras.get(f.robot_id);
    if (stream && f.generation < stream.generation) return;
    if (!stream || f.generation > stream.generation) {
      stream = { generation: f.generation, frames: [], lastTick: -1, lastTime: -1 };
      this.cameras.set(f.robot_id, stream);
    }
    if (f.exposure_tick <= stream.lastTick || f.capture_time_s <= stream.lastTime) return;
    const old = stream.source;
    if (source?.renderer !== old?.renderer || source?.scene !== old?.scene || source?.physics !== old?.physics ||
        source?.speed_source !== old?.speed_source || source?.speed_estimator !== old?.speed_estimator ||
        source?.speed_noise_std_mps !== old?.speed_noise_std_mps || source?.speed_noise_seed !== old?.speed_noise_seed ||
        !isDeepStrictEqual(source?.patrol_world, old?.patrol_world) ||
        source?.camera_mode !== old?.camera_mode || source?.camera_model !== old?.camera_model || source?.timing !== old?.timing ||
        f.exposure_tick !== stream.lastTick + 4 || Math.abs(f.capture_time_s - stream.lastTime - 1 / fps) > 1e-6) {
      stream.frames = [];
    }
    if (this.worldSafety) {
      const now = f.world_safety, last = stream.world;
      if (!last || now.world_build !== last.world_build || now.fixture_geometry !== last.fixture_geometry ||
          now.moving_box_support !== last.moving_box_support || ('contact_peak_n' in now) !== ('contact_peak_n' in last) ||
          ('contact_impulse_ns' in now) !== ('contact_impulse_ns' in last) ||
          now.body_model !== last.body_model ||
          !isDeepStrictEqual(now.label_spec, last.label_spec) ||
          !isDeepStrictEqual(source?.world_physics, old?.world_physics) ||
          !consecutiveWorldClock(last, now)) stream.frames = [];
      stream.world = now;
    }
    stream.source = source;
    stream.lastTick = f.exposure_tick;
    stream.lastTime = f.capture_time_s;
    // Future RGB is never written into an input or used to calculate its label.
    const { rgb_base64, ...pose } = f;
    stream.frames.push(stream.frames.length < clipLength ? { ...pose, rgb_base64 } : pose);
    if (stream.frames.length < clipLength + this.futureFrames) return;

    const sequence = stream.frames;
    stream.frames = [];
    const origin = sequence[clipLength - 1];
    return {
      schema: 'frankenrobotics.kitchen.eye-trajectory.v1',
      reality: 'no-claim',
      ...(this.worldSafety && origin.world_safety.label_spec && {label_spec: origin.world_safety.label_spec}),
      robot_id: f.robot_id,
      generation: f.generation,
      ...(source && {source}),
      ...(this.calibrated && {calibrations: sequence.slice(0, clipLength).map(row => row.calibration)}),
      ...(this.worldSafety && {world_safety: {
        source: 'frankensim-world', world_thread: 'page', fixture_geometry: origin.world_safety.fixture_geometry,
        frame: 'forward-left-yaw at each input exposure',
        horizon_s: 6.4, trajectory_dt_s: .1, camera_tick_dt_s: 1 / 32,
        clock: 'Path, contacts and t use native world seconds. capture_time_s and through_s use the kitchen camera clock.',
        ...('moving_box_support' in origin.world_safety && {moving_box_support: origin.world_safety.moving_box_support}),
        ...(origin.world_safety.body_model && {body_model: origin.world_safety.body_model}),
        geometry: (origin.world_safety.body_model === 'posed-solids'
          ? 'The robot’s posed links and carried load against fixture boxes, room boundaries, staff discs and the other ' +
            'robots’ discs in plan view. disc_clearance_m and disc_ttc_s are the catalog disc’s.'
          : 'Robot and staff discs against fixture boxes and room boundaries in plan view.') +
          (!('moving_box_support' in origin.world_safety) ? '' :
            ' Patrol clearance and TTC use accepted rack and door motion. ' + (origin.world_safety.moving_box_support
              ? 'The native solver supports the same moving boxes.'
              : 'Legacy native contacts use the rack destination or swept door box.')),
        contacts: 'contact_peak_n' in origin.world_safety
          ? 'Collision labels use the peak non-self pair force across the tick’s substeps. contact_n is the final substep.'
          : 'Only the outer bumper sample is available. Intervening contacts are unobserved.',
        frames: sequence.slice(0, clipLength).map(row => row.world_safety),
      }}),
      input: {
        format: 'rgb8-top-down-row-major-base64',
        width,
        height,
        fps,
        frames: sequence.slice(0, clipLength).map((
          { exposure_tick, capture_time_s, rgb_base64, sensor_speed_mps },
        ) => ({ exposure_tick, capture_time_s, rgb_base64, sensor_speed_mps })),
      },
      label: {
        scope: 'Executed simulator chassis motion under the active controller and collisions',
        frame:
          'Origin and axes fixed to the last input chassis pose. Forward and left in metres, counterclockwise yaw in radians.',
        sampled_safety_scope:
          'Instantaneous observations at listed camera times. Intervening contacts and continuous time to collision are unobserved.',
        origin: {
          sampled_safety: sampledSafety(origin),
          exposure_tick: origin.exposure_tick,
          capture_time_s: origin.capture_time_s,
          x_m: origin.x_m,
          y_m: origin.y_m,
          yaw_rad: origin.yaw_rad,
        },
        future: futureTrajectory(origin, sequence.slice(clipLength)),
      },
    };
  }
}

function finiteVector(v, length) {
  return Array.isArray(v) && v.length === length && v.every(Number.isFinite);
}

function rigidPose(v) {
  return finiteVector(v, 7) && Math.abs(Math.hypot(...v.slice(3)) - 1) < 1e-6;
}

// A NumPy v1 uint8 array. The newline terminates the ASCII dictionary at a 64-byte boundary.
function numpyRgb(frames) {
  const dict = `{'descr': '|u1', 'fortran_order': False, 'shape': (${frames.length}, ${height}, ${width}, 3), }`;
  const size = Math.ceil((10 + dict.length + 1) / 64) * 64;
  const header = Buffer.alloc(size, 0x20);
  header.set([0x93, 78, 85, 77, 80, 89, 1, 0]);
  header.writeUInt16LE(size - 10, 8);
  header.write(dict, 10, 'ascii');
  header[size - 1] = 10;
  return Buffer.concat([header, ...frames.map(f => Buffer.from(f.rgb_base64, 'base64'))]);
}

export function writeCalibratedRecording(dir, clip, calibrations, scene, replayOf) {
  if (typeof scene !== 'string' || !scene || calibrations.length !== clipLength) throw new Error('Missing camera scene or exposures');
  const frames = clip.input.frames;
  const intrinsics = calibrations[0]?.intrinsics;
  if (!finiteVector(intrinsics, 4) || intrinsics[0] <= 0 || intrinsics[1] <= 0 ||
      intrinsics[2] < 0 || intrinsics[2] >= width || intrinsics[3] < 0 || intrinsics[3] >= height) {
    throw new Error('Invalid exposure pinhole calibration');
  }
  const exposures = calibrations.map((c, i) => {
    if (!finiteVector(c?.intrinsics, 4) || !c.intrinsics.every((v, j) => v === intrinsics[j]) ||
        !rigidPose(c.body_from_camera) || !rigidPose(c.world_from_body) ||
        !Number.isFinite(frames[i].sensor_speed_mps) || frames[i].sensor_speed_mps < 0) {
      throw new Error('Camera calibration changed or measured odometry was invalid within a clip');
    }
    return {time_s: frames[i].capture_time_s, speed_mps: frames[i].sensor_speed_mps, exposure_tick: frames[i].exposure_tick,
      world_from_body: c.world_from_body, body_from_camera: c.body_from_camera};
  });
  const id = randomUUID();
  const file = id + '.npy';
  const pixels = numpyRgb(frames);
  const manifest = {
    source: replayOf ? 'simulation-replay' : 'simulation-camera', capture_id: id,
    ...(clip.source?.patrol_world && {patrol_world: clip.source.patrol_world}),
    ...(clip.source?.speed_source === 'odometry' && {speed_estimator: clip.source.speed_estimator,
      speed_noise_seed: clip.source.speed_noise_seed, speed_noise_std_mps: clip.source.speed_noise_std_mps}),
    ...(replayOf && {replay_of_sha256: replayOf}),
    world_frame: scene, body_frame: 'base_link', robot_id: clip.robot_id, generation: clip.generation,
    speed_source: 'simulator-odometry', camera: {width, height, intrinsics}, exposures,
    rgb: {path: file, sha256: createHash('sha256').update(pixels).digest('hex')},
  };
  mkdirSync(dir, {recursive: true, mode: 0o700});
  const options = {flag: 'wx', mode: 0o600};
  writeFileSync(join(dir, file), pixels, options);
  const path = join(dir, id + '.json');
  writeFileSync(path, JSON.stringify(manifest) + '\n', options);
  return path;
}

export function replayReference(path) {
  const info = statSync(path);
  if (!info.isFile() || info.size > 1024 * 1024) throw new Error('Expected a recording manifest of at most 1 MiB');
  const data = readFileSync(path);
  const ref = JSON.parse(data);
  if (!['simulation-camera', 'physical-camera'].includes(ref?.source) || typeof ref.capture_id !== 'string' || !ref.capture_id) {
    throw new Error('Expected an identified physical-camera or simulation-camera reference manifest');
  }
  return createHash('sha256').update(data).digest('hex');
}

export function selectSafetyWorld(url, robotId) {
  if (!robotId) throw new Error('--world-safety requires --robot-id for one recorded eye');
  for (const [key, value] of [['physics', 'world'], ['worldThread', 'page']]) {
    if (url.searchParams.has(key) && url.searchParams.get(key) !== value) {
      throw new Error('--world-safety requires ' + key + '=' + value + ' to match the rendered body to each completed world step');
    }
    url.searchParams.set(key, value);
  }
}

export function watchRuntimeErrors(page, timeout, isAccepting, onError) {
  return page.waitForFunction(
    () => {
      const stats = window.__KITCHEN_DEMO__?.getStats();
      return stats?.error || stats?.checkpointError || false;
    },
    undefined,
    { timeout },
  )
    .then(handle => handle.jsonValue())
    .then(message => { if (isAccepting()) onError(new Error(String(message))); })
    .catch(error => { if (isAccepting()) onError(error); });
}

async function main() {
  const { values } = parseArgs({
    options: {
      help: { type: 'boolean' },
      out: { type: 'string' },
      'calibration-dir': { type: 'string' },
      'replay-of': { type: 'string' },
      'world-safety': { type: 'boolean' },
      'speed-source': { type: 'string' },
      'speed-noise-std-mps': { type: 'string' },
      url: { type: 'string', default: 'http://127.0.0.1:18795/kitchen/?scenario=patrol&robot=optimus' },
      seed: {type: 'string'},
      'robot-id': { type: 'string' },
      clips: { type: 'string', default: '1' },
      'future-frames': { type: 'string', default: '8' },
      'timeout-s': { type: 'string' },
    },
  });
  if (values.help) {
    console.log(usage);
    return;
  }
  if (!values.out) throw new Error(usage);
  const url = new URL(values.url);
  if (values['speed-source'] !== undefined) url.searchParams.set('speed_source', values['speed-source']);
  if (values['speed-noise-std-mps'] !== undefined) url.searchParams.set('speed_noise_std_mps', values['speed-noise-std-mps']);
  const speedSource = url.searchParams.get('speed_source') ?? 'ground-truth';
  const noise = url.searchParams.get('speed_noise_std_mps') ?? '0';
  if (!['ground-truth','odometry'].includes(speedSource) || !noise.trim() || !Number.isFinite(Number(noise)) ||
      Number(noise) < 0 || (Number(noise) > 0 && speedSource !== 'odometry')) throw Error('Invalid speed source or noise');
  if (speedSource === 'odometry' && values['robot-id']) {
    for (const [key, value] of [['evaluation', 'lockstep'], ['cameras', 'selected']]) {
      if (url.searchParams.has(key) && url.searchParams.get(key) !== value) {
        throw Error('Single-robot odometry capture requires ' + key + '=' + value);
      }
      url.searchParams.set(key, value);
    }
  }
  if (values.seed !== undefined) url.searchParams.set('seed', values.seed);
  if (url.searchParams.has('seed')) {
    if (url.searchParams.has('scenario') && url.searchParams.get('scenario') !== 'patrol') throw Error('A patrol seed requires scenario=patrol');
    url.searchParams.set('scenario', 'patrol');
  }
  if (values['world-safety']) selectSafetyWorld(url, values['robot-id']);
  if (url.searchParams.has('seed')) url.searchParams.set('worldThread','page');
  if (!['http:', 'https:'].includes(url.protocol)) throw new Error('Expected an HTTP kitchen URL');
  const count = positiveInteger(values.clips, 'clips', 10000);
  const timeout = positiveInteger(values['timeout-s'] ?? (values['world-safety'] ? 300 : 120), 'timeout seconds', 3600) * 1000;
  const dir = values['calibration-dir'];
  if (values['replay-of'] && !dir) throw new Error('--replay-of requires --calibration-dir');
  const replayOf = values['replay-of'] ? replayReference(values['replay-of']) : undefined;
  const windows = new EyeTrajectoryWindows(values['future-frames'], Boolean(dir), values['world-safety']);
  const manifests = [];
  const { chromium } = createRequire(new URL('../../web/package.json', import.meta.url))('playwright-core');
  const browser = await chromium.launch({
    channel: 'chrome',
    headless: true,
    args: [
      ...(process.platform === 'darwin' ? ['--use-gl=angle', '--use-angle=metal'] : []),
      '--enable-gpu',
      '--enable-unsafe-webgpu',
      '--ignore-gpu-blocklist',
    ],
  });
  let fd, timer, recordedSource, recordedSpec, written = 0, accepting = true;
  try {
    const page = await browser.newPage();
    let resolveDone, rejectDone;
    const done = new Promise((yes, no) => {
      resolveDone = yes;
      rejectDone = no;
    });
    done.catch(() => {}); // A startup error can reach the callback before navigation returns.
    // Hash the response this page loaded. A second fetch could observe a newer deployment.
    const worlds = [];
    if (values['world-safety']) page.on('response', response => {
      if (new URL(response.url()).pathname === '/kitchen/world/frob_kitchen_world_bg.wasm' && response.ok()) {
        worlds.push(response.body().then(bytes => createHash('sha256').update(bytes).digest('hex')).catch(rejectDone));
      }
    });
    await page.exposeFunction('recordKitchenExposure', async (sample, source) => {
      if (!accepting || written >= count || values['robot-id'] && sample.robot_id !== values['robot-id']) return;
      try {
        if ((source?.speed_source ?? 'ground-truth') !== speedSource || (source?.speed_noise_std_mps ?? 0) !== Number(noise)) {
          throw Error('Requested speed source or noise did not reach the recorded camera');
        }
        if (values['world-safety'] && sample.world_safety) {
          if (worlds.length !== 1) throw Error('Expected one loaded kitchen world WASM response');
          const world_sha256 = await worlds[0];
          if (!world_sha256 || !accepting || written >= count) return;
          const {fixture_geometry, moving_box_support} = sample.world_safety;
          source = {...source, world_physics: {solver: 'frankensim-world', thread: 'page', fixture_geometry, world_sha256,
            ...(moving_box_support !== undefined && {moving_box_support})}};
        }
        const record = windows.add(sample, source);
        if (!record) return;
        if (url.searchParams.get('scenario') === 'patrol') {
          const member = record.source?.patrol_world;
          const expected = url.searchParams.has('seed') ? Number(url.searchParams.get('seed')) : null;
          if (member?.seed !== expected || !/^[a-f0-9]{64}$/.test(member?.family_sha256)) throw Error('Missing patrol family provenance');
        }
        const {calibrations, ...clip} = record;
        if (values['world-safety'] && (!clip.label_spec || (written && !isDeepStrictEqual(clip.label_spec, recordedSpec)))) {
          throw Error('Missing or changed safety label specification in world capture');
        }
        fd ??= openSync(values.out, 'wx', 0o600);
        if (dir) manifests.push(resolve(writeCalibratedRecording(dir, clip, calibrations, source.scene, replayOf)));
        writeFileSync(fd, JSON.stringify(clip) + '\n');
        recordedSource = clip.source;
        recordedSpec = clip.label_spec;
        written++;
        if (written === count) resolveDone();
      } catch (e) {
        accepting = false;
        rejectDone(e);
      }
    });
    await page.addInitScript(({calibrated, worldSafetyRobot}) => {
      window.__KITCHEN_RGB_EXPOSURE__ = (sample) => {
        if (sample.exposure_tick === 0) return;
        let source = sample.source;
        if (!source) {
          // Older kitchens expose backend metadata only when they deliver the sample.
          const stats = window.__KITCHEN_DEMO__.getStats();
          source = {
            generation: sample.generation,
            scene: stats.sceneId,
            renderer: stats.renderer,
            physics: stats.physicsBackend,
            camera_mode: stats.wmMode,
            camera_model: stats.wmSource,
            timing: 'delivery',
          };
        } else source = {...source, timing: 'exposure'};
        void window.recordKitchenExposure(sample, source);
      };
      window.__KITCHEN_RGB_EXPOSURE__.calibrated = calibrated;
      window.__KITCHEN_RGB_EXPOSURE__.worldSafetyRobot = worldSafetyRobot;
    }, {calibrated: Boolean(dir), worldSafetyRobot: values['world-safety'] ? values['robot-id'] : undefined});
    page.on('pageerror', rejectDone);
    timer = setTimeout(
      () => rejectDone(new Error('Capture timed out with ' + written + '/' + count + ' complete clips')),
      timeout,
    );
    await page.goto(url.href, { waitUntil: 'domcontentloaded', timeout });
    await page.waitForFunction(
      () => {
        const stats = window.__KITCHEN_DEMO__?.getStats();
        return stats?.error || stats?.checkpointError || stats?.renderReady;
      },
      undefined,
      { timeout },
    );
    const startupError = await page.evaluate(() => {
      const stats = window.__KITCHEN_DEMO__.getStats();
      return stats.error || stats.checkpointError || null;
    });
    if (startupError) throw new Error('Kitchen initialization failed: ' + startupError);
    // Any post-startup fatal simulation or BADAS checkpoint error stops exposures across all speed modes.
    void watchRuntimeErrors(page, timeout, () => accepting, rejectDone);
    if (values['world-safety'] || (speedSource === 'odometry' && values['robot-id'])) {
      await page.evaluate(async ({id, safety}) => {
        const kitchen = window.__KITCHEN_DEMO__;
        const robot = kitchen.getLatestState().robots.find(r => r.id === id);
        if (!robot) throw Error('Unknown camera robot ' + id);
        if (safety && !['optimus', 'quad-arm', 'g1'].includes(robot.archetype_id)) {
          throw new Error('Selected eye requires an Optimus, arm dog or G1 in the current FrankenSim world roster: ' + id);
        }
        if (kitchen.getStats().focalRobot !== id) await kitchen.selectFocal(id);
      }, {id: values['robot-id'], safety: values['world-safety']});
    }
    await done;
    console.log(JSON.stringify({ output: resolve(values.out), clips: written, source: recordedSource,
      reality: 'no-claim', label_spec: recordedSpec, ...(dir && {manifests}) }));
  } finally {
    accepting = false;
    clearTimeout(timer);
    if (fd !== undefined) closeSync(fd);
    await browser.close();
  }
}

if (process.argv[1] && import.meta.url === pathToFileURL(resolve(process.argv[1])).href) {
  main().catch((e) => {
    console.error(e.message);
    process.exitCode = 1;
  });
}
