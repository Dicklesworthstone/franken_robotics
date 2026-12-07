import { expect, test } from "bun:test";
import { Group, type Object3D, Scene, Vector3 } from "three";
import { GLTFLoader } from "three/addons/loaders/GLTFLoader.js";
import * as engine from "../static/kitchen/thermal/fs_kitchen_engine.js";
import { measureKitchenLab } from "./kitchen/meal_thermal";
import {
  KitchenMealService,
  mealStations,
  type MealWorker,
  minestroneIngredients,
} from "./kitchen/meal_service";
import { MealProps } from "./kitchen/meal_props";
import { KitchenStaffCrew, parseStaffManifest } from "./kitchen/kitchen_staff";
import { KitchenCadFleet } from "./kitchen/body_mesh";
import { CommissaryFleetController, manifestFromKitchenFiles } from "./kitchen/lie_fleet";
import { KitchenWalkMap } from "./kitchen/meal_navigation";
import { type MovingFixtures, ServiceContacts } from "./kitchen/meal_contacts";
import { planarPose } from "./kitchen/spatial_contacts";

const dir = new URL("../static/kitchen/", import.meta.url), file = (p: string) => Bun.file(new URL(p, dir));
const gltf = new GLTFLoader(),
  model = async (p: string) => (await gltf.parseAsync(await file(p).arrayBuffer(), "")).scene;
const m = await file("assets/commissary_catering_3200.scene3d.v1.json").json(), st = mealStations(m.fixtures);
const rig = parseStaffManifest(await file("staff/staff_rig_manifest.json").json());
const room = manifestFromKitchenFiles(
  await file("assets/commissary_catering_3200.site_metadata.json").json(),
  m,
);
const walk = new KitchenWalkMap(room.room_width_m, room.room_depth_m, room.static_aabbs, 0.30, 1.85);
engine.initSync({ module: await file("thermal/fs_kitchen_engine_bg.wasm").arrayBuffer() });
const lab = measureKitchenLab(engine);
const { createKitchenMovers, addRichKitchenProps }: {
  createKitchenMovers: (g: Group, manifest: unknown) => MovingFixtures;
  addRichKitchenProps: (scene: Scene, w: number, d: number, h: number) => Group;
} = await import(new URL("kitchen_scene.mjs", dir).href);

for (
  const [name, preset] of [["pasta-in", "p95"], ["broth", "p50"], ["broth", "p95"], ["beans-in", "p50"], [
    "beans-in",
    "p95",
  ]] as const
) {
  test(
    preset + " " + name +
      " sweeps the kitchen-lab ladle through hot food, keeps the hand clear, and racks it",
    async () => {
      const b = new KitchenMealService(st, lab, "human");
      const empty = new KitchenMealService(st, lab, "human");
      const worker: MealWorker = {
        id: preset === "p50" ? "chef-prep" : "chef-line",
        role: "cook",
        position: [0, 0],
        atDock: () => true,
        handReady: (a) => a.id !== name,
      };
      for (let s = 0; s < 15000 && b.assignments.get(worker.id)?.id !== name; s++) b.advance(1, [worker]);
      const a = b.assignments.get(worker.id)!;
      expect(a.id).toBe(name);
      const read = (id: string) => model("meal/" + id + ".glb");
      const props = await MealProps.load(st, read), stir = props.stirring;
      const returnedCans: { id: string; mesh: Object3D; holder: null }[] = [];
      // Production's two-cook cold opening lands each carrier on its own support.
      props.accept("base", planarPose(14.557403, 7.825395, 0, 0.914375));
      props.accept("beans", planarPose(14.560291, 8.563998, 0, 0.914375));
      props.accept("dry-pasta", planarPose(14.560326, 9.533988, 0, 0.914375));
      if (name === "pasta-in") {
        // Start the stirring check at the measured transfer checkpoint. The separate
        // carton service test exercises flight, receipt, spill accounting and the empty carton.
        expect(b.receiveMacaroni(worker.id, b.dryMacaroniKg, 0)).toBe(true);
        props.pastaPour.stockEmpty();
      } else {
        props.vegetablePour.stockEmpty();
        // The cold-start human shift returned this tray after all 96 pieces
        // crossed the rim. The accepted pose retains the 0.74 degree residual tilt.
        props.accept(
          "produce",
          preset === "p50"
            ? {
              p: [14.39514118382406, 8.192999999996072, 1.258487926709856],
              q: [6.584732759051802e-13, 0.006420843260980757, -1.0254960032193836e-10, 0.9999793861734438],
            }
            : props.vegetablePour.parkedPose(),
        );
        // The physical pour returns independent empty cans to the original trays.
        // Keep each shell and its raised handle at the accepted set-down pose.
        for (
          const [cargo, pose] of [
            ["base", planarPose(14.5912378313, 7.8843797793, 1.05, 0.9412058502)],
            ["beans", planarPose(14.560291, 8.469998, -Math.PI / 2, 0.9409269713)],
          ] as const
        ) {
          if (cargo === "beans" && name !== "beans-in") continue;
          const id = "soup-addition-" + cargo, mesh = props.cargo.get(cargo)?.getObjectByName(id);
          if (!mesh) throw new Error("Missing returned soup vessel " + id);
          props.soupAdditions.root.attach(mesh);
          expect(props.soupAdditions.accept(id, pose)).toBe(true);
          mesh.traverse((node) => {
            if (node.userData.liquid) node.visible = false;
          });
          returnedCans.push({ id, mesh, holder: null });
        }
      }
      props.update(b);
      if (name !== "pasta-in") {
        // Begin at the measured pour checkpoint while keeping the original
        // metal trays and empty tin shells in the collision world. The separate
        // soup addition tests drive both tins from their actual worker grasps.
        const zero = { waterKg: 0, pasteKg: 0, seasoningKg: 0, beansKg: 0 };
        const dose = name === "broth"
          ? {
            ...zero,
            waterKg: minestroneIngredients.brothWaterKg,
            pasteKg: minestroneIngredients.tomatoPasteKg,
            seasoningKg: minestroneIngredients.beefBaseAndSeasoningKg,
          }
          : { ...zero, beansKg: minestroneIngredients.beansDrainedKg };
        expect(b.receiveSoupAddition(worker.id, dose, zero)).toBe(true);
      }
      const kitchen = await model("assets/commissary_catering_3200.glb"), shell = m.room_shell;
      const contacts = new ServiceContacts(
        kitchen,
        createKitchenMovers(kitchen, m),
        addRichKitchenProps(new Scene(), shell.width_m, shell.depth_m, shell.ceiling_height_m),
        m.fixtures,
      );
      const cad = new KitchenCadFleet();
      const fleet = new CommissaryFleetController(room, "service");
      fleet.startServiceShift("human");
      const packet = fleet.snapshot(),
        crew = new KitchenStaffCrew(rig),
        station = name === "pasta-in" ? "pasta" : "soup";
      const first = stir.plan(b, a, preset)!, d = st[station], dx = Math.cos(d.yaw), dy = Math.sin(d.yaw);
      let x = 0, y = 0;
      for (let reach = 0.36; reach < 1.05; reach += 0.025) {
        x = first.stancePoint.x - reach * dx;
        y = -first.stancePoint.z - reach * dy;
        if (walk.clear([x, y], [x, y])) break;
      }
      const goal = { x, y, yaw: d.yaw }, dt = 1 / 30, keys = new Set<string>();
      let last = "",
        seq = 0,
        same = 0,
        approach = 0,
        frozen = false,
        dry = false,
        returned = false,
        obstruction = false,
        blockedTicks = 0;
      for (let tick = 0; tick < 5100; tick++) {
        const plan = stir.plan(b, a)!;
        const aim = plan.target.clone(), key = plan.key + "/" + approach;
        if (approach < 2) {
          aim.y += 0.14;
          if (!approach) {
            aim.x = goal.x + 0.20 * dx;
            aim.z = -goal.y - 0.20 * dy;
          }
        }
        if (key !== last) {
          crew.dispatch({
            staff_id: worker.id,
            preset,
            seq: ++seq,
            ...(seq === 1 ? { at: { x: x - 0.70 * dx, y: y - 0.70 * dy, yaw: d.yaw } } : {}),
            goal,
            walk_facing_rad: d.yaw,
            activity: "prep",
            carry_hand: plan.held ? "right" : "both",
            free_hand: "tuck",
            gesture: plan.gesture,
            work_point: { x: aim.x, y: -aim.z, z: aim.y },
          });
          same = 0;
          last = key;
          keys.add(plan.key.split("/").at(-1)!);
        }
        const motions = crew.propose(dt);
        contacts.resolve(
          cad,
          packet,
          packet,
          motions,
          () => {},
          [...props.physical(b, motions), ...returnedCans],
          new Map([[worker.id, plan.toolId]]),
          dt,
          [],
        );
        const r = contacts.last!.agents.get(worker.id)!;
        if (r.carried[plan.toolId]) stir.accept(plan.toolId, r.carried[plan.toolId]!);
        crew.commitFraction(worker.id, r.fraction);
        const f = crew.frames()[0]!, hand = f.sockets.pinch_grip_R;
        const dryProbe = frozen && !dry && r.fraction > 0.99;
        const priorTravel = stir.snapshot()[station]!.tangentialM;
        const ready = approach === 2 && stir.observe(dryProbe ? empty : b, a, f) === true;
        if (dryProbe) {
          expect(empty[station].contentsKg).toBe(0);
          expect(ready).toBe(false);
          expect(stir.snapshot()[station]!.tangentialM).toBe(priorTravel);
          dry = true;
        }
        if (approach < 2 && aim.distanceTo(new Vector3(hand[0], hand[2], -hand[1])) < 0.065) approach++;
        if (ready && plan.gesture === "stir" && !frozen) {
          const before = stir.snapshot()[station]!.tangentialM;
          expect(stir.observe(b, a, f)).toBe(false);
          expect(stir.observe(b, a, { ...f, time_s: f.time_s + dt / 8 })).toBe(false);
          expect(stir.snapshot()[station]!.tangentialM).toBe(before);
          frozen = true;
        }
        if (ready && plan.gesture === "stir" && !obstruction && stir.snapshot()[station]!.turns > 1) {
          // An 18 mm probe hangs vertically inside the opposite sector of the pot.
          const bowl = stir.root.getObjectByName(plan.toolId)!.getObjectByName("pour_target")!
            .getWorldPosition(new Vector3());
          const orbit = plan.target.clone().sub(new Vector3(hand[0], hand[2], -hand[1])).add(bowl);
          const radius = new Vector3(bowl.x - orbit.x, 0, bowl.z - orbit.z).normalize().multiplyScalar(
            -0.059,
          );
          contacts.world.addFixture("steel-probe", [{
            shape: {
              kind: "cylinder",
              rTop: 0.009,
              rBottom: 0.009,
              halfHeight: 0.16,
              c: [orbit.x + radius.x, -orbit.z - radius.z, d.work[2] + 0.17],
            },
          }]);
          obstruction = true;
        }
        const beforeWork = a.progress;
        b.advance(dt, [{ ...worker, position: [f.root.x, f.root.y], handReady: () => ready }], "measured");
        if (r.fraction < 0.001 && r.contacts.some((c) => c.b.fixture === "steel-probe")) {
          expect(ready).toBe(false);
          expect(a.progress).toBe(beforeWork);
          if (++blockedTicks === 5) contacts.world.removeFixture("steel-probe");
        }
        // Adding room-temperature dry pasta drops the stock below boiling. The
        // heat balance and accepted motion continue during that recovery.
        if (a.progress > beforeWork || stir.snapshot()[station]!.tangentialM > priorTravel) same = 0;
        if (b.completed.has(name)) {
          returned = !stir.physical().find((p) => p.id === plan.toolId)!.holder;
          break;
        }
        if (++same > 230) {
          throw new Error(
            JSON.stringify({
              name,
              key: last,
              goal,
              pinch: f.sockets.pinch_grip_R,
              target: plan.target.toArray(),
              telemetry: stir.snapshot()[station],
              progress: a.progress,
              contacts: r.contacts.slice(0, 2).map((c) => [c.a.agent, c.a.link, c.b.fixture, c.b.shape]),
            }),
          );
        }
      }
      expect(frozen && dry).toBe(true);
      expect(blockedTicks).toBe(5);
      expect(returned).toBe(true);
      expect(b.completed.has(name)).toBe(true);
      const reading = stir.snapshot()[station]!;
      expect(reading.step).toBe("done");
      expect(reading.turns).toBeGreaterThan(1);
      expect(reading.tangentialM).toBeGreaterThan(0.20);
      expect(reading.depthM).toBeGreaterThan(0.003);
      expect(reading.handFoodGapM).toBeGreaterThan(0.03);
      expect(reading.handRimGapM).toBeGreaterThan(0.002);
      expect(keys.has("pickup") && keys.has("stir") && keys.has("withdraw") && keys.has("reseat")).toBe(true);
    },
    120000,
  );
}
