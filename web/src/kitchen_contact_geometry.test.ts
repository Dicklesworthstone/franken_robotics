import { beforeAll, expect, test } from "bun:test";
import assert from "node:assert/strict";
import { InstancedMesh, Matrix4, Mesh, Raycaster, SkinnedMesh, Vector3 } from "three";
import { GLTFLoader } from "three/examples/jsm/loaders/GLTFLoader.js";
import { KitchenCadFleet } from "./kitchen/body_mesh";
import { initKitchenWasm } from "./kitchen/badas_edge";
import { ARCHETYPE_CATALOG } from "./kitchen/frankensim_physics";
import { floorRectGap } from "./kitchen/patrol_footprint";
import { CommissaryFleetController, manifestFromKitchenFiles, quatFromRpy, type FleetPacket } from "./kitchen/lie_fleet";

const asset = "../static/kitchen/assets/commissary_catering_3200";
const [metadata, scene] = await Promise.all(["site_metadata.json", "scene3d.v1.json"].map(
  (ext) => Bun.file(new URL(`${asset}.${ext}`, import.meta.url)).json(),
));
const kitchen = manifestFromKitchenFiles(metadata, scene);
const glb = await new GLTFLoader().parseAsync(await Bun.file(new URL(`${asset}.glb`, import.meta.url)).arrayBuffer(), "");
glb.scene.updateMatrixWorld(true);
const wm = { collision_risk: 0, steering_rad: 0, accel_mps2: 0, speed_mps: 0.72, source: "neutral", frame_seq: 0, latency_ms: 0 };
const dt = 1 / 30;
type Start = [kind: string, x: number, y: number, yaw: number, goalX: number, goalY: number];

let expectedBackend: FleetPacket["engine_backend"];
beforeAll(async () => {
  const bindings = await initKitchenWasm();
  const binary = Bun.file(new URL("../static/kitchen/pkg/frob_kitchen_wasm_bg.wasm", import.meta.url));
  if (await binary.exists()) assert(bindings?.WasmKitchenPhysics, "the shipped Rust physics module must load");
  expectedBackend = bindings ? "rust-wasm-delassus-frob-lie" : "ts-delassus-se3-fallback";
});

function step(fleet: CommissaryFleetController) {
  const packet = fleet.step(dt, wm);
  assert.equal(packet.engine_backend, expectedBackend, "collision scenarios must execute on the selected backend");
  return packet;
}

function startFleet(starts: Start[]) {
  const fleet = new CommissaryFleetController(kitchen);
  for (const robot of fleet.robots.slice(starts.length)) fleet.removeRobot(robot.id);
  for (const [i, [kind, x, y, yaw, goalX, goalY]] of starts.entries()) {
    const robot = fleet.robots[i];
    assert(robot, `missing fleet slot ${i}`);
    fleet.setRobotArchetype(robot.id, kind);
    robot.pose = { t: [x, y, 0], q: quatFromRpy(0, 0, yaw) };
    robot.yaw_rad = yaw;
    fleet.setGoalPosition(robot.id, [goalX, goalY, 0]);
  }
  return fleet;
}

function shellCenters(cad: KitchenCadFleet, id: string) {
  const centers: Array<{ p: Vector3; r: number }> = [];
  const visual = cad.visuals.get(id);
  assert(visual, `missing CAD for ${id}`);
  for (const { link, node } of visual.posed) {
    for (const part of link.parts) {
      if (part.s === "cap" && !part.fine && !part.coarse && !part.span && !part.spin) {
        // A sphere at the segment midpoint lies inside the actual rounded shell. Allow for mesh faceting.
        centers.push({ p: new Vector3(...part.p).applyMatrix4(node.matrixWorld), r: part.d[0] * 0.90 });
      }
    }
  }
  expect(centers.length).toBeGreaterThan(0);
  return centers;
}

test("a patrolling snake measures its nose and flank against the same fixture before contact", () => {
  const spec = ARCHETYPE_CATALOG["snake-crawler"]!;
  const length = Math.max(.16, spec.hull_half_len_m, .48 * spec.wheelbase_m);
  const width = Math.max(.14, spec.hull_half_wid_m, .52 * spec.track_width_m);
  const clearance = (yaw: number, height: number) => {
    const fleet = new CommissaryFleetController({...kitchen, static_aabbs: [
      {id: "counter", min_m: [8 + length + .08, 8, height], max_m: [11, 12, height + .1]},
    ]});
    for (const peer of fleet.robots.slice(1)) fleet.removeRobot(peer.id);
    const robot = fleet.robots[0]!;
    fleet.setRobotArchetype(robot.id, "snake-crawler");
    robot.pose = {t: [8, 10, 0], q: quatFromRpy(0, 0, yaw)};
    robot.yaw_rad = yaw;
    fleet.setGoalPosition(robot.id, [10, 10, 0]);
    const accepted = step(fleet).robots[0]!;
    if (yaw === 0 && height === 0) {
      const expected = 8 + length + .08 - accepted.pose_blender_m.x - length * Math.abs(Math.cos(accepted.pose_blender_m.yaw))
        - width * Math.abs(Math.sin(accepted.pose_blender_m.yaw));
      expect(fleet.patrolCameraClearance(robot.id)).toBeCloseTo(expected, 8);
      fleet.setTaskPath(robot.id, [[8, 10, 0]], "Dock");
      expect(fleet.patrolCameraClearance(robot.id)).toBeUndefined();
    }
    return accepted.wm_fusion;
  };
  const nose = clearance(0, 0);
  expect(nose.min_clearance_m).toBeCloseTo(.08, 8);
  expect(nose.shield_active).toBe(true);
  expect(clearance(Math.PI / 2, 0).min_clearance_m).toBeCloseTo(length + .08 - width, 8);
  expect(clearance(0, spec.height_m + .5).min_clearance_m).toBeGreaterThan(2);
});

test("oriented peer clearances use corner distance and penetration along the separating normal", () => {
  const first = {x: 0, y: 0, c: 1, s: 0, length: 1, width: .2};
  const second = {x: 1.5, y: 1.6, c: 0, s: 1, length: 1, width: .2};
  const forward = floorRectGap(first, second), reverse = floorRectGap(second, first);
  expect(forward.gap).toBeCloseTo(.5, 10);
  expect(forward.nx).toBeCloseTo(-.6, 10);
  expect(forward.ny).toBeCloseTo(-.8, 10);
  expect(reverse.gap).toBeCloseTo(forward.gap, 10);
  expect(reverse.nx).toBeCloseTo(-forward.nx, 10);
  expect(reverse.ny).toBeCloseTo(-forward.ny, 10);
  expect(floorRectGap(first, {...second, x: 1.17, y: 0}).gap).toBeCloseTo(-.03, 10);
});

test("an operator-added robot stays on the service controller after receiving a manual goal", () => {
  const fleet = new CommissaryFleetController(kitchen, "service");
  const id = fleet.addRobot("snake-crawler");
  fleet.setGoalPosition(id, [7.362, 10.6, 0]);
  expect(fleet.patrolCameraClearance(id)).toBeUndefined();
  const packet = step(fleet);
  expect(packet.robots.some(r => r.id === id && Number.isFinite(r.wm_fusion.min_clearance_m))).toBe(true);
  expect(fleet.patrolCameraClearance(id)).toBeUndefined();
});

const encounters: Array<[string, Start, Start]> = [
  ["head-on", ["snake-crawler", 6.20, 1.40, 0, 9.80, 1.40], ["snake-crawler", 9.25, 1.40, Math.PI, 5.80, 1.40]],
  ["crossing", ["snake-crawler", 6.38, 1.55, 0, 9.10, 1.55], ["snake-crawler", 7.52, 3.30, -Math.PI / 2, 7.52, 0.52]],
];

for (const [name, a, b] of encounters) {
  test(`rendered articulated links remain separate in a ${name} encounter`, () => {
    const fleet = startFleet([a, b]);
    const cad = new KitchenCadFleet();
    let minGap = Infinity;
    let travelled = 0;
    let maxStep = 0;
    let previous = { x: a[1], y: a[2] };
    for (let tick = 0; tick < 90; tick++) {
      const packet = step(fleet);
      cad.sync(packet.robots, packet.focal_robot, null, false);
      cad.group.updateMatrixWorld(true);
      const [first, second] = packet.robots;
      assert(first && second, "both robots must remain in the fleet");
      const pos = first.pose_blender_m;
      travelled = Math.max(travelled, (pos.x - a[1]) * Math.cos(a[3]) + (pos.y - a[2]) * Math.sin(a[3]));
      maxStep = Math.max(maxStep, Math.hypot(pos.x - previous.x, pos.y - previous.y));
      previous = pos;
      const other = shellCenters(cad, second.id);
      for (const left of shellCenters(cad, first.id)) {
        for (const right of other) minGap = Math.min(minGap, left.p.distanceTo(right.p) - left.r - right.r);
      }
    }
    expect(travelled).toBeGreaterThan(0.25);
    expect(maxStep).toBeLessThan(0.09);
    expect(minGap).toBeGreaterThanOrEqual(-0.002);
  });
}

function furthestBodyVertex(cad: KitchenCadFleet, id: string, direction: Vector3) {
  const visual = cad.visuals.get(id);
  assert(visual);
  const vertex = new Vector3(), world = new Matrix4();
  let furthest = -Infinity;
  let instanceCount = 0, skinnedCount = 0;
  // The model root contains the CAD. Its only visual guide, the optical frustum,
  // uses a separate layer. The rigid sources hidden by GPU batching are picking aids.
  visual.modelRoot.traverseVisible(mesh => {
    if (!(mesh instanceof Mesh) || !mesh.layers.isEnabled(0)) return;
    const {geometry, material}: Mesh = mesh;
    const index = geometry.index, count = index?.count ?? geometry.getAttribute("position").count;
    const range = geometry.drawRange;
    const groups = Array.isArray(material) ? geometry.groups.filter(g => material[g.materialIndex ?? 0]?.visible)
      : material.visible ? [{start: 0, count}] : [];
    const vertices = new Set<number>();
    for (const g of groups) {
      const end = Math.min(count, range.start + range.count, g.start + g.count);
      for (let i = Math.max(range.start, g.start); i < end; i++) vertices.add(index?.getX(i) ?? i);
    }
    const copies = mesh instanceof InstancedMesh ? mesh.count : 1;
    if (mesh instanceof InstancedMesh) instanceCount += copies;
    if (mesh instanceof SkinnedMesh) skinnedCount++;
    for (let slot = 0; slot < copies; slot++) {
      if (mesh instanceof InstancedMesh) {
        mesh.getMatrixAt(slot, world);
        world.premultiply(mesh.matrixWorld);
      } else world.copy(mesh.matrixWorld);
      for (const i of vertices) {
        mesh.getVertexPosition(i, vertex).applyMatrix4(world);
        furthest = Math.max(furthest, vertex.dot(direction));
      }
    }
  });
  assert(instanceCount > 0 && skinnedCount > 0 && Number.isFinite(furthest),
    "the Optimus support plane must include its posed and instanced CAD");
  return furthest;
}

test("the full Optimus meshes remain disjoint at peak load in an opposing chassis encounter", () => {
  const fleet = startFleet([
    ["optimus", 6.7, 1.6, 0, 10.2, 1.6],
    ["optimus", 8.9, 1.6, Math.PI, 5.5, 1.6],
  ]);
  // Both robots have been assigned the same final docking mark, with opposing headings.
  // Ordinary navigation correctly skirts its peer and never loads either bumper.
  for (const robot of fleet.robots) {
    fleet.setTaskPath(robot.id, [[7.8, 1.6, 0]], "Shared docking mark", {
      yaw: robot.yaw_rad, toleranceM: 0.015, faceDockOnApproach: true,
    });
  }
  let peakForce = 0;
  let contact: FleetPacket | undefined;
  for (let tick = 0; tick < 110; tick++) {
    const packet = fleet.step(dt, {...wm, source: "idle"});
    assert.equal(packet.engine_backend, expectedBackend);
    const force = Math.min(...packet.robots.map(r => r.mechanics.contact.bumper_force_n));
    if (force > peakForce) {
      peakForce = force;
      contact = packet;
    }
  }
  assert(contact && peakForce > 1, "both chassis bumpers must measure a load");
  const [a, b] = contact.robots;
  assert(a && b);
  const cad = new KitchenCadFleet();
  cad.sync(contact.robots, contact.focal_robot, null, false);
  cad.group.updateMatrixWorld(true);
  const axis = new Vector3(b.pose_blender_m.x - a.pose_blender_m.x, 0, a.pose_blender_m.y - b.pose_blender_m.y).normalize();
  const frontOfA = furthestBodyVertex(cad, a.id, axis);
  const frontOfB = -furthestBodyVertex(cad, b.id, axis.clone().negate());
  const gap = frontOfB - frontOfA;
  // A separating plane proves disjoint meshes. Overlap along one axis alone
  // would require a surface-level check before concluding that they intersect.
  expect(gap).toBeGreaterThanOrEqual(0);
  expect(gap).toBeLessThan(0.10);

  // Move the last actual GPU instance beyond the measured plane. Its hidden
  // source keeps its original joint pose and cannot witness this perturbation.
  const mesh = cad.visuals.get(a.id)!.rigidInstances.groups[0]!.mesh, slot = mesh.count - 1;
  const original = new Matrix4();
  mesh.getMatrixAt(slot, original);
  const local = axis.clone().transformDirection(mesh.matrixWorld.clone().invert()).multiplyScalar(2);
  const displaced = new Matrix4().makeTranslation(local.x, local.y, local.z).multiply(original);
  try {
    mesh.setMatrixAt(slot, displaced);
    expect(furthestBodyVertex(cad, a.id, axis)).toBeGreaterThan(frontOfB + 1);
  } finally {
    mesh.setMatrixAt(slot, original);
  }
}, 30_000);

function closestApproach(fleet: CommissaryFleetController, x: number, y: number) {
  let closest = Infinity;
  for (let tick = 0; tick < 150; tick++) {
    const robot = step(fleet).robots[0];
    assert(robot);
    closest = Math.min(closest, Math.hypot(robot.pose_blender_m.x - x, robot.pose_blender_m.y - y));
  }
  return closest;
}

test("a low robot travels under the suspended kettle hood", () => {
  const fleet = startFleet([["diff-drive", 13, 2.06, 0, 14.74, 2.06]]);
  expect(closestApproach(fleet, 14.74, 2.06)).toBeLessThan(0.4);
});

function griddleApproach(kind: string, peer: string) {
  const fleet = startFleet([[kind, 13, 7.03, 0, 14.77, 7.03], [peer, 6, 1.45, Math.PI / 2, 6, 3.85]]);
  return closestApproach(fleet, 14.77, 7.03);
}

for (const humanoid of ["humanoid", "optimus"]) {
  test(`the low base passes underneath the raised griddle while ${humanoid} is blocked`, () => {
    const griddle = glb.scene.getObjectByName("fx_griddle_48_1");
    assert(griddle, "the route must pass under the rendered griddle");
    const [underside] = new Raycaster(new Vector3(14.7, 0.02, -7.03), new Vector3(0, 1, 0)).intersectObject(griddle);
    assert(underside, "the approach must intersect a physical surface overhead");
    expect(ARCHETYPE_CATALOG["diff-drive"]!.height_m).toBeLessThan(underside.point.y);
    expect(ARCHETYPE_CATALOG[humanoid]!.height_m).toBeGreaterThan(underside.point.y);
    const short = griddleApproach("diff-drive", humanoid);
    const tall = griddleApproach(humanoid, "diff-drive");
    expect(short).toBeLessThan(0.45);
    expect(tall - short).toBeGreaterThan(0.25);
  });
}

test("the advancing snake shell stops outside the walk-in wall drawn in the GLB", () => {
  const wall = glb.scene.getObjectByName("fx_walkin_cooler_14x16");
  assert(wall, "the walk-in cooler must be drawn in the kitchen");
  const [firstWallHit] = new Raycaster(new Vector3(6.2, 0.052, -3.84), new Vector3(-1, 0, 0)).intersectObject(wall);
  assert(firstWallHit, "the approach ray must intersect the rendered cooler");
  const fleet = startFleet([["snake-crawler", 6.10, 3.84, Math.PI, 4.38, 3.84]]);
  const cad = new KitchenCadFleet();
  let minTipX = Infinity;
  let minCenterX = Infinity;
  for (let tick = 0; tick < 90; tick++) {
    const packet = step(fleet);
    cad.sync(packet.robots, packet.focal_robot, null, false);
    cad.group.updateMatrixWorld(true);
    const [robot] = packet.robots;
    assert(robot);
    minCenterX = Math.min(minCenterX, robot.pose_blender_m.x);
    for (const { p, r } of shellCenters(cad, robot.id)) {
      if (-p.z > 3.45 && -p.z < 4.3) minTipX = Math.min(minTipX, p.x - r);
    }
  }
  expect(minCenterX).toBeLessThan(5.95);
  expect(minTipX).toBeGreaterThanOrEqual(firstWallHit.point.x - 0.002);
});
