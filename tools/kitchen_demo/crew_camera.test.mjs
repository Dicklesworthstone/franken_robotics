import assert from 'node:assert/strict';
import { spawn } from 'node:child_process';
import { once } from 'node:events';
import { mkdir, mkdtemp, rm, writeFile } from 'node:fs/promises';
import { tmpdir } from 'node:os';
import { join } from 'node:path';
import { createInterface } from 'node:readline';
import test from 'node:test';
import { setTimeout as delay } from 'node:timers/promises';
import { fileURLToPath } from 'node:url';
import { BadasPipe, crewLimit, digestClip, encodeClip, framePeriodS, frameSize, windowSize } from './badas_pipe.mjs';

// Concurrent crew cameras on one shared worker (the real synthetic worker process): per-robot 16-frame histories,
// round-robin inference, newest-clip-only load shedding, and frames that cannot cross robots or generations.

const rgbBytes = frameSize * frameSize * 3;
/** A frame unique to its robot and sequence number. */
function frameOf(robot, seq) {
  const rgb = new Uint8Array(rgbBytes);
  for (let i = 0; i < rgb.length; i += 997) rgb[i] = (robot * 37 + seq * 11 + i) & 0xff;
  rgb[0] = robot;
  rgb[1] = seq & 0xff;
  rgb[2] = seq >> 8;
  return rgb;
}
/** Push frames `from..to` (inclusive) of a robot's camera, at k/8 s; returns the push results. */
function feed(pipe, robotId, index, generation, from, to, t0 = 0) {
  const out = [];
  for (let seq = from; seq <= to; seq++) out.push(pipe.pushCrewFrame(robotId, generation, seq, t0 + (seq - 1) * framePeriodS, frameOf(index, seq)));
  return out;
}
async function clipDigest(index, lastSeq, dir) {
  const frames = Array.from({ length: windowSize }, (_, i) => frameOf(index, lastSeq - windowSize + 1 + i));
  const path = join(dir, `clip-${index}-${lastSeq}.npy`);
  await writeFile(path, encodeClip(frames));
  return digestClip(path);
}
async function until(pipe, predicate, what) {
  const deadline = performance.now() + 60_000;
  while (!predicate()) {
    if (pipe.error) assert.fail(pipe.error);
    if (performance.now() > deadline) assert.fail(`timed out waiting for ${what}`);
    await delay(10);
  }
}

test('round robin over crew cameras on one worker; each robot holds only its newest clip; no clip crosses robots',
  { timeout: 120_000 }, async (t) => {
    const pipe = await BadasPipe.start('synthetic', { strideFrames: windowSize });
    t.after(() => pipe.close());
    const dir = await mkdtemp(join(tmpdir(), 'crew-clips-'));
    t.after(() => rm(dir, { recursive: true }));
    const robots = ['optimus-01', 'g1-01', 'quad-arm-01'];
    for (const id of robots) assert.deepEqual(pipe.trackCrew(id, 1), { ok: true });
    // All before the worker's handshake returns: optimus floods three windows, g1 one, the arm-dog two.
    const drops = [
      ...feed(pipe, 'optimus-01', 0, 1, 1, 48), ...feed(pipe, 'g1-01', 1, 1, 1, 16), ...feed(pipe, 'quad-arm-01', 2, 1, 1, 32),
    ].filter((r) => r.dropped).map((r) => r.dropped.frame_seq);
    assert.deepEqual(drops, [16, 32, 16]); // optimus's first two clips and the arm-dog's first, superseded unserved
    await until(pipe, () => pipe.inferenceCount === 3, 'three inferences');
    assert.deepEqual(pipe.served.map((s) => [s.camera, s.frame_seq]),
      [['crew:optimus-01', 48], ['crew:g1-01', 16], ['crew:quad-arm-01', 32]]);
    const first = pipe.takeCrewPredictions();
    assert.deepEqual(first.map((p) => [p.robot_id, p.generation, p.prediction.frame_seq]),
      [['optimus-01', 1, 48], ['g1-01', 1, 16], ['quad-arm-01', 1, 32]]);
    // Each prediction is of that robot's own last 16 frames: its digest, sequence and capture times.
    for (const [i, p] of first.entries()) {
      const last = p.prediction.frame_seq;
      assert.equal(p.prediction.clip_blake3, await clipDigest(i, last, dir));
      assert.equal(p.prediction.window_first_seq, last - windowSize + 1);
      assert.equal(p.prediction.capture_time_s, (last - 1) * framePeriodS);
      assert.equal(p.prediction.window_start_s, (last - windowSize) * framePeriodS);
      assert.equal(p.prediction.robot_inference_count, 1);
    }
    assert.equal(new Set(first.map((p) => p.prediction.clip_blake3)).size, 3);
    assert.deepEqual(pipe.takeCrewPredictions(), []); // taken once

    // Round two arrives arm-dog first, then optimus, then g1: still served in turn after the last one served.
    feed(pipe, 'quad-arm-01', 2, 1, 33, 48);
    feed(pipe, 'optimus-01', 0, 1, 49, 64);
    feed(pipe, 'g1-01', 1, 1, 17, 32);
    await until(pipe, () => pipe.inferenceCount === 6, 'round two');
    assert.deepEqual(pipe.served.slice(3).map((s) => s.camera), ['crew:optimus-01', 'crew:g1-01', 'crew:quad-arm-01']);
    const second = pipe.takeCrewPredictions();
    for (const [i, p] of second.entries()) {
      assert.equal(p.prediction.clip_blake3, await clipDigest(i, p.prediction.frame_seq, dir));
      assert.equal(p.prediction.robot_inference_count, 2);
    }
    assert.deepEqual(pipe.crewStats().map((s) => [s.robot_id, s.inferences, s.dropped]),
      [['optimus-01', 2, 2], ['g1-01', 2, 0], ['quad-arm-01', 2, 1]]);
    assert.equal(pipe.latest, null); // the selected camera saw nothing
  });

test('frozen, late, mixed and untracked frames are rejected and never buffered; a gap starts a new window',
  { timeout: 120_000 }, async (t) => {
    const pipe = await BadasPipe.start('synthetic', { strideFrames: windowSize });
    t.after(() => pipe.close());
    const dir = await mkdtemp(join(tmpdir(), 'crew-clips-'));
    t.after(() => rm(dir, { recursive: true }));
    assert.deepEqual(pipe.pushCrewFrame('g1-01', 1, 1, 0, frameOf(1, 1)), { accepted: false, reason: 'untracked' });
    pipe.trackCrew('g1-01', 1);
    feed(pipe, 'g1-01', 1, 1, 1, 5);
    const at = (seq) => (seq - 1) * framePeriodS;
    const verdict = (generation, seq, time, rgb = frameOf(1, seq)) => pipe.pushCrewFrame('g1-01', generation, seq, time, rgb).reason;
    assert.equal(verdict(2, 6, at(6)), 'mixed'); // not tracked yet
    assert.equal(verdict(0, 6, at(6)), 'invalid'); // generations start at 1
    assert.equal(verdict('1', 6, at(6)), 'invalid');
    assert.equal(pipe.pushCrewFrame('bad id', 1, 6, at(6), frameOf(1, 6)).reason, 'invalid');
    assert.equal(verdict(1, 5, at(5)), 'late'); // already accepted
    assert.equal(verdict(1, 6, at(4)), 'late'); // time going back
    assert.equal(verdict(1, 6, at(6), new Uint8Array(3)), 'invalid');
    assert.equal(pipe.crewStats()[0].last_seq, 5);
    // A stalled render: the same capture time, then the same bytes. Each discards the partial window.
    assert.equal(verdict(1, 6, at(5)), 'frozen');
    assert.equal(verdict(1, 7, at(7), frameOf(1, 5)), 'frozen');
    // Contiguous again from 8: a clip is 16 frames from there, never including the frames before the stall.
    feed(pipe, 'g1-01', 1, 1, 8, 22);
    await delay(150);
    assert.equal(pipe.inferenceCount, 0);
    feed(pipe, 'g1-01', 1, 1, 23, 23);
    await until(pipe, () => pipe.inferenceCount === 1, 'the clip after the stall');
    let [p] = pipe.takeCrewPredictions();
    assert.equal(p.prediction.window_first_seq, 8);
    assert.equal(p.prediction.clip_blake3, await clipDigest(1, 23, dir));
    // A forward jump (frames 24..29 never sent) is accepted as the start of a new window.
    const jump = pipe.pushCrewFrame('g1-01', 1, 30, at(30), frameOf(1, 30));
    assert.deepEqual(jump, { accepted: true, restarted: false, windowStartSeq: 30 });
    feed(pipe, 'g1-01', 1, 1, 31, 45);
    await until(pipe, () => pipe.inferenceCount === 2, 'the clip after the gap');
    [p] = pipe.takeCrewPredictions();
    assert.equal(p.prediction.window_first_seq, 30);
    assert.equal(p.prediction.clip_blake3, await clipDigest(1, 45, dir));
    // A jump in the middle of a window discards the partial one.
    feed(pipe, 'g1-01', 1, 1, 46, 50);
    assert.deepEqual(pipe.pushCrewFrame('g1-01', 1, 52, at(52), frameOf(1, 52)),
      { accepted: true, restarted: true, windowStartSeq: 52 });
    assert.equal(pipe.crewStats()[0].restarts, 2); // the stall at 6 and the jump at 52 discarded partial windows

    // Track requests: generations only go up; at most crewLimit robots.
    assert.deepEqual(pipe.trackCrew('g1-01', 1), { ok: false, reason: 'late' });
    assert.deepEqual(pipe.trackCrew('bad id', 1), { ok: false, reason: 'invalid' });
    for (let i = 1; i < crewLimit; i++) assert.deepEqual(pipe.trackCrew(`robot-${i}`, 1), { ok: true });
    assert.deepEqual(pipe.trackCrew('robot-extra', 1), { ok: false, reason: 'capacity' });
    assert.deepEqual(pipe.untrackCrew('robot-3', 2), { ok: false, reason: 'mixed' });
    assert.deepEqual(pipe.untrackCrew('robot-3', 1), { ok: true });
    assert.deepEqual(pipe.trackCrew('robot-extra', 1), { ok: true });
    assert.deepEqual(pipe.trackCrew('robot-3', 1), { ok: false, reason: 'late' }); // generations survive an untrack
  });

test('a result in flight is discarded when its robot is re-tracked; the selected camera never resets the crew',
  { timeout: 120_000 }, async (t) => {
    const pipe = await BadasPipe.start('synthetic', { strideFrames: windowSize });
    t.after(() => pipe.close());
    await once(pipe.worker.proc.stdout, 'data'); // the worker's handshake
    pipe.trackCrew('optimus-01', 1);
    pipe.trackCrew('g1-01', 1);
    // Re-mount optimus's camera exactly as its first clip's real infer reply arrives.
    const retracked = new Promise((resolve) => {
      pipe.worker.proc.stdout.once('data', () => { pipe.trackCrew('optimus-01', 2); resolve(); });
    });
    feed(pipe, 'optimus-01', 0, 1, 1, 16);
    await retracked;
    // Meanwhile g1 streams, and the selected camera is focused, filled and reset twice.
    feed(pipe, 'g1-01', 1, 1, 1, 10);
    pipe.resetFrames();
    for (let i = 0; i < 20; i++) pipe.pushRgbFrame(frameOf(9, i));
    pipe.resetFrames();
    feed(pipe, 'g1-01', 1, 1, 11, 16);
    assert.equal(pipe.pushCrewFrame('optimus-01', 1, 17, 2, frameOf(0, 17)).reason, 'late'); // the old generation
    feed(pipe, 'optimus-01', 0, 2, 1, 16, 10);
    await until(pipe, () => pipe.crewStats().every((s) => s.latest_seq === 16), 'both crew clips');
    const results = pipe.takeCrewPredictions();
    assert.deepEqual(results.map((p) => [p.robot_id, p.generation, p.prediction.frame_seq]), [['optimus-01', 2, 16], ['g1-01', 1, 16]]);
    assert.equal(results[0].prediction.capture_time_s, 10 + 15 * framePeriodS);
    assert.equal(results[0].prediction.robot_inference_count, 1); // the generation-1 result was never published
    assert.ok(!pipe.served.some((s) => s.camera === 'crew:optimus-01' && s.generation === 1));
    assert.equal(pipe.latest, null);
  });

test('with exposure ticks a still scene is observed; a replayed exposure is frozen, a backward one late',
  { timeout: 120_000 }, async (t) => {
    const pipe = await BadasPipe.start('synthetic', { strideFrames: windowSize });
    t.after(() => pipe.close());
    const dir = await mkdtemp(join(tmpdir(), 'crew-clips-'));
    t.after(() => rm(dir, { recursive: true }));
    pipe.trackCrew('g1-01', 1);
    pipe.trackCrew('optimus-01', 1);
    const wall = frameOf(1, 0); // an idle robot facing a wall: the same image every frame
    const at = (seq) => (seq - 1) * framePeriodS;
    const tickOf = (seq) => 100 + 7 * seq;
    const still = (seq, tick = tickOf(seq), rgb = wall) => pipe.pushCrewFrame('g1-01', 1, seq, at(seq), rgb, tick);
    for (let seq = 1; seq <= 16; seq++) assert.deepEqual(still(seq), { accepted: true, restarted: false });
    // Without exposure ticks the same image is taken for a stalled render.
    assert.equal(pipe.pushCrewFrame('optimus-01', 1, 1, 0, wall).accepted, true);
    assert.equal(pipe.pushCrewFrame('optimus-01', 1, 2, at(2), wall).reason, 'frozen');
    await until(pipe, () => pipe.inferenceCount === 1, 'the still clip');
    let [p] = pipe.takeCrewPredictions();
    const wallClip = join(dir, 'wall.npy');
    await writeFile(wallClip, encodeClip(Array(windowSize).fill(wall)));
    assert.deepEqual([p.robot_id, p.prediction.frame_seq, p.prediction.window_first_exposure_tick, p.prediction.exposure_tick],
      ['g1-01', 16, tickOf(1), tickOf(16)]);
    assert.equal(p.prediction.clip_blake3, await digestClip(wallClip));
    // The renderer hands back the exposure of frame 16 again, for frame 17: frozen, and the window starts over.
    assert.equal(still(17, tickOf(16)).reason, 'frozen');
    assert.deepEqual(still(18), { accepted: true, restarted: false });
    assert.equal(still(19, tickOf(10)).reason, 'late');
    // A generation keeps its provenance; ticks are non-negative integers.
    assert.equal(pipe.pushCrewFrame('g1-01', 1, 19, at(19), wall).reason, 'invalid');
    assert.equal(still(19, -1).reason, 'invalid');
    assert.equal(still(19, tickOf(19) + 0.5).reason, 'invalid');
    assert.equal(pipe.pushCrewFrame('optimus-01', 1, 3, at(3), frameOf(0, 3), 5).reason, 'invalid');
    for (let seq = 19; seq <= 33; seq++) assert.equal(still(seq).accepted, true);
    await until(pipe, () => pipe.inferenceCount === 2, 'the clip after the replay');
    [p] = pipe.takeCrewPredictions();
    assert.deepEqual([p.prediction.window_first_seq, p.prediction.frame_seq, p.prediction.window_first_exposure_tick],
      [18, 33, tickOf(18)]);
    // A new generation may choose again.
    pipe.trackCrew('g1-01', 2);
    assert.equal(pipe.pushCrewFrame('g1-01', 2, 1, 0, wall).accepted, true);
    assert.equal(pipe.pushCrewFrame('g1-01', 2, 2, at(2), wall).reason, 'frozen');
  });

test('a stalled clock cannot rewind the physical exposure used by the next crew clip', async (t) => {
  const pipe = await BadasPipe.start('synthetic');
  t.after(() => pipe.close());
  pipe.trackCrew('g1-01', 1);
  const rgb = frameOf(1, 0);
  const sample = (seq, time, tick) => pipe.pushCrewFrame('g1-01', 1, seq, time, rgb, tick);
  assert.equal(sample(1, 0, 100).accepted, true);
  assert.equal(sample(2, 0, 120).reason, 'frozen');
  assert.equal(sample(3, framePeriodS, 110).reason, 'late');
  assert.equal(sample(3, framePeriodS, 120).reason, 'frozen');
  for (let i = 0; i < windowSize; i++) {
    assert.equal(sample(4 + i, (2 + i) * framePeriodS, 124 + 4 * i).accepted, true);
  }
  await until(pipe, () => pipe.inferenceCount === 1, 'the first entirely fresh crew clip');
  const [{prediction}] = pipe.takeCrewPredictions();
  assert.deepEqual([prediction.window_first_seq, prediction.window_first_exposure_tick, prediction.exposure_tick],
    [4, 124, 124 + 4 * (windowSize - 1)]);
  pipe.trackCrew('g1-01', 2);
  assert.equal(pipe.pushCrewFrame('g1-01', 2, 1, -framePeriodS, rgb, 0).reason, 'invalid');
});

const serverPath = fileURLToPath(new URL('./server.mjs', import.meta.url));

test('crew wire protocol on /ws next to the selected camera: predictions per robot, non-fatal rejects',
  { timeout: 120_000 }, async (t) => {
    const site = await mkdtemp(join(tmpdir(), 'kitchen-crew-site-'));
    t.after(() => rm(site, { recursive: true }));
    await mkdir(join(site, 'kitchen'));
    await writeFile(join(site, 'kitchen/index.html'), 'test kitchen entry');
    const proc = spawn(process.execPath, [serverPath, '--web-kitchen', '--site-root', site, '--port', '0', '--wm-mode', 'synthetic'],
      { stdio: ['ignore', 'pipe', 'inherit'] });
    const exited = once(proc, 'exit');
    t.after(async () => { proc.kill('SIGTERM'); await exited; });
    const [line] = await once(createInterface({ input: proc.stdout }), 'line', { signal: t.signal });
    const url = new URL(line.match(/http:\/\/\S+/)[0]);
    const ws = new WebSocket(`ws://${url.host}/ws`);
    const inbox = [];
    ws.addEventListener('message', (event) => inbox.push(JSON.parse(event.data)));
    t.after(() => ws.close());
    await once(ws, 'open');
    const send = (packet) => ws.send(JSON.stringify(packet));
    const wait = async (predicate, what) => {
      const deadline = performance.now() + 60_000;
      for (;;) {
        const found = inbox.find(predicate);
        if (found) return found;
        if (performance.now() > deadline) assert.fail(`timed out waiting for ${what}: ${JSON.stringify(inbox.slice(-3))}`);
        await delay(10);
      }
    };
    const ready = await wait((m) => m.type === 'ready', 'ready');
    assert.deepEqual(ready.crew, { protocol: 'frob.kitchen.crew/1', window_frames: 16, fps: 8, width: 256, height: 256, max_robots: crewLimit });
    const b64 = (index, seq) => Buffer.from(frameOf(index, seq)).toString('base64');
    const crewFrame = (robot_id, index, generation, frame_seq, capture_time_s = (frame_seq - 1) / 8) => send({
      type: 'crew_fpv', robot_id, generation, frame_seq, capture_time_s, width: 256, height: 256, rgb_base64: b64(index, frame_seq),
    });
    // The arm-dog's camera looks at a still scene: the same image each frame, fresh by its exposure tick.
    const still = b64(2, 0);
    const exposureOf = (seq) => 100 + 7 * seq;
    const stillFrame = (frame_seq, exposure_tick = exposureOf(frame_seq)) => send({
      type: 'crew_fpv', robot_id: 'quad-arm-01', generation: 1, frame_seq, capture_time_s: (frame_seq - 1) / 8, exposure_tick,
      width: 256, height: 256, rgb_base64: still,
    });
    const robots = ['optimus-01', 'g1-01', 'quad-arm-01'];
    robots.forEach((id) => send({ type: 'crew_track', robot_id: id, generation: 1 }));
    send({ type: 'focus', robot_id: 'optimus-01', generation: 1 }); // the legacy selected camera
    let selected = { robot_id: 'optimus-01', generation: 1, seq: 0 };
    for (let seq = 1; seq <= 16; seq++) {
      crewFrame('optimus-01', 0, 1, seq);
      crewFrame('g1-01', 1, 1, seq);
      stillFrame(seq);
      send({ type: 'fpv', robot_id: selected.robot_id, generation: selected.generation, frame_seq: ++selected.seq, width: 256, height: 256, rgb_base64: b64(7, seq) });
      if (seq === 8) {
        // Re-selecting resets only the selected camera; the crew keeps streaming.
        selected = { robot_id: 'g1-01', generation: 2, seq: 0 };
        send({ type: 'focus', robot_id: 'g1-01', generation: 2 });
      }
    }
    // Bad crew traffic: answered per robot, and the socket stays open.
    crewFrame('g1-01', 1, 1, 16);                                            // already accepted
    crewFrame('quad-arm-01', 2, 3, 17);                                       // generation not tracked
    crewFrame('cook-01', 3, 1, 1);                                            // not tracked at all
    send({ type: 'crew_fpv', robot_id: 'optimus-01', generation: 1, frame_seq: 17, capture_time_s: 15 / 8, width: 256, height: 256, rgb_base64: b64(0, 17) });
    send({ type: 'crew_track', robot_id: 'no such id!', generation: 1 });
    stillFrame(17, exposureOf(16)); // a replayed exposure
    const reasons = [];
    for (const want of ['late', 'mixed', 'untracked', 'frozen', 'invalid']) {
      reasons.push((await wait((m) => m.type === 'crew_reject' && m.reason === want, `reject ${want}`)).robot_id);
    }
    assert.deepEqual(reasons, ['g1-01', 'quad-arm-01', 'cook-01', 'optimus-01', 'no such id!']);
    await wait((m) => m.type === 'crew_reject' && m.reason === 'frozen' && m.robot_id === 'quad-arm-01' && m.frame_seq === 17, 'replayed exposure');
    for (const [i, id] of robots.entries()) {
      const m = await wait((x) => x.type === 'crew_prediction' && x.robot_id === id, `${id} prediction`);
      assert.equal(m.generation, 1);
      assert.equal(m.prediction.frame_seq, 16);
      assert.equal(m.prediction.window_first_seq, 1);
      assert.equal(m.prediction.capture_time_s, 15 / 8);
      assert.match(m.prediction.clip_blake3, /^[a-f0-9]{64}$/);
      assert.equal(inbox.filter((x) => x.type === 'crew_prediction' && x.robot_id === id).length, 1);
      assert.equal(m.prediction.exposure_tick, i === 2 ? exposureOf(16) : undefined);
      assert.equal(m.prediction.window_first_exposure_tick, i === 2 ? exposureOf(1) : undefined);
    }
    assert.equal(new Set(inbox.filter((x) => x.type === 'crew_prediction').map((x) => x.prediction.clip_blake3)).size, 3);
    // The selected camera: generation 2 (g1) got only 8 frames, so no legacy prediction; nothing was fatal.
    assert.ok(!inbox.some((m) => m.type === 'error'), JSON.stringify(inbox.filter((m) => m.type === 'error')));
    assert.ok(!inbox.some((m) => m.type === 'prediction'));
    assert.equal(ws.readyState, WebSocket.OPEN);
    // Two missed exposures can divide 32 submitted frames into three partial clips.
    // The sender needs each accepted boundary to keep the service clock running through the fresh window.
    send({ type: 'crew_track', robot_id: 'gap-camera', generation: 2 });
    for (let seq = 1; seq <= 37; seq++) {
      const skipped = Number(seq >= 11) + Number(seq >= 22);
      crewFrame('gap-camera', 4, 2, seq, (seq - 1 + skipped) / 8);
    }
    const recovered = await wait(m => m.type === 'crew_prediction' && m.robot_id === 'gap-camera', 'fresh clip after two gaps');
    const boundaries = inbox.filter(m => m.type === 'crew_restart');
    assert.deepEqual(boundaries.map(m => [m.robot_id, m.generation, m.frame_seq]),
      [['gap-camera', 2, 11], ['gap-camera', 2, 22]]);
    assert.deepEqual([recovered.prediction.window_first_seq, recovered.prediction.frame_seq], [22, 37]);
    // Untracking stops a robot; its frames are then rejected.
    send({ type: 'crew_untrack', robot_id: 'g1-01', generation: 1 });
    crewFrame('g1-01', 1, 1, 17);
    assert.equal((await wait((m) => m.type === 'crew_reject' && m.robot_id === 'g1-01' && m.frame_seq === 17, 'untracked g1')).reason, 'untracked');
  });
