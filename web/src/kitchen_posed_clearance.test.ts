import {expect, test} from 'bun:test';
import {bodyTimeTo, boxPrism, clearanceBin, posedClearanceAndTtc, type PosedSolid} from './kitchen/posed_clearance';
import {clearanceAndTtc, type FloorBox} from './kitchen/safety_labels';

const counter: FloorBox = {id: 'counter', min: [0.8, -0.5], max: [1.2, 0.5]};

test('an arm reaching toward a box is as close to it as its projected capsule: the analytic gap', () => {
  // A torso at the origin and an arm held level at shoulder height, reaching 0.55 m along +x.
  const torso: PosedSolid = {link: 'torso', solid: {kind: 'capsule', a: [0, 0, .3], b: [0, 0, 1.4], r: .2}, pose: null};
  const arm: PosedSolid = {link: 'arm', solid: {kind: 'capsule', a: [0, 0, 1.2], b: [.55, 0, 1.2], r: .05}, pose: null};
  const posed = posedClearanceAndTtc([torso, arm], 0, 0, [counter], []);
  expect(posed.clearance_m).toBeCloseTo(.8 - .55 - .05, 9);
  expect(posed).toMatchObject({nearest: 'counter', link: 'arm', ttc_s: null});
  // The disc model (Optimus 0.28 m) puts the same robot 0.52 m away: 0.32 m optimistic.
  expect(clearanceAndTtc(0, 0, .28, 0, 0, [counter], []).clearance_m).toBeCloseTo(.52, 12);
  // The counter's height does not matter: the label geometry is the floor projection.
  const low = posedClearanceAndTtc([{...arm, solid: {kind: 'capsule', a: [0, 0, .2], b: [.55, 0, .2], r: .05}}], 0, 0, [counter], []);
  expect(low.clearance_m).toBeCloseTo(.2, 9);
});

test('a posed link solid is placed by its pose; a turned arm reaches along its new heading', () => {
  // The arm's own frame: from its shoulder along +x. Posed at (1, 2, 1.2), turned a quarter about the vertical.
  const q: [number, number, number, number] = [0, 0, Math.SQRT1_2, Math.SQRT1_2];
  const arm: PosedSolid = {link: 'arm', solid: {kind: 'capsule', a: [0, 0, 0], b: [.55, 0, 0], r: .05}, pose: {p: [1, 2, 1.2], q}};
  const ahead: FloorBox = {id: 'shelf', min: [.5, 2.9], max: [1.5, 3.5]};
  expect(posedClearanceAndTtc([arm], 0, 0, [ahead], []).clearance_m).toBeCloseTo(2.9 - 2.55 - .05, 9);
  // A box carried at the grasp counts as part of the body.
  const load: PosedSolid = {link: 'load:pan', solid: {kind: 'box', c: [.65, 0, 0], half: [.1, .15, .05]}, pose: {p: [1, 2, 1.2], q}};
  const carried = posedClearanceAndTtc([arm, load], 0, 0, [ahead], []);
  expect(carried.clearance_m).toBeCloseTo(2.9 - 2.75, 9);
  expect(carried.link).toBe('load:pan');
});

test('time to contact holds the floor velocity and closes the projected gap', () => {
  const arm: PosedSolid = {link: 'arm', solid: {kind: 'capsule', a: [0, 0, 1.2], b: [.55, 0, 1.2], r: .05}, pose: null};
  const posed = posedClearanceAndTtc([arm], .5, 0, [counter], []);
  expect(posed.ttc_s!).toBeCloseTo(.2 / .5, 3);
  expect(posed.ttc_with).toBe('counter');
  expect(posed.ttc_speed_mps).toBe(.5);
  // The disc reaches the same box later: (0.8 - 0.28) / 0.5 s.
  expect(clearanceAndTtc(0, 0, .28, .5, 0, [counter], []).ttc_s!).toBeCloseTo(1.04, 12);
  // Moving away, or beyond the horizon: none.
  expect(bodyTimeTo([arm], boxPrism(counter), -.5, 0, 6.4)).toBeNull();
  expect(posedClearanceAndTtc([arm], .02, 0, [counter], []).ttc_s).toBeNull();
  // A peer disc closing on the arm: relative velocity.
  const peer = {id: 'g1-01', x: 1.5, y: 0, r: .24, vx: -.3, vy: 0};
  const meet = posedClearanceAndTtc([arm], .2, 0, [], [peer]);
  expect(meet.clearance_m).toBeCloseTo(1.5 - .55 - .05 - .24, 9);
  expect(meet.ttc_s!).toBeCloseTo((1.5 - .55 - .05 - .24) / .5, 3);
  expect(meet.ttc_speed_mps).toBeCloseTo(.5, 12);
});

test('clearance bins follow the label spec', () => {
  expect([0, .1499, .15, .2999, .3, .5999, .6, 2].map(clearanceBin)).toEqual([0, 0, 1, 1, 2, 2, 3, 3]);
  expect(clearanceBin(-.1)).toBe(0);
});
