/** One-device diagnostic. Pass a built site root, including the real BADAS checkpoint.
 * node tools/kitchen_demo/verify_study_recovery.mjs web/out */
import assert from 'node:assert/strict';
import {execFileSync, spawn} from 'node:child_process';
import {once} from 'node:events';
import {existsSync, mkdtempSync, readFileSync, writeFileSync} from 'node:fs';
import {createServer, get} from 'node:http';
import {tmpdir} from 'node:os';
import {join, resolve} from 'node:path';
import {setTimeout as delay} from 'node:timers/promises';
import {fileURLToPath} from 'node:url';
import {planSha256, sha256} from './paired_study.mjs';

const here = fileURLToPath(new URL('.', import.meta.url));
const envelope = resolve(here, '../../scripts/lib/envelope.sh');
const root = process.env.BIG_SCRATCH || tmpdir();
const [site, mode] = process.argv.slice(2);
assert(site && existsSync(join(site, 'kitchen/index.html')), 'Pass a built kitchen site root');
if (mode !== 'bounded') {
  execFileSync(envelope, ['disk-preflight', root, '10'], {stdio: 'inherit'});
  execFileSync(envelope, ['run', '--class', 'E0', '--cores', '8', '--mem-gib', '16', '--wall-s', '1500',
    '--', process.execPath, process.argv[1], site, 'bounded'], {stdio: 'inherit'});
  process.exit(0);
}

const dir = mkdtempSync(join(root, 'frob-study-recovery-'));
const read = path => JSON.parse(readFileSync(path));
const plan = read(join(here, 'paired_study_plan.json'));
plan.study = 'Restart diagnostic only, no study inference';
plan.arms = ['observe', 'apply'];
plan.contrasts = [['apply', 'observe']];
plan.horizon = {windows: 2, frames_per_window: 16, exposure_hz: 8, sim_s: 4};
plan.hazards = ['none'];
const planPath = join(dir, 'diagnostic.json');
writeFileSync(planPath, JSON.stringify(plan), {flag: 'wx'});
const log = row => console.log(JSON.stringify(row));
log({dir, plan_sha256: planSha256(plan), page_sha256: sha256(readFileSync(join(site, 'kitchen/index.html')))});
const server = spawn(process.execPath, [join(here, 'server.mjs'), '--site-root', site, '--port', '0'],
  {stdio: ['ignore', 'pipe', 'inherit']});
let child, fault, attempts, url;
// Fail only the requested navigation. All successful responses come from the real static server.
const proxy = createServer((request, response) => {
  const target = new URL(request.url, url);
  if (target.pathname === '/kitchen/' && target.searchParams.get('cameraPolicy') === 'apply' && fault) {
    attempts++;
    if (fault === 'interrupt' && attempts === 2) {
      log({interrupt: child.pid, attempts});
      // SIGTERM lets Playwright finish the admitted attempt with ERR_ABORTED.
      // Kill just this child before its JS cleanup, then wait for the browser pipe to close.
      child.kill('SIGKILL');
      return;
    }
    if (fault !== 'once' || attempts === 1) {
      response.writeHead(503, {'cache-control': 'no-store'}).end('controlled page failure');
      return;
    }
  }
  const upstream = get(url + request.url, res => {
    response.writeHead(res.statusCode, res.headers);
    res.pipe(response);
  });
  upstream.on('error', error => response.destroy(error));
  response.on('close', () => upstream.destroy());
});

const episodes = name => join(dir, name);
const output = name => join(dir, name + '.json');
const state = name => read(join(episodes(name), '.study.json')).state;
const hashes = name => plan.arms.map(p => join(episodes(name), 'none-s7-' + p + '.json'))
  .map(path => existsSync(path) ? sha256(readFileSync(path)) : null);
function batch(name, file = name, first = 7, pairs = 1, concurrency = 1) {
  return ['--plan', planPath, '--replication', name, '--episodes', episodes(name), '--out', output(file),
    '--log', join(dir, file + '.jsonl'),
    '--hazard', 'none', '--seed', String(first), '--pairs', String(pairs), '--concurrency', String(concurrency)];
}
async function run(name, args, failure, injection) {
  fault = injection;
  attempts = 0;
  const path = join(dir, name + '.stderr');
  child = spawn(process.execPath, [join(here, 'evaluate_camera_policy.mjs'), '--profile', join(dir, 'chrome'),
    '--url', 'http://127.0.0.1:' + proxy.address().port + '/kitchen/', ...args], {timeout: 300_000});
  let stderr = '', stdout = '';
  child.stdout.on('data', data => { stdout += data; });
  child.stderr.on('data', data => { stderr += data; });
  const [exit, signal] = await once(child, 'close');
  writeFileSync(path, stderr, {flag: 'wx'});
  const events = stderr.split('\n').filter(line => line.startsWith('{')).map(line => JSON.parse(line));
  const refused = stderr.split('\n').find(l => /^\w*Error(?: \[\w+\])?: /.test(l));
  log({name, exit, signal, attempts, stderr: path, refused,
    events: events.filter(e => ['admitted', 'technical-failure', 'excluded', 'saved', 'stopped'].includes(e.event))});
  if (injection) assert.equal(attempts, 2);
  if (failure && !injection) assert(!events.some(e => e.event === 'admitted' || e.event === 'episode-ready'));
  if (failure) {
    assert.notEqual(exit, 0, name);
    if (failure instanceof RegExp) assert.match(refused, failure);
    else {
      assert.equal(signal, 'SIGKILL');
      await delay(1500);
    }
  } else {
    assert.equal(exit, 0, stderr.slice(-1600));
    return JSON.parse(stdout);
  }
}

try {
  const [banner] = await once(server.stdout, 'data', {signal: AbortSignal.timeout(10_000)});
  url = String(banner).match(/http:\/\/127\.0\.0\.1:\d+/)[0];
  proxy.listen(0, '127.0.0.1');
  await once(proxy, 'listening');
  await run('cut', batch('cut'), true, 'interrupt');
  const before = hashes('cut');
  const cutLog = sha256(readFileSync(join(dir, 'cut.jsonl')));
  assert(before[0] && !before[1]);
  const history = name => state(name).batches[0].jobs[0].attempts.apply.map(a => a.status);
  assert.deepEqual(history('cut'), ['technical', 'admitted']);
  log({beforeRestart: history('cut'), hashes: before, partial: read(output('cut') + '.partial').status});
  await run('restart', batch('cut'), /Interrupted after admission/);
  await run('third', batch('cut'), /Stopped replication/);
  assert.deepEqual(hashes('cut'), before);
  assert.equal(sha256(readFileSync(join(dir, 'cut.jsonl'))), cutLog);
  log({afterRestart: history('cut'), hashes: hashes('cut'), stop: state('cut').stop});
  await run('double', batch('double'), /Kitchen page load failed: 503/, 'twice');
  assert.deepEqual(history('double'), ['technical', 'technical']);
  assert.deepEqual(history('cut'), history('double'));
  for (const key of ['cut', 'double']) {
    assert.equal(state(key).stop.kind, 'technical');
    assert(!existsSync(output(key)));
    assert.equal(read(output(key) + '.partial').runner.stopped, true);
  }
  await run('split', batch('split'), null, 'once');
  assert.deepEqual(history('split'), ['technical', 'saved']);
  const originals = hashes('split');
  assert(!existsSync(output('split') + '.partial'));
  await run('next', batch('split', 'next', 6));
  await run('conflict', batch('split', 'duplicate'), /Already committed/);
  const rerun = ['--rerun', output('split'), '--hazard', 'none', '--seed', '7'];
  await run('bad-rerun', [...rerun, '--episodes', episodes('split')], /cannot supply original/);
  const repeat = await run('rerun', rerun);
  assert(plan.arms.every(p => repeat.arms[p].identical));
  assert.deepEqual(hashes('split'), originals);
  await run('merged', ['--merge', output('next'), '--merge', output('split'), '--episodes', episodes('split'),
    '--out', output('merged')]);
  await run('parallel', batch('parallel', 'parallel', 6, 2, 2));
  await run('serial', batch('serial', 'serial', 6, 2));
  const compare = name => {
    const r = read(output(name));
    assert.equal(r.falsifier.scope, 'descriptive');
    assert.deepEqual(r.pairs.map(p => [p.seed, p.status]), [[6, 'excluded'], [7, 'included']]);
    return {summary: r.summary, exclusions: r.exclusions, digests: plan.arms.map(p => r.pairs[1].arms[p].digest)};
  };
  const serial = compare('serial');
  assert.deepEqual(compare('parallel'), serial);
  assert.deepEqual(compare('merged'), serial);
  assert.equal(read(output('merged')).verification.verified, 2);
  log({result: 'passed', dir, included: [7], excluded: [6], digests: serial.digests, originals, scope: 'diagnostic'});
} finally {
  proxy.close();
  proxy.closeAllConnections();
  server.kill('SIGTERM');
}
