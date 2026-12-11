import assert from 'node:assert/strict';
import { createHash } from 'node:crypto';
import { createServer } from 'node:http';
import { test } from 'node:test';
import {
  createCrewScheduler,
  downloadGraph,
  decodeHeads,
  clipBlake3,
  validateManifest,
} from '../../web/static/kitchen/badas_webgpu_worker.mjs';
import { encodeClip } from './badas_pipe.mjs';

const rgb = Buffer.alloc(256 * 256 * 3, 37);
const b64 = rgb.toString('base64');
const track = (id, generation = 1) => ({ type: 'crew_track', robot_id: id, generation });
const frame = (id, seq, generation = 1) => ({
  type: 'crew_fpv',
  robot_id: id,
  generation,
  frame_seq: seq,
  capture_time_s: seq / 8,
  exposure_tick: seq * 4,
  sensor_speed_mps: 0.375,
  width: 256,
  height: 256,
  rgb_base64: b64,
});
const nextTurn = () => new Promise((resolve) => setTimeout(resolve, 0));

test('a real interrupted HTTP piece can resume or restart without losing its verified graph bytes', async (t) => {
  const head = Buffer.from('a pinned header');
  const body = Buffer.from('real bytes after a network interruption');
  const split = 7;
  const cases = new Map();
  const server = createServer((req, res) => {
    const url = new URL(req.url, 'http://localhost');
    const behavior = url.searchParams.get('case');
    const requests = cases.get(behavior);
    requests.push([url.pathname, req.headers.range ?? null]);
    if (url.pathname === '/head') {
      res.end(head);
      return;
    }
    const attempts = requests.filter(([path]) => path === '/body').length;
    if (behavior === 'missing') {
      res.writeHead(404).end();
    } else if (behavior === 'corrupt') {
      res.end(Buffer.alloc(body.length, 7));
    } else if (behavior === 'unavailable' || (behavior === 'resume' && attempts === 2)) {
      res.writeHead(attempts % 2 ? 503 : 429).end();
    } else if (attempts === 1) {
      res.writeHead(200, { 'Content-Type': 'application/octet-stream' });
      res.write(body.subarray(0, split));
      // Cover both an interrupted connection and a normally closed, truncated response.
      if (behavior === 'resume') setTimeout(() => res.destroy(), 25);
      else res.end();
    } else if (behavior === 'restart') {
      res.end(body);
    } else {
      const start = behavior === 'invalid range' ? 0 : split;
      res.writeHead(206, { 'Content-Range': 'bytes ' + start + '-' + (body.length - 1) + '/' + body.length });
      res.end(body.subarray(start));
    }
  });
  await new Promise((resolve) => server.listen(0, '127.0.0.1', resolve));
  t.after(() => {
    server.closeAllConnections();
    return new Promise((resolve) => server.close(resolve));
  });
  const url = 'http://127.0.0.1:' + server.address().port + '/manifest.json';
  const original = Buffer.concat([head, body]);
  const graph = {
    bytes: original.length,
    sha256: createHash('sha256').update(original).digest('hex'),
    parts: [
      { url: 'head', bytes: head.length },
      { url: 'body', bytes: body.length },
    ],
  };
  for (const behavior of ['resume', 'restart', 'invalid range', 'missing', 'corrupt', 'unavailable']) {
    const requests = [];
    cases.set(behavior, requests);
    const parts = graph.parts.map((part) => ({
      ...part,
      url: part.url + '?case=' + encodeURIComponent(behavior),
    }));
    const progress = [];
    const result = downloadGraph({ ...graph, parts }, 'layer-7.onnx', url, (n) => progress.push(n));
    if (behavior === 'resume' || behavior === 'restart') {
      assert.deepEqual(Buffer.from(await result), original);
      assert.deepEqual(progress, [head.length, original.length]);
      assert.equal(requests.filter(([path]) => path === '/head').length, 1);
    } else {
      const reason = {
        'invalid range': /layer-7\.onnx part 2\/2 .*Invalid Content-Range/,
        missing: /layer-7\.onnx part 2\/2 .*HTTP 404/,
        corrupt: /failed SHA-256 for layer-7\.onnx/,
        unavailable: /layer-7\.onnx part 2\/2 .*HTTP 429/,
      }[behavior];
      await assert.rejects(result, reason);
    }
    const ranges = requests.filter(([path]) => path === '/body').map(([, range]) => range);
    const range = 'bytes=' + split + '-';
    assert.deepEqual(
      ranges,
      {
        resume: [null, range, range],
        restart: [null, range],
        'invalid range': [null, range],
        missing: [null],
        corrupt: [null],
        unavailable: [null, null, null, null],
      }[behavior],
    );
  }
});

test('the digest input is byte-identical to the native replay clip including its NPY header', () => {
  const data = [];
  const testCollector = {
    create() {
      return {
        update(bytes) {
          data.push(bytes);
          return this;
        },
        digest() {
          return new Uint8Array(32);
        },
      };
    },
  };
  const frames = Array.from({ length: 16 }, () => ({ rgb }));
  clipBlake3(frames, testCollector);
  assert.deepEqual(Buffer.concat(data), encodeClip(frames.map((f) => f.rgb)));
});

test('each ready robot gets a turn and repeated track preserves its first half-window', async () => {
  const out = [],
    started = [],
    releases = [];
  const scheduler = createCrewScheduler(
    (frames) =>
      new Promise((resolve) => {
        started.push([frames[0].seq, frames.at(-1).seq]);
        releases.push(() =>
          resolve({ channels: new Float32Array(1408), clipHash: 'a'.repeat(64), prediction: {} }),
        );
      }),
    (m) => out.push(m),
    (e) => {
      throw e;
    },
  );
  for (const id of ['a', 'b', 'c']) scheduler(track(id));
  const window = (id, first) => {
    for (let i = first; i < first + 16; i++) {
      if (i === first + 8) scheduler(track(id));
      scheduler(frame(id, i));
    }
  };
  window('a', 1);
  window('a', 17);
  window('b', 1);
  window('c', 1);
  window('a', 33);
  for (let i = 0; i < 4; i++) {
    releases.shift()();
    await nextTurn();
  }
  assert.deepEqual(
    out.filter((m) => m.type === 'crew_prediction').map((m) => [m.robot_id, m.prediction.frame_seq]),
    [
      ['a', 16],
      ['b', 16],
      ['c', 16],
      ['a', 48],
    ],
  );
  assert.deepEqual(started, [
    [1, 16],
    [1, 16],
    [1, 16],
    [33, 48],
  ]);
  assert.deepEqual(
    out.filter((m) => m.type === 'crew_drop').map((m) => m.frame_seq),
    [32],
  );
});

test('replacing the camera suppresses its in-flight result; gaps, stale clocks and missing speed cannot enter a clip', async () => {
  const receipts = [],
    clips = [],
    releases = [];
  const scheduler = createCrewScheduler(
    (frames) =>
      new Promise((resolve) => {
        clips.push(frames);
        releases.push(() => resolve({ channels: [], clipHash: 'b'.repeat(64), prediction: {} }));
      }),
    (p) => receipts.push(p),
    (e) => {
      throw e;
    },
  );
  scheduler(track('g1'));
  for (let i = 1; i <= 16; i++) scheduler(frame('g1', i));
  scheduler({ ...track('g1'), type: 'crew_untrack' });
  scheduler(track('g1', 2));
  scheduler(frame('g1', 17));
  scheduler({ ...frame('g1', 1, 2), sensor_speed_mps: undefined });
  scheduler(frame('g1', 1, 2));
  scheduler({ ...frame('g1', 2, 2), exposure_tick: 4 });
  for (let i = 4; i <= 19; i++) scheduler(frame('g1', i, 2));
  releases.shift()();
  await nextTurn();
  releases.shift()();
  await nextTurn();
  assert.deepEqual(
    clips.map((f) => [f[0].seq, f.at(-1).seq]),
    [
      [1, 16],
      [4, 19],
    ],
  );
  assert.deepEqual(
    receipts.map((p) => [p.type, p.reason ?? p.generation]),
    [
      ['crew_reject', 'late'],
      ['crew_reject', 'invalid'],
      ['crew_reject', 'frozen'],
      ['crew_restart', 2],
      ['crew_prediction', 2],
    ],
  );
});

test('sensor-speed stopping integration, chosen-mode controls, latent RMS and old-latent delta', () => {
  const controls = new Float32Array(6 * 64 * 2);
  for (let i = 0; i < 64; i++) {
    controls[2 * (3 * 64 + i)] = -2;
    controls[2 * (3 * 64 + i) + 1] = 0.5;
  }
  const latent = Float32Array.from({ length: 1408 }, (_, i) => (i < 88 ? 2 : 0));
  const heads = {
    logits: Float32Array.of(0, 0, 0, 3, 0, 0),
    controls,
    risk_logit: [0],
    visual_speed: [5],
    latent,
  };
  const { prediction: p } = decodeHeads(heads, 0.1, new Float32Array(1408));
  assert.equal(p.trajectory_best_mode, 3);
  assert.equal(p.trajectory_mode_probs.length, 6);
  assert.equal(p.visual_speed_mps, 5);
  assert.equal(p.control_plan[0].target_speed_mps, 0);
  assert.equal(p.control_plan[1].steering_rad, 0);
  assert.deepEqual(p.trajectory_xy[3][0], p.trajectory_xy[3][63]);
  assert.equal(p.collision_risk, 0.5);
  assert.equal(p.latent_groups[0], 2);
  assert.equal(p.latent_groups[1], 0);
  assert.equal(p.latent_norm, p.latent_delta);
  assert.throws(() => decodeHeads({ ...heads, risk_logit: [NaN] }, 0.1), /Invalid checkpoint/);
  assert.throws(() => validateManifest({ schema: 'arbitrary' }), /released FP32/);
});
