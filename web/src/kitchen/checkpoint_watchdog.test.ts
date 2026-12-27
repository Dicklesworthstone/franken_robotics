import {expect, test} from 'bun:test';
import {CHECKPOINT_IDLE_MS, CheckpointWatchdog} from './checkpoint_watchdog';

const loading = CHECKPOINT_IDLE_MS.loading;
const inference = CHECKPOINT_IDLE_MS.inference;
const progress = (phase: 'loading' | 'inference', stage: string) => ({type: 'checkpoint_progress', phase, stage});

test('a stalled load fails once with a useful retry message and a fresh attempt can start', () => {
  const watch = new CheckpointWatchdog();
  watch.start(100);
  expect(watch.check(100 + loading - 1)).toBeNull();
  expect(watch.check(100 + loading)).toMatch(/loading.*10 active minutes.*Retry model loading/);
  expect(watch.check(100 + loading * 2)).toBeNull();
  watch.start(100 + loading * 2);
  expect(watch.check(100 + loading * 3)).toMatch(/loading/);
});

test('only increasing integer download bytes extend a loading deadline', () => {
  for (const value of [100, 99, 0, -1, NaN, Infinity, 100.5, '101', undefined]) {
    const watch = new CheckpointWatchdog();
    watch.start(0);
    watch.progress({type: 'loading', loaded_bytes: 100}, 1000);
    expect(watch.check(loading)).toBeNull();
    watch.progress({type: 'loading', loaded_bytes: value}, loading);
    expect(watch.check(loading + 1000)).toMatch(/loading/);
  }
  const watch = new CheckpointWatchdog();
  watch.start(0);
  watch.progress({type: 'loading', loaded_bytes: 100}, loading - 1);
  expect(watch.check(loading)).toBeNull();
  expect(watch.check(2 * loading - 1)).toMatch(/loading/);
});

test('creating a resident WebGPU session is progress during checkpoint loading', () => {
  const watch = new CheckpointWatchdog();
  watch.start(0);
  watch.progress(progress('loading', 'session-create'), loading - 1);
  expect(watch.check(loading)).toBeNull();
  expect(watch.check(loading * 2 - 1)).toMatch(/loading/);
});

test('real graph progress allows a long full inference without a fixed total-time cutoff', () => {
  const watch = new CheckpointWatchdog();
  watch.start(0);
  watch.ready(1);
  watch.progress(progress('inference', 'batch-start'), 2);
  let now = 2;
  for (let graph = 0; graph < 42; graph++) {
    for (const stage of ['graph-read', 'session-create', 'run', 'readback', 'release']) {
      now += inference - 1;
      expect(watch.check(now)).toBeNull();
      watch.progress(progress('inference', stage), now);
    }
  }
  watch.progress(progress('inference', 'batch-end'), now + 1);
  expect(watch.check(now + inference * 10)).toBeNull();
});

test('unknown, wrong-phase and malformed packets cannot hide a hung inference', () => {
  for (const packet of [
    null, 3, {}, {type: 'heartbeat'}, progress('inference', 'heartbeat'),
    progress('loading', 'download'), {type: 'loading', loaded_bytes: 999},
    {type: 'checkpoint_progress', phase: 'other', stage: 'run'},
    {type: 'checkpoint_progress', phase: 'inference', stage: 1},
  ]) {
    const watch = new CheckpointWatchdog();
    watch.waiting(0);
    watch.progress(packet, inference - 1);
    expect(watch.check(inference)).toMatch(/inference.*3 active minutes/);
  }
});

test('hidden-tab time is excluded from both loading and inference deadlines', () => {
  for (const phase of ['loading', 'inference'] as const) {
    const watch = new CheckpointWatchdog();
    const budget = CHECKPOINT_IDLE_MS[phase];
    if (phase === 'loading') watch.start(0);
    else watch.waiting(0);
    watch.setVisible(false, budget / 2);
    expect(watch.check(budget * 20)).toBeNull();
    watch.setVisible(true, budget * 20);
    expect(watch.check(budget * 20.5 - 1)).toBeNull();
    expect(watch.check(budget * 20.5)).toContain(phase);
  }
  const watch = new CheckpointWatchdog();
  watch.start(0, false);
  expect(watch.check(loading * 20)).toBeNull();
  watch.setVisible(true, loading * 20);
  expect(watch.check(loading * 21)).toMatch(/loading/);
});

test('additional waiting cameras do not restart an existing inference deadline', () => {
  const watch = new CheckpointWatchdog();
  watch.ready(0);
  watch.waiting(100);
  watch.waiting(inference);
  watch.syncWaiting(true, inference + 50);
  expect(watch.check(inference + 100)).toMatch(/inference/);
});

test('removing the final waiting camera clears a mailbox wait before GPU work starts', () => {
  const watch = new CheckpointWatchdog();
  watch.waiting(0);
  watch.syncWaiting(false, inference - 1);
  expect(watch.check(inference * 10)).toBeNull();
  watch.syncWaiting(true, inference * 10);
  expect(watch.check(inference * 11)).toMatch(/inference/);
});

test('canceling every camera keeps an active GPU batch timed until it drains', () => {
  const watch = new CheckpointWatchdog();
  watch.progress(progress('inference', 'batch-start'), 0);
  watch.progress(progress('inference', 'run'), 100);
  watch.syncWaiting(false, 200);
  expect(watch.check(inference + 100)).toMatch(/inference/);

  watch.progress(progress('inference', 'batch-start'), inference * 2);
  watch.syncWaiting(false, inference * 2 + 1);
  watch.progress(progress('inference', 'batch-end'), inference * 2 + 2);
  expect(watch.check(inference * 20)).toBeNull();
});

test('ready, stop and retry clear old deadlines without timing idle cameras', () => {
  const watch = new CheckpointWatchdog();
  watch.start(0);
  watch.progress({type: 'loading', loaded_bytes: 1000}, 100);
  watch.ready(200);
  expect(watch.check(loading * 10)).toBeNull();
  watch.waiting(loading * 10);
  watch.stop();
  expect(watch.check(loading * 20)).toBeNull();

  watch.start(loading * 20);
  // A restarted download may begin below the previous attempt's byte count.
  watch.progress({type: 'loading', loaded_bytes: 1}, loading * 21 - 1);
  expect(watch.check(loading * 21)).toBeNull();
  expect(watch.check(loading * 22 - 1)).toMatch(/loading/);
});

test('batch-end keeps timing remaining queued cameras until their predictions clear', () => {
  const watch = new CheckpointWatchdog();
  watch.ready(0);
  watch.waiting(100);
  watch.progress(progress('inference', 'batch-start'), 110);
  // Camera A is cancelled mid-batch while Camera B remains queued, so batch-end
  // arrives with no crew_prediction for A and syncWaiting(true) still active.
  watch.syncWaiting(true, 150);
  watch.progress(progress('inference', 'batch-end'), 200);
  expect(watch.check(200 + inference - 1)).toBeNull();
  expect(watch.check(200 + inference)).toMatch(/inference.*3 active minutes/);

  // Normal path: batch-end precedes crew_prediction, then syncWaiting(false) disarms cleanly.
  watch.waiting(1000);
  watch.progress(progress('inference', 'batch-start'), 1010);
  watch.progress(progress('inference', 'batch-end'), 1020);
  watch.syncWaiting(false, 1021);
  expect(watch.check(1021 + inference * 10)).toBeNull();
});
