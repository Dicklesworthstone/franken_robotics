import { expect, test } from "bun:test";
import { type Group, Raycaster, Scene, Vector3 } from "three";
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
import { stockpotOpening } from "./kitchen/meal_pot_filler";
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

for (const [preset, setup, hz] of [
  ["p95", "open", 30], ["p50", "open", 30], ["p95", "shelf", 30], ["p95", "missing pan", 30],
  ["p95", "parked lid", 30], ["p95", "closed lid", 30], ["p95", "lid over basket edge", 30],
  ["p95", "displaced kettle", 30], ["p95", "centerline alone fits kettle", 30], ["p95", "raised kettle", 30],
  ["p95", "lid above lift stroke", 30],
  ["p95", "lid intercepts runoff", 30],
  ["p50", "parked lid", 32], ["p50", "lid over basket edge", 32], ["p95", "lid intercepts runoff", 32],
  ["p95", "lid intercepts part of runoff", 30], ["p50", "lid intercepts part of runoff", 32],
] as const) {
  const obstruction = setup === "shelf", missingPan = setup === "missing pan";
  const fullInterception = setup === "lid intercepts runoff", partialInterception = setup === "lid intercepts part of runoff";
  const movedPot = setup === "displaced kettle" || setup === "centerline alone fits kettle" || setup === "raised kettle";
  const blocked = setup === "closed lid" || setup === "lid over basket edge" || movedPot;
  test(
    obstruction
      ? "a steel shelf blocks the lifted basket without draining or oiling the empty receiving pan"
      : missingPan
      ? "removing the receiving hotel spills the falling macaroni and leaves the reserved oil sealed"
      : setup !== "open"
      ? `the ${preset} loaded strainer uses the accepted kettle and basket clearances with ${setup} at ${hz} Hz`
      : `the ${preset} cook drains the hydrated pasta back into the source pot, empties the insert into the hotel and seasons from the reserved bottle`,
    async () => {
      const b = new KitchenMealService(stations, lab, "human"),
        p = await MealProps.load(stations, (id) => load("meal/" + id + ".glb"));
      const worker = "chef-line",
        dt = 1 / hz,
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
      let intercepted: ReturnType<typeof p.pastaDrain.snapshot> | undefined, blockedWaterTicks = 0;
      const phases = new Set<string>();
      const pot = p.physical(b).find(prop => prop.id === "stockpot-pasta")!.mesh;
      const opening = stockpotOpening(pot, "8qt");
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
          if (setup === "displaced kettle") pot.position.x += 0.32;
          if (setup === "centerline alone fits kettle") {
            pot.position.x += 0.025;
            const live = stockpotOpening(pot, "8qt"), base = p.pastaDrain.basket.getWorldPosition(new Vector3());
            const offset = Math.hypot(base.x - live.mouth.x, base.z - live.mouth.z);
            expect(offset).toBeLessThan(live.apothem);
            expect(offset + 0.099).toBeGreaterThan(live.radius);
          }
          if (setup === "raised kettle") pot.position.y += 0.20;
          if (setup === "parked lid" || setup === "closed lid" || setup === "lid over basket edge") {
            const lid = pot.getObjectByName("asset_nsf_stockpot_8qt_lid")!;
            lid.traverse(node => { node.visible = true; });
            if (setup === "parked lid") lid.position.x += 0.35;
            if (setup === "lid over basket edge") lid.position.x += 0.18;
            lid.updateWorldMatrix(true, true);
            const center = p.pastaDrain.basket.getWorldPosition(new Vector3()), direction = new Vector3(1, 0, 0)
              .transformDirection(pot.matrixWorld);
            const ray = new Raycaster(), down = new Vector3(0, -1, 0);
            const hitsLid = (offset: number) => {
              ray.set(center.clone().addScaledVector(direction, offset).add(new Vector3(0, 1, 0)), down);
              return ray.intersectObject(lid, true).length > 0;
            };
            expect(hitsLid(0)).toBe(setup === "closed lid");
            expect(hitsLid(0.099)).toBe(setup !== "parked lid");
          }
          if (setup === "lid above lift stroke") {
            opening.lid.traverse(node => { node.visible = true; });
            opening.lid.position.y += 0.65;
          }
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
          if (op === "drain" && (fullInterception || partialInterception) && !intercepted &&
            p.pastaDrain.basket.getWorldPosition(new Vector3()).y > opening.mouth.y + 0.065) {
            intercepted = p.pastaDrain.snapshot();
            expect(intercepted.runoffKg).toBeGreaterThan(0.02);
            expect(intercepted.freeWaterInBasketKg).toBeGreaterThan(0.02);
            if (partialInterception) opening.lid.position.x += opening.apothem;
            opening.lid.traverse(node => { node.visible = true; });
          }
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
              if (intercepted && ++blockedWaterTicks >= hz) break;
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
      if (fullInterception || partialInterception) {
        expect(intercepted, debug).toBeDefined();
        expect(blockedWaterTicks).toBe(hz);
        if (fullInterception) {
          expect(result.runoffKg).toBeLessThanOrEqual(intercepted!.runoffKg + intercepted!.airborneWaterKg + 1e-8);
        } else {
          expect(result.runoffKg).toBeGreaterThan(intercepted!.runoffKg + intercepted!.airborneWaterKg + 0.01);
        }
        expect(result.waterSpilledKg).toBeGreaterThan(0.01);
        expect(result.freeWaterInBasketKg).toBeLessThan(intercepted!.freeWaterInBasketKg - 0.01);
        expect(result.sourceWaterKg).toBeCloseTo(result.retainedWaterKg + result.freeWaterInBasketKg +
          result.drainedWaterKg + result.airborneWaterKg + result.waterSpilledKg, 8);
        expect(b.pastaDrainStream.waterKg).toBeCloseTo(result.airborneWaterKg, 8);
        expect(b.pastaKettle.waterKg).toBeCloseTo(result.drainedWaterKg, 8);
        expect(b.spilledDrainHeatJ).toBeCloseTo(result.waterSpilledKg * 4184 * b.pastaBasket.temperatureC, 5);
        expect(result.pastaInPanKg).toBe(0);
        expect(result.oilInPanKg).toBe(0);
        console.info(JSON.stringify({setup, hz, blockedWaterTicks, returnedKg: result.runoffKg,
          waterInBasketKg: result.freeWaterInBasketKg, airborneKg: result.airborneWaterKg,
          waterSpilledKg: result.waterSpilledKg, lostHeatJ: b.spilledDrainHeatJ}));
        return;
      }
      if (blocked) {
        expect(result.complete, debug).toBe(false);
        expect(result.runoffKg, debug).toBe(0);
        expect(result.drainedWaterKg).toBe(0);
        expect(result.pastaInPanKg).toBe(0);
        expect(result.oilInPanKg).toBe(0);
        expect(b.pastaKettle.waterKg).toBeCloseTo(initial, 9);
        if (!movedPot) expect(phases.has("grip")).toBe(true);
        return;
      }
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
          setup, hz,
          drain: result,
          source: "physically poured whole-grain batch above a hot 8-qt stockpot",
        }),
      );
    },
    30000,
  );
}

test("PastaDrain conserves mass when the receiving pan rises above airborne elbows and meal observers reject non-finite time_s", async () => {
  const b = new KitchenMealService(stations, lab, "human");
  const p = await MealProps.load(stations, (id) => load("meal/" + id + ".glb"));
  const worker = "chef-line", dt = 1 / 30;
  b.lots["dry-pasta"].at = "pasta";
  b.pasta.add(0, stock.pastaWaterKg, lab.boilingC);
  p.update(b);

  const frameAt = (timeS: number, target: Vector3) => ({
    staff_id: worker,
    preset: "p95" as const,
    time_s: timeS,
    phase: "working" as const,
    gesture: "touch" as const,
    root: { x: 0, y: 0, yaw: 0 },
    sockets: { pinch_grip_R: [target.x, -target.z, target.y] as [number, number, number] },
    volumes: [],
  }) as unknown as Parameters<typeof p.pastaDrain.observe>[2];

  // 1. PastaStockPour rejects non-finite time_s without deadlocking, then pours dry macaroni into the basket.
  const pourJob: MealAssignment = { station: "pasta", id: "pasta-in", progress: 0, phase: "collect", worker };
  b.assignments.set(worker, pourJob);
  const pourPlan0 = p.pastaPour.plan(b, pourJob)!;
  expect(pourPlan0.key).toContain("pickup");
  p.pastaPour.observe(b, pourJob, frameAt(Number.POSITIVE_INFINITY, pourPlan0.target), dt);
  p.pastaPour.observe(b, pourJob, frameAt(Number.NaN, pourPlan0.target), dt);
  p.pastaPour.observe(b, pourJob, frameAt(dt, pourPlan0.target), dt);
  expect(p.pastaPour.plan(b, pourJob)!.key).toContain("lift");

  let simTime = dt;
  let hand = pourPlan0.target.clone();
  for (let step = 0; step < 900 && !p.pastaPour.complete; step++) {
    const plan = p.pastaPour.plan(b, pourJob)!;
    const prevHand = hand.clone();
    const delta = plan.target.clone().sub(hand);
    if (delta.length() > 0.03) delta.setLength(0.03);
    hand.add(delta);
    const proposal = {
      staff_id: worker,
      dt_s: dt,
      sockets_from: { pinch_grip_R: [prevHand.x, -prevHand.z, prevHand.y] as [number, number, number] },
      sockets_to: { pinch_grip_R: [hand.x, -hand.z, hand.y] as [number, number, number] },
    } as unknown as NonNullable<Parameters<typeof p.pastaPour.physical>[0]>[number];
    for (const prop of p.pastaPour.physical([proposal])) {
      if (prop.motion) p.pastaPour.accept(prop.id, prop.motion.to);
    }
    simTime += dt;
    const res = p.pastaPour.observe(b, pourJob, frameAt(simTime, hand), dt)!;
    b.receiveMacaroni(worker, res.receivedKg, res.spilledTotalKg);
  }
  expect(p.pastaPour.complete).toBe(true);

  // 2. MealStirring rejects non-finite time_s without deadlocking subsequent finite frames.
  const stirPlan0 = p.stirring.plan(b, pourJob, "p95")!;
  expect(stirPlan0.key).toContain("pickup");
  expect(p.stirring.observe(b, pourJob, frameAt(Number.POSITIVE_INFINITY, stirPlan0.target))).toBe(false);
  expect(p.stirring.observe(b, pourJob, frameAt(Number.NaN, stirPlan0.target))).toBe(false);
  p.stirring.observe(b, pourJob, frameAt(dt, stirPlan0.target));
  expect(p.stirring.plan(b, pourJob)!.key).toContain("lift");

  // 3. PastaDrain rejects non-finite time_s and conserves elbow mass when pan rises above release height during tip.
  b.completed.add("pasta-in");
  b.pastaHotSeconds = 15;
  b.pastaDwellS = 480;
  p.update(b);
  const drainJob: MealAssignment = { station: "pasta", id: "drain", progress: 0, phase: "collect", worker };
  b.assignments.set(worker, drainJob);
  const drainPlan0 = p.pastaDrain.plan(b, drainJob)!;
  expect(drainPlan0.key).toContain("grip");
  p.pastaDrain.observe(b, drainJob, frameAt(Number.POSITIVE_INFINITY, drainPlan0.target), dt);
  p.pastaDrain.observe(b, drainJob, frameAt(Number.NaN, drainPlan0.target), dt);
  p.pastaDrain.observe(b, drainJob, frameAt(dt, drainPlan0.target), dt);
  expect(p.pastaDrain.plan(b, drainJob)!.key).toContain("lift");

  const passPan = p.cargo.get("pasta-pan")!;
  let elevatedPan = false;
  hand = drainPlan0.target.clone();
  for (let step = 2; step < 900; step++) {
    const plan = p.pastaDrain.plan(b, drainJob)!;
    if (!elevatedPan && plan.key.includes("/tip/")) {
      passPan.position.y += 0.50;
      passPan.updateWorldMatrix(true, true);
      elevatedPan = true;
    }
    const prevHand = hand.clone();
    const delta = plan.target.clone().sub(hand);
    const maxStep = 0.03;
    if (delta.length() > maxStep) delta.setLength(maxStep);
    hand.add(delta);
    const proposal = {
      staff_id: worker,
      dt_s: dt,
      sockets_from: { pinch_grip_R: [prevHand.x, -prevHand.z, prevHand.y] as [number, number, number] },
      sockets_to: { pinch_grip_R: [hand.x, -hand.z, hand.y] as [number, number, number] },
    } as unknown as NonNullable<Parameters<typeof p.pastaDrain.physical>[0]>[number];
    for (const prop of p.pastaDrain.physical([proposal])) {
      if (prop.motion) p.pastaDrain.accept(prop.id, prop.motion.to);
    }
    const snap = p.pastaDrain.observe(b, drainJob, frameAt(step * dt, hand), dt)!;
    if (elevatedPan && snap.basketFoodKg === 0 && (plan.key.includes("/level/") || plan.key.endsWith("/unseat"))) {
      // Allow airborne elbows a short settle window after the basket empties.
      for (let settle = 1; settle <= 45; settle++) {
        p.pastaDrain.observe(b, drainJob, frameAt((step + settle) * dt, hand), dt);
      }
      break;
    }
  }
  expect(elevatedPan).toBe(true);
  const finalSnap = p.pastaDrain.snapshot();
  expect(finalSnap.basketFoodKg).toBe(0);
  expect(finalSnap.pastaInPanKg + finalSnap.pastaSpilledKg).toBeCloseTo(stock.macaroniDryKg * 2.45, 8);
  expect(finalSnap.pastaSpilledKg).toBeGreaterThan(0);

  // 4. BroccoliFinish also rejects non-finite time_s without deadlocking.
  const bSide = new KitchenMealService(stations, lab, "human", "soup-and-broccoli");
  const pSide = await MealProps.load(stations, (id) => load("meal/" + id + ".glb"));
  for (const id of ["broccoli-stock", "lemon-wash", "lemon-dressing"] as const) {
    expect(bSide.side.pickup(id)).toBe(true);
    expect(bSide.side.complete(id)).toBe(true);
    bSide.completed.add(id);
  }
  while (!bSide.side.ready("broccoli-finish")) bSide.side.advance(1);
  bSide.lots["broccoli-stock"].at = "in-pot";
  bSide.lots["side-dressing"].at = "combi";
  bSide.lots["side-dressing"].kg = bSide.side.cargoKg("side-dressing");
  pSide.update(bSide);
  const sideJob: MealAssignment = { station: "combi", id: "broccoli-finish", progress: 0, phase: "collect", worker };
  bSide.assignments.set(worker, sideJob);
  const sidePlan0 = pSide.broccoliFinish.plan(bSide, sideJob)!;
  expect(sidePlan0).not.toBeNull();
  pSide.broccoliFinish.observe(bSide, sideJob, frameAt(Number.POSITIVE_INFINITY, sidePlan0.target), dt);
  pSide.broccoliFinish.observe(bSide, sideJob, frameAt(Number.NaN, sidePlan0.target), dt);
  const snap1 = pSide.broccoliFinish.observe(bSide, sideJob, frameAt(dt, sidePlan0.target), dt)!;
  expect(snap1).not.toBeNull();
  expect(pSide.broccoliFinish.plan(bSide, sideJob)!.key).not.toBe(sidePlan0.key);
}, 60_000);

test("advanceOil spills airborne oil droplets falling underneath an elevated receiving hotel pan", async () => {
  const b = new KitchenMealService(stations, lab, "human");
  const p = await MealProps.load(stations, (id) => load("meal/" + id + ".glb"));
  b.lots["dry-pasta"].at = "pasta";
  b.pasta.add(0, stock.pastaWaterKg, lab.boilingC);
  p.update(b);

  const drain = p.pastaDrain as unknown as {
    pan: { position: Vector3; updateMatrixWorld(force?: boolean): void; localToWorld(v: Vector3): Vector3; visible: boolean };
    vessel: { floor: number };
    panTop(): Vector3;
    live: { phase: string; deposited: number; oil: number; oilLost: number; oilLeft: number } | undefined;
    drops: Array<{ p: Vector3; v: Vector3; kg: number }>;
    advanceOil(dt: number, controlled: boolean): void;
  };
  // Elevate the receiving hotel pan so drops can either cross the open top lip or pass below its bottom.
  drain.pan.position.y += 0.30;
  drain.pan.updateMatrixWorld(true);
  const top = drain.panTop();
  const panFloorY = drain.pan.localToWorld(new Vector3(0, drain.vessel.floor, 0)).y;
  expect(top.y).toBeGreaterThan(panFloorY + 0.05);

  drain.live = { phase: "oil-pour", deposited: 1.0, oil: 0, oilLost: 0, oilLeft: 0 };

  // Positive control: droplet starts above the top rim and crosses downward into the open pan.
  drain.drops.push({ p: new Vector3(top.x, top.y + 0.005, top.z), v: new Vector3(0, -1.0, 0), kg: 0.01 });
  drain.advanceOil(1 / 30, false);
  expect(drain.live.oil).toBeCloseTo(0.01, 9);
  expect(drain.live.oilLost).toBe(0);

  // Planted negative: droplet starts beneath the raised pan floor inside its XZ footprint and falls downward.
  drain.drops.push({ p: new Vector3(top.x, panFloorY - 0.05, top.z), v: new Vector3(0, -1.0, 0), kg: 0.02 });
  drain.advanceOil(1 / 30, false);
  expect(drain.live.oil).toBeCloseTo(0.01, 9);
  expect(drain.live.oilLost).toBeCloseTo(0.02, 9);
});
