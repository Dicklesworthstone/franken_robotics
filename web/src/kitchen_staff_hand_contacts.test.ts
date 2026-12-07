import { expect, test } from "bun:test";
import { GLTFLoader } from "three/addons/loaders/GLTFLoader.js";
import { KitchenCadFleet } from "./kitchen/body_mesh";
import { KitchenStaffCrew, parseStaffManifest, STAFF_PRESETS } from "./kitchen/kitchen_staff";
import { CommissaryFleetController } from "./kitchen/lie_fleet";
import { ServiceContacts } from "./kitchen/meal_contacts";
import { handModel } from "./kitchen/staff_hand_contacts";
import { quatAngle, staffProposal, transformPoint, type Vec3 } from "./kitchen/spatial_contacts";

const base = new URL("../static/kitchen/", import.meta.url);
const read = (name: string) => Bun.file(new URL(name, base));
const rig = parseStaffManifest(await read("staff/staff_rig_manifest.json").json());

test("each cohort's palm and finger contacts use the joints of its own published kitchen-lab skin", async () => {
  for (const preset of STAFF_PRESETS) {
    const bytes = await read("staff/" + preset + ".glb").arrayBuffer();
    const n = new DataView(bytes).getUint32(12, true);
    const gltf = JSON.parse(new TextDecoder().decode(new Uint8Array(bytes, 20, n))) as {
      nodes: { name: string; translation?: number[]; children?: number[] }[];
    };
    const parts = handModel(preset).bones;
    expect(parts).toHaveLength(32);
    for (const part of parts) {
      const i = gltf.nodes.findIndex((node) => node.name === part.name);
      const node = gltf.nodes[i]!, origin = node.translation!;
      expect(gltf.nodes.find((p) => p.children?.includes(i))!.name).toBe(part.parent);
      const [x, y, z] = part.origin;
      expect(Math.hypot(x - origin[0]!, y + origin[2]!, z - origin[1]!)).toBeLessThan(1e-6);
      expect(part.vertices.length).toBeGreaterThan(8);
    }
  }
});

test("the original counter arrests the P50's index fingertip during a turn; walking with aisle clearance passes", async () => {
  const room =
    (await new GLTFLoader().parseAsync(await read("assets/commissary_catering_3200.glb").arrayBuffer(), ""))
      .scene;
  const fitted = (await new GLTFLoader().parseAsync(await read("fixtures/equipment_contacts.glb").arrayBuffer(), "")).scene;
  const { installEquipmentContacts } = await import(new URL("../static/kitchen/equipment.mjs", import.meta.url).href);
  const equipment = installEquipmentContacts(room, await read("assets/commissary_catering_3200.scene3d.v1.json").json(), fitted);
  expect(equipment.get("preptable-prep-4__table").geometry.getAttribute("position").count).toBeGreaterThan(30000);
  const contact = new ServiceContacts(room), cad = new KitchenCadFleet();
  const fleet = new CommissaryFleetController(undefined, "service");
  fleet.startServiceShift("human");
  const packet = fleet.snapshot(), dt = 1 / 32, id = "chef-prep";
  function cross(y: number) {
    const crew = new KitchenStaffCrew(rig);
    const at = { x: 4.281, y, yaw: Math.PI / 2 }, goal = { x: 5.265, y, yaw: Math.PI / 2 };
    crew.dispatch({
      staff_id: id,
      preset: "p50",
      seq: 1,
      activity: "prep",
      at,
      goal: at,
      work_point: { x: 4.281, y: 13.99, z: 1.08 },
      gesture: "touch",
    });
    for (let j = 0; j < 100; j++) crew.step(dt);
    crew.dispatch({
      staff_id: id,
      seq: 2,
      activity: "prep",
      goal,
      gesture: "touch",
      work_point: { x: 5.265, y: 13.632, z: 1.156 },
      left_work_point: { x: 5.3245, y: 13.632, z: 1.156 },
    });
    let blocked = false, shortSteps = 0;
    for (let j = 0; j < 180; j++) {
      const motion = crew.propose(dt);
      contact.resolve(cad, packet, packet, motion, () => {}, [], new Map(), dt, [], undefined, {
        pose: (worker, f) => crew.previewFraction(worker, f), physical: () => [],
      });
      const accepted = contact.last!.agents.get(id)!;
      const stopped = accepted.fraction === 0 &&
        accepted.contacts.some((c) => c.a.link === "index_03_L" && c.b.fixture === "fx_preptable_prep_4");
      if (stopped) {
        const before = motion[0]!.hands!.from;
        crew.commitFraction(id, 0);
        expect(crew.propose(dt)[0]!.hands!.from).toEqual(before);
        blocked = true;
        break;
      }
      crew.commitFraction(id, accepted.fraction);
      if (accepted.fraction > 0 && accepted.fraction < 1) {
        shortSteps++;
        const next = crew.propose(dt)[0]!;
        const body = staffProposal(next);
        const distance = (p: Vec3, q: Vec3) => Math.hypot(p[0] - q[0], p[1] - q[1], p[2] - q[2]);
        expect(distance(accepted.root.p, body.root.from.p)).toBeLessThan(1e-9);
        expect(quatAngle(accepted.root.q, body.root.from.q)).toBeLessThan(1e-8);
        for (const [link, last] of Object.entries(accepted.links)) {
          const hand = next.hands!.from[link];
          if (hand) {
            expect(distance(last.p, hand.p)).toBeLessThan(1e-8);
            expect(quatAngle(last.q, hand.q)).toBeLessThan(1e-8);
          } else {
            const p = body.links[link]!.from;
            expect(distance(last.p, p.p)).toBeLessThan(1e-8);
            // A capsule is invariant to a twist about its own z axis.
            expect(distance(transformPoint(last, [0, 0, 1]), transformPoint(p, [0, 0, 1]))).toBeLessThan(1e-8);
          }
        }
        expect(accepted.contacts.length).toBeGreaterThan(0);
      }
    }
    const x = crew.frames()[0]!.root.x;
    contact.resolve(cad, packet, packet, [], () => {}, [], new Map(), dt, []);
    expect(contact.world.hasAgent(id)).toBe(false);
    return { x, blocked, shortSteps };
  }
  const corner = cross(13.4306), grazing = cross(13.4375), aisle = cross(13.35);
  expect(corner.blocked).toBe(true);
  expect(grazing.shortSteps).toBeGreaterThan(0);
  expect(grazing.blocked).toBe(true);
  expect(grazing.x).toBeLessThan(4.31);
  expect(corner.x).toBeLessThan(4.31);
  expect(aisle.blocked).toBe(false);
  expect(aisle.x).toBeGreaterThan(5.23);
});
