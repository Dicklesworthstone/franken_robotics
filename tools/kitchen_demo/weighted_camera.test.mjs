import assert from 'node:assert/strict';
import { spawn, spawnSync } from 'node:child_process';
import { randomBytes } from 'node:crypto';
import { on, once } from 'node:events';
import { mkdtemp, mkdir, rm, writeFile } from 'node:fs/promises';
import { get } from 'node:http';
import { tmpdir } from 'node:os';
import { join } from 'node:path';
import { createInterface } from 'node:readline';
import test from 'node:test';
import { setTimeout as delay } from 'node:timers/promises';
import { fileURLToPath } from 'node:url';

const serverPath = fileURLToPath(new URL('./server.mjs', import.meta.url));
const robot = 'optimus-test-07';
const dark = Buffer.alloc(256 * 256 * 3, 8).toString('base64');
const light = Buffer.alloc(256 * 256 * 3, 214).toString('base64');

function camera(t, url) {
  const ws = new WebSocket(url);
  const messages = on(ws, 'message', { signal: t.signal, close: ['close'] });
  const closed = once(ws, 'close');
  t.after(() => ws.close());
  function send(packet) { ws.send(JSON.stringify(packet)); }
  return {
    async next() {
      const { value, done } = await messages.next();
      assert.ok(!done, 'camera connection closed before the expected message');
      return JSON.parse(value[0].data);
    },
    focus(id, generation) { send({ type: 'focus', robot_id: id, generation }); },
    frame(id, generation, frame_seq, rgb_base64, exposure) {
      send({ type: 'fpv', robot_id: id, generation, frame_seq, rgb_base64, height: 256, width: 256, ...exposure });
    },
    close() { ws.close(); return closed; },
  };
}

test('selected-camera windows stay isolated through reselects, late frames and tab handover',
  { timeout: 90_000 }, async t => {
    // This static page only tests the file mount. Predictions below use the real synthetic worker process.
    const site = await mkdtemp(join(tmpdir(), 'kitchen-camera-site-'));
    t.after(() => rm(site, { recursive: true }));
    await mkdir(join(site, 'kitchen'));
    await writeFile(join(site, 'index.html'), 'robot landing page');
    await writeFile(join(site, 'kitchen/index.html'), 'test kitchen entry');
    await t.test('the normal kitchen requires a checkpoint and explicit bridge options select the native path', () => {
      const launcher = fileURLToPath(new URL('./run_demo.sh', import.meta.url));
      for (const [command, prefix] of [[process.execPath, [serverPath]], [launcher, ['--no-open']]]) {
        const run = args => {
          const child = spawnSync(command, [...prefix, ...args], {
            encoding: 'utf8', timeout: 15000, env: {...process.env, BADAS3_PYTHON: join(site, 'absent-python')},
          });
          assert.ifError(child.error);
          assert.notEqual(child.status, 0);
          return child.stderr;
        };
        assert.match(run(['--site-root', site, '--port', '0']), /nexar-hf requires/);
        assert.match(run(['--native-bridge', '--site-root', site]), /either the native bridge or the web kitchen/);
        assert.match(run(['--native-bridge', '--menu', 'minestrone']), /either the native bridge or the web kitchen/);
        assert.match(run(['--menu', 'unknown-recipe']), /--menu must be minestrone or soup-and-broccoli/);
        assert.match(run(['--web-kitchen', '--bridge-bin', site]), /either the native bridge or the web kitchen/);
        assert.match(run(['--bridge-bin', join(site, 'absent-bridge')]), /kitchen_bridge is unavailable/);
      }
    });
    const proc = spawn(process.execPath, [serverPath, '--site-root', site,
      '--port', '0', '--wm-mode', 'synthetic', '--robot', 'optimus', '--menu', 'minestrone'], { stdio: ['ignore', 'pipe', 'inherit'] });
    const exited = once(proc, 'exit');
    t.after(async () => { proc.kill('SIGTERM'); await exited; });
    const lines = createInterface({ input: proc.stdout });
    const [line] = await Promise.race([
      once(lines, 'line', { signal: t.signal }),
      exited.then(([code]) => { throw new Error(`camera server exited before listening (${code})`); }),
    ]);
    const url = new URL(line.match(/http:\/\/\S+/)[0]);
    const { origin } = url;
    assert.equal(url.pathname, '/kitchen/');
    assert.equal(url.searchParams.get('wm_ws'), '/ws');
    assert.equal(url.searchParams.get('robot'), 'optimus');
    assert.equal(url.searchParams.get('menu'), 'minestrone');
    assert.equal(await (await fetch(origin + '/', { signal: t.signal })).text(), 'robot landing page');
    for (const path of ['/kitchen', '/kitchen/']) {
      const redirect = await fetch(origin + path, { redirect: 'manual', signal: t.signal });
      assert.equal(redirect.status, 302);
      assert.equal(redirect.headers.get('Location'), '/kitchen/?wm_ws=/ws&menu=minestrone&robot=optimus');
    }
    const selected = await fetch(origin + '/kitchen/?robot=optimus', { redirect: 'manual', signal: t.signal });
    assert.equal(selected.headers.get('Location'), '/kitchen/?robot=optimus&wm_ws=%2Fws&menu=minestrone');
    const otherMeal = await fetch(origin + '/kitchen/?menu=soup-and-broccoli', { redirect: 'manual', signal: t.signal });
    assert.equal(otherMeal.headers.get('Location'), '/kitchen/?menu=soup-and-broccoli&wm_ws=%2Fws&robot=optimus');
    const otherRobot = await fetch(origin + '/kitchen/?robot=g1&wm_ws=/ws', { redirect: 'manual', signal: t.signal });
    assert.equal(otherRobot.headers.get('Location'), '/kitchen/?robot=g1&wm_ws=%2Fws&menu=minestrone');
    assert.equal(await (await fetch(url, { signal: t.signal })).text(), 'test kitchen entry');
    const foreign = await fetch(url, { headers: { Origin: 'http://example.invalid' }, signal: t.signal });
    assert.equal(foreign.status, 403);
    const health = async () => (await fetch(origin + '/api/health', { signal: t.signal })).json();
    const wsUrl = origin.replace('http:', 'ws:') + '/ws';
    const ready = {
      type: 'ready', mode: 'synthetic', selected_exposure_clock: true,
      crew: { protocol: 'frob.kitchen.crew/1', window_frames: 16, fps: 8, width: 256, height: 256, max_robots: 8 },
    };
    const active = camera(t, wsUrl);
    assert.deepEqual(await active.next(), ready);
    const second = camera(t, wsUrl);
    assert.match((await second.next()).error, /another tab/);

    active.focus(robot, 1);
    for (let i = 1; i < 16; i++) active.frame(robot, 1, i, dark);
    active.frame(robot, 1, 17, dark);
    assert.match((await active.next()).error, /consecutive/);
    assert.equal((await health()).wm_inferences, 0, '15 frames cannot trigger an inference');
    active.frame(robot, 1, 16, 'incomplete');
    assert.match((await active.next()).error, /base64 size/);
    for (const badSpeed of [-0.1, 'fast', 1e39]) {
      active.frame(robot, 1, 16, dark, { sensor_speed_mps: badSpeed });
      assert.match((await active.next()).error, /sensor_speed_mps/);
    }
    active.frame(robot, 1, 16, dark);
    active.frame(robot, 1, 17, dark);
    const first = await active.next();
    assert.equal(first.type, 'prediction');
    assert.equal(first.robot_id, robot);
    assert.equal(first.generation, 1);
    assert.equal(first.prediction.frame_seq, 16);
    assert.equal(first.prediction.model_source, 'synthetic');
    assert.equal(first.prediction.capture_time_s, 15 / 8);

    for (let i = 18; i <= 32; i++) active.frame(robot, 1, i, dark);
    active.focus(robot, 2);
    active.frame(robot, 1, 33, dark);
    assert.match((await active.next()).error, /generation/);
    active.focus(robot, 2);
    assert.match((await active.next()).error, /newer/);
    const focusTimeS = 87.75, startTick = 2812;
    const exposure = i => ({capture_time_s: focusTimeS + (i - 1) / 8, exposure_tick: startTick + 4 * (i - 1)});
    active.frame(robot, 2, 1, light, exposure(1));
    for (const invalid of [undefined, {capture_time_s: focusTimeS + 1 / 8}, exposure(1),
      {...exposure(2), exposure_tick: startTick - 1}, {...exposure(2), capture_time_s: focusTimeS + .25}]) {
      active.frame(robot, 2, 2, light, invalid);
      assert.match((await active.next()).error, /physical camera exposures/);
    }
    for (let i = 2; i <= 16; i++) active.frame(robot, 2, i, light, exposure(i));
    const refocused = await active.next();
    assert.equal(refocused.prediction.capture_time_s, focusTimeS + 15 / 8);
    assert.equal(refocused.type, 'prediction');
    assert.equal(refocused.robot_id, robot);
    assert.equal(refocused.generation, 2);
    assert.equal(refocused.prediction.frame_seq, 16);
    assert.notEqual(refocused.prediction.collision_risk, first.prediction.collision_risk);

    // A partial window from the old owner must have no effect on a fresh tab, even
    // if the two tabs reuse a generation number. Identical clean inputs reproduce the heads.
    for (let i = 17; i < 32; i++) active.frame(robot, 2, i, dark);
    await active.close();
    while ((await health()).ws_clients > 0) await delay(10, undefined, { signal: t.signal });
    // A tab can disappear with a TCP FIN and no WebSocket Close frame. An upgraded
    // HTTP connection is half-open, so the server must also release its writing end.
    const upgrade = get(origin + '/ws', { headers: {
      Connection: 'Upgrade', Upgrade: 'websocket', 'Sec-WebSocket-Version': '13',
      'Sec-WebSocket-Key': randomBytes(16).toString('base64'),
    }});
    const [response, transport] = await once(upgrade, 'upgrade', { signal: t.signal });
    t.after(() => transport.destroy());
    assert.equal(response.statusCode, 101);
    assert.equal((await health()).ws_clients, 1);
    transport.resume();
    transport.end();
    const deadline = Date.now() + 3000;
    while ((await health()).ws_clients && Date.now() < deadline) await delay(20, undefined, { signal: t.signal });
    assert.equal((await health()).ws_clients, 0, 'the camera owner should leave on TCP EOF');
    const next = camera(t, wsUrl);
    assert.deepEqual(await next.next(), ready);
    const other = 'another-robot';
    next.focus(other, 1);
    next.frame(robot, 1, 1, dark);
    assert.match((await next.next()).error, /generation/);
    for (let i = 1; i <= 16; i++) next.frame(other, 1, i, light);
    const handedOver = await next.next();
    assert.equal(handedOver.type, 'prediction');
    assert.equal(handedOver.robot_id, other);
    assert.equal(handedOver.generation, 1);
    assert.equal(handedOver.prediction.frame_seq, 16);
    assert.equal(handedOver.prediction.collision_risk, refocused.prediction.collision_risk);
    assert.deepEqual(handedOver.prediction.latent_summary, refocused.prediction.latent_summary);
    await next.close();
  });
