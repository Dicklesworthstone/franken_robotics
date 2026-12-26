import {expect, test} from 'bun:test';
import {bodyModels, boxPrism, clearanceBin, committedBody, discPrism, posedClearanceAndTtc, type PosedSolid} from './kitchen/posed_clearance';
import {clearanceAndTtc, type FloorBox, type FloorDisc} from './kitchen/safety_labels';
import {includeMovingFixtures, type FixtureMotion} from './kitchen/moving_fixtures';
import {solidGap, type RigidPose, type SolidShape} from './kitchen/spatial_contacts';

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
  expect(posedClearanceAndTtc([arm], -.5, 0, [counter], []).ttc_s).toBeNull();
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

/** The definition, with nothing skipped: every solid against the prism, and the gap marched in from time zero. */
function bodyGap(body: readonly PosedSolid[], prism: SolidShape, dx = 0, dy = 0, pose: RigidPose | null = null) {
  return Math.min(...body.map(({solid, pose: at}) => solidGap(solid, {p: [(at?.p[0] ?? 0) + dx, (at?.p[1] ?? 0) + dy, at?.p[2] ?? 0],
    q: at?.q ?? [0, 0, 0, 1]}, prism, pose).gap));
}
function timeTo(body: readonly PosedSolid[], prism: SolidShape, wx: number, wy: number) {
  const speed = Math.hypot(wx, wy);
  for (let t = 0, i = 0; i < 4000 && t <= 6.4; i++) {
    const gap = bodyGap(body, prism, wx * t, wy * t);
    if (gap <= 1e-4) return t;
    t += gap / speed;
  }
  return null;
}

test('taking obstacles nearest first by the circles around the solids gives the record measured in full', () => {
  let seed = 41;
  const next = () => (seed = (seed * 1103515245 + 12345) % 2147483648) / 2147483648, between = (a: number, b: number) => a + (b - a) * next();
  let hits = 0, measured = 0;
  for (let n = 0; n < 60; n++) {
    const turn = between(-3, 3), body: PosedSolid[] = [
      {link: 'torso', solid: {kind: 'capsule', a: [0, 0, .3], b: [0, 0, 1.3], r: .18}, pose: null},
      {link: 'arm', solid: {kind: 'capsule', a: [0, 0, 0], b: [between(.2, .7), 0, 0], r: .05},
        pose: {p: [0, .2, 1.1], q: [0, 0, Math.sin(turn / 2), Math.cos(turn / 2)]}},
      {link: 'load:pan', solid: {kind: 'box', c: [.6, 0, 0], half: [.16, .26, .05]},
        pose: {p: [0, .2, 1.1], q: [0, 0, Math.sin(turn / 2), Math.cos(turn / 2)]}}];
    const boxes: FloorBox[] = Array.from({length: 40}, (_, i) => {
      const x = between(-6, 6), y = between(-6, 6);
      return {id: 'b' + i, min: [x, y], max: [x + between(.1, 1.5), y + between(.1, 1.5)]};
    });
    const discs: FloorDisc[] = Array.from({length: 4}, (_, i) => ({id: 'd' + i, x: between(-4, 4), y: between(-4, 4), r: .25,
      vx: between(-.5, .5), vy: between(-.5, .5)}));
    const vx = between(-.6, .6), vy = between(-.6, .6);
    let clearance = Infinity, nearest: string | null = null, ttc: number | null = null, ttcWith: string | null = null;
    for (const [id, prism, wx, wy] of [...boxes.map(b => [b.id, boxPrism(b), vx, vy] as const),
      ...discs.map(d => [d.id, discPrism(d), vx - d.vx, vy - d.vy] as const)]) {
      const gap = bodyGap(body, prism), t = timeTo(body, prism, wx, wy);
      measured++;
      if (gap < clearance) { clearance = gap; nearest = id; }
      if (t !== null && (ttc === null || t < ttc)) { ttc = t; ttcWith = id; hits++; }
    }
    const posed = posedClearanceAndTtc(body, vx, vy, boxes, discs);
    expect(posed.clearance_m).toBeCloseTo(clearance, 9);
    expect(posed.nearest).toBe(nearest);
    expect(posed.ttc_s === null).toBe(ttc === null);
    // Both stop within 0.1 mm of touching, from different sides of it.
    if (ttc !== null) expect(Math.abs(posed.ttc_s! - ttc) * posed.ttc_speed_mps!).toBeLessThan(2e-3);
    if (ttc) expect(posed.ttc_with).toBe(ttcWith);
  }
  console.log('posed clearance reference', {measured, hits});
  expect(hits).toBeGreaterThan(40);
});

const reach: PosedSolid = {link: 'arm', solid: {kind: 'capsule', a: [0, 0, 1.2], b: [.55, 0, 1.2], r: .05}, pose: null};

test('a rack pushed toward a reaching arm closes at its own speed until its stop, then only the robot does', () => {
  // Its near face starts 1.0 m from the arm's tip and comes on at 1 m/s for five more steps of 0.1 s.
  const rack: FixtureMotion = {id: 'hazard-speedrack-aisle', from: [1.9, 0, 0, 0], to: [1.8, 0, 0, 0],
    parts: [[0, 0, .5, .2, .3, .5]], remaining: 5};
  const read = (vx: number, remaining = 5, heightM = 1.7, boxes: FloorBox[] = []) =>
    posedClearanceAndTtc([reach], vx, 0, boxes, [], 6.4, {fixtures: [{...rack, remaining}], heightM, dt: .1});
  const still = read(0);
  expect(still.clearance_m).toBeCloseTo(1, 9);
  expect(still).toMatchObject({nearest: 'hazard-speedrack-aisle', link: 'arm', ttc_s: null}); // stops 0.5 m short
  const walking = read(.25);
  // 0.5 s closing at 1.25 m/s, then the last 0.375 m at 0.25 m/s.
  expect(walking.ttc_s!).toBeCloseTo(.5 + (1 - .5 * 1.25) / .25, 3);
  expect(walking.ttc_speed_mps!).toBeCloseTo(.25, 9);
  const long = read(0, 20);
  expect(long.ttc_s!).toBeCloseTo(1, 3);
  expect(long.ttc_speed_mps!).toBeCloseTo(1, 9);
  // Above the robot or with no motion clock it is not there; a nearer fixture keeps its place.
  expect(read(0, 5, 0).nearest).toBeNull();
  expect(posedClearanceAndTtc([reach], 0, 0, [], [], 6.4, {fixtures: [rack], heightM: 1.7, dt: 0}).nearest).toBeNull();
  expect(read(0, 5, 1.7, [counter])).toMatchObject({nearest: 'counter', link: 'arm'});
});

test('a swinging door meets the posed body when a fine time search says so, and meets a disc as the disc model does', () => {
  const dt = 1 / 32;
  for (const [rate, vx, vy] of [[1.2, 0, 0], [.9, .2, -.1], [-.7, 0, .15]] as const) {
    const from = rate > 0 ? -1.4 : 1.9;
    const door: FixtureMotion = {id: 'hazard-walkin-door', from: [0, -.8, 0, from], to: [0, -.8, 0, from + rate * dt],
      parts: [[.5, 0, 1, .5, .04, 1]], remaining: 60};
    const moving = {fixtures: [door], heightM: 1.7, dt};
    const posed = posedClearanceAndTtc([reach], vx, vy, [], [], 6.4, moving);
    // Reference: the same two bodies stepped every 0.2 ms.
    const prism: SolidShape = {kind: 'box', c: [.5, 0, 0], half: [.5, .04, 50]};
    const gap = (t: number) => {
      const turn = from + rate * dt + rate * Math.min(t, 60 * dt);
      const pose: RigidPose = {p: [0, -.8, 0], q: [0, 0, Math.sin(turn / 2), Math.cos(turn / 2)]};
      return bodyGap([reach], prism, vx * t, vy * t, pose);
    };
    let first: number | null = null;
    for (let t = 0; t <= 6.4 && first === null; t += 2e-4) if (gap(t) <= 1e-4) first = t;
    expect(posed.clearance_m).toBeCloseTo(gap(0), 12);
    if (first === null) expect(posed.ttc_s).toBeNull();
    else expect(Math.abs(posed.ttc_s! - first)).toBeLessThan(4e-4);
    // An upright post is its own disc: both models must agree.
    const post: PosedSolid = {link: 'post', solid: {kind: 'capsule', a: [.3, 0, -60], b: [.3, 0, 60], r: .2}, pose: null};
    const sample = {t: 0, x: .3, y: 0, yaw: 0, vx, vy, wz: 0, clearance_m: Infinity, nearest: null, ttc_s: null, ttc_with: null,
      ttc_speed_mps: null, contact_n: 0, contact_peak_n: 0, contact_with: null, contact_link: null, contact_impulse_ns: 0, substep_s: .004};
    const disc = includeMovingFixtures(sample, .2, 1.7, [door], dt);
    const same = posedClearanceAndTtc([post], vx, vy, [], [], 6.4, moving);
    expect(same.clearance_m).toBeCloseTo(disc.clearance_m, 6);
    expect(same.ttc_s === null).toBe(disc.ttc_s === null);
    if (disc.ttc_s !== null) {
      expect(Math.abs(same.ttc_s! - disc.ttc_s)).toBeLessThan(2e-3);
      expect(same.ttc_speed_mps!).toBeCloseTo(disc.ttc_speed_mps!, 2);
    }
  }
});

test('the committed body is carried to the station and heading of the reading, with what it holds', () => {
  const half = Math.SQRT1_2, solid: SolidShape = {kind: 'capsule', a: [0, 0, 0], b: [.5, 0, 0], r: .05};
  const poses: Record<string, {root: RigidPose; links: Record<string, RigidPose>}> = {
    g1: {root: {p: [1, 2, 0], q: [0, 0, 0, 1]}, links: {arm: {p: [1, 2, 1], q: [0, 0, 0, 1]}}},
    pan: {root: {p: [1.5, 2, 1], q: [0, 0, 0, 1]}, links: {body: {p: [1.5, 2, 1], q: [0, 0, 0, 1]}}},
  };
  const world = {agentSolids: (id: string) => [{link: id === 'g1' ? 'arm' : 'body', solid}], committedPose: (id: string) => poses[id] ?? null};
  expect(committedBody(world, 'g1', ['pan']).map(s => s.pose!.p)).toEqual([[1, 2, 1], [1.5, 2, 1]]);
  const moved = committedBody(world, 'g1', ['pan'], {x: 3, y: 4, yaw: Math.PI / 2});
  expect(moved.map(s => s.link)).toEqual(['arm', 'load:pan']);
  for (const [i, want] of [[3, 4, 1], [3, 4.5, 1]].entries()) {
    want.forEach((v, k) => expect(moved[i]!.pose!.p[k]).toBeCloseTo(v, 12));
    [0, 0, half, half].forEach((v, k) => expect(Math.abs(moved[i]!.pose!.q[k]!)).toBeCloseTo(v, 12));
  }
  // The arm now points along +y: its tip is 0.55 m from the station.
  expect(posedClearanceAndTtc([moved[0]!], 0, 0, [{id: 'shelf', min: [2, 5], max: [4, 6]}], []).clearance_m).toBeCloseTo(.45, 9);
  expect(committedBody(world, 'nobody', [], {x: 0, y: 0, yaw: 0})).toEqual([]);
});

test('strictly parallel grazing motion does not invent a finite ttc_s after exhausting iterations, and does not mask a real wall ahead', () => {
  // Capsule centered at y=0, radius 0.05 -> edge at y=0.05. Parallel wall at y=0.0505 (gap = 0.0005 m > TOUCH_M=1e-4).
  // Moving purely along +x at 1 m/s: 400 steps of dt=0.0005 s only reach t=0.2 s (< 6.4 s) with gap still 0.0005 m.
  const arm: PosedSolid = {link: 'arm', solid: {kind: 'capsule', a: [0, 0, 1.2], b: [.5, 0, 1.2], r: .05}, pose: null};
  const parallelWall: FloorBox = {id: 'parallel-wall', min: [-1, .0505], max: [10, .5]};
  const parallelOnly = posedClearanceAndTtc([arm], 1, 0, [parallelWall], []);
  expect(parallelOnly.clearance_m).toBeCloseTo(.0005, 9);
  expect(parallelOnly.ttc_s).toBeNull();
  expect(parallelOnly.ttc_with).toBeNull();

  // Adding a perpendicular end wall 1.0 m ahead must be reported as the real collision, not masked by the parallel wall.
  const endWall: FloorBox = {id: 'end-wall', min: [1.55, -1], max: [2, 1]};
  const withEnd = posedClearanceAndTtc([arm], 1, 0, [parallelWall, endWall], []);
  expect(withEnd.ttc_with).toBe('end-wall');
  expect(withEnd.ttc_s!).toBeCloseTo(1.0, 3);
});

test('bodyModels includes active moving fixtures in both disc and posed clearance/TTC', () => {
  const robot = {
    id: 'optimus-01',
    archetype_id: 'optimus',
    pose_blender_m: {
      x: 0, y: 0, z: 0, roll: 0, pitch: 0, yaw: 0,
      quat_xyzw: [0, 0, 0, 1] as [number, number, number, number],
    },
    velocity: {
      linear_mps: [0, 0, 0] as [number, number, number],
      angular_rps: [0, 0, 0] as [number, number, number],
      speed_mps: 0,
    },
  };
  const rack: FixtureMotion = {
    id: 'hazard-speedrack-aisle',
    from: [1.5, 0, 0, 0],
    to: [1.4, 0, 0, 0],
    parts: [[0, 0, .5, .2, .3, .5]],
    remaining: 20,
  };
  const models = bodyModels(robot, [robot], [], [], [reach], {fixtures: [rack], heightM: 1.7, dt: .1});
  expect(models.disc.nearest).toBe('hazard-speedrack-aisle');
  expect(models.disc.ttc_with).toBe('hazard-speedrack-aisle');
  expect(models.disc.ttc_s).not.toBeNull();
  expect(models.posed?.nearest).toBe('hazard-speedrack-aisle');
  expect(models.posed?.ttc_with).toBe('hazard-speedrack-aisle');
  expect(models.posed?.ttc_s!).toBeCloseTo(.6, 3);
});
