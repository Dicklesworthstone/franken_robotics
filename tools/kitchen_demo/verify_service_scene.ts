/** Exercise the published kitchen page through Chrome. Accept either an existing launcher URL or a built site. */
import assert from "node:assert/strict";
import { createHash } from "node:crypto";
import { createRequire } from "node:module";
import { resolve, sep } from "node:path";
import { parseArgs } from "node:util";
import { observeCheckpointWorker } from "./observe_checkpoint_worker.mjs";
import { writeShiftLine } from "../../web/src/kitchen/shift_report";

const { chromium } = createRequire(new URL("../../web/package.json", import.meta.url))("playwright-core");
const { values } = parseArgs({
  options: {
    site: { type: "string" },
    url: { type: "string" },
    seconds: { type: "string", default: "5" },
    timeout: { type: "string", default: "120" },
    screenshot: { type: "string" },
    video: { type: "string" },
    station: { type: "string" },
    follow: { type: "string" },
    "video-from": { type: "string" },
    pours: { type: "string", default: "0" },
    job: { type: "string" },
    "control-job": { type: "string" },
    renderer: { type: "string" },
    mode: { type: "string", default: "hybrid" },
    menu: { type: "string" },
    opening: { type: "string", default: "storage" },
    complete: { type: "boolean", default: false },
    "advance-cooking": { type: "boolean", default: false },
    checkpoint: { type: "boolean", default: false },
    reconnect: { type: "boolean", default: false },
    "cold-cad": { type: "boolean", default: false },
    "tray-grip": { type: "boolean", default: false },
    "preview-clock": { type: "boolean", default: false },
    "fourth-optimus": { type: "boolean", default: false },
    speed: { type: "string", default: "1" },
  },
});
const site = resolve(values.site ?? "web/out"),
  seconds = Number(values.seconds),
  timeout = Number(values.timeout),
  pours = Number(values.pours);
// A docked operation can follow a camera-guided delivery. Verify both jobs when requested.
const controlJob = values["control-job"] ?? values.job;
assert(!values["control-job"] || values.checkpoint, "A control job requires the trained checkpoint");
assert(seconds > 0 && timeout > 0 && timeout < 3500);
assert(values.opening === "storage" || values.opening === "pass");
assert(!values["advance-cooking"] || values.complete && values.opening === "storage",
  "Advancing unattended cooking requires a complete shift from storage");
assert(values.mode === "hybrid" || values.mode === "human");
assert(values.speed === "1" || values.speed === "2");
const routes = ["webgpu", "webgl", "webgl2"];
assert(values.renderer === undefined || routes.includes(values.renderer));
assert(!(values.follow && values.station), "Choose a robot or a station for the camera");
if (values.reconnect || values["cold-cad"] || values["preview-clock"] || values.checkpoint) {
  assert.equal(values.mode, "hybrid", "Camera verification needs a robot crew");
}
if (values["tray-grip"]) assert(values.job === "produce" && values.mode === "hybrid" && values.opening === "storage",
  "Checking the grip panel needs the hybrid raw produce delivery");
if (values["fourth-optimus"]) assert(values.mode === "hybrid" && values.opening === "storage",
  "The cold four-robot roster requires hybrid mode from storage");
if (!values.url) {
  assert(await Bun.file(resolve(site, "kitchen/index.html")).exists(), "Build the kitchen site first");
}
const staticSite = values.url ? null : Bun.serve({
  hostname: "127.0.0.1",
  port: 0,
  async fetch(request) {
    const pathname = decodeURIComponent(new URL(request.url).pathname),
      file = resolve(site, "." + pathname + (pathname.endsWith("/") ? "index.html" : ""));
    if (!file.startsWith(site + sep)) return new Response(null, { status: 403 });
    const asset = Bun.file(file);
    return await asset.exists() ? new Response(asset, {
      headers: {"Content-Type": /\.m?js$/.test(file) ? "text/javascript" : asset.type},
    }) : new Response(null, { status: 404 });
  },
});
const url = new URL(values.url ?? new URL("/kitchen/", staticSite!.url).href);
const needsSideDish = pours > 50 ||
  [values.job, values["control-job"]].some(job => /^(?:broccoli|lemon)-/.test(job ?? ""));
if (values.menu !== undefined) url.searchParams.set("menu", values.menu);
else if (!url.searchParams.has("menu") && needsSideDish) {
  url.searchParams.set("menu", "soup-and-broccoli");
}
const requestedMenu = url.searchParams.get("menu");
assert(requestedMenu === null || requestedMenu === "minestrone" || requestedMenu === "soup-and-broccoli",
  "Choose minestrone or soup-and-broccoli");
assert(!needsSideDish || requestedMenu === "soup-and-broccoli",
  "The requested side-dish job or extra portions require the broccoli menu");
assert(Number.isInteger(pours) && pours >= 0 && pours <= 75);
if (values.renderer) url.searchParams.set("renderer", values.renderer);
// This scenario checks that a lost worker stops the entire evaluation
// until every body has reconnected. Live service uses nominal control.
if (values.reconnect) url.searchParams.set("evaluation", "lockstep");
// The page downloads BADAS only when asked. A lockstep evaluation always loads its own reference model.
if (url.searchParams.get("evaluation") !== "lockstep" && !url.searchParams.has("badas")) url.searchParams.set("badas", "webgpu");
const browser = await chromium.launch({
  channel: "chrome",
  headless: true,
  args: [
    ...(process.platform === "darwin" ? ["--use-gl=angle", "--use-angle=metal"] : []),
    "--enable-gpu",
    "--enable-unsafe-webgpu",
    "--ignore-gpu-blocklist",
  ],
});
try {
  const page = await browser.newPage({ viewport: { width: 1440, height: 900 } });
  const errors: string[] = [];
  const injectedLoss = "Service verifier interrupted the on-device BADAS worker";
  page.on("pageerror", (e: Error) => {
    if (!(values.reconnect && e.message === injectedLoss)) errors.push(e.message);
  });
  type EyeFrame = {robot_id: string; generation: number; frame_seq: number; exposure_tick: number; capture_time_s: number};
  const sent = new Map<string, EyeFrame & {rgb: string}>();
  let sentCount = 0;
  if (values["cold-cad"] || values["preview-clock"]) {
    await observeCheckpointWorker(page, {received: undefined, sent: (frame: EyeFrame & {rgb_base64: string}) => {
      sentCount++;
      if (!values["preview-clock"]) return;
      const {robot_id, generation, frame_seq, exposure_tick, capture_time_s} = frame;
      sent.set(robot_id, {robot_id, generation, frame_seq, exposure_tick, capture_time_s,
        rgb: createHash("sha256").update(frame.rgb_base64, "base64").digest("hex")});
    }});
  }
  const stats = () =>
    page.evaluate((checkpoint: boolean) => {
      const kitchen = (window as any).__KITCHEN_DEMO__, frame = kitchen?.getStats();
      if (!frame) return frame;
      const packet = kitchen.getLatestState();
      if (frame.selfContacts?.length) {
        const stopped = new Set(frame.selfContacts.map((c: any) => c.robot));
        frame.stoppedPoses = Object.fromEntries(packet.robots.filter((r: any) => stopped.has(r.id)).map((r: any) =>
          [r.id, {root: r.pose_blender_m, joints: r.joints}]));
      }
      const board = frame.meal?.assignments.find((a: {id: string; phase: string}) =>
        a.id === "board" && a.phase === "deliver");
      const carrier = board && packet.robots.find((r: {id: string}) => r.id === board.worker);
      if (carrier) frame.boardCarrier = {
        id: carrier.id, tick: frame.tick, yawRad: carrier.pose_blender_m.yaw,
        targetYawRad: carrier.desired_pose_blender_m.yaw, massKg: carrier.payload?.mass_kg,
        feetSettled: carrier.joints.world_settled,
      };
      if (!checkpoint) return frame;
      frame.controls = packet.robots.map((r: any) => ({
        id: r.id,
        x: r.pose_blender_m.x,
        y: r.pose_blender_m.y,
        fusion: r.wm_fusion,
        nominalYaw: r.raw_subgoal_blender_m.yaw,
        targetYaw: r.desired_pose_blender_m.yaw,
        motorPowerW: r.mechanics.actuators.reduce(
          (sum: number, motor: { power_w: number }) => sum + Math.abs(motor.power_w),
          0,
        ),
      }));
      return frame;
    }, Boolean(values.checkpoint));
  let heldPack: Promise<void> | undefined;
  let releasePack: (() => void) | undefined;
  let framesBeforePack = 0;
  if (values["cold-cad"]) {
    const gate = new Promise<void>(resolve => { releasePack = resolve; });
    heldPack = page.waitForRequest(request => new URL(request.url()).pathname === "/figures/g1.bin",
      {timeout: 45000}).then(() => {});
    await page.route(request => request.pathname === "/figures/g1.bin", async route => {
      await gate;
      await route.continue();
    });
  }
  await page.goto(url.href, {waitUntil: heldPack ? "domcontentloaded" : "load"});
  const params = new URL(page.url()).searchParams;
  const servedMenu = params.get("menu");
  const menu = servedMenu ?? "minestrone";
  if (requestedMenu !== null) assert.equal(menu, requestedMenu);
  assert(menu === "minestrone" || menu === "soup-and-broccoli");
  const withBroccoli = menu === "soup-and-broccoli";
  assert(withBroccoli || pours <= 50, "The two-dish menu has 50 portions");
  const requestedRenderer = params.get("renderer");
  const expectedRenderer = requestedRenderer && routes.includes(requestedRenderer)
    ? requestedRenderer : (params.get("evaluation") === "lockstep" ? "webgl" : "webgl2");
  if (heldPack) {
    await heldPack;
    await page.waitForFunction(() => {
      const error = (window as any).__KITCHEN_DEMO__?.getStats().error;
      if (error) throw new Error(error);
      return document.getElementById("stage-message")?.textContent?.includes("Preparing kitchen lighting and robot models");
    }, null, {polling: 150, timeout: 60000});
    const pending = await stats();
    assert.equal(pending.tick, 0, "Cold geometry must hold mechanics");
    assert.equal(pending.renderReady, false, "The overview must wait for the detailed fleet");
    framesBeforePack = sentCount;
    assert.equal(framesBeforePack, 0, "All robot eyes must wait for the entire fleet");
    assert.equal(pending.crewCameras.length, 0);
    assert(!page.workers().some(w => new URL(w.url()).pathname === "/kitchen/badas_webgpu_worker.mjs"),
      "Cold CAD must precede checkpoint initialization");
    releasePack!();
    releasePack = undefined;
  }
  await page.waitForFunction(
    () => {
      const s = (window as any).__KITCHEN_DEMO__?.getStats();
      if (s?.checkpointError) throw Error(s.checkpointError);
      return (s?.renderReady && s.wmMode === "webgpu" && s.tick > 0 && s.meal?.elapsedS >= 0.5) || s?.error;
    },
    null,
    { timeout: timeout * 1000 },
  );
  const first = await stats();
  assert(!first.error, first.error);
  assert.equal(first.wmMode, "webgpu");
  assert.equal(first.checkpointSha256, "ef0e12517cbea460e644e8aa6153f52923306b1cc7651fc74ed5551688c011c7");
  assert.equal(first.meal.menu, menu);
  assert.equal(await page.locator("#meal-menu").inputValue(), menu);
  if (first.meal.startAt === "storage") {
    assert.equal(await page.locator("#meal-progress").evaluate((bar: HTMLProgressElement) => bar.max), withBroccoli ? 27 : 20);
  }
  const requestedRobot = params.get("robot");
  const hybridArchetypes = ["optimus", "g1", "quad-arm"];
  if (requestedRobot && !hybridArchetypes.includes(requestedRobot)) hybridArchetypes.push(requestedRobot);
  const defaultHybridArchetypes = [...hybridArchetypes];
  assert.deepEqual(first.robotArchetypes, hybridArchetypes);
  if (requestedRobot) {
    assert.equal(first.robotArchetypes[first.robotIds.indexOf(first.focalRobot)], requestedRobot);
  }
  const checkRenderer = (s: { rendererRoute: string; renderer: string; rendererFallbacks: string[] }) => {
    assert.equal(s.rendererRoute, expectedRenderer, [s.renderer, ...s.rendererFallbacks].join("\n"));
    assert.deepEqual(s.rendererFallbacks, []);
  };
  checkRenderer(first);
  if (heldPack) {
    await page.waitForFunction((count: number) => {
      const s = (window as any).__KITCHEN_DEMO__.getStats();
      return s.error || s.crewCameras.length === count && s.crewCameras.every((c: any) =>
        c.frames >= 16 && c.inferences > 0 && c.applied?.generation === c.generation &&
        c.applied.robot_id === c.robot && c.applied.frame_seq >= 16 &&
        Number.isSafeInteger(c.applied.exposure_tick) && c.applied.exposure_tick < c.applied.tick &&
        c.applied.tick === c.applied.received_tick + 1 &&
        c.applied.source === "badas3-webgpu" && c.speedSource === "sensor" && c.controlSteps === 64);
    }, hybridArchetypes.length, {polling: 150, timeout: timeout * 1000});
    const resumed = await stats();
    assert(!resumed.error, resumed.error);
    checkRenderer(resumed);
    await writeShiftLine(JSON.stringify({loadedCad: {framesBeforePack, resumedTick: resumed.tick, cameras: resumed.crewCameras}}));
  }
  assert.equal(first.physicsBackend, "rust-wasm-delassus-frob-lie");
  assert.equal(first.meal.people.length, 2);
  assert(first.meal.people.every((p: any) => p.volumes === 15));
  assert.deepEqual([...first.equipmentFixtures].sort(), [
    "blast-chiller-15pan", "booster-36kw-comm",
    "combi-rollin-1", "combi-rollin-2", "combi-rollin-3", "dish-clean-table", "dish-soiled-table",
    "dishwasher-conveyor-1", "grater-prep-1", "grater-prep-2",
    "griddle-48-1", "holding-cab-1", "holding-cab-2", "holding-cab-3", "hood-hotline-24ft", "hood-kettle-12ft", "hood-type2-dish",
    "icemachine-comm-1", "kettle-40gal-1",
    "preptable-prep-1", "preptable-prep-2",
    "preptable-prep-3", "preptable-prep-4", "preptable-prep-5", "preptable-prep-6", "preptable-staging-scale",
    "processor-prep-1", "processor-prep-2", "range-6b-1", "range-6b-2", "scale-staging-1", "scale-staging-2",
    "shelving-cold-1", "shelving-cold-2", "shelving-pack-1", "shelving-pack-2", "slicer-prep-1", "slicer-prep-2",
    "speedrack-1", "speedrack-2", "speedrack-3", "speedrack-4",
    "speedrack-5", "speedrack-6", "speedrack-7", "speedrack-8", "tilt-skillet-40gal-1", "veg-sink-prep-1",
    "walkin-cooler-14x16", "walkin-freezer-10x14",
  ], "The rendered kitchen must contain every fitted fixture");
  const assembly = await page.request.get(new URL("assets/commissary_catering_3200.fsim.json", page.url()).href);
  assert(assembly.ok(), "The served commissary assembly must be readable");
  const { walk_ins } = await assembly.json() as {
    walk_ins: { fixture_id: string; evaporator_capacity_w: number; setpoint_k: number }[];
  };
  for (const [key, fixture, ratedW, setpointC] of [
    ["cooler", "walkin-cooler-14x16", 4200, 3],
    ["freezer", "walkin-freezer-10x14", 3800, -18],
  ] as const) {
    const spec = walk_ins.find(row => row.fixture_id === fixture);
    assert(spec, `Missing walk-in specification for ${fixture}`);
    assert.equal(spec.evaporator_capacity_w, ratedW, `${fixture} nameplate`);
    assert(Math.abs(spec.setpoint_k - 273.15 - setpointC) < 1e-9);
    const room = first.meal.appliances[key];
    assert.equal(room.fixture, fixture);
    assert.equal(room.source, "FrankenSim kitchen_cold");
    assert(Math.abs(room.setpointC - setpointC) < 1e-9);
    assert(Number.isFinite(room.airC) && Number.isFinite(room.stockCoreMinC) && Number.isFinite(room.stockCoreMaxC));
    assert(room.stockCoreMinC <= room.stockCoreMaxC);
    assert(Number.isFinite(room.capacityW) && room.capacityW > 0);
    assert(Number.isFinite(room.coolingW) && room.coolingW >= 0 && room.coolingW <= room.capacityW);
    assert(Number.isFinite(room.electricJ) && room.electricJ > 0 && Number.isFinite(room.storedJ));
    // The twin balances air, structure, stock and moisture against its metered heat gains and extraction.
    assert(Number.isFinite(room.closure) && room.closure >= 0 && room.closure < 1e-9, `${fixture} first-law closure ${room.closure}`);
  }
  if (values.reconnect) {
    const freshCrew = ({generation, count}: {generation: number; count: number}) => {
      const state = (window as any).__KITCHEN_DEMO__.getStats();
      if (state.checkpointError) throw Error(state.checkpointError);
      return state.wmMode === "webgpu" && state.crewCameras.length === count &&
        state.crewCameras.every((c: any) =>
          c.generation > generation && c.applied?.source === "badas3-webgpu" &&
          c.applied.generation === c.generation && c.applied.robot_id === c.robot &&
          c.applied.frame_seq >= 16 && c.applied.tick === c.applied.received_tick + 1
        );
    };
    const waitForCrew = async (generation: number) => {
      try {
        await page.waitForFunction(freshCrew, {generation, count: hybridArchetypes.length}, {timeout: timeout * 1000});
      } catch (error) {
        const s = await stats();
        console.error(
          "Waiting for crew generation above",
          generation,
          s.wmMode,
          s.tick,
          s.crewCameras,
          await page.locator("#world-model").textContent(),
        );
        throw error;
      }
    };
    await waitForCrew(0);
    const generation = Math.max(...(await stats()).crewCameras.map((c: any) => c.generation));
    const worker = page.workers().find(w => new URL(w.url()).pathname === "/kitchen/badas_webgpu_worker.mjs");
    assert(worker, "The running kitchen must own a dedicated checkpoint worker");
    await worker.evaluate((message: string) => { setTimeout(() => { throw Error(message); }, 0); }, injectedLoss);
    await page.waitForFunction(() => {
      const s = (window as any).__KITCHEN_DEMO__.getStats();
      return s.wmMode === "unavailable" && s.checkpointError && s.serviceCameraHold === "connection" && !s.crewCameras.length;
    });
    const held = await stats();
    assert(held.checkpointError.includes(injectedLoss), "The hold must identify the interrupted worker");
    await page.evaluate(() =>
      new Promise<void>((done) => requestAnimationFrame(() => requestAnimationFrame(() => done())))
    );
    const still = await stats();
    assert.equal(still.tick, held.tick);
    assert.equal(still.meal.elapsedS, held.meal.elapsedS);
    assert.deepEqual(still.meal.people, held.meal.people);
    assert.equal(await page.locator("#meal-heat").isDisabled(), true);
    await writeShiftLine(JSON.stringify({ cameraHeld: { tick: held.tick, mealSeconds: held.meal.elapsedS } }));
    await page.getByRole("button", {name: "Retry model loading"}).click();
    await waitForCrew(generation);
    const resumed = await stats();
    assert(resumed.tick > held.tick && resumed.meal.elapsedS > held.meal.elapsedS);
    await writeShiftLine(
      JSON.stringify({
        reconnected: {
          heldTick: held.tick,
          resumedTick: resumed.tick,
          heldMealSeconds: held.meal.elapsedS,
          generations: resumed.crewCameras.map((c: any) => c.generation),
        },
      }),
    );
  }
  if (values.mode === "human") {
    await page.locator("#actuator-bars .act-val").first().waitFor();
  }
  if (values.mode !== "hybrid" || values.opening !== "storage") {
    await page.locator("#meal-crew").selectOption(values.mode);
    await page.locator("#meal-opening").selectOption(values.opening);
    await page.locator("#meal-start").click();
  }
  if (values["fourth-optimus"]) {
    await page.evaluate(() => (window as any).__KITCHEN_DEMO__.addRobot("optimus"));
    await page.waitForFunction(() => (window as any).__KITCHEN_DEMO__.getStats().robotIds.includes("optimus-02"),
      null, { timeout: 30_000 });
    hybridArchetypes.push("optimus");
  }
  if (values.speed === "2") {
    const speed = page.locator("#speed-scale");
    await speed.click();
    await speed.click();
    assert.equal(await speed.textContent(), "2× Speed");
  }
  if (values.opening === "pass") {
    assert.equal(await page.locator("#meal-view").getAttribute("aria-pressed"), "true");
  }
  if (values.station) {
    await page.locator("#meal-station-view").selectOption(values.station);
    await page.waitForFunction(() => (window as any).__KITCHEN_DEMO__.getStats().viewMode === "station");
    assert(await page.locator("#meal-readings").isVisible(), "Choosing a station must expose its physical readings");
  }
  if (values.follow) {
    const activeRobots = (await stats()).robotIds;
    assert(
      activeRobots.includes(values.follow) && values.mode === "hybrid",
      "Choose a robot on this shift",
    );
    await page.locator(`#fleet button.robot[data-robot="${values.follow}"]`).click();
    await page.locator("#track").click();
    await page.waitForFunction(() => (window as any).__KITCHEN_DEMO__.getStats().viewMode === "track");
    assert.equal(await page.locator("#workspace").getAttribute("data-hud-hidden"), "false");
  }
  let recording = Boolean(values.video && !values["video-from"]);
  if (recording) {
    await page.screencast.start({ path: resolve(values.video!), size: { width: 1440, height: 900 } });
  }
  const poured = (meal: { portions: { soup: number; pasta: number; broccoli: number } }) =>
    meal.portions.soup + meal.portions.pasta + meal.portions.broccoli;
  const start = performance.now();
  let heatAdvances = 0, advancedSeconds = 0;
  type CommittedPair = {tick: number; shapes: number[]; gapM: number; trialGapM: number; pose: unknown};
  const stops = new Map<string, {
    robot: string; links: string[]; firstTick: number; lastTick: number;
    minGapM: number; closestCommitted: CommittedPair | null;
  }>();
  let last = await stats(), lastLog = -Infinity;
  let checkedTrayGrip = false;
  const checkBoard = values.job === "board" && values.mode === "hybrid" && values.opening === "storage";
  const passFood = values.job === "soup-pass" ? "soup" : values.job === "pasta-pass" ? "pasta" : undefined;
  // A later portion or --complete can empty and move a correctly delivered pan.
  let panDelivery: { food: "soup" | "pasta"; atS: number; kg: number } | undefined;
  const traceDryRoster = values.mode === "hybrid" && values.opening === "storage" &&
    (values["fourth-optimus"] || values.job === "dry");
  let boardCarrier: string | undefined;
  type DrySample = {
    elapsedS: number;
    worker: string;
    phase: string;
    selectedHand: string | null;
    contactPair: {
      indexLink: string;
      thumbLink: string;
      handleShape: number;
      opposed: boolean;
      indexGapM: number;
      thumbGapM: number;
    } | null;
    jointMargins: { hand: string; active: boolean; minMarginRad: number; limitingJoint: string } | null;
    hasTarget: boolean;
    errorMm: number | null;
    accepted: number | null;
    blocking: unknown;
    loadOwner: string | null;
    lotAt: string | null;
  };
  const dryClaims: { elapsedS: number; worker: string; phase: string; afterBeans: boolean }[] = [];
  const dryCustodyChanges: { elapsedS: number; at: string; holder: string | null }[] = [];
  const drySamples: DrySample[] = [];
  let lastDryClaimWorker: string | null = null;
  let lastDryLotKey = "";
  let lastDrySampleKey = "";
  let reachedGoal = false;
  const traces = new Map<
    string,
    { x: number; y: number; job?: string; tick: number; firstSeq: number; latestSeq: number }
  >();
  const taskMotion = new Map<string, {
    travelM: number;
    peakMotorW: number;
    peakTargetYawChangeRad: number;
    yawFrame: number;
    stationPoseSamples: number;
  }>();
  const hasCameraDrivenDelivery = (history: {worker: string; id: string}[]) => history.some(step => {
    if (controlJob && controlJob !== step.id) return false;
    const task = taskMotion.get([step.worker, step.id].join("/"));
    return task && task.travelM > 0.25 && task.peakMotorW > 0 && task.peakTargetYawChangeRad > 1e-8;
  });
  const observedTwoControls = (id: string) => {
    const trace = traces.get(id);
    return trace && trace.latestSeq > trace.firstSeq;
  };
  while (performance.now() - start < 1000 * timeout) {
    if (values["advance-cooking"]) {
      const advanced = await page.evaluate(() => {
        const button = document.querySelector<HTMLButtonElement>("#meal-heat");
        if (!button || button.disabled) return 0;
        const meal = () => (window as any).__KITCHEN_DEMO__.getStats().meal;
        const before = meal();
        button.click();
        const after = meal(), seconds = after.heatOnlyS - before.heatOnlyS;
        if (!Number.isFinite(seconds) || seconds < 0 || seconds > 0 &&
            (before.assignments.length !== 0 || Math.abs(after.elapsedS - before.elapsedS - seconds) > 1e-6)) {
          throw Error("Unattended cooking must advance only the heat clock while the crew is parked");
        }
        return seconds;
      });
      if (advanced > 0) { heatAdvances++; advancedSeconds += advanced; }
    }
    last = await stats();
    assert(!last.error, last.error);
    checkRenderer(last);
    const carrier = last.meal.lots.produce.holder;
    if (values["tray-grip"] && carrier && !checkedTrayGrip) {
      const other = last.robotIds.find((id: string) => id !== carrier);
      assert(other, "The service needs a second robot to verify focal selection");
      const pause = page.locator("#pause-sim"), panel = page.locator("#tray-grip");
      await pause.click();
      assert.equal(await pause.getAttribute("aria-pressed"), "true");
      const tick = (await stats()).tick;
      await page.locator(`#fleet button[data-robot="${other}"]`).click();
      await panel.waitFor({state: "hidden"});
      let selected = await stats();
      assert.equal(selected.focalRobot, other);
      assert.equal(selected.meal.trayGrip, null);
      await page.locator(`#fleet button[data-robot="${carrier}"]`).click();
      await panel.waitFor({state: "visible"});
      selected = await stats();
      const grip = selected.meal.trayGrip;
      assert.equal(selected.tick, tick, "Changing the selected robot must work while physics is paused");
      assert.equal(grip.worker, carrier);
      assert(grip.massKg > 0 && grip.weightN > 0 && grip.indexGapM !== null && grip.thumbGapM !== null &&
        Math.max(grip.indexGapM, grip.thumbGapM) <= 1e-6 && Number.isFinite(grip.gravityMomentNm) && Number.isFinite(grip.twistNm));
      assert.equal(await panel.locator("#tray-pads").textContent(), `${grip.side} · both pads`);
      assert.equal(await panel.locator("#tray-pad-gaps").textContent(),
        `Index ${(1000 * grip.indexGapM).toFixed(2)} mm · Thumb ${(1000 * grip.thumbGapM).toFixed(2)} mm`);
      assert.equal(await panel.locator("#tray-weight").textContent(), `${grip.massKg.toFixed(2)} kg · ${grip.weightN.toFixed(1)} N`);
      assert.equal(await panel.locator("#tray-moment").textContent(), `${grip.gravityMomentNm.toFixed(2)} N·m`);
      assert.equal(await panel.locator("#tray-twist").textContent(), `${grip.twistNm.toFixed(2)} N·m`);
      await writeShiftLine(JSON.stringify({trayGrip: grip, tick, selectedWhilePaused: [other, carrier]}));
      checkedTrayGrip = true;
      await pause.click();
    }
    if (checkBoard) {
      const held = last.meal.lots.produce.holder;
      if (held && last.meal.assignments.some((a: {id: string; phase: string; worker: string}) =>
        a.id === "board" && a.phase === "deliver" && a.worker === held)) boardCarrier = held;
    }
    if (passFood && !panDelivery && last.meal.passPanClear?.[passFood]) {
      const pan = last.meal.lots[passFood + "-pan"];
      assert(pan.at === "pass" && pan.holder === null && pan.kg > 0, "The delivered pan must contain food");
      panDelivery = { food: passFood, atS: last.meal.elapsedS, kg: pan.kg };
    }
    if (traceDryRoster) {
      const dryLot = last.meal.lots?.["dry-pasta"];
      if (dryLot) {
        const lotKey = `${dryLot.at}|${dryLot.holder ?? ""}`;
        if (lotKey !== lastDryLotKey) {
          lastDryLotKey = lotKey;
          dryCustodyChanges.push({ elapsedS: last.meal.elapsedS, at: dryLot.at, holder: dryLot.holder ?? null });
        }
      }
      const dryAssign = last.meal.assignments?.find((a: { id: string }) => a.id === "dry");
      if (dryAssign) {
        if (dryAssign.worker !== lastDryClaimWorker) {
          lastDryClaimWorker = dryAssign.worker;
          const afterBeans = last.meal.completed.includes("beans") ||
            last.meal.assignments.some((a: { id: string; phase: string }) => a.id === "beans" && a.phase === "deliver");
          dryClaims.push({ elapsedS: last.meal.elapsedS, worker: dryAssign.worker, phase: dryAssign.phase, afterBeans });
        }
        const pads = dryAssign.pinchPads ?? null;
        const jm = dryAssign.jointMargins
          ? {
            hand: dryAssign.jointMargins.hand,
            active: dryAssign.jointMargins.active,
            minMarginRad: dryAssign.jointMargins.minMarginRad,
            limitingJoint: dryAssign.jointMargins.limitingJoint,
          }
          : null;
        const sampleKey = JSON.stringify([
          dryAssign.worker, dryAssign.phase, dryAssign.selectedHand ?? null,
          Boolean(pads?.opposed), Boolean(dryAssign.blocking), dryLot?.holder ?? null,
        ]);
        const prevSample = drySamples.at(-1);
        if (sampleKey !== lastDrySampleKey || !prevSample || last.meal.elapsedS - prevSample.elapsedS >= 2) {
          lastDrySampleKey = sampleKey;
          drySamples.push({
            elapsedS: last.meal.elapsedS,
            worker: dryAssign.worker,
            phase: dryAssign.phase,
            selectedHand: dryAssign.selectedHand ?? null,
            contactPair: pads,
            jointMargins: jm,
            hasTarget: Array.isArray(dryAssign.target),
            errorMm: typeof dryAssign.gripErrorM === "number" ? +(dryAssign.gripErrorM * 1000).toFixed(2) : null,
            accepted: typeof dryAssign.accepted === "number" ? dryAssign.accepted : null,
            blocking: dryAssign.blocking ?? null,
            loadOwner: dryLot?.holder ?? null,
            lotAt: dryLot?.at ?? null,
          });
        }
      }
    }
    for (const {robot, a, b, aShape, bShape, gapM, trialGapM, committedGapM} of last.selfContacts ?? []) {
      assert(last.robotIds.includes(robot) && a && b && a !== b && Number.isFinite(gapM));
      const links = [a, b].sort(), key = [robot, ...links].join("/");
      if (!stops.has(key)) await writeShiftLine(JSON.stringify({firstSelfContact: {
        robot, links, tick: last.tick, gapM, committedGapM, pose: last.stoppedPoses?.[robot],
      }}));
      const stop = stops.get(key) ?? {
        robot, links, firstTick: last.tick, lastTick: last.tick, minGapM: gapM, closestCommitted: null,
      };
      stop.lastTick = last.tick;
      stop.minGapM = Math.min(stop.minGapM, gapM);
      if (committedGapM != null) {
        assert(Number.isFinite(committedGapM) && trialGapM === gapM);
        assert(Number.isSafeInteger(aShape) && aShape >= 0 && Number.isSafeInteger(bShape) && bShape >= 0);
        if (!stop.closestCommitted || committedGapM < stop.closestCommitted.gapM) {
          const shapes = links[0] === a ? [aShape, bShape] : [bShape, aShape];
          // The first blocked proposal can precede the tightest accepted stance by several ticks.
          const pose = last.stoppedPoses?.[robot];
          assert(pose?.root && pose.joints, `Missing committed pose for ${robot} at tick ${last.tick}`);
          stop.closestCommitted = {tick: last.tick, shapes, gapM: committedGapM, trialGapM, pose};
        }
      }
      stops.set(key, stop);
    }
    if (values.checkpoint) {
      for (const camera of last.crewCameras) {
        const robot = last.controls.find((r: { id: string }) => r.id === camera.robot), a = camera.applied;
        if (
          !robot?.fusion.used_wm || a?.source !== "badas3-webgpu" || a.robot_id !== camera.robot ||
          a.generation !== camera.generation || a.tick !== a.received_tick + 1 ||
          !Number.isSafeInteger(a.exposure_tick) || a.exposure_tick > a.received_tick ||
          !Number.isFinite(a.capture_time_s) || a.capture_time_s < 0 ||
          robot.fusion.frame_seq !== a.frame_seq || !(camera.latentNorm > 0)
        ) continue;
        const prev = traces.get(robot.id),
          job = last.meal.assignments.find((job: { worker: string }) => job.worker === robot.id)?.id;
        if (prev && prev.tick === last.tick) continue;
        if (job) {
          const key = [robot.id, job].join("/");
          const task = taskMotion.get(key) ??
            { travelM: 0, peakMotorW: 0, peakTargetYawChangeRad: 0, yawFrame: 0, stationPoseSamples: 0 };
          if (prev && prev.job === job) task.travelM += Math.hypot(robot.x - prev.x, robot.y - prev.y);
          task.peakMotorW = Math.max(task.peakMotorW, robot.motorPowerW);
          // Compare the two poses the Lie controller actually consumed. A precision dock keeps the
          // authored heading even if the camera requests steering, so it cannot earn this witness.
          const dyaw = robot.targetYaw - robot.nominalYaw;
          const turn = Math.atan2(Math.sin(dyaw), Math.cos(dyaw));
          if (robot.fusion.station_frame_held) {
            assert(Math.abs(turn) < 1e-10 && robot.fusion.evasion_offset_m === 0,
              "Station work must preserve the accepted work position and heading");
            task.stationPoseSamples++;
          }
          const requested = 0.42 * Math.max(-0.6, Math.min(0.6, robot.fusion.proposal?.steering_rad));
          if (Math.abs(turn - requested) < 1e-8 && Math.abs(turn) > task.peakTargetYawChangeRad) {
            task.peakTargetYawChangeRad = Math.abs(turn);
            task.yawFrame = a.frame_seq;
          }
          taskMotion.set(key, task);
        }
        traces.set(robot.id, {
          x: robot.x,
          y: robot.y,
          job,
          tick: last.tick,
          firstSeq: prev?.firstSeq ?? a.frame_seq,
          latestSeq: a.frame_seq,
        });
      }
    }
    if (
      values.video && values["video-from"] && !recording && last.meal.completed.includes(values["video-from"])
    ) {
      await page.screencast.start({ path: resolve(values.video), size: { width: 1440, height: 900 } });
      recording = true;
    }
    const dryClear = !traceDryRoster || !last.meal.completed.includes("dry") ||
      !last.meal.releases?.some((r: { object: string }) => r.object === "dry-pasta");
    if (
      last.meal.elapsedS >= seconds && (!values.job || last.meal.completed.includes(values.job)) &&
      (!checkBoard || last.meal.boardTrayClear) &&
      (!passFood || panDelivery) &&
      (!values["fourth-optimus"] || last.meal.completed.includes("beans") && last.meal.completed.includes("dry")) && dryClear &&
      (!values["control-job"] || last.meal.completed.includes(controlJob)) &&
      (!values.checkpoint || last.robotIds.every(observedTwoControls) && hasCameraDrivenDelivery(last.meal.history)) &&
      (!values.complete || last.meal.finished) && poured(last.meal) >= pours
    ) {
      reachedGoal = true;
      break;
    }
    if (performance.now() - lastLog > 12000) {
      await writeShiftLine(
        JSON.stringify({
          elapsedS: last.meal.elapsedS,
          completed: last.meal.completed,
          portions: last.meal.portions,
          assignments: last.meal.assignments,
          boardCarrier: last.boardCarrier,
          boardTrayClear: checkBoard ? last.meal.boardTrayClear : undefined,
          passPanClear: passFood ? last.meal.passPanClear?.[passFood] : undefined,
          firstWater: values.job === "soup-water" ? last.meal.soupAdditions.firstWater : undefined,
          releases: last.meal.releases,
          traffic: last.meal.traffic?.agents.map((
            a: { id: string; state: string; waitFor?: string },
          ) => [a.id, a.state, a.waitFor]),
          people: last.meal.people,
          contact: last.meal.contacts[0],
          ms: last.meal.contactStats?.ms,
        }),
      );
      lastLog = performance.now();
    }
    await Bun.sleep(traceDryRoster ? 250 : 500);
  }
  const timedOut = !reachedGoal;
  const final = await stats();
  if (traceDryRoster) {
    const finalDryLot = final.meal.lots?.["dry-pasta"];
    if (finalDryLot) {
      const lotKey = `${finalDryLot.at}|${finalDryLot.holder ?? ""}`;
      if (lotKey !== lastDryLotKey) {
        dryCustodyChanges.push({ elapsedS: final.meal.elapsedS, at: finalDryLot.at, holder: finalDryLot.holder ?? null });
      }
    }
  }
  const isMeasuredGeometricRefusal = (h: { job: string; worker: string; fixture: string }) =>
    h.job === "dry" && /^(kinematic:|pad:|self:|stance:|vessel:|fx_|shelving-)/.test(h.fixture);
  const dryCompleted = final.meal.history.find((step: { id: string }) => step.id === "dry") ?? null;
  const beansCompleted = final.meal.history.find((step: { id: string }) => step.id === "beans") ?? null;
  const dryHandoffs = (final.meal.pickupHandoffs ?? []).filter((h: { job: string }) => h.job === "dry");
  const dryGraspContacts = (final.meal.graspContacts ?? []).filter((g: { prop: string }) => g.prop === "dry-pasta");
  const dryOutcome = timedOut
    ? "timeout"
    : dryCompleted?.worker === "optimus-02"
    ? "optimus-pinch-delivered"
    : values["fourth-optimus"] && dryCompleted &&
        dryHandoffs.some((h: { job: string; worker: string; fixture: string; atS: number }) =>
          h.worker === "optimus-02" && isMeasuredGeometricRefusal(h) && h.atS < dryCompleted.atS)
    ? "refused-then-alternative-delivered"
    : !values["fourth-optimus"] && dryCompleted?.worker === "quad-arm-01"
    ? "quad-arm-control-delivered"
    : values["fourth-optimus"] && dryCompleted
    ? "unmeasured-reroute"
    : "incomplete";
  const dryRosterTrace = traceDryRoster
    ? {
      fourthOptimus: values["fourth-optimus"],
      outcome: dryOutcome,
      beansCompleted,
      dryCompleted,
      dryClaims,
      custodyChanges: dryCustodyChanges,
      pickupHandoffs: final.meal.pickupHandoffs ?? [],
      dryHandoffs,
      graspContacts: dryGraspContacts,
      samples: drySamples,
    }
    : undefined;
  if (final.meal.appliances.range["range-6b-1"].gasJ + final.meal.appliances.range["range-6b-2"].gasJ > 0) {
    // The service panel refreshes on its own clock. Compare the displayed input
    // and delivered heat with both actual vessels at the same browser instant.
    await page.waitForFunction(() => {
      const range = (window as any).__KITCHEN_DEMO__.getStats().meal.appliances.range;
      const terms = [...document.querySelectorAll("#meal-readings dt")];
      const burners = [["range-6b-1", "Soup burner · 20 qt"], ["range-6b-2", "Pasta burner · 8 qt"]] as const;
      return burners.every(([id, label]) => {
        const term = terms.find(node => node.textContent === label), ring = range[id];
        return term?.nextElementSibling?.textContent ===
          `${(ring.gasW / 1000).toFixed(2)} kW gas · ${(ring.panW / 1000).toFixed(2)} kW to pot`;
      });
    }, null, { timeout: 7000 });
  }
  if (values.screenshot) await page.screenshot({ path: values.screenshot });
  if (recording) await page.screencast.stop();
  const deliveryWorld = (checkBoard || passFood) && final.worldPhysics ? {
    firstFall: final.worldPhysics.firstFall, fleetFall: final.worldPhysics.fleetFall,
    droppedS: final.worldPhysics.droppedS, mergedS: final.worldPhysics.mergedS,
  } : undefined;
  await writeShiftLine(
    JSON.stringify({
      renderer: final.renderer,
      rendererRoute: final.rendererRoute,
      rendererFallbacks: final.rendererFallbacks,
      physics: final.physicsBackend,
      robots: final.robotArchetypes,
      fps: final.fps,
      speed: values.speed,
      simRate: final.simSecondsPerWallSecond,
      timedOut,
      timeoutS: timeout,
      meal: final.meal,
      boardCarrier: final.boardCarrier,
      boardWorld: checkBoard ? deliveryWorld : undefined,
      passWorld: passFood ? deliveryWorld : undefined,
      panDelivery,
      ...(dryRosterTrace ? { dryRosterTrace } : {}),
      sampledSelfContacts: [...stops.values()],
      ...(values["advance-cooking"] ? { unattendedCooking: { advances: heatAdvances, seconds: advancedSeconds } } : {}),
      ...(values.checkpoint
        ? {
          cameraControls: Object.fromEntries(traces),
          cameraDrivenJobs: Object.fromEntries(taskMotion),
          navigationJob: controlJob,
          cameras: final.crewCameras,
        }
        : {}),
      errors,
    }),
  );
  if (values.video) assert(recording, "The requested recording milestone was never reached");
  assert.deepEqual(errors, []);
  if (timedOut) {
    assert.fail(
      `Service verification timed out after ${timeout}s wall time (sim elapsed ${final.meal.elapsedS.toFixed(2)}s; ` +
      `completed=[${final.meal.completed.join(",")}]; ` +
      `dryOutcome=${dryOutcome}; dryLot=${JSON.stringify(final.meal.lots?.["dry-pasta"] ?? null)})`,
    );
  }
  checkRenderer(final);
  assert.equal(final.meal.mode, values.mode);
  assert.equal(final.meal.menu, menu);
  assert.equal(final.meal.startAt, values.opening);
  if (values["tray-grip"]) {
    assert(checkedTrayGrip, "The browser must show the two physical contacts while carrying");
    assert.equal(final.meal.trayGrip, null);
    await page.locator("#tray-grip").waitFor({state: "hidden"});
  }
  assert.deepEqual(final.robotArchetypes, values.mode === "human" ? [] : hybridArchetypes);
  assert.equal(final.robotCount, final.robotArchetypes.length);
  if (values.mode === "human") {
    assert.equal(final.crewCameras.length, 0);
    assert(await page.locator("#add-robot").isDisabled());
    await assert.rejects(page.evaluate(() => (window as any).__KITCHEN_DEMO__.addRobot("g1")), /Start a mixed crew/);
    assert.equal((await stats()).robotCount, 0);
    for (const id of ["speed", "risk", "clearance", "pose-error", "cayley-val", "friction-val",
      "lie-twist-readout", "mech-power", "lie-chart", "actuator-heading", "applied-frame", "target-shift"]) {
      assert.equal(await page.locator("#" + id).textContent(), "—", id + " still reports a removed robot");
    }
    assert.equal(await page.locator("#actuator-bars .act-item").count(), 0);
    for (const id of ["cayley-bar-fill", "friction-bar-fill"]) {
      assert.equal(await page.locator("#" + id).evaluate((e: HTMLElement) => e.style.width), "0%");
    }
  }
  if (values.checkpoint) {
    assert.equal(final.wmMode, "webgpu");
    for (const robot of final.robotIds) {
      assert(
        observedTwoControls(robot),
        robot + " needs two distinct checkpoint outputs applied by its own controller",
      );
    }
    assert(
      hasCameraDrivenDelivery(final.meal.history),
      "A robot must finish " + (controlJob ?? "a navigation job") +
        " with measured travel, motor power and a camera-induced change in target heading",
    );
    if (values.job === "wash" && values["control-job"]) {
      const wash = final.meal.history.find((step: { id: string }) => step.id === "wash");
      assert(wash && (taskMotion.get(wash.worker + "/wash")?.stationPoseSamples ?? 0) > 0,
        "A robot must hold the physical sink pose while washing the delivered produce");
    }
  }
  assert(final.meal.elapsedS >= seconds, "The service clock stalled");
  assert(
    final.meal.contactStats?.staticSolids > 1000 && final.meal.contactStats.bodies >= 30,
    "The real kitchen solids and crew must participate",
  );
  if (values.job) assert(final.meal.completed.includes(values.job), "Did not complete " + values.job);
  if (traceDryRoster) {
    assert(dryCompleted, "Did not complete dry cargo delivery");
    assert.equal(final.meal.lots["dry-pasta"].at, "pasta", "dry-pasta must rest at pasta after delivery");
    assert.equal(final.meal.lots["dry-pasta"].holder, null, "dry-pasta must be released at pasta");
    assert(dryClaims.length > 0, "Expected at least one worker claim on dry");
    assert(dryCustodyChanges.some((c) => c.holder === dryCompleted.worker),
      "dry-pasta custody trace must observe the delivering worker holding the load");
    assert(dryCustodyChanges.at(-1)?.at === "pasta" && dryCustodyChanges.at(-1)?.holder === null,
      "dry-pasta custody trace must end released at pasta");
    assert(drySamples.length > 0, "Expected measured dry assignment samples");
    const robotDrySamples = drySamples.filter((s) => final.robotIds.includes(s.worker));
    for (const sample of robotDrySamples) {
      assert(sample.selectedHand !== null, "Robot dry sample must record selectedHand");
      assert(sample.jointMargins !== null, "Robot dry sample must record jointMargins");
      if (sample.hasTarget) {
        assert(sample.errorMm !== null, "Robot dry sample with an active reach target must record wrist error in mm");
      }
    }
    if (robotDrySamples.length > 0) {
      assert(robotDrySamples.some((s) => s.errorMm !== null),
        "Robot dry trace must record measured wrist error in mm");
    }
    if (values["fourth-optimus"]) {
      assert(beansCompleted?.worker === "chef-line",
        "P95 chef-line must physically complete beans in the cold four-robot roster");
      if (dryCompleted.worker === "optimus-02") {
        assert.equal(dryOutcome, "optimus-pinch-delivered");
        const optSamples = drySamples.filter((s) => s.worker === "optimus-02");
        assert(optSamples.some((s) => s.selectedHand === "left"), "Optimus-02 must select its left hand for dry");
        assert(optSamples.some((s) => s.contactPair !== null), "Optimus-02 must record measured pinch contact pair");
        const audit = dryGraspContacts.find((g: { worker: string }) => g.worker === "optimus-02");
        assert(audit?.enforced && audit.overlapTicks["pad-on-handle"] > 0,
          "Optimus-02 must hold dry-pasta through enforced pad-on-handle contact");
        assert.equal(audit.overlapTicks["past-give"], 0, "Optimus-02 dry pinch must stay within pad give");
        assert.equal(audit.overlapTicks.forbidden, 0, "Optimus-02 dry transfer must have zero forbidden overlaps");
        assert(!final.meal.releases.some((r: { id: string; object: string }) =>
          r.id === "optimus-02" && r.object === "dry-pasta"),
          "Optimus-02 must complete hand release after setting down dry-pasta");
      } else {
        assert(dryClaims.some((c) => c.worker === "optimus-02"),
          "A free reroute with no Optimus-02 claim and measured refusal cannot validate the fourth-Optimus dry pinch");
        assert(dryOutcome === "refused-then-alternative-delivered",
          "An alternative dry delivery must follow a measured geometric refusal from Optimus-02");
      }
    } else if (values.job === "dry") {
      assert.equal(dryOutcome, "quad-arm-control-delivered");
      assert.equal(dryCompleted.worker, "quad-arm-01", "Three-robot positive control must deliver dry via quad-arm-01");
      assert.equal(dryHandoffs.length, 0, "Three-robot quad-arm dry positive control should have no dry refusal");
    }
  }
  if (passFood) {
    assert(panDelivery, "The released pan must rest on the pass");
    if (passFood === "soup") {
      assert.equal(final.meal.carriedSoupSpilledKg, 0, "Hot soup spilled during delivery");
      assert(final.meal.soupTransfer.complete && final.meal.soupTransfer.depositedKg > 0,
        "The pan must receive soup from the kettle");
    }
  }
  if ((checkBoard || passFood) && final.worldPhysics) {
    assert(!final.worldPhysics.firstFall && !final.worldPhysics.fleetFall, "A robot fell before delivery clearance");
    if ("droppedS" in final.worldPhysics) assert.equal(final.worldPhysics.droppedS, 0, "Lost world time before delivery clearance");
  }
  if (checkBoard) {
    const wash = final.meal.history.find((step: {id: string}) => step.id === "wash");
    const board = final.meal.history.find((step: {id: string}) => step.id === "board");
    assert(wash && board && wash.atS < board.atS && boardCarrier === board.worker,
      "The washed tray must travel in its carrier's grip from the sink to the board");
    assert.equal(final.meal.lots.produce.at, "board");
    assert.equal(final.meal.lots.produce.holder, null);
    assert.equal(final.meal.boardTrayClear, true, "The tray needs board support after the carrier withdraws");
    assert(!final.meal.releases.some((r: {id: string; object: string}) =>
      r.id === wash.worker && r.object === "rinse-sprayer"), "The washer must finish withdrawing from the sprayer");
    for (const [worker, prop] of [[wash.worker, "rinse-sprayer"], [board.worker, "produce"]]) {
      const audit = final.meal.graspContacts.find((g: {worker: string; prop: string}) => g.worker === worker && g.prop === prop);
      assert(audit?.enforced && audit.overlapTicks["pad-on-handle"] > 0, "Missing measured grip on " + prop);
      assert.equal(audit.overlapTicks["past-give"], 0);
      assert.equal(audit.overlapTicks.forbidden, 0);
    }
  }
  if (values.job === "knife" || values.complete && values.opening === "storage") {
    assert(final.meal.carrotCuts.strokes > 0 && final.meal.carrotCuts.fractureWorkJ > 0);
  }
  if (values.job === "load-veg" || values.complete && values.opening === "storage") {
    const transfer = final.meal.vegetableTransfer;
    assert(transfer?.complete && transfer.receivedKg > 0 && transfer.remainingKg < 1e-9);
    assert(transfer.spilledTotalKg < 1e-9 && transfer.airborneKg < 1e-9);
  }
  if (values.job === "soup-water" || values.complete && values.opening === "storage") {
    const first = final.meal.soupAdditions.firstWater;
    assert(
      first.complete && Math.abs(first.received.waterKg - 0.11829411825) < 1e-8 &&
        Object.values(first.spilled).every((kg) => kg === 0),
      "First half cup at the kettle",
    );
    const operator = final.meal.history.find((step: { id: string }) => step.id === "soup-water")?.worker;
    if (final.robotArchetypes[final.robotIds.indexOf(operator)] === "g1") {
      assert(
        first.peakValveTravelM > 0 && first.peakFlowKgS > 0 &&
          first.valveTravelM === 0 && first.flowKgS === 0,
        "G1 must depress and release the metered valve",
      );
    }
  }
  if (values.job === "pasta-in" || values.complete && values.opening === "storage") {
    const carton = final.meal.pastaTransfer;
    assert(
      carton.complete && carton.receivedKg > 0 && carton.onCartonKg < 1e-9 &&
        carton.airborneKg < 1e-9 && carton.spilledTotalKg < 1e-9,
    );
  }
  if (values.job === "drain" || values.complete && values.opening === "storage") {
    const drain = final.meal.pastaDrain;
    assert(
      drain.complete && drain.runoffKg > 0 && drain.pastaInPanKg > 0 && drain.oilInPanKg > 0 &&
        drain.spilledKg === 0 && drain.basketFoodKg < 1e-8,
    );
  }
  if (values.job === "probe" || values.complete && values.opening === "storage") {
    const soup = final.meal.soupTransfer;
    assert(
      soup.complete && soup.probeC >= (165 - 32) * 5 / 9 && soup.depositedKg > 0 &&
        soup.spilledKg === 0 && soup.carriedKg + soup.airborneKg < 1e-8,
    );
  }
  for (const job of ["broth", "beans-in"]) {
    if (values.job !== job && !(values.complete && values.opening === "storage")) continue;
    const r = final.meal.soupAdditions[job === "broth" ? "broth" : "beans"];
    assert(r.complete && Object.values(r.spilled).every((kg) => kg === 0));
    assert(
      job === "broth"
        ? r.received.waterKg > 0 && r.received.pasteKg > 0 && r.received.seasoningKg > 0
        : r.received.beansKg > 0,
    );
  }
  if (values.job === "broccoli-finish" || values.complete && values.opening === "storage" && withBroccoli) {
    const d = final.meal.broccoliFinish;
    assert(
      d.complete && d.drainedKg > 0 && d.juiceIntoPanKg > 0 && d.margarineIntoPanKg > 0 &&
        d.juiceAirborneKg + d.margarineAirborneKg + d.juiceSpilledKg + d.margarineSpilledKg < 1e-8 &&
        d.rocks > 0,
    );
  }
  assert(poured(final.meal) >= pours, "The requested number of physical pours did not occur");
  if (values.complete) {
    assert(final.meal.finished, "Service did not finish");
    if (values["advance-cooking"]) {
      assert(heatAdvances > 0 && Math.abs(advancedSeconds - final.meal.heatOnlyS) < 1e-6,
        "Each unattended cooking interval must appear in the service clock");
    }
    assert.deepEqual(final.meal.portions, { soup: 25, pasta: 25, broccoli: withBroccoli ? 25 : 0 });
    assert.equal(final.meal.dishes.length, 5);
    assert(final.meal.dishes.every((dish: { soupKg: number; pastaKg: number }) => dish.soupKg > 0 && dish.pastaKg > 0));
    if (withBroccoli) {
      assert.equal(final.meal.side.served.length, 5);
      assert(final.meal.side.served.every((dish: { kg: number; portions: number }) => dish.kg > 0 && dish.portions === 5));
    } else assert.equal(final.meal.side, null);
  }
  if (values.mode === "human") {
    await page.locator("#meal-crew").selectOption("hybrid");
    await page.locator("#meal-start").click();
    await page.waitForFunction((count: number) => {
      const api = (window as any).__KITCHEN_DEMO__, s = api.getStats();
      const r = api.getLatestState().robots.find((body: {id: string}) => body.id === s.focalRobot);
      return s.meal?.mode === "hybrid" && s.robotCount === count && s.meal.elapsedS > 0 && r &&
        r.mechanics.actuators.length > 0 &&
        document.querySelectorAll("#actuator-bars .act-item").length === r.mechanics.actuators.length &&
        document.getElementById("lie-chart")?.textContent === r.lie_control.chart &&
        document.getElementById("mech-power")?.textContent?.endsWith(" W");
    }, hybridArchetypes.length, {timeout: 30000});
    const restarted = await stats();
    assert.deepEqual(restarted.robotArchetypes, hybridArchetypes);
    assert.equal(restarted.focalRobot, first.focalRobot);
    assert(await page.locator("#add-robot").isEnabled());
    assert.deepEqual(errors, []);
  }
  if (values.opening === "pass" && final.robotCount > 0) {
    const dog = page.locator("#fleet button.robot").filter({ hasText: "Robot dog with arm" });
    await dog.click();
    assert.equal(await dog.getAttribute("aria-pressed"), "true");
    assert.equal(await page.locator("#inspect").getAttribute("aria-pressed"), "true");
    assert.equal(await page.locator("#workspace").getAttribute("data-hud-hidden"), "false");
    await page.locator("#eye-pov").click();
    assert.equal(await page.locator("#eye-pov").getAttribute("aria-pressed"), "true");
    await page.locator("#corner-loads").waitFor({state: "visible"});
    assert(await page.locator("#sole-contacts").isHidden());
    assert((await page.locator("#corner-loads").innerText()).includes("Planar FL"));
    // Freeze the accepted tick to compare the rounded UI values against the submitted CAD.
    const pause = page.locator("#pause-sim");
    if (await pause.getAttribute("aria-pressed") !== "true") await pause.click();
    for (const id of ["optimus-01", "g1-01"]) {
      await page.locator(`#fleet button[data-robot="${id}"]`).click();
      await page.locator("#sole-contacts").waitFor({state: "visible"});
      assert(await page.locator("#corner-loads").isHidden());
      await page.waitForFunction((id: string) => {
        const s = (window as any).__KITCHEN_DEMO__.getStats();
        return s.focalRobot === id && s.focalSoles?.tick === s.tick && ["left", "right"].every(side => {
          const foot = s.focalSoles[side];
          const gap = document.getElementById("sole-" + side + "-gap")!.textContent!;
          const travel = document.getElementById("sole-" + side + "-travel")!.textContent!;
          return Number.isFinite(foot.floorGapM) && gap.endsWith((1000 * foot.floorGapM).toFixed(1) + " mm") &&
            (foot.stanceTravelM === null ? travel === "—" : travel.endsWith((1000 * foot.stanceTravelM).toFixed(1) + " mm"));
        });
      }, id);
    }
    assert.deepEqual(errors, []);
  }
  if (values["preview-clock"]) {
    const pause = page.locator("#pause-sim"), step = page.locator("#step-sim");
    if (await pause.getAttribute("aria-pressed") !== "true") await pause.click();
    const read = () => page.evaluate(async () => {
      const s = (window as any).__KITCHEN_DEMO__.getStats();
      const canvas = document.querySelector<HTMLCanvasElement>("#fpv-canvas")!;
      const {data} = canvas.getContext("2d")!.getImageData(0, 0, canvas.width, canvas.height);
      const rgb = new Uint8Array(canvas.width * canvas.height * 3);
      for (let p = 0; p < rgb.length / 3; p++) rgb.set(data.subarray(p * 4, p * 4 + 3), p * 3);
      const digest = new Uint8Array(await crypto.subtle.digest("SHA-256", rgb)).toHex();
      return {tick: s.tick, exposure: s.fpvExposure, digest, crew: s.crewCameras.map((c: any) =>
        ({robot: c.robot, generation: c.generation, frames: c.frames})), status: document.getElementById("fpv-status-text")!.textContent};
    });
    // A pause between exposures shows the last captured pose, up to three mechanics ticks earlier.
    await page.waitForFunction(() => {
      const s = (window as any).__KITCHEN_DEMO__.getStats(), eye = s.fpvExposure;
      if (s.error) throw Error(s.error);
      return eye && eye.robot_id === s.focalRobot && eye.exposure_tick <= s.tick && s.tick - eye.exposure_tick < 4 &&
        document.getElementById("fpv-status-text")!.textContent!.includes(`Paused · frame ${eye.frame_seq} · tick ${eye.exposure_tick}`);
    }, null, {timeout: 60_000});
    // Give both a fast renderer and a slow one multiple opportunities to emit a duplicate.
    const holdAcrossDraws = () => Promise.all([page.waitForTimeout(700), page.waitForFunction(async () => {
      const api = (window as any).__KITCHEN_DEMO__;
      await api.getMainCanvasPixels();
      await api.getMainCanvasPixels();
      return true;
    }, null, {timeout: 60_000})]);
    await holdAcrossDraws();
    const held = await read(), heldCount = sentCount;
    await holdAcrossDraws();
    assert.deepEqual(await read(), held, "Holding one physical pose changed the camera history");
    assert.equal(sentCount, heldCount, "Paused renders submitted duplicate camera frames");
    const verifyVisibleFrame = (view: Awaited<ReturnType<typeof read>>) => {
      const frame = sent.get(view.exposure.robot_id);
      assert(frame, "The inspector must show a real worker submission");
      const {rgb, ...identity} = frame;
      assert.deepEqual(identity, view.exposure);
      assert.equal(rgb, view.digest, "The selected eye must display the exact RGB delivered to BADAS");
    };
    verifyVisibleFrame(held);

    const peer = final.robotIds.find((id: string) => id !== held.exposure.robot_id);
    assert(peer, "The hybrid crew needs a second eye");
    await page.locator(`#fleet button[data-robot="${peer}"]`).click();
    await page.waitForFunction((id: string) => (window as any).__KITCHEN_DEMO__.getStats().fpvExposure?.robot_id === id, peer);
    const changed = await read();
    assert.equal(changed.tick, held.tick);
    verifyVisibleFrame(changed);
    assert.deepEqual(changed.crew, held.crew, "Inspecting another eye must preserve every robot's existing history");
    assert.equal(sentCount, heldCount);
    assert.notEqual(changed.digest, held.digest, "Distinct robot cameras must show distinct kitchen views");

    for (let i = 1; i <= 4; i++) {
      await step.click();
      await page.waitForFunction((tick: number) => (window as any).__KITCHEN_DEMO__.getStats().tick === tick, held.tick + i);
    }
    await page.waitForFunction((seq: number) => (window as any).__KITCHEN_DEMO__.getStats().fpvExposure?.frame_seq === seq + 1,
      changed.exposure.frame_seq);
    await holdAcrossDraws();
    const advanced = await read();
    verifyVisibleFrame(advanced);
    assert.deepEqual(advanced.crew, changed.crew.map((c: {frames: number}) => ({...c, frames: c.frames + 1})));
    assert.equal(advanced.exposure.exposure_tick, changed.exposure.exposure_tick + 4);
    assert.equal(advanced.exposure.capture_time_s - changed.exposure.capture_time_s, 1 / 8);
    await holdAcrossDraws();
    const settled = await read();
    assert.deepEqual(settled, advanced);
    await writeShiftLine(JSON.stringify({previewClock: {held, changed, advanced}}));
    await pause.click();
    for (const speed of [1, 2]) {
      const samples = await page.evaluate(async (speed: number) => {
        const button = document.querySelector<HTMLButtonElement>("#speed-scale")!;
        for (let n = 0; n < 3 && button.textContent !== speed + "× Speed"; n++) button.click();
        if (button.textContent !== speed + "× Speed") throw Error("Unable to set playback speed");
        const frames: {frame_seq: number; generation: number; exposure_tick: number; capture_time_s: number}[] = [];
        const until = performance.now() + 60_000;
        while (frames.length < 10 && performance.now() < until) {
          const state = (window as any).__KITCHEN_DEMO__.getStats();
          if (state.error) throw Error(state.error);
          const frame = state.fpvExposure;
          if (frame && frame.frame_seq !== frames.at(-1)?.frame_seq) frames.push(frame);
          await new Promise<void>(resolve => requestAnimationFrame(() => resolve()));
        }
        return frames;
      }, speed);
      assert.equal(samples.length, 10);
      for (let i = 1; i < samples.length; i++) {
        const prior = samples[i - 1]!, next = samples[i]!, periods = next.frame_seq - prior.frame_seq;
        assert(periods > 0);
        assert.equal(next.generation, prior.generation);
        assert.equal(next.exposure_tick - prior.exposure_tick, periods * 4);
        assert(Math.abs(next.capture_time_s - prior.capture_time_s - 0.125 * periods) < 1e-6);
      }
      await writeShiftLine(JSON.stringify({previewSpeed: speed, samples}));
    }
    if (params.get("physics") !== "planar") {
      const world = (await stats()).worldPhysics;
      assert(world?.builds > 0, "The camera must observe a running FrankenSim world");
      const thread = params.get("worldThread") ?? "worker";
      if (thread === "worker") assert.equal(world.droppedS, 0, "Camera pacing dropped physics time");
      if (thread === "page") assert(world.pairs?.length > 0, "The page-thread world has no contact pairs");
      await writeShiftLine(JSON.stringify({previewWorld: {thread, builds: world.builds, droppedS: world.droppedS, pairs: world.pairs?.length}}));
    }
    assert.deepEqual(errors, []);
  }
  if (servedMenu !== null || requestedRobot || values.mode === "human" || values.opening === "pass") {
    const resetShift = () => page.locator("#reset-sim").evaluate((button: HTMLButtonElement) => {
      button.click();
      const s = (window as any).__KITCHEN_DEMO__.getStats();
      const controls = ["meal-menu", "meal-crew", "meal-opening"].map(id =>
        (document.getElementById(id) as HTMLSelectElement).value);
      return {menu: s.meal.menu, seconds: s.meal.elapsedS, mode: s.meal.mode, opening: s.meal.startAt,
        controls, roster: s.robotArchetypes, focal: s.focalRobot};
    });
    for (const opening of [values.opening, values.opening === "pass" ? "storage" : "pass"]) {
      await page.locator("#meal-opening").selectOption(opening);
      assert.deepEqual(await resetShift(), {menu, seconds: 0, mode: "hybrid", opening,
        controls: [menu, "hybrid", opening], roster: defaultHybridArchetypes, focal: first.focalRobot});
    }
  }
} finally {
  await browser.close();
  staticSite?.stop(true);
}
