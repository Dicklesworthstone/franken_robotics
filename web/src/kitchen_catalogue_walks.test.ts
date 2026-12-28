import {beforeAll, expect, test} from "bun:test";
import {Scene} from "three";
import {GLTFLoader} from "three/addons/loaders/GLTFLoader.js";
import {MeshoptDecoder} from "three/examples/jsm/libs/meshopt_decoder.module.js";
import metadata from "../static/kitchen/assets/commissary_catering_3200.site_metadata.json";
import scene from "../static/kitchen/assets/commissary_catering_3200.scene3d.v1.json";
import {addPack} from "./figures/three-kit";
import {initKitchenWasm} from "./kitchen/badas_edge";
import {KitchenCadFleet} from "./kitchen/body_mesh";
import {ARCHETYPE_CATALOG} from "./kitchen/frankensim_physics";
import {CommissaryFleetController, manifestFromKitchenFiles} from "./kitchen/lie_fleet";
import {ServiceContacts} from "./kitchen/meal_contacts";
import {cameraCommand} from "./kitchen/weighted_camera";

const at = (path: string) => new URL(`../static/${path}`, import.meta.url);
const room = structuredClone(scene);
let contacts: ServiceContacts;

beforeAll(async () => {
  expect((await initKitchenWasm())?.WasmKitchenPhysics).toBeDefined();
  addPack("g1", new Uint8Array(await Bun.file(at("figures/g1.bin")).arrayBuffer()), MeshoptDecoder);
  const loader = new GLTFLoader();
  const glb = async (path: string) => (await loader.parseAsync(await Bun.file(at(path)).arrayBuffer(), "")).scene;
  const model = await glb("kitchen/assets/commissary_catering_3200.glb");
  const {installEquipmentContacts} = await import(at("kitchen/equipment.mjs").href);
  installEquipmentContacts(model, room, await glb("kitchen/fixtures/equipment_contacts.glb"));
  const {createKitchenMovers, addRichKitchenProps} = await import(at("kitchen/kitchen_scene.mjs").href);
  const {width_m, depth_m, ceiling_height_m} = room.room_shell;
  contacts = new ServiceContacts(model, createKitchenMovers(model, room),
    addRichKitchenProps(new Scene(), width_m, depth_m, ceiling_height_m), room.fixtures);
}, 60_000);

// The page checks a robot's parts against each other as well as against the room, and holds the robot where two of them
// meet. Six robots a visitor can add had parts drawn so close that their first step ended in themselves, for good.
for (const id of Object.keys(ARCHETYPE_CATALOG)) {
  test(`${id} walks its patrol without running into itself`, () => {
    const fleet = new CommissaryFleetController(manifestFromKitchenFiles(metadata, room), "patrol"), cad = new KitchenCadFleet();
    fleet.routePatrolTraffic();
    const added = fleet.addRobot(id);
    for (const r of fleet.step(1 / 30, cameraCommand(null, 0)).robots) if (r.id !== added) fleet.removeRobot(r.id);
    fleet.setMotionAcceptance((a, b) => contacts.patrol(cad, a, b), {coldRoomDoors: false, articulatedRobots: true, movingFixtures: true});
    let metres = 0, last: {x: number; y: number} | undefined;
    const held = new Set<string>();
    for (let i = 0; i < 6 * 30; i++) {
      const state = fleet.step(1 / 30, cameraCommand(null, fleet.sim_time_s));
      const {x, y} = state.robots.find(r => r.id === added)!.pose_blender_m;
      if (last) metres += Math.hypot(x - last.x, y - last.y);
      last = {x, y};
      const own = contacts.last?.agents.get(added);
      if (!own || own.fraction >= 0.999) continue;
      for (const c of own.contacts) if (c.a.agent === added && c.b.agent === added) held.add(`${c.a.link} on ${c.b.link}`);
    }
    expect([...held]).toEqual([]);
    expect(metres).toBeGreaterThan(2);
  }, 60_000);
}
