#!/usr/bin/env node
/**
 * Real zero-mock Headless Chromium E2E verifier for the
 * FrankenRobotics Commissary Kitchen Multi-Robot Demo.
 *
 * Uses the repository's pinned headless browser harness (`viewer/build/browser.mjs`),
 * starts the live `tools/kitchen_demo/server.mjs` (backed by Rust `kitchen_bridge`
 * and `badas_pipe.mjs`) on an ephemeral loopback port, connects Chromium to
 * `http://127.0.0.1:<port>/`, and verifies:
 *   1. Zero console errors, zero uncaught page errors, zero failed network/HTTP requests
 *   2. Real `commissary_catering_3200.glb` + manifests loaded with HTTP 200
 *   3. Main 3D WebGL/WebGPU canvas renders real non-black pixels (`pixelSampleVariance > 0`)
 *   4. FPV pseudo-video canvas streams frames back (`fpv_frames_received > 0`, `wm_inferences > 0`)
 *   5. All 4 robots (`ackermann-tug-01`, `omni-courier-01`, `quadruped-spot-01`,
 *      `mobile-manip-01`) move along distinct valid SE(3) trajectories (`posMoved > 0.1m`)
 *   6. Lie/Cayley control invariants (`cayley_admitted === true`, finite `log_error_norm`)
 *   7. Toggling `speedrack_aisle` hazard (via UI button or `/api/command`) activates the
 *      obstacle and produces a measurable risk/speed/evasion response
 *   8. Clean child browser + server shutdown on both normal exit and errors/signals
 */

import fs from 'node:fs';
import net from 'node:net';
import os from 'node:os';
import path from 'node:path';
import { spawn, spawnSync } from 'node:child_process';
import { setTimeout as delay } from 'node:timers/promises';
import { fileURLToPath } from 'node:url';

import { launch } from '../../viewer/build/browser.mjs';

const HERE = path.dirname(fileURLToPath(import.meta.url));
const REPO_ROOT = path.resolve(HERE, '..', '..');
const SERVER_SCRIPT = path.join(HERE, 'server.mjs');

const REQUIRED_ROBOT_IDS = [
  'ackermann-tug-01',
  'omni-courier-01',
  'quadruped-spot-01',
  'mobile-manip-01',
];

function parseArgs(argv) {
  const opts = {
    port: 18765,
    wmMode: 'synthetic',
    alsoTestAuto: false,
    bridgeBin: process.env.BRIDGE_BIN || '',
    timeoutMs: 60_000,
    observeMs: 4500,
    keepProfile: false,
    outPath: '',
    printJson: false,
  };
  for (let i = 0; i < argv.length; i++) {
    const a = argv[i];
    if (a === '--help' || a === '-h') {
      console.log(`Usage: node tools/kitchen_demo/verify_demo.mjs [options]

Options:
  --port <n>          Preferred loopback port (default: 18765; falls back to OS ephemeral if busy; 0 = ephemeral)
  --wm-mode <mode>    World-model mode: synthetic (default), auto, or nexar-hf
  --also-test-auto    Also run a second pass with --wm-mode auto
  --bridge-bin <path> Path to compiled kitchen_bridge executable
  --timeout-ms <ms>   Overall phase timeout in milliseconds (default: 60000)
  --observe-ms <ms>   Robot trajectory + FPV observation duration in ms (default: 4500)
  --keep-profile      Keep temp Chromium profile dir for debugging
  --out <file>        Write JSON verification report to file
  --json              Print full JSON verification report to stdout
`);
      process.exit(0);
    } else if (a === '--port') {
      opts.port = Number(argv[++i]);
    } else if (a === '--wm-mode') {
      opts.wmMode = argv[++i];
    } else if (a === '--also-test-auto') {
      opts.alsoTestAuto = true;
    } else if (a === '--bridge-bin') {
      opts.bridgeBin = path.resolve(argv[++i]);
    } else if (a === '--timeout-ms') {
      opts.timeoutMs = Number(argv[++i]);
    } else if (a === '--observe-ms') {
      opts.observeMs = Number(argv[++i]);
    } else if (a === '--keep-profile') {
      opts.keepProfile = true;
    } else if (a === '--out') {
      opts.outPath = path.resolve(argv[++i]);
    } else if (a === '--json') {
      opts.printJson = true;
    } else {
      throw new Error(`Unknown argument: ${a}`);
    }
  }
  if (!['synthetic', 'auto', 'nexar-hf'].includes(opts.wmMode)) {
    throw new Error(`Invalid --wm-mode: ${opts.wmMode}`);
  }
  if (!Number.isInteger(opts.port) || opts.port < 0 || opts.port > 65535) {
    throw new Error(`Invalid --port: ${opts.port}`);
  }
  return opts;
}

function resolveBridgeBinary(explicitPath) {
  if (explicitPath) {
    if (!fs.existsSync(explicitPath)) {
      throw new Error(`--bridge-bin not found: ${explicitPath}`);
    }
    return explicitPath;
  }
  const bases = Array.from(
    new Set([
      process.env.RCH_TARGET_BASE,
      process.env.TMPDIR,
      os.tmpdir(),
      '/tmp',
    ].filter(Boolean)),
  );
  const triples = ['', 'aarch64-apple-darwin', 'x86_64-apple-darwin', 'x86_64-unknown-linux-gnu'];
  const profiles = ['debug', 'release'];
  const candidates = [];
  for (const base of bases) {
    for (const triple of triples) {
      for (const profile of profiles) {
        candidates.push(
          triple
            ? path.join(base, 'frob-kitchen-bridge', triple, profile, 'examples', 'kitchen_bridge')
            : path.join(base, 'frob-kitchen-bridge', profile, 'examples', 'kitchen_bridge'),
        );
      }
    }
  }
  candidates.push(
    path.join(REPO_ROOT, 'target', 'debug', 'examples', 'kitchen_bridge'),
    path.join(REPO_ROOT, 'target', 'release', 'examples', 'kitchen_bridge'),
  );
  for (const c of candidates) {
    try {
      fs.accessSync(c, fs.constants.X_OK);
      const chk = spawnSync(process.execPath, [SERVER_SCRIPT, '--check-bridge-bin', c], {
        encoding: 'utf8',
        timeout: 5000,
      });
      if (chk.status === 0) return c;
    } catch {}
  }
  if (process.platform === 'darwin') {
    const remoteExec = path.join(HERE, 'remote_bridge_exec.sh');
    try {
      fs.accessSync(remoteExec, fs.constants.X_OK);
      const chk = spawnSync(process.execPath, [SERVER_SCRIPT, '--check-bridge-bin', remoteExec], {
        encoding: 'utf8',
        timeout: 5000,
      });
      if (chk.status === 0) return remoteExec;
    } catch {}
  }
  throw new Error(
    `Compiled kitchen_bridge executable not found. Checked:\n  - ${candidates.slice(0, 8).join('\n  - ')} (and ${Math.max(0, candidates.length - 8)} more)\n` +
      `Build with tools/kitchen_demo/run_demo.sh --native-bridge or pass --bridge-bin <path>.`,
  );
}

async function pickPort(preferred) {
  const probe = (port) =>
    new Promise((resolve, reject) => {
      const srv = net.createServer();
      srv.unref();
      srv.once('error', reject);
      srv.listen(port, '127.0.0.1', () => {
        const chosen = srv.address().port;
        srv.close(() => resolve(chosen));
      });
    });
  if (preferred > 0) {
    try {
      return await probe(preferred);
    } catch {
      // Preferred port is busy; fall back cleanly to an OS-assigned ephemeral port.
    }
  }
  return await probe(0);
}

async function fetchJson(url, options = {}) {
  const res = await fetch(url, options);
  const text = await res.text();
  let json = null;
  try {
    json = JSON.parse(text);
  } catch {}
  return { status: res.status, ok: res.ok, json, text };
}

function validateSe3Robot(robot) {
  const issues = [];
  const pose = robot?.pose_blender_m;
  if (!pose) {
    issues.push(`${robot?.id}: missing pose_blender_m`);
    return issues;
  }
  for (const k of ['x', 'y', 'z', 'roll', 'pitch', 'yaw']) {
    if (!Number.isFinite(pose[k])) {
      issues.push(`${robot.id}: non-finite pose_blender_m.${k}=${pose[k]}`);
    }
  }
  if (!Array.isArray(pose.quat_xyzw) || pose.quat_xyzw.length !== 4 || !pose.quat_xyzw.every(Number.isFinite)) {
    issues.push(`${robot.id}: invalid pose_blender_m.quat_xyzw`);
  } else {
    const qNorm = Math.hypot(...pose.quat_xyzw);
    if (Math.abs(qNorm - 1) > 1e-2) {
      issues.push(`${robot.id}: non-unit quaternion norm=${qNorm.toFixed(6)}`);
    }
  }

  const m = robot.se3_matrix_row_major;
  if (!Array.isArray(m) || m.length !== 16 || !m.every(Number.isFinite)) {
    issues.push(`${robot.id}: invalid se3_matrix_row_major`);
  } else {
    // Bottom row must be [0, 0, 0, 1].
    if (
      Math.abs(m[12]) > 1e-3 ||
      Math.abs(m[13]) > 1e-3 ||
      Math.abs(m[14]) > 1e-3 ||
      Math.abs(m[15] - 1) > 1e-3
    ) {
      issues.push(`${robot.id}: invalid SE(3) bottom row [${m.slice(12).join(', ')}]`);
    }
    // Translation must match pose_blender_m (x, y, z).
    const tErr = Math.hypot(m[3] - pose.x, m[7] - pose.y, m[11] - pose.z);
    if (tErr > 1e-2) {
      issues.push(`${robot.id}: SE(3) translation mismatch err=${tErr.toFixed(4)}m`);
    }
    // Upper-left 3x3 rotation matrix R: check R^T R == I and det(R) == +1.
    const r = [
      [m[0], m[1], m[2]],
      [m[4], m[5], m[6]],
      [m[8], m[9], m[10]],
    ];
    let orthoSq = 0;
    for (let i = 0; i < 3; i++) {
      for (let j = 0; j < 3; j++) {
        const dot = r[0][i] * r[0][j] + r[1][i] * r[1][j] + r[2][i] * r[2][j];
        const target = i === j ? 1 : 0;
        orthoSq += (dot - target) ** 2;
      }
    }
    const orthoErr = Math.sqrt(orthoSq);
    if (orthoErr > 1e-2) {
      issues.push(`${robot.id}: SE(3) rotation not orthogonal ||R^T R - I||_F=${orthoErr.toFixed(5)}`);
    }
    const det =
      r[0][0] * (r[1][1] * r[2][2] - r[1][2] * r[2][1]) -
      r[0][1] * (r[1][0] * r[2][2] - r[1][2] * r[2][0]) +
      r[0][2] * (r[1][0] * r[2][1] - r[1][1] * r[2][0]);
    if (Math.abs(det - 1) > 1e-2) {
      issues.push(`${robot.id}: SE(3) rotation det(R)=${det.toFixed(5)} != +1`);
    }
  }

  const lc = robot.lie_control;
  if (!lc) {
    issues.push(`${robot.id}: missing lie_control`);
  } else {
    if (lc.cayley_admitted !== true) {
      issues.push(`${robot.id}: cayley_admitted=${lc.cayley_admitted} (expected true)`);
    }
    if (!Number.isFinite(lc.log_error_norm) || lc.log_error_norm < 0) {
      issues.push(`${robot.id}: invalid log_error_norm=${lc.log_error_norm}`);
    }
    if (!Number.isFinite(lc.pos_error_m) || !Number.isFinite(lc.rot_error_rad)) {
      issues.push(`${robot.id}: non-finite lie_control pos/rot errors`);
    }
    if (!Number.isFinite(lc.cayley_omega_h) || !(lc.cayley_substeps >= 1)) {
      issues.push(`${robot.id}: invalid cayley_omega_h=${lc.cayley_omega_h} or substeps=${lc.cayley_substeps}`);
    }
  }
  return issues;
}

async function stopServerProcess(proc) {
  if (!proc || proc.exitCode !== null || proc.killed) return;
  const exited = new Promise((resolve) => {
    if (proc.exitCode !== null) return resolve();
    proc.once('exit', () => resolve());
  });
  try {
    proc.kill('SIGTERM');
  } catch {}
  await Promise.race([exited, delay(5000)]);
  if (proc.exitCode === null) {
    // Escalate to process-group SIGKILL so kitchen_bridge / python worker never linger.
    try {
      if (process.platform !== 'win32' && proc.pid) {
        process.kill(-proc.pid, 'SIGKILL');
      } else {
        proc.kill('SIGKILL');
      }
    } catch {
      try { proc.kill('SIGKILL'); } catch {}
    }
    await Promise.race([exited, delay(2000)]);
  }
}

async function runSingleVerificationPass({ wmMode, preferredPort, bridgeBin, timeoutMs, observeMs, keepProfile }) {
  if (!fs.existsSync(SERVER_SCRIPT)) {
    throw new Error(`Kitchen demo server script not found: ${SERVER_SCRIPT}`);
  }

  const port = await pickPort(preferredPort);
  const baseUrl = `http://127.0.0.1:${port}/`;
  const profileDir = fs.mkdtempSync(path.join(os.tmpdir(), 'frob-kitchen-verify-chrome-'));

  let serverProc = null;
  let browser = null;
  const serverLogs = [];
  let cleanedUp = false;

  const cleanup = async () => {
    if (cleanedUp) return;
    cleanedUp = true;
    if (browser) {
      try { await browser.close(); } catch {}
      browser = null;
    }
    if (serverProc) {
      await stopServerProcess(serverProc);
      serverProc = null;
    }
    if (!keepProfile) {
      try { fs.rmSync(profileDir, { recursive: true, force: true }); } catch {}
    }
  };

  const onSignal = async (signalName) => {
    await cleanup();
    process.exit(signalName === 'SIGINT' ? 130 : 143);
  };
  process.once('SIGINT', onSignal);
  process.once('SIGTERM', onSignal);
  process.once('SIGHUP', onSignal);

  const pushLog = (stream, chunk) => {
    const text = chunk.toString();
    for (const line of text.split(/\r?\n/)) {
      if (!line) continue;
      serverLogs.push(`[${stream}] ${line}`);
      if (serverLogs.length > 200) serverLogs.shift();
    }
  };

  const failures = [];
  const report = {
    wm_mode_requested: wmMode,
    wm_mode_active: null,
    port,
    base_url: baseUrl,
    bridge_bin: bridgeBin,
    browser_meta: null,
    glb_load: null,
    canvas_pixels: null,
    fpv_and_wm: null,
    robots: {},
    pairwise_distinctness: null,
    hazard_toggle: null,
    errors_summary: null,
    ok: false,
  };

  try {
    // 1. Start live server.mjs on ephemeral port.
    const serverArgs = [
      SERVER_SCRIPT,
      '--port',
      String(port),
      '--wm-mode',
      wmMode,
      '--bridge-bin',
      bridgeBin,
    ];
    serverProc = spawn(process.execPath, serverArgs, {
      cwd: REPO_ROOT,
      detached: process.platform !== 'win32',
      stdio: ['ignore', 'pipe', 'pipe'],
      env: process.env,
    });
    serverProc.stdout.on('data', (c) => pushLog('stdout', c));
    serverProc.stderr.on('data', (c) => pushLog('stderr', c));

    let serverExitError = null;
    serverProc.once('exit', (code, signal) => {
      serverExitError = new Error(
        `server.mjs exited prematurely (code=${code}, signal=${signal}):\n${serverLogs.join('\n')}`,
      );
    });

    // Wait for /api/health to report ok === true and bridge_alive === true.
    const healthDeadline = Date.now() + Math.min(timeoutMs, 30_000);
    let initialHealth = null;
    while (Date.now() < healthDeadline) {
      if (serverExitError) throw serverExitError;
      try {
        const res = await fetchJson(`${baseUrl}api/health`);
        if (res.status === 200 && res.json?.ok === true && res.json?.bridge_alive === true) {
          initialHealth = res.json;
          break;
        }
      } catch {}
      await delay(150);
    }
    if (!initialHealth) {
      throw new Error(
        `Timed out waiting for ${baseUrl}api/health to become ready.\nServer logs:\n${serverLogs.join('\n')}`,
      );
    }
    report.wm_mode_active = initialHealth.wm_mode;

    // 2. Launch pinned Headless Chromium via viewer/build/browser.mjs (loopback sandbox).
    browser = await launch('chromium', {
      network: 'loopback',
      runnerMode: 'loopback',
      profileDir,
      timeoutMs: 20_000,
    });
    report.browser_meta = {
      browser: browser.meta.browser,
      version: browser.meta.version,
      binary_sha256: browser.meta.binary_sha256,
      host_isolation: browser.meta.host_isolation,
      rasterizer: browser.meta.rasterizer,
      webgl2: browser.meta.webgl2,
    };

    // Navigate to http://127.0.0.1:<port>/ (browser.mjs.open() is file://-only, so we
    // navigate inside the loopback-allowed Chromium tab via location.replace).
    await browser.evaluate(`location.replace(${JSON.stringify(baseUrl)})`);

    const navDeadline = Date.now() + 20_000;
    let navigated = false;
    while (Date.now() < navDeadline) {
      await delay(150);
      try {
        const st = await browser.evaluate(
          `({ href: location.href, readyState: document.readyState })`,
        );
        if (st && st.href.startsWith(baseUrl) && st.readyState === 'complete') {
          navigated = true;
          break;
        }
      } catch {}
    }
    if (!navigated) {
      throw new Error(`Chromium did not reach ${baseUrl} readyState=complete within timeout`);
    }

    // Install in-page error & unhandledrejection collectors alongside CDP consoleErrors().
    await browser.evaluate(`(() => {
      if (!window.__verifyErrors) {
        window.__verifyErrors = [];
        window.addEventListener('error', (ev) => {
          window.__verifyErrors.push('window.error: ' + (ev.message || ev.error?.message || 'unknown'));
        });
        window.addEventListener('unhandledrejection', (ev) => {
          window.__verifyErrors.push('unhandledrejection: ' + (ev.reason?.message || String(ev.reason)));
        });
      }
      return true;
    })()`);

    // 3. Wait for WebSocket connection, GLB load, and real non-black 3D pixels.
    const renderDeadline = Date.now() + Math.min(timeoutMs, 30_000);
    let glbInfo = null;
    let pixelStats = null;
    let wsConnected = false;

    while (Date.now() < renderDeadline) {
      if (serverExitError) throw serverExitError;

      const healthRes = await fetchJson(`${baseUrl}api/health`);
      if (healthRes.ok && healthRes.json?.ws_clients >= 1) {
        wsConnected = true;
      }

      const probe = await browser.evaluate(`new Promise((resolve) => {
        requestAnimationFrame(() => {
          const resources = performance.getEntriesByType('resource').map((e) => ({
            name: e.name,
            status: e.responseStatus,
            transferSize: e.transferSize,
            decodedBodySize: e.decodedBodySize,
          }));
          const glb = resources.find((r) => r.name.includes('commissary_catering_3200.glb')) || null;
          const scene3d = resources.find((r) => r.name.includes('commissary_catering_3200.scene3d.v1.json')) || null;
          const siteMeta = resources.find((r) => r.name.includes('commissary_catering_3200.site_metadata.json')) || null;

          const canvases = Array.from(document.querySelectorAll('canvas'));
          const canvasSummaries = canvases.map((c, idx) => ({
            idx,
            id: c.id || null,
            ariaLabel: c.getAttribute('aria-label') || null,
            width: c.width,
            height: c.height,
            clientWidth: c.clientWidth,
            clientHeight: c.clientHeight,
            area: c.width * c.height,
          }));

          // Pick main 3D canvas: prefer #viewport canvas, fallback to largest pixel area.
          const sorted = [...canvases].sort((a, b) => (b.width * b.height) - (a.width * a.height));
          const main = document.querySelector('#viewport canvas') || sorted[0] || null;
          const fpvEl = document.getElementById('fpv-canvas');

          const sampleCanvas = (targetCanvas, sampleW, sampleH) => {
            if (!targetCanvas || targetCanvas.width < 16 || targetCanvas.height < 16) return null;
            let data = null;
            let method = 'drawImage-2d';
            try {
              const scratch = document.createElement('canvas');
              scratch.width = sampleW;
              scratch.height = sampleH;
              const ctx = scratch.getContext('2d', { willReadFrequently: true });
              ctx.drawImage(targetCanvas, 0, 0, sampleW, sampleH);
              data = ctx.getImageData(0, 0, sampleW, sampleH).data;
            } catch {}

            const hasSignal = (arr) => {
              if (!arr) return false;
              for (let i = 0; i < arr.length; i += 4) {
                if (arr[i] + arr[i + 1] + arr[i + 2] > 12 && arr[i + 3] > 0) return true;
              }
              return false;
            };
            if (!hasSignal(data)) {
              const gl = targetCanvas.getContext('webgl2') || targetCanvas.getContext('webgl');
              if (gl) {
                const rw = Math.min(sampleW, targetCanvas.width);
                const rh = Math.min(sampleH, targetCanvas.height);
                const rx = Math.max(0, Math.floor((targetCanvas.width - rw) / 2));
                const ry = Math.max(0, Math.floor((targetCanvas.height - rh) / 2));
                const buf = new Uint8Array(rw * rh * 4);
                gl.readPixels(rx, ry, rw, rh, gl.RGBA, gl.UNSIGNED_BYTE, buf);
                data = buf;
                method = 'gl.readPixels';
              }
            }
            if (!data || data.length < 4) return null;
            const n = data.length / 4;
            let sumR = 0, sumG = 0, sumB = 0, sumL = 0, sumL2 = 0;
            let sumR2 = 0, sumG2 = 0, sumB2 = 0;
            let nonBlack = 0;
            const colorSet = new Set();
            for (let i = 0; i < data.length; i += 4) {
              const r = data[i], g = data[i + 1], b = data[i + 2], a = data[i + 3];
              const luma = 0.2126 * r + 0.7152 * g + 0.0722 * b;
              sumR += r; sumG += g; sumB += b;
              sumR2 += r * r; sumG2 += g * g; sumB2 += b * b;
              sumL += luma; sumL2 += luma * luma;
              if (r + g + b > 12 && a > 0) nonBlack++;
              colorSet.add(((r >> 3) << 10) | ((g >> 3) << 5) | (b >> 3));
            }
            const meanR = sumR / n, meanG = sumG / n, meanB = sumB / n, meanL = sumL / n;
            const varL = Math.max(0, sumL2 / n - meanL * meanL);
            const varR = Math.max(0, sumR2 / n - meanR * meanR);
            const varG = Math.max(0, sumG2 / n - meanG * meanG);
            const varB = Math.max(0, sumB2 / n - meanB * meanB);
            return {
              method,
              width: targetCanvas.width,
              height: targetCanvas.height,
              samples: n,
              nonBlackCount: nonBlack,
              nonBlackFraction: nonBlack / n,
              meanRgb: [Number(meanR.toFixed(2)), Number(meanG.toFixed(2)), Number(meanB.toFixed(2))],
              meanLuma: Number(meanL.toFixed(2)),
              pixelSampleVariance: Number(varL.toFixed(3)),
              rgbVarianceSum: Number((varR + varG + varB).toFixed(3)),
              uniqueColors: colorSet.size,
            };
          };

          const pixels = sampleCanvas(main, 64, 64);
          const fpvPixels = sampleCanvas(fpvEl, 32, 32);

          resolve({ glb, scene3d, siteMeta, canvasSummaries, pixels, fpvPixels });
        });
      })`);

      glbInfo = { glb: probe.glb, scene3d: probe.scene3d, siteMeta: probe.siteMeta };
      pixelStats = probe.pixels;

      if (
        wsConnected &&
        probe.glb?.status === 200 &&
        probe.pixels &&
        probe.pixels.nonBlackFraction > 0.05 &&
        probe.pixels.pixelSampleVariance > 1.0 &&
        probe.pixels.uniqueColors >= 8
      ) {
        break;
      }
      await delay(300);
    }

    report.glb_load = {
      ws_connected: wsConnected,
      glb: glbInfo?.glb ?? null,
      scene3d: glbInfo?.scene3d ?? null,
      site_metadata: glbInfo?.siteMeta ?? null,
    };
    report.canvas_pixels = pixelStats;

    if (!wsConnected) failures.push('WebSocket client never connected (ws_clients < 1)');
    if (!glbInfo?.glb || glbInfo.glb.status !== 200) {
      failures.push(`commissary_catering_3200.glb did not load with HTTP 200: ${JSON.stringify(glbInfo?.glb)}`);
    } else {
      const glbSize = Math.max(glbInfo.glb.decodedBodySize || 0, glbInfo.glb.transferSize || 0);
      if (glbSize < 500_000) {
        failures.push(`commissary_catering_3200.glb size too small (${glbSize} bytes; expected > 500000)`);
      }
    }
    if (!glbInfo?.scene3d || glbInfo.scene3d.status !== 200) {
      failures.push('commissary_catering_3200.scene3d.v1.json did not load with HTTP 200');
    }
    if (!glbInfo?.siteMeta || glbInfo.siteMeta.status !== 200) {
      failures.push('commissary_catering_3200.site_metadata.json did not load with HTTP 200');
    }
    if (!pixelStats) {
      failures.push('Could not sample pixels from main 3D canvas');
    } else {
      if (!(pixelStats.nonBlackFraction > 0.05)) {
        failures.push(`Main 3D canvas appears black (nonBlackFraction=${pixelStats.nonBlackFraction})`);
      }
      if (!(pixelStats.pixelSampleVariance > 0)) {
        failures.push(`Main 3D canvas has zero pixel variance (pixelSampleVariance=${pixelStats.pixelSampleVariance})`);
      }
      if (pixelStats.uniqueColors < 8) {
        failures.push(`Main 3D canvas lacks scene detail (uniqueColors=${pixelStats.uniqueColors})`);
      }
    }

    // 4. Observe robot SE(3) trajectories, Lie/Cayley invariants, FPV streaming & WM inference.
    const samples = [];
    const se3Issues = [];
    const obsStart = Date.now();
    const minObsMs = Math.max(2000, observeMs);
    const maxObsMs = Math.max(
      minObsMs + 10_000,
      wmMode === 'auto' || wmMode === 'nexar-hf' ? Math.max(60_000, timeoutMs) : 20_000,
    );
    let latestHealth = null;
    let fpvCanvasStats = null;
    let viewerStats = null;

    while (Date.now() - obsStart < maxObsMs) {
      if (serverExitError) throw serverExitError;
      const [hRes, sRes] = await Promise.all([
        fetchJson(`${baseUrl}api/health`),
        fetchJson(`${baseUrl}api/state`),
      ]);
      if (hRes.ok && hRes.json) latestHealth = hRes.json;
      if (sRes.ok && sRes.json?.robots) {
        samples.push({
          t_ms: Date.now() - obsStart,
          tick: sRes.json.tick,
          sim_time_s: sRes.json.sim_time_s,
          hazards: sRes.json.hazards,
          robots: sRes.json.robots,
          wm: sRes.json.wm,
        });
        for (const r of sRes.json.robots) {
          const errs = validateSe3Robot(r);
          for (const e of errs) {
            if (se3Issues.length < 25) se3Issues.push(`tick ${sRes.json.tick}: ${e}`);
          }
        }
      }

      const elapsed = Date.now() - obsStart;
      const fpvReady = (latestHealth?.fpv_frames_received ?? 0) > 0;
      const wmReady = (latestHealth?.wm_inferences ?? 0) > 0;
      if (elapsed >= minObsMs && fpvReady && wmReady && samples.length >= 6) {
        break;
      }
      await delay(250);
    }

    // Sample the onboard FPV 2D canvas and optional window.__KITCHEN_DEMO__.getStats().
    try {
      const uiFpv = await browser.evaluate(`(() => {
        const fpv = document.getElementById('fpv-canvas');
        let fpvPixels = null;
        if (fpv && fpv.width >= 16 && fpv.height >= 16) {
          const ctx = fpv.getContext('2d', { willReadFrequently: true });
          if (ctx) {
            const data = ctx.getImageData(0, 0, fpv.width, fpv.height).data;
            const n = data.length / 4;
            let sumL = 0, sumL2 = 0, nonBlack = 0;
            for (let i = 0; i < data.length; i += 4) {
              const r = data[i], g = data[i + 1], b = data[i + 2], a = data[i + 3];
              const l = 0.2126 * r + 0.7152 * g + 0.0722 * b;
              sumL += l; sumL2 += l * l;
              if (r + g + b > 12 && a > 0) nonBlack++;
            }
            const meanL = sumL / n;
            fpvPixels = {
              width: fpv.width,
              height: fpv.height,
              nonBlackFraction: Number((nonBlack / n).toFixed(4)),
              pixelSampleVariance: Number(Math.max(0, sumL2 / n - meanL * meanL).toFixed(3)),
            };
          }
        }
        const stats = typeof window.__KITCHEN_DEMO__?.getStats === 'function'
          ? window.__KITCHEN_DEMO__.getStats()
          : null;
        return { fpvPixels, stats };
      })()`);
      fpvCanvasStats = uiFpv?.fpvPixels ?? null;
      viewerStats = uiFpv?.stats ?? null;
    } catch {}

    report.fpv_and_wm = {
      ws_clients: latestHealth?.ws_clients ?? 0,
      fpv_frames_received: latestHealth?.fpv_frames_received ?? 0,
      wm_inferences: latestHealth?.wm_inferences ?? 0,
      wm_mode: latestHealth?.wm_mode ?? null,
      latest_wm: latestHealth?.latest_wm ?? null,
      tick: latestHealth?.tick ?? 0,
      fpv_canvas_pixels: fpvCanvasStats,
      viewer_stats: viewerStats,
    };

    if (fpvCanvasStats && !(fpvCanvasStats.pixelSampleVariance > 0)) {
      failures.push(`Onboard FPV canvas has zero pixel variance (${JSON.stringify(fpvCanvasStats)})`);
    }

    if (!(report.fpv_and_wm.fpv_frames_received > 0)) {
      failures.push(`FPV frames not received by server (fpv_frames_received=${report.fpv_and_wm.fpv_frames_received})`);
    }
    if (!(report.fpv_and_wm.wm_inferences > 0)) {
      failures.push(`World-model inferences did not run (wm_inferences=${report.fpv_and_wm.wm_inferences})`);
    }
    if (
      !report.fpv_and_wm.latest_wm ||
      !Number.isFinite(report.fpv_and_wm.latest_wm.collision_risk) ||
      !Number.isFinite(report.fpv_and_wm.latest_wm.speed_mps)
    ) {
      failures.push(`latest_wm missing finite collision_risk/speed_mps: ${JSON.stringify(report.fpv_and_wm.latest_wm)}`);
    }
    if (se3Issues.length > 0) {
      failures.push(`SE(3) / Lie-Cayley invariant violations: ${se3Issues.slice(0, 5).join('; ')}`);
    }

    // Analyze trajectories for all 4 required robots.
    if (samples.length < 2) {
      failures.push(`Insufficient simulation state samples collected (${samples.length})`);
    } else {
      const trajByRobot = new Map();
      for (const id of REQUIRED_ROBOT_IDS) trajByRobot.set(id, []);
      for (const s of samples) {
        for (const id of REQUIRED_ROBOT_IDS) {
          const r = s.robots.find((item) => item.id === id);
          if (r) trajByRobot.get(id).push(r);
        }
      }

      for (const id of REQUIRED_ROBOT_IDS) {
        const seq = trajByRobot.get(id);
        if (seq.length < 2) {
          failures.push(`Robot ${id} missing from /api/state samples (found ${seq.length})`);
          continue;
        }
        const p0 = seq[0].pose_blender_m;
        const pEnd = seq[seq.length - 1].pose_blender_m;
        let pathLengthM = 0;
        let maxDispM = 0;
        let allCayleyAdmitted = true;
        let maxLogErr = 0;
        let allLogErrFinite = true;
        for (let i = 0; i < seq.length; i++) {
          const p = seq[i].pose_blender_m;
          const d0 = Math.hypot(p.x - p0.x, p.y - p0.y, p.z - p0.z);
          if (d0 > maxDispM) maxDispM = d0;
          if (i > 0) {
            const prev = seq[i - 1].pose_blender_m;
            pathLengthM += Math.hypot(p.x - prev.x, p.y - prev.y, p.z - prev.z);
          }
          const lc = seq[i].lie_control;
          if (lc?.cayley_admitted !== true) allCayleyAdmitted = false;
          if (!Number.isFinite(lc?.log_error_norm)) allLogErrFinite = false;
          else if (lc.log_error_norm > maxLogErr) maxLogErr = lc.log_error_norm;
        }
        const netDispM = Math.hypot(pEnd.x - p0.x, pEnd.y - p0.y, pEnd.z - p0.z);
        const posMovedM = Math.max(netDispM, maxDispM);

        report.robots[id] = {
          kind: seq[0].kind,
          samples: seq.length,
          start_pos_m: [Number(p0.x.toFixed(4)), Number(p0.y.toFixed(4)), Number(p0.z.toFixed(4))],
          end_pos_m: [Number(pEnd.x.toFixed(4)), Number(pEnd.y.toFixed(4)), Number(pEnd.z.toFixed(4))],
          net_displacement_m: Number(netDispM.toFixed(4)),
          max_displacement_m: Number(maxDispM.toFixed(4)),
          path_length_m: Number(pathLengthM.toFixed(4)),
          pos_moved_m: Number(posMovedM.toFixed(4)),
          cayley_admitted_all: allCayleyAdmitted,
          log_error_norm_finite_all: allLogErrFinite,
          max_log_error_norm: Number(maxLogErr.toFixed(5)),
        };

        if (!(posMovedM > 0.1)) {
          failures.push(`Robot ${id} did not move > 0.1m (posMoved=${posMovedM.toFixed(4)}m, path=${pathLengthM.toFixed(4)}m)`);
        }
        if (!allCayleyAdmitted) {
          failures.push(`Robot ${id} had cayley_admitted !== true during trajectory`);
        }
        if (!allLogErrFinite) {
          failures.push(`Robot ${id} had non-finite log_error_norm during trajectory`);
        }
      }

      // Check pairwise distinctness across all 4 robot trajectories.
      const pairs = [];
      for (let i = 0; i < REQUIRED_ROBOT_IDS.length; i++) {
        for (let j = i + 1; j < REQUIRED_ROBOT_IDS.length; j++) {
          const a = trajByRobot.get(REQUIRED_ROBOT_IDS[i]);
          const b = trajByRobot.get(REQUIRED_ROBOT_IDS[j]);
          const len = Math.min(a.length, b.length);
          if (len === 0) continue;
          let sumDist = 0;
          let maxDist = 0;
          for (let k = 0; k < len; k++) {
            const pa = a[k].pose_blender_m;
            const pb = b[k].pose_blender_m;
            const d = Math.hypot(pa.x - pb.x, pa.y - pb.y, pa.z - pb.z);
            sumDist += d;
            if (d > maxDist) maxDist = d;
          }
          const meanDist = sumDist / len;
          pairs.push({
            pair: `${REQUIRED_ROBOT_IDS[i]} <-> ${REQUIRED_ROBOT_IDS[j]}`,
            mean_separation_m: Number(meanDist.toFixed(4)),
            max_separation_m: Number(maxDist.toFixed(4)),
          });
          if (!(meanDist > 0.1) || !(maxDist > 0.2)) {
            failures.push(
              `Robots ${REQUIRED_ROBOT_IDS[i]} and ${REQUIRED_ROBOT_IDS[j]} trajectories are not distinct (mean=${meanDist.toFixed(3)}m, max=${maxDist.toFixed(3)}m)`,
            );
          }
        }
      }
      report.pairwise_distinctness = pairs;
    }

    // 5. Toggle `speedrack_aisle` hazard (prefer UI button click, fall back to /api/command)
    //    and verify risk/speed/evasion response + Cayley stability under hazard.
    const preHazardState = (await fetchJson(`${baseUrl}api/state`)).json;
    const baselineByRobot = new Map();
    for (const r of preHazardState?.robots || []) {
      baselineByRobot.set(r.id, {
        speed_mps: r.velocity?.speed_mps ?? 0,
        speed_scale: r.wm_fusion?.speed_scale ?? 1,
        collision_risk: r.wm_fusion?.collision_risk ?? 0,
        evasion_offset_m: r.wm_fusion?.evasion_offset_m ?? 0,
        min_clearance_m: r.wm_fusion?.min_clearance_m ?? Infinity,
        shield_active: Boolean(r.wm_fusion?.shield_active),
      });
    }

    // Try clicking a UI button for speedrack_aisle first.
    let toggleMethod = 'api-command';
    const uiClicked = await browser.evaluate(`(() => {
      const direct = document.querySelector('[data-hazard="speedrack_aisle"], #hazard-speedrack_aisle, #toggle-speedrack_aisle');
      if (direct) { direct.click(); return { clicked: true, label: direct.textContent?.trim() || direct.id }; }
      const candidates = Array.from(document.querySelectorAll('button, input[type="checkbox"], [role="switch"]'));
      const hit = candidates.find((el) => /speed\s*rack/i.test(el.textContent || el.getAttribute('aria-label') || el.name || ''));
      if (hit) { hit.click(); return { clicked: true, label: (hit.textContent || hit.getAttribute('aria-label') || '').trim() }; }
      return { clicked: false, label: null };
    })()`);

    let hazardActive = false;
    if (uiClicked?.clicked) {
      for (let i = 0; i < 12; i++) {
        await delay(120);
        const st = (await fetchJson(`${baseUrl}api/state`)).json;
        if (st?.hazards?.speedrack_aisle === true) {
          hazardActive = true;
          toggleMethod = `ui-button (${uiClicked.label || 'matched'})`;
          break;
        }
      }
    }
    if (!hazardActive) {
      const cmdRes = await fetchJson(`${baseUrl}api/command`, {
        method: 'POST',
        headers: { 'Content-Type': 'application/json' },
        body: JSON.stringify({ cmd: 'toggle_hazard', hazard: 'speedrack_aisle', active: true }),
      });
      if (!cmdRes.ok || cmdRes.json?.ok !== true) {
        failures.push(`POST /api/command toggle_hazard failed: HTTP ${cmdRes.status} ${cmdRes.text}`);
      }
      for (let i = 0; i < 15; i++) {
        await delay(100);
        const st = (await fetchJson(`${baseUrl}api/state`)).json;
        if (st?.hazards?.speedrack_aisle === true) {
          hazardActive = true;
          break;
        }
      }
    }

    // Observe hazard effect; if no robot is currently approaching the speedrack zone
    // (centered near x=7.3, y=7.55), route ackermann-tug-01 across the spine so the
    // hazard response is deterministically exercised!
    let obstacleActiveSeen = false;
    let hazardResponse = null;
    let hazardCayleyAllOk = true;
    let steeredTowardHazard = false;
    const hazardStart = Date.now();

    while (Date.now() - hazardStart < 8000) {
      const st = (await fetchJson(`${baseUrl}api/state`)).json;
      if (!st?.robots) {
        await delay(150);
        continue;
      }
      const obs = st.dynamic_obstacles?.find((o) => o.id === 'hazard-speedrack');
      if (obs?.active === true) obstacleActiveSeen = true;

      for (const r of st.robots) {
        if (r.lie_control?.cayley_admitted !== true || !Number.isFinite(r.lie_control?.log_error_norm)) {
          hazardCayleyAllOk = false;
        }
        const base = baselineByRobot.get(r.id);
        const wf = r.wm_fusion || {};
        const spd = r.velocity?.speed_mps ?? 0;
        const speedScaleDropped = Number.isFinite(wf.speed_scale) && wf.speed_scale < 0.995;
        const shieldTriggered = wf.shield_active === true;
        const evasionTriggered = Number.isFinite(wf.evasion_offset_m) && Math.abs(wf.evasion_offset_m) > 1e-4;
        const riskElevated =
          Number.isFinite(wf.collision_risk) &&
          base &&
          (wf.collision_risk > base.collision_risk + 0.03 || wf.collision_risk >= 0.25);
        const clearanceTightened =
          Number.isFinite(wf.min_clearance_m) &&
          base &&
          wf.min_clearance_m < Math.min(base.min_clearance_m - 0.1, 1.5);
        const speedReduced = base && base.speed_mps > 0.15 && spd < base.speed_mps * 0.85;

        if (speedScaleDropped || shieldTriggered || evasionTriggered || riskElevated || clearanceTightened || speedReduced) {
          hazardResponse = {
            robot_id: r.id,
            tick: st.tick,
            speed_mps: Number(spd.toFixed(4)),
            baseline_speed_mps: base ? Number(base.speed_mps.toFixed(4)) : null,
            speed_scale: wf.speed_scale,
            collision_risk: wf.collision_risk,
            baseline_collision_risk: base?.collision_risk ?? null,
            shield_active: Boolean(wf.shield_active),
            evasion_offset_m: wf.evasion_offset_m,
            min_clearance_m: wf.min_clearance_m,
            triggers: {
              speedScaleDropped,
              shieldTriggered,
              evasionTriggered,
              riskElevated,
              clearanceTightened,
              speedReduced,
            },
          };
          break;
        }
      }
      if (obstacleActiveSeen && hazardResponse) break;

      // After 2s without encounter, steer ackermann-tug-01 toward the speedrack spine center
      // ([7.30, 7.55, 0.0]) so it approaches the active obstacle deterministically.
      if (!steeredTowardHazard && Date.now() - hazardStart > 2000) {
        steeredTowardHazard = true;
        await fetchJson(`${baseUrl}api/command`, {
          method: 'POST',
          headers: { 'Content-Type': 'application/json' },
          body: JSON.stringify({
            cmd: 'set_goal',
            robot_id: 'ackermann-tug-01',
            pos_m: [7.3, 7.55, 0.0],
          }),
        });
      }
      await delay(150);
    }

    let uiPressedTrue = null;
    if (hazardActive) {
      try {
        uiPressedTrue = await browser.evaluate(
          `document.querySelector('[data-hazard="speedrack_aisle"]')?.getAttribute('aria-pressed') ?? null`,
        );
      } catch {}
    }

    // Toggle speedrack_aisle back OFF and confirm clean deactivation.
    await fetchJson(`${baseUrl}api/command`, {
      method: 'POST',
      headers: { 'Content-Type': 'application/json' },
      body: JSON.stringify({ cmd: 'toggle_hazard', hazard: 'speedrack_aisle', active: false }),
    });
    let hazardCleared = false;
    for (let i = 0; i < 15; i++) {
      await delay(100);
      const st = (await fetchJson(`${baseUrl}api/state`)).json;
      if (st?.hazards?.speedrack_aisle === false) {
        hazardCleared = true;
        break;
      }
    }

    report.hazard_toggle = {
      method: toggleMethod,
      activated: hazardActive,
      ui_aria_pressed_when_active: uiPressedTrue,
      obstacle_active_seen: obstacleActiveSeen,
      steered_toward_hazard: steeredTowardHazard,
      response: hazardResponse,
      cayley_admitted_under_hazard: hazardCayleyAllOk,
      cleared_after_test: hazardCleared,
    };

    if (!hazardActive) failures.push('speedrack_aisle hazard did not activate');
    if (!obstacleActiveSeen) failures.push('dynamic_obstacles["hazard-speedrack"].active never became true');
    if (!hazardResponse) failures.push('No measurable risk/speed/evasion response observed after activating speedrack_aisle');
    if (!hazardCayleyAllOk) failures.push('cayley_admitted or finite log_error_norm violated under active hazard');
    if (!hazardCleared) failures.push('speedrack_aisle hazard did not clear after toggling off');

    // 6. Final strict audit of ALL console, page, network, and HTTP errors across entire session.
    const pageAudit = await browser.evaluate(`(() => {
      const nav = performance.getEntriesByType('navigation').map((e) => ({
        name: e.name,
        status: e.responseStatus,
      }));
      const resources = performance.getEntriesByType('resource').map((e) => ({
        name: e.name,
        initiatorType: e.initiatorType,
        status: e.responseStatus,
      }));
      return {
        pageErrors: Array.isArray(window.__verifyErrors) ? [...window.__verifyErrors] : [],
        nav,
        resources,
      };
    })()`);

    const consoleErrors = browser.consoleErrors();
    const requestLog = browser.requestLog();
    const failedNetworkRequests = requestLog.filter((r) => r.failed);
    const externalRequests = requestLog.filter(
      (r) =>
        r.url &&
        !r.url.startsWith(`http://127.0.0.1:${port}`) &&
        !r.url.startsWith(`ws://127.0.0.1:${port}`) &&
        !r.url.startsWith('data:') &&
        !r.url.startsWith('blob:') &&
        r.url !== 'about:blank',
    );
    const httpErrorNav = (pageAudit.nav || []).filter((e) => e.status === 0 || e.status >= 400);
    const httpErrorResources = (pageAudit.resources || []).filter(
      (e) =>
        e.name.startsWith(`http://127.0.0.1:${port}`) &&
        (e.status === 0 || e.status >= 400),
    );

    report.errors_summary = {
      console_errors: consoleErrors,
      page_errors: pageAudit.pageErrors,
      failed_network_requests: failedNetworkRequests,
      http_error_nav: httpErrorNav,
      http_error_resources: httpErrorResources,
      external_requests: externalRequests,
      total_resources_loaded: (pageAudit.resources || []).length,
    };

    if (consoleErrors.length > 0) {
      failures.push(`Console/JS errors (${consoleErrors.length}): ${consoleErrors.slice(0, 5).join(' | ')}`);
    }
    if (pageAudit.pageErrors.length > 0) {
      failures.push(`Page errors (${pageAudit.pageErrors.length}): ${pageAudit.pageErrors.slice(0, 5).join(' | ')}`);
    }
    if (failedNetworkRequests.length > 0) {
      failures.push(
        `Failed network requests (${failedNetworkRequests.length}): ${failedNetworkRequests.map((r) => r.url).join(', ')}`,
      );
    }
    if (httpErrorNav.length > 0 || httpErrorResources.length > 0) {
      failures.push(
        `HTTP errors: ${[...httpErrorNav, ...httpErrorResources].map((e) => `${e.status} ${e.name}`).join(', ')}`,
      );
    }
    if (externalRequests.length > 0) {
      failures.push(`External (non-loopback) requests attempted: ${externalRequests.map((r) => r.url).join(', ')}`);
    }

    report.failures = failures;
    report.ok = failures.length === 0;
    return report;
  } finally {
    process.removeListener('SIGINT', onSignal);
    process.removeListener('SIGTERM', onSignal);
    process.removeListener('SIGHUP', onSignal);
    await cleanup();
  }
}

async function main() {
  const opts = parseArgs(process.argv.slice(2));
  const bridgeBin = resolveBridgeBinary(opts.bridgeBin);

  const modes = [opts.wmMode];
  if (opts.alsoTestAuto && !modes.includes('auto')) {
    modes.push('auto');
  }

  const passes = [];
  for (let i = 0; i < modes.length; i++) {
    const mode = modes[i];
    const preferredPort = i === 0 ? opts.port : opts.port > 0 ? opts.port + i : 0;
    const result = await runSingleVerificationPass({
      wmMode: mode,
      preferredPort,
      bridgeBin,
      timeoutMs: opts.timeoutMs,
      observeMs: opts.observeMs,
      keepProfile: opts.keepProfile,
    });
    passes.push(result);
  }

  const allOk = passes.every((p) => p.ok);
  const summary = {
    schema: 'frob.kitchen_demo.e2e_verify.v1',
    ok: allOk,
    verified_at: new Date().toISOString(),
    passes,
  };

  if (opts.outPath) {
    fs.mkdirSync(path.dirname(opts.outPath), { recursive: true });
    fs.writeFileSync(opts.outPath, `${JSON.stringify(summary, null, 2)}\n`, 'utf8');
  }

  if (opts.printJson) {
    process.stdout.write(`${JSON.stringify(summary, null, 2)}\n`);
  } else {
    for (const p of passes) {
      console.log(
        `[verify_demo] mode=${p.wm_mode_requested}->${p.wm_mode_active} port=${p.port} status=${p.ok ? 'PASS' : 'FAIL'}`,
      );
      if (p.canvas_pixels) {
        console.log(
          `[verify_demo]   canvas=${p.canvas_pixels.width}x${p.canvas_pixels.height} ` +
            `nonBlack=${(p.canvas_pixels.nonBlackFraction * 100).toFixed(1)}% ` +
            `variance=${p.canvas_pixels.pixelSampleVariance} colors=${p.canvas_pixels.uniqueColors}`,
        );
      }
      if (p.fpv_and_wm) {
        console.log(
          `[verify_demo]   fpv_frames=${p.fpv_and_wm.fpv_frames_received} ` +
            `wm_inferences=${p.fpv_and_wm.wm_inferences} ws_clients=${p.fpv_and_wm.ws_clients} tick=${p.fpv_and_wm.tick}`,
        );
      }
      for (const id of REQUIRED_ROBOT_IDS) {
        const r = p.robots[id];
        if (r) {
          console.log(
            `[verify_demo]   robot=${id} moved=${r.pos_moved_m}m path=${r.path_length_m}m ` +
              `cayley=${r.cayley_admitted_all} max_log_err=${r.max_log_error_norm}`,
          );
        }
      }
      if (p.hazard_toggle) {
        const h = p.hazard_toggle;
        console.log(
          `[verify_demo]   hazard(speedrack_aisle): method=${h.method} active=${h.activated} ` +
            `obstacle=${h.obstacle_active_seen} response=${h.response ? `${h.response.robot_id} risk=${h.response.collision_risk} scale=${h.response.speed_scale}` : 'none'} ` +
            `cleared=${h.cleared_after_test}`,
        );
      }
      if (p.errors_summary) {
        const e = p.errors_summary;
        console.log(
          `[verify_demo]   errors: console=${e.console_errors.length} page=${e.page_errors.length} ` +
            `net=${e.failed_network_requests.length} http=${e.http_error_nav.length + e.http_error_resources.length} ` +
            `ext=${e.external_requests.length} resources=${e.total_resources_loaded}`,
        );
      }
      for (const f of p.failures || []) {
        console.error(`[verify_demo]   FAIL: ${f}`);
      }
    }
  }

  process.exit(allOk ? 0 : 1);
}

main().catch((err) => {
  console.error(`[verify_demo] FATAL: ${err.stack || err.message}`);
  process.exit(1);
});
