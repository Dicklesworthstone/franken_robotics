import { expect, test } from "bun:test";
import { execFile } from "node:child_process";
import { promisify } from "node:util";
import { type Group, Quaternion, Scene, Vector3 } from "three";
import { GLTFLoader } from "three/addons/loaders/GLTFLoader.js";
import { MeshoptDecoder } from "three/examples/jsm/libs/meshopt_decoder.module.js";
import { addPack } from "./figures/three-kit";
import * as engine from "../static/kitchen/thermal/fs_kitchen_engine.js";
import { KitchenCadFleet } from "./kitchen/body_mesh";
import { CommissaryFleetController, manifestFromKitchenFiles } from "./kitchen/lie_fleet";
import { type MovingFixtures, ServiceContacts } from "./kitchen/meal_contacts";
import { KitchenWalkMap } from "./kitchen/meal_navigation";
import { MealProps } from "./kitchen/meal_props";
import {
  KitchenMealService,
  mealStations,
  type MealWorker,
  minestroneIngredients,
} from "./kitchen/meal_service";
import { measureKitchenLab } from "./kitchen/meal_thermal";
import type { SoupAdditionReceipt } from "./kitchen/meal_soup_additions";

const dir = new URL("../static/kitchen/", import.meta.url);
const file = (p: string) => Bun.file(new URL(p, dir));
const loader = new GLTFLoader();
const model = async (p: string) => (await loader.parseAsync(await file(p).arrayBuffer(), "")).scene;
const manifest = await file("assets/commissary_catering_3200.scene3d.v1.json").json();
const stations = mealStations(manifest.fixtures);
const room = manifestFromKitchenFiles(
  await file("assets/commissary_catering_3200.site_metadata.json").json(),
  manifest,
);
const walk = new KitchenWalkMap(room.room_width_m, room.room_depth_m, room.static_aabbs, 0.30, 1.85);
const { createKitchenMovers, addRichKitchenProps }: {
  createKitchenMovers: (g: Group, m: unknown) => MovingFixtures;
  addRichKitchenProps: (s: Scene, w: number, d: number, h: number) => Group;
} = await import(new URL("kitchen_scene.mjs", dir).href);

const runBun = promisify(execFile);
test("an available cook takes the direct pasta valve stroke and G1 covers an occupied cook", async () => {
  engine.initSync({module: await file("thermal/fs_kitchen_engine_bg.wasm").arrayBuffer()});
  const position = stations.pasta.approach;
  const g1: MealWorker = {id:"right-palm", role:"humanoid", archetype:"g1", tool:"palm-support", position};
  const cook: MealWorker = {id:"line", role:"cook", position};
  for (const [human, hand, selected] of [
    [true, "palm-support", cook.id], [false, "palm-support", g1.id], [false, null, undefined],
  ] as const) {
    const batch = new KitchenMealService(stations, measureKitchenLab(engine), "hybrid", "minestrone", "storage");
    batch.advance(1/30, [{...g1, tool:hand}, {...cook, available:human}], "measured", ["board","cooler","pantry","sink","soup"]);
    expect([...batch.assignments.values()].find(a => a.id === "water")?.worker).toBe(selected);
  }
});

test("G1 fills the pasta kettle from storage and leaves the range with the valve closed", async () => {
  const { stdout } = await runBun(process.execPath, [
    new URL("./kitchen_service_mechanics.ts", import.meta.url).pathname,
    "--mode", "one-cook-g1", "--menu", "minestrone", "--opening", "storage",
    "--job", "water", "--seconds", "150", "--interval", "60",
  ], { timeout: 240000 });
  const end = JSON.parse(stdout.trimEnd().split("\n").at(-1)!);
  expect(end.history).toContainEqual(expect.objectContaining({id: "water", worker: "g1-01"}));
  const control = end.fixedControls.find((c: {job: string}) => c.job === "water");
  expect(control).toMatchObject({worker: "g1-01", released: true});
  expect(control.workTicks).toBeGreaterThan(1000);
  expect(control.clearTicks).toBeGreaterThan(0);
  expect(control.deepestM).toBeGreaterThanOrEqual(-.002001);
  expect(control.deepestM).toBeLessThan(0);
  expect(end.pastaFill.receivedKg).toBeCloseTo(minestroneIngredients.pastaWaterKg, 10);
  expect(end.pastaFill.peakFlowKgS).toBeGreaterThan(0);
  expect(end.pastaFill.valveTravelM + end.pastaFill.airborneKg + end.pastaFill.spilledKg).toBe(0);
}, 250000);

test("a guard and an off-axis G1 palm leave the pasta valve shut", async () => {
  const name = "a guard and an off-axis G1 palm leave the pasta valve shut";
  if (process.env.FROB_G1_FAUCET_TEST !== "1") {
    await runBun(process.execPath, ["test", "-t", name, import.meta.path], {
      env: { ...process.env, FROB_G1_FAUCET_TEST: "1" }, timeout: 95000,
    });
    return;
  }
  await MeshoptDecoder.ready;
  addPack("g1", new Uint8Array(await Bun.file(new URL("../static/figures/g1.bin", import.meta.url)).arrayBuffer()), MeshoptDecoder);
  engine.initSync({module: await file("thermal/fs_kitchen_engine_bg.wasm").arrayBuffer()});
  for (const condition of ["guard", "miss", "opposite hand"] as const) {
    const batch = new KitchenMealService(stations, measureKitchenLab(engine), "hybrid", "minestrone", "storage");
    const props = await MealProps.load(stations, name => model("meal/" + name + ".glb"));
    props.update(batch);
    const kitchen = await model("assets/commissary_catering_3200.glb"), shell = manifest.room_shell;
    const contacts = new ServiceContacts(kitchen, createKitchenMovers(kitchen, manifest),
      addRichKitchenProps(new Scene(), shell.width_m, shell.depth_m, shell.ceiling_height_m), manifest.fixtures);
    const packet = new CommissaryFleetController(room, "service").snapshot();
    const robot = packet.robots.find(r => r.archetype_id === "g1")!;
    packet.robots = [robot];
    const cad = new KitchenCadFleet(), sync = () => cad.sync(packet.robots, robot.id, null, false);
    const filler = props.pastaFiller, dose = minestroneIngredients.pastaWaterKg, dt = 1/30;
    sync();
    const plan = () => filler.robotPlan(robot.id, stations.pasta, cad, dose)!;
    const first = plan();
    robot.pose_blender_m = {...robot.pose_blender_m, x: first.stand[0], y: first.stand[1], yaw: first.yaw};
    sync();
    if (condition === "guard") {
      const cap = props.root.getObjectByName("pasta-filler")!.getObjectByName("control_touch")!.getWorldPosition(new Vector3());
      contacts.world.addFixture("pasta valve guard", [{node:"plate", shape:{
        kind:"box", c:[cap.x - .08, -cap.z, cap.y], half:[.012,.13,.13],
      }}]);
    }
    let hardStops = 0, pressedByRight = 0, finalApproach = 0;
    for (let i = 0; i < 600; i++) {
      const next = plan(), from = robot.pose_blender_m;
      const target = next.target.clone();
      if (next.key.endsWith("/3")) {
        finalApproach++;
        if (condition === "miss") target.z += .15;
      }
      const delta = new Vector3(next.stand[0] - from.x, 0, next.stand[1] - from.y).clampLength(0, .12 * dt);
      const to = {...robot, pose_blender_m:{...from, x:from.x+delta.x, y:from.y+delta.z}};
      let prior = cad.saveWorkGrip(robot.id);
      contacts.resolve(cad, packet, {...packet, robots:[to]}, [], (state, advance) => {
        cad.sync(state.robots, robot.id, null, false);
        if (advance) cad.setWorkTarget(robot.id,target,.024,dt,undefined,next.contactMotion);
        else prior = cad.saveWorkGrip(robot.id);
      }, props.physical(batch), new Map([[robot.id,"pasta-filler"]]), dt, []);
      const accepted = contacts.last!.agents.get(robot.id)!;
      if (accepted.contacts.some(c => c.b.fixture === "pasta valve guard")) hardStops++;
      cad.restoreWorkGrip(robot.id, prior, accepted.fraction);
      robot.pose_blender_m = {...from, x:from.x+delta.x*accepted.fraction,y:from.y+delta.z*accepted.fraction};
      sync();
      filler.observeApproach(robot.id, stations.pasta, cad, dose);
      const touch = contacts.grasp.pastaPalmContact(robot.id);
      if (filler.robotTouch(robot.id, cad, touch)) pressedByRight++;
      // Plant an opposite-hand report at the same contact point while the real right palm compresses the cap.
      filler.advance(dt, filler.robotTouch(robot.id, cad, condition === "opposite hand" && touch
        ? {...touch, a:{...touch.a, link:"left.hand"}} : touch), dose);
    }
    if (condition === "guard") expect(hardStops).toBeGreaterThan(0);
    else expect(finalApproach).toBeGreaterThan(30);
    if (condition === "opposite hand") expect(pressedByRight).toBeGreaterThan(30);
    else expect(pressedByRight).toBe(0);
    expect(filler.snapshot().drawnKg + filler.snapshot().peakValveTravelM).toBe(0);
  }
}, 100000);

test("G1 draws the first kettle charge during a native mixed shift from storage", async () => {
  const { stdout } = await runBun(process.execPath, [
    new URL("./kitchen_service_mechanics.ts", import.meta.url).pathname,
    "--mode",
    "hybrid",
    "--opening",
    "storage",
    "--job",
    "soup-water",
    "--seconds",
    "580",
    "--interval",
    "120",
  ], { timeout: 260000 });
  const last = stdout.trimEnd().split("\n").at(-1) ?? "";
  let end: {
    history: { id: string; worker: string }[];
    soupAdditions: { firstWater: SoupAdditionReceipt };
  };
  try {
    end = JSON.parse(last);
  } catch (cause) {
    throw new Error("Missing final kitchen receipt: " + last.slice(-500), { cause });
  }
  expect(end.history).toContainEqual(expect.objectContaining({ id: "board", worker: "optimus-01" }));
  expect(end.history).toContainEqual(expect.objectContaining({ id: "soup-water", worker: "g1-01" }));
  const water = end.soupAdditions.firstWater;
  expect(water.complete).toBe(true);
  expect(water.received.waterKg).toBeCloseTo(minestroneIngredients.firstWaterKg, 10);
  expect(water.peakValveTravelM).toBeGreaterThan(0);
  expect(water.peakFlowKgS).toBeCloseTo(2.2 * 3.785411784 / 60 * water.peakValveTravelM / 0.015, 8);
  expect(water.peakJetDynamicPressurePa).toBeGreaterThan(0);
  expect(water.jetDynamicPressurePa + water.valveTravelM + water.airborne.waterKg + water.spilled.waterKg)
    .toBe(0);
}, 270000);

for (const condition of ["open", "guarded", "covered", "off-axis"] as const) {
  const name = "G1 meters the real soup valve with the kettle " + condition;
  test(name, async () => {
    // The same process also tests the product's response to an absent OEM CAD
    // pack. Keep the decoded geometry local to this fixture.
    if (process.env.FROB_G1_FAUCET_TEST !== "1") {
      await runBun(process.execPath, ["test", "-t", name, import.meta.path], {
        env: { ...process.env, FROB_G1_FAUCET_TEST: "1" },
        timeout: 100000,
      });
      return;
    }
    await MeshoptDecoder.ready;
    addPack(
      "g1",
      new Uint8Array(await Bun.file(new URL("../static/figures/g1.bin", import.meta.url)).arrayBuffer()),
      MeshoptDecoder,
    );
    engine.initSync({ module: await file("thermal/fs_kitchen_engine_bg.wasm").arrayBuffer() });
    const batch = new KitchenMealService(stations, measureKitchenLab(engine), "hybrid");
    const props = await MealProps.load(stations, (name) => model("meal/" + name + ".glb"));
    props.update(batch);
    const adds = props.soupAdditions,
      kitchen = await model("assets/commissary_catering_3200.glb"),
      shell = manifest.room_shell;
    const contacts = new ServiceContacts(
      kitchen,
      createKitchenMovers(kitchen, manifest),
      addRichKitchenProps(new Scene(), shell.width_m, shell.depth_m, shell.ceiling_height_m),
      manifest.fixtures,
    );
    adds.connectBearings(contacts.world);
    const fleet = new CommissaryFleetController(room, "service"), packet = fleet.snapshot();
    const robot = packet.robots.find((r) => r.archetype_id === "g1")!;
    packet.robots = [robot];
    const cad = new KitchenCadFleet(), palm = new Vector3(), rotation = new Quaternion();
    const sync = () => cad.sync(packet.robots, robot.id, null, false);
    sync();
    expect(cad.workToolKind(robot.id)).toBe("palm-support");
    let report = adds.snapshot().firstWater;
    const worker: MealWorker = {
      id: robot.id,
      role: "humanoid",
      archetype: "g1",
      tool: cad.workToolKind(robot.id),
      position: stations.soup.approach,
      atDock: () => true,
      handReady: (a) => a.id !== "soup-water" || report.complete,
    };
    const chef: MealWorker = {
      id: "chef-prep",
      role: "cook",
      position: stations.board.approach,
      atDock: () => true,
    };
    // Advance recipe prerequisites to the handoff, then use measured receiving,
    // the real contact world, and accepted joint motion for this entire operation.
    for (let t = 0; t < 5000 && batch.assignments.get(robot.id)?.id !== "soup-water"; t++) {
      batch.advance(1, [worker, chef]);
    }
    const assignment = batch.assignments.get(robot.id)!;
    expect(assignment.id).toBe("soup-water");
    const initialWater = batch.soup.waterKg + batch.soup.evaporatedKg;
    props.update(batch);
    const first = adds.robotValvePlan(batch, assignment, cad)!;
    robot.pose_blender_m = {
      ...robot.pose_blender_m,
      x: first.stand[0],
      y: first.stand[1],
      yaw: first.yaw,
      pitch: 0,
      roll: 0,
    };
    sync();
    const dt = 1 / 30, button = adds.plan(batch, assignment, "g1")?.target;
    if (!button) throw new Error("Missing soup valve target for the assigned G1");
    if (condition === "guarded") {
      contacts.world.addFixture("closed-lever-guard", [{
        node: "guard",
        shape: { kind: "box", c: [button.x - 0.085, -button.z, button.y], half: [0.012, 0.10, 0.10] },
      }]);
    } else if (condition === "covered") {
      const lid = props.root.getObjectByName("asset_nsf_stockpot_20qt_lid");
      if (!lid) throw new Error("Missing stockpot lid");
      lid.visible = true;
    }
    const open = condition === "open" || condition === "off-axis";
    const across = new Vector3(Math.sin(stations.soup.yaw), 0, Math.cos(stations.soup.yaw));
    let guardBlocks = 0, pressedFrames = 0, heldAfterDose = 0, firstBoundsTouch = false;
    let dryTicks = 0, dryShapes: [number, number] | undefined, retreated = false, clearedAcross = false;
    let meteringTicks = 0;
    for (let i = 0; i < 1800 && !report.complete; i++) {
      const next = adds.robotValvePlan(batch, assignment, cad)!;
      const target = next.target.clone();
      if (condition === "off-axis") {
        if (next.key.endsWith("/retract")) {
          expect(dryTicks).toBeGreaterThanOrEqual(9);
          retreated = true;
        }
        if (next.key.endsWith("/align") && !clearedAcross) {
          expect(retreated).toBe(true);
          if (!dryShapes) throw new Error("Missing the original dry palm and plunger pair");
          const gaps = contacts.world.gapsBetween(
            {agent: robot.id, link: "right.hand", shape: [dryShapes[0]]},
            {fixture: "vessel:soup-addition-water-valve", shape: [dryShapes[1]]}, 0.12);
          expect(gaps.length).toBe(1);
          expect(gaps[0]!.gap_m).toBeGreaterThan(0.020);
          expect(report.peakFlowKgS + report.airborne.waterKg + report.received.waterKg).toBe(0);
          clearedAcross = true;
        }
        // Approach 26 mm across the real 28 mm button until the independent
        // face sensor orders a retry. Preserve the production step length.
        if (!retreated && report.phase === "valve" && next.key.endsWith("/g1/4")) {
          expect(cad.readToolFrame(robot.id, palm, rotation)).toBe(true);
          const lead = palm.distanceTo(target);
          target.copy(next.goal).addScaledVector(across, -0.026).sub(palm).clampLength(0, lead).add(palm);
        }
      }
      const from = robot.pose_blender_m;
      expect(walk.clear([from.x, from.y], next.stand)).toBe(true);
      const toward = new Vector3(next.stand[0] - from.x, 0, next.stand[1] - from.y).clampLength(0, 0.12 * dt);
      const proposed = { ...robot, pose_blender_m: { ...from, x: from.x + toward.x, y: from.y + toward.z } };
      adds.prepareRobotValve(assignment, cad);
      let prior = cad.saveWorkGrip(robot.id);
      contacts.resolve(
        cad,
        packet,
        { ...packet, robots: [proposed] },
        [],
        (state, advance) => {
          cad.sync(state.robots, robot.id, null, false);
          if (!advance) {
            prior = cad.saveWorkGrip(robot.id);
            return;
          }
          if (!open || report.phase !== "unpress" || heldAfterDose >= 12) {
            cad.setWorkTarget(robot.id, target, 0.024, dt, undefined, next.contactMotion);
          }
        },
        props.physical(batch),
        new Map(),
        dt,
        [],
      );
      const accepted = contacts.last?.agents.get(robot.id);
      if (!accepted) throw new Error("The CCD resolver did not return the G1 hand and chassis");
      cad.restoreWorkGrip(robot.id, prior, accepted.fraction);
      robot.pose_blender_m = {
        ...from,
        x: from.x + toward.x * accepted.fraction,
        y: from.y + toward.z * accepted.fraction,
      };
      sync();
      expect(cad.readToolFrame(robot.id, palm, rotation)).toBe(true);
      batch.advance(dt, [worker], "measured");
      const previous = report;
      report = adds.observeRobotWater(batch, assignment, cad, dt)!;
      expect(adds.observeRobotWater(batch, assignment, cad, dt)).toEqual(report);
      expect(batch.receiveSoupAddition(robot.id, report.received, report.spilled, report.complete)).toBe(
        true,
      );
      expect(previous.remainingDose.waterKg - report.remainingDose.waterKg).toBeLessThanOrEqual(
        2.2 * 3.785411784 / 60 * dt + 1e-12,
      );
      expect(report.flowKgS * dt).toBeCloseTo(
        previous.remainingDose.waterKg - report.remainingDose.waterKg,
        12,
      );
      const usable = accepted.touches.filter((c) =>
        c.a.agent === robot.id && c.a.link === "right.hand" &&
        c.b.fixture === "vessel:soup-addition-water-valve" && c.compliant
      );
      if (!retreated && report.peakValveTravelM === 0) {
        const rim = usable.find((c) => c.gap_m <= contacts.world.skin);
        if (rim) {
          dryTicks++;
          dryShapes = [rim.a.shape, rim.b.shape];
        } else dryTicks = 0;
      }
      if (
        usable.some((c) => c.gap_m < 0) && report.peakValveTravelM === 0
      ) {
        firstBoundsTouch = true;
      }
      if (report.valveTravelM > 0) {
        expect(usable.some((c) => c.gap_m < 0)).toBe(true);
        expect(report.valveTravelM).toBeLessThanOrEqual(0.015);
        if (condition === "off-axis") expect(clearedAcross).toBe(true);
        if (report.flowKgS > 0 && report.valveTravelM >= 0.0015 && report.valveTravelM <= 0.0017) {
          meteringTicks++;
        }
        pressedFrames++;
      }
      if (open && previous.phase === "unpress" && heldAfterDose < 12) {
        expect(report.complete).toBe(false);
        expect(report.flowKgS).toBe(0);
        expect(report.valveTravelM).toBeGreaterThan(0);
        heldAfterDose++;
      }
      if (condition === "guarded" && accepted.contacts.some((c) => c.b.fixture === "closed-lever-guard")) {
        expect(accepted.fraction).toBeLessThan(1);
        if (++guardBlocks >= 12) break;
      }
      if (
        condition === "covered" && report.spilled.waterKg >= minestroneIngredients.firstWaterKg - 1e-10
      ) break;
      if (i === 1799) {
        throw new Error(
          JSON.stringify({
            stand: next.stand,
            root: robot.pose_blender_m,
            button: button.toArray(),
            palm: palm.toArray(),
            key: next.key,
            report,
            contacts: accepted.contacts.map(
              (c) => [c.a.link, c.a.shape, c.b.fixture, c.b.shape, c.gap_m, c.normal],
            ),
            pad: contacts.world.gapsBetween(
              { agent: robot.id, link: cad.saveWorkGrip(robot.id)?.hand === 1 ? "left.hand" : "right.hand" },
              { fixture: "vessel:soup-addition-water-valve" },
              0.15,
            ).map((c) => [c.a.link, c.a.shape, c.b.shape, c.gap_m, c.normal]),
          }),
        );
      }
    }
    if (condition === "guarded") {
      expect(guardBlocks).toBe(12);
      expect(
        report.peakValveTravelM + report.peakFlowKgS + report.airborne.waterKg + report.received.waterKg +
          report.spilled.waterKg,
      ).toBe(0);
      expect(report.remainingDose.waterKg).toBe(minestroneIngredients.firstWaterKg);
      expect(report.complete).toBe(false);
      return;
    }
    expect(pressedFrames).toBeGreaterThan(12);
    expect(firstBoundsTouch).toBe(true);
    expect(meteringTicks).toBeGreaterThan(30);
    if (condition === "off-axis") expect(clearedAcross).toBe(true);
    expect(report.peakValveTravelM).toBeGreaterThan(0);
    expect(report.peakValveTravelM).toBeLessThanOrEqual(0.015);
    expect(report.peakFlowKgS).toBeCloseTo(2.2 * 3.785411784 / 60 * report.peakValveTravelM / 0.015, 5);
    expect(report.peakJetDynamicPressurePa).toBeCloseTo(
      500 * (report.peakFlowKgS / (1000 * Math.PI * 0.0045 ** 2)) ** 2,
      8,
    );
    expect(adds.snapshot().broth.remainingDose.waterKg).toBe(minestroneIngredients.brothWaterKg);
    if (condition === "covered") {
      expect(report.complete).toBe(false);
      expect(report.spilled.waterKg).toBeCloseTo(minestroneIngredients.firstWaterKg, 9);
      expect(report.received.waterKg + report.remainingDose.waterKg + report.airborne.waterKg).toBe(0);
      expect(batch.soup.waterKg + batch.soup.evaporatedKg).toBeCloseTo(initialWater, 9);
      return;
    }
    expect(heldAfterDose).toBe(12);
    expect(report.complete).toBe(true);
    expect(report.received.waterKg).toBeCloseTo(minestroneIngredients.firstWaterKg, 9);
    expect(report.valveTravelM).toBe(0);
    expect(report.remainingDose.waterKg + report.spilled.waterKg + report.airborne.waterKg).toBe(0);
    expect(batch.soup.waterKg + batch.soup.evaporatedKg - initialWater).toBeCloseTo(
      minestroneIngredients.firstWaterKg,
      9,
    );
    batch.advance(dt, [worker], "measured");
    expect(batch.history.some((h) => h.worker === robot.id && h.id === "soup-water")).toBe(true);
  }, 110000);
}
