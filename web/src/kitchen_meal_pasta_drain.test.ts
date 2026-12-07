import { expect, test } from "bun:test";
import { type Group, Scene, Vector3 } from "three";
import { GLTFLoader } from "three/addons/loaders/GLTFLoader.js";
import { type MovingFixtures, ServiceContacts } from "./kitchen/meal_contacts";
import { KitchenStaffCrew, parseStaffManifest } from "./kitchen/kitchen_staff";
import { KitchenCadFleet } from "./kitchen/body_mesh";
import { KitchenWalkMap } from "./kitchen/meal_navigation";
import { CommissaryFleetController, manifestFromKitchenFiles } from "./kitchen/lie_fleet";
import {
  KitchenMealService,
  type MealAssignment,
  mealStations,
  minestroneIngredients,
} from "./kitchen/meal_service";
import { MealProps } from "./kitchen/meal_props";
import { measureKitchenLab } from "./kitchen/meal_thermal";
import * as engine from "../static/kitchen/thermal/fs_kitchen_engine.js";

const dir = new URL("../static/kitchen/", import.meta.url), file = (p: string) => Bun.file(new URL(p, dir));
const loader = new GLTFLoader(),
  load = async (p: string) => (await loader.parseAsync(await file(p).arrayBuffer(), "")).scene;
const spec = await file("assets/commissary_catering_3200.scene3d.v1.json").json(),
  stations = mealStations(spec.fixtures);
const stock = minestroneIngredients,
  rigs = parseStaffManifest(await file("staff/staff_rig_manifest.json").json());
const manifest = manifestFromKitchenFiles(
  await file("assets/commissary_catering_3200.site_metadata.json").json(),
  spec,
);
const walk = new KitchenWalkMap(
  manifest.room_width_m,
  manifest.room_depth_m,
  manifest.static_aabbs,
  0.30,
  1.85,
);
engine.initSync({ module: await file("thermal/fs_kitchen_engine_bg.wasm").arrayBuffer() });
const lab = measureKitchenLab(engine);
const { createKitchenMovers, addRichKitchenProps }: {
  createKitchenMovers: (g: Group, spec: unknown) => MovingFixtures;
  addRichKitchenProps: (s: Scene, w: number, d: number, h: number) => Group;
} = await import(new URL("kitchen_scene.mjs", dir).href);

for (
  const [preset, obstruction, missingPan] of [["p95", false, false], ["p50", false, false], [
    "p95",
    true,
    false,
  ], ["p95", false, true]] as const
) {
  test(
    obstruction
      ? "a steel shelf blocks the lifted basket without draining or oiling the empty receiving pan"
      : missingPan
      ? "removing the receiving hotel spills the falling macaroni and leaves the reserved oil sealed"
      : `the ${preset} cook drains the hydrated pasta back into the source pot, empties the insert into the hotel and seasons from the reserved bottle`,
    async () => {
      const b = new KitchenMealService(stations, lab, "human"),
        p = await MealProps.load(stations, (id) => load("meal/" + id + ".glb"));
      const worker = "chef-line",
        dt = 1 / 30,
        yaw = stations.pasta.yaw,
        dx = Math.cos(yaw),
        dy = Math.sin(yaw);
      const full = await load("assets/commissary_catering_3200.glb"),
        scene = new Scene(),
        room = spec.room_shell;
      const contacts = new ServiceContacts(
        full,
        createKitchenMovers(full, spec),
        addRichKitchenProps(scene, room.width_m, room.depth_m, room.ceiling_height_m),
        spec.fixtures,
      );
      const cad = new KitchenCadFleet(), fleet = new CommissaryFleetController(manifest, "service");
      fleet.startServiceShift("human");
      const packet = fleet.snapshot(), initial = stock.pastaWaterKg, oil = stock.oilKg;
      b.lots["dry-pasta"].at = "pasta";
      b.pasta.add(0, initial, lab.boilingC);
      p.update(b);
      const drain: MealAssignment = { station: "pasta", id: "drain", progress: 0, phase: "collect", worker };
      expect(p.pastaDrain.plan(b, drain)).toBeNull();
      let debug = "", blockCount = 0, drip = false;
      const phases = new Set<string>();
      for (const op of ["pasta-in", "drain"] as const) {
        // The carton starts on its delivered tray. Its real transfer supplies all 768 positions to the basket.
        const a: MealAssignment = { ...drain, id: op };
        b.assignments.set(worker, a);
        if (op === "drain") {
          b.completed.add("pasta-in");
          b.pastaHotSeconds = 15;
          b.pastaDwellS = 479.9;
          expect(p.pastaDrain.plan(b, a)).toBeNull();
          // The complete cold shift separately exercises the 8-minute heating prerequisite and stirring.
          b.pastaDwellS = 480;
          if (obstruction) {
            const bottom = p.pastaDrain.basket.getWorldPosition(new Vector3());
            contacts.world.addFixture("steel-strainer-obstruction", [{
              shape: {
                kind: "box",
                c: [bottom.x + 0.047, -bottom.z, bottom.y + 0.178],
                half: [0.055, 0.016, 0.005],
              },
            }]);
          }
        }
        const crew = new KitchenStaffCrew(rigs);
        let key = "", seq = 0, stage = 0, unchanged = 0, lastMass = -1;
        for (let i = 0; i < 3300; i++) {
          const plan = op === "pasta-in" ? p.pastaPour.plan(b, a) : p.pastaDrain.plan(b, a);
          if (!plan) break;
          const phase = op === "pasta-in" ? p.pastaPour.phase : p.pastaDrain.phase;
          if (op === "drain") phases.add(phase);
          if (missingPan && phase === "tip") p.cargo.get("pasta-pan")!.visible = false;
          const goal = { x: 0, y: 0, yaw }, target = plan.target.clone();
          for (let reach = 0.36; reach < 1.05; reach += 0.025) {
            goal.x = plan.stancePoint.x - reach * dx;
            goal.y = -plan.stancePoint.z - reach * dy;
            if (walk.clear([goal.x, goal.y], [goal.x, goal.y])) break;
          }
          if (stage < 2) {
            target.y += 0.14;
            if (!stage) {
              target.x = goal.x + 0.20 * dx;
              target.z = -goal.y - 0.20 * dy;
            }
          }
          const k = plan.key + "/" + stage;
          if (k !== key) {
            crew.dispatch({
              staff_id: worker,
              preset: op === "pasta-in" ? "p95" : preset,
              seq: ++seq,
              ...(seq === 1 ? { at: { x: goal.x - 0.65 * dx, y: goal.y - 0.65 * dy, yaw } } : {}),
              goal,
              activity: "prep",
              gesture: plan.gesture,
              carry_hand: "right",
              ...(op === "drain" && stage === 2 ? { free_hand: "tuck" as const, walk_facing_rad: yaw } : {}),
              work_point: { x: target.x, y: -target.z, z: target.y },
            });
            key = k;
            unchanged = 0;
          }
          const motions = crew.propose(dt);
          contacts.resolve(
            cad,
            packet,
            packet,
            motions,
            () => {},
            p.physical(b, motions),
            new Map([[worker, plan.toolId]]),
            dt,
            [],
          );
          const accepted = contacts.last!.agents.get(worker)!;
          const tool = accepted.carried[plan.toolId];
          if (tool) p.accept(plan.toolId, tool);
          if (
            accepted.contacts.some((c) => c.b.fixture === "steel-strainer-obstruction") &&
            accepted.fraction < 0.01
          ) blockCount++;
          crew.commitFraction(worker, accepted.fraction);
          const f = crew.frames()[0]!,
            hand = f.sockets.pinch_grip_R,
            at = new Vector3(hand[0], hand[2], -hand[1]);
          if (stage < 2 && at.distanceTo(target) < 0.065) stage++;
          if (stage === 2) {
            if (op === "pasta-in") {
              const result = p.pastaPour.observe(b, a, f, dt)!;
              b.receiveMacaroni(worker, result.receivedKg, result.spilledTotalKg);
              if (result.complete) break;
            } else {
              const s = p.pastaDrain.observe(b, a, f, dt)!;
              expect(b.receivePastaDrain(worker, s)).toBe(true);
              if (s.runoffKg > 0.02 && s.pastaInPanKg === 0) drip = true;
              expect(s.oilInPanKg <= 0 || s.pastaInPanKg >= stock.macaroniDryKg - 1e-9).toBe(true);
              if (s.complete) break;
            }
          }
          const receipt = p.pastaDrain.snapshot(),
            m = op === "pasta-in"
              ? p.pastaPour.snapshot().receivedKg
              : receipt.runoffKg + receipt.pastaInPanKg + receipt.oilInPanKg;
          if (Math.abs(lastMass - m) > 1e-8) unchanged = 0;
          else unchanged++;
          lastMass = m;
          debug = JSON.stringify({
            op,
            key,
            phase,
            point: target.toArray(),
            hand: at.toArray(),
            held: plan.held,
            contact: accepted.contacts[0],
            accepted: accepted.fraction,
            receipt,
            basket: p.pastaDrain.basket.getWorldPosition(new Vector3()).toArray(),
            oil: p.pastaPour.oilBottle.getWorldPosition(new Vector3()).toArray(),
          });
          if (unchanged > 220) break;
        }
        if (op === "pasta-in") expect(p.pastaPour.complete, debug).toBe(true);
      }
      const result = p.pastaDrain.snapshot();
      if (obstruction) {
        expect(blockCount, debug).toBeGreaterThan(0);
        expect(result.complete).toBe(false);
        expect(result.drainedWaterKg).toBe(0);
        expect(result.pastaInPanKg).toBe(0);
        expect(result.oilInPanKg).toBe(0);
        return;
      }
      if (missingPan) {
        expect(result.complete).toBe(false);
        expect(result.pastaInPanKg).toBe(0);
        expect(result.oilInPanKg).toBe(0);
        expect(result.pastaSpilledKg).toBeCloseTo(stock.macaroniDryKg * 2.45, 8);
        expect(result.oilSpilledKg).toBe(0);
        expect(b.pastaHotel.contentsKg).toBe(0);
        expect(b.lots["dry-pasta"].kg).toBeCloseTo(stock.oilKg, 9);
        return;
      }
      expect(result.complete, debug).toBe(true);
      expect(drip).toBe(true);
      expect(result.spilledKg).toBe(0);
      expect(result.drainedWaterKg + result.retainedWaterKg).toBeCloseTo(initial, 7);
      expect(result.runoffKg).toBeGreaterThan(0.5);
      expect(result.pastaInPanKg).toBeCloseTo(stock.macaroniDryKg * 2.45, 8);
      expect(result.oilInPanKg).toBeCloseTo(oil, 9);
      expect(b.pastaHotel.contentsKg).toBeCloseTo(result.pastaInPanKg + oil, 8);
      expect(b.pastaKettle.waterKg).toBeCloseTo(result.drainedWaterKg, 8);
      expect(result.basketFoodKg).toBe(0);
      expect(phases.has("runoff")).toBe(true);
      expect(phases.has("oil-seat")).toBe(true);
      console.info(
        JSON.stringify({
          drain: result,
          source: "physically poured whole-grain batch above a hot 8-qt stockpot",
        }),
      );
    },
    30000,
  );
}
