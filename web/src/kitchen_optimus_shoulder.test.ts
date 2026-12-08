import {expect, test} from 'bun:test';
import {Box3, DoubleSide, Matrix4, Mesh, MeshBasicMaterial, Raycaster, Triangle, Vector3} from 'three';
import type {Body} from './figures/bodies';
import {frames, ownPlace} from './figures/envelope';
import {solid} from './figures/three-kit';
import {kitchenRobotBody} from './kitchen/contact_footprints';
import {articulatedRobotDef, planarPose, poseFromThreeMatrix, SpatialContactWorld, type RigidPose} from './kitchen/spatial_contacts';

// Test the drawn surfaces in the receiving mesh's own coordinates. Check both
// directions: either triangle can supply the edge that crosses the other face.
function shellWitness(body: Body, sourceName: string, targetName: string) {
  const sourceIndex = body.links.findIndex(l => l.name === sourceName), targetIndex = body.links.findIndex(l => l.name === targetName);
  const sourcePart = body.links[sourceIndex]!.parts.find(p => p.m === 'pearl')!;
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
