/** Compare the real browser worker on matching RGB clips, with measured sensor speed.
 * Pass --capture from capture_eye_trajectory.mjs, --source <FP32>, --candidate <packed>.
 * A captured worker wire stream may instead be paired with its --predictions file.
 */
import assert from 'node:assert/strict';
import {execFileSync} from 'node:child_process';
import {createHash} from 'node:crypto';
import {createReadStream} from 'node:fs';
import {readFile} from 'node:fs/promises';
import {createServer} from 'node:http';
import {createRequire} from 'node:module';
import {join, resolve} from 'node:path';
import {createInterface} from 'node:readline';
import {fileURLToPath, pathToFileURL} from 'node:url';
import {parseArgs} from 'node:util';

const fp32 = '18889600c80a136f3fc54ce32e39c4151d37d20e89d4ffb3ae6c7dc9330320d6';
const web = fileURLToPath(new URL('../../web/', import.meta.url));
const mean = values => values.reduce((a, b) => a + b, 0) / values.length;
// lie_fleet uses < .35 for clear paths and > .65 for visual braking.
const band = risk => risk > 0.65 ? 2 : risk >= 0.35 ? 1 : 0;

function checkPrediction(p) {
  assert.match(p.clip_blake3, /^[0-9a-f]{64}$/);
  assert.equal(p.model_id, 'empiricearth/badas-3.0@3.10.0');
  assert.equal(p.model_source, 'badas3-webgpu');
  assert.equal(p.speed_source, 'sensor');
  assert.ok([p.speed_mps, p.capture_time_s, p.visual_speed_mps, p.collision_risk].every(Number.isFinite));
  assert.ok(p.collision_risk >= 0 && p.collision_risk <= 1);
  const {trajectory_mode_probs: probs, trajectory_best_mode: best} = p;
  assert.equal(probs.length, 6);
  assert.ok(probs.every(x => Number.isFinite(x) && x >= 0 && x <= 1));
  assert.ok(Math.abs(probs.reduce((a, b) => a + b) - 1) < 1e-4);
  assert.ok(Number.isInteger(best) && probs[best] === Math.max(...probs));
  assert.equal(p.trajectory_xy.length, 6);
  for (const path of p.trajectory_xy) {
    assert.equal(path.length, 64);
    assert.ok(path.every(point => point.length === 2 && point.every(Number.isFinite)));
  }
  assert.equal(p.control_dt_s, 0.1);
  assert.equal(p.control_plan.length, 64);
  assert.ok(p.control_plan.every(step => step.target_speed_mps >= 0 &&
    [step.accel_mps2, step.steering_rad, step.target_speed_mps].every(Number.isFinite)));
}

export function comparePredictions(reference, results) {
  assert.ok(reference.length && reference.length === results.length, 'Need paired predictions');
  const risk = [], speed = [], distances = [], variation = [], modes = [], riskDecisions = [];
  const acceleration = [], steering = [], targetSpeed = [], slowing = [], brakeChanges = [];
  let referenceBrakeSteps = 0;
  for (const [i, p] of results.entries()) {
    const r = reference[i];
    checkPrediction(r);
    checkPrediction(p);
    // Original v1 wire recordings predate per-prediction manifest identity.
    // A recording with identity must be from the pinned FP32 baseline.
    if (r.precision !== undefined || r.manifest_sha256 !== undefined) {
      assert.equal(r.precision, 'fp32');
      assert.equal(r.manifest_sha256, fp32);
    }
    for (const key of ['clip_blake3', 'speed_mps', 'model_id', 'model_source', 'capture_time_s'])
      assert.equal(p[key], r[key], 'Mismatched ' + key + ' for clip ' + i);
    modes.push(+(p.trajectory_best_mode === r.trajectory_best_mode));
    riskDecisions.push(+(band(r.collision_risk) === band(p.collision_risk)));
    risk.push(Math.abs(p.collision_risk - r.collision_risk));
    speed.push(Math.abs(p.visual_speed_mps - r.visual_speed_mps));
    variation.push(p.trajectory_mode_probs.reduce((sum, v, k) =>
      sum + Math.abs(v - r.trajectory_mode_probs[k]) / 2, 0));
    const path = p.trajectory_xy[p.trajectory_best_mode];
    const original = r.trajectory_xy[r.trajectory_best_mode];
    distances.push(mean(path.map(([x, y], k) => Math.hypot(x - original[k][0], y - original[k][1]))));
    for (const [k, step] of p.control_plan.entries()) {
      const control = r.control_plan[k];
      acceleration.push(Math.abs(step.accel_mps2 - control.accel_mps2));
      steering.push(Math.abs(step.steering_rad - control.steering_rad));
      targetSpeed.push(Math.abs(step.target_speed_mps - control.target_speed_mps));
      slowing.push(+((step.accel_mps2 < -0.5) === (control.accel_mps2 < -0.5)));
      // The fleet also checks the sign of acceleration before applying
      // the visual braking limit to a high-risk, unladen robot.
      const brake = r.collision_risk > 0.65 && control.accel_mps2 <= 0;
      if (brake) referenceBrakeSteps++;
      const compactBrake = p.collision_risk > 0.65 && step.accel_mps2 <= 0;
      if (brake !== compactBrake) {
        // Most plans never request a visual brake. Surface each change
        // instead of letting all of those clear steps hide a missed brake.
        brakeChanges.push({clip: i + 1, step: k, change: brake ? 'missed' : 'added',
          referenceAccel: control.accel_mps2, compactAccel: step.accel_mps2,
          referenceRisk: r.collision_risk, compactRisk: p.collision_risk});
      }
    }
  }
  const summary = {clips: results.length, sameMode: modes.reduce((a, b) => a + b),
    modeAgreement: mean(modes), riskDecisionAgreement: mean(riskDecisions),
    decisionAgreement: mean(modes.map((correct, i) => correct * riskDecisions[i])),
    meanModeTotalVariation: mean(variation), meanRiskDelta: mean(risk), maxRiskDelta: Math.max(...risk),
    visualSpeedMAE: mean(speed), selectedPathMeanDistanceM: mean(distances),
    worstClipMeanDistanceM: Math.max(...distances), accelerationMAE_mps2: mean(acceleration),
    steeringMAE_rad: mean(steering), targetSpeedMAE_mps: mean(targetSpeed), slowdownAgreement: mean(slowing),
    referenceBrakeSteps, visualBrakeAgreement: 1 - brakeChanges.length / acceleration.length};
  assert.ok(Object.values(summary).every(Number.isFinite), 'Invalid comparison');
  return {...summary, brakeChanges};
}

// A complete patrol has one file per robot and seed. Keep the scorer's
// normal per-batch limit, and reject repeated runs or missing windows.
export function checkPatrol(selection, runs) {
  const arm = selection.arms.find(a => a.name === 'observe');
  const pending = new Set(selection.robots.flatMap(r => selection.seeds.map(seed => r.robot_id + '/' + seed)));
  assert.equal(runs.length, pending.size, 'Expected one recording per patrol cell');
  const pixels = new Set();
  const first = runs[0]?.[0]?.identity;
  for (const run of runs) {
    assert.equal(run.length, arm.windows_per_robot);
    const start = run[0].identity;
    assert.ok(pending.delete(start.robot_id + '/' + start.patrol_seed), 'Repeated or unplanned patrol');
    for (const [i, {rgb, identity: id}] of run.entries()) {
      assert.ok(!pixels.has(rgb), 'Repeated patrol pixels');
      pixels.add(rgb);
      for (const key of ['robot_id', 'patrol_seed', 'generation', 'world_build'])
        assert.equal(id[key], start[key], 'Changed ' + key + ' during patrol');
      for (const key of ['patrol_family_sha256', 'world_sha256']) {
        assert.match(id[key], /^[0-9a-f]{64}$/);
        assert.equal(id[key], first[key], 'Mixed ' + key);
      }
      assert.deepEqual(id.active_hazards, []);
      assert.equal(id.fixture_geometry, 'cad-twins');
      assert.ok(Math.abs(id.capture_time_s - start.capture_time_s - i * selection.stride_s) < 1e-6,
        'Unexpected patrol stride');
    }
  }
}

// Use the same validated, body-relative 6.4 s future as score_eye_trajectory.
// These labels never enter the worker. Bind the scorer's second read of the
// recording to the exact RGB and exposure we are replaying.
function loadMotion(paths, windows, patrol) {
  const batches = JSON.parse(execFileSync('python3', ['-B', '-c', `
import hashlib, json, sys
from pathlib import Path
from score_eye_trajectory import constant_body_twist, rows
paths = list(map(Path, sys.argv[2:]))
batches = [[p] for p in paths] if sys.argv[1] == "patrol" else [paths]
print(json.dumps([[dict(rgb=hashlib.sha256(c.pixels).hexdigest(), identity=c.identity,
                       twist=constant_body_twist(c.twist).tolist(), stratum=c.motion["motion_stratum"],
                       xy=c.actual_xy.tolist()) for c in rows(batch)] for batch in batches], allow_nan=False))
`, patrol ? 'patrol' : 'batch', ...paths.map(p => resolve(p))], {cwd: new URL('.', import.meta.url), encoding: 'utf8', timeout: 120000,
    maxBuffer: 16 * 1024 * 1024}));
  if (patrol) checkPatrol(patrol, batches);
  const labels = batches.flat();
  assert.equal(labels.length, windows.length);
  return labels.map(({rgb, identity, xy, twist, stratum}, i) => {
    const {frames, robot_id, generation} = windows[i];
    const hash = createHash('sha256');
    for (const f of frames) hash.update(Buffer.from(f.rgb_base64, 'base64'));
    assert.equal(hash.digest('hex'), rgb);
    assert.equal(robot_id, identity.robot_id);
    assert.equal(generation, identity.generation);
    assert.equal(frames.at(-1).exposure_tick, identity.exposure_tick);
    assert.equal(frames.at(-1).capture_time_s, identity.capture_time_s);
    assert.equal(frames.at(-1).sensor_speed_mps, identity.speed_readings.at(-1).sensor_mps);
    return {xy, twist, stratum};
  });
}

export function compareMotion(reference, results, futures) {
  assert.ok(futures.length && futures.length === reference.length && futures.length === results.length);
  function score(paths) {
    const errors = paths.map((path, i) => {
      const truth = futures[i].xy;
      assert.equal(truth.length, 64);
      assert.equal(path.length, 64);
      return path.map(([x, y], j) => Math.hypot(x - truth[j][0], y - truth[j][1]));
    });
    const meanErrorM = mean(errors.map(mean)), finalErrorM = mean(errors.map(row => row.at(-1)));
    assert.ok(Number.isFinite(meanErrorM) && Number.isFinite(finalErrorM));
    return {meanErrorM, finalErrorM};
  }
  function selected(p) {
    assert.equal(p.control_dt_s, 0.1);
    return p.trajectory_xy[p.trajectory_best_mode];
  }
  const fp32 = score(reference.map(selected)), compact = score(results.map(selected));
  const constantBodyTwist = score(futures.map(f => f.twist));
  const motionCounts = {};
  for (const {stratum} of futures) motionCounts[stratum] = (motionCounts[stratum] ?? 0) + 1;
  return {fp32, compact, constantBodyTwist, motionCounts,
    withinFivePercent: compact.meanErrorM <= 1.05 * fp32.meanErrorM + 1e-9};
}

async function* records(path) {
  for await (const line of createInterface({input: createReadStream(path), crlfDelay: Infinity}))
    if (line.trim()) yield JSON.parse(line);
}

async function clipsFor(path, saved, patrol) {
  const streams = new Map(), windows = [];
  for await (const frame of records(path)) {
    if (patrol) {
      assert.equal(frame.schema, 'frankenrobotics.kitchen.eye-trajectory.v1');
      assert.ok(windows.length < patrol.arms.find(a => a.name === 'observe').windows_per_robot,
        'Too many windows in a patrol recording');
    }
    if (frame.schema === 'frankenrobotics.kitchen.eye-trajectory.v1') {
      assert.equal(frame.input.frames.length, 16);
      if (patrol) {
        assert.equal(frame.source.world_physics.solver, 'frankensim-world');
        assert.equal(frame.source.world_physics.thread, 'page');
        for (const sample of [frame.label.origin, ...frame.label.future])
          assert.equal(sample.sampled_safety.applied_frame_seq, 0, 'Expected a camera observation patrol');
      }
      windows.push({frames: frame.input.frames, robot_id: frame.robot_id, generation: frame.generation});
    } else {
      assert.equal(frame.type, 'crew_fpv');
      const id = frame.robot_id + '/' + frame.generation;
      if (!streams.has(id)) streams.set(id, new Map());
      streams.get(id).set(frame.frame_seq, frame);
    }
  }
  if (saved) {
    assert.equal(windows.length, 0);
    for await (const packet of records(saved)) {
      assert.equal(packet.type, 'crew_prediction');
      const stream = streams.get(packet.robot_id + '/' + packet.generation);
      const prediction = packet.prediction;
      const frames = Array.from({length: 16}, (_, i) => stream.get(prediction.frame_seq - 15 + i));
      assert.ok(frames.every(Boolean), 'Missing recorded exposure');
      windows.push({frames, prediction});
    }
  }
  assert.ok(windows.length, 'No recorded clips to compare');
  return windows;
}

// Serve only the worker code, its runtime and the two model directories.
export function serve(dirs, transfers) {
  return createServer((req, res) => {
    if (req.url === '/') return res.end('<!doctype html><link rel="icon" href="data:,"><title>BADAS numerical comparison</title>');
    const match = /^\/(worker\/badas-runtime|worker|source|candidate)\/([a-zA-Z0-9_-][a-zA-Z0-9_.-]*)$/.exec(req.url);
    if (!match || !Object.hasOwn(dirs, match[1])) return res.writeHead(404).end();
    res.setHeader('Content-Type', match[2].endsWith('.mjs') ? 'text/javascript' : 'application/octet-stream');
    const stream = createReadStream(join(dirs[match[1]], match[2]), {highWaterMark: 1024 ** 2});
    let errored = false;
    if (match[1] === 'source' || match[1] === 'candidate') {
      // Count actual response bodies independently of worker progress. An
      // HTTP cache hit must not mask a broken Cache Storage repair.
      res.setHeader('Cache-Control', 'no-store');
      res.on('finish', () => {
        if (!errored && res.statusCode === 200) {
          transfers.push({root: match[1], url: match[2], bytes: stream.bytesRead});
        }
      });
    }
    stream.on('error', () => {
      errored = true;
      if (res.headersSent) res.destroy();
      else res.writeHead(404).end();
    }).pipe(res);
    res.on('close', () => stream.destroy());
  });
}

async function loadWorker(page, root, digest, arithmetic) {
  return page.evaluate(async ({root, digest, arithmetic}) => {
    const start = performance.now(), downloads = [];
    window.bytes = 0;
    const worker = new Worker('/worker/badas_webgpu_worker.mjs', {type: 'module'});
    window.worker = worker;
    window.receive = () => new Promise((resolve, reject) => {
      let timer;
      function arm() {
        clearTimeout(timer);
        timer = setTimeout(() => reject(Error('BADAS worker stalled at ' +
          JSON.stringify(window.progress))), 180000);
      }
      arm();
      worker.onerror = e => { clearTimeout(timer); reject(Error(e.message)); };
      worker.onmessage = ({data}) => {
        if (data.type === 'checkpoint_progress') {
          window.progress = data;
          arm();
          if (data.stage === 'download') downloads.push(data.graph);
          if (data.stage === 'session-create' || data.stage === 'run')
            console.debug(data.stage, data.graph, Math.round(performance.now()));
          return;
        }
        if (data.type === 'loading') {
          if (data.loaded_bytes > (window.bytes ?? 0)) arm();
          window.bytes = data.loaded_bytes;
          return;
        }
        clearTimeout(timer);
        if (data.type === 'error') reject(Error(data.error));
        else if (data.type === 'crew_reject') reject(Error(data.reason));
        else resolve(data);
      };
    });
    const pending = window.receive();
    worker.postMessage({type: 'init', manifest_url: '/' + root + '/manifest.json', manifest_sha256: digest, arithmetic});
    const ready = await pending;
    if (ready.type !== 'ready' || ready.manifest_sha256 !== digest) throw Error('Unexpected model identity');
    return {loadMs: performance.now() - start, modelBytes: window.bytes, precision: ready.precision, downloads};
  }, {root, digest, arithmetic});
}

async function replay(page, root, digest, windows, arithmetic, cacheProbe, transfers) {
  function checkTransfer(expectedBytes) {
    const bodies = transfers.splice(0);
    assert.ok(bodies.every(b => b.root === root));
    const manifests = bodies.filter(b => b.url === 'manifest.json');
    assert.equal(manifests.length, 1);
    const parts = bodies.filter(b => b.url !== 'manifest.json');
    assert.equal(new Set(parts.map(p => p.url)).size, parts.length, 'Repeated model transfer');
    assert.equal(parts.reduce((sum, p) => sum + p.bytes, 0), expectedBytes);
    return {parts, manifestBytes: manifests[0].bytes};
  }
  const {downloads, ...loaded} = await loadWorker(page, root, digest, arithmetic);
  if (root === 'candidate') assert.match(loaded.precision, /^(wgsl-q[4567]a(64|128)-f32|q[4678]-f(16|32))$/);
  else assert.equal(loaded.precision, 'fp32');
  assert.ok(downloads.length > 0 && loaded.modelBytes > 0, 'Cold run must download real weights');
  const {parts, manifestBytes} = checkTransfer(loaded.modelBytes);
  loaded.modelParts = parts.length;
  loaded.manifestBytes = manifestBytes;
  console.log(JSON.stringify({root, digest, ...loaded, downloadedGraphs: downloads.length}));
  const result = [];
  for (const [i, {frames}] of windows.entries()) {
    const prediction = await page.evaluate(async ({frames, generation}) => {
      const identity = {robot_id: 'replay', generation};
      const pending = window.receive();
      window.worker.postMessage({...identity, type: 'crew_track'});
      frames.forEach((f, j) => window.worker.postMessage({...f, ...identity,
        type: 'crew_fpv', width: 256, height: 256, frame_seq: j + 1}));
      const packet = await pending;
      if (packet.type !== 'crew_prediction' || packet.generation !== generation)
        throw Error('Unexpected camera reply ' + packet.type);
      return packet.prediction;
    }, {frames, generation: i + 1});
    assert.equal(prediction.manifest_sha256, digest);
    assert.equal(prediction.precision, loaded.precision);
    result.push(prediction);
    const [best, runnerUp] = [...prediction.trajectory_mode_probs].sort((a, b) => b - a);
    console.log(JSON.stringify({root, clip: i + 1, latencyMs: prediction.latency_ms,
      mode: prediction.trajectory_best_mode, margin: best - runnerUp,
      risk: prediction.collision_risk, hash: prediction.clip_blake3}));
  }
  await page.evaluate(() => window.worker.terminate());
  if (cacheProbe) {
    const warm = await loadWorker(page, root, digest, arithmetic);
    assert.deepEqual(warm.downloads, []);
    assert.equal(checkTransfer(0).parts.length, 0);
    assert.equal(warm.modelBytes, loaded.modelBytes);
    assert.equal(warm.precision, loaded.precision);
    // Damage one entry only in this test's disposable, isolated loopback origin.
    await page.evaluate(async sha => {
      window.worker.terminate();
      const cache = await caches.open('frob-badas-webgpu-v1');
      const key = '/worker/.badas-graphs/' + sha;
      const entry = await cache.match(key);
      if (!entry) throw Error('Missing cached graph');
      const bytes = new Uint8Array(await entry.arrayBuffer());
      bytes[0] ^= 1;
      await cache.put(key, new Response(bytes));
    }, cacheProbe.sha256);
    const repaired = await loadWorker(page, root, digest, arithmetic);
    assert.deepEqual(repaired.downloads, ['layer-2']);
    const repair = checkTransfer(cacheProbe.bytes);
    assert.deepEqual(repair.parts.map(p => p.url).sort(), cacheProbe.parts.map(p => p.url).sort());
    assert.equal(repaired.modelBytes, loaded.modelBytes);
    await page.evaluate(() => window.worker.terminate());
    loaded.cacheReloadMs = warm.loadMs;
    loaded.repairedGraphs = repaired.downloads;
  }
  const timings = result.map(p => p.latency_ms);
  const warm = timings.slice(1).sort((a, b) => a - b);
  const middle = Math.floor(warm.length / 2);
  return {result, timing: {...loaded, firstMs: timings[0], meanMs: mean(timings),
    warmMedianMs: warm.length ? (warm[middle] + warm[warm.length - 1 - middle]) / 2 : null}};
}

async function main() {
  const {values: v} = parseArgs({options: {
    source: {type: 'string'}, candidate: {type: 'string'}, runtime: {type: 'string'},
    capture: {type: 'string', multiple: true}, predictions: {type: 'string', multiple: true},
    arithmetic: {type: 'string', default: 'f32'},
    'check-cache': {type: 'boolean'},
    'check-motion': {type: 'boolean'},
    'check-patrol': {type: 'boolean'},
  }});
  if (!['f32', 'f16'].includes(v.arithmetic)) throw Error('Invalid quantized matrix arithmetic');
  if (!v.candidate || !v.capture?.length || (!v.source && !v.predictions) ||
      (v.predictions && v.predictions.length !== v.capture.length))
    throw Error('Expected --candidate, --capture and --source or matched --predictions');
  const motion = v['check-motion'] || v['check-patrol'];
  if (motion && (!v.source || v.predictions))
    throw Error('Motion checks require --source and --capture recordings made with --world-safety');
  const patrol = v['check-patrol'] && JSON.parse(await readFile(
    new URL('./badas_baseline_plan_seeded_v3.json', import.meta.url), 'utf8')).selection;
  if (patrol) assert.equal(v.capture.length, patrol.robots.length * patrol.seeds.length, 'Incomplete patrol');
  const windows = [];
  for (const [i, path] of v.capture.entries()) windows.push(...await clipsFor(path, v.predictions?.[i], patrol));
  const futures = motion && loadMotion(v.capture, windows, patrol);
  const manifest = await readFile(join(v.candidate, 'manifest.json'));
  const digest = createHash('sha256').update(manifest).digest('hex');
  const cacheProbe = v['check-cache'] && JSON.parse(manifest).graphs['layer-2'];
  const transfers = [];
  const server = serve({worker: join(web, 'static/kitchen'), 'worker/badas-runtime': v.runtime ?? join(web, 'out/kitchen/badas-runtime'),
    candidate: v.candidate, ...(v.source && {source: v.source})}, transfers);
  const {chromium} = createRequire(join(web, 'package.json'))('playwright-core');
  const browser = await chromium.launch({channel: 'chrome', headless: true,
    args: ['--enable-gpu', '--enable-unsafe-webgpu', '--ignore-gpu-blocklist',
      ...(process.platform === 'darwin' ? ['--use-gl=angle', '--use-angle=metal'] : [])]});
  try {
    await new Promise(resolve => server.listen(0, '127.0.0.1', resolve));
    async function measure(root, digest) {
      // A fresh context per variant prevents the reference warming the
      // candidate's identical stem, heads, WASM and Cache Storage entries.
      const page = await browser.newPage();
      try {
        page.on('console', msg => {
          if (msg.type() === 'error' || process.env.FROB_BADAS_PROFILE === '1') console.error(msg.text());
        });
        await page.goto('http://127.0.0.1:' + server.address().port + '/');
        return await replay(page, root, digest, windows, v.arithmetic, root === 'candidate' && cacheProbe, transfers);
      } finally {
        await page.close();
      }
    }
    // --source always measures FP32 in the same browser. With wire captures
    // the predictions select the exact windows, including any dropped clips.
    const reference = v.source ? await measure('source', fp32) : {result: windows.map(w => w.prediction)};
    const candidate = await measure('candidate', digest);
    const summary = comparePredictions(reference.result, candidate.result);
    if (futures) summary.motion = compareMotion(reference.result, candidate.result, futures);
    if (patrol) summary.patrol = patrol.robots.map(({robot_id}) => {
      const matches = (_, i) => windows[i].robot_id === robot_id;
      const {clips, sameMode, decisionAgreement} = comparePredictions(
        reference.result.filter(matches), candidate.result.filter(matches));
      return {robot_id, clips, sameMode, decisionAgreement};
    });
    console.log(JSON.stringify({...summary, reference: reference.timing, candidate: candidate.timing}));
    if (summary.decisionAgreement < 0.95 || summary.motion?.withinFivePercent === false) process.exitCode = 1;
  } finally {
    await browser.close();
    server.close();
  }
}

if (process.argv[1] && pathToFileURL(resolve(process.argv[1])).href === import.meta.url) await main();
