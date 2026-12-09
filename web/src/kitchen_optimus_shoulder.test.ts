import {expect, test} from 'bun:test';
import {Box3, DoubleSide, Group, Matrix4, Mesh, MeshBasicMaterial, Raycaster, Triangle, Vector3} from 'three';
import type {Body, Part} from './figures/bodies';
import {frames, ownPlace} from './figures/envelope';
import {solid} from './figures/three-kit';
import {kitchenRobotBody} from './kitchen/contact_footprints';
import {KitchenCadFleet} from './kitchen/body_mesh';
import {CommissaryFleetController} from './kitchen/lie_fleet';
import {ServiceContacts} from './kitchen/meal_contacts';
import {articulatedRobotDef, bodyLinkShapeIndices, bodyLinkShapes, planarPose, poseFromThreeMatrix,
  solidGap, SpatialContactWorld, vesselAgentDef, type RigidPose, type SolidShape, type Vec3} from './kitchen/spatial_contacts';

// Test the drawn surfaces in the receiving mesh's own coordinates. Check both
// directions: either triangle can supply the edge that crosses the other face.
function shellWitness(body: Body, sourceName: string, targetName: string,
  sourcePartMatches: (part: Part) => boolean = p => p.m === 'pearl') {
  const sourceIndex = body.links.findIndex(l => l.name === sourceName), targetIndex = body.links.findIndex(l => l.name === targetName);
  const sourcePart = body.links[sourceIndex]!.parts.find(sourcePartMatches)!;
  const targetPart = body.links[targetIndex]!.parts.find(p => p.m === 'pearl')!;
  const source = solid(sourcePart.s, sourcePart.d);
  const target = new Mesh(solid(targetPart.s, targetPart.d), new MeshBasicMaterial({side: DoubleSide}));
  const sourceLocal = ownPlace(sourcePart), targetLocal = ownPlace(targetPart);
  const vertices = source.getAttribute('position'), targetVertices = target.geometry.getAttribute('position');
  const vertexIds = new Map<string, number>(), points: Vector3[] = [], weld: number[] = [];
  for (let i = 0; i < vertices.count; i++) {
    const p = new Vector3().fromBufferAttribute(vertices, i), key = p.toArray().map(x => Math.round(x * 1e8)).join(',');
    let id = vertexIds.get(key);
    if (id === undefined) { id = points.length; vertexIds.set(key, id); points.push(p); }
    weld[i] = id;
  }
  const edges: [number, number, number][] = [], seen = new Set<number>();
  for (let i = 0; i < (source.index?.count ?? vertices.count); i += 3) {
    const triangle = [0, 1, 2].map(j => weld[source.index ? source.index.getX(i + j) : i + j]!);
    for (let j = 0; j < 3; j++) {
      const a = triangle[j]!, b = triangle[(j + 1) % 3]!, key = Math.min(a, b) * points.length + Math.max(a, b);
      if (a !== b && !seen.has(key)) { seen.add(key); edges.push([a, b, i / 3]); }
    }
  }
  const faces: Triangle[] = [];
  for (let i = 0; i < (target.geometry.index?.count ?? targetVertices.count); i += 3) {
    const v = (j: number) => new Vector3().fromBufferAttribute(targetVertices, target.geometry.index?.getX(i + j) ?? i + j);
    faces.push(new Triangle(v(0), v(1), v(2)));
  }
  target.geometry.computeBoundingBox();
  const bounds = target.geometry.boundingBox!, segment = new Box3(), closest = new Vector3(), direction = new Vector3();
  const directions = [new Vector3(.37,.58,.77), new Vector3(-.58,.67,-.46), new Vector3(.47,-.58,.667)].map(v => v.normalize());
  const ray = new Raycaster(), transform = new Matrix4();
  return (world: Matrix4[]) => {
    transform.multiplyMatrices(world[targetIndex]!, targetLocal).invert().multiply(world[sourceIndex]!).multiply(sourceLocal);
    const v = points.map(p => p.clone().applyMatrix4(transform));
    let depth = 0, nearestFace = -1;
    ray.near = 0; ray.far = Infinity;
    for (const p of v) {
      if (!bounds.containsPoint(p) || !directions.every(d => {
        ray.set(p, d);
        const hits = ray.intersectObject(target, false);
        return hits.filter((hit, i) => i === 0 || hit.distance - hits[i-1]!.distance > 1e-7).length % 2 === 1;
      })) continue;
      let nearest = Infinity, face = -1;
      faces.forEach((triangle, i) => {
        const d = triangle.closestPointToPoint(p, closest).distanceTo(p);
        if (d < nearest) { nearest = d; face = i; }
      });
      if (nearest > depth) { depth = nearest; nearestFace = face; }
    }
    for (const [a, b, sourceFace] of edges) {
      const start = v[a]!, end = v[b]!;
      segment.makeEmpty().expandByPoint(start).expandByPoint(end);
      if (!bounds.intersectsBox(segment)) continue;
      direction.subVectors(end, start);
      ray.near = 1e-6; ray.far = direction.length() - 1e-6;
      if (ray.far <= ray.near) continue;
      ray.set(start, direction.normalize());
      const hit = ray.intersectObject(target, false).find(h => Math.abs(h.face!.normal.dot(direction)) > 1e-4);
      if (hit) return {source: sourceName, depth, nearestFace, crossing: [sourceFace, hit.faceIndex]};
    }
    return {source: sourceName, depth, nearestFace, crossing: null};
  };
}

for (const side of ['left', 'right'] as const) test(`the complete Optimus keeps its ${side} upper arm outside the white chest on approach and withdrawal`, () => {
  const body = kitchenRobotBody('optimus'), id = 'optimus-01', pitch = side + '.shoulder.pitch', roll = side + '.shoulder.roll';
  const world = new SpatialContactWorld(), root = planarPose(0, 0, 0);
  world.registerAgent(articulatedRobotDef(id, body.links));
  const angles: Record<string, number> = Object.fromEntries(body.links.map(l => [l.name, l.turn?.(0) ?? 0]));
  const initialRoll = angles[roll]!, initialPitch = angles[pitch]!;
  const rig = frames({...body, links: body.links.map(l => l.turn ? {...l, turn: () => angles[l.name]!} : l)});
  const armInChest = shellWitness(body, roll, 'waist.pitch'), chestInArm = shellWitness(body, 'waist.pitch', roll);
  function witness(matrices: Matrix4[]) {
    const arm = armInChest(matrices), chest = chestInArm(matrices);
    return {...(arm.depth >= chest.depth ? arm : chest), crossing: arm.crossing ?? chest.crossing};
  }
  function pose() {
    const matrices = rig.pose(0, new Matrix4()).map(m => m.clone());
    return {matrices, links: Object.fromEntries(body.links.map((l, i) => [l.name, poseFromThreeMatrix(matrices[i]!) ]))};
  }
  let current = pose(), worst = witness(current.matrices), crossing = worst.crossing;
  world.setAgentPose(id, root, current.links);
  function resolve(to: Record<string, RigidPose>) {
    const links = Object.fromEntries(Object.entries(current.links).map(([name, from]) => [name, {from, to: to[name]!}]));
    return world.resolve([{id, root: {from: root, to: root}, links}]).agents.get(id)!;
  }
  let stopLinks: string[] = [];
  function drive(name: string, goal: number) {
    const from = angles[name]!, steps = Math.ceil(Math.abs(goal - from) / .0125);
    for (let i = 1; i <= steps; i++) {
      const previous = angles[name]!, requested = from + (goal - from) * i / steps;
      angles[name] = requested;
      let next = pose(), accepted = resolve(next.links), fraction = 1;
      const clipped = accepted.fraction < 1;
      if (clipped) stopLinks = accepted.contacts.flatMap(hit => [hit.a.link, hit.b.link]).filter((link): link is string => Boolean(link));
      // Refit the clipped motor angle, then certify its real FK against all links.
      for (let refit = 0; accepted.fraction < 1 && refit < 12; refit++) {
        fraction *= accepted.fraction;
        angles[name] = previous + (requested - previous) * fraction;
        next = pose();
        accepted = resolve(next.links);
      }
      expect(accepted.fraction).toBe(1);
      current = next;
      const sample = witness(next.matrices);
      if (sample.depth > worst.depth) worst = sample;
      crossing ??= sample.crossing;
      if (clipped) return false;
    }
    return true;
  }
  // Each step is at most 0.4 rad/s at 32 Hz, below the 2.2 rad/s shoulder limit.
  expect(drive(pitch, .75)).toBe(true);
  const sign = side === 'left' ? -1 : 1;
  angles[roll] = sign * .5;
  const unprotected = witness(pose().matrices);
  expect(unprotected.depth).toBeGreaterThan(.01);
  expect(unprotected.crossing).not.toBeNull();
  angles[roll] = initialRoll;
  expect(drive(roll, sign * .5)).toBe(false);
  expect(stopLinks).toContain('waist.pitch');
  expect(stopLinks).toContain(roll);
  expect(sign * angles[roll]!).toBeGreaterThan(.04);
  const returned = drive(roll, initialRoll);
  expect(worst.depth, JSON.stringify({side, worst, crossing})).toBeLessThan(1e-6);
  expect(crossing).toBeNull();
  expect(returned).toBe(true);
  expect(angles[roll]).toBeCloseTo(initialRoll, 10);
  expect(drive(pitch, initialPitch)).toBe(true);
  expect(worst.depth).toBeLessThan(1e-6);
  expect(crossing).toBeNull();
}, 30_000);

test('both mounted shoulder barrels fit their drawn and physical seats throughout shoulder pitch', () => {
  const body = kitchenRobotBody('optimus'), chestIndex = body.links.findIndex(l => l.name === 'waist.pitch');
  const chest = body.links[chestIndex]!, casing = chest.parts.find(p => p.s === 'optimus-chest')!;
  const structure = bodyLinkShapes(chest);
  const vertices = solid(casing.s, casing.d).getAttribute('position'), place = ownPlace(casing);
  // A single convex collider fills both seats even if the drawing has real openings.
  const filled: SolidShape = {kind: 'hull', points: Array.from({length: vertices.count}, (_, i) =>
    new Vector3().fromBufferAttribute(vertices, i).applyMatrix4(place).toArray() as Vec3)};
  for (const side of ['left', 'right']) {
    const name = side + '.shoulder.pitch', joint = body.links.findIndex(l => l.name === name);
    const link = body.links[joint]!, housing = (p: Part) => p.s === 'cyl' && !p.fine;
    const barrel = bodyLinkShapes(link)[bodyLinkShapeIndices(link, housing)[0]!]!;
    expect(link.parts.find(housing)?.d).toEqual([.048, .050, .048]);
    const drawn = shellWitness(body, name, chest.name, housing);
    let pitch = 0;
    const rig = frames({...body, links: body.links.map(l => l.name === name ? {...l, turn: () => pitch} : l)});
    for (pitch of [-1.75, -.75, 0, .75, 1.75, 2.75]) {
      const matrices = rig.pose(0, new Matrix4());
      const motor = poseFromThreeMatrix(matrices[joint]!), torso = poseFromThreeMatrix(matrices[chestIndex]!);
      expect(solidGap(barrel, motor, filled, torso).gap).toBeLessThan(-.020);
      expect(Math.min(...structure.map(piece => solidGap(barrel, motor, piece, torso).gap)),
        side + ' housing against the complete torso at ' + pitch).toBeGreaterThanOrEqual(-1e-6);
      const witness = drawn(matrices);
      expect(witness.depth).toBeLessThan(1e-6);
      expect(witness.crossing).toBeNull();
    }
  }
});

test('an unrelated solid approaching the rib beside either motor seat still stops on the white casing', () => {
  const chest = kitchenRobotBody('optimus').links.find(l => l.name === 'waist.pitch')!;
  const solids = bodyLinkShapes(chest);
  const casing = bodyLinkShapeIndices(chest, p => p.s === 'optimus-chest').map(i => solids[i]!);
  const world = new SpatialContactWorld({skin_m: .0015, slideIterations: 0});
  world.registerAgent(vesselAgentDef('torso', [0, 0, 0], casing));
  world.detachVessel('torso', planarPose(0, 0, 0));
  world.registerAgent(vesselAgentDef('probe', [0, 0, 0], [{kind: 'sphere', c: [0, 0, 0], r: .004}]));
  for (const side of [-1, 1]) {
    // In the chest link's coordinates, 73 mm forward of the 48 mm radius drive.
    const from: RigidPose = {p: [.073, .29, side * .30], q: [0, 0, 0, 1]};
    const to: RigidPose = {p: [.073, .29, side * .05], q: from.q};
    world.setAgentPose('probe', from);
    const move = {from, to}, result = world.resolve([{id: 'probe', root: move, links: {body: move}}]).agents.get('probe')!;
    expect(result.fraction).toBeGreaterThan(0);
    expect(result.fraction).toBeLessThan(1);
    expect(result.contacts.some(c => c.b.fixture === 'vessel:torso')).toBe(true);
  }
});

test('the service contact solver rejects the live tray command that drove the left forearm through the chest', () => {
  // Public app-02tkg03w, default raw soup and broccoli, Optimus tick 337 (11.2333 s).
  const leftArm = [-.1522892152, -.6308476932, -.4337092993, 2.0418499191, -.0992562457, -1.15, .6473963853];
  const fleet = new CommissaryFleetController(undefined, 'service'), packet = fleet.snapshot();
  const robot = packet.robots.find(r => r.archetype_id === 'optimus')!, id = robot.id;
  packet.robots = [robot];
  const cad = new KitchenCadFleet(), contacts = new ServiceContacts(new Group());
  const draw = () => cad.sync(packet.robots, id, null, false);
  draw();
  const rig = cad.visuals.get(id)!, initial = cad.saveWorkGrip(id)!;
  const start = {...initial, hand: 1, activeMask: 2};
  const goal = {...start, waistPitch: -.035, angles: [start.angles[0]!, [...leftArm, ...start.angles[1]!.slice(leftArm.length)]]};
  const forearm = rig.posed.find(l => l.link.name === 'left.forearm.roll')!;
  const chest = rig.posed.find(l => l.link.name === 'waist.pitch')!;
  const forearmShell = bodyLinkShapes(forearm.link)[0]!, structuralParts = bodyLinkShapes(chest.link);
  const casing = bodyLinkShapeIndices(chest.link, p => p.s === 'optimus-chest').map(i => structuralParts[i]!);
  const drawn = shellWitness(rig.body, forearm.link.name, chest.link.name);
  const matrices = () => {
    rig.modelRoot.updateWorldMatrix(true, true);
    return rig.posed.map(p => p.node.matrixWorld);
  };
  const gap = () => {
    const armPose = poseFromThreeMatrix(forearm.node.matrixWorld), chestPose = poseFromThreeMatrix(chest.node.matrixWorld);
    return Math.min(...casing.map(piece => solidGap(forearmShell, armPose, piece, chestPose).gap));
  };

  // Prove this measured command would cross the independently triangulated white chest.
  cad.restoreWorkGrip(id, start, 1, goal);
  const unsafeShell = drawn(matrices());
  expect(unsafeShell.crossing).not.toBeNull();
  expect(unsafeShell.depth).toBeGreaterThan(.025);
  expect(gap()).toBeLessThan(-.075);
  cad.restoreWorkGrip(id, start);
  let acceptedSteps = 0, clipped = false;
  for (let step = 1; step <= 120; step++) {
    const before = cad.saveWorkGrip(id)!;
    const fraction = contacts.resolve(cad, packet, packet, [], (_p, advance) => {
      draw();
      if (advance) cad.restoreWorkGrip(id, start, step / 120, goal);
    }, [], new Map(), 1 / 30, []).get(id)!;
    const proposed = cad.saveWorkGrip(id)!;
    cad.restoreWorkGrip(id, before, fraction, proposed);
    draw();
    matrices();
    expect(gap()).toBeGreaterThanOrEqual(-1e-6);
    if (fraction < 1) {
      expect(contacts.last!.contacts.some(c => c.a.agent === id && c.b.agent === id)).toBe(true);
      clipped = true;
      break;
    }
    acceptedSteps++;
  }
  expect(acceptedSteps).toBeGreaterThan(0);
  expect(clipped).toBe(true);
  expect(drawn(matrices()).crossing).toBeNull();
}, 30_000);
