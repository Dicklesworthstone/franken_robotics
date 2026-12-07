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
import { clearCabinetDoor, loadedCabinetBackstep, warmerPanSeat } from "./kitchen/meal_warmer";
import { KitchenStaffCrew, parseStaffManifest } from "./kitchen/kitchen_staff";
import { staffTrafficAgent } from "./kitchen/meal_traffic";
import { planarPose, type RigidPose, SpatialContactWorld } from "./kitchen/spatial_contacts";

const source = new URL("../static/kitchen/assets/", import.meta.url);
const doc = await Bun.file(new URL("commissary_catering_3200.scene3d.v1.json", source)).json();
const meta = await Bun.file(new URL("commissary_catering_3200.site_metadata.json", source)).json();
const { createKitchenMovers }: { createKitchenMovers: (room: Group, spec: unknown) => MovingFixtures } =
  await import(new URL("../kitchen_scene.mjs", source).href);
const dock = mealStations(doc.fixtures).warmer;

test("the prep cook can clear the actual holding door so the broccoli can hot-hold", async () => {
  const roomBytes = await Bun.file(new URL("commissary_catering_3200.glb", source)).arrayBuffer();
  const hardwareBytes = await Bun.file(new URL("../fixtures/equipment_contacts.glb", source)).arrayBuffer();
  const {installEquipmentContacts} = await import(new URL("../equipment.mjs", source).href);
  const rig = parseStaffManifest(await Bun.file(new URL("../staff/staff_rig_manifest.json", source)).json());
  const at = {x:11.91, y:10.41, yaw:0};
  async function openStation() {
    const loader = new GLTFLoader(), room = (await loader.parseAsync(roomBytes, "")).scene;
    installEquipmentContacts(room, doc, (await loader.parseAsync(hardwareBytes, "")).scene);
    const movers = createKitchenMovers(room, doc);
    const contacts = new ServiceContacts(room, movers, undefined, doc.fixtures);
    const door = movers.doors.find(h => h.hazard === "warmer_door")!;
    const fleet = new CommissaryFleetController(manifestFromKitchenFiles(meta, doc), "service");
    fleet.startServiceShift("human");
    const packet = fleet.snapshot(), bodies = new KitchenCadFleet(), dt = 1/30;
    const crew = new KitchenStaffCrew(rig);
    const tick = (open: boolean) => {
      const proposed = crew.propose(dt);
      contacts.resolve(bodies, packet, packet, proposed, () => {}, [], new Map(), dt, open ? ["warmer_door"] : []);
      for (const proposal of proposed) {
        crew.commitFraction(proposal.staff_id, contacts.last!.agents.get(proposal.staff_id)!.fraction);
      }
      return contacts.last!.agents.get(door.door.name)?.contacts.some(c => c.b.agent === "prep");
    };
    for (let i = 0; i < 120; i++) tick(true);
    expect(door.angle).toBeGreaterThan(2.8);
    crew.dispatch({staff_id:"prep", seq:1, preset:"p50", at, goal:at, activity:"walk"});
    return {tick, door:door.door, crew, contacts};
  }
  const occupied = await openStation();
  for (let i = 0; i < 120; i++) occupied.tick(false);
  expect(occupied.contacts.applianceHeat().holdingOn).toBe(false);
  expect(occupied.tick(false)).toBe(true);

  const clearing = await openStation();
  const cook = staffTrafficAgent(clearing.crew.frames()[0]!, "withdrawing");
  const xs = cook.footprint.map(p => p[0]), ys = cook.footprint.map(p => p[1]);
  const end = clearCabinetDoor(clearing.door, cook.position, dock.yaw, {id:cook.id,
    min_m:[Math.min(...xs), Math.min(...ys), 0], max_m:[Math.max(...xs), Math.max(...ys), 2]});
  // A cook already outside the arc never crosses the hinge to reach the opposite edge.
  const hinge = clearing.door.getWorldPosition(new Vector3());
  for (const side of [-1, 1]) {
    const x = hinge.x + side * 3, y = -hinge.z;
    expect(clearCabinetDoor(clearing.door, [x, y], dock.yaw, {
      id: cook.id, min_m: [x - .25, y - .25, 0], max_m: [x + .25, y + .25, 1.9],
    })).toEqual([x, y]);
  }
  clearing.crew.dispatch({staff_id:"prep", seq:2, goal:{x:end[0], y:end[1], yaw:at.yaw}, walk_facing_rad:at.yaw, activity:"walk"});
  for (let i = 0; i < 180; i++) clearing.tick(true);
  const root = clearing.crew.frames()[0]!.root;
  expect(Math.hypot(root.x - end[0], root.y - end[1])).toBeLessThan(.065);
  let contactsOnClosing = 0;
  for (let i = 0; i < 120; i++) if (clearing.tick(false)) contactsOnClosing++;
  expect(contactsOnClosing).toBe(0);
  expect(clearing.contacts.applianceHeat().holdingOn).toBe(true);
});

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
  // The P50 cook's recorded first turn caught the hotel on the cabinet jamb at chest height.
  const stance: [number, number] = [11.839092, 9.961486];
  const before = planarPose(12.317731, 10.128106, .574037, 1.098640);
  const turning = planarPose(12.335633, 10.041331, .440704, 1.098640);
  const jam = sweep(before, turning);
  expect(jam.fraction).toBeLessThan(.1);
  expect(jam.contacts[0]?.b.node).toBe("holding cabinet right insulated wall");
  const carried = pan.clone();
  carried.position.set(before.p[0], before.p[2], -before.p[1]);
  carried.rotation.y = .574037;
  const envelope = new Box3().setFromObject(carried, true);
  const reach = Math.hypot(
    Math.max(Math.abs(envelope.min.x - stance[0]), Math.abs(envelope.max.x - stance[0])),
    Math.max(Math.abs(-envelope.min.z - stance[1]), Math.abs(-envelope.max.z - stance[1])),
  );
  const cabinetBox = fleet.map.static_aabbs.find(f => f.id === dock.fixture)!;
  const retreatM = loadedCabinetBackstep(stance, dock.yaw, cabinetBox, reach);
  const backed = (pose: RigidPose): RigidPose => ({
    p: [pose.p[0] - retreatM * Math.cos(dock.yaw), pose.p[1] - retreatM * Math.sin(dock.yaw), pose.p[2]], q: pose.q,
  });
  expect(retreatM).toBeGreaterThan(.055);
  expect(sweep(before, backed(before)).fraction).toBe(1);
  expect(sweep(backed(before), backed(turning)).fraction).toBe(1);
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
