/** Record real robot-eye RGB inputs and later executed motion at the same camera clock. */
import { closeSync, openSync, writeFileSync } from 'node:fs';
import { createRequire } from 'node:module';
import { resolve } from 'node:path';
import { pathToFileURL } from 'node:url';
import { parseArgs } from 'node:util';

const fps = 8, clipLength = 16, width = 256, height = 256;
const rgbLength = width * height * 3;
const usage = [
  'Record RGB and future accepted chassis motion from a running FrankenRobotics kitchen.',
  'From the repository root, run (cd web && bun install --frozen-lockfile) and install Google Chrome.',
  'Start the local kitchen using the instructions in web/README.md, or pass its existing URL.',
  'node tools/kitchen_demo/capture_eye_trajectory.mjs --out clips.jsonl [--url <kitchen-url>] [--robot-id <exact-id>] [--clips 1] [--future-frames 8] [--timeout-s 120]',
  'Each JSONL record contains 16 original 256x256 RGB frames at 8 Hz, followed by the requested number of future poses in the final input chassis frame.',
  'The output must be a new file. A timeout leaves any complete records already written and exits with failure.',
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

export class EyeTrajectoryWindows {
  constructor(futureFrames = 8) {
    this.futureFrames = positiveInteger(futureFrames, 'future frames', 128);
    this.cameras = new Map();
  }

  add(f) {
    if (
      !f || typeof f.robot_id !== 'string' || !f.robot_id || !Number.isSafeInteger(f.generation) ||
      f.generation < 0 ||
      !Number.isSafeInteger(f.exposure_tick) || f.exposure_tick < 0 ||
      ![f.capture_time_s, f.x_m, f.y_m, f.yaw_rad, f.sensor_speed_mps].every(Number.isFinite) ||
      f.capture_time_s < 0 ||
      f.width !== width || f.height !== height || typeof f.rgb_base64 !== 'string' ||
      f.rgb_base64.length !== 4 * rgbLength / 3 || Buffer.from(f.rgb_base64, 'base64').length !== rgbLength
    ) {
      throw new Error('Invalid RGB exposure, accepted pose, or exposure clock');
    }
    sampledSafety(f);
    let stream = this.cameras.get(f.robot_id);
    if (stream && f.generation < stream.generation) return;
    if (!stream || f.generation > stream.generation) {
      stream = { generation: f.generation, frames: [], lastTick: -1, lastTime: -1 };
      this.cameras.set(f.robot_id, stream);
    }
    if (f.exposure_tick <= stream.lastTick || f.capture_time_s <= stream.lastTime) return;
    if (Math.abs(f.capture_time_s - stream.lastTime - 1 / fps) > 1e-6) stream.frames = [];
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
      robot_id: f.robot_id,
      generation: f.generation,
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

async function main() {
  const { values } = parseArgs({
    options: {
      help: { type: 'boolean' },
      out: { type: 'string' },
      url: { type: 'string', default: 'http://127.0.0.1:18795/kitchen/?scenario=patrol&robot=optimus' },
      'robot-id': { type: 'string' },
      clips: { type: 'string', default: '1' },
      'future-frames': { type: 'string', default: '8' },
      'timeout-s': { type: 'string', default: '120' },
    },
  });
  if (values.help) {
    console.log(usage);
    return;
  }
  if (!values.out) throw new Error(usage);
  const url = new URL(values.url);
  if (!['http:', 'https:'].includes(url.protocol)) throw new Error('Expected an HTTP kitchen URL');
  const count = positiveInteger(values.clips, 'clips', 10000);
  const timeout = positiveInteger(values['timeout-s'], 'timeout seconds', 3600) * 1000;
  const windows = new EyeTrajectoryWindows(values['future-frames']);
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
  let fd, timer, written = 0, accepting = true;
  try {
    const page = await browser.newPage();
    let resolveDone, rejectDone;
    const done = new Promise((yes, no) => {
      resolveDone = yes;
      rejectDone = no;
    });
    done.catch(() => {}); // A startup error can reach the callback before navigation returns.
    await page.exposeFunction('recordKitchenExposure', (sample, source) => {
      if (!accepting || written >= count || values['robot-id'] && sample.robot_id !== values['robot-id']) return;
      try {
        const clip = windows.add(sample);
        if (!clip) return;
        fd ??= openSync(values.out, 'wx');
        writeFileSync(fd, JSON.stringify({ ...clip, source }) + '\n');
        written++;
        if (written === count) resolveDone();
      } catch (e) {
        accepting = false;
        rejectDone(e);
      }
    });
    await page.addInitScript(() => {
      const sources = new Map();
      window.__KITCHEN_RGB_EXPOSURE__ = (sample) => {
        if (sample.exposure_tick === 0) return;
        const previous = sources.get(sample.robot_id);
        if (!previous || previous.generation !== sample.generation) {
          const stats = window.__KITCHEN_DEMO__.getStats();
          sources.set(sample.robot_id, {
            generation: sample.generation,
            scene: stats.sceneId,
            renderer: stats.renderer,
            physics: stats.physicsBackend,
            camera_mode: stats.wmMode,
          });
        }
        void window.recordKitchenExposure(sample, sources.get(sample.robot_id));
      };
    });
    page.on('pageerror', rejectDone);
    timer = setTimeout(
      () => rejectDone(new Error('Capture timed out with ' + written + '/' + count + ' complete clips')),
      timeout,
    );
    await page.goto(url.href, { waitUntil: 'domcontentloaded', timeout });
    await page.waitForFunction(
      () => {
        const stats = window.__KITCHEN_DEMO__?.getStats();
        return stats?.error || stats?.renderReady;
      },
      undefined,
      { timeout },
    );
    const startupError = await page.evaluate(() => window.__KITCHEN_DEMO__.getStats().error);
    if (startupError) throw new Error('Kitchen initialization failed: ' + startupError);
    await done;
    const source = await page.evaluate(() => {
      const s = window.__KITCHEN_DEMO__.getStats();
      return { scene: s.sceneId, renderer: s.renderer, physics: s.physicsBackend, camera_model: s.wmSource };
    });
    console.log(JSON.stringify({ output: resolve(values.out), clips: written, source }));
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
