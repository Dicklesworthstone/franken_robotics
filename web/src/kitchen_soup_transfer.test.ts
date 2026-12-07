import { expect, test } from "bun:test";
import { Group, Scene, Vector3 } from "three";
import { GLTFLoader } from "three/addons/loaders/GLTFLoader.js";
import * as engine from "../static/kitchen/thermal/fs_kitchen_engine.js";
import { KitchenCadFleet } from "./kitchen/body_mesh";
import { KitchenStaffCrew, parseStaffManifest } from "./kitchen/kitchen_staff";
import { CommissaryFleetController, manifestFromKitchenFiles } from "./kitchen/lie_fleet";
import { type MovingFixtures, ServiceContacts } from "./kitchen/meal_contacts";
import { KitchenWalkMap } from "./kitchen/meal_navigation";
import { stockpotOpening } from "./kitchen/meal_pour";
import { MealProps } from "./kitchen/meal_props";
import { KitchenMealService, mealStations, type MealWorker } from "./kitchen/meal_service";
import { measureKitchenLab } from "./kitchen/meal_thermal";
import { kitchenLocalPoseFromThreeMatrix, planarPose } from "./kitchen/spatial_contacts";

const dir = new URL("../static/kitchen/", import.meta.url);
const data = (p: string) => Bun.file(new URL(p, dir));
const loader = new GLTFLoader();
const model = async (p: string) => (await loader.parseAsync(await data(p).arrayBuffer(), "")).scene;
const manifest = await data("assets/commissary_catering_3200.scene3d.v1.json").json();
const st = mealStations(manifest.fixtures),
  rig = parseStaffManifest(await data("staff/staff_rig_manifest.json").json());
const room = manifestFromKitchenFiles(
  await data("assets/commissary_catering_3200.site_metadata.json").json(),
  manifest,
);
engine.initSync({ module: await data("thermal/fs_kitchen_engine_bg.wasm").arrayBuffer() });
const lab = measureKitchenLab(engine);
const kitchenScene: {
  createKitchenMovers: (g: Group, m: unknown) => MovingFixtures;
  addRichKitchenProps: (s: Scene, w: number, d: number, h: number) => Group;
} = await import(new URL("kitchen_scene.mjs", dir).href);
const walk = new KitchenWalkMap(room.room_width_m, room.room_depth_m, room.static_aabbs, 0.30, 1.85);
function thermalJ(b: KitchenMealService) {
  return ([[b.soupKettle, 2.2], [b.soupLadle, 0.18], [b.soupHotel, 0.65]] as const).reduce(
    (j, [pot, steel]) => {
      return j + (steel * 500 + pot.foodKg * 3600 + pot.waterKg * 4184) * pot.temperatureC;
    },
    0,
  );
}

for (const [preset, slidePan] of [["p50", false], ["p95", false], ["p50", true]] as const) {
  const title = slidePan
    ? "moving the hotel after release spills the airborne soup and its heat"
    : preset + " weighs and probes one accepted soup stroke in the furnished kitchen";
  test(title, async () => {
    const b = new KitchenMealService(st, lab, "human");
    const worker: MealWorker = {
      id: preset === "p50" ? "chef-prep" : "chef-line",
      role: "cook",
      position: [0, 0],
      atDock: () => true,
      handReady: (a) => a.id !== "probe",
    };
    for (let s = 0; s < 16000 && b.assignments.get(worker.id)?.id !== "probe"; s++) b.advance(1, [worker]);
    const a = b.assignments.get(worker.id)!;
    expect(a.id).toBe("probe");
    const props = await MealProps.load(st, (id) => model("meal/" + id + ".glb"));
    props.accept("base", planarPose(14.557403, 7.825395, 0, 0.914375));
    props.accept("beans", planarPose(14.560291, 8.563998, 0, 0.914375));
    props.accept("dry-pasta", planarPose(14.560326, 9.533988, 0, 0.914375));
    props.vegetablePour.stockEmpty();
    props.soupAdditions.stockEmpty();
    props.accept("produce", props.vegetablePour.parkedPose());
    props.update(b);
    const opening = stockpotOpening(props.physical(b).find((p) => p.id === "stockpot-soup")!.mesh, "20qt");
    const transfer = props.soupTransfer,
      kitchen = await model("assets/commissary_catering_3200.glb"),
      sh = manifest.room_shell;
    const hotel = props.physical(b).find((p) => p.id === "soup-pan")!.mesh;
    const originalHotel = kitchenLocalPoseFromThreeMatrix(hotel.matrixWorld);
    const contacts = new ServiceContacts(
      kitchen,
      kitchenScene.createKitchenMovers(kitchen, manifest),
      kitchenScene.addRichKitchenProps(new Scene(), sh.width_m, sh.depth_m, sh.ceiling_height_m),
      manifest.fixtures,
    );
    const cad = new KitchenCadFleet(), fleet = new CommissaryFleetController(room, "service");
    fleet.startServiceShift("human");
    const packet = fleet.snapshot(), crew = new KitchenStaffCrew(rig), d = st.soup;
    const dx = Math.cos(d.yaw), dy = Math.sin(d.yaw), dt = 1 / 30;
    const initialFood = b.soupKettle.foodKg,
      initialWater = b.soupKettle.waterKg,
      sourceC = b.soupKettle.temperatureC;
    const initialHeat = thermalJ(b);
    let last = "",
      seq = 0,
      stage = 0,
      same = 0,
      submerged = false,
      airborne = false,
      blocked = 0,
      obstacleUp = false;
    let slide = 0, moveReceiver = false;
    let previous = transfer.snapshot();
    for (let tick = 0; tick < 7000; tick++) {
      if (moveReceiver) {
        // A 0.7 m/s slide along the supporting griddle begins after release.
        slide = Math.min(0.145, slide + 0.7 * dt);
        const [x, y, z] = originalHotel.p;
        props.accept("soup-pan", { p: [x, y + slide, z], q: originalHotel.q });
      }
      const plan = transfer.plan(b, a, preset)!;
      const key = plan.key + "/" + stage, aim = plan.target.clone(), seat = plan.stancePoint;
      let x = 0, y = 0;
      for (let r = 0.36; r < 1.05; r += 0.025) {
        x = seat.x - r * dx;
        y = -seat.z - r * dy;
        if (walk.clear([x, y], [x, y])) break;
      }
      if (stage < 2) {
        aim.y += 0.14;
        if (stage === 0) {
          aim.x = x + 0.20 * dx;
          aim.z = -y - 0.20 * dy;
        }
      }
      if (key !== last) {
        crew.dispatch({
          staff_id: worker.id,
          preset,
          seq: ++seq,
          ...(seq === 1 ? { at: { x: x - 0.70 * dx, y: y - 0.70 * dy, yaw: d.yaw } } : {}),
          goal: { x, y, yaw: d.yaw },
          walk_facing_rad: d.yaw,
          activity: "prep",
          carry_hand: plan.held ? "right" : "both",
          free_hand: "tuck",
          gesture: plan.gesture,
          work_point: { x: aim.x, y: -aim.z, z: aim.y },
        });
        same = 0;
        last = key;
      }
      const motions = crew.propose(dt);
      contacts.resolve(
        cad,
        packet,
        packet,
        motions,
        () => {},
        props.physical(b, motions),
        new Map([[worker.id, plan.toolId]]),
        dt,
        [],
      );
      const result = contacts.last!.agents.get(worker.id)!;
      const carried = result.carried[plan.toolId];
      if (carried) props.accept(plan.toolId, carried);
      crew.commitFraction(worker.id, result.fraction);
      const frame = crew.frames()[0]!, hand = frame.sockets.pinch_grip_R;
      const realHand = new Vector3(hand[0], hand[2], -hand[1]);
      if (stage < 2 && realHand.distanceTo(aim) < 0.065) stage++;
      const r = transfer.observe(b, a, frame, dt)!;
      expect(b.receiveSoupLadle(worker.id, r)).toBe(true);
      expect(r.scoopedKg).toBeCloseTo(
        r.returnedKg + r.spilledKg + r.depositedKg + r.carriedKg + r.airborneKg,
        9,
      );
      // A second poll of one accepted frame cannot credit another sample or another scoop.
      expect(transfer.observe(b, a, frame, dt)).toEqual(r);
      submerged ||= r.tipImmersionM >= 0.012;
      airborne ||= r.airborneKg > 0;
      if (slidePan && r.carriedKg < 1e-8 && r.airborneKg > 0.001) moveReceiver = true;
      if (!obstacleUp && r.phase === "dip") {
        // Insert a removable steel guard across the clear stockpot mouth from above.
        const center = opening.mouth;
        contacts.world.addFixture("soup-test-lid", [{
          shape: {
            kind: "cylinder",
            rTop: 0.155,
            rBottom: 0.155,
            halfHeight: 0.003,
            c: [center.x, -center.z, center.y + 0.005],
          },
        }]);
        obstacleUp = true;
      }
      if (
        obstacleUp && blocked < 5 && result.fraction < 0.001 &&
        result.contacts.some((c) => c.b.fixture === "soup-test-lid")
      ) {
        expect(r.scoopedKg).toBe(0);
        expect(r.probeC).toBe(null);
        if (++blocked === 5) contacts.world.removeFixture("soup-test-lid");
      }
      if (
        r.phase !== previous.phase || r.scoopedKg !== previous.scoopedKg ||
        r.depositedKg !== previous.depositedKg
      ) same = 0;
      previous = r;
      if (++same > 300) {
        throw new Error(
          JSON.stringify({
            preset,
            key,
            root: frame.root,
            gap: aim.distanceTo(realHand),
            target: aim.toArray(),
            contacts: result.contacts.slice(0, 2),
            r,
          }),
        );
      }
      if (slidePan ? moveReceiver && !r.airborneKg : r.phase === "right" && r.strokes === 1) break;
    }
    const r = transfer.snapshot();
    if (slidePan) {
      expect(slide).toBeGreaterThan(0.04);
      expect(r.spilledKg).toBeGreaterThan(0.001);
      expect(b.spilledSoupHeatJ).toBeGreaterThan(0);
    } else {
      expect(r.phase).toBe("right");
      expect(r.spilledKg).toBe(0);
    }
    expect(blocked).toBe(5);
    expect(submerged && airborne).toBe(true);
    expect(r.probeC!).toBeGreaterThanOrEqual((165 - 32) * 5 / 9);
    expect(r.probeC!).toBeLessThanOrEqual(sourceC);
    expect(r.scoopedKg).toBeGreaterThan(0.200);
    expect(r.scoopedKg).toBeLessThan(0.237);
    expect(r.depositedKg + r.spilledKg).toBeCloseTo(r.scoopedKg, 9);
    expect(r.returnedKg + r.airborneKg + r.carriedKg).toBeLessThan(1e-8);
    const foodFraction = initialFood / (initialFood + initialWater);
    expect(b.soupHotel.foodKg + b.soupKettle.foodKg + r.spilledKg * foodFraction).toBeCloseTo(initialFood, 9);
    expect(b.soupHotel.waterKg + b.soupKettle.waterKg + r.spilledKg * (1 - foodFraction)).toBeCloseTo(
      initialWater,
      9,
    );
    expect(b.soupHotel.temperatureC).toBeGreaterThan(22);
    expect(b.soupHotel.temperatureC).toBeLessThan(sourceC);
    expect(thermalJ(b) + b.spilledSoupHeatJ).toBeCloseTo(initialHeat, 7);
  }, 120000);
}
