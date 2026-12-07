import { expect, test } from "bun:test";
import { Box3, BoxGeometry, type Group, Mesh, Scene, Vector3 } from "three";
import { GLTFLoader } from "three/addons/loaders/GLTFLoader.js";
import { KitchenCadFleet } from "./kitchen/body_mesh";
import { CommissaryFleetController, manifestFromKitchenFiles } from "./kitchen/lie_fleet";
import { type MovingFixtures, ServiceContacts } from "./kitchen/meal_contacts";
import type { PhysicalProp } from "./kitchen/meal_props";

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
