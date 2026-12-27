import {expect, test} from 'bun:test';
import {BADAS_CHECKPOINT_SHA256, BADAS_COMPACT, CLIP_FRAMES, FRAME_PERIOD_S, MAX_CONTROL_LAG_FRAMES, OPTICAL_STEP_S, CrewCameras, WeightedCamera, browserCheckpoint, cameraCommand, encodeCameraRgb, fixedMechanicsSteps, requireKitchenCheckpoint, restoreCameraImage} from './kitchen/weighted_camera';
import {initKitchenWasm} from './kitchen/badas_edge';
import {CommissaryFleetController} from './kitchen/lie_fleet';

test('live physics advances through download, shader warmup and a full backlog while lockstep waits', () => {
  const crew = new CrewCameras();
  crew.roster(['a', 'b'], 0);
  expect(crew.clockHold(false, false)).toBeNull();
  expect(crew.clockHold(true, false)).toBe('connection');
  const camera = crew.streams.get('b')!.camera;
  for (let i = 0; i < 3 * CLIP_FRAMES; i++) {
    camera.frame('rgb', {tick: 4 * i, timeS: i * FRAME_PERIOD_S, speedMps: 0.2});
    expect(crew.clockHold(false, true)).toBeNull();
    expect(crew.clockHold(true, true)).toBe(i + 1 < CLIP_FRAMES ? null : 'inference');
  }
  expect(crew.inferenceBacklogFull).toBe(true);
  expect(cameraCommand(camera.controlPrediction, 6).source).toBe('idle');
  crew.roster(['a'], 6);
  expect(crew.clockHold(true, true)).toBeNull();
});

test('interactive views use the compact model and historical lockstep runs retain the reference', () => {
  const model = (params: string) => browserCheckpoint(new URLSearchParams(params));
  expect(model('')).toBe(BADAS_COMPACT);
  expect(model('badas=off')).toBe(BADAS_COMPACT);
  expect(model('badas=fp32').precision).toBe('fp32');
  expect(model('evaluation=lockstep')).toBe(model('badas=fp32'));
  expect(model('evaluation=lockstep&badas=webgpu')).toBe(BADAS_COMPACT);
  expect(BADAS_COMPACT.download).toBeLessThan(model('badas=fp32').download * 0.3);
});

// A warm site cache can hide a packer change that breaks every cold install.
// Repack the real reference without keeping a second copy of the weights.
const referenceDir = process.env.KITCHEN_COMPACT_TEST_SOURCE;
test.skipIf(!referenceDir)('a fresh FP32 export packs to the interactive browser pin', async () => {
  const packer = new URL('../../tools/kitchen_demo/quantize_browser_badas.mjs', import.meta.url);
  const {quantizeCheckpoint} = await import(packer.href);
  let written = 0;
  const packed = await quantizeCheckpoint(referenceDir, '', {
    ...BADAS_COMPACT,
    write(_path: string, bytes: Uint8Array) { written += bytes.byteLength; },
  });
  expect(packed.manifestSha256).toBe(BADAS_COMPACT.digest);
  expect(packed.precision).toBe(BADAS_COMPACT.precision);
  expect(packed.bytes).toBe(BADAS_COMPACT.download);
  expect(written).toBe(BADAS_COMPACT.bytes);
}, 900_000);

test('the kitchen requires the released checkpoint on this device and a native solver at tick zero', async () => {
  const ready = {type:'ready', mode:'nexar-hf', model_source:'badas3-webgpu', checkpoint_sha256:BADAS_CHECKPOINT_SHA256,
    model_id:'empiricearth/badas-3.0@3.10.0', precision:BADAS_COMPACT.precision, manifest_sha256:BADAS_COMPACT.digest,
    crew:{protocol:'frob.kitchen.crew/1', window_frames:16, fps:8}};
  requireKitchenCheckpoint(ready, BADAS_COMPACT);
  const reference = browserCheckpoint(new URLSearchParams('badas=fp32'));
  expect(() => requireKitchenCheckpoint(ready, reference)).toThrow();
  requireKitchenCheckpoint({...ready, precision:reference.precision, manifest_sha256:reference.digest}, reference);
  for (const bad of [{mode:'synthetic'}, {model_source:'badas-fpv-edge'}, {model_source:'badas3-mps'},
    {model_id:undefined}, {precision:'fp32'}, {manifest_sha256:reference.digest},
    {checkpoint_sha256:undefined}, {checkpoint_sha256:'0'.repeat(64)}, {crew:{...ready.crew, fps:10}}]) {
    expect(() => requireKitchenCheckpoint({...ready, ...bad}, BADAS_COMPACT)).toThrow();
  }
  await initKitchenWasm();
  const native = new CommissaryFleetController();
  expect(native.initializeNativeMechanics()).toBe(true);
  expect(native.snapshot()).toMatchObject({tick:0, engine_backend:'rust-wasm-delassus-frob-lie'});
  expect(new CommissaryFleetController(undefined, 'patrol', undefined, false).initializeNativeMechanics()).toBe(false);
});

test('fast, slow and uneven displays expose the same accepted native poses every four mechanics ticks', async () => {
  expect((await initKitchenWasm())?.WasmKitchenPhysics).toBeDefined();
  const drive = (draws: number[]) => {
    const fleet = new CommissaryFleetController(undefined, 'service');
    const start = fleet.snapshot().robots.find(r => r.id === 'optimus-01')!.pose_blender_m;
    fleet.setTaskPath('optimus-01', [[start.x + 1.2, start.y, 0]], 'camera clock test');
    const input = {source: 'idle', frame_seq: 0, latency_ms: 0, collision_risk: 0, steering_rad: 0, accel_mps2: 0, speed_mps: 0};
    const frames = [];
    let until = 0, remainder = 0;
    for (let draw = 0; draw < 2000 && frames.length < CLIP_FRAMES; draw++) {
      const budget = fixedMechanicsSteps(remainder + draws[draw % draws.length]!, OPTICAL_STEP_S, until - fleet.sim_time_s);
      remainder = budget.remainderS;
      for (let i = 0; i < budget.steps; i++) fleet.step(OPTICAL_STEP_S, input);
      if (fleet.sim_time_s + 1e-9 >= until) {
        const robot = fleet.snapshot().robots.find(r => r.id === 'optimus-01')!;
        frames.push({t: fleet.sim_time_s, tick: fleet.tick, pose: robot.pose_blender_m});
        until += FRAME_PERIOD_S;
      }
    }
    expect(frames.length).toBe(CLIP_FRAMES);
    expect(Math.abs(frames.at(-1)!.pose.x - start.x)).toBeGreaterThan(.10);
    return frames;
  };
  const fast = drive([1 / 144]);
  expect(fast.map(f => f.tick)).toEqual(Array.from({length: CLIP_FRAMES}, (_, i) => i * 4));
  expect(fast.map(f => f.t)).toEqual(Array.from({length: CLIP_FRAMES}, (_, i) => i / 8));
  expect(drive([1 / 60])).toEqual(fast);
  expect(drive([.28, .22])).toEqual(fast);
  expect(drive([.007, .024, .09, .012])).toEqual(fast);
  // A blocked exposure holds still without banking a burst of future steps.
  expect(fixedMechanicsSteps(.5, OPTICAL_STEP_S, 0)).toEqual({steps: 0, remainderS: 0});
  expect(fixedMechanicsSteps(1 / 30, 1 / 30)).toEqual({steps: 1, remainderS: 0});
});

test('camera wire encoding preserves each RGB byte and the bounds of its typed-array view', () => {
  const backing = Uint8Array.from({length: 256 * 256 * 3 + 4}, (_, i) => i % 256);
  for (const length of [0, 1, 2, 3, 8191, 8192, 8193, 256 * 256 * 3]) {
    const rgb = backing.subarray(2, 2 + length);
    const expected = Buffer.from(rgb).toString('base64');
    expect(encodeCameraRgb(rgb)).toBe(expected);
    // Older engines have no typed-array base64 method. Exercise that path on this view only.
    Object.defineProperty(rgb, 'toBase64', {value: undefined});
    expect(encodeCameraRgb(rgb)).toBe(expected);
  }
});

test('inspection retains only the last submitted RGB of the current body across focus changes', () => {
  const crew = new CrewCameras(), ids = ['optimus-01', 'g1-01'];
  crew.roster(ids, 0);
  const eye = crew.streams.get('optimus-01')!.camera, peer = crew.streams.get('g1-01')!.camera;
  const wire: string[] = [];
  const send = (frame: {rgb_base64: string}) => { wire.push(frame.rgb_base64); };
  const dark = encodeCameraRgb(Uint8Array.of(0, 1, 2, 3, 4, 5));
  const bright = encodeCameraRgb(Uint8Array.of(255, 128, 19, 47, 0, 7));
  expect(eye.lastSubmission).toBeNull();
  eye.frame(dark, {tick: 0, timeS: 0}, send);
  peer.frame(dark, {tick: 0, timeS: 0}, send);
  const frame = eye.frame(bright, {tick: 4, timeS: .125}, send);
  const held = eye.lastSubmission!;
  expect(held.frame).toBe(frame);
  expect(wire).toEqual([dark, dark, held.frame.rgb_base64]);
  expect([frame.robot_id, frame.generation, frame.frame_seq, frame.exposure_tick, frame.capture_time_s])
    .toEqual(['optimus-01', eye.generation, 2, 4, .125]);
  const rgba = new Uint8ClampedArray(8);
  restoreCameraImage(held.frame.rgb_base64, rgba);
  expect([...rgba]).toEqual([255, 128, 19, 255, 47, 0, 7, 255]);
  expect(() => restoreCameraImage(dark, rgba.subarray(0, 4))).toThrow('size');
  expect(() => eye.frame(dark, {tick: 8, timeS: .25}, () => { throw new Error('send failed'); })).toThrow('send failed');
  expect(eye.lastSubmission).toBe(held);
  expect(eye.sent).toBe(2);
  expect(crew.roster(ids, .25)).toBeNull();
  expect(crew.streams.get('optimus-01')!.camera.lastSubmission).toBe(held);
  crew.roster(ids, .25, 'optimus-01');
  expect(crew.streams.get('optimus-01')!.camera.lastSubmission).toBeNull();
  expect(peer.lastSubmission?.frame.rgb_base64).toBe(dark);
  peer.focus('g1-01');
  expect(peer.lastSubmission).toBeNull();
});

test('a stationary camera forecast removes feedforward while the native pose servo keeps tracking', async () => {
  expect((await initKitchenWasm())?.WasmKitchenPhysics).toBeDefined();
  for (const id of ['optimus-01', 'quad-arm-01']) {
    const advance = (speed: number | null) => {
      const fleet = new CommissaryFleetController(undefined, 'service');
      const robot = fleet.robots.find(r => r.id === id)!;
      robot.pose.t = [7.8, 1.6, 0];
      robot.pose.q = [0, 0, 0, 1];
      robot.yaw_rad = 0;
      fleet.setTaskPath(id, [[8.21, 1.6, 0]], 'Aisle approach');
      const idle = {source: 'idle', frame_seq: 0, latency_ms: 0, collision_risk: 0, steering_rad: 0, accel_mps2: 0, speed_mps: 0};
      const inputs = speed === null ? undefined : new Map([[id, {...idle, source: 'badas3-mps', frame_seq: 16, speed_mps: speed}]]);
      let packet = fleet.snapshot();
      for (let tick = 0; tick < 9; tick++) packet = fleet.step(OPTICAL_STEP_S, idle, inputs);
      const actual = packet.robots.find(r => r.id === id)!;
      expect(actual.wm_fusion.proposal).toEqual(speed === null ? undefined : {steering_rad: 0, speed_mps: speed});
      return actual.pose_blender_m.x - 7.8;
    };
    const stopped = advance(0), below = advance(.049), above = advance(.051), nominal = advance(null);
    expect(stopped).toBeGreaterThan(0);
    expect(below).toBeGreaterThan(stopped);
    expect(above).toBeGreaterThan(below);
    expect(above - below).toBeLessThan(.001);
    expect(nominal - stopped).toBeGreaterThan(.01);
  }
});

function clip(camera: WeightedCamera, robot: string) {
  const focus = camera.focus(robot);
  for (let i = 1; i <= 16; i++) expect(camera.frame('rgb').frame_seq).toBe(i);
  const points = Array.from({length: 64}, (_, i) => [i / 10, i / 20]);
  return {type: 'prediction', robot_id: robot, generation: focus.generation, prediction: {
    frame_seq: 16, capture_time_s: 15/8, model_source: 'badas3-mps', collision_risk: 0.1, risk_logit: -2.2,
    speed_mps: 1, accel_mps2: 0, steering_rad: 0.3, latency_ms: 120, latent_norm: 3.3, latent_delta: 0,
    speed_source: 'head', control_dt_s: 0.1, control_plan: Array.from({length:64}, () =>
      ({accel_mps2: 0, curvature_inv_m: 3, steering_rad: 0.3, target_speed_mps: 1})),
    latent_groups: Array(16).fill(0.4), latent_summary: {tap: 'pool', count: 1408},
    trajectory_best_mode: 5, trajectory_xy: Array.from({length: 6}, () => points),
    trajectory_mode_probs: [0.1, 0.1, 0.1, 0.1, 0.1, 0.5],
  }};
}

test('measured stop belongs to the final exposure and elapsed forecast interval drives the robot', () => {
  const camera = new WeightedCamera(), id = 'quad-arm-01', origin = 150;
  const packet = clip(new WeightedCamera(), id);
  camera.focus(id);
  for (let i = 0; i < 16; i++) {
    const speedMps = i === 15 ? 0 : 0.52;
    expect(camera.frame('rgb', {tick: 60 + i * 4, timeS: origin + i / 8, speedMps}).sensor_speed_mps).toBe(speedMps);
  }
  const anchor = origin + 15 / 8;
  const controls = Array.from({length:64}, (_, i) => ({accel_mps2: i ? -1 : 2,
    curvature_inv_m: -0.5, steering_rad: i === 1 ? -0.01 : 0, target_speed_mps: Math.max(0, 0.2 - 0.1*i)}));
  const prediction = {...packet.prediction, capture_time_s: anchor, speed_mps: 0, speed_source: 'sensor',
    steering_rad: 0, accel_mps2: 2, control_plan: controls};
  expect(() => camera.accept({...packet, prediction}, 'webgpu')).toThrow();
  for (const change of [{speed_source:'head'}, {speed_mps:.52}, {control_plan:controls.slice(1)}]) {
    expect(() => camera.accept({...packet,prediction:{...prediction,...change}}, 'nexar-hf')).toThrow();
  }
  const p = camera.accept({...packet, prediction:{...prediction, model_source:'badas3-webgpu'}}, 'webgpu');
  expect(cameraCommand(p, anchor)).toMatchObject({sensor_speed_mps: 0, selected_mode_probability: .5});
  expect(cameraCommand(p, anchor + 6.4).selected_mode_probability).toBeUndefined();
  expect(cameraCommand(p, anchor).speed_mps).toBe(0.2);
  expect(cameraCommand(p, anchor + 0.1)).toMatchObject({accel_mps2:-1, steering_rad:-0.01, speed_mps:0.1});
  expect(cameraCommand(p, anchor + 0.2).speed_mps).toBe(0);
  expect(cameraCommand(p, anchor - 0.01).source).toBe('idle');
  expect(cameraCommand(p, anchor - 5e-10).source).toBe('idle');
  expect(cameraCommand(p, anchor + 6.4).source).toBe('idle');
});

test('a selected eye picked mid-shift binds the result to its physical exposure and retires stale control', () => {
  const cam = new WeightedCamera(), id = 'g1-01', origin = 87.75, startTick = 2812;
  const packet = clip(new WeightedCamera(), id);
  cam.focus(id);
  const frame = (i: number) => cam.frame('rgb', {tick: startTick + 4 * (i - 1), timeS: origin + (i - 1) * FRAME_PERIOD_S});
  for (let i = 1; i <= CLIP_FRAMES; i++) frame(i);
  expect(() => cam.accept(packet, 'nexar-hf')).toThrow();
  const end = CLIP_FRAMES - 1;
  const head = cam.accept({...packet, prediction: {...packet.prediction, capture_time_s: origin + end * FRAME_PERIOD_S}}, 'nexar-hf');
  expect(head?.exposure_tick).toBe(startTick + 4 * end);
  expect(cam.controlPrediction).toBe(head);
  for (let i = 1; i <= MAX_CONTROL_LAG_FRAMES; i++) frame(CLIP_FRAMES + i);
  expect(cam.controlPrediction).toBe(head);
  frame(CLIP_FRAMES + MAX_CONTROL_LAG_FRAMES + 1);
  expect(cam.controlPrediction).toBeNull();
  expect(cam.latest).toBe(head);
});

test('a delayed eye readback cannot publish twice, arrive out of order or cross a seeded reset', async () => {
  const eye = new WeightedCamera();
  const {generation} = eye.focus('optimus-01');
  const start = {tick: 0, timeS: 0}, next = {tick: 4, timeS: .125};
  const send = async (at: typeof start) => {
    const rgb = await Promise.resolve(new Uint8Array([21, 35, 38]));
    if (eye.ownsReadback(generation, at)) eye.frame(encodeCameraRgb(rgb), at);
  };
  const pending = send(start);
  expect(eye.sent).toBe(0);
  await pending;
  await send(start);
  expect(eye.sent).toBe(1);
  await send(next);
  expect(eye.sent).toBe(2);
  for (const late of [start, next, {tick: 8, timeS: .125}, {tick: 4, timeS: .25}]) {
    expect(eye.ownsReadback(generation, late)).toBe(false);
    expect(() => eye.frame('stale', late)).toThrow('Out-of-order');
  }
  const stale = send({tick: 8, timeS: .25});
  eye.focus('optimus-01');
  await stale;
  expect(eye.sent).toBe(0);
  expect(eye.lastSubmission).toBeNull();
  expect(eye.ownsReadback(eye.generation, start)).toBe(true);
  expect(eye.frame('fresh', start).frame_seq).toBe(1);
});

test('a camera that joins mid-shift checks both ends of the clip against the exposed poses', () => {
  const id = 'optimus-01', crew = new CrewCameras(), origin = 87.75, startTick = 2633;
  const [track] = crew.roster([id], origin)!;
  const cam = crew.streams.get(id)!.camera;
  const head = clip(new WeightedCamera(), id).prediction;
  for (let i = 0; i < CLIP_FRAMES; i++) {
    const exposure = {tick: startTick + 4 * i, timeS: origin + i / 8};
    const sent = cam.frame('rgb', exposure);
    expect(sent.exposure_tick).toBe(exposure.tick);
    expect(sent.capture_time_s).toBe(exposure.timeS);
  }
  const prediction = {...head, window_first_seq: 1, window_start_s: origin, window_first_exposure_tick: startTick,
    capture_time_s: origin + 15 / 8, exposure_tick: startTick + 60, clip_blake3: 'a'.repeat(64)};
  const result = {type: 'crew_prediction', ...track, prediction};
  for (const mismatch of [{window_first_exposure_tick: startTick + 1}, {exposure_tick: startTick + 61},
    {window_start_s: 0}, {capture_time_s: 15 / 8}]) {
    expect(() => crew.accept({...result, prediction: {...prediction, ...mismatch}}, 'nexar-hf', startTick + 65)).toThrow();
    expect(cam.latest).toBeNull();
  }
  expect(crew.accept(result, 'nexar-hf', startTick + 65)?.exposure_tick).toBe(startTick + 60);
  expect(cam.latest?.capture_time_s).toBe(origin + 15 / 8);
  expect(crew.streams.get(id)!.receivedTick).toBe(startTick + 65);
  expect(() => cam.frame('rgb')).toThrow('clock changed');
  expect(cam.sent).toBe(CLIP_FRAMES);
  for (const exposure of [{timeS: NaN, tick: 5}, {timeS: 2, tick: -1}]) {
    expect(() => cam.frame('rgb', exposure)).toThrow('Invalid camera exposure');
  }
  crew.roster([id], origin + 5, true);
  expect(crew.accept(result, 'nexar-hf', startTick + 99)).toBeNull();
});

test('the crew inspector only accepts a whole new clip after an interrupted exposure', () => {
  const crew = new CrewCameras(), id = 'g1-01';
  const [track] = crew.roster([id], 0)!;
  const stream = crew.streams.get(id)!;
  const head = clip(new WeightedCamera(), id).prediction;
  const result = (seq: number) => ({type: 'crew_prediction', ...track, prediction: {...head,
    frame_seq: seq, window_first_seq: seq - CLIP_FRAMES + 1, window_start_s: (seq - CLIP_FRAMES) * FRAME_PERIOD_S,
    capture_time_s: (seq - 1) * FRAME_PERIOD_S, clip_blake3: 'a'.repeat(64)}});
  for (let seq = 1; seq <= 33; seq++) stream.camera.frame('rgb');
  stream.camera.lastInterrupted = 17;
  expect(crew.accept(result(16), 'nexar-hf', 130)).toBeNull();
  expect(crew.accept(result(32), 'nexar-hf', 131)).toBeNull();
  expect(stream.inferences).toBe(0);
  expect(stream.camera.latest).toBeNull();
  expect(crew.accept(result(33), 'nexar-hf', 132)?.frame_seq).toBe(33);
  expect(stream.inferences).toBe(1);
  expect(stream.camera.controlPrediction?.frame_seq).toBe(33);
  stream.camera.lastInterrupted = 33;
  expect(stream.camera.controlPrediction).toBeNull();
});

test('streaming continues during inference and older windows cannot replace current control', () => {
  const camera = new WeightedCamera();
  const previous = clip(camera, 'humanoid-01');
  const current = clip(camera, 'humanoid-01');
  expect(camera.waiting).toBe(true);
  expect(camera.frame('rgb').frame_seq).toBe(17);
  expect(camera.accept(previous, 'nexar-hf')).toBeNull();
  expect(camera.accept({...current, robot_id: 'other'}, 'nexar-hf')).toBeNull();
  expect(camera.accept({...current, prediction: {...current.prediction, frame_seq: 15}}, 'nexar-hf')).toBeNull();
  expect(camera.latest).toBeNull();
  const result = camera.accept(current, 'nexar-hf')!;
  expect(result.candidate_trajectories.filter(arc => arc.chosen).map(arc => arc.id)).toEqual(['mode_5']);
  expect(result.mode_probabilities).toEqual(current.prediction.trajectory_mode_probs);
  // A video estimate cannot establish that the feet have started walking.
  expect(cameraCommand(result, result.capture_time_s).sensor_speed_mps).toBeUndefined();
  expect(result.patch_risk_16x16).toEqual([]);
  expect(result.latent_channels).toBe(1408);
  expect(camera.waiting).toBe(false);
  expect(camera.accept(current, 'nexar-hf')).toBeNull();
  for (let i = 18; i <= 64; i++) expect(camera.frame('rgb').frame_seq).toBe(i);
  const newer = {...current, prediction: {...current.prediction, frame_seq: 48, capture_time_s: 47 / 8}};
  expect(camera.accept(newer, 'nexar-hf')?.frame_seq).toBe(48);
  expect(camera.waiting).toBe(true);
  expect(camera.accept({...newer, prediction: {...newer.prediction, frame_seq: 32, capture_time_s: 31/8}}, 'nexar-hf')).toBeNull();
  expect(camera.accept({...newer, prediction: {...newer.prediction, frame_seq: 80, capture_time_s: 79/8}}, 'nexar-hf')).toBeNull();
  camera.focus('another-robot');
  expect(camera.sent).toBe(0);
  expect(camera.latest).toBeNull();
});

test('checkpoint identity, measured channels and multi-mode geometry are validated together', () => {
  const camera = new WeightedCamera();
  const packet = clip(camera, 'robot');
  for (const change of [
    {model_source: 'synthetic'}, {capture_time_s: 2}, {latent_norm: NaN}, {latent_summary: {tap: 'pool', count: 16}},
    {trajectory_best_mode: 6}, {trajectory_mode_probs: Array(6).fill(0.9)}, {trajectory_xy: [[[0, 1]]]},
    {trajectory_best_mode: 0},
  ]) {
    expect(() => camera.accept({...packet, prediction: {...packet.prediction, ...change}}, 'nexar-hf')).toThrow();
    expect(camera.latest).toBeNull();
  }
  const synthetic = camera.accept({...packet, prediction: {...packet.prediction,
    model_source: 'synthetic', trajectory_xy: [], risk_logit: null, latent_summary: {tap: 'kitchen-summary', count: 64},
  }}, 'synthetic')!;
  expect(synthetic.model_source).toBe('synthetic');
  expect(synthetic.candidate_trajectories).toEqual([]);
});

test('independent camera windows survive selection and reject output after a body swap or removal', () => {
  const fleet = new CrewCameras();
  const ids = ['optimus-01', 'quad-arm-01'];
  const rows = fleet.roster(ids, 12)!;
  const [humanoid, dog] = ids.map(id => fleet.streams.get(id)!);
  expect(fleet.nextSampleS).toBe(12);
  const sample = clip(new WeightedCamera(), ids[0]!);
  const packet = (i: number) => ({...sample, ...rows[i], type:'crew_prediction', prediction:{
    ...sample.prediction, window_first_seq:1, window_start_s:0, clip_blake3:'a'.repeat(64)}});
  for (let i = 0; i < 16; i++) {
    humanoid!.camera.frame('rgb');
    if (i !== 15) dog!.camera.frame('rgb');
  }
  expect(fleet.accept(packet(1), 'nexar-hf', 10)).toBeNull();
  expect(fleet.accept(packet(0), 'nexar-hf', 11)?.robot_id).toBe(ids[0]!);
  expect(fleet.roster([...ids].reverse(), 13)).toBeNull();
  dog!.camera.frame('rgb');
  expect(fleet.accept(packet(1), 'nexar-hf', 12)?.robot_id).toBe(ids[1]!);
  expect(humanoid!.receivedTick).toBe(11);
  const swapped = fleet.roster(ids, 14, ids[0]!)!;
  expect(swapped[0]!.generation).toBeGreaterThan(rows[0]!.generation);
  expect(fleet.streams.get(ids[0]!)!.camera.sent).toBe(0);
  expect(fleet.streams.get(ids[1]!)).toBe(dog!);
  expect(fleet.accept(packet(0), 'nexar-hf', 13)).toBeNull();
  fleet.roster([ids[0]!], 15);
  expect(fleet.accept(packet(1), 'nexar-hf', 14)).toBeNull();
  const returned = fleet.roster(ids, 16)!;
  expect(returned[1]!.generation).toBeGreaterThan(rows[1]!.generation);
});

test('the slowest camera bounds the crew clock and can resume after a result, clip restart or removal', () => {
  const fleet = new CrewCameras(), ids = ['optimus-01', 'quad-arm-01'];
  const rows = fleet.roster(ids, 0)!;
  const fast = fleet.streams.get(ids[0]!)!.camera, slow = fleet.streams.get(ids[1]!)!.camera;
  const result = clip(new WeightedCamera(), ids[1]!);
  for (let f = 0; f < MAX_CONTROL_LAG_FRAMES - 1; f++) slow.frame('rgb');
  expect(fleet.inferenceBacklogFull).toBe(false);
  slow.frame('rgb');
  expect(fleet.inferenceBacklogFull).toBe(true);
  expect(fast.inferenceBacklogFull).toBe(false);
  expect(fleet.accept({...result, ...rows[1], type:'crew_prediction', prediction:{...result.prediction,
    window_first_seq:1, window_start_s:0, clip_blake3:'b'.repeat(64)}}, 'nexar-hf', 128)?.frame_seq).toBe(CLIP_FRAMES);
  expect(fleet.inferenceBacklogFull).toBe(false);
  for (let f = 0; f < CLIP_FRAMES; f++) slow.frame('rgb');
  expect(fleet.inferenceBacklogFull).toBe(true);
  slow.lastInterrupted = slow.sent;
  expect(fleet.inferenceBacklogFull).toBe(false);
  for (let f = 0; f < MAX_CONTROL_LAG_FRAMES; f++) slow.frame('rgb');
  expect(fleet.inferenceBacklogFull).toBe(true);
  fleet.roster([ids[0]!], 12);
  expect(fleet.inferenceBacklogFull).toBe(false);
});

test('accepted camera gaps keep the service clock running until a complete fresh clip', () => {
  const crew = new CrewCameras(), id = 'g1-01', peer = 'quad-arm-01';
  const [track, peerTrack] = crew.roster([id, peer], 0)!;
  const camera = crew.streams.get(id)!.camera, other = crew.streams.get(peer)!.camera;
  const head = clip(new WeightedCamera(), id).prediction;
  const exposure = (seq: number, skips: boolean) => {
    const n = seq - 1 + Number(skips && seq >= 11) + Number(skips && seq >= 22);
    return {tick: 4 * n, timeS: n * FRAME_PERIOD_S};
  };
  const result = (seq: number, key: typeof track, skips: boolean) => {
    const first = seq - CLIP_FRAMES + 1, from = exposure(first, skips), to = exposure(seq, skips);
    return {type: 'crew_prediction', ...key, prediction: {...head, frame_seq: seq, window_first_seq: first,
      window_start_s: from.timeS, window_first_exposure_tick: from.tick, capture_time_s: to.timeS,
      exposure_tick: to.tick, clip_blake3: 'b'.repeat(64)}};
  };
  for (let seq = 1; seq <= 37; seq++) {
    expect(crew.inferenceBacklogFull).toBe(false);
    camera.frame('rgb', exposure(seq, true));
    if (seq <= 16) other.frame('rgb', exposure(seq, false));
    if (seq === 16) expect(crew.accept(result(seq, peerTrack, false), 'nexar-hf', 64)?.frame_seq).toBe(16);
    if (seq === 11 || seq === 22) crew.updateWindow({type: 'crew_restart', ...track, frame_seq: seq});
    if (seq === 32) {
      expect(camera.windowFill).toBe(11);
      expect(camera.waiting).toBe(false);
      expect(crew.accept(result(seq, track, true), 'nexar-hf', 132)).toBeNull();
    }
  }
  expect(camera.waiting).toBe(true);
  expect(crew.accept(result(37, track, true), 'nexar-hf', 160)?.frame_seq).toBe(37);
  expect(other.controlPrediction?.frame_seq).toBe(16);
  crew.updateWindow({type: 'crew_restart', ...track, frame_seq: 11});
  crew.updateWindow({type: 'crew_reject', ...track, generation: 99, reason: 'frozen', frame_seq: 37});
  expect(camera.controlPrediction?.frame_seq).toBe(37);
  expect(() => crew.updateWindow({type: 'crew_restart', ...track, frame_seq: 38})).toThrow('window boundary');
  crew.updateWindow({type: 'crew_reject', ...track, reason: 'frozen', frame_seq: 37});
  expect(camera.controlPrediction).toBeNull();
  expect(camera.windowFill).toBe(0);
  expect(other.controlPrediction?.frame_seq).toBe(16);
});

test('a paused body replacement retires its last BADAS proposal and Lie command before the next step', async () => {
  expect((await initKitchenWasm())?.WasmKitchenPhysics).toBeDefined();
  const fleet = new CommissaryFleetController(undefined, 'service'), id = 'optimus-01', peer = 'quad-arm-01';
  const start = fleet.snapshot().robots.find(r => r.id === id)!.pose_blender_m;
  fleet.setTaskPath(id, [[start.x + .8, start.y, 0]], 'delivery to prep');
  const idle = {source: 'idle', frame_seq: 0, latency_ms: 0, collision_risk: 0, steering_rad: 0, accel_mps2: 0, speed_mps: 0};
  const optical = {...idle, source: 'badas3-mps', frame_seq: 16, speed_mps: 1, steering_rad: .3};
  const previous = fleet.step(OPTICAL_STEP_S, idle, new Map([[id, optical], [peer, optical]]));
  const robot = previous.robots.find(r => r.id === id)!, other = previous.robots.find(r => r.id === peer)!;
  expect(robot.wm_fusion.proposal).toEqual({speed_mps: 1, steering_rad: .3});
  expect(robot.lie_control.log_error_norm).toBeGreaterThan(0);
  fleet.setRobotArchetype(id, 'optimus');
  const same = fleet.snapshot().robots.find(r => r.id === id)!;
  expect(same.wm_fusion).toEqual(robot.wm_fusion);
  expect(same.lie_control).toEqual(robot.lie_control);
  fleet.setRobotArchetype(id, 'g1');
  const snapshot = fleet.snapshot(), changed = snapshot.robots.find(r => r.id === id)!;
  expect(snapshot.tick).toBe(previous.tick);
  expect(changed.archetype_id).toBe('g1');
  expect(changed.pose_blender_m).toEqual(robot.pose_blender_m);
  expect(changed.goal_pose_blender_m).toEqual(robot.goal_pose_blender_m);
  expect(changed.wm_fusion).toMatchObject({used_wm: false, source: 'baseline', frame_seq: 0, evasion_offset_m: 0});
  expect(changed.wm_fusion.proposal).toBeUndefined();
  expect(changed.lie_control).toMatchObject({chart: 'Identity', log_error_norm: 0, power_w: 0, xi_error_6d: [0, 0, 0, 0, 0, 0]});
  expect(changed.desired_pose_blender_m).toMatchObject({x: changed.pose_blender_m.x, y: changed.pose_blender_m.y, yaw: changed.pose_blender_m.yaw});
  expect(changed.raw_subgoal_blender_m).toEqual(changed.desired_pose_blender_m);
  expect(changed.contact_point_world_m).toBeNull();
  expect(snapshot.robots.find(r => r.id === peer)).toEqual(other);
  const next = fleet.step(OPTICAL_STEP_S, idle).robots.find(r => r.id === id)!;
  expect(next.wm_fusion.used_wm).toBe(false);
  expect(changed.wm_fusion.min_clearance_m).toBe(next.wm_fusion.min_clearance_m);
});
