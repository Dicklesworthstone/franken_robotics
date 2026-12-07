import { expect, test } from "bun:test";
import { Box3, BoxGeometry, type Group, Mesh, Raycaster, Scene, Vector3 } from "three";
import { GLTFLoader } from "three/addons/loaders/GLTFLoader.js";
import { KitchenCadFleet } from "./kitchen/body_mesh";
import { CommissaryFleetController, manifestFromKitchenFiles } from "./kitchen/lie_fleet";
import { type MovingFixtures, ServiceContacts } from "./kitchen/meal_contacts";
import type { PhysicalProp } from "./kitchen/meal_props";

test("the physical spare cookware rests on GLB shelves and leaves both worktops clear", async () => {
  const assets = new URL("../static/kitchen/assets/commissary_catering_3200.glb", import.meta.url);
  const room = (await new GLTFLoader().parseAsync(await Bun.file(assets).arrayBuffer(), "")).scene;
  const scene = new Scene();
  const { addRichKitchenProps } = await import(
    new URL("../static/kitchen/kitchen_scene.mjs", import.meta.url).href
  );
  const equipment: Group = addRichKitchenProps(scene, 15.24, 19.507, 3.658);
  scene.add(room);
  scene.updateMatrixWorld(true);
  const pieces = equipment.children.filter((node) => node.name.startsWith("spare-"));
  expect(pieces.length).toBe(14);
  const checked = new Map<string, Box3>();
  for (const piece of pieces) {
    const bounds = new Box3().setFromObject(piece), table = piece.name.split("-").at(-1);
    const support = piece.name.includes("-lid-")
      ? equipment.getObjectByName("spare-pot-" + table)
      : piece.name.includes("-knob-")
      ? equipment.getObjectByName("spare-pot-lid-" + table)
      : room.getObjectByName("fx_preptable_prep_" + table);
    expect(support).toBeDefined();
    const origin = bounds.getCenter(new Vector3());
    origin.y = bounds.min.y + 0.008;
    const ray = new Raycaster(origin, new Vector3(0, -1, 0), 0, 0.015);
    const [hit] = ray.intersectObject(support!, true);
    expect(hit, piece.name + " needs its named support").toBeDefined();
    expect(Math.abs(hit!.point.y - bounds.min.y)).toBeLessThan(0.0002);
    expect(bounds.max.y).toBeLessThan(0.874); // Underside of the worktop
    for (const [name, other] of checked) {
      const depth = bounds.clone().intersect(other).getSize(new Vector3());
      expect(Math.min(depth.x, depth.y, depth.z), piece.name + " intersects " + name).toBeLessThan(0.0002);
    }
    checked.set(piece.name, bounds);
  }
});

test("the combi controls sit on the oven and its handle follows the opening door", async () => {
  const base = "../static/kitchen/assets/commissary_catering_3200.";
  const glb = Bun.file(new URL(base + "glb", import.meta.url));
  const room = (await new GLTFLoader().parseAsync(await glb.arrayBuffer(), "")).scene;
  const manifest = await Bun.file(new URL(base + "scene3d.v1.json", import.meta.url)).json();
  const { createKitchenMovers, addRichKitchenProps } = await import(
    new URL("../static/kitchen/kitchen_scene.mjs", import.meta.url).href
  );
  const scene = new Scene(), equipment = addRichKitchenProps(scene, 15.24, 19.507, 3.658);
  scene.add(room);
  scene.updateMatrixWorld(true);
  // A hand approaching the oven from the aisle used to hit a second faceplate in mid-air.
  for (const [height, z] of [[1.435, -10.85], [1.08, -10.52]]) {
    const ray = new Raycaster(new Vector3(13.9, height, z!), new Vector3(1, 0, 0), 0, 0.46);
    expect(ray.intersectObject(equipment, true)).toHaveLength(0);
  }
  const movers = createKitchenMovers(room, manifest);
  const contacts = new ServiceContacts(room, movers, equipment, manifest.fixtures);
  expect(contacts.applianceHeat()).toEqual({ steamOn: true, holdingOn: true });
  const oven = room.getObjectByName("fx_combi_rollin_1")!;
  const door = oven.getObjectByName("fx_combi_rollin_1_cavity_door")!;
  const screen = oven.children.find((n) => n instanceof Mesh && n.material.name === "digital_led_green");
  const latch = door.children.find((n) => n instanceof Mesh && n.material.name === "polymer_handle_dark");
  expect(screen).toBeDefined();
  expect(latch).toBeDefined();
  const center = (node: typeof door) => new Box3().setFromObject(node, true).getCenter(new Vector3());
  const fixed = center(screen!), closed = center(latch!);
  movers.updateHazards(null, 1, ["combi_door"]);
  expect(contacts.applianceHeat()).toEqual({ steamOn: false, holdingOn: true });
  room.updateMatrixWorld(true);
  expect(center(screen!).distanceTo(fixed)).toBeLessThan(1e-6);
  expect(center(latch!).distanceTo(closed)).toBeGreaterThan(0.5);
  movers.updateHazards(null, 2, ["warmer_door"]);
  expect(contacts.applianceHeat()).toEqual({ steamOn: true, holdingOn: false });
});

test("the actual cam door rises, stops against a solid in mid-air and clears after removal", async () => {
  const file = (name: string) =>
    Bun.file(new URL("../static/kitchen/assets/commissary_catering_3200." + name, import.meta.url));
  const model = (await new GLTFLoader().parseAsync(await file("glb").arrayBuffer(), "")).scene;
  const manifest = await file("scene3d.v1.json").json(), site = await file("site_metadata.json").json();
  const source = new URL("../static/kitchen/kitchen_scene.mjs", import.meta.url).href;
  const { createKitchenMovers }: {
    createKitchenMovers: (group: Group, manifest: unknown) => MovingFixtures;
  } = await import(source);
  const scene = new Scene(), movers = createKitchenMovers(model, manifest);
  scene.add(model, movers.rack);
  const contacts = new ServiceContacts(model, movers, undefined, manifest.fixtures);
  const ctrl = new CommissaryFleetController(manifestFromKitchenFiles(site, manifest), "service");
  ctrl.startServiceShift("human");
  const frame = ctrl.snapshot(), cad = new KitchenCadFleet();
  const gate = movers.doors.find((h) => h.door.name.includes("cooler"))!;
  const restY = gate.door.position.y;
  function step(open: boolean, solids: PhysicalProp[] = []) {
    contacts.resolve(cad, frame, frame, [], () => {}, solids, new Map(), 1 / 30, open ? ["walkin_door"] : []);
  }
  let halfway: Vector3 | undefined;
  for (let i = 0; i < 60; i++) {
    step(true);
    if (gate.angle > 0.85 && !halfway) {
      halfway = new Box3().setFromObject(gate.door, true).getCenter(new Vector3());
    }
  }
  expect(gate.angle).toBeGreaterThan(1.85);
  expect(gate.door.position.y - restY).toBeCloseTo(0.024 * gate.angle / Math.PI, 7);
  for (let i = 0; i < 70; i++) step(false);
  expect(gate.angle).toBeLessThan(0.001);
  const occluder = new Mesh(new BoxGeometry(0.14, 0.16, 0.12));
  occluder.position.copy(halfway!);
  scene.add(occluder);
  occluder.updateMatrixWorld();
  expect(occluder.position.y).toBeGreaterThan(0.5);
  const solids = [{ id: "suspended-case", holder: null, mesh: occluder }];
  for (let i = 0; i < 45; i++) step(true, solids);
  const blocked = gate.angle;
  expect(blocked).toBeGreaterThan(0.1);
  expect(blocked).toBeLessThan(1.4);
  expect(
    contacts.last!.agents.get(gate.door.name)!.contacts.some((c) => c.b.fixture === "vessel:suspended-case"),
  ).toBe(true);
  for (let i = 0; i < 25; i++) step(true, solids);
  expect(gate.angle).toBeCloseTo(blocked, 5);
  for (let i = 0; i < 60; i++) step(true);
  expect(gate.angle).toBeGreaterThan(1.85);
}, 30000);
