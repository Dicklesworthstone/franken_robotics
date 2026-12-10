/** Verify the selected patrol eye on a built kitchen URL, optionally connected to its real BADAS worker. */
import assert from 'node:assert/strict';
import {createHash} from 'node:crypto';
import {createRequire} from 'node:module';
import {parseArgs} from 'node:util';

const {values} = parseArgs({options: {url: {type: 'string'}, checkpoint: {type: 'boolean'}}});
if (!values.url) throw Error('Pass --url <kitchen URL> and optionally --checkpoint for a live BADAS launcher');
const url = new URL(values.url);
url.searchParams.set('scenario', 'patrol');
url.searchParams.set('robot', 'optimus');
url.searchParams.set('wm_ws', values.checkpoint ? '/ws' : '');
url.searchParams.set('cameras', 'selected');
const {chromium} = createRequire(new URL('../../web/package.json', import.meta.url))('playwright-core');
const browser = await chromium.launch({channel: 'chrome', headless: true, args: [
  ...(process.platform === 'darwin' ? ['--use-gl=angle', '--use-angle=metal'] : []),
  '--enable-gpu', '--enable-unsafe-webgpu', '--ignore-gpu-blocklist',
]});
try {
  const page = await browser.newPage();
  const raw = new Map(), wire = new Map();
  const key = f => [f.robot_id, f.generation, f.exposure_tick].join('/');
  function sample(f) {
    return {rgb: createHash('sha256').update(Buffer.from(f.rgb_base64, 'base64')).digest('hex'), speed: f.sensor_speed_mps, t: f.capture_time_s};
  }
  await page.exposeFunction('checkEyeExposure', f => { raw.set(key(f), sample(f)); });
  await page.addInitScript(() => { window.__KITCHEN_RGB_EXPOSURE__ = f => { void window.checkEyeExposure(f); }; });
  page.on('websocket', socket => socket.on('framesent', ({payload}) => {
    const f = JSON.parse(payload);
    if (f.type === 'fpv') wire.set(key(f), {sample: sample(f), seq: f.frame_seq});
  }));
  await page.goto(url.href);
  let generation = -1;
  for (const id of ['optimus-01', 'ackermann-tug-01']) {
    if (generation >= 0) await page.evaluate(id => window.__KITCHEN_DEMO__.selectFocal(id), id);
    const handle = await page.waitForFunction(({id, trained}) => {
      const k = window.__KITCHEN_DEMO__, s = k?.getStats();
      if (s?.error) throw Error(s.error);
      if (!s || s.focalRobot !== id || s.fpvRobot !== id || s.fpvExposure?.robot_id !== id) return false;
      const prediction = k.getLatestWm(), applied = s.lastAppliedPrediction;
      if (trained && (prediction?.model_source !== 'badas3-mps' || applied?.robot_id !== id ||
          prediction.robot_id !== id || prediction.frame_seq !== applied.frame_seq || prediction.generation !== s.cameraGeneration)) return false;
      if (!trained && s.wmMode !== 'browser-edge') return false;
      return {robot_id: id, generation: s.cameraGeneration, exposure_tick: trained ? applied.exposure_tick : s.fpvExposure.exposure_tick,
        frame_seq: trained ? prediction.frame_seq : s.fpvExposure.frame_seq, speed: trained ? prediction.speed_mps : null};
    }, {id, trained: Boolean(values.checkpoint)}, {timeout: 120_000});
    const exposure = await handle.jsonValue(), k = key(exposure);
    assert(exposure.generation > generation);
    generation = exposure.generation;
    assert(raw.has(k), 'Missing original raw RGB for ' + k);
    if (values.checkpoint) {
      assert.equal(wire.get(k)?.seq, exposure.frame_seq);
      assert.deepEqual(wire.get(k)?.sample, raw.get(k));
      assert(Math.abs(exposure.speed - raw.get(k).speed) < 1e-5);
    }
    console.log(JSON.stringify({...exposure, camera: raw.get(k), checkpoint: Boolean(values.checkpoint)}));
  }
} finally {
  await browser.close();
}
