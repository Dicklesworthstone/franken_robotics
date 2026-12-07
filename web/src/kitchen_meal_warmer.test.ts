import { expect, test } from "bun:test";
import { Box3, type Group, Object3D, Raycaster, Vector3 } from "three";
import { GLTFLoader } from "three/addons/loaders/GLTFLoader.js";
import { fitBroccoliCombi } from "./kitchen/meal_combi";
import { KitchenCadFleet } from "./kitchen/body_mesh";
import { CommissaryFleetController, manifestFromKitchenFiles } from "./kitchen/lie_fleet";
import { type MovingFixtures, ServiceContacts, visibleSolids } from "./kitchen/meal_contacts";
import { mealStations } from "./kitchen/meal_service";
import { fitSideCookBail } from "./kitchen/meal_side_finish";
import { broccoliCargoMesh } from "./kitchen/meal_side_props";
import { warmerPanSeat } from "./kitchen/meal_warmer";
import { planarPose, type RigidPose, SpatialContactWorld } from "./kitchen/spatial_contacts";

const source = new URL("../static/kitchen/assets/", import.meta.url);
const doc = await Bun.file(new URL("commissary_catering_3200.scene3d.v1.json", source)).json();
const meta = await Bun.file(new URL("commissary_catering_3200.site_metadata.json", source)).json();
const { createKitchenMovers }: { createKitchenMovers: (room: Group, spec: unknown) => MovingFixtures } =
  await import(new URL("../kitchen_scene.mjs", source).href);
const dock = mealStations(doc.fixtures).warmer;

test("the original holding cabinet closes over a full hotel pan on attached slides behind its original handle", async () => {
  const bytes = await Bun.file(new URL("commissary_catering_3200.glb", source)).arrayBuffer();
  const room = (await new GLTFLoader().parseAsync(bytes, "")).scene,
    cabinet = room.getObjectByName("fx_holding_cab_1")!;
  const door = cabinet.getObjectByName("fx_holding_cab_1_door")!;
  const outer = new Box3().setFromObject(cabinet, true), initial = door.quaternion.clone();
  fitBroccoliCombi(room);
  const count = cabinet.children.length;
  fitBroccoliCombi(room);
  expect(cabinet.children.length).toBe(count);
  expect(door.quaternion.equals(initial)).toBe(true);
  const fitted = new Box3().setFromObject(cabinet, true);
  expect(fitted.min.distanceTo(outer.min)).toBeLessThan(.00001);
  expect(fitted.max.distanceTo(outer.max)).toBeLessThan(.00001);
  const pan = broccoliCargoMesh("side-pan");
  fitSideCookBail(pan, "pan");
  warmerPanSeat(pan, dock);
  room.add(pan);
  room.updateMatrixWorld(true);
  const x = pan.position.x, z = pan.position.z, y = pan.position.y;
  const ray = (p: Vector3, d: Vector3, far: number, root: Object3D = cabinet) =>
    new Raycaster(p, d, 0, far).intersectObject(root, true)[0];
  const inward = new Vector3(1, 0, 0), outside = new Vector3(x - .75, y + .18, z);
  expect(ray(outside, inward, 1.2)?.object.name).toContain("cabinet_door");
  const shell = pan.getObjectByName("hotel-pan")!, panBounds = new Box3().setFromObject(shell, true);
  const closed = new Box3().setFromObject(door, true);
  expect(panBounds.min.x - closed.max.x).toBeGreaterThan(.015);
  function sweep(from: RigidPose, to: RigidPose) {
    const world = new SpatialContactWorld();
    world.addFixturesFromGltf(room, { skip: (node) => node === pan });
    world.registerAgent({
      id: "hot-pan",
      kind: "vessel",
      links: [{ id: "steel and florets", shapes: visibleSolids(pan) }],
    });
    world.setAgentPose("hot-pan", from);
    return world.resolve([{ id: "hot-pan", root: { from, to }, links: {} }]).agents.get("hot-pan")!;
  }
  const transit = planarPose(x, -z, dock.yaw, y + .055), apron = planarPose(x - .70, -z, dock.yaw, y + .055);
  const blocked = sweep(apron, transit);
  expect(blocked.fraction).toBeLessThan(.8);
  expect(blocked.contacts[0]?.b.node).toContain("cabinet_door");
  const { installEquipmentContacts } = await import(new URL("../static/kitchen/equipment.mjs", import.meta.url).href);
  const hardware = await Bun.file(new URL("../static/kitchen/fixtures/equipment_contacts.glb", import.meta.url)).arrayBuffer();
  installEquipmentContacts(room, doc, (await new GLTFLoader().parseAsync(hardware, "")).scene);
  const movers = createKitchenMovers(room, doc);
  const contacts = new ServiceContacts(room, movers, undefined, doc.fixtures);
  const fleet = new CommissaryFleetController(manifestFromKitchenFiles(meta, doc), "service");
  fleet.startServiceShift("human");
  const packet = fleet.snapshot(), empty = new KitchenCadFleet();
  for (let i = 0; i < 100; i++) {
    contacts.resolve(empty, packet, packet, [], () => {}, [], new Map(), 1 / 30, ["warmer_door"]);
  }
  const leaf = movers.doors.find((h) => h.door === door)!;
  // The installed neighboring warmer's latch stops the original 175° door at about 162°.
  expect(leaf.angle).toBeGreaterThan(2.8);
  expect(leaf.angle).toBeLessThan(2.85);
  expect(contacts.last?.agents.get(door.name)?.contacts[0]?.b.fixture).toBe("fx_holding_cab_2");
  room.updateMatrixWorld(true);
  expect(ray(outside, inward, 1.4)?.object.name).toBe("holding cabinet insulated back");
  expect(sweep(apron, transit).fraction).toBe(1);
  const landed = sweep(transit, planarPose(x, -z, dock.yaw, y - .04));
  expect(landed.fraction).toBeGreaterThan(.45);
  expect(landed.fraction).toBeLessThan(.7);
  expect(landed.contacts[0]?.b.node).toBe("holding pan slide");
  expect(landed.contacts[0]!.normal[2]).toBeGreaterThan(.98);
  expect(landed.root.p[2]).toBeCloseTo(y, 2);
  const centre = new Vector3(x, y + .10, z);
  for (const dir of [-1, 1]) {
    const wallHit = ray(centre, new Vector3(0, 0, dir), .55);
    expect(wallHit?.object.name).toContain("insulated wall");
    for (const forward of [-.10, .10]) {
      const point = new Vector3(x + forward, y + .10, z + dir * .211), down = new Vector3(0, -1, 0);
      const support = ray(point, down, .17);
      expect(support?.object.name).toBe("holding pan slide");
      expect(support!.point.y).toBeCloseTo(panBounds.min.y, 5);
      expect(ray(point, down, .17, shell)).toBeDefined();
    }
  }
  const openStop = leaf.angle;
  for (let i = 0; i < 120; i++) {
    contacts.resolve(empty, packet, packet, [], () => {}, [], new Map(), 1 / 30, []);
  }
  expect(leaf.angle).toBeLessThan(.005);
  expect(contacts.applianceHeat().holdingOn).toBe(true);
  expect(ray(outside, inward, 1.2)?.object.name).toContain("cabinet_door");
  for (let i = 0; i < 100; i++) {
    contacts.resolve(empty, packet, packet, [], () => {}, [], new Map(), 1 / 30, ["warmer_door"]);
  }
  expect(leaf.angle).toBeCloseTo(openStop, 5);
  expect(contacts.last?.agents.get(door.name)?.contacts[0]?.b.fixture).toBe("fx_holding_cab_2");

  // The same full-size pan left halfway out of the rack genuinely blocks the reverse swing.
  const halfway = broccoliCargoMesh("side-pan");
  fitSideCookBail(halfway, "pan");
  warmerPanSeat(halfway, dock);
  halfway.position.x -= .30;
  halfway.updateMatrixWorld(true);
  const inDoorway = [{id: "GN-in-doorway", mesh: halfway, holder: null}];
  for (let i = 0; i < 120; i++) {
    contacts.resolve(empty, packet, packet, [], () => {}, inDoorway, new Map(), 1 / 30, []);
  }
  expect(leaf.angle).toBeGreaterThan(.2);
  expect(leaf.angle).toBeLessThan(openStop - .2);
  expect(contacts.applianceHeat().holdingOn).toBe(false);
  expect(contacts.last?.agents.get(door.name)?.contacts.some(c => c.b.fixture === "vessel:GN-in-doorway")).toBe(true);
});
