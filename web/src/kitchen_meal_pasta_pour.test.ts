import { expect, test } from "bun:test";
import { Group, InstancedMesh, Matrix4, Object3D, Raycaster, Scene, Vector3 } from "three";
import { GLTFLoader } from "three/addons/loaders/GLTFLoader.js";
import { KitchenCadFleet } from "./kitchen/body_mesh";
import { KitchenStaffCrew, parseStaffManifest } from "./kitchen/kitchen_staff";
import { CommissaryFleetController, manifestFromKitchenFiles } from "./kitchen/lie_fleet";
import { type MovingFixtures, ServiceContacts, visibleSolids } from "./kitchen/meal_contacts";
import { KitchenWalkMap } from "./kitchen/meal_navigation";
import { MealProps } from "./kitchen/meal_props";
import { stockpotOpening } from "./kitchen/meal_pot_filler";
import {
  KitchenMealService,
  type MealAssignment,
  mealStations,
  minestroneIngredients,
} from "./kitchen/meal_service";
import { measureKitchenLab } from "./kitchen/meal_thermal";
import * as engine from "../static/kitchen/thermal/fs_kitchen_engine.js";

const dir = new URL("../static/kitchen/", import.meta.url), file = (p: string) => Bun.file(new URL(p, dir));
const loader = new GLTFLoader(),
  model = async (p: string) => (await loader.parseAsync(await file(p).arrayBuffer(), "")).scene;
const spec = await file("assets/commissary_catering_3200.scene3d.v1.json").json(),
  stations = mealStations(spec.fixtures);
const rig = parseStaffManifest(await file("staff/staff_rig_manifest.json").json());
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
  createKitchenMovers: (g: Group, manifest: unknown) => MovingFixtures;
  addRichKitchenProps: (scene: Scene, w: number, d: number, h: number) => Group;
} = await import(new URL("kitchen_scene.mjs", dir).href);

/** Inspect the displayed elbow vertices against the published lid triangles or the surveyed range. */
function worstRestGap(elbows: InstancedMesh, rangeY: number, lid?: Object3D) {
  const vertices = elbows.geometry.getAttribute("position"), matrix = new Matrix4(), v = new Vector3();
  const origin = new Vector3(), down = new Vector3(0, -1, 0), ray = new Raycaster();
  elbows.updateWorldMatrix(true, false);
  lid?.updateWorldMatrix(true, true);
  let worst = 0;
  for (let i = 0; i < elbows.count; i++) {
    elbows.getMatrixAt(i, matrix);
    matrix.premultiply(elbows.matrixWorld);
    let gap = Infinity;
    for (let j = 0; j < vertices.count; j++) {
      v.fromBufferAttribute(vertices, j).applyMatrix4(matrix);
      let support = rangeY;
      if (lid) {
        ray.set(origin.set(v.x, rangeY + 1, v.z), down);
        const steel = ray.intersectObject(lid, true)[0];
        if (steel) support = Math.max(support, steel.point.y);
      }
      gap = Math.min(gap, v.y - support);
    }
    worst = Math.max(worst, Math.abs(gap));
  }
  return worst;
}

const cases = {
  open: "the real cook empties the grocery carton through the open 8-qt pot and reseats it on its original tray",
  closed: "a closed catalog lid rejects the macaroni and keeps the cook at the pot",
  parked: "the entire original carton enters the pasta stockpot with its visible lid parked on the range",
  edge: "a half-radius slide of the visible lid admits only the elbows that clear its steel edge",
  displaced: "moving the stockpot after the first elbow leaves the carton prevents receipt at the former burner",
} as const;
for (const setup of Object.keys(cases) as (keyof typeof cases)[]) for (const hz of [30, 32]) {
  test(
    hz === 30 ? cases[setup] : `${cases[setup]} at ${hz} Hz`,
    async () => {
      const worker = "chef-line",
        b = new KitchenMealService(stations, lab, "human"),
        a: MealAssignment = { id: "pasta-in", progress: 0, phase: "collect", station: "pasta", worker };
      const props = await MealProps.load(stations, (id) => model("meal/" + id + ".glb")),
        pour = props.pastaPour,
        whole = minestroneIngredients.macaroniDryKg;
      const tray = props.cargo.get("dry-pasta")!, bottle = tray.getObjectByName("sealed post-drain oil")!;
      expect(whole).toBeCloseTo(0.708738078125, 12);
      props.update(b);
      expect(pour.plan(b, a)).toBeNull();
      b.lots["dry-pasta"].holder = worker;
      expect(props.loadFor(b, worker)!.kg).toBeCloseTo(
        whole + minestroneIngredients.oilKg + 0.28 + pour.cartonTareKg + pour.bottleTareKg,
        10,
      );
      b.lots["dry-pasta"].holder = null;
      // This station starts with the original ingredient tray already delivered from the pantry and the water at boil.
      b.lots["dry-pasta"].at = "pasta";
      b.pasta.add(0, minestroneIngredients.pastaWaterKg, 100);
      b.assignments.set(worker, a);
      props.update(b);
      const stocked = visibleSolids(tray).length,
        initial = pour.mesh.getWorldPosition(new Vector3()),
        oilHome = bottle.getWorldPosition(new Vector3());
      const physical = props.physical(b), pot = physical.find((x) => x.id === "stockpot-pasta")!;
      const original = stockpotOpening(pot.mesh, "8qt");
      if (setup === "closed" || setup === "parked" || setup === "edge") {
        const lid = pot.mesh.getObjectByName("asset_nsf_stockpot_8qt_lid")!;
        lid.traverse((n) => {
          n.visible = true;
        });
        if (setup === "parked") lid.position.x += 0.35;
        if (setup === "edge") lid.position.x += 0.06;
      }
      const pack = () => pour.mesh.getObjectByName("dry whole-grain elbows") as InstancedMesh;
      expect(pack().count).toBe(768);
      expect(pour.plan(b, a)!.toolId).toBe("macaroni-carton");
      expect(visibleSolids(tray).length + visibleSolids(pour.mesh).length).toBe(stocked);
      const full = await model("assets/commissary_catering_3200.glb"),
        scene = new Scene(),
        room = spec.room_shell;
      const contacts = new ServiceContacts(
        full,
        createKitchenMovers(full, spec),
        addRichKitchenProps(scene, room.width_m, room.depth_m, room.ceiling_height_m),
        spec.fixtures,
      );
      const cad = new KitchenCadFleet(),
        fleet = new CommissaryFleetController(manifest, "service"),
        crew = new KitchenStaffCrew(rig);
      fleet.startServiceShift("human");
      const packet = fleet.snapshot(),
        dt = 1 / hz,
        yaw = stations.pasta.yaw,
        dx = Math.cos(yaw),
        dy = Math.sin(yaw);
      let key = "",
        seq = 0,
        same = 0,
        stages = 0,
        summary = "",
        maxAir = 0,
        seen = 0,
        grasp = false,
        firstCrossing = -1,
        lastCrossing = -1,
        outside = 0, movedPot = false;
      const phases = new Set<string>();
      for (let i = 0; i < 2700 && !pour.complete; i++) {
        const command = pour.plan(b, a)!;
        phases.add(pour.phase);
        const target = command.target.clone();
        let x = 0, y = 0;
        for (let reach = 0.36; reach < 1.05; reach += 0.025) {
          x = command.stancePoint.x - reach * dx;
          y = -command.stancePoint.z - reach * dy;
          if (walk.clear([x, y], [x, y])) break;
        }
        if (stages < 2) {
          target.y += 0.14;
          if (stages === 0) {
            target.x = x + 0.20 * dx;
            target.z = -y - 0.20 * dy;
          }
        }
        const state = command.key + "/" + stages;
        if (key !== state) {
          crew.dispatch({
            staff_id: worker,
            preset: "p95",
            seq: ++seq,
            ...(seq === 1 ? { at: { x: x - 0.66 * dx, y: y - 0.66 * dy, yaw } } : {}),
            goal: { x, y, yaw },
            activity: "prep",
            gesture: command.gesture,
            carry_hand: "right",
            work_point: { x: target.x, y: -target.z, z: target.y },
          });
          key = state;
          same = 0;
        } else same++;
        const staff = crew.propose(dt);
        contacts.resolve(
          cad,
          packet,
          packet,
          staff,
          () => {},
          props.physical(b, staff),
          new Map([[worker, command.toolId]]),
          dt,
          [],
        );
        const accepted = contacts.last!.agents.get(worker)!;
        if (accepted.carried[command.toolId]) {
          props.accept(command.toolId, accepted.carried[command.toolId]!);
          grasp = true;
        }
        crew.commitFraction(worker, accepted.fraction);
        const f = crew.frames()[0]!, p = f.sockets.pinch_grip_R, hand = new Vector3(p[0], p[2], -p[1]);
        if (stages < 2 && hand.distanceTo(target) < 0.065) stages++;
        const s = stages === 2 ? pour.observe(b, a, f, dt)! : pour.snapshot();
        expect(b.receiveMacaroni(worker, s.receivedKg, s.spilledTotalKg)).toBe(true);
        if (setup === "displaced" && !movedPot && s.airborneKg > 0) {
          expect(s.receivedKg).toBe(0);
          pot.mesh.position.x += 0.32;
          pot.mesh.position.y += 0.11;
          movedPot = true;
        }
        seen += s.enteredKg;
        maxAir = Math.max(maxAir, s.airborneKg);
        expect(s.onCartonKg + s.airborneKg + s.receivedKg + s.spilledTotalKg).toBeCloseTo(whole, 9);
        if (s.receivedKg + s.spilledTotalKg > outside) {
          if (firstCrossing < 0) firstCrossing = f.time_s;
          lastCrossing = f.time_s;
          same = 0;
          outside = s.receivedKg + s.spilledTotalKg;
        }
        if (s.enteredKg > 0) {
          const repeat = pour.observe(b, a, f, dt)!;
          expect(repeat.enteredKg).toBe(0);
          expect(repeat.receivedKg).toBe(s.receivedKg);
        }
        if (s.spilledTotalKg > 0 && outside >= whole - 1e-9 && f.time_s - lastCrossing > 0.45) break;
        summary = JSON.stringify({
          phase: pour.phase,
          key,
          grasp,
          seen,
          p: hand.toArray(),
          target: target.toArray(),
          position: pour.mesh.getWorldPosition(new Vector3()).toArray(),
          fractions: accepted.fraction,
          contact: accepted.contacts[0],
          s,
          fphase: f.phase,
        });
        if (same > 200) break;
      }
      const result = pour.snapshot();
      expect(grasp, summary).toBe(true);
      expect(maxAir, summary).toBeGreaterThan(0.002);
      expect(lastCrossing - firstCrossing, summary).toBeGreaterThan(4);
      expect(bottle.getWorldPosition(new Vector3()).distanceTo(oilHome)).toBeLessThan(1e-8);
      expect(contacts.last!.stats.staticSolids).toBeGreaterThan(1000);
      expect(result.airborneKg).toBe(0);
      expect(result.onCartonKg).toBe(0);
      expect(b.macaroniInPotKg).toBeCloseTo(result.receivedKg, 9);
      expect(b.spilledMacaroniKg).toBeCloseTo(result.spilledTotalKg, 9);
      expect(b.pasta.foodKg).toBeCloseTo(result.receivedKg, 9);
      if (setup === "edge") {
        expect(result.receivedKg, summary).toBeGreaterThan(0);
        expect(result.spilledTotalKg, summary).toBeGreaterThan(0);
        expect(seen).toBeCloseTo(result.receivedKg, 9);
        expect(result.receivedKg * 768 / whole).toBeCloseTo(Math.round(result.receivedKg * 768 / whole), 9);
        expect(result.complete).toBe(false);
      } else if (setup === "closed" || setup === "displaced") {
        expect(movedPot).toBe(setup === "displaced");
        expect(seen, summary).toBe(0);
        expect(result.spilledTotalKg, summary).toBeCloseTo(whole, 9);
        expect(result.complete).toBe(false);
        const landed = pour.root.getObjectByName("released whole-grain elbows") as InstancedMesh;
        expect(landed.count).toBe(768);
        expect(worstRestGap(landed, original.fixtureFloor, setup === "closed" ? original.lid : undefined))
          .toBeLessThan(0.000005);
      } else {
        expect(result.complete, summary).toBe(true);
        expect(seen).toBeCloseTo(whole, 9);
        expect(result.spilledTotalKg).toBe(0);
        expect(pack().count).toBe(0);
        expect(pour.mesh.getWorldPosition(new Vector3()).distanceTo(initial)).toBeLessThan(0.008);
        expect([...phases]).toEqual([
          "pickup",
          "lift",
          "above",
          "seat",
          "tilt",
          "drain",
          "lower",
          "unseat",
          "return",
          "reseat",
          "clear",
        ]);
        expect(props.physical(b).find((p) => p.id === "macaroni-carton")!.holder).toBeNull();
        const oil = tray.getObjectByName("reserved canola oil")!;
        expect(oil.visible).toBe(true);
        b.completed.add("drain");
        props.update(b);
        expect(oil.visible).toBe(false);
        expect(bottle.visible).toBe(true);
      }
      console.info(
        JSON.stringify({
          setup, hz,
          elbowCountInPot: Math.round(result.receivedKg * 768 / whole),
          macaroniKg: seen,
          pieceCount: 768,
          crossingSeconds: lastCrossing - firstCrossing,
          peakAirborneKg: maxAir,
          spilledKg: result.spilledTotalKg,
        }),
      );
    },
    25000,
  );
}
