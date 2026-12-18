/** A replication owns one episode directory. Its checkpoint is the admission authority,
 * including when the process dies before a page can return its first exposure. */
import assert from 'node:assert/strict';
import {spawnSync} from 'node:child_process';
import {randomBytes} from 'node:crypto';
import {closeSync, existsSync, fsyncSync, mkdirSync, openSync, readFileSync, readdirSync, realpathSync,
  renameSync, writeFileSync} from 'node:fs';
import {basename, dirname, join} from 'node:path';
import {armSummary, canonical, captureIdentity, checkPair, pairRow, sha256, validateReport, verifyEpisode} from './paired_study.mjs';

class ExcludedSeed extends Error {}

// Only a direct refusal from the family before the first camera submission qualifies.
export function pageFailure(message, seed, submitted, observed) {
  if (!message.startsWith('Excluded patrol seed ')) return new Error(message);
  assert(submitted === 0 && observed === 0 && message.startsWith('Excluded patrol seed ' + seed + ': ') &&
    /^Excluded patrol seed \d+: \S+ obstructed at tick zero$/.test(message), 'Wrong seed or late obstruction: ' + message);
  return new ExcludedSeed(message);
}

const encode = value => JSON.stringify(value, null, 1) + '\n';
const episodeName = ({hazard, seed}, policy) => hazard + '-s' + seed + '-' + policy + '.json';
const schedule = ({hazards, first_seed, pairs}) => hazards.flatMap(hazard =>
  Array.from({length: pairs}, (_, index) => ({hazard, index, seed: first_seed + index})));

// The parent keeps the same open file description. A crash releases the kernel lock.
function lockDirectory(fd) {
  const lock = spawnSync('flock', ['-n', '3'], {stdio: ['ignore', 'inherit', 'inherit', fd]});
  if (lock.error) throw lock.error;
  assert.equal(lock.status, 0, 'Episode directory busy or locking unavailable');
}

function checkpoint(dir, fd, identity) {
  const path = join(dir, '.study.json');
  const names = readdirSync(dir);
  assert(!names.includes('.study.json.partial'), 'Uncommitted study checkpoint, cannot establish attempts');
  let state;
  if (names.includes('.study.json')) {
    const saved = JSON.parse(readFileSync(path, 'utf8'));
    state = saved.state;
    assert(saved.sha256 === sha256(canonical(state)), 'Corrupt study checkpoint');
    assert.deepEqual(state.identity, identity, 'Study identity changed');
    if (state.stop) throw new Error('Stopped replication: ' + JSON.stringify(state.stop));
  } else {
    assert(!names.length, 'Missing study checkpoint in populated episode directory');
    state = {identity, capture_set: randomBytes(32).toString('hex'), batches: []};
  }
  function save() {
    const bytes = encode({state, sha256: sha256(canonical(state))});
    writeFileSync(path + '.partial', bytes, {flag: 'wx', flush: true});
    renameSync(path + '.partial', path);
    fsyncSync(fd);
  }
  return {state, save};
}

/** Never replace an episode, report, or an unrelated file at an output path. A reader
 * only trusts a file after its checksum has been committed in the checkpoint. */
export function writeNew(path, value) {
  const bytes = encode(value);
  writeFileSync(path, bytes, {flag: 'wx', flush: true});
  return sha256(bytes);
}

function readSaved(path, hash) {
  const bytes = readFileSync(path);
  assert.equal(sha256(bytes), hash, 'Changed study output ' + path);
  return JSON.parse(bytes);
}

function verifyArm(result, job, policy, plan, runner, base) {
  const arm = armSummary(result);
  verifyEpisode(result, {...job, arms: {[policy]: arm}}, policy, plan, runner);
  if (base) checkPair(base, result);
  return arm;
}

/** Reconstruct only from committed, re-scored episodes. Uncommitted raw bytes are
 * ambiguous even if they parse, and a lost success is never another chance to run. */
function restore(job, dir, plan, runner) {
  const arms = {};
  let base;
  for (const policy of plan.arms) {
    const path = join(dir, episodeName(job, policy));
    const last = job.attempts[policy]?.at(-1);
    if (last?.status !== 'saved') {
      assert(!existsSync(path), 'Uncommitted episode ' + path);
      continue;
    }
    const result = readSaved(path, last.sha256);
    arms[policy] = verifyArm(result, job, policy, plan, runner, base);
    base ??= result;
  }
  return {arms, base};
}

export async function runBatch({directory, out, plan, runner, concurrency, capture, report, log}) {
  mkdirSync(directory, {recursive: true});
  const dir = realpathSync(directory);
  const fd = openSync(dir, 'r');
  try {
    lockDirectory(fd);
    return await runLocked();
  } finally {
    closeSync(fd);
  }

  async function runLocked() {
    const identity = {...captureIdentity(plan, runner), robot: runner.robot, physics: plan.physics, params: runner.params};
    const {state, save} = checkpoint(dir, fd, identity);
    runner = {...runner, capture_set: state.capture_set};
    const output = join(realpathSync(dirname(out)), basename(out));
    assert(!existsSync(output), 'Report already exists: ' + output);
    const partial = output + '.partial';
    if (dirname(output) === dir) {
      assert(!/^\.study\.json(\.partial)?$/.test(basename(output)) &&
        !/-s\d+-(observe|control|apply)\.json$/.test(output), 'Report conflicts with episode storage');
    }
    const addresses = schedule(runner);
    const committed = new Set();
    for (const prior of state.batches) {
      if (!prior.sha256) continue;
      readSaved(prior.output, prior.sha256);
      for (const job of prior.jobs) committed.add(episodeName(job, ''));
    }
    assert(!addresses.some(job => committed.has(episodeName(job, ''))), 'Already committed study address');
    let batch = state.batches.at(-1);
    if (!batch || batch.sha256) {
      // Reserve both paths before admission. Even loss of the first checkpoint
      // before any raw write must not silently reopen the same report.
      const started = new Date().toISOString();
      const reservation = writeNew(partial, {status: 'partial', runner: {...runner, started, stopped: true},
        plan_sha256: identity.plan_sha256, addresses});
      batch = {output, started, reservation, jobs: addresses.map(a => ({...a, attempts: {}}))};
      state.batches.push(batch);
      save();
    } else {
      assert.equal(batch.output, output, 'Resume the interrupted report before the next split');
      assert.deepEqual(batch.jobs.map(({hazard, seed, index}) => ({hazard, seed, index})), addresses,
        'Resume exactly the interrupted schedule');
      readSaved(partial, batch.reservation);
    }
    const queue = [...batch.jobs];
    const rows = [];
    const emit = event => log({...event, replication: runner.replication, plan_sha256: identity.plan_sha256,
      capture_set: state.capture_set});
    let fatal;
    function stop(error, kind, job, policy) {
      if (fatal) return;
      fatal = error;
      queue.length = 0;
      state.stop = {kind, hazard: job?.hazard, seed: job?.seed, policy,
        attempt: job?.attempts[policy]?.length, reason: error.message};
      save();
      emit({event: 'stopped', ...state.stop});
    }
    function technical(job, policy, reason) {
      const attempts = job.attempts[policy];
      Object.assign(attempts.at(-1), {status: 'technical', reason});
      if (attempts.length === 2) return stop(new Error(reason), 'technical', job, policy);
      save();
      emit({event: 'technical-failure', hazard: job.hazard, seed: job.seed, policy, attempt: attempts.length, reason});
    }

    // Settle *all* interrupted workers before granting the first new admission.
    for (const job of batch.jobs) {
      restore(job, dir, plan, runner);
      for (const [policy, attempts] of Object.entries(job.attempts)) {
        if (attempts.at(-1).status === 'admitted') technical(job, policy, 'Interrupted after admission');
        if (fatal) throw fatal;
      }
    }

    async function runPair(job) {
      const {hazard, seed, index} = job;
      const started = performance.now();
      const {arms, base} = restore(job, dir, plan, runner);
      let first = base;
      for (const policy of plan.arms) {
        if (arms[policy] || job.excluded) continue;
        const attempts = job.attempts[policy] ??= [];
        while (!fatal) {
          assert(attempts.length < 2, 'Attempt budget exhausted');
          const attempt = attempts.length + 1;
          const address = {hazard, seed, policy, attempt};
          attempts.push({status: 'admitted'});
          save();
          emit({event: 'admitted', ...address});
          let result;
          try {
            result = await capture({...address, capture: captureIdentity(plan, runner)});
          } catch (error) {
            if (fatal) return;
            if (error instanceof ExcludedSeed && policy === plan.arms[0]) {
              job.excluded = error.message;
              Object.assign(attempts.at(-1), {status: 'excluded', reason: job.excluded});
              save();
              emit({event: 'excluded', ...address, reason: job.excluded});
              break;
            }
            if (error instanceof ExcludedSeed || error.code === 'ERR_ASSERTION') {
              return stop(error, 'mismatch', job, policy);
            }
            if (error.syscall && error.path) return stop(error, 'storage', job, policy);
            technical(job, policy, error.message);
            continue;
          }
          if (fatal) return;
          try {
            arms[policy] = verifyArm(result, job, policy, plan, runner, first);
          } catch (error) {
            return stop(error, 'mismatch', job, policy);
          }
          first ??= result;
          const hash = writeNew(join(dir, episodeName(job, policy)), result);
          Object.assign(attempts.at(-1), {status: 'saved', sha256: hash});
          save();
          emit({event: 'saved', ...address, sha256: hash, digest: result.digest});
          break;
        }
        if (fatal) return;
      }
      const row = job.excluded ? {hazard, seed, index, status: 'excluded', reason: job.excluded}
        : pairRow({hazard, seed, index, arms}, plan);
      rows.push(row);
      if (!job.excluded) {
        const values = key => Object.fromEntries(plan.arms.map(p => [p, arms[p][key]]));
        emit({event: 'pair', hazard, seed, index, wallS: (performance.now() - started) / 1000,
          firstClipSha256: values('firstClipSha256'), digest: values('digest'), falls: values('fall'),
          metrics: values('metrics'), differences: row.differences});
      }
    }
    async function worker() {
      while (!fatal && queue.length) {
        const job = queue.shift();
        try {
          await runPair(job);
        } catch (error) {
          stop(error, 'storage', job, Object.keys(job.attempts).at(-1));
        }
      }
    }
    const workers = await Promise.allSettled(Array.from({length: concurrency}, worker));
    if (fatal) throw fatal;
    for (const w of workers) if (w.status === 'rejected') throw w.reason;
    let kind = 'mismatch';
    try {
      assert.equal(rows.length, addresses.length);
      rows.sort((a, b) => runner.hazards.indexOf(a.hazard) - runner.hazards.indexOf(b.hazard) || a.seed - b.seed);
      const final = validateReport(report(rows, {...runner, started: batch.started, finished: new Date().toISOString()}));
      kind = 'storage';
      // Check that no earlier arm changed while the other pages were running.
      for (const job of batch.jobs) if (!job.excluded) {
        for (const policy of plan.arms) readSaved(join(dir, episodeName(job, policy)), job.attempts[policy].at(-1).sha256);
      }
      readSaved(partial, batch.reservation);
      const bytes = encode(final);
      // Rename over our own empty reservation only. An intervening writer wins.
      closeSync(openSync(output, 'wx'));
      writeFileSync(partial, bytes, {flush: true});
      renameSync(partial, output);
      batch.sha256 = sha256(bytes);
      save();
      return final;
    } catch (error) {
      stop(error, kind);
      throw error;
    }
  }
}
