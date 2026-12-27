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

async function launch(t, command, args, env = process.env) {
  const proc = spawn(command, args, {env, stdio: ['ignore', 'pipe', 'inherit']});
  const exited = once(proc, 'exit');
  t.after(async () => {proc.kill('SIGTERM'); await exited;});
  for await (const line of createInterface({input: proc.stdout})) {
    const match = line.match(/Kitchen demo listening at (http:\/\/\S+)/);
    if (match) return new URL(match[1]);
  }
  throw new Error('Kitchen process exited before listening');
}

test('the default launcher and explicit web kitchen serve the built site with no inference process or camera socket',
  { timeout: 90_000 }, async t => {
    const site = await mkdtemp(join(tmpdir(), 'kitchen-camera-site-'));
    t.after(() => rm(site, { recursive: true }));
    await mkdir(join(site, 'kitchen'));
    await writeFile(join(site, 'index.html'), 'robot landing page');
    await writeFile(join(site, 'kitchen/index.html'), 'test kitchen entry');
    await t.test('only the explicit research bridge takes an inference mode', () => {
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
        assert.match(run(['--site-root', site, '--wm-mode', 'synthetic']), /only valid with the native/);
        assert.match(run(['--site-root', site, '--wm-device', 'cpu']), /only valid with the native/);
        assert.match(run(['--native-bridge', '--wm-device', 'vulkan']), /--wm-device must be/);
        assert.match(run(['--native-bridge', '--site-root', site]), /either the native bridge or the web kitchen/);
        assert.match(run(['--native-bridge', '--menu', 'minestrone']), /either the native bridge or the web kitchen/);
        assert.match(run(['--menu', 'unknown-recipe']), /--menu must be minestrone or soup-and-broccoli/);
        assert.match(run(['--web-kitchen', '--bridge-bin', site]), /either the native bridge or the web kitchen/);
        assert.match(run(['--bridge-bin', join(site, 'absent-bridge')]), /kitchen_bridge is unavailable/);
      }
    });
    const env = {...process.env, BADAS3_PYTHON: join(site, 'absent-python'), BADAS3_MODEL: join(site, 'absent-checkpoint')};
    const launcher = fileURLToPath(new URL('./run_demo.sh', import.meta.url));
    const plain = await launch(t, launcher, ['--no-open', '--site-root', site, '--port', '0'], env);
    assert.equal(plain.pathname + plain.search, '/kitchen/');
    assert.equal(await (await fetch(plain, {signal: t.signal})).text(), 'test kitchen entry');
    const url = await launch(t, process.execPath, [serverPath, '--web-kitchen', '--site-root', site,
      '--port', '0', '--robot', 'optimus', '--menu', 'minestrone'], env);
    const { origin } = url;
    assert.equal(url.pathname, '/kitchen/');
    assert.equal(url.searchParams.has('wm_ws'), false);
    assert.equal(url.searchParams.get('robot'), 'optimus');
    assert.equal(url.searchParams.get('menu'), 'minestrone');
    assert.equal(await (await fetch(origin + '/', { signal: t.signal })).text(), 'robot landing page');
    for (const path of ['/kitchen', '/kitchen/']) {
      const redirect = await fetch(origin + path, { redirect: 'manual', signal: t.signal });
      assert.equal(redirect.status, 302);
      assert.equal(redirect.headers.get('Location'), '/kitchen/?menu=minestrone&robot=optimus');
    }
    const selected = await fetch(origin + '/kitchen/?robot=optimus', { redirect: 'manual', signal: t.signal });
    assert.equal(selected.headers.get('Location'), '/kitchen/?robot=optimus&menu=minestrone');
    const otherMeal = await fetch(origin + '/kitchen/?menu=soup-and-broccoli', { redirect: 'manual', signal: t.signal });
    assert.equal(otherMeal.headers.get('Location'), '/kitchen/?menu=soup-and-broccoli&robot=optimus');
    const otherRobot = await fetch(origin + '/kitchen/?robot=g1&wm_ws=/ws', { redirect: 'manual', signal: t.signal });
    assert.equal(otherRobot.headers.get('Location'), '/kitchen/?robot=g1&menu=minestrone');
    assert.equal(await (await fetch(url, { signal: t.signal })).text(), 'test kitchen entry');
    const foreign = await fetch(url, { headers: { Origin: 'http://example.invalid' }, signal: t.signal });
    assert.equal(foreign.status, 403);
    for (const path of ['/ws', '/api/health', '/api/state']) {
      assert.equal((await fetch(origin + path, {signal: t.signal})).status, 404);
    }
    // A WebSocket Upgrade must also fail even though the page itself was available.
    const socket = new WebSocket(origin.replace('http:', 'ws:') + '/ws');
    await once(socket, 'error', {signal: t.signal});
  });

test('research camera health reports the resolved CPU device for synthetic workers', {timeout: 30_000}, async t => {
  const {origin} = await launch(t, process.execPath, ['--input-type=module', '--eval',
    'const {runResearchCameraProtocol} = await import(process.argv[1]); await runResearchCameraProtocol();',
    new URL('./server.mjs', import.meta.url).href], {...process.env, BADAS3_DEVICE: 'cuda:3'});
  const deadline = performance.now() + 15_000;
  let health;
  do {
    health = await (await fetch(origin + '/api/health', {signal: t.signal})).json();
    assert.equal(health.wm_error, null);
    if (health.wm_device !== null) break;
    assert.ok(performance.now() < deadline, 'worker describe handshake timed out');
    await delay(10, undefined, {signal: t.signal});
  } while (true);
  assert.equal(health.wm_mode, 'synthetic');
  assert.equal(health.wm_device, 'cpu');
  assert.equal(health.wm_inferences, 0);
});

test('research camera windows stay isolated through reselects, late frames and tab handover',
  {timeout: 90_000}, async t => {
    const {origin} = await launch(t, process.execPath, ['--input-type=module', '--eval',
      'const {runResearchCameraProtocol} = await import(process.argv[1]); await runResearchCameraProtocol();',
      new URL('./server.mjs', import.meta.url).href]);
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

test('serveFile destroys its ReadStream when a client aborts mid-transfer', { timeout: 15_000 }, async t => {
  const { Writable } = await import('node:stream');
  const { serveFile } = await import('./server.mjs');
  const dir = await mkdtemp(join(tmpdir(), 'kitchen-serve-abort-'));
  t.after(() => rm(dir, { recursive: true }));
  await writeFile(join(dir, 'big.bin'), Buffer.alloc(512 * 1024, 0x5a));

  let pipedStream = null;
  let headStatus = null;
  const fakeRes = new Writable({
    highWaterMark: 16 * 1024,
    write(_chunk, _enc, cb) {
      // Hold backpressure on first chunk so the ReadStream stays open until close fires.
      if (!fakeRes._stalled) {
        fakeRes._stalled = true;
        fakeRes._release = cb;
        return;
      }
      cb();
    },
  });
  fakeRes.writeHead = (status) => { headStatus = status; };
  fakeRes.on('pipe', src => { pipedStream = src; });

  await serveFile(fakeRes, 'GET', '/big.bin', dir);
  assert.equal(headStatus, 200);
  assert.ok(pipedStream, 'expected serveFile to pipe a ReadStream');
  const closedP = once(pipedStream, 'close');
  // Simulate early client socket abort.
  fakeRes.emit('close');
  await closedP;
  assert.equal(pipedStream.destroyed, true);
});
