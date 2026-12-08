import { expect, test } from "bun:test";
import { Box3, Group, Matrix4, Mesh, Quaternion, Raycaster, Vector3 } from "three";
import { GLTFLoader } from "three/examples/jsm/loaders/GLTFLoader.js";
import { initKitchenWasm } from "./kitchen/badas_edge";
import { KitchenCadFleet } from "./kitchen/body_mesh";
import { ARCHETYPE_CATALOG, DRY_FLOOR_MU } from "./kitchen/frankensim_physics";
import { CommissaryFleetController } from "./kitchen/lie_fleet";
import { ServiceContacts, visibleSolids, type MovingFixtures } from "./kitchen/meal_contacts";
import { kitchenLocalPoseFromThreeMatrix, SpatialContactWorld, vesselAgentDef } from "./kitchen/spatial_contacts";

const glb = Bun.file(new URL("../static/kitchen/assets/commissary_catering_3200.glb", import.meta.url));
const room = (await new GLTFLoader().parseAsync(await glb.arrayBuffer(), "")).scene;
room.updateMatrixWorld(true);
const { followPhysicalJoint, fitContactHardware, installEquipmentContacts, equipmentHardware } = await import(
  new URL("../static/kitchen/equipment.mjs", import.meta.url).href
);

test("the mechanics replay stops the elevated warmer door on the adjacent cabinet's fitted pull", async () => {
  const model = room.clone(true);
  const assets = new URL("../static/kitchen/", import.meta.url);
  const manifest = await Bun.file(new URL("assets/commissary_catering_3200.scene3d.v1.json", assets)).json();
  const data = await Bun.file(new URL("fixtures/equipment_contacts.glb", assets)).arrayBuffer();
  const pack = (await new GLTFLoader().parseAsync(data, "")).scene;
  const missing = pack.clone(true);
  missing.children[0]!.removeFromParent();
  const first = [...equipmentHardware(model, manifest).values()][0] as Mesh;
  const original = first.geometry;
  expect(() => installEquipmentContacts(model, manifest, missing)).toThrow("Incomplete");
  expect(first.geometry).toBe(original);
  const targets = installEquipmentContacts(model, manifest, pack) as Map<string, Mesh>;
  expect([...targets.keys()].filter(key => key.endsWith("_door") || key.endsWith("__knobs"))).toHaveLength(12);
  expect([...targets.keys()].filter(key => key.startsWith("speedrack-"))).toHaveLength(8 * 9);
  expect([...targets.keys()].filter(key => key.endsWith("__canopy")).sort()).toEqual([
    "hood-hotline-24ft__canopy", "hood-kettle-12ft__canopy", "hood-type2-dish__canopy",
  ]);
  expect([...targets.keys()].filter(key => key.endsWith("__table"))).toHaveLength(9);
  expect(targets.has("veg-sink-prep-1__sink")).toBe(true);
  const neighbor = targets.get("holding-cab-2__cabinet_door");
  expect(neighbor).toBeDefined();
  const { createKitchenMovers } = await import(new URL("kitchen_scene.mjs", assets).href);
  const movers = createKitchenMovers(model, manifest) as MovingFixtures;
  model.updateMatrixWorld(true);
  const contacts = new ServiceContacts(model, movers, undefined, manifest.fixtures);
  const fleet = new CommissaryFleetController();
  fleet.startServiceShift("human");
  const frame = fleet.snapshot(), cad = new KitchenCadFleet();
  const door = movers.doors.find(h => h.hazard === "warmer_door")!;
  for (let i = 0; i < 60; i++) contacts.resolve(cad, frame, frame, [], () => {}, [], new Map(), 1 / 30, ["warmer_door"]);
  expect(door.angle).toBeGreaterThan(2.75);
  expect(door.angle).toBeLessThan(2.90);
  expect(contacts.last?.agents.get(door.door.name)?.contacts.some(c =>
    c.b.fixture === "fx_holding_cab_2" && c.b.node === neighbor!.name)).toBe(true);
});

test("a fitted fixture drawing transports every point about the accepted GLB hinge, including cam lift", () => {
  const reference = room.getObjectByName("fx_walkin_cooler_14x16_cam_door")!;
  const parent = new Group(), visualParent = new Group();
  const physical = reference.clone(false), skin = reference.clone(false);
  parent.position.setFromMatrixPosition(reference.parent!.matrixWorld);
  parent.quaternion.setFromRotationMatrix(reference.parent!.matrixWorld);
  parent.add(physical);
  visualParent.position.set(-3, 2, 1);
  visualParent.rotation.y = -0.38;
  visualParent.add(skin);
  parent.updateMatrixWorld(true);
  visualParent.updateMatrixWorld(true);
  const bind = new Matrix4().makeTranslation(0.079, 0, -0.036);
  visualParent.matrixWorld.clone().invert().multiply(physical.matrixWorld).multiply(bind)
    .decompose(skin.position, skin.quaternion, skin.scale);
  skin.updateMatrixWorld();
  const follow = followPhysicalJoint(physical, skin), rest = physical.quaternion.clone();
  const corner = new Vector3(0.88, 1.85, 0.03);
  for (const accepted of [0.24, 0.84, 0.84, 1.82, 0.04, 0]) {
    physical.quaternion.copy(rest).premultiply(new Quaternion().setFromAxisAngle(new Vector3(0, 1, 0), -accepted));
    physical.position.y = reference.position.y + accepted * 0.024 / Math.PI;
    follow();
    const expected = physical.localToWorld(corner.clone().applyMatrix4(bind));
    expect(skin.localToWorld(corner.clone()).distanceTo(expected)).toBeLessThan(1e-8);
  }
});

test("the original GN rests on the surveyed steel, catches the marine lip and passes through clear space below the worktop", async () => {
  const model = room.clone(true), assets = new URL("../static/kitchen/", import.meta.url);
  const manifest = await Bun.file(new URL("assets/commissary_catering_3200.scene3d.v1.json", assets)).json();
  const load = async (name: string) => (await new GLTFLoader().parseAsync(await Bun.file(new URL(name, assets)).arrayBuffer(), "")).scene;
  const targets = installEquipmentContacts(model, manifest, await load("fixtures/equipment_contacts.glb")) as Map<string, Mesh>;
  model.updateMatrixWorld(true);
  const ray = new Raycaster();
  ray.layers.set(31);
  let marine = 0, bullnose = 0;
  for (const f of manifest.fixtures) {
    if (!f.archetype_id.startsWith("NSF-PREPTABLE-")) continue;
    const target = targets.get(f.fixture_id + "__table")!, [width, depth] = f.local_extents_m;
    const top = f.sockets.find((s: {socket_id: string}) => s.socket_id === "pan_seat_center").local_pos_m[2];
    const sample = (depthFromFront: number) => {
      ray.set(target.localToWorld(new Vector3(width / 2, top + .10, -depthFromFront)), new Vector3(0, -1, 0));
      return ray.intersectObject(target, false)[0]!.point.y;
    };
    const bounds = new Box3().setFromObject(target, true);
    expect(bounds.min.x).toBeCloseTo(f.world_aabb_m.min_m[0], 5);
    expect(bounds.max.x).toBeCloseTo(f.world_aabb_m.max_m[0], 5);
    expect(-bounds.max.z).toBeCloseTo(f.world_aabb_m.min_m[1], 5);
    expect(-bounds.min.z).toBeCloseTo(f.world_aabb_m.max_m[1], 5);
    expect(bounds.min.y).toBeCloseTo(0, 6);
    expect(sample(depth / 2)).toBeCloseTo(top, 6);
    if (f.archetype_id.endsWith("-96")) {
      expect(sample(.006) - top).toBeGreaterThan(.011);
      marine++;
    } else {
      expect(sample(.006)).toBeLessThan(top);
      bullnose++;
    }
  }
  expect([marine, bullnose]).toEqual([6, 3]);
  const fixed = new Group(), table = targets.get("preptable-prep-4__table")!.clone();
  fixed.add(table);
  const world = new SpatialContactWorld();
  world.addFixturesFromGltf(fixed);
  const pan = await load("meal/NSF-HOTEL-PAN-HALF-4IN.glb"), group = new Group();
  const bounds = new Box3().setFromObject(pan, true), center = bounds.getCenter(new Vector3());
  pan.position.set(-center.x, -bounds.min.y, -center.z);
  group.add(pan);
  world.registerAgent(vesselAgentDef("pasta-pan", [0, 0, 0], visibleSolids(group)));
  function pose(height: number, depth: number) {
    group.position.copy(table.localToWorld(new Vector3(.55, height, -depth)));
    group.updateMatrixWorld(true);
    return kitchenLocalPoseFromThreeMatrix(group.matrixWorld);
  }
  const top = .914, tolerance = .002;
  const support = world.restingSupport("pasta-pan", pose(top + .0015, .38), table.name, tolerance, .88);
  expect(support?.b.fixture).toBe(table.name);
  expect(support!.normal[2]).toBeCloseTo(1, 5);
  expect(support!.gap_m).toBeCloseTo(.0015, 5);
  expect(world.restingSupport("pasta-pan", pose(top + .015, .38), table.name, tolerance, .88)).toBeNull();
  function acrossFront(height: number) {
    const root = {from: pose(height, .38), to: pose(height, -.24)};
    return world.resolve([{id: "pasta-pan", root, links: {}}]).agents.get("pasta-pan")!;
  }
  const caught = acrossFront(top + .0015), lifted = acrossFront(top + .018), under = acrossFront(.50);
  expect(caught.fraction).toBeLessThan(.6);
  expect(caught.contacts.some(c => c.b.fixture === table.name)).toBe(true);
  expect(lifted.fraction).toBe(1);
  expect(under.fraction).toBe(1);
});

test("the native Optimus chassis strikes the surveyed worktable face and loses tangential momentum to friction", async () => {
  const assets = new URL("../static/kitchen/", import.meta.url);
  const manifest = await Bun.file(new URL("assets/commissary_catering_3200.scene3d.v1.json", assets)).json();
  const pack = await new GLTFLoader().parseAsync(await Bun.file(new URL("fixtures/equipment_contacts.glb", assets)).arrayBuffer(), "");
  const model = room.clone(true);
  const targets = installEquipmentContacts(model, manifest, pack.scene) as Map<string, Mesh>;
  const bounds = new Box3().setFromObject(targets.get("preptable-prep-4__table")!, true);
  const front = -bounds.max.z, rear = -bounds.min.z, spec = ARCHETYPE_CATALOG.optimus!;
  const x = bounds.getCenter(new Vector3()).x, y = front - spec.hull_half_wid_m - .001;
  const bindings = await initKitchenWasm();
  if (!bindings) throw new Error("The kitchen's compiled contact solver is required");
  const {WasmKitchenPhysics} = bindings;
  function impact(coefficient: number) {
    const native = new WasmKitchenPhysics();
    try {
      native.set_obstacles(Float64Array.of(1, bounds.min.x, front, bounds.max.x, rear, coefficient));
      native.set_contact_heights(Float64Array.of(spec.height_m), Float64Array.of(bounds.min.y));
      const body = Float64Array.of(1, x, y, 0, .8, .6, 0, spec.hull_half_len_m, spec.hull_half_wid_m,
        spec.mass_kg, spec.inertia_zz_kgm2, spec.wheelbase_m, spec.track_width_m, spec.com_height_m,
        x + 1, y + .5, 0, .8, .6, 0, 0);
      const step = () => native.step_fleet(manifest.room_shell.width_m, manifest.room_shell.depth_m, 1 / 120, false, body);
      const approach = step();
      expect(approach[20]).toBe(0);
      body.set(approach.subarray(0, 6), 1);
      const contact = step();
      expect(contact[20]).toBeGreaterThan(0);
      expect(contact[21]).toBeGreaterThan(0);
      expect(contact[22]).toBe(1);
      expect(contact[24]).toBeCloseTo(front, 5);
      expect(contact[4]).toBeLessThanOrEqual(0);
      return {tangentialSpeed: contact[3]!, tangentialImpulse: contact[25]!};
    } finally {
      native.free?.();
    }
  }
  // Hold the approach and body fixed, changing only the obstacle coefficient.
  const dry = impact(DRY_FLOOR_MU), low = impact(.035);
  expect(low.tangentialImpulse).toBeGreaterThan(0);
  expect(dry.tangentialImpulse).toBeGreaterThan(10 * low.tangentialImpulse);
  expect(dry.tangentialSpeed).toBeLessThan(low.tangentialSpeed - .30);
});

test("the prep sink retains its pitched receiving steel, open bowl, physical drain and fixed supply shank", async () => {
  const assets = new URL("../static/kitchen/", import.meta.url);
  const manifest = await Bun.file(new URL("assets/commissary_catering_3200.scene3d.v1.json", assets)).json();
  const pack = await new GLTFLoader().parseAsync(await Bun.file(new URL("fixtures/equipment_contacts.glb", assets)).arrayBuffer(), "");
  const targets = installEquipmentContacts(room.clone(true), manifest, pack.scene) as Map<string, Mesh>;
  const sink = targets.get("veg-sink-prep-1__sink")!, ray = new Raycaster();
  ray.layers.set(31);
  function hits(x: number, depth: number, y: number) {
    ray.set(sink.localToWorld(new Vector3(x, y, -depth)), new Vector3(0, -1, 0));
    return ray.intersectObject(sink, false).map(hit => sink.worldToLocal(hit.point).y);
  }
  const left = hits(.75, .21, 1.3)[0]!, centre = hits(.90, .21, 1.3)[0]!, right = hits(1.12, .21, 1.3)[0]!;
  expect(centre).toBeCloseTo(.920736, 5);
  expect((right - left) / .37).toBeCloseTo(.015 / .579, 5);
  expect(hits(.10, .34, 1.2)[0]).toBeCloseTo(.5824, 5);
  expect(hits(.335, .335, 1)[0]).toBeCloseTo(.5884, 5);
  expect(hits(.335, .698, 1.062).some(h => h >= 1.04 && h < 1.062)).toBe(true);
  expect(hits(.335, .448, 1.055)[0]).toBeCloseTo(1.052, 3);
});

test("a falling 3 mm probe hits wire at the pantry pickup level and clears the space between wires", async () => {
  const assets = new URL("../static/kitchen/", import.meta.url), model = room.clone(true);
  const manifest = await Bun.file(new URL("assets/commissary_catering_3200.scene3d.v1.json", assets)).json();
  const pack = await new GLTFLoader().parseAsync(await Bun.file(new URL("fixtures/equipment_contacts.glb", assets)).arrayBuffer(), "");
  const targets = installEquipmentContacts(model, manifest, pack.scene) as Map<string, Mesh>;
  const shelves = [...targets.keys()].filter(key => key.endsWith("__shelves"));
  expect(shelves).toHaveLength(4);
  const wireX = .022 + 17 * .0254, gapX = wireX + .0254 / 2;
  const ray = new Raycaster();
  ray.layers.set(31);
  ray.far = .08;
  model.updateMatrixWorld(true);
  for (const name of shelves) {
    const shelf = targets.get(name)!;
    const spec = manifest.fixtures.find((f: {gltf_node: string}) => f.gltf_node === shelf.name);
    const pickup = spec.sockets.find((s: {socket_id: string}) => s.socket_id === "pan_seat_mid").local_pos_m[2];
    for (const offset of [-.5, 0, .5, 1]) {
      const tier = pickup + offset;
      const hits = (x: number) => {
        ray.set(shelf.localToWorld(new Vector3(x, tier + .04, -.231)), new Vector3(0, -1, 0));
        return ray.intersectObject(shelf, false);
      };
      const top = shelf.worldToLocal(hits(wireX)[0]!.point).y;
      expect(Math.abs(top - tier)).toBeLessThan(.0006);
      expect(hits(gapX)).toHaveLength(0);
    }
  }
  const fixture = targets.get("shelving-pack-1__shelves")!.clone(), group = new Group();
  group.add(fixture);
  const world = new SpatialContactWorld();
  world.addFixturesFromGltf(group);
  world.registerAgent(vesselAgentDef("probe", [0, 0, 0], [{kind: "sphere", c: [0, 0, 0], r: .003}]));
  function fall(x: number) {
    const pose = (height: number) => {
      const p = fixture.localToWorld(new Vector3(x, height, -.231));
      return kitchenLocalPoseFromThreeMatrix(new Matrix4().makeTranslation(p.x, p.y, p.z));
    };
    return world.resolve([{id: "probe", root: {from: pose(.78), to: pose(.67)}, links: {}}]).agents.get("probe")!;
  }
  expect(fall(wireX).contacts.some(hit => hit.b.fixture === fixture.name)).toBe(true);
  expect(fall(gapX).fraction).toBe(1);
});

test("the four griddle zones share the fitted pan seat and the drawer pull stays on its own slide", async () => {
  const model = room.clone(true), assets = new URL("../static/kitchen/", import.meta.url);
  const manifest = await Bun.file(new URL("assets/commissary_catering_3200.scene3d.v1.json", assets)).json();
  const pack = await new GLTFLoader().parseAsync(await Bun.file(new URL("fixtures/equipment_contacts.glb", assets)).arrayBuffer(), "");
  const targets = installEquipmentContacts(model, manifest, pack.scene) as Map<string, Mesh>;
  const fixture = model.getObjectByName("fx_griddle_48_1")!;
  const plate = targets.get("griddle-48-1__chassis")!, drawer = targets.get("griddle-48-1__drawer")!;
  const spec = manifest.fixtures.find((f: {fixture_id: string}) => f.fixture_id === "griddle-48-1");
  const seat = spec.sockets.find((s: {socket_id: string}) => s.socket_id === "pan_seat_platen").local_pos_m;
  const ray = new Raycaster();
  ray.layers.set(31);
  model.updateMatrixWorld(true);
  for (let zone = 0; zone < 4; zone++) {
    const x = (zone + .5) * spec.local_extents_m[0] / 4;
    ray.set(fixture.localToWorld(new Vector3(x, seat[2] + .08, -seat[1])), new Vector3(0, -1, 0));
    const steel = ray.intersectObject(plate, false)[0]!;
    expect(fixture.worldToLocal(steel.point).y).toBeCloseTo(seat[2], 5);
  }
  const forward = new Vector3(0, 0, -1).transformDirection(fixture.matrixWorld);
  const pullDepth = (fromZ: number) => {
    ray.set(fixture.localToWorld(new Vector3(.178, .139, fromZ)), forward);
    return fixture.worldToLocal(ray.intersectObject(drawer, false)[0]!.point).z;
  };
  const shut = pullDepth(.06);
  expect(shut).toBeGreaterThan(-.022);
  expect(shut).toBeLessThan(-.004);
  drawer.position.z += .16;
  drawer.updateMatrixWorld(true);
  expect(pullDepth(.22) - shut).toBeCloseTo(.16, 6);
});

test("contact facets are fitted in the mechanical part's frame and invisible to the rendering camera", () => {
  const knob = room.getObjectByName("fx_range_6b_1_burner_knobs") as Mesh;
  expect(knob.isMesh).toBe(true);
  const owner = knob.clone(false), parent = knob.parent!;
  parent.add(owner);
  owner.position.set(0.14, 0.03, -0.02);
  owner.rotation.y = 0.12;
  owner.updateWorldMatrix(true, true);
  const xyz = knob.geometry.getAttribute("position"), point = new Vector3();
  const transform = owner.matrixWorld.clone().invert().multiply(knob.matrixWorld), bounds = new Box3();
  for (let i = 0; i < xyz.count; i++) bounds.expandByPoint(point.fromBufferAttribute(xyz, i).applyMatrix4(transform));
  const region = bounds.clone().expandByScalar(1e-6);
  region.max.x = bounds.getCenter(new Vector3()).x;
  const added = fitContactHardware(owner, [knob], region);
  expect(added).toBeGreaterThan(0);
  expect(added).toBeLessThan((knob.geometry.index?.count ?? xyz.count) / 3);
  expect(owner.layers.isEnabled(0)).toBe(false);
  expect(owner.layers.isEnabled(31)).toBe(true);
  const facets = owner.geometry.getAttribute("position");
  expect(facets.count).toBe(added * 3);
  for (let i = 0; i < facets.count; i++) {
    expect(region.clone().expandByScalar(1e-6).containsPoint(point.fromBufferAttribute(facets, i))).toBe(true);
  }
  expect(fitContactHardware(owner, [knob], region.translate(new Vector3(0, 5, 0)))).toBe(0);
  expect(owner.geometry.getAttribute("position")).toBe(facets);
  expect(owner.children).toHaveLength(0);
  owner.removeFromParent();
});
