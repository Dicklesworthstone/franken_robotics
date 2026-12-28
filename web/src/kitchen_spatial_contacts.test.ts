import {beforeAll, expect, test} from 'bun:test';
import assert from 'node:assert/strict';
import {BoxGeometry, CylinderGeometry, DoubleSide, Euler, Group, InstancedMesh, Matrix4, Mesh, MeshBasicMaterial, Quaternion, Raycaster, Vector3} from 'three';
import {GLTFLoader} from 'three/examples/jsm/loaders/GLTFLoader.js';
import {fitBroccoliCombi} from './kitchen/meal_combi';
import {MeshoptDecoder} from 'three/examples/jsm/libs/meshopt_decoder.module.js';
import {makers, type Body, type Link} from './figures/bodies';
import {frames, ownPlace} from './figures/envelope';
import {quadArmCommand, quadArmLinkAngle, quadArmReach} from './figures/quad-arm';
import {addPack, meshesReady, solid} from './figures/three-kit';
import {ARCHETYPE_CATALOG} from './kitchen/frankensim_physics';
import {KitchenCadFleet} from './kitchen/body_mesh';
import {KitchenStaffCrew, parseStaffManifest, type StaffDispatch, type StaffRoot} from './kitchen/kitchen_staff';
import {BUILTIN_COMMISSARY, CommissaryFleetController, manifestFromKitchenFiles, type RobotPacket} from './kitchen/lie_fleet';
import {handModel} from './kitchen/staff_hand_contacts';
import {fittedStaffRetreatClear, ServiceContacts, visibleSolids} from './kitchen/meal_contacts';
import {KitchenWalkMap} from './kitchen/meal_navigation';
import {MealTraffic, staffTrafficAgent, trafficBlockers, trafficDispatch, type TrafficAgent, type TrafficPlan} from './kitchen/meal_traffic';
import {MealProps} from './kitchen/meal_props';
import {mealStations, type FixtureRow} from './kitchen/meal_service';
import {
  SpatialContactWorld, articulatedRobotDef, bodyLinkShapeIndices, bodyLinkShapes, composePose, interpolatePose, planarPose, poseFromThreeMatrix,
  quatAngle, quatFromYaw, rigidLinkClearance, robotEnvelopeAgent, shapesFromObject, solidGap, staffAgentDef, staffProposal, transformPoint, vesselAgentDef,
  type AgentProposal, type CarriedLoad, type LinkMotion, type RigidPose, type SolidShape, type StaffVolume, type Vec3,
} from './kitchen/spatial_contacts';

/* ---------- Independent references ---------- */

test('a fixed-attitude retreat checks every segment, carried solid and committed peer before the gait solver', () => {
  const body: SolidShape = {kind: 'sphere', c: [0, 0, 0], r: .04};
  const origin = planarPose(0, 0, 0), destination = planarPose(.9, 0, 0);
  const corner: Vec3[] = [[0, .25, 0], [.9, .25, 0]];
  const scene = () => {
    const world = new SpatialContactWorld({skin_m: .0015, slideIterations: 0});
    world.registerAgent({id: 'cook', kind: 'robot', links: [{id: 'torso', shapes: [body]}]});
    world.setAgentPose('cook', origin);
    world.addFixture('foil', [{shape: {kind: 'box', c: [.45, 0, 0], half: [.002, .09, .07]}}]);
    // Positive but already inside the contact skin at the origin.
    world.addFixture('back', [{shape: {kind: 'box', c: [-.0455, 0, 0], half: [.005, .2, .07]}}]);
    return world;
  };
  const world = scene();
  expect(world.translationClear('cook', [])).toBe(true);
  expect(() => world.translationClear('cook', [[NaN, 0, 0]])).toThrow();
  expect(world.translationClear('cook', [[-.01, 0, 0]])).toBe(false);
  expect(world.translationClear('cook', [[0, .05, 0]])).toBe(true);
  expect(world.translationClear('cook', [[.01, 0, 0]])).toBe(true);
  expect(world.translationClear('cook', [[.9, 0, 0]])).toBe(false);
  expect(world.translationClear('cook', corner)).toBe(true);
  world.setAgentPose('cook', planarPose(-.002, 0, 0));
  expect(world.translationClear('cook', [[.01, 0, 0]])).toBe(true);
  expect(world.translationClear('cook', [[-.01, 0, 0]])).toBe(false);
  world.setAgentPose('cook', origin);
  const blockedStep = [{id: 'cook', root: {from: origin, to: destination}, links: {torso: {from: origin, to: destination}}}];
  const queried = world.resolve(blockedStep), original = scene().resolve(blockedStep);
  expect(queried.agents).toEqual(original.agents);
  expect(queried.contacts).toEqual(original.contacts);
  expect(queried.stats.gjkCalls).toBe(original.stats.gjkCalls);
  world.setAgentPose('cook', origin);

  world.registerAgent({id: 'peer', kind: 'robot', links: [{id: 'arm', shapes: [body]}]});
  world.setAgentPose('peer', planarPose(.45, .25, 0));
  expect(world.translationClear('cook', corner)).toBe(false);
  world.setAgentPose('peer', planarPose(1.5, .25, 0));
  world.addFixture('load-height rail', [{shape: {kind: 'box', c: [.45, .47, 0], half: [.002, .016, .07]}}]);
  expect(world.translationClear('cook', corner)).toBe(true);
  world.registerAgent({id: 'tray', kind: 'vessel', links: [{id: 'body', shapes: [body]}]});
  const held = planarPose(0, .22, 0);
  world.setAgentPose('tray', held);
  world.attachVessel('tray', 'cook', 'torso', held);
  expect(world.translationClear('cook', corner)).toBe(false);
});

test('reused link clearance follows both moving solids and retains the requested running gap', () => {
  const barrel: SolidShape = {kind: 'capsule', a: [-.08, 0, 0], b: [.08, 0, 0], r: .015};
  const end: SolidShape = {kind: 'sphere', c: [.18, 0, 0], r: .012};
  const finger: SolidShape = {kind: 'sphere', c: [0, 0, 0], r: .010};
  const casing: SolidShape = {kind: 'box', c: [0, .20, 0], half: [.02, .01, .03]};
  const parts = [barrel, end], probes = [finger, casing], margin = .0015;
  const clear = rigidLinkClearance(parts, probes, margin), reversed = rigidLinkClearance(probes, parts, margin);
  const cases = [
    {yaw: 0, x: .18, y: .02351, separated: true},
    {yaw: 0, x: .18, y: .02349, separated: false},
    {yaw: 0, x: .18, y: -.20, separated: false},
    {yaw: Math.PI / 2, x: .02649, y: .05, separated: false},
    {yaw: Math.PI / 2, x: .02651, y: .05, separated: true},
  ];
  for (const {yaw, x, y, separated} of cases) {
    const first = planarPose(.83, -.41, yaw), second = planarPose(.83 + x, -.41 + y, 0);
    const min = Math.min(...parts.flatMap(a => probes.map(b => solidGap(a, first, b, second).gap)));
    expect(min >= margin).toBe(separated);
    expect(clear(first, second)).toBe(separated);
    expect(reversed(second, first)).toBe(separated);
  }
  for (const margin of [-.01, NaN, Infinity]) expect(() => rigidLinkClearance(parts, probes, margin)).toThrow(RangeError);
});

test('spatial_contacts rejects negative radii and fails closed on NaN or Infinity poses and bounds', () => {
  const unitSphere: SolidShape = {kind: 'sphere', c: [0, 0, 0], r: 0.5};
  // Negative radius and non-finite shape coordinates or quaternions are rejected at compile time.
  expect(() => solidGap({kind: 'sphere', c: [0, 0, 0], r: -10}, null, unitSphere, null)).toThrow();
  expect(() => solidGap({kind: 'sphere', c: [Number.NaN, 0, 0], r: 0.5}, null, unitSphere, null)).toThrow();
  expect(() => solidGap({kind: 'capsule', a: [Number.POSITIVE_INFINITY, 0, 0], b: [0, 0, 0], r: 0.1}, null, unitSphere, null)).toThrow();
  expect(() => solidGap({kind: 'box', c: [0, 0, 0], half: [1, 1, 1], r: -0.1}, null, unitSphere, null)).toThrow();
  expect(() => solidGap({kind: 'box', c: [0, 0, 0], half: [1, 1, 1], q: [0, 0, 0, 0]}, null, unitSphere, null)).toThrow();
  expect(() => solidGap(unitSphere, {p: [Number.NaN, 0, 0], q: [0, 0, 0, 1]}, unitSphere, planarPose(0, 0, 0))).toThrow(RangeError);

  // rigidLinkClearance fails closed (false) on NaN/Infinity/degenerate poses even for overlapping spheres.
  const clear = rigidLinkClearance([unitSphere], [unitSphere], 0.01);
  expect(clear({p: [Number.NaN, 0, 0], q: [0, 0, 0, 1]}, planarPose(0, 0, 0))).toBe(false);
  expect(clear(planarPose(0, 0, 0), {p: [0, Number.POSITIVE_INFINITY, 0], q: [0, 0, 0, 1]})).toBe(false);
  expect(clear({p: [0, 0, 0], q: [0, 0, 0, 0]}, planarPose(10, 0, 0))).toBe(false);

  // placementClear fails closed on NaN/Infinity bounds or oriented pose without hanging on Infinity.
  const world = new SpatialContactWorld({skin_m: .0015, slideIterations: 0});
  world.addFixture('wall', [{shape: {kind: 'box', c: [0, 0, 0.5], half: [5, 5, 1]}}]);
  expect(world.placementClear([-0.2, -0.2, 0.3], [0.2, 0.2, 0.7])).toBe(false);
  expect(world.placementClear([Number.NaN, -0.2, 0.3], [0.2, 0.2, 0.7])).toBe(false);
  expect(world.placementClear([Number.POSITIVE_INFINITY, -0.2, 0.3], [Number.POSITIVE_INFINITY, 0.2, 0.7])).toBe(false);
  expect(world.placementClear([-0.2, -0.2, 0.3], [0.2, 0.2, 0.7], undefined, {center_m: [Number.NaN, 0, 0.5], half_m: [0.2, 0.2, 0.2], yaw_rad: 0})).toBe(false);
  expect(world.placementClear([-0.2, -0.2, 0.3], [0.2, 0.2, 0.7], undefined, {center_m: [0, 0, 0.5], half_m: [0.2, 0.2, 0.2], yaw_rad: Number.NaN})).toBe(false);

  // resolve and setAgentPose refuse non-finite poses rather than committing fraction: 1 with 0 contacts.
  world.registerAgent({id: 'bot', kind: 'robot', links: [{id: 'body', shapes: [unitSphere]}]});
  const nanPose: RigidPose = {p: [Number.NaN, 0, 0.5], q: [0, 0, 0, 1]};
  const infPose: RigidPose = {p: [Number.POSITIVE_INFINITY, 0, 0.5], q: [0, 0, 0, 1]};
  expect(() => world.setAgentPose('bot', nanPose)).toThrow(RangeError);
  expect(() => world.resolve([{id: 'bot', root: {from: nanPose, to: nanPose}, links: {body: {from: nanPose, to: nanPose}}}])).toThrow(RangeError);
  expect(() => world.resolve([{id: 'bot', root: {from: infPose, to: infPose}, links: {body: {from: infPose, to: infPose}}}])).toThrow(RangeError);
});

test.each([0, .002])('a finger turning past stationary steel cannot spend more than its %f m of give', give => {
  const world = new SpatialContactWorld({skin_m: .0015, slideIterations: 0});
  const tip: SolidShape = {kind: 'sphere', c: [.100, 0, 0], r: .010};
  const bar: SolidShape = {kind: 'sphere', c: [.118, 0, 0], r: .0115};
  world.registerAgent({id: 'finger', kind: 'robot', links: [{id: 'tip', shapes: [tip]}]});
  world.addFixture('steel', [{shape: bar}]);
  const finger = {agent: 'finger', link: 'tip', shape: 0}, steel = {fixture: 'steel', shape: 0};
  if (give) world.allowCompliantContact(finger, steel, give);
  else world.allowSurfaceContact(finger, steel);
  const turn = (yaw: number) => planarPose(0, 0, yaw), start = turn(-.22), end = turn(.22);
  const gap = (p: RigidPose) => solidGap(tip, p, bar, null).gap;
  expect(gap(start)).toBeGreaterThan(.005);
  expect(gap(end)).toBeGreaterThan(.005);
  expect(gap(turn(0))).toBeLessThan(-give - .001);
  const step = (from: RigidPose, to: RigidPose) => {
    const motion = {from, to};
    return world.resolve([{id: 'finger', root: motion, links: {tip: motion}}]).agents.get('finger')!;
  };
  let accepted = start;
  for (let tick = 0; tick < 24; tick++) {
    const hit = step(accepted, end);
    expect(hit.contacts.some(c => c.a.link === 'tip' && c.b.fixture === 'steel')).toBe(true);
    expect(hit.fraction).toBeLessThan(.5);
    accepted = hit.root;
    expect(gap(accepted)).toBeGreaterThanOrEqual(-give - 1e-9);
  }
  expect(step(accepted, start).fraction).toBe(1);
});

test('both quad-arm pads can open off a supported round grip while a deeper press still stops', () => {
  const world = new SpatialContactWorld({skin_m: .0015, slideIterations: 0});
  const knob: SolidShape = {kind: 'sphere', c: [0, 0, 0], r: .014};
  const fixed = 'arm.pad.fixed', moving = 'arm.pad.moving';
  const padLinks = makers['quad-arm']!(false).links.filter(link => link.name === fixed || link.name === moving);
  const pads = padLinks.map(link => ({id: link.name, shapes: bodyLinkShapes(link)}));
  expect(pads.map(pad => pad.id).sort()).toEqual([fixed, moving]);
  world.registerAgent({id: 'dog', kind: 'robot', links: pads});
  world.addFixture('rested-pan', [{shape: knob}]);
  const liningGive = .002;
  for (const pad of pads) {
    expect(pad.shapes).toHaveLength(1);
    world.allowCompliantContact({agent: 'dog', link: pad.id, shape: 0}, {fixture: 'rested-pan', shape: 0}, liningGive);
  }
  // First unloaded motor step after the frozen pan seated on the oven rails, relative to its knob.
  const opening: Record<string, LinkMotion> = {
    [fixed]: {
      from: {p: [-.000585438512, .007699099558, -.012263272266], q: [.689837009389, .154517823197, .155327116013, .690016398227]},
      to: {p: [-.000022595948, .007594679060, -.017348495486], q: [.689926822473, .154922495566, .154922495566, .689926822473]},
    },
    [moving]: {
      from: {p: [.000722603096, .008332040215, .013696088537], q: [.703537509335, .069179694768, .238371347368, .665904079838]},
      to: {p: [.000458859166, .007822381016, .017433302564], q: [.705963220477, .040198648406, .265488617325, .655374544876]},
    },
  };
  const root = planarPose(0, 0, 0);
  const step = (links: Record<string, LinkMotion>) => {
    world.setAgentPose('dog', root, Object.fromEntries(Object.entries(links).map(([id, motion]) => [id, motion.from])));
    return world.resolve([{id: 'dog', root: {from: root, to: root}, links}]).agents.get('dog')!;
  };
  const released = step(opening);
  for (const pad of pads) {
    const shape = pad.shapes[0]!, motion = opening[pad.id]!;
    let gap = solidGap(shape, motion.from, knob, null).gap;
    expect(gap).toBeCloseTo(-.001737398, 8);
    for (let sample = 1; sample <= 64; sample++) {
      const next = solidGap(shape, interpolatePose(motion, sample / 64), knob, null).gap;
      expect(next).toBeGreaterThan(gap);
      gap = next;
    }
    expect(gap).toBeCloseTo(pad.id === fixed ? .003348495 : .001292788, 8);
    expect(solidGap(shape, released.links[pad.id]!, knob, null).gap).toBeCloseTo(gap, 8);
  }
  expect(released.fraction).toBe(1);

  const lining = pads.find(pad => pad.id === moving)!.shapes[0]!;
  const from = opening[moving]!.from, normal = solidGap(lining, from, knob, null).n;
  const press: RigidPose = {p: new Vector3(...from.p).addScaledVector(new Vector3(...normal), -.008).toArray(), q: from.q};
  expect(solidGap(lining, press, knob, null).gap).toBeLessThan(-liningGive);
  const blocked = step({...opening, [moving]: {from, to: press}});
  expect(blocked.fraction).toBe(0);
  expect(blocked.contacts[0]).toMatchObject({a: {link: moving}, b: {fixture: 'rested-pan'}, compliant: true});
  expect(solidGap(lining, blocked.links[moving]!, knob, null).gap).toBeGreaterThan(-liningGive);
});

test('the loaded dog can tip its broccoli clear of the speedrack while the two inward steps still stop', () => {
  // Committed packed-floret envelope and triangle 3352 of the speedrack GLB from the 32 Hz freezer run.
  const food: SolidShape = {kind: 'box', c: [.001477848145, -.006047511939, .053609589155],
    half: [.129522153826, .222047516223, .039567414942], r: .009};
  const rack: SolidShape = {kind: 'hull', points: [
    [8.146199595183, 3.059500098228, 1.048900008202],
    [8.146199595183, 3.059500098228, 1.031499981880],
    [8.146199595183, 2.400500115880, 1.048900008202],
  ]};
  const from: RigidPose = {p: [7.983504549074, 2.672449140628, 1.028369430024],
    q: [-.002082717109, -.030881469958, -.056122260172, .997944031004]};
  const dogFrom: RigidPose = {p: [7.311678728641, 2.424957510942, .416079991612],
    q: [.704374185686, -.050361552479, -.006740440632, .708007971022]};
  const steps: {load: RigidPose; dog: RigidPose; gapMm: number; accepted: number}[] = [
    // t64.1875: the florets would enter steel. At t67.21875 they only approach within the contact skin.
    {load: {p: [7.983609626437, 2.672369553996, 1.028366919316], q: [-.002781342686, -.030929533858, -.057516939377, .997861428132]},
      dog: {p: [7.311420677696, 2.426096786971, .417471480943], q: [.703842212107, -.050865558829, -.007195397719, .708496338476]},
      gapMm: -.182437, accepted: 0},
    {load: {p: [7.983576937063, 2.672518957194, 1.028373212888], q: [-.002208512425, -.030933142854, -.056682648827, .997910487202]},
      dog: {p: [7.311524455549, 2.425637723800, .415874020326], q: [.704268238237, -.050689272098, -.006998458853, .708087471911]},
      gapMm: .222352, accepted: 0},
    // t70.25: the actual backing step opens the gap through the whole pan rotation.
    {load: {p: [7.982798755354, 2.673171688594, 1.027335332052], q: [-.002847615601, -.027401513093, -.056109090476, .998044497070]},
      dog: {p: [7.306675476492, 2.425003373244, .420070813745], q: [.703943079062, -.047882196127, -.009198933857, .708580846729]},
      gapMm: .960520, accepted: 1},
  ];
  const world = new SpatialContactWorld({skin_m: .0015, slideIterations: 0});
  world.addFixture('speedrack', [{shape: rack, node: 'fx_speedrack_1'}]);
  world.registerAgent({id: 'dog', kind: 'robot', links: []});
  world.registerAgent(vesselAgentDef('broccoli', [0, 0, 0], [food]));
  const first = solidGap(food, from, rack, null).gap;
  expect(first * 1000).toBeCloseTo(.519210, 5);
  for (const step of steps) {
    const load = {from, to: step.load};
    let last = first;
    for (let i = 1; i <= 128; i++) {
      const gap = solidGap(food, interpolatePose(load, i / 128), rack, null).gap;
      if (step.accepted) expect(gap).toBeGreaterThan(last);
      else expect(gap).toBeLessThan(last);
      last = gap;
    }
    expect(last * 1000).toBeCloseTo(step.gapMm, 5);
    world.setAgentPose('dog', dogFrom);
    world.setAgentPose('broccoli', from);
    world.attachVessel('broccoli', 'dog');
    const result = world.resolve([{id: 'dog', links: {}, root: {from: dogFrom, to: step.dog},
      carried: {broccoli: load}}]).agents.get('dog')!;
    expect(result.fraction).toBe(step.accepted);
    expect(result.carried.broccoli).toEqual(step.accepted ? step.load : from);
    if (step.accepted) expect(result.contacts).toHaveLength(0);
    else expect(result.contacts.some(c => c.a.agent === 'broccoli' && c.b.fixture === 'speedrack' && c.b.node === 'fx_speedrack_1')).toBe(true);
  }
});

test('a previously separated tray still stops at first contact after translating or turning toward a rail', () => {
  const tray: SolidShape = {kind: 'box', c: [0, 0, 0], half: [.45, .018, .05]};
  const rail: SolidShape = {...tray, q: quatFromYaw(Math.PI / 4)};
  const makeWorld = () => {
    const world = new SpatialContactWorld({skin_m: .0015, slideIterations: 0});
    world.registerAgent({id: 'tray', kind: 'vessel', links: [{id: 'body', shapes: [tray]}]});
    world.addFixture('rail', [{shape: rail}]);
    return world;
  };
  // The diagonal boxes have overlapping world-aligned bounds. The true clearance is across their narrow faces.
  const pose = (across: number, along: number, yaw = Math.PI / 4) =>
    planarPose((along - across) * Math.SQRT1_2, (along + across) * Math.SQRT1_2, yaw);
  const step = (world: SpatialContactWorld, from: RigidPose, to: RigidPose) =>
    world.resolve([{id: 'tray', root: {from, to}, links: {body: {from, to}}}]);
  const start = pose(.14, 0), parallel = pose(.14, .02), reversed = pose(.14, .02, Math.PI * 1.25);
  expect(solidGap(tray, reversed, rail, null).gap).toBeGreaterThan(.1);
  expect(solidGap(tray, pose(.14, .02, Math.PI * .75), rail, null).gap).toBeLessThan(0);
  for (const [from, intoRail] of [
    [parallel, pose(-.14, .02)],                    // Cross the entire rail in one tick.
    [parallel, pose(.14, .02, -Math.PI / 4)],      // Swing one end into the rail.
    [pose(.04, .02), pose(.02, .02)],              // A new start closer than the last measured gap.
    [parallel, reversed],                          // Both endpoints clear; the middle of the turn cuts the rail.
  ] as const) {
    const warmed = makeWorld();
    const seed = step(warmed, parallel, start);
    const glide = step(warmed, start, parallel);
    expect(seed.stats.staticPairs).toBeGreaterThan(0);
    expect(glide.agents.get('tray')!.fraction).toBe(1);
    expect(glide.stats.gjkCalls).toBeLessThan(seed.stats.gjkCalls);
    const fresh = step(makeWorld(), from, intoRail), reused = step(warmed, from, intoRail);
    expect(reused.agents).toEqual(fresh.agents);
    expect(reused.contacts).toEqual(fresh.contacts);
    const accepted = reused.agents.get('tray')!;
    expect(accepted.fraction).toBeGreaterThan(0);
    expect(accepted.fraction).toBeLessThan(1);
    expect(accepted.contacts[0]!.b.fixture).toBe('rail');
    if (intoRail === reversed) {
      // At first touch the tray's half-length and half-width project .14-.018-.0015 metres across the rail.
      const firstTouch = (Math.asin((.14 - .018 - .0015) / Math.hypot(.45, .018)) - Math.atan2(.018, .45)) / Math.PI;
      expect(accepted.fraction).toBeLessThanOrEqual(firstTouch);
      expect(firstTouch - accepted.fraction).toBeLessThan(.00001);
    } else {
      expect(solidGap(tray, accepted.root, rail, null).gap).toBeCloseTo(.0015, 5);
    }
  }
});

test('rotated cones, frustums and ellipsoids contain their sampled rims and poles in every broad-phase direction', () => {
  const carrier = new Quaternion().setFromEuler(new Euler(.37, -.49, .83));
  const local = new Quaternion().setFromEuler(new Euler(.63, .93, -.41));
  const rotation = carrier.clone().multiply(local), origin = new Vector3(1.1, -.43, .7);
  const c: Vec3 = [.19, -.24, .11], center = new Vector3(...c).applyQuaternion(carrier).add(origin);
  const q = local.toArray(), half: Vec3 = [.29, .09, .18];
  const shapes: Array<Extract<SolidShape, {kind: 'cylinder' | 'ellipsoid'}>> = [
    {kind: 'cylinder', c, q, halfHeight: .16, rTop: 0, rBottom: .24},
    {kind: 'cylinder', c, q, halfHeight: .11, rTop: .21, rBottom: .06},
    {kind: 'ellipsoid', c, q, half},
  ];
  for (const shape of shapes) {
    const world = new SpatialContactWorld();
    world.addFixture('shell', [{shape: {...shape, c: center.toArray(), q: rotation.toArray()}}]);
    world.registerAgent({id: 'moving-shell', kind: 'vessel', links: [{id: 'body', shapes: [shape]}]});
    world.setAgentPose('moving-shell', {p: origin.toArray(), q: carrier.toArray()});
    const extremes: Vector3[] = [];
    const latitudes = shape.kind === 'ellipsoid' ? 64 : 1;
    for (let j = 0; j <= latitudes; j++) {
      const latitude = Math.PI * (j / latitudes - .5);
      for (let i = 0; i < 256; i++) {
        const angle = 2 * Math.PI * i / 256, x = Math.cos(angle), y = Math.sin(angle);
        const p = shape.kind === 'ellipsoid'
          ? new Vector3(half[0] * x * Math.cos(latitude), half[1] * y * Math.cos(latitude), half[2] * Math.sin(latitude))
          : new Vector3(x * (j ? shape.rTop : shape.rBottom), y * (j ? shape.rTop : shape.rBottom), (2*j - 1) * shape.halfHeight);
        p.applyQuaternion(rotation).add(center);
        for (let d = 0; d < 6; d++) {
          const axis = d % 3, v = p.getComponent(axis), old = extremes[d];
          if (!old || (d < 3 ? v < old.getComponent(axis) : v > old.getComponent(axis))) extremes[d] = p;
        }
      }
    }
    const bounds = world.fixtureSolids('shell')[0]!.aabb;
    for (const [i, p] of extremes.entries()) {
      const spare = (bounds[i]! - p.getComponent(i % 3)) * (i < 3 ? -1 : 1);
      expect(spare).toBeGreaterThanOrEqual(-1e-12);
      expect(spare).toBeLessThan(.00012);
    }
    world.addFixture('probes', extremes.map(p => ({shape: {kind: 'sphere', c: p.toArray(), r: .0005}})));
    const hits = world.gapsBetween({agent: 'moving-shell'}, {fixture: 'probes'}, .001);
    expect(hits.map(c => c.b.shape).sort()).toEqual([0, 1, 2, 3, 4, 5]);
  }
});

test('a trailing robot stops behind a robot clipped by a fixture during their common translation', () => {
  const chassis: SolidShape = {kind: 'box', c: [0, 0, 0], half: [.04, .02, .03]};
  const makeWorld = () => {
    const world = new SpatialContactWorld({slideIterations: 0});
    for (const id of ['rear', 'front']) world.registerAgent({id, kind: 'robot', links: [{id: 'base', shapes: [chassis]}]});
    world.addFixture('stop', [{shape: {kind: 'box', c: [.37, 0, 0], half: [.025, .1, .1]}}]);
    return world;
  };
  const advance = (world: SpatialContactWorld, x: number, dx: number) => world.resolve(
    ['rear', 'front'].map((id, i) => {
      const from = planarPose(x + i * .15, 0, 0), to = planarPose(from.p[0] + dx, 0, 0);
      return {id, root: {from, to}, links: {base: {from, to}}};
    }));
  const warmed = makeWorld(), seed = advance(warmed, 0, .1);
  expect(seed.stats.dynamicPairs).toBeGreaterThan(0);
  expect(seed.contacts).toHaveLength(0);
  const result = advance(warmed, .1, .35), fresh = advance(makeWorld(), .1, .35);
  expect(result.agents).toEqual(fresh.agents);
  expect(result.contacts).toEqual(fresh.contacts);
  const front = result.agents.get('front')!, rear = result.agents.get('rear')!;
  expect(front.fraction).toBeLessThan(rear.fraction);
  expect(rear.fraction).toBeLessThan(1);
  expect(front.contacts.some(c => c.b.fixture === 'stop')).toBe(true);
  expect(rear.contacts.some(c => c.a.agent === 'front' || c.b.agent === 'front')).toBe(true);
  expect(solidGap(chassis, rear.root, chassis, front.root).gap).toBeGreaterThan(0);
});

function drawnEdgesCross(moving: Mesh, surface: Mesh) {
  const pos = moving.geometry.getAttribute('position'), ix = moving.geometry.index;
  const ray = new Raycaster(), point = new Vector3(), edge = new Vector3();
  for (let i = 0; i < (ix?.count ?? pos.count); i++) {
    const j = i - i % 3 + (i % 3 + 1) % 3;
    point.fromBufferAttribute(pos, ix?.getX(i) ?? i).applyMatrix4(moving.matrixWorld);
    edge.fromBufferAttribute(pos, ix?.getX(j) ?? j).applyMatrix4(moving.matrixWorld).sub(point);
    const length = edge.length();
    if (length <= 2e-8) continue;
    ray.set(point, edge.divideScalar(length));
    ray.near = 1e-8;
    ray.far = length - 1e-8;
    if (ray.intersectObject(surface, false).length) return true;
  }
  return false;
}

test('self-contact telemetry measures the final refit while retaining the rejected trial and a genuine overlap', () => {
  const world = new SpatialContactWorld({skin_m: .0015, slideIterations: 0});
  const radius = .020, reach = .250, swing = Math.PI / 4;
  for (const id of ['swing', 'jam']) {
    const contact: SolidShape = id === 'swing' ? {kind: 'sphere', c: [0, 0, 0], r: radius} :
      {kind: 'box', c: [0, 0, 0], half: [radius, radius, radius]};
    const shapes: SolidShape[] = [{kind: 'sphere', c: [0, 0, .15], r: .005}, contact];
    world.registerAgent({id, kind: 'robot', links:
      ['jaw', 'wrist'].map(link => ({id: link, shapes, joint: {body: link, parent: null}}))});
  }
  const at = (fraction: number) => {
    const angle = swing * (2 * fraction - 1);
    return planarPose(reach * Math.cos(angle), reach * Math.sin(angle), 0);
  };
  const wrist = planarPose(reach * Math.cos(swing), 0, 0), jammedWrist = planarPose(1, 0, 0);
  const jammedJaw = planarPose(1.032, 0, 0), shovedJaw = planarPose(1.025, 0, 0);
  const stationary = (p: RigidPose) => ({from: p, to: p});
  const proposal = (id: string, body: RigidPose, from: RigidPose, to: RigidPose) =>
    ({id, root: stationary(body), links: {wrist: stationary(body), jaw: {from, to}}});
  const shoved = proposal('jam', jammedWrist, jammedJaw, shovedJaw);
  // Both ends of the swing clear the wrist. The first linear world-space trial
  // crosses it; rebuilding the shortened endpoint from the hinge leaves clearance.
  const rejected = world.resolve([proposal('swing', wrist, at(0), at(1)), shoved]);
  const moving = rejected.agents.get('swing')!, wedged = rejected.agents.get('jam')!;
  const blocker = moving.contacts[0]!, overlap = wedged.contacts[0]!;
  expect(moving.fraction).toBeGreaterThan(0);
  expect(moving.fraction).toBeLessThan(.5);
  expect(blocker.a.shape).toBe(1);
  expect(blocker.b.shape).toBe(1);
  expect(blocker.gap_m).toBeCloseTo(0, 8);
  expect(wedged.fraction).toBeLessThan(.002);
  const compressed = wedged.links.jaw!.p[0] - jammedWrist.p[0] - 2 * radius;
  expect(compressed).toBeLessThan(-.0079);
  expect(overlap.gap_m).toBeCloseTo(compressed, 8);
  const fitted = at(moving.fraction), refit = world.resolve([
    proposal('swing', wrist, at(0), fitted), proposal('jam', jammedWrist, jammedJaw, jammedJaw),
  ]);
  expect(refit.agents.get('swing')!.fraction).toBe(1);
  expect(refit.agents.get('swing')!.contacts).toHaveLength(0);
  world.measureCommittedSelfGaps(rejected.contacts);
  const gap = Math.hypot(fitted.p[0] - wrist.p[0], fitted.p[1] - wrist.p[1]) - 2 * radius;
  expect(gap).toBeGreaterThan(.04);
  expect(blocker.committed_gap_m).toBeCloseTo(gap, 8);
  expect(blocker.gap_m).toBeCloseTo(0, 8);
  expect(overlap.gap_m).toBeCloseTo(compressed, 8);
  expect(overlap.committed_gap_m).toBeCloseTo(-.008, 8);
  // Moving out of the jam reports the initial overlap even though the accepted jaw now clears the wrist.
  const released = world.resolve([proposal('swing', wrist, fitted, at(0)),
    proposal('jam', jammedWrist, jammedJaw, planarPose(1.060, 0, 0))]);
  const opening = released.agents.get('jam')!, initial = opening.contacts[0]!;
  expect(opening.fraction).toBe(1);
  expect(initial.penetrating).toBe(true);
  world.measureCommittedSelfGaps(opening.contacts);
  expect(initial.gap_m).toBeCloseTo(-.008, 8);
  expect(initial.committed_gap_m).toBeCloseTo(.020, 8);
  // Published readings from the preceding frame survive the new commit.
  expect(blocker.committed_gap_m).toBeCloseTo(gap, 8);
  expect(overlap.committed_gap_m).toBeCloseTo(-.008, 8);
});

test.each([undefined, 'chest', 'hand'])('a robot hand without joint metadata stops at the chest and can withdraw (chest body: %s)', chestBody => {
  const world = new SpatialContactWorld({slideIterations: 0});
  const id = 'tray-carrier', root = planarPose(0, 0, 0);
  const chest: SolidShape = {kind: 'box', c: [0, 0, 0], half: [.16, .20, .24]};
  const hand: SolidShape = {kind: 'sphere', c: [0, 0, 0], r: .05};
  const start = planarPose(.4, 0, 0), farSide = planarPose(-.4, 0, 0);
  world.registerAgent({id, kind: 'robot', links: [
    // A rigid-body name is independent of the other link's name. Only two explicit records can weld them.
    {id: 'chest', shapes: [chest], joint: chestBody ? {body: chestBody, parent: null} : undefined},
    {id: 'hand', shapes: [hand]},
  ]});
  world.setAgentPose(id, root, {chest: root, hand: start});
  const move = (from: RigidPose, to: RigidPose) => world.resolve([{id, root: {from: root, to: root},
    links: {chest: {from: root, to: root}, hand: {from, to}}}]).agents.get(id)!;
  // Both targets are clear. The direct path between them goes through the chest.
  expect(solidGap(chest, root, hand, farSide).gap).toBeGreaterThan(.18);
  const hit = move(start, farSide);
  expect(hit.fraction).toBeGreaterThan(0);
  expect(hit.fraction).toBeLessThan(.5);
  const contact = hit.contacts.find(c => c.a.agent === id && c.b.agent === id);
  expect([contact?.a.link, contact?.b.link].sort()).toEqual(['chest', 'hand']);
  expect(solidGap(chest, root, hand, hit.links.hand!).gap).toBeGreaterThanOrEqual(-1e-7);
  expect(move(hit.links.hand!, start).fraction).toBe(1);
});

test('a turning cuff can lift off a rounded joint but cannot cut through it between clear endpoints', () => {
  const cuff: SolidShape = {kind: 'box', c: [0, 0, 0], half: [.1, .02, .02]};
  const joint: SolidShape = {kind: 'sphere', c: [0, 0, 0], r: .01};
  const root = planarPose(0, 0, 0), height = .03 + 2e-10;
  const turn = (angle: number, lift: number, fromX: number, toX: number) => {
    const world = new SpatialContactWorld({slideIterations: 0});
    world.registerAgent({id: 'arm', kind: 'robot', links: [
      {id: 'cuff', shapes: [cuff]}, {id: 'joint', shapes: [joint]},
    ]});
    const face = (u: number) => planarPose(0, -lift * u, angle * u);
    const pin = (u: number) => planarPose(fromX + (toX - fromX) * u, height, 0);
    world.setAgentPose('arm', root, {cuff: face(0), joint: pin(0)});
    const gap = (u: number) => solidGap(cuff, face(u), joint, pin(u)).gap;
    const result = world.resolve([{id: 'arm', root: {from: root, to: root}, links: {
      cuff: {from: face(0), to: face(1)}, joint: {from: pin(0), to: pin(1)},
    }}]).agents.get('arm')!;
    expect(gap(0)).toBeCloseTo(0, 8);
    expect(gap(1)).toBeGreaterThan(.0009);
    expect(gap(result.fraction)).toBeGreaterThanOrEqual(-1e-9);
    return {gap, result};
  };
  // The far corner crosses the original plane by almost a millimetre.
  const clear = turn(.02, .001, 0, 0);
  expect(clear.result.fraction).toBe(1);
  const blocked = turn(.2, 0, .03, -.04);
  expect(blocked.gap(.25)).toBeLessThan(-.0005);
  expect(blocked.result.fraction).toBeLessThan(.25);
  expect(blocked.result.contacts).toHaveLength(1);
});

test('repeated closing commands cannot ratchet the loaded Optimus elbow into its shoulder housing', () => {
  const world = new SpatialContactWorld({slideIterations: 0});
  const body = makers.optimus!(false), shoulder = 'left.shoulder.roll', elbow = 'left.elbow';
  const housing = bodyLinkShapes(body.links.find(l => l.name === shoulder)!)[0]!;
  const flexor = bodyLinkShapes(body.links.find(l => l.name === elbow)!)[2]!;
  // Opposing motor targets on the occupied hot-pan pull, recorded at the first 57 μm of penetration.
  const cover: LinkMotion = {
    from: {p: [13.889330996548, 8.842025215850, 1.390901770882], q: [.701747828430, -.090808576677, .090970583379, .700734001355]},
    to: {p: [13.889330996548, 8.842025215850, 1.390901770882], q: [.703122090820, -.082961972588, .083209036733, .701293727843]},
  };
  const pod: LinkMotion = {
    from: {p: [13.960714701883, 8.842431586428, 1.120154284327], q: [.515618183778, -.493773419917, .448949807898, .537373025309]},
    to: {p: [13.954675364412, 8.842755690149, 1.118634292112], q: [.513209931766, -.496097630313, .451391206425, .535489202410]},
  };
  const root = planarPose(13.878, 8.633, 0);
  world.registerAgent({id: 'optimus', kind: 'robot', links: [
    {id: shoulder, shapes: [housing], joint: {body: shoulder, parent: 'left.shoulder.pitch'}},
    {id: elbow, shapes: [flexor], joint: {body: elbow, parent: 'left.shoulder.yaw'}},
  ]});
  let coverPose = cover.from, podPose = pod.from;
  const initial = solidGap(housing, coverPose, flexor, podPose).gap;
  expect(initial).toBeCloseTo(-.000057434, 8);
  expect(solidGap(housing, cover.to, flexor, pod.to).gap).toBeLessThan(-.0012);
  const step = (a: RigidPose, b: RigidPose) => world.resolve([{id: 'optimus',
    root: {from: root, to: root}, links: {[shoulder]: {from: coverPose, to: a}, [elbow]: {from: podPose, to: b}}}]).agents.get('optimus')!;
  for (let tick = 0; tick < 120; tick++) {
    const accepted = step(cover.to, pod.to);
    coverPose = accepted.links[shoulder]!;
    podPose = accepted.links[elbow]!;
  }
  expect(solidGap(housing, coverPose, flexor, podPose).gap).toBeGreaterThanOrEqual(initial - 1e-8);
  const released = step(interpolatePose(cover, -1), interpolatePose(pod, -1));
  expect(released.fraction).toBe(1);
  expect(solidGap(housing, released.links[shoulder]!, flexor, released.links[elbow]!).gap).toBeGreaterThan(.001);
});

test('the empty Optimus wrist opens off its forearm collar on the first 32 Hz cooler pickup', () => {
  const id = 'optimus', body = makers.optimus!(false);
  const palm = 'left.wrist.yaw', cuff = 'left.forearm.roll', root = planarPose(0, 0, 0);
  const panel = bodyLinkShapes(body.links.find(l => l.name === palm)!)[0]!;
  const collar = bodyLinkShapes(body.links.find(l => l.name === cuff)!)[1]!;
  // One opening command from the raw cooler reach, expressed in the initial forearm frame.
  const wrist: LinkMotion = {
    from: {p: [0, -.205, 0], q: [-.240105890418, -.113202862684, .411150805611, .872060369649]},
    to: {p: [.003872810758, -.206503062572, .004246789838], q: [-.227798692110, -.095803000447, .384685099406, .889351963664]},
  };
  const forearm: LinkMotion = {
    from: root, to: {p: [.000808155486, -.001542514927, .001642601421], q: [-.006328742030, -.003105085302, .007494816977, .999947065193]},
  };
  const gap = (t: number) => solidGap(panel, interpolatePose(wrist, t), collar, interpolatePose(forearm, t)).gap;
  const sweep = (direction: number) => {
    const world = new SpatialContactWorld();
    world.registerAgent({id, kind: 'robot', links: [
      {id: palm, shapes: [panel], joint: {body: palm, parent: 'left.wrist.pitch'}},
      {id: cuff, shapes: [collar], joint: {body: cuff, parent: 'left.elbow'}},
    ]});
    world.setAgentPose(id, root, {[palm]: wrist.from, [cuff]: forearm.from});
    return world.resolve([{id, root: {from: root, to: root}, links: {
      [palm]: {from: wrist.from, to: interpolatePose(wrist, direction)},
      [cuff]: {from: forearm.from, to: interpolatePose(forearm, direction)},
    }}]).agents.get(id)!;
  };
  expect(gap(0)).toBeGreaterThan(0);
  expect(gap(0)).toBeLessThan(1e-6);
  for (let i = 1; i <= 32; i++) expect(gap(i/32)).toBeGreaterThan(gap((i-1)/32));
  expect(gap(1)).toBeGreaterThan(.003);
  expect(sweep(1).fraction).toBe(1);
  // Drive both motors through the same configuration in the opposite direction.
  // Their full proposed step cuts through the CAD. The admitted step stays clear.
  expect(gap(-1)).toBeLessThan(-.002);
  const stopped = sweep(-1);
  expect(stopped.contacts).not.toHaveLength(0);
  expect(stopped.fraction).toBeLessThan(.001);
  expect(gap(-stopped.fraction)).toBeGreaterThanOrEqual(-1e-9);
});

test('a 150 ms Optimus reach catches the forearm crossing its own chest between two clear endpoints', () => {
  const body = makers.optimus!(false), id = 'optimus', root = planarPose(0, 0, 0);
  const forearm = 'left.forearm.roll', chest = 'waist.pitch';
  const motors = ['left.shoulder.pitch', 'left.shoulder.roll', 'left.shoulder.yaw', 'left.elbow'];
  const a = [-.041860782, .218199164, -.914171930, 1.959606161];
  const b = [.205263176, .191429650, -1.304171930, 1.598564957];
  const rates = [2.2, 2.2, 2.6, 2.8];
  for (const [i, q] of b.entries()) expect(Math.abs(q - a[i]!)).toBeLessThanOrEqual(.15 * rates[i]! + 1e-9);
  let command = a;
  const rig = frames({...body, links: body.links.map(l => {
    const i = motors.indexOf(l.name);
    return i < 0 ? l : {...l, turn: () => command[i]!};
  })});
  const origin = new Matrix4();
  function pose(q: number[]): Record<string, RigidPose> {
    command = q;
    const world = rig.pose(0, origin);
    return Object.fromEntries(body.links.map((l, i) => [l.name, poseFromThreeMatrix(world[i]!)]));
  }
  const at = (t: number) => pose(a.map((q, i) => q + t * (b[i]! - q)));
  const def = articulatedRobotDef(id, body.links), start = at(0), end = at(1), middle = at(.5);
  const forearmCover = def.links.find(l => l.id === forearm)!.shapes[0]!;
  const torso = body.links.find(l => l.name === chest)!, chestShapes = def.links.find(l => l.id === chest)!.shapes;
  const casing = bodyLinkShapeIndices(torso, part => part.s === 'optimus-chest').map(i => chestShapes[i]!);
  const gap = (p: Record<string, RigidPose>) => Math.min(...casing.map(piece =>
    solidGap(forearmCover, p[forearm]!, piece, p[chest]!).gap));
  expect(gap(start)).toBeGreaterThan(.002);
  expect(gap(end)).toBeGreaterThan(.007);
  expect(gap(middle)).toBeLessThan(-.00059);
  // Independently intersect a real forearm triangle edge with a real chest triangle at half travel.
  const drawn = (name: string) => {
    const part = body.links.find(l => l.name === name)!.parts[0]!, p = middle[name]!;
    const mesh = new Mesh(solid(part.s, part.d), new MeshBasicMaterial({side: DoubleSide}));
    mesh.matrixAutoUpdate = false;
    mesh.matrix.compose(new Vector3(...p.p), new Quaternion(...p.q), new Vector3(1, 1, 1)).multiply(ownPlace(part));
    mesh.updateMatrixWorld(true);
    return mesh;
  };
  expect(drawnEdgesCross(drawn(forearm), drawn(chest))).toBe(true);
  function trial(curved: boolean) {
    const world = new SpatialContactWorld({skin_m: .0015, slideIterations: 0});
    world.registerAgent({...def, frames: curved ? def.frames : undefined});
    const move = (from: typeof start, to: typeof start) => {
      world.setAgentPose(id, root, from);
      return world.resolve([{id, root: {from: root, to: root}, links: Object.fromEntries(
        Object.keys(from).map(link => [link, {from: from[link]!, to: to[link]!}])
      )}]).agents.get(id)!;
    };
    return move;
  }
  expect(trial(false)(start, end).fraction).toBe(1);
  const move = trial(true), hit = move(start, end);
  expect(hit.fraction).toBeGreaterThan(0);
  expect(hit.fraction).toBeLessThan(.5);
  expect(hit.contacts.some(c => c.toi === hit.fraction && c.gap_m > 0 &&
    [c.a.link, c.b.link].sort().join('/') === [forearm, chest].sort().join('/'))).toBe(true);
  expect(gap(at(hit.fraction))).toBeGreaterThan(0);
  const outward = pose([1.35, .09, -1, 2]), clear = pose([1.09, .09, -1, 2]);
  expect(move(outward, clear).fraction).toBe(1);
  expect(move(clear, outward).fraction).toBe(1);
});

test('a wrist swinging above the sink stops at the vertical faucet even when its endpoint chord clears it', () => {
  const reach = .55, handRadius = .020, spoutRadius = .015, skin = .0015;
  const root = planarPose(0, 0, 0), hand: SolidShape = {kind: 'sphere', c: [0, 0, 0], r: handRadius};
  const frames = [{id: 'base', parent: -1}, {id: 'shoulder', parent: 0}, {id: 'wrist', parent: 1}];
  const at = (t: number) => {
    const yaw = (t - .5) * Math.PI / 2;
    const shoulder: RigidPose = {p: [0, 0, 1], q: quatFromYaw(yaw)};
    return {base: root, shoulder, wrist: composePose(shoulder, planarPose(reach, 0, 0))};
  };
  const start = at(0), end = at(1);
  const swing = (fixtureX: number, curved: boolean) => {
    const spout: SolidShape = {kind: 'cylinder', c: [fixtureX, 0, 1], halfHeight: .1, rTop: spoutRadius, rBottom: spoutRadius};
    const world = new SpatialContactWorld({skin_m: skin, slideIterations: 0});
    world.addFixture('sink', [{node: 'faucet', shape: spout}]);
    world.registerAgent({id: 'arm', kind: 'robot', frames: curved ? frames : undefined, links: [{id: 'wrist', shapes: [hand]}]});
    world.setAgentPose('arm', root, start);
    return world.resolve([{id: 'arm', root: {from: root, to: root}, links: {
      base: {from: root, to: root}, shoulder: {from: start.shoulder, to: end.shoulder}, wrist: {from: start.wrist, to: end.wrist},
    }}]).agents.get('arm')!;
  };
  expect(swing(reach, false).fraction).toBe(1);
  const hit = swing(reach, true), contact = hit.contacts.find(c => c.b.node === 'faucet');
  const firstTouch = .5 - 2 * Math.asin((handRadius + spoutRadius + skin) / (2 * reach)) / (Math.PI / 2);
  expect(hit.fraction).toBeCloseTo(firstTouch, 2);
  expect(contact?.b.fixture).toBe('sink');
  const p = at(hit.fraction).wrist.p;
  const actualGap = Math.hypot(p[0] - reach, p[1]) - handRadius - spoutRadius;
  expect(actualGap).toBeGreaterThan(0);
  expect(contact!.gap_m).toBeCloseTo(actualGap, 6);
  expect(swing(reach + .06, true).fraction).toBe(1);
});

test('an articulated Optimus reach stops at the same original GN pan on a fixture or in a moving cook’s hands', async () => {
  const id = 'optimus', chef = 'chef-line', vessel = 'hotel-pan', finger = 'left.hand.middle.pip';
  const body = makers.optimus!(false), definition = articulatedRobotDef(id, body.links), root = planarPose(0, 0, 0);
  let pitch = 0;
  const angles: Record<string, number> = {'left.shoulder.roll': .18, 'left.shoulder.yaw': 0, 'left.elbow': .15,
    'left.wrist.pitch': 0, 'left.forearm.roll': 0, 'waist.pitch': 0, 'waist.yaw': 0};
  const rig = frames({...body, links: body.links.map(l => l.name === 'left.shoulder.pitch' ? {...l, turn: () => pitch}
    : l.name in angles ? {...l, turn: () => angles[l.name]!} : l)});
  const travel = .326;
  expect(travel / .15).toBeLessThan(2.2); // registered shoulder pitch rate (rad/s)
  const at = (t: number) => {
    pitch = 1.47 + (t - .5) * travel;
    const mats = rig.pose(0, new Matrix4());
    return Object.fromEntries(body.links.map((l, i) => [l.name, poseFromThreeMatrix(mats[i]!)]));
  };
  const reach = (start: number, end: number): AgentProposal => {
    const a = at(start), b = at(end);
    return {id, root: {from: root, to: root}, links: Object.fromEntries(
      Object.keys(a).map(k => [k, {from: a[k]!, to: b[k]!}]))};
  };
  const pan = (await new GLTFLoader().parseAsync(await Bun.file(
    new URL('../static/kitchen/meal/NSF-HOTEL-PAN-HALF-4IN.glb', import.meta.url)).arrayBuffer(), '')).scene;
  const steel = visibleSolids(pan), fingerSolids = definition.links.find(l => l.id === finger)!.shapes;
  expect(steel).toHaveLength(9);
  const panAt = (dx: number): RigidPose => ({
    p: [.7189630525 + dx, .1631668783, 1.556695235], q: [0, Math.SQRT1_2, 0, Math.SQRT1_2],
  });
  const clearance = (phase: number, position: number) => {
    const hand = at(phase)[finger]!, plate = panAt(position);
    return Math.min(...fingerSolids.flatMap(a => steel.map(b => solidGap(a, hand, b, plate).gap)));
  };
  expect(clearance(0, 0)).toBeGreaterThan(.006);
  expect(clearance(1, -.002)).toBeGreaterThan(.005);
  expect(clearance(.5, 0)).toBeLessThan(-.003);
  // Intersect the drawn finger against the actual GLB triangles independently of its nine collision slabs.
  const original = pan.getObjectByName('asset_nsf_hotel_pan_half_4in');
  assert(original instanceof Mesh);
  const material = new MeshBasicMaterial({side: DoubleSide}), surface = new Mesh(original.geometry, material);
  const matrix = (p: RigidPose) => new Matrix4().compose(new Vector3(...p.p), new Quaternion(...p.q), new Vector3(1, 1, 1));
  surface.matrixAutoUpdate = false;
  surface.matrix.copy(matrix(panAt(0))).multiply(new Matrix4().makeRotationX(Math.PI / 2)).multiply(original.matrixWorld);
  surface.updateMatrixWorld(true);
  const drawnFinger = body.links.find(l => l.name === finger)!.parts.filter(p => !p.coarse && !p.fine && !p.span);
  const crosses = (t: number) => {
    const hand = matrix(at(t)[finger]!);
    return drawnFinger.some(p => {
      const piece = new Mesh(solid(p.s, p.d), material);
      piece.matrixAutoUpdate = false;
      piece.matrix.multiplyMatrices(hand, ownPlace(p));
      piece.updateMatrixWorld(true);
      return drawnEdgesCross(piece, surface);
    });
  };
  expect([0, .5, 1].map(crosses)).toEqual([false, true, false]);
  // Both the moving cook and the arm use their original complete collider registrations.
  const attempt = (mounted: boolean, dx: number, shift = 0, from = 0, to = 1) => {
    const world = new SpatialContactWorld({skin_m: .0015, slideIterations: 0});
    world.registerAgent(definition);
    world.setAgentPose(id, root, at(from));
    world.registerAgent(vesselAgentDef(vessel, [0, 0, 0], steel));
    const motion = {from: panAt(shift + from * dx), to: panAt(shift + to * dx)};
    world.setAgentPose(vessel, motion.from);
    const proposals = [reach(from, to)];
    if (mounted) world.detachVessel(vessel, motion.from);
    else {
      const base: [number, number, number, number] = [1.11 + from * dx, .30, Math.PI, 0];
      const next: typeof base = [1.11 + to * dx, .30, Math.PI, 0];
      world.registerAgent(staffAgentDef(chef, chefVolumes(chef, ...base)));
      const staff = staffStep(chef, base, next);
      staff.carried = {[vessel]: motion};
      proposals.push(staff);
    }
    const result = world.resolve(proposals);
    return {arm: result.agents.get(id)!, cook: result.agents.get(chef),
      final: world.gapsBetween({agent: id, link: finger}, {agent: vessel}, .02)};
  };
  const fixed = attempt(true, 0), held = attempt(false, 0), moving = attempt(false, -.002);
  expect(fixed.arm.fraction).toBeGreaterThan(.05);
  expect(fixed.arm.fraction).toBeLessThan(.10);
  expect(held.arm.fraction).toBeCloseTo(fixed.arm.fraction, 9);
  expect(moving.arm.fraction).toBeGreaterThan(0);
  expect(moving.arm.fraction).toBeLessThan(held.arm.fraction);
  expect(moving.cook!.fraction).toBe(moving.arm.fraction);
  const hit = moving.arm.contacts.find(c => c.a.link === finger && c.b.agent === vessel);
  assert(hit);
  const finalGap = Math.min(...moving.final.map(c => c.gap_m));
  expect(finalGap).toBeGreaterThan(0);
  expect(finalGap).toBeCloseTo(hit.gap_m, 8);
  const admittedFinger = at(moving.arm.fraction)[finger]!;
  expect(Math.hypot(...moving.arm.links[finger]!.p.map((x, i) => x - admittedFinger.p[i]!))).toBeLessThan(1e-9);
  const withdrawal = attempt(false, 0, -.002 * moving.arm.fraction, moving.arm.fraction, 0);
  expect(withdrawal.arm.fraction).toBe(1);
  expect(attempt(false, 0, .006).arm.fraction).toBe(1);
});

test('a wrist-mounted load follows a chassis turn and catches a falling object after its carrier has stopped', () => {
  const arm = 'carrier', load = 'load', falling = 'falling', reach = .60, skin = .0015;
  const from = planarPose(0, 0, -Math.PI / 4, 1), to = planarPose(0, 0, Math.PI / 4, 1);
  const flange = planarPose(.40, 0, 0), offset = planarPose(.20, 0, 0);
  const ball = (r: number): SolidShape => ({kind: 'sphere', c: [0, 0, 0], r});
  const stopAngle = -2 * Math.asin((.020 + .015 + skin) / (2 * reach));
  const dropAt = (z: number) => planarPose(reach * Math.cos(stopAngle), reach * Math.sin(stopAngle), 0, z);
  const drop = {from: dropAt(1.30), to: dropAt(.98)};
  const trial = (obstacleX: number, obstacleY = 0) => {
    const world = new SpatialContactWorld({skin_m: skin, slideIterations: 0});
    world.registerAgent({id: arm, kind: 'robot', frames: [{id: 'base', parent: -1}, {id: 'flange', parent: 0}],
      links: [{id: 'base', shapes: [ball(.01)]}, {id: 'flange', shapes: [ball(.01)]}]});
    world.registerAgent(vesselAgentDef(load, [0, 0, 0], [ball(.020)]));
    world.registerAgent(vesselAgentDef(falling, [0, 0, 0], [ball(.010)]));
    world.attachVessel(load, arm, 'flange', offset);
    world.addFixture('stop', [{shape: {kind: 'sphere', c: [obstacleX, obstacleY, 1], r: .015}}]);
    return world.resolve([
      {id: arm, root: {from, to}, links: {base: {from, to}, flange: {from: composePose(from, flange), to: composePose(to, flange)}}},
      {id: falling, root: drop, links: {body: drop}},
    ]).agents;
  };
  const blocked = trial(reach), carrier = blocked.get(arm)!, caught = blocked.get(falling)!;
  expect(carrier.fraction).toBeCloseTo(.5 + stopAngle / (Math.PI / 2), 2);
  expect(carrier.contacts.some(c => c.a.agent === load && c.b.fixture === 'stop')).toBe(true);
  const held = carrier.carried[load]!, hand = composePose(carrier.links.flange!, offset);
  expect(Math.hypot(...held.p.map((x, i) => x - hand.p[i]!))).toBeLessThan(1e-12);
  expect(caught.fraction).toBeGreaterThan(.8);
  expect(caught.fraction).toBeLessThan(.9);
  expect(caught.contacts.some(c => c.a.agent === falling && c.b.agent === load)).toBe(true);
  expect(solidGap(ball(.010), caught.root, ball(.020), held).gap).toBeGreaterThan(0);
  // Place the obstacle on the chord instead. The true arc and the subsequent drop both clear it.
  const chordX = reach * Math.cos(Math.PI / 4), chordY = .12;
  expect(Math.hypot(chordX, chordY) - flange.p[0]).toBeGreaterThan(.010 + .015 + skin);
  const free = trial(chordX, chordY);
  expect(free.get(arm)!.fraction).toBe(1);
  expect(free.get(falling)!.fraction).toBe(1);
});

test('the contacting Optimus axle ends can flex under a moving wrist and still stop on misalignment or another solid', () => {
  const body = makers.optimus!(false), id = 'optimus-01';
  for (const side of ['left', 'right']) {
    const wrist = side + '.wrist.yaw', ring = side + '.hand.ring.mcp', little = side + '.hand.little.mcp';
    const links = [ring, little].map(name => body.links.find(link => link.name === name)!);
    const [a, b] = links.map(link => bodyLinkShapes(link)[0]!);
    const axle = new Vector3(1, 0, 0), vertical = new Vector3(0, 0, 1);
    const pose = (t: number, fault?: 'inward' | 'tilt') => {
      const palm = planarPose(6.2, 13.05, .02 * t, 1.2 + .025 * t);
      const result: Record<string, RigidPose> = {[wrist]: palm};
      links.forEach((link, i) => {
        const local = new Quaternion().setFromAxisAngle(axle, .28 + (i ? -.014 : .016) * t);
        const xyz: [number, number, number] = [...link.at];
        if (i && fault === 'tilt') local.premultiply(new Quaternion().setFromAxisAngle(vertical, .06 * t));
        if (i && fault === 'inward') xyz[0] += .001 * t;
        result[link.name] = composePose(palm, {p: xyz, q: [local.x, local.y, local.z, local.w]});
      });
      return result;
    };
    const move = (reverse = false, fault?: 'inward' | 'tilt', stop = false, remote?: 'first' | 'last' | 'contact') => {
      const world = new SpatialContactWorld({slideIterations: 0});
      const registerRemote = () => world.registerAgent({id: 'remote', kind: 'robot', frames: [{id: 'motor', parent: -1}],
        links: [{id: 'motor', shapes: [{kind: 'sphere', c: [.2, 0, 0], r: .015}]}]});
      if (remote === 'first') registerRemote();
      const rig = {id, kind: 'robot' as const, frames: [{id: wrist, parent: -1}, {id: ring, parent: 0}, {id: little, parent: 0}],
        links: [{id: wrist, shapes: []}, ...links.map(link =>
          ({id: link.name, joint: {body: link.name, parent: wrist}, shapes: [bodyLinkShapes(link)[0]!]}))]};
      world.registerAgent(rig);
      if (stop) world.addFixture('steel', [{shape: {kind: 'box', c: [6.18, 12.94, 1.226], half: [.12, .12, .004]}}]);
      const from = pose(reverse ? 1 : 0, fault), to = pose(reverse ? 0 : 1, fault);
      world.setAgentPose(id, from[wrist]!, from);
      const proposal = {id, root: {from: from[wrist]!, to: to[wrist]!},
        links: Object.fromEntries(Object.keys(from).map(k => [k, {from: from[k]!, to: to[k]!}]))};
      if (!remote) return world.resolve([proposal]).agents.get(id)!;
      if (remote === 'contact') {
        // A second slow wrist reaches a shelf before this free wrist finishes its step.
        // Only the obstructed actor is clipped in the first pass.
        const offset = planarPose(4, 0, 0);
        const shift = (m: {from: RigidPose; to: RigidPose}) =>
          ({from: composePose(offset, m.from), to: composePose(offset, m.to)});
        world.registerAgent({...rig, id: 'neighbor'});
        world.addFixture('neighbor shelf', [{shape: {kind: 'box', c: [10.18, 12.94, 1.226], half: [.12, .12, .004]}}]);
        const other = {id: 'neighbor', root: shift(proposal.root),
          links: Object.fromEntries(Object.entries(proposal.links).map(([name, value]) => [name, shift(value)]))};
        const scene = world.resolve([proposal, other]);
        expect(scene.agents.get('neighbor')!.contacts.some(c => c.b.fixture === 'neighbor shelf')).toBe(true);
        return scene.agents.get(id)!;
      }
      // This independent rigid link sweeps 32 degrees on the far side of the room.
      const spin = {from: planarPose(12, 5, 0, 1), to: planarPose(12, 5, .56, 1)};
      if (remote === 'last') registerRemote();
      const other = {id: 'remote', root: spin, links: {motor: spin}};
      return world.resolve(remote === 'first' ? [other, proposal] : [proposal, other]).agents.get(id)!;
    };
    const from = pose(0), to = pose(1), mid = pose(.5);
    const chord = (k: string) => interpolatePose({from: from[k]!, to: to[k]!}, .5);
    expect(solidGap(a!, chord(ring), b!, chord(little)).gap).toBeLessThan(-.0000002);
    expect(Math.abs(solidGap(a!, mid[ring]!, b!, mid[little]!).gap)).toBeLessThan(1e-10);
    expect(move().fraction).toBe(1);
    expect(move(true).fraction).toBe(1);
    expect(move(false, undefined, false, 'contact').fraction).toBe(1);
    for (const fault of ['inward', 'tilt'] as const) {
      const jam = move(false, fault);
      expect(jam.fraction).toBeLessThan(.05);
      expect(jam.contacts.some(c => [c.a.link, c.b.link].includes(ring) && [c.a.link, c.b.link].includes(little))).toBe(true);
    }
    for (const remote of [undefined, 'first', 'last'] as const) {
      expect(move(false, undefined, false, remote).fraction).toBe(1);
      const wall = move(false, undefined, true, remote);
      expect(wall.contacts.some(c => c.b.fixture === 'steel')).toBe(true);
      expect(wall.fraction).toBeGreaterThan(.15);
      expect(wall.fraction).toBeLessThan(.8);
      expect(Math.abs(solidGap(a!, wall.links[ring]!, b!, wall.links[little]!).gap)).toBeLessThan(1e-10);
      const actual = pose(wall.fraction);
      for (const name of [ring, little]) {
        const delta = wall.links[name]!.p.map((x, i) => x - actual[name]!.p[i]!);
        expect(Math.hypot(...delta)).toBeLessThan(1e-11);
      }
    }
  }
});

test('the drawn neighbours of every Optimus proximal finger have clearance throughout independent flexion', () => {
  const body = makers.optimus!(false), point = new Vector3();
  for (const side of ['left', 'right']) {
    const intervals = ['index', 'middle', 'ring', 'little'].map(name => {
      const link = body.links.find(l => l.name === side + '.hand.' + name + '.mcp')!;
      expect(link.joint).toBe('x');
      const part = link.parts[1]!, vertices = solid(part.s, part.d).getAttribute('position');
      const local = ownPlace(part);
      let low = Infinity, high = -Infinity;
      // Rotation about this knuckle's x axis preserves every vertex's x coordinate.
      for (let i = 0; i < vertices.count; i++) {
        const x = link.at[0] + point.fromBufferAttribute(vertices, i).applyMatrix4(local).x;
        low = Math.min(low, x); high = Math.max(high, x);
      }
      return {low, high};
    });
    for (let i = 1; i < intervals.length; ++i) expect(intervals[i - 1]!.low - intervals[i]!.high).toBeGreaterThan(.0003);
  }
});

test('the workspace wrist and cuff keep their separating plane at the onset of the real tray lift', () => {
  // This nearly coplanar pose fell into the penetration fallback despite more
  // than four millimetres between the old square palm envelope and the cuff.
  const palm: SolidShape = {kind:'box', c:[.002,-.062,0], half:[.041,.05,.015]};
  const body = makers.optimus!(false), cuff = bodyLinkShapes(body.links.find(l => l.name === 'left.forearm.roll')!)[1]!;
  const a: RigidPose = {p:[4.8314731873701415,2.7600453438500008,1.1941294552076434],
    q:[.09168408449820252,.6453286381572552,.6567401360141325,-.37925897638944206]};
  const b: RigidPose = {p:[5.035640951418134,2.743724188079182,1.2027401461176648],
    q:[.3307962822711598,.3306816693947508,.6560346916418192,-.5923191171356055]};
  const gap = solidGap(palm, a, cuff, b);
  expect(gap.coresOverlap).toBe(false);
  expect(gap.gap).toBeCloseTo(.004052809, 7);
  const into = {...a, p: a.p.map((v, i) => v - .012 * gap.n[i]!) as Vec3};
  expect(solidGap(palm, into, cuff, b).gap).toBeLessThan(0);
});

for (const kind of ['g1', 'optimus'] as const) test(`the ${kind} stops its real forearm outside its own chest and withdraws freely`, async () => {
  const body = makers[kind]!(false), id = kind + '-self', chest = 'waist.pitch';
  const forearm = kind === 'g1' ? 'left.elbow' : 'left.forearm.roll';
  if (kind === 'g1') {
    await MeshoptDecoder.ready;
    addPack('g1', new Uint8Array(await Bun.file(new URL('../static/figures/g1.bin', import.meta.url)).arrayBuffer()), MeshoptDecoder);
  }
  expect(meshesReady(body)).toBe(true);
  const arm = ['left.shoulder.pitch', 'left.shoulder.roll', 'left.shoulder.yaw', 'left.elbow'];
  // All four commands are within this rig's working motor limits.
  const clear = kind === 'g1' ? [-.3, 1, -1, .5] : [1.35, .09, -1, 2];
  const target = kind === 'g1' ? [-.3, -.6, -1, .5] : [0, .09, -1, 2];
  function pose(reach: number): Record<string, RigidPose> {
    const links = body.links.map(link => {
      const i = arm.indexOf(link.name);
      return i < 0 ? link : {...link, turn: () => (1 - reach) * clear[i]! + reach * target[i]!};
    });
    const world = frames({...body, links}).pose(0, new Matrix4());
    return Object.fromEntries(links.map((l, i) => [l.name, poseFromThreeMatrix(world[i]!) ]));
  }
  const one = new Vector3(1, 1, 1);
  const material = new MeshBasicMaterial({side: DoubleSide});
  function drawing(link: string, p: RigidPose) {
    const part = body.links.find(l => l.name === link)!.parts[0]!;
    const mesh = new Mesh(solid(part.s, part.d), material);
    mesh.matrixAutoUpdate = false;
    mesh.matrix.compose(new Vector3(...p.p), new Quaternion(...p.q), one).multiply(ownPlace(part));
    mesh.updateMatrixWorld(true);
    return mesh;
  }
  const start = pose(0), goal = pose(1), root = planarPose(0, 0, 0);
  const armGoal = drawing(forearm, goal[forearm]!), chestGoal = drawing(chest, goal[chest]!);
  // Witness actual mesh containment at the request independently of the collision model. In a
  // closed mesh, three nonparallel rays from an interior vertex each cross an odd number of faces.
  const vertices = armGoal.geometry.getAttribute('position'), point = new Vector3(), ray = new Raycaster();
  const directions = [[.37, .58, .77], [-.58, .67, -.46], [.47, -.58, .667]].map(v => new Vector3(...v).normalize());
  let interior = false;
  for (let i = 0; i < vertices.count && !interior; i += 3) {
    point.fromBufferAttribute(vertices, i).applyMatrix4(armGoal.matrixWorld);
    interior = directions.every(d => {
      ray.set(point, d);
      const distances = ray.intersectObject(chestGoal, false).map(h => h.distance);
      return distances.filter((t, j) => t > 1e-7 && (!j || t - distances[j - 1]! > 1e-7)).length % 2 === 1;
    });
  }
  expect(interior).toBe(true);
  const world = new SpatialContactWorld(), definition = articulatedRobotDef(id, body.links);
  world.registerAgent(definition);
  world.setAgentPose(id, root, start);
  function move(from: Record<string, RigidPose>, to: Record<string, RigidPose>) {
    const links = Object.fromEntries(Object.entries(from).map(([k, p]) => [k, {from: p, to: to[k]!}]));
    return world.resolve([{id, root: {from: root, to: root}, links}]).agents.get(id)!;
  }
  // Reach the goal in increments smaller than 0.024 rad, as at the kitchen's 32 Hz physics clock.
  let last = start, blocked: ReturnType<typeof move> | undefined, admittedSteps = 0;
  for (let i = 1; i <= 80; ++i) {
    const next = pose(i / 80), resolved = move(last, next);
    if (resolved.fraction < 1) { blocked = resolved; break; }
    last = next;
    ++admittedSteps;
  }
  assert(blocked);
  expect(admittedSteps).toBeGreaterThan(0);
  expect(blocked.fraction).toBeGreaterThan(0);
  expect(blocked.fraction).toBeLessThan(1);
  const stopLink = kind === 'g1' ? 'left.wrist.yaw' : forearm;
  expect(blocked.contacts.some(c => c.a.agent === id && c.b.agent === id &&
    ((c.a.link === chest && c.b.link === stopLink) || (c.a.link === stopLink && c.b.link === chest)))).toBe(true);
  const collisionShape = (name: string) => definition.links.find(l => l.id === name)!.shapes[0]!;
  let fraction = blocked.fraction, accepted = pose((admittedSteps + fraction) / 80);
  if (kind === 'optimus') {
    // Adjacent fixed-angle knuckles touch. Chords between their world-space origins shorten the spacing.
    const ring = 'left.hand.ring.mcp', little = 'left.hand.little.mcp', next = pose((admittedSteps + 1) / 80);
    const chord = (name: string) => interpolatePose({from: last[name]!, to: next[name]!}, fraction);
    expect(solidGap(collisionShape(ring), chord(ring), collisionShape(little), chord(little)).gap).toBeLessThan(-1e-7);
    expect(Math.abs(solidGap(collisionShape(ring), accepted[ring]!, collisionShape(little), accepted[little]!).gap)).toBeLessThan(1e-9);
  }
  // The accepted motor fraction moves each link along a joint arc. Re-sweep that endpoint to certify it.
  let refit = move(last, accepted);
  for (let i = 0; i < 8 && refit.fraction < 1; ++i) {
    fraction *= refit.fraction;
    accepted = pose((admittedSteps + fraction) / 80);
    refit = move(last, accepted);
  }
  expect(fraction).toBeGreaterThan(0);
  expect(refit.fraction).toBe(1);
  function minimumProjection(mesh: Mesh, axis: Vector3) {
    const vertices = mesh.geometry.getAttribute('position');
    let minimum = Infinity;
    for (let i = 0; i < vertices.count; ++i) {
      minimum = Math.min(minimum, point.fromBufferAttribute(vertices, i).applyMatrix4(mesh.matrixWorld).dot(axis));
    }
    return minimum;
  }
  // A plane separating every drawn vertex separates the actual triangles on both sides of the contact.
  for (const name of new Set([forearm, stopLink])) {
    const pa = accepted[name]!, pb = accepted[chest]!;
    const normal = new Vector3(...solidGap(collisionShape(name), pa, collisionShape(chest), pb).n);
    const gap = minimumProjection(drawing(name, pa), normal) + minimumProjection(drawing(chest, pb), normal.negate());
    expect(gap).toBeGreaterThan(0);
  }
  expect(move(accepted, last).fraction).toBe(1);
  for (let i = admittedSteps; i > 0; --i) expect(move(pose(i / 80), pose((i - 1) / 80)).fraction).toBe(1);
});

test('a reachable arm-dog grasp stops on its own moving steel before the wrist can fold through the chassis', () => {
  const body = makers['quad-arm']!(false), id = 'arm-dog';
  const definition = articulatedRobotDef(id, body.links), start = quadArmCommand(0);
  const goal = quadArmReach([.32, .12, 0], .1)!;
  expect(goal).toBeDefined();
  const pose = (t: number) => {
    const angles = start.angles.map((a, i) => a + (goal.angles[i]! - a) * t);
    const opening = start.opening + (goal.opening - start.opening) * t;
    const links = body.links.map(l => {
      const angle = quadArmLinkAngle(l.name, angles, opening);
      return angle === undefined ? l : {...l, turn: () => angle};
    });
    const rendered = frames({...body, links}).pose(0, new Matrix4());
    return Object.fromEntries(links.map((l, i) => [l.name, poseFromThreeMatrix(rendered[i]!) ]));
  };
  const wrist = definition.links.find(l => l.id === 'arm.wrist.pitch')!.shapes[0]!;
  const deck = definition.links.find(l => l.id === 'base')!.shapes[2]!;
  const gap = (poses: ReturnType<typeof pose>) => solidGap(wrist, poses['arm.wrist.pitch']!, deck, poses.base!).gap;
  expect(gap(pose(1))).toBeLessThan(-.024);
  const world = new SpatialContactWorld({skin_m: .0015, slideIterations: 0}), root = planarPose(0,0,0);
  world.registerAgent(definition);
  let before = pose(0);
  world.setAgentPose(id, root, before);
  const sweep = (a: typeof before, b: typeof before) => world.resolve([{id, root: {from:root, to:root},
    links: Object.fromEntries(Object.entries(a).map(([k, from]) => [k, {from, to:b[k]!}]))}]).agents.get(id)!;
  let arrested = false;
  for (let i = 1; i <= 64; i++) {
    const after = pose(i / 64), result = sweep(before, after);
    if (result.fraction === 1) { before = after; continue; }
    expect(i).toBeGreaterThan(1);
    expect(result.contacts.some(c => c.a.agent === id && c.b.agent === id && c.a.link !== c.b.link)).toBe(true);
    expect(gap(before)).toBeGreaterThan(0);
    expect(sweep(before, pose((i - 2) / 64)).fraction).toBe(1);
    arrested = true;
    break;
  }
  expect(arrested).toBe(true);
});

test('the actual withdrawing P50 boot and moving arm-dog shank clear each other through the entire camera and service steps', async () => {
  const link = makers['quad-arm']!(false).links.find(l => l.name === 'fore.left.shank')!;
  const shank = bodyLinkShapes(link)[2]!;
  const rig = parseStaffManifest(await Bun.file(new URL('../static/kitchen/staff/staff_rig_manifest.json', import.meta.url)).json());
  const crew = new KitchenStaffCrew(rig);
  crew.dispatch({staff_id: 'chef-prep', preset: 'p50', seq: 1, goal: {x: 0, y: 0}, activity: 'walk'});
  const shoe = staffAgentDef('chef-prep', crew.frames()[0]!.volumes).links.find(l => l.id === 'foot_R')!.shapes[0]!;
  // Recorded world poses at the pantry crossing, translated together by [-12,-4,0].
  const dog: LinkMotion = {
    from: {p: [.07036600, .73494888, .29578082], q: [.44731343, .54331935, .19470150, .68323210]},
    to: {p: [.06615889, .72871568, .27734738], q: [.43878865, .55486080, .18000023, .68351586]},
  };
  const cook: LinkMotion = {
    from: {p: [-.01874746, .68394035, .04687208], q: [.12434393, .67024205, 0, .73165168]},
    to: {p: [-.01444106, .68314142, .04107479], q: [.13054614, .70367341, 0, .69842783]},
  };
  const initial = solidGap(shank, dog.from, shoe, cook.from).gap;
  expect(initial).toBeCloseTo(.00059512, 6);
  for (const hz of [30, 32]) {
    const a = {from: dog.from, to: interpolatePose(dog, 30 / hz)};
    const b = {from: cook.from, to: interpolatePose(cook, 30 / hz)};
    const world = new SpatialContactWorld({skin_m: .0015, slideIterations: 0});
    world.registerAgent({id: 'dog', kind: 'robot', links: [{id: 'shank', shapes: [shank]}]});
    world.registerAgent({id: 'cook', kind: 'human', links: [{id: 'shoe', shapes: [shoe]}]});
    for (let i = 1; i <= 128; i++) {
      const t = i / 128;
      expect(solidGap(shank, interpolatePose(a, t), shoe, interpolatePose(b, t)).gap).toBeGreaterThan(initial);
    }
    const pass = (shankMotion: LinkMotion) => world.resolve([
      {id: 'dog', root: shankMotion, links: {shank: shankMotion}}, {id: 'cook', root: b, links: {shoe: b}},
    ]);
    const result = pass(a);
    expect(result.agents.get('dog')!.fraction).toBe(1);
    expect(result.agents.get('cook')!.fraction).toBe(1);
    // A later command has a wider gap at the end but closes to 0.08 mm on the way.
    const inward: LinkMotion = {from: dog.from, to: {
      p: [.06858048, .74830414, .34835210], q: [.48699927, .53625233, .22148610, .65284688],
    }};
    const near = {from: inward.from, to: interpolatePose(inward, 30 / hz)};
    expect(solidGap(shank, near.to, shoe, b.to).gap).toBeGreaterThan(.01);
    expect(solidGap(shank, interpolatePose(near, .16), shoe, interpolatePose(b, .16)).gap).toBeLessThan(.00015);
    const retry = pass(near);
    expect(retry.agents.get('dog')!.fraction).toBeLessThan(.16);
    expect(retry.agents.get('cook')!.fraction).toBeLessThan(.16);
  }
});

test('two moving links with clear endpoints still stop where the rotating tip cuts across the other one', () => {
  const tip: SolidShape = {kind: 'sphere', c: [.30, 0, 0], r: .005};
  const bead: SolidShape = {kind: 'sphere', c: [0, 0, 0], r: .005};
  const radians = Math.PI / 180;
  const a = {from: planarPose(0, 0, -20 * radians), to: planarPose(0, 0, 20 * radians)};
  const before = planarPose(.30 * Math.cos(-18 * radians), .30 * Math.sin(-18 * radians), 0);
  const b = {from: before, to: planarPose(before.p[0] + .0003, before.p[1], .08)};
  for (const hz of [30, 32]) {
    const arm = {from: a.from, to: interpolatePose(a, 30 / hz)};
    const other = {from: b.from, to: interpolatePose(b, 30 / hz)};
    expect(solidGap(tip, arm.from, bead, other.from).gap).toBeGreaterThan(0);
    expect(solidGap(tip, arm.to, bead, other.to).gap).toBeGreaterThan(.15);
    expect(solidGap(tip, interpolatePose(arm, .05), bead, interpolatePose(other, .05)).gap).toBeLessThan(-.008);
    const world = new SpatialContactWorld({skin_m: .0015, slideIterations: 0});
    world.registerAgent({id: 'arm', kind: 'robot', links: [{id: 'tip', shapes: [tip]}]});
    world.registerAgent({id: 'other', kind: 'robot', links: [{id: 'nose', shapes: [bead]}]});
    const result = world.resolve([
      {id: 'arm', root: arm, links: {tip: arm}}, {id: 'other', root: other, links: {nose: other}},
    ]);
    expect(result.contacts.length).toBeGreaterThan(0);
    expect(result.agents.get('arm')!.fraction).toBeLessThan(.05);
    expect(result.agents.get('other')!.fraction).toBeLessThan(.05);
  }
});

function mulberry32(seed: number) {
  let a = seed;
  return () => {
    a = (a + 0x6d2b79f5) | 0;
    let t = Math.imul(a ^ (a >>> 15), 1 | a);
    t = (t + Math.imul(t ^ (t >>> 7), 61 | t)) ^ t;
    return ((t ^ (t >>> 14)) >>> 0) / 4294967296;
  };
}
const sub = (a: Vec3, b: Vec3): Vec3 => [a[0] - b[0], a[1] - b[1], a[2] - b[2]];
const dot = (a: Vec3, b: Vec3) => a[0] * b[0] + a[1] * b[1] + a[2] * b[2];
const clamp01 = (x: number) => Math.min(1, Math.max(0, x));

/** Closest distance between two segments (Ericson, Real-Time Collision Detection, 5.1.9). */
function segmentDistance(p1: Vec3, q1: Vec3, p2: Vec3, q2: Vec3) {
  const d1 = sub(q1, p1), d2 = sub(q2, p2), r = sub(p1, p2);
  const a = dot(d1, d1), e = dot(d2, d2), f = dot(d2, r);
  let s = 0, t = 0;
  if (a > 1e-12 || e > 1e-12) {
    if (a <= 1e-12) t = clamp01(f / e);
    else {
      const c = dot(d1, r);
      if (e <= 1e-12) s = clamp01(-c / a);
      else {
        const b = dot(d1, d2), den = a * e - b * b;
        s = den !== 0 ? clamp01((b * f - c * e) / den) : 0;
        t = (b * s + f) / e;
        if (t < 0) { t = 0; s = clamp01(-c / a); } else if (t > 1) { t = 1; s = clamp01((b - c) / a); }
      }
    }
  }
  return Math.hypot(p1[0] + d1[0] * s - p2[0] - d2[0] * t, p1[1] + d1[1] * s - p2[1] - d2[1] * t, p1[2] + d1[2] * s - p2[2] - d2[2] * t);
}
/** Distance from a point to an oriented box, through three.js rotations. */
function pointBoxDistance(p: Vec3, c: Vec3, q: Quaternion, half: Vec3) {
  const local = new Vector3(p[0] - c[0], p[1] - c[1], p[2] - c[2]).applyQuaternion(q.clone().invert());
  const dx = Math.max(0, Math.abs(local.x) - half[0]), dy = Math.max(0, Math.abs(local.y) - half[1]), dz = Math.max(0, Math.abs(local.z) - half[2]);
  return Math.hypot(dx, dy, dz);
}
function randomQuaternion(rnd: () => number) {
  const u1 = rnd(), u2 = rnd() * 2 * Math.PI, u3 = rnd() * 2 * Math.PI;
  return new Quaternion(Math.sqrt(1 - u1) * Math.sin(u2), Math.sqrt(1 - u1) * Math.cos(u2), Math.sqrt(u1) * Math.sin(u3), Math.sqrt(u1) * Math.cos(u3));
}

test('sub-microradian turns and fixed relative wrist poses survive both quaternion signs', () => {
  const rnd = mulberry32(19);
  for (let i = 0; i < 32; i++) {
    const base = randomQuaternion(rnd);
    const a = base.toArray();
    for (const angle of [0, 1e-11, 1e-9, 1e-7, 1e-3, 0.0021, 0.1]) {
      const b = base.clone().multiply(new Quaternion().setFromAxisAngle(new Vector3(0, 1, 0), angle)).toArray();
      const reverse: typeof b = [-b[0], -b[1], -b[2], -b[3]];
      for (const other of [b, reverse]) {
        expect(Math.abs(quatAngle(a, other) - angle)).toBeLessThan(angle < 0.002 ? 2e-15 : 2e-12);
      }
    }
  }
});

/* ---------- The P50 chef of FrankenSim's staff rig ---------- */

// assets/kitchens/staff/staff_rig_manifest.json (fs.kitchen.staff_rig.v1, frankensim b6efa4f152), rig p50, rest
// pose facing +y: capsule id, p0, p1, radius.
const P50: Array<[string, Vec3, Vec3, number]> = [
  ['torso_lower', [0, 0, 0.892], [0, 0, 1.1233], 0.1927],
  ['torso_upper', [0, 0, 1.1233], [0, 0, 1.406], 0.205],
  ['head_neck', [0, 0, 1.436], [0, 0, 1.635], 0.098],
  ['upper_arm_L', [-0.18592, 0, 1.406], [-0.326244, 0, 1.09083], 0.052],
  ['upper_arm_R', [0.18592, 0, 1.406], [0.326244, 0, 1.09083], 0.052],
  ['forearm_L', [-0.326244, 0, 1.09083], [-0.420518, 0.017958, 0.844888], 0.044],
  ['forearm_R', [0.326244, 0, 1.09083], [0.420518, 0.017958, 0.844888], 0.044],
  ['hand_L', [-0.420518, 0.017958, 0.844888], [-0.486939, 0.030611, 0.671613], 0.04],
  ['hand_R', [0.420518, 0.017958, 0.844888], [0.486939, 0.030611, 0.671613], 0.04],
  ['thigh_L', [-0.09632, 0, 0.892], [-0.09632, 0, 0.49], 0.082],
  ['thigh_R', [0.09632, 0, 0.892], [0.09632, 0, 0.49], 0.082],
  ['shin_L', [-0.09632, 0, 0.49], [-0.09632, 0, 0.076], 0.056],
  ['shin_R', [0.09632, 0, 0.49], [0.09632, 0, 0.076], 0.056],
  ['foot_L', [-0.09632, -0.06072, 0.038], [-0.09632, 0.1932, 0.038], 0.052],
  ['foot_R', [0.09632, -0.06072, 0.038], [0.09632, 0.1932, 0.038], 0.052],
];
/** Rotate p about the rest-frame x axis through pivot by angle a. */
function pitchAbout(p: Vec3, pivot: Vec3, a: number): Vec3 {
  const y = p[1] - pivot[1], z = p[2] - pivot[2];
  return [p[0], pivot[1] + y * Math.cos(a) - z * Math.sin(a), pivot[2] + y * Math.sin(a) + z * Math.cos(a)];
}
/** Posed chef capsules: heading yaw (from +x), arms and legs swung by `swing` radians, every capsule rigid. */
function chefVolumes(id: string, x: number, y: number, yaw: number, swing = 0, edit?: (cap: string, p: Vec3) => Vec3): StaffVolume[] {
  const turn = yaw - Math.PI / 2, c = Math.cos(turn), s = Math.sin(turn);
  const place = (p: Vec3): Vec3 => [x + c * p[0] - s * p[1], y + s * p[0] + c * p[1], p[2]];
  return P50.map(([capsule_id, p0, p1, radius_m]) => {
    const side = capsule_id.endsWith('_L') ? 1 : -1;
    const pose = (p: Vec3): Vec3 => {
      let q = p;
      if (/arm|hand/.test(capsule_id)) q = pitchAbout(q, [side * -0.18592, 0, 1.406], side * swing);
      if (/thigh|shin|foot/.test(capsule_id)) q = pitchAbout(q, [side * -0.09632, 0, 0.892], -side * swing * 0.6);
      return place(edit ? edit(capsule_id, q) : q);
    };
    return {id: `${id}/${capsule_id}`, staff_id: id, capsule_id, p0: pose(p0), p1: pose(p1), radius_m};
  });
}
function staffStep(id: string, from: [number, number, number, number], to: [number, number, number, number], load?: [CarriedLoad, CarriedLoad]) {
  return staffProposal({
    staff_id: id,
    from: {x: from[0], y: from[1], yaw: from[2]},
    to: {x: to[0], y: to[1], yaw: to[2]},
    volumes_from: chefVolumes(id, from[0], from[1], from[2], from[3]),
    volumes_to: chefVolumes(id, to[0], to[1], to[2], to[3]),
    carried_from: load?.[0],
    carried_to: load?.[1],
  });
}
function capsuleShape(v: StaffVolume): SolidShape {
  return {kind: 'capsule', a: v.p0, b: v.p1, r: v.radius_m};
}
/** Smallest surface gap between two posed agents' world solids. */
function minGap(a: SolidShape[], b: SolidShape[]) {
  let m = Infinity;
  for (const x of a) for (const y of b) m = Math.min(m, solidGap(x, null, y, null).gap);
  return m;
}
/** World solids of an agent from its accepted link poses. */
function worldShapes(links: Record<string, RigidPose>, local: Record<string, SolidShape[]>) {
  const out: SolidShape[] = [];
  for (const [id, pose] of Object.entries(links)) for (const s of local[id] ?? []) out.push(placeShape(s, pose));
  return out;
}
function placeShape(s: SolidShape, pose: RigidPose): SolidShape {
  if (s.kind === 'capsule') return {...s, a: transformPoint(pose, s.a), b: transformPoint(pose, s.b)};
  if (s.kind === 'sphere') return {...s, c: transformPoint(pose, s.c)};
  if (s.kind === 'hull') return {...s, points: s.points.map((p) => transformPoint(pose, p))};
  const q = new Quaternion(...pose.q).multiply(new Quaternion(...(s.q ?? [0, 0, 0, 1])));
  return {...s, c: transformPoint(pose, s.c), q: [q.x, q.y, q.z, q.w]} as SolidShape;
}
function staffLocal(vols: StaffVolume[]): Record<string, SolidShape[]> {
  const def = staffAgentDef('x', vols);
  return Object.fromEntries(def.links.map((l) => [l.id, l.shapes]));
}

/* ---------- Solver against closed forms ---------- */

test('GJK gaps match closed-form distances for capsules, spheres against boxes, and triangles', () => {
  const rnd = mulberry32(17);
  const v = (scale = 1): Vec3 => [(rnd() - 0.5) * scale, (rnd() - 0.5) * scale, (rnd() - 0.5) * scale];
  let capsules = 0;
  for (let i = 0; i < 600; i++) {
    const a0 = v(), a1 = v(), b0 = v(2), b1 = v(2), ra = 0.02 + 0.05 * rnd(), rb = 0.02 + 0.05 * rnd();
    const ref = segmentDistance(a0, a1, b0, b1) - ra - rb;
    if (ref < 1e-3) continue;
    const g = solidGap({kind: 'capsule', a: a0, b: a1, r: ra}, null, {kind: 'capsule', a: b0, b: b1, r: rb}, null);
    expect(Math.abs(g.gap - ref)).toBeLessThan(1e-7);
    // The witness points are a gap apart along the normal.
    expect(Math.abs(dot(sub(g.pa, g.pb), g.n) - g.gap)).toBeLessThan(1e-7);
    capsules++;
  }
  expect(capsules).toBeGreaterThan(200);

  let boxes = 0;
  for (let i = 0; i < 600; i++) {
    const q = randomQuaternion(rnd), c = v(0.5), half: Vec3 = [0.05 + 0.3 * rnd(), 0.05 + 0.3 * rnd(), 0.05 + 0.3 * rnd()];
    const p = v(3), r = 0.01 + 0.1 * rnd();
    const ref = pointBoxDistance(p, c, q, half) - r;
    if (ref < 1e-3) continue;
    const box: SolidShape = {kind: 'box', c: [0, 0, 0], half};
    // The box is posed rather than written in world coordinates, to exercise the pose path as well.
    const g = solidGap({kind: 'sphere', c: p, r}, null, box, {p: c, q: [q.x, q.y, q.z, q.w]});
    expect(Math.abs(g.gap - ref)).toBeLessThan(1e-7);
    boxes++;
  }
  expect(boxes).toBeGreaterThan(300);

  // A triangle against a sphere: the dense barycentric sample is an upper bound within its spacing.
  for (let i = 0; i < 40; i++) {
    const a = v(), b = v(), c = v(), p = v(3);
    const g = solidGap({kind: 'hull', points: [a, b, c]}, null, {kind: 'sphere', c: p, r: 0}, null);
    let sampled = Infinity;
    const n = 160;
    for (let u = 0; u <= n; u++) for (let w = 0; u + w <= n; w++) {
      const x: Vec3 = [0, 1, 2].map((k) => a[k]! + (b[k]! - a[k]!) * (u / n) + (c[k]! - a[k]!) * (w / n)) as Vec3;
      sampled = Math.min(sampled, Math.hypot(...sub(x, p)));
    }
    const spacing = Math.max(Math.hypot(...sub(b, a)), Math.hypot(...sub(c, a))) / n;
    expect(g.gap).toBeLessThanOrEqual(sampled + 1e-9);
    expect(g.gap).toBeGreaterThan(sampled - spacing);
  }
});

test('a fast solid stops at a thin wall that an end-pose check jumps over, then slides along it', () => {
  const world = new SpatialContactWorld();
  const wall: SolidShape = {kind: 'box', c: [1, 0, 0.5], half: [0.01, 3, 0.5]};
  world.addFixture('wall', [{shape: wall}]);
  const ball: SolidShape = {kind: 'sphere', c: [0, 0, 0.3], r: 0.05};
  world.registerAgent({id: 'ball', kind: 'robot', links: [{id: 'base', shapes: [ball]}]});
  const from = planarPose(0, 0, 0), to = planarPose(3, 0, 0);
  // Both end poses are clear: the wall lies wholly between them.
  expect(solidGap(ball, from, wall, null).gap).toBeGreaterThan(0.5);
  expect(solidGap(ball, to, wall, null).gap).toBeGreaterThan(1.5);
  world.setAgentPose('ball', from);
  const straight = world.resolve([{id: 'ball', root: {from, to}, links: {base: {from, to}}}]).agents.get('ball')!;
  expect(straight.root.p[0]).toBeLessThan(1 - 0.01 - 0.05);
  const gap = solidGap(ball, straight.links.base!, wall, null).gap;
  expect(gap).toBeGreaterThanOrEqual(world.floor - 1e-6);
  expect(gap).toBeLessThan(world.skin + 1e-3);
  expect(straight.contacts[0]?.b.fixture).toBe('wall');
  expect(straight.contacts[0]?.normal[0]).toBeCloseTo(-1, 6);

  // Heading into the wall at an angle, the remaining motion slides along it.
  world.setAgentPose('ball', from);
  const angled = world.resolve([{id: 'ball', root: {from, to: planarPose(3, 2, 0)}, links: {base: {from, to: planarPose(3, 2, 0)}}}]).agents.get('ball')!;
  expect(angled.slid).toBe(true);
  expect(angled.root.p[0]).toBeLessThan(1 - 0.01 - 0.05);
  expect(angled.root.p[1]).toBeGreaterThan(1.99);
  expect(solidGap(ball, angled.links.base!, wall, null).gap).toBeGreaterThanOrEqual(world.floor - 1e-6);
});

test('the fixture broad phase includes the configured clearance on a purely translating link', () => {
  const world = new SpatialContactWorld({skin_m: 0.08, floor_m: 0.04, slideIterations: 0});
  const rail: SolidShape = {kind: 'box', c: [1, 0, 1.5], half: [0.01, 0.2, 0.02]};
  const finger: SolidShape = {kind: 'sphere', c: [0, 0, 1.5], r: 0.02};
  world.addFixture('shelf-rail', [{shape: rail}]);
  world.registerAgent({id: 'arm', kind: 'robot', links: [{id: 'finger', shapes: [finger]}]});
  const from = planarPose(0.4, 0, 0), to = planarPose(0.95, 0, 0);
  expect(solidGap(finger, to, rail, null).gap).toBeCloseTo(0.02, 6);
  world.setAgentPose('arm', from);
  const accepted = world.resolve([{id: 'arm', root: {from, to}, links: {finger: {from, to}}}]).agents.get('arm')!;
  expect(accepted.contacts[0]?.b.fixture).toBe('shelf-rail');
  expect(solidGap(finger, accepted.links.finger!, rail, null).gap).toBeGreaterThanOrEqual(world.floor - 1e-7);
});

test('instanced shelf rails stop airborne objects and preserve the opening between the rails', () => {
  const model = new Group(), rack = new Group();
  rack.name = 'shelf';
  rack.position.set(2, 0, -3);
  model.add(rack);
  const rails = new InstancedMesh(new BoxGeometry(0.08, 0.1, 0.05), undefined, 3);
  for (const [i, x] of [-0.3, 0.3, 0].entries()) {
    rails.setMatrixAt(i, new Matrix4().makeScale(1, 2, 1).setPosition(x, 1.55, 0));
  }
  rails.count = 2;
  rack.add(rails);
  const world = new SpatialContactWorld();
  world.addFixturesFromGltf(model);
  expect(world.fixtureSolids('shelf')).toHaveLength(2);
  expect(shapesFromObject(rack, 'three')).toHaveLength(2);
  const ball: SolidShape = {kind: 'sphere', c: [0, 0, 1.62], r: 0.01};
  for (const [i, x] of [1.7, 2.3, 2].entries()) {
    const id = 'ball-' + i, from = planarPose(x, 2.6, 0), to = planarPose(x, 3.4, 0);
    world.registerAgent({id, kind: 'vessel', links: [{id: 'body', shapes: [ball]}]});
    world.setAgentPose(id, from);
    const result = world.resolve([{id, root: {from, to}, links: {body: {from, to}}}]).agents.get(id)!;
    if (i < 2) expect(result.contacts[0]?.b.fixture).toBe('shelf');
    else expect(result.fraction).toBe(1);
    world.removeAgent(id);
  }
});

test('setting a pan down repeatedly releases its old fixture cells and reports the live solids', () => {
  const world = new SpatialContactWorld();
  const rail: SolidShape = {kind: 'box', c: [0, 0, 1], half: [0.3, 0.05, 0.04]};
  world.addFixture('fixed rail', [{shape: rail}]);
  world.registerAgent(vesselAgentDef('pan', [0, 0, 0], [{kind: 'sphere', c: [0, 0, 0], r: 0.10}]));
  world.registerAgent(vesselAgentDef('probe', [0, 0, 0], [{kind: 'sphere', c: [0, 0, 0], r: 0.02}]));
  const cross = (x: number) => {
    const motion = {from: planarPose(x, -0.3, 0, 1), to: planarPose(x, 0.3, 0, 1)};
    world.setAgentPose('probe', motion.from);
    return world.resolve([{id: 'probe', root: motion, links: {body: motion}}]);
  };
  for (let i = 0; i < 80; i++) {
    const x = i % 2 === 0 ? 2 : 3;
    world.detachVessel('pan', planarPose(x, 0, 0, 1));
    const occupied = cross(x);
    expect(occupied.contacts[0]?.b.fixture).toBe('vessel:pan');
    expect(occupied.stats.staticSolids).toBe(2);
    expect(cross(5 - x).contacts).toHaveLength(0);
  }
  world.removeAgent('pan');
  expect(world.staticSolidCount).toBe(1);
  expect(cross(0).contacts[0]?.b.fixture).toBe('fixed rail');
});

test('both quaternion signs stop a rotating tool tip at the same midair obstacle', () => {
  const tip: SolidShape = {kind: 'sphere', c: [1, 0, 0], r: 0.005};
  const obstacle: SolidShape = {kind: 'sphere', c: [Math.cos(0.10), Math.sin(0.10), 1.4], r: 0.005};
  const turn = (sign: number, halfTurn = false) => {
    const world = new SpatialContactWorld({slideIterations: 0});
    world.addFixture('rack corner', [{shape: obstacle}]);
    world.registerAgent(vesselAgentDef('tool', [0, 0, 0], [tip]));
    const from = planarPose(0, 0, 0, 1.4), to = planarPose(0, 0, 0.25, 1.4);
    to.q = halfTurn ? [0, 0, sign, 0] : [0, 0, sign * to.q[2], sign * to.q[3]];
    world.setAgentPose('tool', from);
    const motion = {from, to};
    return world.resolve([{id: 'tool', root: motion, links: {body: motion}}]).agents.get('tool')!;
  };
  const positive = turn(1), negative = turn(-1);
  expect(positive.contacts[0]?.b.fixture).toBe('rack corner');
  expect(negative.fraction).toBeCloseTo(positive.fraction, 12);
  expect(negative.contacts[0]?.b.fixture).toBe('rack corner');
  const firstContact = (0.10 - 2 * Math.asin((0.010 + 0.003) / 2)) / 0.25;
  expect(Math.abs(negative.fraction - firstContact)).toBeLessThan(0.001);
  const half = turn(-1, true);
  expect(half.contacts[0]?.b.fixture).toBe('rack corner');
  expect(half.fraction).toBeCloseTo(turn(1, true).fraction, 12);
});

test('a swinging forearm is caught mid-arc by a moving carried tray that end-pose checks miss', () => {
  const world = new SpatialContactWorld();
  const forearm: SolidShape = {kind: 'capsule', a: [0.1, 0, 0], b: [0.6, 0, 0], r: 0.04};
  const torso: SolidShape = {kind: 'capsule', a: [0, 0, -0.25], b: [0, 0, 0.25], r: 0.2};
  const tray: SolidShape = {kind: 'box', c: [0, 0, 0], half: [0.12, 0.08, 0.01]};
  world.registerAgent({id: 'cook', kind: 'human', links: [{id: 'forearm_R', shapes: [forearm]}]});
  world.registerAgent({id: 'runner', kind: 'human', links: [{id: 'torso', shapes: [torso]}]});
  // The forearm swings a quarter turn about the elbow; the tray sits on its arc, carried toward it.
  const armFrom: RigidPose = {p: [0, 0, 1], q: quatFromYaw(0)}, armTo: RigidPose = {p: [0, 0, 1], q: quatFromYaw(Math.PI / 2)};
  const trayAt = (t: number): RigidPose => ({p: [0.2475, 0.2475 - 0.02 * t, 1], q: [0, 0, 0, 1]});
  const torsoAt = (t: number): RigidPose => ({p: [0.25, 0.75 - 0.02 * t, 1], q: [0, 0, 0, 1]});
  world.setAgentPose('cook', armFrom, {forearm_R: armFrom});
  world.setAgentPose('runner', torsoAt(0), {torso: torsoAt(0)});
  expect(solidGap(forearm, armFrom, tray, trayAt(0)).gap).toBeGreaterThan(0.05);
  expect(solidGap(forearm, armTo, tray, trayAt(1)).gap).toBeGreaterThan(0.05);
  let firstTouch = 1;
  for (let k = 0; k <= 20000; k++) {
    const t = k / 20000;
    if (solidGap(forearm, interpolatePose({from: armFrom, to: armTo}, t), tray, trayAt(t)).gap <= world.skin) {
      firstTouch = t;
      break;
    }
  }
  expect(firstTouch).toBeGreaterThan(0.1);
  expect(firstTouch).toBeLessThan(0.9);

  const result = world.resolve([
    {id: 'cook', root: {from: armFrom, to: armTo}, links: {forearm_R: {from: armFrom, to: armTo}}},
    {id: 'runner', root: {from: torsoAt(0), to: torsoAt(1)}, links: {torso: {from: torsoAt(0), to: torsoAt(1)}},
      carried: {'tray-1': {from: trayAt(0), to: trayAt(1), shapes: [tray]}}},
  ]);
  const cook = result.agents.get('cook')!, runner = result.agents.get('runner')!;
  expect(cook.fraction).toBeLessThanOrEqual(firstTouch + 1e-9);
  expect(cook.fraction).toBeGreaterThan(firstTouch - 0.005);
  expect(runner.fraction).toBe(cook.fraction);
  const touch = cook.contacts.find((c) => c.b.agent === 'tray-1');
  assert(touch, 'the forearm must report the tray');
  expect(touch.a.link).toBe('forearm_R');
  // Along the accepted motion the pair never closes below the floor gap.
  for (let k = 0; k <= 400; k++) {
    const t = (k / 400) * cook.fraction;
    expect(solidGap(forearm, interpolatePose({from: armFrom, to: armTo}, t), tray, trayAt(t)).gap).toBeGreaterThanOrEqual(world.floor - 1e-6);
  }
  expect(solidGap(forearm, cook.links.forearm_R!, tray, runner.carried['tray-1']!).gap).toBeGreaterThanOrEqual(world.floor - 1e-6);
});

test('a low robot passes under a carried tray at a disjoint height; the same tray lowered stops it', () => {
  const spec = ARCHETYPE_CATALOG['diff-drive'];
  assert(spec);
  const trayHalf: Vec3 = [0.25, 0.18, 0.012];
  for (const [trayZ, passes] of [[0.9, true], [0.25, false]] as const) {
    const world = new SpatialContactWorld();
    const bot = robotEnvelopeAgent('bot', spec);
    world.registerAgent(bot);
    const chef = chefVolumes('chef-line', 0, 0.85, -Math.PI / 2);
    world.registerAgent(staffAgentDef('chef-line', chef));
    const load: CarriedLoad = {id: 'tray', center: [0, 0.45, trayZ], half_m: trayHalf, yaw: 0};
    // In plan the robot's path crosses the tray.
    expect(Math.abs(0.3 - 0.45)).toBeLessThan(spec.hull_half_wid_m + trayHalf[1]);
    let pose = planarPose(-1.5, 0.3, 0);
    world.setAgentPose('bot', pose);
    const contacts: string[] = [];
    for (let step = 0; step < 30; step++) {
      const next = planarPose(pose.p[0] + 0.1, 0.3, 0);
      const r = world.resolve([
        {id: 'bot', root: {from: pose, to: next}, links: {base: {from: pose, to: next}}},
        staffStep('chef-line', [0, 0.85, -Math.PI / 2, 0], [0, 0.85, -Math.PI / 2, 0], [load, load]),
      ]);
      const a = r.agents.get('bot')!;
      for (const c of a.contacts) contacts.push(`${c.b.agent ?? c.b.fixture}`);
      pose = a.root;
    }
    const trayBox: SolidShape = {kind: 'box', c: [0, 0.45, trayZ], half: trayHalf};
    const botBox = placeShape(bot.links[0]!.shapes[0]!, pose);
    if (passes) {
      expect(pose.p[0]).toBeCloseTo(1.5, 9);
      expect(contacts).toEqual([]);
    } else {
      expect(pose.p[0]).toBeLessThan(-trayHalf[0] - spec.hull_half_len_m);
      expect(contacts).toContain('tray');
      expect(solidGap(botBox, null, trayBox, null).gap).toBeGreaterThanOrEqual(world.floor - 1e-6);
    }
    // The chef stood clear of the robot either way.
    expect(minGap([botBox], chef.map(capsuleShape))).toBeGreaterThan(0.01);
  }
});

test('two chefs walking head-on stop together at first touch and stay apart', () => {
  const world = new SpatialContactWorld();
  const a0 = chefVolumes('chef-prep', 0, 0, 0), b0 = chefVolumes('chef-line', 1.4, 0, Math.PI);
  world.registerAgent(staffAgentDef('chef-prep', a0));
  world.registerAgent(staffAgentDef('chef-line', b0));
  let a: [number, number, number, number] = [0, 0, 0, 0], b: [number, number, number, number] = [1.4, 0, Math.PI, 0];
  const local = staffLocal(a0);
  for (let step = 0; step < 6; step++) {
    const swing = 0.3 * Math.sin(step);
    const r = world.resolve([
      staffStep('chef-prep', a, [a[0] + 0.4, 0, 0, swing]),
      staffStep('chef-line', b, [b[0] - 0.4, 0, Math.PI, -swing]),
    ]);
    const ra = r.agents.get('chef-prep')!, rb = r.agents.get('chef-line')!;
    // Mirror images reach first touch at the same instant.
    expect(Math.abs(ra.fraction - rb.fraction)).toBeLessThan(1e-9);
    expect(minGap(worldShapes(ra.links, local), worldShapes(rb.links, local))).toBeGreaterThanOrEqual(world.floor - 1e-6);
    const f = ra.fraction;
    a = [ra.root.p[0], ra.root.p[1], 0, a[3] + (swing - a[3]) * f];
    b = [rb.root.p[0], rb.root.p[1], Math.PI, b[3] + (-swing - b[3]) * f];
  }
  // They met in the middle and stopped there.
  expect(a[0]).toBeGreaterThan(0.25);
  expect(b[0] - a[0]).toBeLessThan(0.8);
});

test('seeded crowd: no pair ever closes below the floor gap along the accepted motion', () => {
  const rnd = mulberry32(4242);
  const world = new SpatialContactWorld({slideIterations: 1});
  const starts = Array.from({length: 6}, (_, i): [number, number] => [0.6 + (i % 3) * 2.2, 0.6 + Math.floor(i / 3) * 4.2]);
  // Random posts (none within a metre of a start), a table on legs with its knee space open, and a non-convex fence of
  // two triangles.
  const statics: SolidShape[] = [];
  while (statics.length < 10) {
    const c: Vec3 = [rnd() * 6, rnd() * 6, 0.4];
    const half: Vec3 = [0.1 + 0.3 * rnd(), 0.1 + 0.3 * rnd(), 0.4];
    const yaw = rnd() * 3;
    if (starts.some(([x, y]) => Math.hypot(c[0] - x, c[1] - y) < 1.0 + Math.hypot(half[0], half[1]))) continue;
    statics.push({kind: 'box', c, q: quatFromYaw(yaw), half});
  }
  statics.push({kind: 'box', c: [3, 3, 0.9], half: [0.6, 0.4, 0.02]});
  for (const [x, y] of [[2.45, 2.65], [3.55, 2.65], [2.45, 3.35], [3.55, 3.35]] as const) statics.push({kind: 'box', c: [x, y, 0.44], half: [0.03, 0.03, 0.44]});
  statics.push({kind: 'hull', points: [[0.5, 6.1, 0], [1.5, 6.2, 0], [1.0, 6.15, 1.2]]}, {kind: 'hull', points: [[1.5, 6.2, 0], [2.4, 5.8, 0], [2.0, 6.0, 1.1]]});
  statics.forEach((shape, i) => world.addFixture(`s${i}`, [{shape}]));

  // Agents: tall cylinders and low boxes, each with an arm that swings about a shoulder at 1 m.
  const shoulderOf = (root: RigidPose) => transformPoint(root, [0, 0.25, 1.0]);
  const agents = starts.map(([x, y], i) => {
    const base: SolidShape = i % 2 ? {kind: 'box', c: [0, 0, 0.3], half: [0.25, 0.18, 0.3]} : {kind: 'capsule', a: [0, 0, 0.25], b: [0, 0, 1.4], r: 0.2};
    const arm: SolidShape = {kind: 'capsule', a: [0, 0, 0], b: [0.45, 0, 0], r: 0.04};
    const id = `a${i}`;
    world.registerAgent({id, kind: i % 2 ? 'robot' : 'human', links: [{id: 'base', shapes: [base]}, {id: 'arm', shapes: [arm]}]});
    const yaw = rnd() * 6;
    const root = planarPose(x, y, yaw);
    const links = {base: root, arm: {p: shoulderOf(root), q: quatFromYaw(yaw)}};
    world.setAgentPose(id, root, links);
    return {id, base, arm, yaw, links};
  });
  type Links = {base: RigidPose; arm: RigidPose};
  const worldOf = (g: (typeof agents)[number], links: Links) => [placeShape(g.base, links.base), placeShape(g.arm, links.arm)];
  let worst = Infinity;
  const check = (shapesAt: (k: number) => SolidShape[][], dynamic: boolean, samples = 48) => {
    for (let k = 0; k <= samples; k++) {
      const placed = shapesAt(k / samples);
      for (let i = 0; i < placed.length; i++) {
        for (const s of placed[i]!) for (const fixed of statics) worst = Math.min(worst, solidGap(s, null, fixed, null).gap);
        if (dynamic) for (let j = i + 1; j < placed.length; j++) worst = Math.min(worst, minGap(placed[i]!, placed[j]!));
      }
    }
  };
  // Every agent starts clear of everything.
  check(() => agents.map((g) => worldOf(g, g.links)), true, 0);
  expect(worst).toBeGreaterThan(0.05);

  let contacts = 0, clipped = 0, slid = 0, travelled = 0;
  for (let step = 0; step < 40; step++) {
    const motions = agents.map((g) => {
      const heading = g.yaw + (rnd() - 0.5), d = 0.05 + 0.3 * rnd(), yaw = g.yaw + (rnd() - 0.5) * 0.8, swing = (rnd() - 0.5) * 1.6;
      const p = g.links.base.p;
      const root = planarPose(p[0] + d * Math.cos(heading), p[1] + d * Math.sin(heading), yaw);
      return {g, from: g.links, to: {base: root, arm: {p: shoulderOf(root), q: quatFromYaw(yaw + swing)}} as Links, yaw};
    });
    const r = world.resolve(motions.map(({g, from, to}): AgentProposal => ({
      id: g.id, root: {from: from.base, to: to.base},
      links: {base: {from: from.base, to: to.base}, arm: {from: from.arm, to: to.arm}},
    })));
    contacts += r.contacts.length;
    const accepted = motions.map(({g, from, to, yaw}) => {
      const a = r.agents.get(g.id)!;
      // Pass 0: every agent on its own proposal until its own first touch, all at once.
      const at = (t: number): Links => {
        const u = Math.min(t, a.fraction);
        return {base: interpolatePose({from: from.base, to: to.base}, u), arm: interpolatePose({from: from.arm, to: to.arm}, u)};
      };
      return {g, a, at, yaw};
    });
    check((t) => accepted.map(({g, at}) => worldOf(g, at(t))), true);
    // The slide pass: each slide's path against the fixtures, and every pair where the slides end.
    const shifted = (a: (typeof accepted)[number], s: number): Links => {
      const end = a.at(1), d = a.a.slide;
      const move = (p: RigidPose): RigidPose => ({p: [p.p[0] + d[0] * s, p.p[1] + d[1] * s, p.p[2] + d[2] * s], q: p.q});
      return {base: move(end.base), arm: move(end.arm)};
    };
    check((s) => accepted.map((x) => worldOf(x.g, shifted(x, s))), false);
    check(() => accepted.map((x) => worldOf(x.g, shifted(x, 1))), true, 0);
    for (const x of accepted) {
      const {g, a} = x;
      // What was reported is what was traced.
      const end = shifted(x, 1);
      for (const k of [0, 1, 2] as const) {
        expect(a.links.base!.p[k]).toBeCloseTo(end.base.p[k], 9);
        expect(a.links.arm!.p[k]).toBeCloseTo(end.arm.p[k], 9);
      }
      if (a.fraction < 1) clipped++;
      if (a.slid) slid++;
      travelled += Math.hypot(a.root.p[0] - g.links.base.p[0], a.root.p[1] - g.links.base.p[1]);
      g.links = {base: a.links.base!, arm: a.links.arm!};
      g.yaw = 2 * Math.atan2(a.root.q[2], a.root.q[3]);
    }
  }
  // The crowd met often, and still got around.
  expect(contacts).toBeGreaterThan(30);
  expect(clipped).toBeGreaterThan(20);
  expect(slid).toBeGreaterThan(5);
  expect(travelled).toBeGreaterThan(20);
  // Nothing came closer than the floor gap, less the advancement tolerance.
  expect(worst).toBeGreaterThan(world.floor - 2e-4);
});

test('staff capsules stay rigid, and a zero fraction leaves every joint where it was', () => {
  const from = chefVolumes('chef-prep', 2, 2, 0);
  // A capsule that stretches is a rig error, not a motion.
  expect(() => staffProposal({
    staff_id: 'chef-prep', from: {x: 2, y: 2, yaw: 0}, to: {x: 2, y: 2, yaw: 0}, volumes_from: from,
    volumes_to: from.map((v) => (v.capsule_id === 'forearm_R' ? {...v, p1: [v.p1[0], v.p1[1], v.p1[2] - 0.05]} : v)),
  })).toThrow(/changes length/);
  // Raise both forearms and hands 10 cm under a shelf that already rests 1 mm above the right hand: closer than two
  // floor gaps, so the pair holds where it is.
  const raise = (cap: string, p: Vec3): Vec3 => (/forearm|hand/.test(cap) ? [p[0], p[1], p[2] + 0.1] : p);
  const to = chefVolumes('chef-prep', 2, 2, 0, 0, raise);
  const hand = from.find((v) => v.capsule_id === 'hand_R')!;
  const top = Math.max(hand.p0[2], hand.p1[2]) + hand.radius_m;
  const world = new SpatialContactWorld();
  expect(0.001).toBeLessThan(2 * world.floor);
  world.addFixture('shelf', [{shape: {kind: 'box', c: [(hand.p0[0] + hand.p1[0]) / 2, (hand.p0[1] + hand.p1[1]) / 2, top + 0.001 + 0.01], half: [0.06, 0.06, 0.01]}}]);
  world.registerAgent(staffAgentDef('chef-prep', from));
  const p = staffProposal({staff_id: 'chef-prep', from: {x: 2, y: 2, yaw: 0}, to: {x: 2, y: 2, yaw: 0}, volumes_from: from, volumes_to: to});
  const r = world.resolve([p]).agents.get('chef-prep')!;
  expect(r.fraction).toBe(0);
  for (const v of from) {
    const pose = r.links[v.capsule_id]!;
    const length = Math.hypot(...sub(v.p1, v.p0));
    const a = transformPoint(pose, [0, 0, -length / 2]), b = transformPoint(pose, [0, 0, length / 2]);
    for (let k = 0; k < 3; k++) {
      expect(a[k]).toBeCloseTo(v.p0[k]!, 9);
      expect(b[k]).toBeCloseTo(v.p1[k]!, 9);
    }
  }
  // With the shelf gone the same proposal executes whole, and the capsules keep their lengths.
  const free = new SpatialContactWorld();
  free.registerAgent(staffAgentDef('chef-prep', from));
  const whole = free.resolve([p]).agents.get('chef-prep')!;
  expect(whole.fraction).toBe(1);
  const raised = to.find((v) => v.capsule_id === 'hand_R')!;
  const endTop = transformPoint(whole.links.hand_R!, [0, 0, Math.hypot(...sub(raised.p1, raised.p0)) / 2]);
  for (let k = 0; k < 3; k++) expect(endTop[k]).toBeCloseTo(raised.p1[k]!, 9);
});

/* ---------- Resting contact ---------- */

test('a load resting on a shelf lets its carrier work, slide it and turn it, and still refuses any approach', () => {
  // A shelf top at z = 1.0 and a sheet pan resting on it 0.3 nm clear, carried by a two-link robot standing beside it.
  const shelf: SolidShape = {kind: 'box', c: [0, 0, 0.98], half: [0.6, 0.4, 0.02]};
  const panHalf: Vec3 = [0.25, 0.17, 0.02];
  const pan: SolidShape = {kind: 'box', c: [0, 0, 0], half: panHalf};
  const rest = 1.0 + panHalf[2] + 3e-10;
  const torso: SolidShape = {kind: 'capsule', a: [0, 0, 0.3], b: [0, 0, 1.5], r: 0.2};
  const arm: SolidShape = {kind: 'capsule', a: [0, 0, 0], b: [0.4, 0, 0], r: 0.04};
  const base = planarPose(-0.9, 0, 0);
  const shoulder: RigidPose = {p: [-0.9, 0.25, 1.3], q: [0, 0, 0, 1]};
  const panAt = (x: number, y: number, z: number, yaw = 0, tilt = 0): RigidPose => {
    // Tilt about the pan's own y axis, after its yaw.
    const q = new Quaternion().setFromEuler(new Euler(0, tilt, yaw, 'ZYX'));
    return {p: [x, y, z], q: [q.x, q.y, q.z, q.w]};
  };
  const step = (panFrom: RigidPose, panTo: RigidPose, armTurn = 0) => {
    const world = new SpatialContactWorld();
    world.addFixture('shelf', [{shape: shelf}]);
    world.registerAgent({id: 'carrier', kind: 'robot', planar: false, links: [{id: 'torso', shapes: [torso]}, {id: 'arm', shapes: [arm]}]});
    world.setAgentPose('carrier', base, {torso: base, arm: shoulder});
    const armTo: RigidPose = {p: shoulder.p, q: quatFromYaw(armTurn)};
    const r = world.resolve([{
      id: 'carrier', root: {from: base, to: base},
      links: {torso: {from: base, to: base}, arm: {from: shoulder, to: armTo}},
      carried: {pan: {from: panFrom, to: panTo, shapes: [pan]}},
    }]).agents.get('carrier')!;
    // Along the accepted motion the pan never comes closer to the shelf than it started, less 10 µm.
    let closest = Infinity;
    for (let k = 0; k <= 200; k++) {
      const u = (k / 200) * r.fraction;
      closest = Math.min(closest, solidGap(pan, interpolatePose({from: panFrom, to: panTo}, u), shelf, null).gap);
    }
    return {r, closest};
  };
  const still = panAt(0, 0, rest);
  // The arm swings while the pan stays put on the shelf.
  const working = step(still, still, 0.6);
  expect(working.r.fraction).toBe(1);
  // The pan slides 10 cm along the shelf, turns 30 degrees about the vertical, or both.
  expect(step(still, panAt(0.1, 0.05, rest)).r.fraction).toBe(1);
  expect(step(still, panAt(0, 0, rest, Math.PI / 6)).r.fraction).toBe(1);
  expect(step(still, panAt(0.1, 0, rest, Math.PI / 6), 0.3).r.fraction).toBe(1);
  // It lifts straight up.
  expect(step(still, panAt(0, 0, rest + 0.05)).r.fraction).toBe(1);
  // Lifting while it tilts: the low edge, 0.25 m out, rises 5 mm and comes down 4.4 mm, so it clears.
  expect(step(still, panAt(0, 0, rest + 0.005, 0, 0.0175)).r.fraction).toBe(1);
  // Approaches are refused at once: pressed down 2.44 mm, or tilted so an edge drops 4.4 mm while the centre
  // rises 2 mm.
  for (const to of [panAt(0, 0, rest - 0.00244), panAt(0, 0, rest + 0.002, 0, 0.0175), panAt(0.1, 0, rest - 0.001)]) {
    const blocked = step(still, to, 0.6);
    expect(blocked.r.fraction).toBeLessThan(0.01);
    expect(blocked.closest).toBeGreaterThan(3e-10 - 1e-5 - 1e-9);
    expect(blocked.r.contacts[0]?.b).toEqual({fixture: 'shelf', shape: 0});
    expect(blocked.r.contacts[0]?.normal[2]).toBeGreaterThan(0.999);
  }
  for (const to of [still, panAt(0.1, 0.05, rest), panAt(0, 0, rest, Math.PI / 6), panAt(0, 0, rest + 0.005, 0, 0.0175)]) {
    expect(step(still, to).closest).toBeGreaterThan(3e-10 - 1e-5 - 1e-9);
  }
});

test('overlapping solids report their exact penetration, and one that starts inside may leave but not go deeper', () => {
  const rnd = mulberry32(7);
  // Exact depth and direction against closed forms: a ball whose centre is inside a turned box (the shallowest face),
  // and two overlapping axis-aligned boxes (the smallest overlap along an axis).
  for (let i = 0; i < 200; i++) {
    const q = randomQuaternion(rnd), half: Vec3 = [0.1 + 0.3 * rnd(), 0.1 + 0.3 * rnd(), 0.1 + 0.3 * rnd()];
    const local: Vec3 = [(rnd() - 0.5) * 1.8 * half[0], (rnd() - 0.5) * 1.8 * half[1], (rnd() - 0.5) * 1.8 * half[2]];
    const faces = [0, 1, 2].map((k) => half[k]! - Math.abs(local[k]!));
    const k = faces.indexOf(Math.min(...faces));
    if ([0, 1, 2].some((j) => j !== k && faces[j]! - faces[k]! < 1e-3)) continue;
    const c = new Vector3(...local).applyQuaternion(q);
    const r = 0.02 + 0.05 * rnd();
    const g = solidGap({kind: 'sphere', c: [c.x, c.y, c.z], r}, null, {kind: 'box', c: [0, 0, 0], q: [q.x, q.y, q.z, q.w], half}, null);
    expect(g.coresOverlap).toBe(true);
    expect(g.gap).toBeCloseTo(-(faces[k]! + r), 7);
    // The normal (from the box toward the ball) is the shallowest face's outward normal.
    const axis = [0, 0, 0] as Vec3;
    axis[k] = Math.sign(local[k]!);
    const out = new Vector3(...axis).applyQuaternion(q);
    expect(g.n[0] * out.x + g.n[1] * out.y + g.n[2] * out.z).toBeGreaterThan(1 - 1e-7);
  }
  for (let i = 0; i < 200; i++) {
    const ha: Vec3 = [0.1 + 0.2 * rnd(), 0.1 + 0.2 * rnd(), 0.1 + 0.2 * rnd()], hb: Vec3 = [0.1 + 0.2 * rnd(), 0.1 + 0.2 * rnd(), 0.1 + 0.2 * rnd()];
    const off: Vec3 = [0, 1, 2].map((j) => (rnd() - 0.5) * 1.6 * (ha[j]! + hb[j]!)) as Vec3;
    const overlap = [0, 1, 2].map((j) => ha[j]! + hb[j]! - Math.abs(off[j]!));
    const sorted = [...overlap].sort((x, y) => x - y);
    if (sorted[1]! - sorted[0]! < 1e-3) continue;
    const g = solidGap({kind: 'box', c: off, half: ha}, null, {kind: 'box', c: [0, 0, 0], half: hb}, null);
    expect(g.gap).toBeCloseTo(-sorted[0]!, 7);
  }

  // A foot (the P50 foot capsule) whose core starts 5 cm inside a toe-kick box.
  const world = new SpatialContactWorld();
  const kick: SolidShape = {kind: 'box', c: [0.65, 0, 0.1], half: [0.35, 0.5, 0.1]};
  world.addFixture('kick', [{shape: kick}]);
  const foot: SolidShape = {kind: 'capsule', a: [-0.127, 0, 0], b: [0.127, 0, 0], r: 0.052};
  world.registerAgent({id: 'chef', kind: 'human', planar: false, links: [{id: 'foot_R', shapes: [foot]}]});
  const start: RigidPose = {p: [0.223, 0, 0.1], q: [0, 0, 0, 1]};
  const move = (d: Vec3) => {
    const to: RigidPose = {p: [start.p[0] + d[0], start.p[1] + d[1], start.p[2] + d[2]], q: [0, 0, 0, 1]};
    world.setAgentPose('chef', start);
    const r = world.resolve([{id: 'chef', root: {from: start, to}, links: {foot_R: {from: start, to}}}]).agents.get('chef')!;
    let deepest = Infinity;
    for (let k = 0; k <= 100; k++) deepest = Math.min(deepest, solidGap(foot, interpolatePose({from: start, to}, (k / 100) * r.fraction), kick, null).gap);
    return {r, deepest};
  };
  const startGap = solidGap(foot, start, kick, null);
  expect(startGap.coresOverlap).toBe(true);
  expect(startGap.gap).toBeCloseTo(-(0.05 + 0.052), 9);
  expect(startGap.n[0]).toBeCloseTo(-1, 9);
  // Further in: refused at once, reported as a penetration along -x.
  const deeper = move([0.1, 0, 0]);
  expect(deeper.r.fraction).toBe(0);
  const hit = deeper.r.contacts.find((c) => c.b.fixture === 'kick');
  assert(hit, 'the foot must report the toe kick');
  expect(hit.penetrating).toBe(true);
  expect(hit.normal[0]).toBeCloseTo(-1, 9);
  expect(deeper.deepest).toBeGreaterThan(startGap.gap - 1e-5 - 1e-9);
  // Out, or along the face it entered by: free, never deeper than it started.
  for (const d of [[-0.1, 0, 0], [0, 0.1, 0], [-0.05, 0.05, 0.02]] as Vec3[]) {
    const free = move(d);
    expect(free.r.fraction).toBe(1);
    expect(free.deepest).toBeGreaterThan(startGap.gap - 1e-5 - 1e-9);
  }
  // Turning and moving at random from inside: whatever is accepted is never deeper than the start, by the exact
  // depth at 200 points along it.
  let freeCount = 0, heldCount = 0;
  for (let i = 0; i < 150; i++) {
    const axis = new Vector3(rnd() - 0.5, rnd() - 0.5, rnd() - 0.5).normalize();
    const turn = new Quaternion().setFromAxisAngle(axis, (rnd() - 0.5) * 1.2);
    const to: RigidPose = {p: [start.p[0] + (rnd() - 0.6) * 0.16, start.p[1] + (rnd() - 0.5) * 0.16, start.p[2] + (rnd() - 0.5) * 0.06], q: [turn.x, turn.y, turn.z, turn.w]};
    world.setAgentPose('chef', start);
    const r = world.resolve([{id: 'chef', root: {from: start, to}, links: {foot_R: {from: start, to}}}]).agents.get('chef')!;
    for (let k = 0; k <= 200; k++) {
      const g = solidGap(foot, interpolatePose({from: start, to}, (k / 200) * r.fraction), kick, null);
      expect(g.gap).toBeGreaterThan(startGap.gap - 1e-5 - 1e-9);
    }
    if (r.fraction === 1) freeCount++;
    else heldCount++;
  }
  expect(freeCount).toBeGreaterThan(20);
  expect(heldCount).toBeGreaterThan(20);

  // Capsules whose axes cross: the cores meet in a point, so the overlap is the two radii, across both axes.
  const cross = solidGap({kind: 'capsule', a: [-0.2, 0, 0.01], b: [0.2, 0, 0.01], r: 0.03}, null, {kind: 'capsule', a: [0, -0.2, 0.01], b: [0, 0.2, 0.01], r: 0.04}, null);
  expect(cross.coresOverlap).toBe(true);
  expect(cross.gap).toBeCloseTo(-0.07, 9);
  expect(Math.abs(cross.n[2])).toBeCloseTo(1, 9);

  // Two carried boxes already 2 cm into each other: pushing on is held and reported once to each side; drawing
  // apart is free.
  const pair = new SpatialContactWorld();
  const crate: SolidShape = {kind: 'box', c: [0, 0, 0], half: [0.1, 0.1, 0.1]};
  pair.registerAgent({id: 'left', kind: 'robot', planar: false, links: [{id: 'grip', shapes: [crate]}]});
  pair.registerAgent({id: 'right', kind: 'robot', planar: false, links: [{id: 'grip', shapes: [crate]}]});
  const lp: RigidPose = {p: [0, 0, 1], q: [0, 0, 0, 1]}, rp: RigidPose = {p: [0.18, 0, 1], q: [0, 0, 0, 1]};
  const push = (dx: number) => {
    pair.setAgentPose('left', lp);
    pair.setAgentPose('right', rp);
    const to: RigidPose = {p: [lp.p[0] + dx, 0, 1], q: [0, 0, 0, 1]};
    return pair.resolve([
      {id: 'left', root: {from: lp, to}, links: {grip: {from: lp, to}}},
      {id: 'right', root: {from: rp, to: rp}, links: {grip: {from: rp, to: rp}}},
    ]);
  };
  const shoved = push(0.05);
  expect(shoved.agents.get('left')!.fraction).toBe(0);
  for (const [id, other] of [['left', 'right'], ['right', 'left']] as const) {
    const cs = shoved.agents.get(id)!.contacts.filter((c) => c.b.agent === other);
    expect(cs.length).toBe(1);
    expect(cs[0]!.penetrating).toBe(true);
    expect(cs[0]!.gap_m).toBeCloseTo(-0.02, 9);
    expect(cs[0]!.normal[0]).toBeCloseTo(id === 'left' ? -1 : 1, 9);
  }
  expect(push(-0.05).agents.get('left')!.fraction).toBe(1);
});

/* ---------- Resting support ---------- */

test('a carried pan rests on a named fixture only where its own solids are held up within 2 mm', () => {
  const world = new SpatialContactWorld({skin_m: 0.0015});
  // A range top at z = 0.9 with a backsplash rising behind it (front face y = 0.30, top z = 1.15), a counter of the
  // same height beside it, a shelf above it (underside z = 1.29) and a floor.
  world.addFixture('range', [
    {shape: {kind: 'box', c: [0, 0, 0.85], half: [0.4, 0.3, 0.05]}, node: 'top'},
    {shape: {kind: 'box', c: [0, 0.33, 1.0], half: [0.4, 0.03, 0.15]}, node: 'backsplash'},
  ]);
  world.addFixture('counter', [{shape: {kind: 'box', c: [1.2, 0, 0.45], half: [0.4, 0.3, 0.45]}}]);
  world.addFixture('shelf', [{shape: {kind: 'box', c: [0, -0.1, 1.3], half: [0.4, 0.2, 0.01]}}]);
  world.addFixture('floor', [{shape: {kind: 'box', c: [0, 0, -0.05], half: [5, 5, 0.05]}}]);
  // The pan's frame sits at the middle of its base: a 32 x 24 x 5 cm body and a handle along +x.
  const body: SolidShape = {kind: 'box', c: [0, 0, 0.025], half: [0.16, 0.12, 0.025]};
  const handle: SolidShape = {kind: 'box', c: [0.26, 0, 0.04], half: [0.1, 0.015, 0.008]};
  world.registerAgent({id: 'carrier', kind: 'robot', planar: false, links: [{id: 'torso', shapes: [{kind: 'capsule', a: [0, 0, 0.3], b: [0, 0, 1.5], r: 0.2}]}]});
  const base = planarPose(-1.2, 0, 0);
  world.setAgentPose('carrier', base);
  const seat = (x: number, y: number, z: number, pitch = 0): RigidPose => {
    const q = new Quaternion().setFromEuler(new Euler(0, pitch, 0));
    return {p: [x, y, z], q: [q.x, q.y, q.z, q.w]};
  };
  // Set the pan down on the range through the solver, as the workcell does: it stops at the 1.5 mm skin.
  const r = world.resolve([{
    id: 'carrier', root: {from: base, to: base}, links: {torso: {from: base, to: base}},
    carried: {pan: {from: seat(0, 0, 0.95), to: seat(0, 0, 0.88), shapes: [body, handle]}},
  }]).agents.get('carrier')!;
  expect(r.fraction).toBeLessThan(1);
  const accepted = r.carried.pan!;
  const stop = r.contacts.find((c) => c.b.fixture === 'range');
  assert(stop, 'the range must stop the pan');
  const held = world.restingSupport('pan', accepted, 'range');
  assert(held, 'the set-down pan must rest on the range');
  expect(held.a).toEqual({agent: 'pan', link: 'body', shape: 0});
  expect(held.b).toEqual({fixture: 'range', node: 'top', shape: 0});
  expect(held.gap_m).toBeGreaterThanOrEqual(0.0015);
  expect(held.gap_m).toBeLessThan(0.0016);
  expect(held.gap_m).toBeCloseTo(stop.gap_m, 12);
  for (let k = 0; k < 3; k++) {
    expect(held.normal[k]).toBeCloseTo(stop.normal[k]!, 12);
    expect(held.normal[k]).toBeCloseTo([0, 0, 1][k]!, 12);
  }
  expect(held.point[2]).toBeCloseTo(0.9 + held.gap_m / 2, 9);
  // With no pose given, the committed one is used.
  expect(world.restingOn('pan', null, 'range')).toBe(true);

  const top = 0.9;
  const support = (pose: RigidPose, fixture = 'range') => world.restingSupport('pan', pose, fixture);
  // Touching exactly, 0.3 nm clear (the replay's case) or 1.9 mm clear: held, normal straight up.
  for (const clear of [0, 3e-10, 0.0019]) {
    const s = support(seat(0, 0, top + clear));
    assert(s, `clear ${clear}`);
    expect(s.gap_m).toBeCloseTo(clear, 12);
    expect(s.normal[2]).toBeGreaterThan(1 - 1e-12);
  }
  // Floating 2.1 mm or 5 cm up: no support.
  expect(world.restingOn('pan', seat(0, 0, top + 0.0021), 'range')).toBe(false);
  expect(world.restingOn('pan', seat(0, 0, top + 0.05), 'range')).toBe(false);
  // Sunk 1 mm into the top: held (exact depth, normal up); 2.5 mm: no.
  const sunk = support(seat(0, 0, top - 0.001));
  assert(sunk, 'sunk 1 mm');
  expect(sunk.gap_m).toBeCloseTo(-0.001, 12);
  expect(sunk.normal[2]).toBeGreaterThan(1 - 1e-12);
  expect(world.restingOn('pan', seat(0, 0, top - 0.0025), 'range')).toBe(false);
  // Resting on the range is not resting on anything else.
  for (const other of ['counter', 'shelf', 'floor']) expect(world.restingOn('pan', seat(0, 0, top), other)).toBe(false);
  expect(() => world.restingOn('pan', seat(0, 0, top), 'stove')).toThrow(/unknown fixture/);
  // Tilted 4 degrees: the body's bottom edge on the handle side is lowest (11 mm below the base's middle, against
  // 7 mm above for the handle's tip). Within 1 mm of the top that edge holds the pan up, along the top's own normal;
  // 3 mm up it does not.
  const pitch = (4 * Math.PI) / 180;
  const corners = (pose: RigidPose, shapes: SolidShape[]) => shapes.flatMap((s) => {
    const b = s as Extract<SolidShape, {kind: 'box'}>;
    const out: number[] = [];
    for (const sx of [-1, 1]) for (const sy of [-1, 1]) for (const sz of [-1, 1]) {
      out.push(transformPoint(pose, [b.c[0] + sx * b.half[0], b.c[1] + sy * b.half[1], b.c[2] + sz * b.half[2]])[2]);
    }
    return out;
  });
  const lowest = (pose: RigidPose) => Math.min(...corners(pose, [body, handle]));
  const tilted = (above: number) => {
    const p = seat(0, 0, 1, pitch);
    return seat(0, 0, 1 + top + above - lowest(p), pitch);
  };
  expect(Math.min(...corners(tilted(0), [body]))).toBeLessThan(Math.min(...corners(tilted(0), [handle])) - 0.015);
  const tip = support(tilted(0.001));
  assert(tip, 'tilted, its low edge 1 mm up');
  expect(tip.a.shape).toBe(0);
  expect(tip.gap_m).toBeCloseTo(0.001, 12);
  expect(tip.normal[2]).toBeGreaterThan(1 - 1e-12);
  expect(world.restingOn('pan', tilted(0.003), 'range')).toBe(false);
  // Against the backsplash's face, not over the top: touching it, pressed 1 mm into it, or with its base 1 mm below
  // the backsplash's top, the pan has a sideways contact and no support.
  const beside = 0.3 - 0.12;
  for (const pose of [seat(0, beside, 1.0), seat(0, beside + 0.001, 1.0), seat(0, beside, 1.149)]) {
    expect(world.restingOn('pan', pose, 'range')).toBe(false);
  }
  // On top of the backsplash: held by it.
  const onSplash = support(seat(0, 0.33, 1.15 + 0.0005));
  assert(onSplash, 'on the backsplash');
  expect(onSplash.b).toEqual({fixture: 'range', node: 'backsplash', shape: 1});
  // Turned so that only the handle reaches over the backsplash, 0.5 mm above it: the handle is the solid held.
  const byHandle = support({p: [0, 0.07, 1.15 - 0.032 + 0.0005], q: quatFromYaw(Math.PI / 2)});
  assert(byHandle, 'the handle on the backsplash');
  expect(byHandle.a).toEqual({agent: 'pan', link: 'body', shape: 1});
  expect(byHandle.b.node).toBe('backsplash');
  expect(byHandle.gap_m).toBeCloseTo(0.0005, 12);
  // Pressed up under the shelf: touching from below is no support.
  expect(world.restingOn('pan', seat(0, -0.1, 1.29 - 0.05), 'shelf')).toBe(false);
  expect(world.restingOn('pan', seat(0, -0.1, 1.29 - 0.05 - 0.001), 'shelf')).toBe(false);
  // The floor is a fixture like any other once registered (glTF imports leave floor meshes out by default).
  expect(world.restingOn('pan', seat(0.5, 1, 0.0004), 'floor')).toBe(true);
  expect(world.restingOn('pan', seat(0.5, 1, 0.0004), 'range')).toBe(false);
});

/* ---------- Compliant grasp contact ---------- */

test('a gripper pad presses a measured handle bar by at most its give, slips along it, and every other solid collides', () => {
  const world = new SpatialContactWorld({skin_m: 0.0015, slideIterations: 0});
  // A pan set down on the counter: body, a 24 mm handling bar along y at x = -0.2, z = 1.08, and its two brackets.
  const panBody: SolidShape = {kind: 'box', c: [0, 0, 0.05], half: [0.16, 0.12, 0.05]};
  const bar: SolidShape = {kind: 'capsule', a: [-0.2, -0.046, 0.08], b: [-0.2, 0.046, 0.08], r: 0.012};
  const bracket = (y: number): SolidShape => ({kind: 'box', c: [-0.18, y, 0.08], half: [0.02, 0.008, 0.008]});
  world.registerAgent(vesselAgentDef('pan', [0, 0, 0], [panBody, bar, bracket(-0.054), bracket(0.054)]));
  world.detachVessel('pan', {p: [0, 0, 1], q: [0, 0, 0, 1]});
  expect(world.solidsNear('pan', [-0.2, 0, 0.08], 0.0005).map((s) => s.shape)).toEqual([1]);
  // A gripper: two rubber pads (8 mm thick along x) and the jaw that carries them.
  const pad: SolidShape = {kind: 'box', c: [0, 0, 0], half: [0.004, 0.01, 0.01]};
  world.registerAgent({id: 'gripper', kind: 'robot', planar: false, links: [
    {id: 'arm.pad.moving', shapes: [pad]},
    {id: 'arm.jaw', shapes: [{kind: 'box', c: [0, 0, 0], half: [0.01, 0.01, 0.03]}]},
  ]});
  world.allowCompliantContact({agent: 'gripper', link: 'arm.pad.moving'}, {agent: 'pan', shape: 1}, 0.002);
  const base = planarPose(-0.8, 0, 0);
  const barX = -0.2, barZ = 1.08, r = 0.012;
  // The pad closes on the bar from outside the pan (-x): its face sits `press` into the bar's surface (negative: clear).
  const padAt = (press: number, y = 0): RigidPose => ({p: [barX - r - 0.004 + press, y, barZ], q: [0, 0, 0, 1]});
  const jawAway: RigidPose = {p: [barX - 0.3, 0, barZ + 0.2], q: [0, 0, 0, 1]};
  const step = (padFrom: RigidPose, padTo: RigidPose, jawFrom = jawAway, jawTo = jawAway) => {
    world.setAgentPose('gripper', base, {'arm.pad.moving': padFrom, 'arm.jaw': jawFrom});
    const res = world.resolve([{id: 'gripper', root: {from: base, to: base}, links: {
      'arm.pad.moving': {from: padFrom, to: padTo}, 'arm.jaw': {from: jawFrom, to: jawTo},
    }}]).agents.get('gripper')!;
    let deepest = Infinity;
    for (let k = 0; k <= 200; k++) {
      const u = (k / 200) * res.fraction;
      deepest = Math.min(deepest, solidGap(pad, interpolatePose({from: padFrom, to: padTo}, u), bar, {p: [0, 0, 1], q: [0, 0, 0, 1]}).gap);
    }
    return {res, deepest};
  };

  // Closing on the bar, commanded 5 mm in: it stops pressed in by the 2 mm give, reports the stop as compliant, and
  // never went deeper.
  const closing = step(padAt(-0.02), padAt(0.005));
  expect(closing.res.fraction).toBeLessThan(1);
  expect(closing.deepest).toBeGreaterThan(-0.002 - 1e-9);
  const stop = closing.res.contacts[0]!;
  expect(stop).toMatchObject({compliant: true, b: {fixture: 'vessel:pan', node: 'body', shape: 1}});
  expect(stop.gap_m).toBeGreaterThan(-0.002 - 1e-12);
  expect(stop.gap_m).toBeLessThan(-0.002 + 1e-4);
  expect(stop.normal[0]).toBeCloseTo(-1, 9);
  expect(closing.res.touches.length).toBe(1);
  expect(closing.res.touches[0]!.gap_m).toBeCloseTo(stop.gap_m, 9);

  // Pressed 1 mm: accepted whole, nothing blocks, the touch reports the press along the bar's normal.
  const held = step(padAt(-0.02), padAt(0.001));
  expect(held.res.fraction).toBe(1);
  expect(held.res.contacts).toEqual([]);
  expect(held.res.touches).toEqual([expect.objectContaining({
    compliant: true, a: {agent: 'gripper', link: 'arm.pad.moving', shape: 0}, b: {fixture: 'vessel:pan', node: 'body', shape: 1},
  })]);
  expect(held.res.touches[0]!.gap_m).toBeCloseTo(-0.001, 12);
  expect(held.res.touches[0]!.normal[0]).toBeCloseTo(-1, 12);
  // Slipping 3 cm along the bar while pressed, or rolling 0.3 rad about the press normal: free, never deeper.
  const slip = step(padAt(0.001), padAt(0.001, 0.03));
  expect(slip.res.fraction).toBe(1);
  expect(slip.deepest).toBeGreaterThan(-0.001 - 1e-9);
  const rolled: RigidPose = {p: padAt(0.001).p, q: [Math.sin(0.15), 0, 0, Math.cos(0.15)]};
  expect(step(padAt(0.001), rolled).res.fraction).toBe(1);
  // Releasing: free, and once clear by more than the skin it is no longer reported.
  const release = step(padAt(0.001), padAt(-0.02));
  expect(release.res.fraction).toBe(1);
  expect(release.res.touches).toEqual([]);
  // Started 3 mm in, past its give: it may come out, not go further in.
  const past = step(padAt(0.003), padAt(0.004));
  expect(past.res.fraction).toBeLessThan(0.01);
  expect(past.res.contacts[0]).toMatchObject({compliant: true, penetrating: true});
  expect(past.deepest).toBeGreaterThan(-0.003 - 1e-5 - 1e-9);
  expect(step(padAt(0.003), padAt(-0.01)).res.fraction).toBe(1);

  // The pad against the pan's body (not the handle) and the jaw against the bar: ordinary contacts, kept at the skin.
  const intoBody = step({p: [0.2, 0, 1.05], q: [0, 0, 0, 1]}, {p: [0.15, 0, 1.05], q: [0, 0, 0, 1]});
  expect(intoBody.res.fraction).toBeLessThan(1);
  expect(intoBody.res.contacts[0]).toMatchObject({b: {fixture: 'vessel:pan', shape: 0}});
  expect(intoBody.res.contacts[0]!.compliant).toBeUndefined();
  expect(intoBody.res.contacts[0]!.gap_m).toBeGreaterThanOrEqual(0.0015);
  const jawFrom: RigidPose = {p: [barX - 0.05, 0, barZ], q: [0, 0, 0, 1]}, jawTo: RigidPose = {p: [barX, 0, barZ], q: [0, 0, 0, 1]};
  const jaw = step(padAt(-0.05, 0.3), padAt(-0.05, 0.3), jawFrom, jawTo);
  expect(jaw.res.fraction).toBeLessThan(1);
  expect(jaw.res.contacts[0]).toMatchObject({a: {link: 'arm.jaw'}, b: {fixture: 'vessel:pan', shape: 1}});
  expect(jaw.res.contacts[0]!.gap_m).toBeGreaterThanOrEqual(0.0015);
  // The wholesale exemption ServiceContacts uses today lets the jaw pass straight through the bar and the pan.
  const undo = world.allowContact({agent: 'gripper', link: 'arm.jaw'}, {agent: 'pan'});
  const ghost = step(padAt(-0.05, 0.3), padAt(-0.05, 0.3), jawFrom, {p: [0, 0, 1.05], q: [0, 0, 0, 1]});
  expect(ghost.res.fraction).toBe(1);
  expect(solidGap({kind: 'box', c: [0, 0, 0], half: [0.01, 0.01, 0.03]}, {p: [0, 0, 1.05], q: [0, 0, 0, 1]}, panBody, {p: [0, 0, 1], q: [0, 0, 0, 1]}).gap).toBeLessThan(-0.009);
  undo();
});

test('real pads and a mesh-measured handle: the robots name their pad solids, and the quad-arm pad presses the bar by its give', () => {
  // Pads: the solids bodyLinkShapes builds from exactly the parts work_grip measures.
  const same = (link: Link, pick: (p: Link['parts'][number]) => boolean) => {
    const idx = bodyLinkShapeIndices(link, pick);
    const parts = link.parts.filter(pick);
    expect(idx.map((i) => bodyLinkShapes(link)[i])).toEqual(bodyLinkShapes({...link, parts}));
    return idx;
  };
  const optimus = makers.optimus!(false);
  const digits = optimus.links.filter((l) => /\.pip$|\.thumb\.ip$/.test(l.name));
  expect(digits.length).toBe(10);
  for (const link of digits) expect(same(link, (p) => p.m === 'knit')).toEqual([2]);
  for (const side of ['left', 'right']) expect(same(makers.g1!(false).links.find((l) => l.name === `${side}.hand`)!, (p) => p.m === 'rubber')).toEqual([0]);
  const quad = makers['quad-arm']!(false);
  const padLink = quad.links.find((l) => l.name === 'arm.pad.moving')!;
  expect(same(padLink, (p) => p.m === 'rubber')).toEqual([0]);

  // A tray with a 24 mm handling bar as meal_props builds it: a 14-sided cylinder mesh, measured from its grip anchor.
  const tray = new Group();
  const trayBody = new Mesh(new BoxGeometry(0.3, 0.06, 0.2));
  trayBody.position.set(0, 0.03, 0);
  const barMesh = new Mesh(new CylinderGeometry(0.012, 0.012, 0.092, 14));
  barMesh.position.set(-0.174, 0.082, 0);
  barMesh.rotation.x = Math.PI / 2;
  tray.add(trayBody, barMesh);
  const solids = shapesFromObject(tray);
  const world = new SpatialContactWorld({skin_m: 0.0015, slideIterations: 0});
  world.registerAgent(vesselAgentDef('tray', [0, 0, 0], solids));
  const near = world.solidsNear('tray', [-0.174, 0, 0.082], 0.0005);
  expect(near.length).toBe(1);
  const handle = near[0]!.shape;
  const barSolid = solids[handle]!;
  assert(barSolid.kind === 'hull');
  expect(barSolid.points.length).toBe(30);
  const placed: RigidPose = {p: [1, 2, 0.9], q: [0, 0, 0, 1]};
  world.detachVessel('tray', placed);
  // The bar's flat on the far side from the tray, along -x: 0.012 cos(pi/14) from its axis.
  const face = placed.p[0] + Math.min(...barSolid.points.map((p) => p[0]));
  expect(face).toBeCloseTo(1 - 0.174 - 0.012 * Math.cos(Math.PI / 14), 9);

  // The real moving pad, turned square to the world, closes on that flat.
  const padSolid = bodyLinkShapes(padLink)[0]!;
  assert(padSolid.kind === 'box');
  const pq = padSolid.q ?? [0, 0, 0, 1];
  const align = new Quaternion(pq[0], pq[1], pq[2], pq[3]).invert();
  const off = new Vector3(...padSolid.c).applyQuaternion(align);
  const padAt = (press: number, y = 0): RigidPose => ({
    p: [face - padSolid.half[0] + press - off.x, placed.p[1] + y - off.y, placed.p[2] + 0.082 - off.z],
    q: [align.x, align.y, align.z, align.w],
  });
  world.registerAgent({id: 'quad', kind: 'robot', planar: false, links: [{id: padLink.name, shapes: bodyLinkShapes(padLink)}]});
  world.allowCompliantContact({agent: 'quad', link: padLink.name, shape: same(padLink, (p) => p.m === 'rubber')}, {agent: 'tray', shape: handle}, 0.002);
  const base = planarPose(0, 2, 0);
  const step = (from: RigidPose, to: RigidPose) => {
    world.setAgentPose('quad', base, {[padLink.name]: from});
    return world.resolve([{id: 'quad', root: {from: base, to: base}, links: {[padLink.name]: {from, to}}}]).agents.get('quad')!;
  };
  const closing = step(padAt(-0.02), padAt(0.005));
  expect(closing.fraction).toBeLessThan(1);
  expect(closing.contacts[0]).toMatchObject({compliant: true, b: {fixture: 'vessel:tray', shape: handle}});
  expect(closing.contacts[0]!.gap_m).toBeGreaterThan(-0.002 - 1e-12);
  expect(closing.contacts[0]!.gap_m).toBeLessThan(-0.002 + 1e-4);
  const pressed = step(padAt(-0.02), padAt(0.001));
  expect(pressed.fraction).toBe(1);
  expect(pressed.touches.length).toBe(1);
  expect(pressed.touches[0]!.gap_m).toBeCloseTo(-0.001, 9);
  expect(pressed.touches[0]!.normal[0]).toBeCloseTo(-1, 9);
  expect(step(padAt(0.001), padAt(0.001, 0.02)).fraction).toBe(1);
});

test.each(['torso_lower', 'torso_upper'])('a held vessel cannot cross the cook’s %s between frames and can withdraw', link => {
  const world = new SpatialContactWorld(), id = 'chef-line';
  const base = planarPose(0, 0, 0), chest = planarPose(0, 0, 0, 1);
  world.registerAgent(staffAgentDef(id, [{id: link, staff_id: id, capsule_id: link, part: 'torso',
    p0: [0, 0, .9], p1: [0, 0, 1.1], radius_m: .12}]));
  world.setAgentPose(id, base, {[link]: chest});
  const shapes: SolidShape[] = [{kind: 'sphere', c: [0, .4, 0], r: .01}, {kind: 'box', c: [0, 0, 0], half: [.03, .04, .04]}];
  const step = (from: RigidPose, to: RigidPose) => world.resolve([{id, root: {from: base, to: base},
    links: {[link]: {from: chest, to: chest}}, carried: {vessel: {from, to, shapes}}}]).agents.get(id)!;
  const near = planarPose(-.4, 0, 0, 1), far = planarPose(.4, 0, 0, 1);
  const stopped = step(near, far);
  expect(stopped.fraction).toBeGreaterThan(0);
  expect(stopped.fraction).toBeLessThan(.5);
  expect(stopped.contacts[0]).toMatchObject({a: {agent: 'vessel', shape: 1}, b: {agent: id, link}});
  expect(stopped.carried.vessel!.p[0]).toBeLessThanOrEqual(-.15);
  expect(step(stopped.carried.vessel!, near).fraction).toBe(1);
});

test('a carried pan collides with its own carrier except where it is held, when carrier contact is on', () => {
  const run = (carrierContact: boolean) => {
    const world = new SpatialContactWorld({skin_m: 0.0015, slideIterations: 0, carrierContact});
    const torso: SolidShape = {kind: 'box', c: [0, 0, 1.0], half: [0.15, 0.2, 0.3]};
    const pad: SolidShape = {kind: 'box', c: [0, 0, 0], half: [0.004, 0.01, 0.01]};
    world.registerAgent({id: 'carrier', kind: 'robot', planar: false, links: [{id: 'torso', shapes: [torso]}, {id: 'hand', shapes: [pad]}]});
    world.allowCompliantContact({agent: 'carrier', link: 'hand'}, {agent: 'pan', shape: 1}, 0.002);
    const panShapes: SolidShape[] = [
      {kind: 'box', c: [0.2, 0, 0.05], half: [0.16, 0.12, 0.05]},
      {kind: 'capsule', a: [0, -0.046, 0.08], b: [0, 0.046, 0.08], r: 0.012},
    ];
    // Pinch the far side of the bar so that the handle, ahead of the pad, can strike the chest.
    const panAt = (x: number, yaw = 0): RigidPose => ({p: [x, 0, 1.0], q: quatFromYaw(yaw)});
    const handOf = (pan: RigidPose): RigidPose => composePose(pan, {p: [0.012 + 0.004 - 0.001, 0, 0.08], q: [0, 0, 0, 1]});
    const base = planarPose(0, 0, 0);
    const carry = (from: RigidPose, to: RigidPose, rootTo = base) => {
      world.setAgentPose('carrier', base, {torso: base, hand: handOf(from)});
      const torsoTo = composePose(rootTo, {p: [0, 0, 0], q: [0, 0, 0, 1]});
      return world.resolve([{id: 'carrier', root: {from: base, to: rootTo},
        links: {torso: {from: base, to: torsoTo}, hand: {from: handOf(from), to: handOf(to)}},
        carried: {pan: {from, to, shapes: panShapes}}}]).agents.get('carrier')!;
    };
    // Held still, then carried out and back: the pad's press on the bar is reported every step.
    const out = carry(panAt(0.4), panAt(0.5));
    // Swung back toward the torso's front face (x = 0.15): the handle bar, which trails the pan, meets it first.
    const into = carry(panAt(0.5), panAt(0.15));
    // Carrier and load turning together about the torso, held rigidly: nothing between them closes.
    const turning = carry(panAt(0.5), {p: [0, 0.5, 1.0], q: quatFromYaw(Math.PI / 2)}, planarPose(0, 0, Math.PI / 2));
    return {out, into, turning};
  };
  const on = run(true), off = run(false);
  for (const r of [on, off]) {
    expect(r.out.fraction).toBe(1);
    expect(r.out.touches).toEqual([expect.objectContaining({compliant: true, a: {agent: 'carrier', link: 'hand', shape: 0}, b: {agent: 'pan', link: 'body', shape: 1}})]);
    expect(r.out.touches[0]!.gap_m).toBeCloseTo(-0.001, 9);
  }
  // With carrier contact the pan stops at the torso's skin; without it, it passes into the torso as before.
  expect(on.into.fraction).toBeLessThan(1);
  expect(on.into.contacts[0]).toMatchObject({a: {agent: 'pan', link: 'body', shape: 1}, b: {agent: 'carrier', link: 'torso', shape: 0}});
  expect(on.into.contacts[0]!.compliant).toBeUndefined();
  expect(on.into.contacts[0]!.gap_m).toBeGreaterThanOrEqual(0.0015);
  expect(on.into.contacts[0]!.normal[0]).toBeCloseTo(1, 9);
  expect(on.into.carried.pan!.p[0]).toBeGreaterThan(0.15 + 0.012 + 0.0015 - 1e-9);
  expect(off.into.fraction).toBe(1);
  expect(on.turning.fraction).toBe(1);
  expect(on.turning.contacts).toEqual([]);
});

test('sweepCarried sweeps one carrier against its own load, counted per caller, and gapsBetween measures without stepping', () => {
  const world = new SpatialContactWorld({skin_m: 0.0015, slideIterations: 0});
  const torso: SolidShape = {kind: 'box', c: [0, 0, 1.0], half: [0.15, 0.2, 0.3]};
  const panShapes: SolidShape[] = [{kind: 'box', c: [0.2, 0, 0.05], half: [0.16, 0.12, 0.05]}];
  const base = (y: number) => planarPose(0, y, 0);
  for (const [id, y] of [['near', 0], ['far', 5]] as const) {
    world.registerAgent({id, kind: 'robot', planar: false, links: [{id: 'torso', shapes: [torso]}]});
    world.setAgentPose(id, base(y), {torso: base(y)});
  }
  const panAt = (x: number, y: number): RigidPose => ({p: [x, y, 1.0], q: [0, 0, 0, 1]});
  // Each carrier swings its pan back into its own torso's front face (x = 0.15).
  const swing = () => world.resolve((['near', 'far'] as const).map((id) => {
    const y = id === 'near' ? 0 : 5;
    world.setAgentPose(id, base(y), {torso: base(y)});
    return {id, root: {from: base(y), to: base(y)}, links: {torso: {from: base(y), to: base(y)}},
      carried: {[id + '-pan']: {from: panAt(0.5, y), to: panAt(0, y), shapes: panShapes}}};
  }));
  expect(swing().agents.get('near')!.fraction).toBe(1);
  const stopA = world.sweepCarried('near'), stopB = world.sweepCarried('near');
  expect(world.sweepsCarried('near')).toBe(true);
  expect(world.sweepsCarried('far')).toBe(false);
  const swept = swing();
  expect(swept.agents.get('near')!.fraction).toBeLessThan(1);
  expect(swept.agents.get('near')!.contacts[0]).toMatchObject({a: {agent: 'near-pan'}, b: {agent: 'near', link: 'torso'}});
  expect(swept.agents.get('near')!.carried['near-pan']!.p[0]).toBeGreaterThan(0.15 + 0.16 - 0.2 + 0.0015 - 1e-9);
  expect(swept.agents.get('far')!.fraction).toBe(1);
  // Two callers asked; it stays on until both stop.
  stopA();
  stopA();
  expect(world.sweepsCarried('near')).toBe(true);
  stopB();
  expect(world.sweepsCarried('near')).toBe(false);
  expect(swing().agents.get('near')!.fraction).toBe(1);

  // gapsBetween: committed poses only, the first selector's solid on side a, and only pairs within the distance.
  world.setAgentPose('near', base(0), {torso: base(0)});
  world.setAgentPose('far', planarPose(0.35, 0, 0), {torso: planarPose(0.35, 0, 0)});
  const gaps = world.gapsBetween({agent: 'near'}, {agent: 'far'}, 0.1);
  expect(gaps.length).toBe(1);
  expect(gaps[0]).toMatchObject({a: {agent: 'near', link: 'torso'}, b: {agent: 'far', link: 'torso'}});
  expect(gaps[0]!.gap_m).toBeCloseTo(0.05, 9);
  expect(gaps[0]!.normal[0]).toBeCloseTo(-1, 9);
  expect(world.gapsBetween({agent: 'far'}, {agent: 'near'}, 0.1)[0]!.a.agent).toBe('far');
  expect(world.gapsBetween({agent: 'near'}, {agent: 'far'}, 0.049)).toEqual([]);
  expect(() => world.gapsBetween({agent: 'near'}, {agent: 'far'}, -1)).toThrow();
  expect(() => world.gapsBetween({agent: 'near'}, {agent: 'far'}, NaN)).toThrow();
});

/* ---------- Single-solid exemptions and hinge mounts ---------- */

test('shape selectors exempt one solid of a fixture or a link, and contacts report the indices', () => {
  const world = new SpatialContactWorld();
  // A curtain post (solid 0) in front of a wall (solid 1), both of one fixture.
  world.addFixture('bay', [
    {shape: {kind: 'box', c: [1, 0, 1], half: [0.02, 0.5, 1]}, node: 'post'},
    {shape: {kind: 'box', c: [2, 0, 1], half: [0.05, 2, 1]}, node: 'wall'},
  ]);
  expect(world.fixtureSolids('bay').map((s) => [s.shape, s.node])).toEqual([[0, 'post'], [1, 'wall']]);
  const probe: SolidShape = {kind: 'sphere', c: [0, 0, 1], r: 0.1};
  world.registerAgent({id: 'cart', kind: 'robot', links: [{id: 'base', shapes: [probe]}]});
  const push = () => {
    const from = planarPose(0, 0, 0), to = planarPose(3, 0, 0);
    world.setAgentPose('cart', from);
    return world.resolve([{id: 'cart', root: {from, to}, links: {base: {from, to}}}]).agents.get('cart')!;
  };
  const first = push();
  expect(first.contacts[0]?.b).toEqual({fixture: 'bay', node: 'post', shape: 0});
  world.measureCommittedSelfGaps(first.contacts);
  expect(first.contacts[0]!.committed_gap_m).toBeUndefined();
  expect(first.root.p[0]).toBeLessThan(1 - 0.02 - 0.1);
  const undo = world.allowContact({agent: 'cart', shape: 0}, {fixture: 'bay', shape: 0});
  const through = push();
  expect(through.contacts[0]?.b.shape).toBe(1);
  expect(through.root.p[0]).toBeGreaterThan(1.8);
  expect(through.root.p[0]).toBeLessThan(2 - 0.05 - 0.1);
  undo();
  expect(push().contacts[0]?.b.shape).toBe(0);

  // Between agents: the second shape of a link is exempt against a kinematic leaf, the first is not.
  const pair = new SpatialContactWorld();
  pair.registerAgent({id: 'arm', kind: 'robot', planar: false, links: [{id: 'tool', shapes: [
    {kind: 'sphere', c: [0, 0, 0], r: 0.05},
    {kind: 'sphere', c: [0.3, 0, 0], r: 0.05},
  ]}]});
  pair.registerAgent({id: 'leaf', kind: 'kinematic', links: [{id: 'panel', shapes: [{kind: 'box', c: [0, 0, 0], half: [0.02, 1, 1]}]}]});
  const leafAt: RigidPose = {p: [0.6, 0, 0], q: [0, 0, 0, 1]};
  const reach = () => {
    const from: RigidPose = {p: [0, 0, 0], q: [0, 0, 0, 1]}, to: RigidPose = {p: [0.6, 0, 0], q: [0, 0, 0, 1]};
    pair.setAgentPose('arm', from);
    pair.setAgentPose('leaf', leafAt);
    return pair.resolve([
      {id: 'arm', root: {from, to}, links: {tool: {from, to}}},
      {id: 'leaf', root: {from: leafAt, to: leafAt}, links: {panel: {from: leafAt, to: leafAt}}},
    ]).agents.get('arm')!;
  };
  const tipFirst = reach();
  expect(tipFirst.contacts[0]?.a.shape).toBe(1);
  expect(tipFirst.contacts[0]?.b).toEqual({agent: 'leaf', link: 'panel', shape: 0});
  pair.measureCommittedSelfGaps(tipFirst.contacts);
  expect(tipFirst.contacts[0]!.committed_gap_m).toBeUndefined();
  pair.allowContact({agent: 'arm', link: 'tool', shape: 1}, {agent: 'leaf'});
  const tipExempt = reach();
  // Now the near sphere meets the leaf, 0.3 m further on.
  expect(tipExempt.contacts[0]?.a.shape).toBe(0);
  expect(tipExempt.root.p[0]).toBeGreaterThan(tipFirst.root.p[0] + 0.29);
});

/** Link poses of a figure with some joints set to given angles (the rest at their rest angle). */
function figurePose(body: Body, angles: Record<string, number>): Record<string, RigidPose> {
  const rig = frames({...body, links: body.links.map(l => l.name in angles ? {...l, turn: () => angles[l.name]!} : l)});
  const world = rig.pose(0, new Matrix4());
  return Object.fromEntries(body.links.map((l, i) => [l.name, poseFromThreeMatrix(world[i]!)]));
}

function sweepRobot(def: ReturnType<typeof articulatedRobotDef>, from: Record<string, RigidPose>, to: Record<string, RigidPose>) {
  const world = new SpatialContactWorld({skin_m: .0015, slideIterations: 0}), root = from.base!;
  world.registerAgent(def);
  world.setAgentPose(def.id, root, from);
  return world.resolve([{id: def.id, root: {from: root, to: to.base!}, links: Object.fromEntries(
    Object.keys(from).map(link => [link, {from: from[link]!, to: to[link]!}]))}]).agents.get(def.id)!;
}

test('the tug tie rod mates the far steering arm only at its seated ball joint, and hits what it is driven into', () => {
  const body = makers.ackermann!(true), def = articulatedRobotDef('tug', body.links);
  const mates = def.bearings!.filter(([a, , b]) => [a, b].includes('tie.rod') && [a, b].includes('front.right.knuckle'))
    .map(([a, i, , j]) => a === 'tie.rod' ? `${i}-${j}` : `${j}-${i}`).sort();
  // The rod's cylinder end and its far ball sit in the right arm (measured 7.7 and 12.0 mm deep); its near ball is
  // the left arm's.
  expect(mates).toEqual(['0-1', '2-1']);
  expect(def.bearings!.some(([a, , b]) => [a, b].includes('tie.rod') && [a, b].some(n => n.includes('wheel') || n === 'base'))).toBe(false);
  // Steering through the linkage's own range moves freely.
  const rest = figurePose(body, {}), linkage = body.links.find(l => l.name === 'tie.rod')!;
  const steered = figurePose(body, Object.fromEntries(body.links.filter(l => l.turn).map(l => [l.name, l.turn!(2.2)])));
  expect(sweepRobot(def, rest, steered).fraction).toBe(1);
  // Obstruction control: the rod slid on along its own axis past its seat (kitchen −y, toward the right wheel)
  // crosses a solid that is not its pin, the right arm's kingpin housing or the wheel, and is stopped there.
  expect(linkage.pins).toEqual(['front.right.knuckle']);
  const mated = (a: string, i: number, b: string, j: number) =>
    def.bearings!.some(([x, k, y, l]) => (x === a && k === i && y === b && l === j) || (x === b && k === j && y === a && l === i));
  const rod = def.links.find(l => l.id === 'tie.rod')!;
  let into: {slide: number; link: string} | undefined;
  for (let k = 1; k <= 40 && !into; k++) {
    const slide = k * .0025, pose = structuredClone(rest);
    pose['tie.rod']!.p = [rest['tie.rod']!.p[0], rest['tie.rod']!.p[1] - slide, rest['tie.rod']!.p[2]];
    for (const other of def.links) {
      if (other.id === 'tie.rod' || other.id === 'front.left.knuckle') continue;
      if (other.shapes.some((s, j) => rod.shapes.some((r, i) => !mated('tie.rod', i, other.id, j) &&
        solidGap(r, pose['tie.rod']!, s, pose[other.id]!).gap < -.002))) {
        into = {slide, link: other.id};
        break;
      }
    }
  }
  expect(into).toBeDefined();
  const slid = structuredClone(rest);
  slid['tie.rod']!.p = [rest['tie.rod']!.p[0], rest['tie.rod']!.p[1] - into!.slide, rest['tie.rod']!.p[2]];
  const hit = sweepRobot(def, rest, slid);
  expect(hit.fraction).toBeLessThan(1);
  expect(hit.contacts.some(c => [c.a.link, c.b.link].includes('tie.rod') && [c.a.link, c.b.link].includes(into!.link))).toBe(true);
});

test('the kitchen keeps the tug tie rod in both steering arms at every steer, so it never catches on a kingpin', () => {
  const id = 'ackermann-tug-01', cad = new KitchenCadFleet(), contacts = new ServiceContacts(new Group());
  const start = new CommissaryFleetController(BUILTIN_COMMISSARY, 'patrol', undefined, false).snapshot();
  start.robots = start.robots.filter(r => r.id === id);
  const steered = (rad: number) => {
    const packet = structuredClone(start);
    packet.robots[0]!.joints.steer_rad = rad;
    return packet;
  };
  // The far ball of the rod, as the right arm sees it, is one fixed point of that arm.
  const seat = (rad: number) => {
    const packet = steered(rad);
    cad.sync(packet.robots, packet.focal_robot, null, false);
    cad.group.updateMatrixWorld(true);
    const posed = cad.visuals.get(id)!.posed, node = (name: string) => posed.find(p => p.link.name === name)!;
    const rod = node('tie.rod'), ball = rod.link.parts.filter(p => p.s === 'ball').at(-1)!;
    return node('front.right.knuckle').node.worldToLocal(rod.node.localToWorld(new Vector3(...ball.p!)));
  };
  const straight = seat(0);
  for (let deg = -35; deg <= 35; deg += 5) expect(seat(deg * Math.PI / 180).distanceTo(straight), `${deg} degrees`).toBeLessThan(1e-6);
  // Lock to lock through the contact check the page runs: nothing on the tug may stop it.
  let from = steered(0);
  for (const deg of [5, 10, 15, 25, 35, 20, 5, -10, -25, -35, -15, 0]) {
    const to = steered(deg * Math.PI / 180);
    contacts.patrol(cad, from, to);
    expect(contacts.last!.agents.get(id)!.fraction, `${deg} degrees`).toBe(1);
    from = to;
  }
});

test('the courier mecanum rollers run clear of the shell through a whole turn, and a wheel pushed into it is stopped', () => {
  const body = makers.mecanum!(true), def = articulatedRobotDef('courier', body.links);
  const base = def.links.find(l => l.id === 'base')!;
  const mated = (a: string, i: number, b: string, j: number) =>
    def.bearings!.some(([x, k, y, l]) => (x === a && k === i && y === b && l === j) || (x === b && k === j && y === a && l === i));
  for (const wheel of ['front.left.wheel', 'front.right.wheel', 'rear.left.wheel', 'rear.right.wheel']) {
    const solids = def.links.find(l => l.id === wheel)!.shapes;
    let least = Infinity;
    for (let k = 0; k < 72; k++) {
      const pose = figurePose(body, {[wheel]: k / 72 * 2 * Math.PI});
      for (const [i, s] of solids.entries()) for (const [j, b] of base.shapes.entries()) {
        if (!mated(wheel, i, 'base', j)) least = Math.min(least, solidGap(s, pose[wheel]!, b, pose.base!).gap);
      }
    }
    // Clear by more than the contact skin everywhere round the turn.
    expect(least).toBeGreaterThan(.0015);
    // A turn of the wheel is free.
    expect(sweepRobot(def, figurePose(body, {}), figurePose(body, {[wheel]: 1.3})).fraction).toBe(1);
  }
  // Obstruction control: the front-left wheel pushed 8 mm in along its axle, past its 3.6 mm of running clearance,
  // meets the shell.
  // (Kitchen frame: the axles run along y, the left wheels at +y.)
  const rest = figurePose(body, {}), pushed = structuredClone(rest), wheel = 'front.left.wheel';
  expect(rest[wheel]!.p[1]).toBeGreaterThan(.15);
  pushed[wheel]!.p = [rest[wheel]!.p[0], rest[wheel]!.p[1] - .008, rest[wheel]!.p[2]];
  const hit = sweepRobot(def, rest, pushed);
  expect(hit.fraction).toBeLessThan(1);
  expect(hit.contacts.some(c => [c.a.link, c.b.link].includes(wheel) && [c.a.link, c.b.link].includes('base'))).toBe(true);
});

test('a hinge mount splits the parent exactly and frees the leaf only at its bearing', () => {
  const rnd = mulberry32(99);
  // The walk-in's hinge side: a jamb box and a casing triangle pair around the hinge axis at (0, 0), a header over
  // the opening, and a door stop the open leaf meets 0.72 m out.
  const parent: Array<{shape: SolidShape; node: string}> = [
    {shape: {kind: 'box', c: [-0.0225, -0.025, 1.05], half: [0.0175, 0.055, 1.05]}, node: 'jamb'},
    {shape: {kind: 'hull', points: [[-0.004, -0.12, 0], [-0.004, 0.03, 0], [-0.004, -0.12, 2.1]]}, node: 'casing'},
    {shape: {kind: 'hull', points: [[-0.004, 0.03, 0], [-0.004, 0.03, 2.1], [-0.004, -0.12, 2.1]]}, node: 'casing'},
    {shape: {kind: 'box', c: [0.45, 0.025, 2.15], half: [0.5, 0.06, 0.03]}, node: 'header'},
    {shape: {kind: 'box', c: [-0.21, 0.725, 1.0], half: [0.09, 0.025, 1.0]}, node: 'stop'},
    // The strip the closed leaf seals against, 10 mm behind its face and starting 80 mm out from the axis.
    {shape: {kind: 'box', c: [0.49, -0.025, 1.05], half: [0.41, 0.015, 1.05]}, node: 'seal'},
  ];
  const world = new SpatialContactWorld();
  world.addFixture('walkin', parent);
  // The leaf: 0.9 m wide, 50 mm thick, 2.05 m tall, hung on the axis and swinging toward +y. Kinematic in kind, it
  // still yields, so the swing can be stopped.
  const leaf: SolidShape = {kind: 'box', c: [0.45, 0.025, 1.04], half: [0.45, 0.025, 1.02]};
  world.registerAgent({id: 'door', kind: 'kinematic', authority: 'yield', planar: false, links: [{id: 'leaf', shapes: [leaf]}]});
  const swing = (deg: number) => {
    const from: RigidPose = {p: [0, 0, 0], q: [0, 0, 0, 1]}, to: RigidPose = {p: [0, 0, 0], q: quatFromYaw((deg * Math.PI) / 180)};
    world.setAgentPose('door', from);
    const r = world.resolve([{id: 'door', root: {from, to}, links: {leaf: {from, to}}}]).agents.get('door')!;
    return {r, angle: deg * r.fraction};
  };
  // Without the mount the leaf binds on its own jamb within a few degrees, at points next to the axis.
  const bound = swing(120);
  expect(bound.angle).toBeLessThan(8);
  const bind = bound.r.contacts[0];
  assert(bind, 'the leaf must bind');
  expect(bind.b.fixture).toBe('walkin');
  expect(Math.hypot(bind.point[0], bind.point[1])).toBeLessThan(0.06);

  const before = world.fixtureSolids('walkin').map((s) => s.solid);
  const {mount, undo} = world.allowHingeMount({agent: 'door'}, 'walkin', {pivot: [0, 0], radius_m: 0.065});
  const after = world.fixtureSolids('walkin');
  // The jamb, both casing triangles and the header's end over the hinge were cut; the stop and the seal strip lie
  // outside the region and are untouched.
  expect(new Set(after.filter((s) => s.mount === mount).map((s) => s.shape))).toEqual(new Set([0, 1, 2, 3]));
  expect(after.filter((s) => s.shape >= 4).map((s) => s.solid)).toEqual([parent[4]!.shape, parent[5]!.shape]);
  expect(after.filter((s) => s.shape === 3).length).toBeGreaterThan(1);
  // The pieces are the parent: from any probe, the nearest piece is exactly as far as the nearest original solid.
  for (let i = 0; i < 400; i++) {
    const c: Vec3 = [(rnd() - 0.5) * 0.4, (rnd() - 0.5) * 0.4, rnd() * 2.2];
    const probe: SolidShape = {kind: 'sphere', c, r: 0};
    const was = Math.min(...before.map((s) => solidGap(probe, null, s, null).gap));
    const now = Math.min(...after.map((s) => solidGap(probe, null, s.solid, null).gap));
    if (was > 1e-6) expect(Math.abs(now - was)).toBeLessThan(1e-9);
    else expect(now).toBeLessThan(1e-6);
  }
  // With the mount the leaf turns past its bearing and stops on the door stop, 0.72 m from the axis.
  const open = swing(120);
  expect(open.angle).toBeGreaterThan(90);
  expect(open.angle).toBeLessThan(100);
  const stop = open.r.contacts[0];
  assert(stop, 'the leaf must meet the stop');
  expect(stop.b).toEqual({fixture: 'walkin', node: 'stop', shape: 4});
  expect(Math.hypot(stop.point[0], stop.point[1])).toBeGreaterThan(0.6);
  // Turned the other way, the leaf closes onto its seal strip and is held there.
  const shut = swing(-30);
  expect(shut.angle).toBeGreaterThan(-1);
  expect(shut.r.contacts[0]?.b).toEqual({fixture: 'walkin', node: 'seal', shape: 5});

  // A hand reaching into the bearing region still meets the jamb there: only the leaf is exempt.
  world.registerAgent({id: 'hand', kind: 'human', planar: false, links: [{id: 'palm', shapes: [{kind: 'sphere', c: [0, 0, 0], r: 0.03}]}]});
  const from: RigidPose = {p: [-0.3, -0.03, 1.2], q: [0, 0, 0, 1]}, to: RigidPose = {p: [0.2, -0.03, 1.2], q: [0, 0, 0, 1]};
  world.setAgentPose('hand', from);
  world.setAgentPose('door', {p: [0, 0, 0], q: quatFromYaw(Math.PI / 2)});
  const hand = world.resolve([{id: 'hand', root: {from, to}, links: {palm: {from, to}}}]).agents.get('hand')!;
  expect(hand.contacts[0]?.b.mount).toBe(mount);
  expect(hand.root.p[0]).toBeLessThan(-0.04 - 0.03);
  // Lifting the exemption brings the binding back.
  undo();
  expect(swing(120).angle).toBeLessThan(8);
});

/* ---------- The commissary kitchen's own geometry ---------- */

const asset = '../static/kitchen/assets/commissary_catering_3200';
let kitchen: SpatialContactWorld;
let manifest: {fixtures: Array<FixtureRow & {gltf_node: string; world_aabb_m: {min_m: Vec3; max_m: Vec3}}>};
const aabbOf = (node: string) => {
  const f = manifest.fixtures.find((x) => x.gltf_node === node);
  assert(f, `missing fixture ${node}`);
  return f.world_aabb_m;
};
beforeAll(async () => {
  manifest = await Bun.file(new URL(`${asset}.scene3d.v1.json`, import.meta.url)).json();
  const glb = await new GLTFLoader().parseAsync(await Bun.file(new URL(`${asset}.glb`, import.meta.url)).arrayBuffer(), '');
  kitchen = new SpatialContactWorld();
  const ids = kitchen.addFixturesFromGltf(glb.scene);
  expect(ids.length).toBeGreaterThan(70);
});

async function surveyedFixture(fixture: string, fit?: (model: Group) => void) {
  const loader = new GLTFLoader();
  const donor = await loader.parseAsync(await Bun.file(new URL(`${asset}.glb`, import.meta.url)).arrayBuffer(), '');
  const hardware = await loader.parseAsync(await Bun.file(new URL('../static/kitchen/fixtures/equipment_contacts.glb', import.meta.url)).arrayBuffer(), '');
  const {installEquipmentContacts} = await import(new URL('../static/kitchen/equipment.mjs', import.meta.url).href);
  installEquipmentContacts(donor.scene, manifest, hardware.scene);
  fit?.(donor.scene);
  const fitted = new SpatialContactWorld();
  fitted.addFixturesFromGltf(donor.scene);
  return fitted.fixtureSolids(fixture);
}

test('a held steam insert reaches its hard oven rail from nine micrometres of air', async () => {
  const oven = await surveyedFixture('fx_combi_rollin_1', fitBroccoliCombi);
  const rails = oven.filter(part => part.node === 'combi pan support rail');
  expect(new Set(rails.map(part => part.shape)).size).toBe(2);
  const rail = rails.reduce((south, next) => south.aabb[1]! < next.aabb[1]! ? south : next);
  // These four vertices of the recorded frozen-pan hull preserve the original
  // contact edge and both signed endpoint distances of the 30 Hz wrist stroke.
  const steel: SolidShape = {kind: 'hull', points: [
    [.12639999389648438,-.20800000429153442,0], [.10639999806880951,-.2280000001192093,0],
    [.14858034253120422,.24575570225715637,.046799998730421066], [.14858034253120422,.24575570225715637,.05079999938607216],
  ]};
  const from: RigidPose = {
    p: [14.64513760367498,10.331630265159184,.9304635235356942],
    q: [.0007908655081827892,.0004740802711521719,.0026693732223624644,.9999960121051704],
  };
  const to: RigidPose = {
    p: [14.64636435968332,10.331878996916524,.9290612627993683],
    q: [.0008628225821323208,.00046980532940253916,.002802164752026132,.9999955913367053],
  };
  const gap = (pose: RigidPose) => solidGap(steel, pose, rail.solid, null).gap;
  expect(gap(from)).toBeCloseTo(.0000090759484, 9);
  expect(gap(to)).toBeLessThan(-.00142);
  const world = new SpatialContactWorld({skin_m: .0015, slideIterations: 0});
  world.addFixture('oven', [{shape: rail.solid, node: rail.node}]);
  world.registerAgent({id: 'robot', kind: 'robot', links: []});
  world.registerAgent(vesselAgentDef('stock', [0,0,0], [steel]));
  const robot = planarPose(14.03, 10.068, 0);
  world.setAgentPose('robot', robot);
  world.setAgentPose('stock', from);
  world.attachVessel('stock', 'robot');
  world.allowSurfaceContact({agent: 'stock', shape: 0}, {fixture: 'oven', node: rail.node});
  const accepted = world.resolve([{
    id: 'robot', root: {from: robot, to: robot}, links: {}, carried: {stock: {from,to}},
  }]).agents.get('robot')!;
  expect(accepted.fraction).toBeGreaterThan(0);
  expect(accepted.fraction).toBeLessThan(.01);
  expect(accepted.contacts.some(c => c.b.node === rail.node)).toBe(true);
  expect(gap(accepted.carried.stock!)).toBeGreaterThanOrEqual(0);
  expect(gap(accepted.carried.stock!)).toBeLessThan(1e-7);
}, 45000);

async function surveyedFacet(fixture: string, shape: number) {
  const steel = (await surveyedFixture(fixture)).find(s => s.shape === shape)!.solid;
  assert(steel.kind === 'hull' && steel.points.length === 3);
  return steel;
}

// Raw-storage Chrome, ticks 10026 and 10036. The archive contains the admitted
// and proposed robot packets, the P95 gait state and the accepted finger poses.
// Refit each solid from the production model before measuring its separation.
type WorkerEgressCapture = {
  toeTraffic: [string, {agent: TrafficAgent; plan: TrafficPlan}][];
  heldToeTraffic: [string, {agent: TrafficAgent; plan: TrafficPlan}][];
  wrist: {robot: LinkPackets; staff: {root: StaffRoot; volumes: StaffVolume[]; hands: Record<string, RigidPose>}};
  toe: {robot: LinkPackets; cook: {state: {root: StaffRoot}; dispatch: StaffDispatch}; normal: Vec3};
  heldToe: {robot: LinkPackets; cook: {state: {root: StaffRoot}; dispatch: StaffDispatch}; normal: Vec3};
};
type LinkPackets = {from: RobotPacket; to: RobotPacket};
const workerCapture = Bun.file(new URL('./kitchen/testdata/recorded-worker-egress.json', import.meta.url));

function capturedRobotStep(cad: KitchenCadFleet, packets: LinkPackets, wristPitch?: number) {
  const id = packets.from.id;
  cad.sync([packets.from], id, null, false);
  const body = cad.visuals.get(id)!;
  const definition = articulatedRobotDef(id, body.posed.map(joint => joint.link));
  function frame() {
    cad.group.updateMatrixWorld(true);
    return {root: poseFromThreeMatrix(body.modelRoot.matrixWorld),
      links: Object.fromEntries(body.posed.map(({link, node}) => [link.name, poseFromThreeMatrix(node.matrixWorld)]))};
  }
  const from = frame();
  if (wristPitch === undefined) cad.sync([packets.to], id, null, false);
  else {
    const joint = body.posed.find(joint => joint.link.name === 'left.wrist.pitch')!;
    const axis = joint.link.joint;
    assert(axis === 'x' || axis === 'y' || axis === 'z');
    const unit = new Vector3();
    unit[axis] = 1;
    joint.node.rotateOnAxis(unit, wristPitch);
  }
  const to = frame();
  const motion: AgentProposal = {id, root: {from: from.root, to: to.root}, links: {}};
  for (const [name, start] of Object.entries(from.links)) motion.links[name] = {from: start, to: to.links[name]!};
  return {definition, from, to, motion};
}

test('the captured Optimus wrist can open past the P95 glove while inward and neighboring finger crossings still stop', async () => {
  const {wrist} = await workerCapture.json() as WorkerEgressCapture;
  const {root, volumes, hands} = wrist.staff, cookId = 'chef-line';
  const cook = staffAgentDef(cookId, volumes);
  cook.links = cook.links.filter(link => link.id !== 'hand_R' && link.id !== 'hand_L');
  for (const bone of handModel('p95').bones) cook.links.push({id: bone.name, shapes: [{kind: 'hull', points: bone.vertices}]});
  const still = staffProposal({staff_id: cookId, from: root, to: root, volumes_from: volumes, volumes_to: volumes});
  for (const [name, pose] of Object.entries(hands)) still.links[name] = {from: pose, to: pose};

  for (const command of ['outward', 'inward', 'recorded'] as const) {
    const world = new SpatialContactWorld({skin_m: .0015, slideIterations: 0});
    const robot = capturedRobotStep(new KitchenCadFleet(), wrist.robot,
      command === 'recorded' ? undefined : command === 'outward' ? .018 : -.018);
    const robotId = robot.motion.id, casingLink = 'left.wrist.yaw';
    world.registerAgent(robot.definition);
    world.registerAgent(cook);
    world.setAgentPose(robotId, robot.from.root, robot.from.links);
    world.setAgentPose(cookId, still.root.from, Object.fromEntries(Object.entries(still.links).map(([name, p]) => [name, p.from])));
    expect(world.agentSolids(robotId)).toHaveLength(161);
    expect(world.agentSolids(cookId)).toHaveLength(45);
    const casing = world.agentSolids(robotId).find(s => s.link === casingLink && s.shape === 0)!.solid;
    const gap = (finger: string, wristPose: RigidPose) => {
      const glove = world.agentSolids(cookId).find(s => s.link === finger)!.solid;
      return solidGap(casing, wristPose, glove, hands[finger]!).gap;
    };
    expect(gap('index_02_R', robot.from.links[casingLink]!)).toBeCloseTo(.000747590, 8);
    const moved = world.resolve([robot.motion, still]).agents.get(robotId)!;
    const accepted = world.committedPose(robotId)!.links[casingLink]!;
    if (command === 'outward') {
      expect(moved.fraction).toBe(1);
      expect(gap('index_02_R', accepted)).toBeGreaterThan(.001);
    } else if (command === 'inward') {
      expect(moved.fraction).toBeLessThan(.04);
      expect(moved.contacts.some(c => c.b.link === 'index_02_R')).toBe(true);
      expect(gap('index_02_R', accepted)).toBeGreaterThan(.00073);
    } else {
      // The original combined chassis/motor proposal escaped the middle phalanx
      // but crossed the proximal phalanx of the same finger.
      expect(gap('index_02_R', robot.to.links[casingLink]!)).toBeGreaterThan(.004);
      expect(gap('index_01_R', robot.to.links[casingLink]!)).toBeLessThan(-.00085);
      expect(moved.fraction).toBe(0);
      expect(moved.contacts.some(c => c.b.link === 'index_01_R')).toBe(true);
      expect(gap('index_01_R', accepted)).toBeGreaterThan(0);
    }
  }
});

test('the captured P95 cook takes a clear facing-held step past the Optimus toe at 30 and 32 Hz', async () => {
  const {toe} = await workerCapture.json() as WorkerEgressCapture;
  const rig = parseStaffManifest(await Bun.file(new URL('../static/kitchen/staff/staff_rig_manifest.json', import.meta.url)).json());
  const tableId = 'fx_preptable_prep_4', table = await surveyedFixture(tableId);
  const fleet = new CommissaryFleetController();
  fleet.robots = [];
  const stationaryFleet = fleet.snapshot(), cad = new KitchenCadFleet(), robot = capturedRobotStep(cad, toe.robot);
  const shoe = 'foot_L', toeLink = 'left.toe', cook = 'chef-line';
  const toeSolid = robot.definition.links.find(l => l.id === toeLink)!.shapes[0]!;
  const root = toe.cook.state.root, away = Math.atan2(-toe.normal[1], -toe.normal[0]);

  for (const hz of [30, 32]) for (const degrees of [-60, -30, 30]) {
    const crew = new KitchenStaffCrew(rig);
    crew.dispatch({...toe.cook.dispatch, preset: 'p95', at: root});
    Object.assign(crew['members'].get(cook)!, structuredClone(toe.cook));
    const angle = away + degrees * Math.PI / 180;
    const goal = {x: root.x + .35 * Math.cos(angle), y: root.y + .35 * Math.sin(angle), yaw: root.yaw};
    crew.dispatch({staff_id: cook, seq: toe.cook.dispatch.seq + 1, preset: 'p95', goal, activity: 'walk', walk_facing_rad: root.yaw});
    const contacts = new ServiceContacts(new Group());
    contacts.world.addFixture(tableId, table.map(s => ({shape: s.solid})));
    contacts.world.registerAgent(robot.definition);
    contacts.world.setAgentPose(robot.motion.id, robot.from.root, robot.from.links);
    let miss = Infinity, clearance = 0, clipped = false;
    for (let step = 0; step < 2 * hz && miss >= .045; step++) {
      const people = crew.propose(1 / hz);
      contacts.resolve(cad, stationaryFleet, stationaryFleet, people, () => {}, [], new Map(), 1 / hz, [], undefined,
        {pose: (id, fraction) => crew.previewFraction(id, fraction), physical: () => []});
      const admitted = contacts.last!.agents.get(cook)!;
      crew.commitFraction(cook, admitted.fraction);
      const sole = contacts.world.agentSolids(cook).find(s => s.link === shoe)!.solid;
      const foot = contacts.world.committedPose(cook)!.links[shoe]!;
      clearance = solidGap(sole, foot, toeSolid, robot.from.links[toeLink]!).gap;
      expect(clearance).toBeGreaterThan(0);
      if (step === 0) {
        const start = staffProposal(people[0]!).links[shoe]!.from;
        expect(solidGap(sole, start, toeSolid, robot.from.links[toeLink]!).gap).toBeCloseTo(.000413893, 8);
        expect(solidGap(sole, start, toeSolid, robot.to.links[toeLink]!).gap).toBeLessThan(-.036);
      }
      const at = crew.frames()[0]!.root;
      miss = Math.hypot(at.x - goal.x, at.y - goal.y);
      if (admitted.fraction < 1) {
        clipped = true;
        if (degrees === 30) expect(admitted.contacts.some(c => c.a.link === shoe && c.b.link === toeLink)).toBe(true);
        if (degrees === -30) expect(admitted.contacts.some(c => c.a.link === 'forearm_R' && c.b.fixture === tableId)).toBe(true);
        break;
      }
    }
    if (degrees === -60) {
      expect(clipped).toBe(false);
      expect(miss).toBeLessThan(.045);
      expect(clearance).toBeGreaterThan(.18);
    } else {
      expect(clipped).toBe(true);
      expect(miss).toBeGreaterThan(.24);
    }
  }
}, 45000);

test('mutually blocked cook and parked robot get one physically clear departure at both service clocks', async () => {
  const {toe, toeTraffic} = await workerCapture.json() as WorkerEgressCapture;
  const staff = parseStaffManifest(await Bun.file(new URL('../static/kitchen/staff/staff_rig_manifest.json', import.meta.url)).json());
  const metadata = await Bun.file(new URL(`${asset}.site_metadata.json`, import.meta.url)).json();
  const map = manifestFromKitchenFiles(metadata, manifest);
  const walk = new KitchenWalkMap(map.room_width_m, map.room_depth_m, map.static_aabbs, .30, 1.85);
  const actors = toeTraffic.map(([, record]) => record.agent);
  function recordedTraffic() {
    const traffic = new MealTraffic(walk, map.room_width_m, map.room_depth_m);
    traffic.observe(0, actors);
    for (const [id, {plan}] of toeTraffic) {
      const track = traffic['tracks'].get(id)!;
      Object.assign(track, {plan: structuredClone(plan), goal: plan.goal, goalYaw: plan.goalYaw, revision: plan.revision});
    }
    return traffic;
  }
  const fleet = new CommissaryFleetController(map, 'service').snapshot();
  const robotId = toe.robot.from.id, cook = toe.cook.dispatch.staff_id, at = toe.cook.state.root;
  const from = {...fleet, robots: [toe.robot.from], focal_robot: robotId};
  const toward = {...from, robots: [toe.robot.to]};
  const tableId = 'fx_preptable_prep_4', table = await surveyedFixture(tableId);
  for (const hz of [30, 32]) {
    const cad = new KitchenCadFleet(), crew = new KitchenStaffCrew(staff), contacts = new ServiceContacts(new Group());
    contacts.world.addFixture(tableId, table.map(s => ({shape: s.solid})));
    crew.dispatch({...toe.cook.dispatch, at, preset: 'p95'});
    Object.assign(crew['members'].get(cook)!, structuredClone(toe.cook));
    const pose = (packet: typeof from) => cad.sync(packet.robots, robotId, null, false);
    const refit = {pose: (id: string, f: number) => crew.previewFraction(id, f), physical: () => []};
    // Replay the original 30 Hz incoming motor/gait pair before asking for a new duty.
    contacts.resolve(cad, from, toward, crew.propose(1 / 30), pose, [], new Map(), 1 / 30, [], undefined, refit);
    const initial = trafficBlockers(contacts.last);
    expect(initial.get(cook)).toMatchObject({fraction: 0, agents: [robotId]});
    expect(initial.get(robotId)).toMatchObject({fraction: 0, agents: [cook]});
    const stopped = contacts.last!.agents.get(robotId)!;
    expect(stopped.contacts.some(c => c.a.link === 'left.toe' && c.b.link === 'foot_L' ||
      c.b.link === 'left.toe' && c.a.link === 'foot_L')).toBe(true);

    const oneSided = new Map(initial);
    oneSided.set(robotId, {...initial.get(robotId)!, fraction: .2});
    const moving = recordedTraffic();
    moving.observe(1 / hz, actors, oneSided);
    expect(moving.current(cook)?.state).not.toBe('make-way');
    const traffic = recordedTraffic();
    traffic.observe(1 / hz, actors, initial);
    const plan = traffic.current(cook)!;
    expect(plan).toMatchObject({state: 'make-way', waitFor: robotId, facing: at.yaw});
    expect(traffic.current(robotId)).toMatchObject({state: 'hold', waitFor: cook});
    const route = trafficDispatch(plan, [at.x, at.y]);
    const [x, y] = route.stand;
    crew.dispatch({staff_id: cook, seq: toe.cook.dispatch.seq + 1, preset: 'p95', activity: 'walk',
      goal: {x, y, yaw: at.yaw}, via: route.via.map(([x, y]) => ({x, y})), walk_facing_rad: route.facing});
    const shoe = contacts.world.agentSolids(cook).find(s => s.link === 'foot_L')!.solid;
    const toeSolid = contacts.world.agentSolids(robotId).find(s => s.link === 'left.toe')!.solid;
    const toePose = contacts.world.committedPose(robotId)!.links['left.toe']!;
    let remaining = Infinity, gap = 0;
    const waiting = {...refit, waitingForPeer: (id: string) => traffic.waitingForSeparation(id) ? traffic.current(id)?.waitFor ?? undefined : undefined};
    for (let step = 0; step < 3 * hz && remaining >= .12; step++) {
      expect(traffic.waitingForSeparation(robotId)).toBe(true);
      const proposed = crew.propose(1 / hz), after = step === 0 ? toward : from;
      if (step === 0) {
        // Same solids and route, but use the recorded incoming velocity in the
        // initial packet. A moving chassis cannot claim the stopped-robot yield.
        const moving = {...from, robots: [{...toe.robot.from, velocity: toe.robot.to.velocity}]};
        contacts.resolve(cad, moving, after, proposed, pose, [], new Map(), 1 / hz, [], undefined, waiting);
        expect(contacts.last!.agents.get(cook)!.fraction).toBe(0);
      }
      contacts.resolve(cad, from, after, proposed, pose, [], new Map(), 1 / hz, [], undefined, waiting);
      expect(contacts.last!.agents.get(cook)!.fraction).toBe(1);
      if (step === 0) {
        const parked = contacts.last!.agents.get(robotId)!;
        expect(parked.fraction).toBe(0);
        expect(parked.root).toEqual(stopped.root);
      }
      crew.commitFraction(cook, 1);
      const frame = crew.frames()[0]!;
      gap = solidGap(shoe, contacts.world.committedPose(cook)!.links.foot_L!, toeSolid, toePose).gap;
      expect(gap).toBeGreaterThan(0);
      remaining = Math.hypot(frame.root.x - x, frame.root.y - y);
      traffic.observe(1 / hz, actors.map(a => a.id === cook ? staffTrafficAgent(frame, 'crossing') : a), trafficBlockers(contacts.last));
    }
    expect(remaining).toBeLessThan(.12);
    expect(gap).toBeGreaterThan(.20);
  }
}, 45000);

test('pinned P95 planted-shoe retreat clears the held Optimus toe at 30 and 32 Hz before resuming board travel (11gjp)', async () => {
  const {heldToe, heldToeTraffic} = await workerCapture.json() as WorkerEgressCapture;
  const staff = parseStaffManifest(await Bun.file(new URL('../static/kitchen/staff/staff_rig_manifest.json', import.meta.url)).json());
  const metadata = await Bun.file(new URL(`${asset}.site_metadata.json`, import.meta.url)).json();
  const map = manifestFromKitchenFiles(metadata, manifest);
  const walk = new KitchenWalkMap(map.room_width_m, map.room_depth_m, map.static_aabbs, .30, 1.85);
  const actors = heldToeTraffic.map(([, record]) => record.agent);
  const fleet = new CommissaryFleetController(map, 'service').snapshot();
  const robotId = heldToe.robot.from.id, cook = heldToe.cook.dispatch.staff_id, at = heldToe.cook.state.root;
  const from = {...fleet, robots: [heldToe.robot.from], focal_robot: robotId};
  const toward = {...from, robots: [heldToe.robot.to]};
  const boardGoal = heldToeTraffic.find(([id]) => id === cook)![1].plan.goal;
  const tableId = 'fx_preptable_prep_4', table = await surveyedFixture(tableId);

  function recordedTraffic(admit?: (cookId: string, peerId: string, goal: [number, number], facing: number) => boolean) {
    const traffic = new MealTraffic(walk, map.room_width_m, map.room_depth_m, admit ? {admitStaffRetreat: admit} : {});
    traffic.observe(0, actors.map(a => structuredClone(a)));
    for (const [id, {plan}] of heldToeTraffic) {
      const track = traffic['tracks'].get(id)!;
      Object.assign(track, {plan: structuredClone(plan), goal: plan.goal, goalYaw: plan.goalYaw, revision: plan.revision});
    }
    return traffic;
  }

  for (const hz of [30, 32]) {
    const dt = 1 / hz;
    const cad = new KitchenCadFleet(), crew = new KitchenStaffCrew(staff), contacts = new ServiceContacts(new Group());
    contacts.world.addFixture(tableId, table.map(s => ({shape: s.solid})));
    crew.dispatch({...heldToe.cook.dispatch, at, preset: 'p95'});
    Object.assign(crew['members'].get(cook)!, structuredClone(heldToe.cook));
    const pose = (packet: typeof from) => cad.sync(packet.robots, robotId, null, false);
    const refit = {pose: (id: string, f: number) => crew.previewFraction(id, f), physical: () => []};

    // Replay the captured 30 Hz incoming pair: both stop on right.toe vs foot_L at ~+0.408 mm.
    contacts.resolve(cad, from, toward, crew.propose(1 / 30), pose, [], new Map(), 1 / 30, [], undefined, refit);
    const initial = trafficBlockers(contacts.last);
    expect(initial.get(cook)).toMatchObject({fraction: 0, agents: [robotId]});
    expect(initial.get(robotId)).toMatchObject({fraction: 0, agents: [cook]});
    const stopped = contacts.last!.agents.get(robotId)!;
    const contact = stopped.contacts.find(c =>
      c.a.link === 'right.toe' && c.b.link === 'foot_L' || c.b.link === 'right.toe' && c.a.link === 'foot_L');
    expect(contact).toBeDefined();
    expect(contact!.gap_m).toBeGreaterThan(.0003);
    expect(contact!.gap_m).toBeLessThan(.0006);

    const shoe = contacts.world.agentSolids(cook).find(s => s.link === 'foot_L')!.solid;
    const toeSolid = contacts.world.agentSolids(robotId).find(s => s.link === 'right.toe')!.solid;
    const toePose = contacts.world.committedPose(robotId)!.links['right.toe']!;
    const startGap = solidGap(shoe, contacts.world.committedPose(cook)!.links.foot_L!, toeSolid, toePose).gap;

    // Negative controls:
    // (a) Original pure-normal NE retreat stalls on planted foot_L pitch against right.toe.
    const oldTarget = heldToeTraffic.find(([id]) => id === cook)![1].plan.route[0]!;
    expect(fittedStaffRetreatClear(contacts.world, crew, cook, oldTarget, at.yaw, dt)).toBe(false);
    // (b) Inward step along the robot-facing normal is strictly refused.
    const inwardAngle = Math.atan2(heldToe.normal[1], heldToe.normal[0]);
    const inwardGoal: [number, number] = [at.x + .35 * Math.cos(inwardAngle), at.y + .35 * Math.sin(inwardAngle)];
    expect(fittedStaffRetreatClear(contacts.world, crew, cook, inwardGoal, at.yaw, dt)).toBe(false);
    // (c) Non-stationary robot in traffic does not trigger the stopped-robot upgrade.
    const movingTraffic = recordedTraffic((id, _peer, goal, facing) =>
      fittedStaffRetreatClear(contacts.world, crew, id, goal, facing, dt));
    movingTraffic.observe(dt, actors.map(a =>
      a.id === robotId ? {...structuredClone(a), position: [a.position[0] + .02, a.position[1]] as [number, number]} : structuredClone(a)), initial);
    expect(movingTraffic.current(cook)?.state).toBe('yield');

    // Positive fitted retreat via MealTraffic + fittedStaffRetreatClear.
    const traffic = recordedTraffic((id, _peer, goal, facing) =>
      fittedStaffRetreatClear(contacts.world, crew, id, goal, facing, dt));
    traffic.observe(dt, actors.map(a => structuredClone(a)), initial);
    const plan = traffic.current(cook)!;
    expect(plan).toMatchObject({state: 'make-way', waitFor: robotId, facing: at.yaw});
    expect(traffic.current(robotId)).toMatchObject({state: 'hold', waitFor: cook});
    const route = trafficDispatch(plan, [at.x, at.y]);
    const [tx, ty] = route.stand;
    expect(Math.hypot(tx - oldTarget[0], ty - oldTarget[1])).toBeGreaterThan(.20);

    // (d) Neighboring fixture blocking the selected retreat corridor causes fittedStaffRetreatClear to reject it.
    const obstructed = new ServiceContacts(new Group());
    obstructed.world.addFixture(tableId, table.map(s => ({shape: s.solid})));
    obstructed.world.addFixture('blocking_counter', [{shape: {kind: 'box', c: [tx, ty, .65], half: [.35, .12, .65]}}]);
    const obCad = new KitchenCadFleet(), obCrew = new KitchenStaffCrew(staff);
    obCrew.dispatch({...heldToe.cook.dispatch, at, preset: 'p95'});
    Object.assign(obCrew['members'].get(cook)!, structuredClone(heldToe.cook));
    obstructed.resolve(obCad, from, from, obCrew.propose(1 / 30), p => obCad.sync(p.robots, robotId, null, false), [], new Map(), 1 / 30, [], undefined,
      {pose: (id, f) => obCrew.previewFraction(id, f), physical: () => []});
    expect(fittedStaffRetreatClear(obstructed.world, obCrew, cook, [tx, ty], at.yaw, dt)).toBe(false);

    // Execute the full fitted retreat at this service clock against the stationary robot and surveyed table.
    let issued = heldToe.cook.dispatch.seq;
    crew.dispatch({staff_id: cook, seq: ++issued, preset: 'p95', activity: 'walk',
      goal: {x: tx, y: ty, yaw: at.yaw}, via: route.via.map(([x, y]) => ({x, y})), walk_facing_rad: route.facing});
    const waiting = {...refit, waitingForPeer: (id: string) => traffic.waitingForSeparation(id) ? traffic.current(id)?.waitFor ?? undefined : undefined};
    let remaining = Infinity, gap = startGap, minGap = startGap, gapAtArrival = 0;
    for (let step = 0; step < 3 * hz && remaining >= .05; step++) {
      if (remaining >= .12) expect(traffic.waitingForSeparation(robotId)).toBe(true);
      const proposed = crew.propose(dt), after = step === 0 ? toward : from;
      if (step === 0) {
        // Non-stationary robot packet must still refuse the stopped-robot refit.
        const savedCook = contacts.world.committedPose(cook)!, savedRob = contacts.world.committedPose(robotId)!;
        const movingPacket = {...from, robots: [{...heldToe.robot.from, velocity: {linear_mps: [.25, 0, 0] as Vec3, angular_rps: [0, 0, 0] as Vec3, speed_mps: .25}}]};
        contacts.resolve(cad, movingPacket, after, proposed, pose, [], new Map(), dt, [], undefined, waiting);
        expect(contacts.last!.agents.get(cook)!.fraction).toBeLessThan(1);
        contacts.world.setAgentPose(cook, savedCook.root, savedCook.links);
        contacts.world.setAgentPose(robotId, savedRob.root, savedRob.links);
      }
      contacts.resolve(cad, from, after, proposed, pose, [], new Map(), dt, [], undefined, waiting);
      expect(contacts.last!.agents.get(cook)!.fraction).toBe(1);
      if (step === 0) {
        const parked = contacts.last!.agents.get(robotId)!;
        expect(parked.fraction).toBe(0);
        expect(parked.root).toEqual(stopped.root);
      }
      crew.commitFraction(cook, 1);
      const frame = crew.frames()[0]!;
      gap = solidGap(shoe, contacts.world.committedPose(cook)!.links.foot_L!, toeSolid, toePose).gap;
      minGap = Math.min(minGap, gap);
      expect(gap).toBeGreaterThan(startGap);
      remaining = Math.hypot(frame.root.x - tx, frame.root.y - ty);
      if (remaining < .12 && gapAtArrival === 0) gapAtArrival = gap;
      traffic.observe(dt, actors.map(a => a.id === cook ? staffTrafficAgent(frame, 'crossing') : a), trafficBlockers(contacts.last));
    }
    expect(remaining).toBeLessThan(.05);
    expect(minGap).toBeGreaterThanOrEqual(startGap);
    expect(gapAtArrival).toBeGreaterThan(.05);
    expect(gap).toBeGreaterThan(.15);

    // Once the robot moves clear along its south aisle, traffic releases the cook back to board travel.
    const southRobot = actors.find(a => a.id === robotId)!;
    const robotGoal = heldToeTraffic.find(([id]) => id === robotId)![1].plan.goal;
    const clearRobot: TrafficAgent = {
      ...structuredClone(southRobot),
      position: [robotGoal[0], robotGoal[1]],
      footprint: southRobot.footprint.map(([px, py]) => [px + (robotGoal[0] - southRobot.position[0]), py + (robotGoal[1] - southRobot.position[1])]),
    };
    const arrivedFrame = crew.frames()[0]!;
    for (let k = 0; k < Math.ceil(1.0 * hz) && traffic.current(cook)?.state !== 'go'; k++) {
      traffic.observe(dt, actors.map(a => a.id === cook ? staffTrafficAgent(arrivedFrame, 'crossing') : a.id === robotId ? clearRobot : a));
    }
    const resumed = traffic.current(cook)!;
    expect(resumed.state).toBe('go');
    expect(resumed.goal).toEqual(boardGoal);
    const boardRoute = trafficDispatch(resumed, [arrivedFrame.root.x, arrivedFrame.root.y]);
    crew.dispatch({staff_id: cook, seq: ++issued, preset: 'p95', activity: 'walk',
      goal: {x: boardRoute.stand[0], y: boardRoute.stand[1], yaw: boardRoute.yaw},
      via: boardRoute.via.map(([x, y]) => ({x, y}))});
    const distBefore = Math.hypot(arrivedFrame.root.x - boardGoal[0], arrivedFrame.root.y - boardGoal[1]);
    // Move the stationary robot out of the spatial world to match clearRobot and verify board travel resumes freely.
    const movedRobot = {...heldToe.robot.from, pose_blender_m: {...heldToe.robot.from.pose_blender_m, x: robotGoal[0], y: robotGoal[1]}};
    const clearPacket = {...fleet, robots: [movedRobot], focal_robot: robotId};
    for (let step = 0; step < Math.round(1.5 * hz); step++) {
      const proposed = crew.propose(dt);
      contacts.resolve(cad, clearPacket, clearPacket, proposed, pose, [], new Map(), dt, [], undefined, refit);
      expect(contacts.last!.agents.get(cook)!.fraction).toBe(1);
      crew.commitFraction(cook, 1);
    }
    const afterBoard = crew.frames()[0]!.root;
    expect(Math.hypot(afterBoard.x - boardGoal[0], afterBoard.y - boardGoal[1])).toBeLessThan(distBefore - .5);

    // Defensive check: fittedStaffRetreatClear refuses and keeps any attached world vessel intact.
    contacts.world.registerAgent(vesselAgentDef('side-utensil', [.04, .04, .04]));
    contacts.world.attachVessel('side-utensil', cook);
    contacts.world.setAgentPose('side-utensil', {p: [afterBoard.x, afterBoard.y, 1.0], q: [0, 0, 0, 1]});
    expect(contacts.world.hasCarriedVessel(cook)).toBe(true);
    expect(fittedStaffRetreatClear(contacts.world, crew, cook, [afterBoard.x + .25, afterBoard.y], afterBoard.yaw, dt)).toBe(false);
    expect(contacts.world.hasCarriedVessel(cook)).toBe(true);
  }
}, 60000);

test('the loaded pasta hotel clears the surveyed range grate on the first step, and lowering it hits the grate', async () => {
  const grate = await surveyedFacet('fx_range_6b_2', 240);
  const loader = new GLTFLoader();
  const props = await MealProps.load(mealStations(manifest.fixtures), async id =>
    (await loader.parseAsync(await Bun.file(new URL('../static/kitchen/meal/' + id + '.glb', import.meta.url)).arrayBuffer(), '')).scene);
  const steel = visibleSolids(props.cargo.get('pasta-pan')!);
  // Accepted wrist-mounted pan from the first chassis step of the raw-storage Optimus pickup.
  const lifted: RigidPose = {p: [14.543901756966, 8.827335130577, .974561313336],
    q: [-.000284354240, -.006713611871, .000395048860, .999977344991]};
  const lowered: RigidPose = {p: [lifted.p[0], lifted.p[1], lifted.p[2] - .075], q: lifted.q};
  const gap = (pose: RigidPose) => solidGap(steel[6]!, pose, grate, null).gap;
  expect(gap(lifted)).toBeCloseTo(.062819104, 6);
  expect(gap(lowered)).toBeCloseTo(-.012174135, 6);
  const world = new SpatialContactWorld({slideIterations: 0});
  world.addFixture('grate', [{shape: grate}]);
  world.registerAgent(vesselAgentDef('hotel', [0, 0, 0], steel));
  const lower = {from: lifted, to: lowered};
  const trial = world.resolve([{id: 'hotel', root: lower, links: {body: lower}}]).agents.get('hotel')!;
  expect(trial.fraction).toBeGreaterThan(0);
  expect(trial.fraction).toBeLessThan(1);
  expect(trial.contacts.some(c => c.b.fixture === 'grate')).toBe(true);
  expect(gap(trial.root)).toBeGreaterThanOrEqual(0);
}, 45000);

test('the open cook hand clears the dish table while backing away and the old arm swing hits it mid-step', async () => {
  const link = 'ring_03_R', fixture = 'fx_dish_soiled_table';
  const bone = handModel('p50').bones.find(b => b.name === link)!;
  const glove: SolidShape = {kind: 'hull', points: bone.vertices};
  const steel = await surveyedFacet(fixture, 669);
  // First unloaded walk after the 30 Hz cold-service dish return, at t=895.8 s.
  const from: RigidPose = {
    p: [10.3294838895, 18.7648005853, .9395698451],
    q: [.1123485983, -.4047396780, .8238050578, -.3806689010],
  };
  const swinging: RigidPose = {
    p: [10.3236667763, 18.7003125152, .9012995734],
    q: [.1444971405, -.3728312281, .8412704495, -.3638426618],
  };
  // The same 0.4 m/s backwards step, retaining the open hand relative to the torso.
  const held: RigidPose = {p: [from.p[0], from.p[1] - .4 / 30, from.p[2]], q: from.q};
  const gap = (pose: RigidPose) => solidGap(glove, pose, steel, null).gap;
  expect(gap(from)).toBeGreaterThan(.011);
  expect(gap(swinging)).toBeGreaterThan(.044);
  expect(gap(interpolatePose({from, to: swinging}, 43 / 128))).toBeLessThan(-.0035);
  for (let i = 0; i <= 32; i++) expect(gap(interpolatePose({from, to: held}, i / 32))).toBeGreaterThan(.0085);

  const world = new SpatialContactWorld({skin_m: .0015, slideIterations: 0});
  world.registerAgent({id: 'cook', kind: 'human', planar: false, links: [{id: link, shapes: [glove]}]});
  world.addFixture(fixture, [{shape: steel}]);
  const sweep = (to: RigidPose) => {
    world.setAgentPose('cook', from, {[link]: from});
    const motion = {from, to};
    return world.resolve([{id: 'cook', root: motion, links: {[link]: motion}}]).agents.get('cook')!;
  };
  const blocked = sweep(swinging);
  expect(blocked.fraction).toBeGreaterThan(0);
  expect(blocked.fraction).toBeLessThan(43 / 128);
  expect(blocked.contacts[0]?.b.fixture).toBe(fixture);
  expect(gap(blocked.links[link]!)).toBeGreaterThanOrEqual(0);
  const clear = sweep(held);
  expect(clear.fraction).toBe(1);
  expect(clear.contacts).toHaveLength(0);
});

test('the released Optimus ring clears the surveyed sink facet and detects an actual cut from either side', async () => {
  const link = makers.optimus!(false).links.find(l => l.name === 'left.hand.ring.pip')!;
  const pin = bodyLinkShapes(link)[0]!;
  assert(pin.kind === 'cylinder');
  const steel = await surveyedFacet('fx_veg_sink_prep_1', 1486);
  const p: RigidPose = {p: [2.0964874882654794,18.758656003422093,.9568458474516004],
    q: [.2763812951734871,-.16810816216815974,.8056968324126508,.4961911322574096]};
  // Even the entire enclosing sphere sits above every vertex of this 1.14-m steel triangle.
  const radius = Math.hypot(pin.halfHeight, Math.max(pin.rTop, pin.rBottom));
  expect(p.p[2] - radius - Math.max(...steel.points.map(v => v[2]))).toBeGreaterThan(.0044);
  const centroid = steel.points.reduce((sum, v) => sum.add(new Vector3(...v)), new Vector3()).multiplyScalar(1/3);
  const crossing: RigidPose = {p: centroid.toArray(), q: p.q};
  for (const points of [steel.points, [...steel.points].reverse()]) {
    const face: SolidShape = {...steel, points};
    const query = (pose: RigidPose) => [solidGap(pin,pose,face,null), solidGap(face,null,pin,pose)];
    for (const result of query(p)) {
      expect(result.coresOverlap).toBe(false);
      expect(result.gap).toBeGreaterThan(.00484);
      expect(result.gap).toBeLessThan(.005);
      expect(new Vector3(...result.pa).distanceTo(new Vector3(...result.pb))).toBeCloseTo(result.gap, 8);
    }
    // The triangle's own centroid is strictly inside the pin in this second pose.
    // This common interior point is independent of the facet winding and of GJK.
    for (const result of query(crossing)) {
      expect(result.coresOverlap).toBe(true);
      expect(result.gap).toBeLessThan(-.005);
    }
  }
  const world = new SpatialContactWorld({skin_m: .0005, slideIterations: 0});
  world.addFixture('sink', [{shape: steel}]);
  world.registerAgent({id: 'hand', kind: 'robot', planar: false, links: [{id: link.name, shapes: [pin]}]});
  world.setAgentPose('hand', p, {[link.name]: p});
  const move = {from: p, to: crossing};
  const accepted = world.resolve([{id: 'hand', root: move, links: {[link.name]: move}}]).agents.get('hand')!;
  expect(accepted.fraction).toBeGreaterThan(0);
  expect(accepted.fraction).toBeLessThan(1);
  expect(accepted.contacts[0]?.b.fixture).toBe('sink');
  expect(solidGap(pin, accepted.links[link.name]!, steel, null).gap).toBeGreaterThanOrEqual(0);
});

test('the Optimus thumb pin clears the long rolled prep-table edge, and collides when moved into the steel', async () => {
  const link = makers.optimus!(false).links.find(l => l.name === 'left.hand.thumb.mcp')!;
  const pin = bodyLinkShapes(link)[0]!;
  assert(pin.kind === 'cylinder');
  const steel = await surveyedFacet('fx_preptable_prep_4', 877);
  const pose: RigidPose = {p: [5.001034509146399,13.732387990381087,.8614904579809551],
    q: [.7901863082993147,.03225320843181194,.22027609773491097,.5710024251164213]};
  // A plane above the entire pin's bounding sphere still lies below all steel vertices.
  const radius = Math.hypot(pin.halfHeight, Math.max(pin.rTop, pin.rBottom));
  const lower = Math.min(...steel.points.map(v => v[2])) - pose.p[2] - radius;
  expect(lower).toBeGreaterThan(.0015);
  const centroid = steel.points.reduce((sum, point) => sum.add(new Vector3(...point)), new Vector3()).divideScalar(3);
  const cut: RigidPose = {p: centroid.toArray(), q: pose.q};
  for (const points of [steel.points, [...steel.points].reverse()]) {
    const facet = {...steel, points};
    for (const gap of [solidGap(pin,pose,facet,null), solidGap(facet,null,pin,pose)]) {
      expect(gap.coresOverlap).toBe(false);
      expect(gap.gap).toBeGreaterThanOrEqual(lower);
      expect(new Vector3(...gap.pa).distanceTo(new Vector3(...gap.pb))).toBeCloseTo(gap.gap, 8);
    }
    for (const gap of [solidGap(pin,cut,facet,null), solidGap(facet,null,pin,cut)]) {
      expect(gap.coresOverlap).toBe(true);
      expect(gap.gap).toBeLessThan(0);
    }
  }
});

function sweepVessel(world: SpatialContactWorld, id: string, shapes: SolidShape[], from: Vec3, to: Vec3) {
  if (!world.hasAgent(id)) world.registerAgent({id, kind: 'vessel', planar: false, links: [{id: 'body', shapes}]});
  const a: RigidPose = {p: from, q: [0, 0, 0, 1]}, b: RigidPose = {p: to, q: [0, 0, 0, 1]};
  world.setAgentPose(id, a);
  return world.resolve([{id, root: {from: a, to: b}, links: {body: {from: a, to: b}}}]).agents.get(id)!;
}

test('a pan set down on the real range, prep table or another pan rests on what stopped it and on nothing beside it', () => {
  // The workcell's contact world (1.5 mm skin) with two ranges, the griddle and a prep table from the commissary.
  const fixtures = ['fx_range_6b_1', 'fx_range_6b_2', 'fx_griddle_48_1', 'fx_preptable_prep_1'];
  const world = new SpatialContactWorld({skin_m: 0.0015});
  for (const id of fixtures) world.addFixture(id, kitchen.fixtureSolids(id).map((s) => ({shape: s.solid, node: s.node})));
  world.registerAgent({id: 'carrier', kind: 'robot', planar: false, links: [{id: 'torso', shapes: [{kind: 'sphere', c: [0, 0, 0], r: 0.1}]}]});
  const sheet: SolidShape = {kind: 'box', c: [0, 0, 0.0127], half: [0.165, 0.229, 0.0127]};
  const middle = (id: string) => {
    const b = aabbOf(id);
    return [(b.min_m[0] + b.max_m[0]) / 2, (b.min_m[1] + b.max_m[1]) / 2] as const;
  };
  // Lowered from 1.15 m toward 0.6 m until something stops it. The pan set down before is left out of the proposal,
  // so it stays behind as the fixture `vessel:<id>`.
  const setDown = (vessel: string, [x, y]: readonly [number, number]) => {
    const base: RigidPose = {p: [x - 1.5, y, 0.5], q: [0, 0, 0, 1]};
    world.setAgentPose('carrier', base);
    const from: RigidPose = {p: [x, y, 1.15], q: [0, 0, 0, 1]}, to: RigidPose = {p: [x, y, 0.6], q: [0, 0, 0, 1]};
    const r = world.resolve([{
      id: 'carrier', root: {from: base, to: base}, links: {torso: {from: base, to: base}},
      carried: {[vessel]: {from, to, shapes: [sheet]}},
    }]).agents.get('carrier')!;
    expect(r.fraction).toBeLessThan(1);
    return {stop: r.contacts[0]!, pose: r.carried[vessel]!};
  };
  const restsOnly = (vessel: string, pose: RigidPose, on: string) => {
    const s = world.restingSupport(vessel, pose, on);
    assert(s, `${vessel} must rest on ${on}`);
    expect(s.gap_m).toBeGreaterThan(0.0015 - 1e-9);
    expect(s.gap_m).toBeLessThan(0.0016);
    expect(s.normal[2]).toBeGreaterThan(1 - 1e-9);
    for (const other of [...fixtures, ...world.fixtureIds().filter((f) => f.startsWith('vessel:'))]) {
      if (other !== on) expect(world.restingOn(vessel, pose, other)).toBe(false);
    }
    // One millimetre higher it floats.
    expect(world.restingOn(vessel, {p: [pose.p[0], pose.p[1], pose.p[2] + 0.001], q: pose.q}, on)).toBe(false);
    return s;
  };

  // On the range's grate.
  const onRange = setDown('pan-1', middle('fx_range_6b_1'));
  expect(onRange.stop.b.fixture).toBe('fx_range_6b_1');
  const grate = restsOnly('pan-1', onRange.pose, 'fx_range_6b_1');
  expect(grate.gap_m).toBeLessThanOrEqual(onRange.stop.gap_m + 1e-12);
  // On the prep table's worktop (its solid 0), and on its undershelf (solid 5) when slid in at 1 mm above it.
  const onTable = setDown('pan-2', middle('fx_preptable_prep_1'));
  expect(onTable.stop.b).toEqual({fixture: 'fx_preptable_prep_1', node: 'fx_preptable_prep_1', shape: 0});
  expect(restsOnly('pan-2', onTable.pose, 'fx_preptable_prep_1').b.shape).toBe(0);
  const shelfTop = world.fixtureSolids('fx_preptable_prep_1').find((s) => s.shape === 5)!.aabb[5]!;
  const under = world.restingSupport('pan-2', {p: [onTable.pose.p[0], onTable.pose.p[1], shelfTop + 0.001], q: onTable.pose.q}, 'fx_preptable_prep_1');
  assert(under, 'the pan must rest on the undershelf');
  expect(under.b.shape).toBe(5);
  expect(under.gap_m).toBeCloseTo(0.001, 9);
  expect(under.normal[2]).toBeGreaterThan(1 - 1e-9);
  // On the first pan, which the replay knows as a placed vessel: held by it, not by the range 25 mm below.
  const stacked = setDown('pan-3', middle('fx_range_6b_1'));
  expect(stacked.stop.b.fixture).toBe('vessel:pan-1');
  restsOnly('pan-3', stacked.pose, 'vessel:pan-1');
});

test('a sheet pan slides into the open slots of the speed rack while its rails stop it between them', () => {
  const box = aabbOf('fx_speedrack_1');
  const x = (box.min_m[0] + box.max_m[0]) / 2, mid = (box.min_m[1] + box.max_m[1]) / 2;
  const insert = (half: Vec3) => {
    const runs: boolean[] = [];
    for (let k = 0; k <= 140; k++) {
      const z = 0.25 + k * 0.01;
      const r = sweepVessel(kitchen, 'sheet-pan', [{kind: 'box', c: [0, 0, 0], half}], [x, box.min_m[1] - half[1] - 0.05, z], [x, mid, z]);
      runs.push(r.fraction === 1);
      if (r.fraction < 1) expect(r.contacts.some((c) => c.b.fixture === 'fx_speedrack_1')).toBe(true);
      kitchen.removeAgent('sheet-pan');
    }
    let changes = 0;
    for (let i = 1; i < runs.length; i++) if (runs[i] !== runs[i - 1]) changes++;
    return {open: runs.filter(Boolean).length, changes, runs};
  };
  // A full sheet pan (18 x 26 in) rides the rails: it slides in at slot heights and meets a rail between them.
  const full = insert([0.2286, 0.3302, 0.0127]);
  expect(full.open).toBeGreaterThan(141 / 4);
  expect(full.open).toBeLessThan(141 * 3 / 4);
  // Fifteen or more slots, each entered and left: the rack's bounding box would refuse every height.
  expect(full.changes).toBeGreaterThan(30);
  // A half sheet pan is narrower than the rails' span and passes at every height: nothing between them is filled.
  const half = insert([0.165, 0.229, 0.0127]);
  expect(half.open).toBe(141);
  expect(box.min_m[2]).toBeLessThanOrEqual(0.25);
  expect(box.max_m[2]).toBeGreaterThanOrEqual(1.65);
});

test('a hand lowers into the open hotel pan and stops on its bottom, below the rim', () => {
  const box = aabbOf('fx_hotelpan_prep_1');
  const x = (box.min_m[0] + box.max_m[0]) / 2, y = (box.min_m[1] + box.max_m[1]) / 2;
  const hand: SolidShape = {kind: 'capsule', a: [0, 0, -0.09], b: [0, 0, 0.09], r: 0.04};
  const r = sweepVessel(kitchen, 'probe-hand', [hand], [x, y, 1.3], [x, y, 0.85]);
  const bottomOfHand = r.root.p[2] - 0.09 - 0.04;
  // The pan's bounding box is solid from 0.914 m to its rim: the hand went past where that box begins.
  expect(bottomOfHand).toBeLessThan(box.max_m[2] - 0.05);
  expect(bottomOfHand).toBeGreaterThan(box.min_m[2]);
  expect(r.contacts[0]?.b.fixture).toBe('fx_hotelpan_prep_1');
  expect(r.contacts[0]?.normal[2]).toBeGreaterThan(0.99);
});

test('a tray lifted overhead stops under the kettle hood, and rises freely in the aisle in front of it', () => {
  const hood = aabbOf('fx_hood_kettle_12ft');
  const half: Vec3 = [0.23, 0.165, 0.012];
  const world = kitchen;
  // The chef stands in the aisle facing the kettle, clear of the shelving behind and the kettle in front.
  world.registerAgent(staffAgentDef('chef-line', chefVolumes('chef-line', 13.55, 3.0, 0)));
  const lift = (x: number, cookX: number) => {
    const id = `tray-${x}`;
    const from: CarriedLoad = {id, center: [x, 3.0, 1.1], half_m: half, yaw: 0};
    const p = staffStep('chef-line', [cookX, 3.0, 0, 0], [cookX, 3.0, 0, 0], [from, {...from, center: [x, 3.0, 2.4]}]);
    const r = world.resolve([p]).agents.get('chef-line')!;
    world.removeAgent(id);
    return r;
  };
  // Under the hood's front edge, above the kettle's rim.
  const under = lift(14.1, 13.55);
  const top = under.carried['tray-14.1']!.p[2] + half[2];
  expect(under.fraction).toBeLessThan(1);
  expect(top).toBeLessThan(hood.min_m[2]);
  expect(top).toBeGreaterThan(hood.min_m[2] - world.skin - 1e-3);
  const stop = under.contacts.find((c) => c.b.fixture === 'fx_hood_kettle_12ft');
  assert(stop, 'the tray must meet the hood');
  expect(stop.a.agent).toBe('tray-14.1');
  expect(stop.normal[2]).toBeLessThan(-0.99);
  // Moving just the tray backwards places it inside the cook before the lift.
  const againstChest = lift(13.75, 13.55);
  expect(againstChest.fraction).toBe(0);
  expect(againstChest.contacts.some(c => c.b.agent === 'chef-line' && c.b.link?.startsWith('torso_'))).toBe(true);
  // A step back with the tray held at the same reach clears the hood and the cook.
  const aisle = lift(13.75, 13.20);
  expect(aisle.fraction).toBe(1);
  expect(aisle.carried['tray-13.75']!.p[2]).toBeCloseTo(2.4, 9);
  world.removeAgent('chef-line');
});

test('an exempted hand may press into the worktop while the rest of the chef still collides with the table', () => {
  const box = aabbOf('fx_preptable_prep_1');
  const world = kitchen;
  // The chef faces the table (−y) from the aisle, 0.42 m back from its front edge, the right hand clear of the slicer.
  const x = 2.85, y = box.max_m[1] + 0.42, yaw = -Math.PI / 2;
  const at = {x, y, yaw};
  const start = chefVolumes('chef-prep', x, y, yaw);
  world.registerAgent(staffAgentDef('chef-prep', start));
  // The right hand reaches 0.55 m forward, over the front of the worktop and 1 cm above it, then presses 3 cm down.
  const hand = start.find((v) => v.capsule_id === 'hand_R')!;
  const lift = box.max_m[2] + 0.01 - (Math.min(hand.p0[2], hand.p1[2]) - hand.radius_m);
  const reach = (depth: number) => (cap: string, p: Vec3): Vec3 => (cap === 'hand_R' ? [p[0], p[1] + 0.55, p[2] + lift - depth] : p);
  const above = chefVolumes('chef-prep', x, y, yaw, 0, reach(0));
  const pressed = chefVolumes('chef-prep', x, y, yaw, 0, reach(0.03));
  const spawn = (vols: StaffVolume[]) => {
    const p = staffProposal({staff_id: 'chef-prep', from: at, to: at, volumes_from: vols, volumes_to: vols});
    world.setAgentPose('chef-prep', p.root.from, Object.fromEntries(Object.entries(p.links).map(([k, m]) => [k, m.from])));
  };
  const press = () => {
    spawn(above);
    return world.resolve([staffProposal({staff_id: 'chef-prep', from: at, to: at, volumes_from: above, volumes_to: pressed})]).agents.get('chef-prep')!;
  };
  const blocked = press();
  expect(blocked.fraction).toBeLessThan(0.5);
  expect(blocked.contacts.some((c) => c.a.link === 'hand_R' && c.b.fixture === 'fx_preptable_prep_1')).toBe(true);
  const undo = world.allowContact({agent: 'chef-prep', link: 'hand_R'}, {fixture: 'fx_preptable_prep_1'});
  const exempt = press();
  expect(exempt.fraction).toBe(1);
  expect(exempt.contacts).toEqual([]);
  // With the exemption still in force, walking into the table stops the body at its edge.
  spawn(start);
  const walk = world.resolve([staffStep('chef-prep', [x, y, yaw, 0], [x, y - 0.4, yaw, 0])]).agents.get('chef-prep')!;
  undo();
  expect(walk.fraction).toBeLessThan(1);
  const stop = walk.contacts.find((c) => c.b.fixture === 'fx_preptable_prep_1');
  assert(stop, 'the body must meet the table');
  expect(stop.a.link).not.toBe('hand_R');
  world.removeAgent('chef-prep');
});

/* ---------- Cost of a real step ---------- */

const AXIS = {x: new Vector3(1, 0, 0), y: new Vector3(0, 1, 0), z: new Vector3(0, 0, 1)};
function cadRobot(kind: string) {
  const maker = makers[kind];
  assert(maker, `no maker for ${kind}`);
  const body: Body = maker(false);
  const nodes: Array<{link: Link; node: Group; id: string}> = [];
  const container = new Group();
  body.links.forEach(link => {
    const node = new Group();
    nodes.push({link, node, id: link.name});
    if (link.parent < 0) container.add(node);
    else nodes[link.parent]!.node.add(node);
  });
  const pose = (x: number, y: number, yaw: number, t: number) => {
    container.position.set(x, 0, -y);
    container.rotation.set(0, yaw, 0);
    for (const {link, node} of nodes) {
      if (link.parent < 0) {
        node.position.set(0, body.height, 0);
        continue;
      }
      node.position.set(...link.at);
      node.quaternion.setFromEuler(new Euler(...(link.set ?? [0, 0, 0])));
      if ((link.joint === 'x' || link.joint === 'y' || link.joint === 'z') && link.turn) {
        node.quaternion.multiply(new Quaternion().setFromAxisAngle(AXIS[link.joint], link.turn(t)));
      }
    }
    container.updateMatrixWorld(true);
    return Object.fromEntries(nodes.map(({node, id}) => [id, poseFromThreeMatrix(node.matrixWorld)]));
  };
  return {pose, body, kind};
}

test('two chefs with trays and three full CAD robots resolve each step within budget among the fixtures', () => {
  const world = kitchen;
  // Each robot heads for a speed rack or across the chefs' lane; the chefs pass each other with trays, one of them
  // toward the tilt skillet.
  const robots = [['diff-drive', 10.0, 6.0, 0], ['humanoid', 12.0, 5.5, -Math.PI / 2], ['quad-mammal', 12.0, 7.2, Math.PI]] as const;
  const cads = robots.map(([kind, x, y, yaw], i) => {
    const cad = cadRobot(kind);
    const id = `robot-${i}`;
    const definition = articulatedRobotDef(id, cad.body.links);
    world.registerAgent(definition);
    const posed = cad.pose(x, y, yaw, 0);
    const rootId = cad.body.links[0]!.name;
    world.setAgentPose(id, posed[rootId]!, posed);
    return {id, cad, yaw, rootId, phase: 0, root: posed[rootId]!, links: posed, solids: definition.links.reduce((n, l) => n + l.shapes.length, 0)};
  });
  const robotSolids = cads.map((c) => `${c.cad.kind} ${c.solids}`).join(', ');
  type ChefState = [number, number, number, number];
  const chefs: Array<{id: string; s: ChefState; tray: string}> = [
    {id: 'chef-prep', s: [11.0, 4.6, 0, 0], tray: 'pan-a'},
    {id: 'chef-line', s: [13.0, 4.0, Math.PI, 0], tray: 'pan-b'},
  ];
  for (const c of chefs) world.registerAgent(staffAgentDef(c.id, chefVolumes(c.id, c.s[0], c.s[1], c.s[2])));
  const dt = 1 / 30;
  const times: number[] = [];
  let contacts = 0, gjk = 0;
  for (let step = 0; step < 90; step++) {
    const t = step * dt;
    const proposals: AgentProposal[] = [];
    for (const r of cads) {
      const v = 0.5, x = r.root.p[0] + v * dt * Math.cos(r.yaw), y = r.root.p[1] + v * dt * Math.sin(r.yaw);
      const to = r.cad.pose(x, y, r.yaw, r.phase + dt);
      const links: AgentProposal['links'] = {};
      for (const id of Object.keys(r.links)) links[id] = {from: r.links[id]!, to: to[id]!};
      proposals.push({id: r.id, root: {from: r.root, to: to[r.rootId]!}, links});
    }
    for (const c of chefs) {
      const swing = 0.35 * Math.sin(2 * Math.PI * 0.9 * (t + dt));
      const next: ChefState = [c.s[0] + 1.0 * dt * Math.cos(c.s[2]), c.s[1] + 1.0 * dt * Math.sin(c.s[2]), c.s[2], swing];
      const load = (s: ChefState): CarriedLoad => ({id: c.tray, center: [s[0] + 0.45 * Math.cos(s[2]), s[1] + 0.45 * Math.sin(s[2]), 1.0], half_m: [0.165, 0.229, 0.012], yaw: s[2]});
      proposals.push(staffStep(c.id, c.s, next, [load(c.s), load(next)]));
    }
    const r = world.resolve(proposals);
    contacts += r.contacts.filter(c => c.a.agent !== c.b.agent).length;
    gjk += r.stats.gjkCalls;
    times.push(r.stats.ms);
    // The next step starts from what was accepted.
    for (const robot of cads) {
      const a = r.agents.get(robot.id)!;
      robot.root = a.root;
      robot.links = a.links;
      robot.phase += a.fraction * dt;
    }
    for (const c of chefs) {
      const a = r.agents.get(c.id)!;
      const swing = 0.35 * Math.sin(2 * Math.PI * 0.9 * (t + dt));
      c.s = [a.root.p[0], a.root.p[1], c.s[2], c.s[3] + (swing - c.s[3]) * a.fraction];
    }
  }
  times.sort((a, b) => a - b);
  const mean = times.reduce((a, b) => a + b, 0) / times.length;
  const p95 = times[Math.floor(times.length * 0.95)]!;
  console.log(`spatial_contacts step (robots ${robotSolids} solids; 2 chefs x 15 capsules; 2 trays; ${world.staticSolidCount} fixture solids): mean ${mean.toFixed(2)} ms, p95 ${p95.toFixed(2)} ms, max ${times[times.length - 1]!.toFixed(2)} ms, ${(gjk / times.length).toFixed(0)} GJK calls a step, ${contacts} contacts`);
  // The robots and chefs met the racks, the skillet and each other.
  expect(contacts).toBeGreaterThan(10);
  expect(mean).toBeLessThan(8);
  expect(p95).toBeLessThan(16);
  for (const c of cads) world.removeAgent(c.id);
  for (const c of chefs) {
    world.removeAgent(c.id);
    world.removeAgent(c.tray);
  }
});
test('two rollers each sweep a multi-cell triangle once, including after replacing it in a sparse grid', () => {
  const world = new SpatialContactWorld({cell_m: .2, slideIterations: 0});
  world.addFixture('spare', [{shape: {kind: 'sphere', c: [4, 4, 4], r: .1}}]);
  const panel = (x: number) => world.addFixture('panel', [
    {shape: {kind: 'hull', points: [[x, -2, -1], [x, 3, -1], [x, .5, 3]]}},
  ]);
  panel(0);
  world.removeFixture('spare');
  const proposals = ['left', 'right'].map((id, index) => {
    const y = index === 0 ? -.2 : .8;
    const motion = {from: planarPose(-.6, y, 0, .5), to: planarPose(.6, y, 0, .5)};
    world.registerAgent({id, kind: 'vessel', planar: false, links: [{id: 'wheel', shapes: [
      {kind: 'cylinder', c: [0, 0, 0], halfHeight: .08, rTop: .05, rBottom: .05},
    ]}]});
    return {id, root: motion, links: {wheel: motion}};
  });
  function crossing(x: number) {
    const frame = world.resolve(proposals);
    expect(frame.stats.staticPairs).toBe(2);
    for (const {id} of proposals) {
      const accepted = frame.agents.get(id)!;
      expect(accepted.contacts.map(c => c.b.fixture)).toEqual(['panel']);
      expect(accepted.root.p[0]).toBeCloseTo(x - .05 - world.skin, 5);
    }
  }
  crossing(0);
  panel(.25);
  crossing(.25);
  world.removeFixture('panel');
  const clear = world.resolve(proposals);
  expect(clear.stats.staticPairs).toBe(0);
  for (const {id} of proposals) expect(clear.agents.get(id)!.fraction).toBe(1);
});

test('a dense column admits motion below the extraction hood and sees every replacement and elevated crossing', () => {
  const world = new SpatialContactWorld({skin_m: .0015, slideIterations: 0});
  const overhead = Array.from({length: 96}, (_, i) => ({
    shape: {kind: 'sphere' as const, c: [.20, .20, 2.1 + .011 * i] as Vec3, r: .004},
  }));
  world.addFixture('canopy', overhead);
  function sweep(from: RigidPose, to: RigidPose) {
    const motion = {from, to};
    world.registerAgent({id: 'ladle', kind: 'vessel', planar: false,
      links: [{id: 'tip', shapes: [{kind: 'sphere', c: [0, 0, 0], r: .01}]}]});
    const result = world.resolve([{id: 'ladle', root: motion, links: {tip: motion}}]).agents.get('ladle')!;
    world.removeAgent('ladle');
    return result;
  }
  const from = planarPose(.02, .20, 0, .6), to = planarPose(.39, .20, 0, .6);
  expect(sweep(from, to).fraction).toBe(1);
  world.addFixture('pan', [{shape: {kind: 'sphere', c: [.2, .2, .6], r: .025}}]);
  const pan = sweep(from, to);
  expect(pan.fraction).toBeLessThan(.5);
  expect(pan.contacts.some(hit => hit.b.fixture === 'pan')).toBe(true);
  world.addFixture('pan', [{shape: {kind: 'sphere', c: [.2, .2, 3.6], r: .025}}]);
  expect(sweep(from, to).fraction).toBe(1);
  const lifted = sweep(planarPose(.2, .2, 0, .6), planarPose(.2, .2, 0, 3.4));
  expect(lifted.fraction).toBeGreaterThan(.51);
  expect(lifted.fraction).toBeLessThan(.54);
  expect(lifted.contacts.some(hit => hit.b.fixture === 'canopy' && hit.b.shape === 0)).toBe(true);
});

test('slide passes ignore internal self-contacts, preserve compliant/surface grips, and do not re-push stale wall gaps', () => {
  const world = new SpatialContactWorld(); // default skin_m = 0.003, slideIterations = 2

  // (a) Stationary two-link robot with touching links (gap = 0) must not rigidly teleport via slide pushout.
  world.registerAgent({
    id: 'bot',
    kind: 'robot',
    links: [
      {id: 'a', shapes: [{kind: 'box', c: [0, 0, 0], half: [0.1, 0.1, 0.1]}]},
      {id: 'b', shapes: [{kind: 'box', c: [0, 0, 0], half: [0.1, 0.1, 0.1]}]},
    ],
  });
  const rootA = planarPose(0, 0, 0, 0.5), linkB = planarPose(0.2, 0, 0, 0.5);
  world.setAgentPose('bot', rootA, {a: rootA, b: linkB});
  const selfRes = world.resolve([{
    id: 'bot',
    root: {from: rootA, to: rootA},
    links: {a: {from: rootA, to: rootA}, b: {from: linkB, to: linkB}},
  }]).agents.get('bot')!;
  expect(selfRes.slid).toBe(false);
  expect(selfRes.slide).toEqual([0, 0, 0]);
  expect(selfRes.root.p).toEqual(rootA.p);
  world.removeAgent('bot');

  // (b) Compliant pad pressed to -2 mm and surface-allowed contact at 0 mm must not be pushed off the fixture.
  world.addFixture('handle', [{shape: {kind: 'box', c: [0.2, 0, 0.5], half: [0.1, 0.1, 0.1]}}]);
  world.registerAgent({
    id: 'pad',
    kind: 'vessel',
    planar: false,
    links: [{id: 'tip', shapes: [{kind: 'box', c: [0, 0, 0], half: [0.1, 0.1, 0.1]}]}],
  });
  const unallow = world.allowCompliantContact({agent: 'pad', link: 'tip'}, {fixture: 'handle'}, 0.002);
  const pressed = planarPose(0.002, 0, 0, 0.5); // gap = -0.002
  world.setAgentPose('pad', pressed, {tip: pressed});
  const compRes = world.resolve([{
    id: 'pad',
    root: {from: pressed, to: pressed},
    links: {tip: {from: pressed, to: pressed}},
  }]).agents.get('pad')!;
  expect(compRes.slid).toBe(false);
  expect(compRes.slide).toEqual([0, 0, 0]);
  expect(compRes.root.p[0]).toBeCloseTo(0.002, 9);
  unallow();

  const unallowSurf = world.allowSurfaceContact({agent: 'pad', link: 'tip'}, {fixture: 'handle'});
  const flush = planarPose(0, 0, 0, 0.5); // gap = 0
  world.setAgentPose('pad', flush, {tip: flush});
  const surfRes = world.resolve([{
    id: 'pad',
    root: {from: flush, to: flush},
    links: {tip: {from: flush, to: flush}},
  }]).agents.get('pad')!;
  expect(surfRes.slid).toBe(false);
  expect(surfRes.slide).toEqual([0, 0, 0]);
  expect(surfRes.root.p[0]).toBeCloseTo(0, 9);
  unallowSurf();
  world.removeAgent('pad');

  // (c) Moving box starting at gap = 0.0015 into a wall must push out once to skin (0.003), not double-push to 0.0045.
  world.registerAgent({
    id: 'box',
    kind: 'robot',
    links: [{id: 'body', shapes: [{kind: 'box', c: [0, 0, 0], half: [0.1, 0.1, 0.1]}]}],
  });
  const start = planarPose(-0.0015, 0, 0, 0.5); // gap to handle at x=0.1 is 0.0015 < skin (0.003)
  const into = planarPose(0.02, 0, 0, 0.5);
  world.setAgentPose('box', start, {body: start});
  const wallRes = world.resolve([{
    id: 'box',
    root: {from: start, to: into},
    links: {body: {from: start, to: into}},
  }]).agents.get('box')!;
  expect(wallRes.root.p[0]).toBeCloseTo(-0.003, 6);
});

test('registerAgent rebuilds committed poses for changed link IDs and removeAgent releases carried vessels', () => {
  const world = new SpatialContactWorld({slideIterations: 0});
  const box: SolidShape = {kind: 'box', c: [0, 0, 0], half: [0.15, 0.15, 0.15]};

  // Re-registering an existing agent with new link IDs must neither throw on stale keys nor drop the new link.
  world.registerAgent({id: 'a', kind: 'robot', links: [{id: 'old_link', shapes: [box]}]});
  world.setAgentPose('a', planarPose(1, 0, 0, 0.5));
  world.registerAgent({id: 'a', kind: 'robot', links: [{id: 'new_link', shapes: [box]}]});
  world.registerAgent({id: 'b', kind: 'robot', links: [{id: 'body', shapes: [box]}]});
  const bFrom = planarPose(0, 0, 0, 0.5), bTo = planarPose(2, 0, 0, 0.5);
  const hitNew = world.resolve([{id: 'b', root: {from: bFrom, to: bTo}, links: {body: {from: bFrom, to: bTo}}}]);
  expect(hitNew.agents.get('b')!.fraction).toBeLessThan(1);
  expect(hitNew.agents.get('b')!.contacts.some(c => c.b.agent === 'a' && c.b.link === 'new_link')).toBe(true);
  world.removeAgent('a');

  // Removing a carrier must release its carried vessel so it stays collidable and directly proposable.
  world.registerAgent({id: 'bot', kind: 'robot', links: [{id: 'base', shapes: [box]}]});
  world.registerAgent({id: 'pot', kind: 'vessel', planar: false, links: [{id: 'body', shapes: [box]}]});
  const at = planarPose(1, 0, 0, 0.5);
  world.setAgentPose('bot', at);
  world.setAgentPose('pot', at);
  world.attachVessel('pot', 'bot', 'base', planarPose(0, 0, 0, 0));
  world.removeAgent('bot');

  const hitPot = world.resolve([{id: 'b', root: {from: bFrom, to: bTo}, links: {body: {from: bFrom, to: bTo}}}]);
  expect(hitPot.agents.get('b')!.fraction).toBeLessThan(1);
  expect(hitPot.agents.get('b')!.contacts.some(c => c.b.agent === 'pot')).toBe(true);
  const movedPot = world.resolve([{
    id: 'pot',
    root: {from: at, to: planarPose(1, 0.2, 0, 0.5)},
    links: {body: {from: at, to: planarPose(1, 0.2, 0, 0.5)}},
  }]);
  expect(movedPot.agents.get('pot')!.fraction).toBe(1);
});
