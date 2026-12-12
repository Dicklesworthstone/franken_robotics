/**
 * bun tools/kitchen_demo/commissary_shift.ts
 * bun tools/kitchen_demo/commissary_shift.ts --supply arm-dog,arm-dog
 * A recipe-clock study. Each line has its own cooks, fixtures and heat chain. The
 * lines meet at receiving. Only the supply robots can move between lines.
 */
import { parseArgs } from "node:util";
import * as lab from "../../web/static/kitchen/thermal/fs_kitchen_engine.js";
import { manifestFromKitchenFiles } from "../../web/src/kitchen/lie_fleet";
import { KitchenWalkMap } from "../../web/src/kitchen/meal_navigation";
import {
  type FloorPoint, KitchenMealService, mealStations, type MealWorker,
} from "../../web/src/kitchen/meal_service";
import { measureKitchenLab } from "../../web/src/kitchen/meal_thermal";
import { parseFactorFile, resolveFactors } from "../../web/src/kitchen/shift_factors";
import factors from "../../web/src/kitchen/shift_factors.json";
import { band } from "../../web/src/kitchen/shift_screening";
import { breakEvenPercent, type RunOutputs } from "../../web/src/kitchen/shift_stats";

interface Line {
  startS: number;
  readonly finished: boolean;
  /** Advance this line by one second. Return each robot on a job during that second. */
  step(offered: MealWorker[]): { robot: MealWorker; done: boolean }[];
}

interface Deployment {
  robot: string;
  line: number;
  startS: number;
  workEndS: number;
  releaseS: number;
}

/** Keep a robot from dispatch until it gets back to receiving. Intervals are half open. */
export function schedule(lines: Line[], robots: MealWorker[], returnStep: (robot: MealWorker) => boolean) {
  const busy = new Map<MealWorker, Deployment>();
  const deployments: Deployment[] = [];
  const limit = Math.max(...lines.map(l => l.startS)) + 14000;
  for (let t = 0; t < limit; t++) {
    if (!busy.size && lines.every(l => l.finished)) return { durationS: t, deployments };
    // Rotate first refusal. A robot finishing a job this second cannot also walk
    // home or be staffed on a second line in that second.
    for (let i = 0; i < lines.length; i++) {
      const index = (t + i) % lines.length;
      const line = lines[index];
      if (!line || line.finished || t < line.startS) continue;
      const offered = robots.filter(robot => {
        const duty = busy.get(robot);
        return !duty || (duty.line === index && duty.workEndS === 0);
      });
      for (const { robot, done } of line.step(offered)) {
        let duty = busy.get(robot);
        if (!duty) {
          duty = { robot: robot.id, line: index, startS: t, workEndS: 0, releaseS: 0 };
          busy.set(robot, duty);
          deployments.push(duty);
        }
        if (done) duty.workEndS = t + 1;
      }
    }
    for (const [robot, duty] of busy) {
      if (duty.workEndS && duty.workEndS <= t && returnStep(robot)) {
        duty.releaseS = t + 1;
        busy.delete(robot);
      }
    }
  }
  throw new Error(`Shift stalled at ${limit}s, unfinished starts ${lines.filter(l => !l.finished).map(l => l.startS)}, deployed ${[...busy.keys()].map(r => r.id)}`);
}

const defaultSupply = "optimus,arm-dog";

/** Repeated types are separate workers. Preserve the original IDs for the first of each. */
export function supplyRoster(supply: string) {
  let dogs = 0, humanoids = 0;
  return supply.split(",").map(name => {
    const type = name.trim();
    if (type !== "optimus" && type !== "arm-dog") {
      throw new Error("Use a nonempty comma-separated list of optimus and arm-dog for --supply");
    }
    const dog = type === "arm-dog", n = dog ? ++dogs : ++humanoids;
    return {
      id: (dog ? "dog" : "optimus") + (n > 1 ? String(n) : ""),
      role: dog ? "arm-dog" : "humanoid",
    } satisfies Pick<MealWorker, "id" | "role">;
  });
}

export async function loadCommissary(supply = defaultSupply) {
  const roster = supplyRoster(supply);
  const root = new URL("../../web/static/kitchen/", import.meta.url);
  lab.initSync({ module: await Bun.file(new URL("thermal/fs_kitchen_engine_bg.wasm", root)).arrayBuffer() });
  const measured = measureKitchenLab(lab);
  const asset = (suffix: string) => Bun.file(new URL("assets/commissary_catering_3200." + suffix, root)).json();
  const scene = await asset("scene3d.v1.json");
  const room = manifestFromKitchenFiles(await asset("site_metadata.json"), scene);
  const door = room.waypoints.find(w => w.node === "receiving_dock_entry");
  if (!door) throw new Error("No receiving door for crew handoff");
  const hub: FloorPoint = [door.pos_m[0], door.pos_m[1]];
  const walk = new KitchenWalkMap(room.room_width_m, room.room_depth_m, room.static_aabbs, 0.3, 1.74);
  const stations = mealStations(scene.fixtures);

  return function shift(mode: "prep-relief" | "prep-relief-supply", labour: number) {
    const routes = new Map<MealWorker, { goal: FloorPoint; path: FloorPoint[] }>();
    function move(worker: MealWorker, goal: FloorPoint) {
      let route = routes.get(worker);
      if (route?.goal !== goal) {
        route = { goal, path: walk.route(worker.position, goal) };
        if (!route.path.length) throw new Error(`No route for ${worker.id} from ${worker.position} to ${goal}`);
        routes.set(worker, route);
      }
      const next = route.path[0];
      if (!next) return true;
      const [x, y] = worker.position, dx = next[0] - x, dy = next[1] - y;
      const distance = Math.hypot(dx, dy);
      if (distance <= 0.6) {
        worker.position = next;
        route.path.shift();
      } else {
        worker.position = [x + dx * 0.6 / distance, y + dy * 0.6 / distance];
      }
      return !route.path.length;
    }

    const robots: MealWorker[] = mode === "prep-relief" ? [] :
      roster.map(worker => ({ ...worker, position: hub }));
    const lines = [0, 90, 180].map(startS => {
      const batch = new KitchenMealService(stations, measured, mode, "minestrone");
      batch.scaleLabour(labour);
      const prep: MealWorker = { id: "chef-prep", role: "cook", position: [7.4, 12.8] };
      const cook: MealWorker = { id: "chef-line", role: "cook", position: [13.5, 7.7] };
      return {
        startS, batch,
        get finished() { return batch.finished; },
        step(offered: MealWorker[]) {
          prep.available = !batch.prepHandoffDue;
          const crew = batch.prepClockOut ? [cook, ...offered] : [prep, cook, ...offered];
          const before = batch.history.length;
          // A robot being offered at several doors is not yet staffed. The pool
          // charges the actual deployment (including the return leg) exactly once.
          batch.advance(1, crew, "recipe", [], undefined, undefined, undefined, 0);
          for (const worker of crew) {
            const task = batch.assignments.get(worker.id);
            if (task) move(worker, stations[task.station].approach);
            else if (worker === prep && batch.prepHandoffDue && move(prep, hub)) {
              batch.prepClockOut = { atS: batch.elapsedS, position: prep.position };
            }
          }
          const onJob = [];
          for (const robot of offered) {
            const done = batch.history.length > before &&
              batch.history.slice(before).some(job => job.worker === robot.id);
            if (done || batch.assignments.has(robot.id)) onJob.push({ robot, done });
          }
          return onJob;
        },
      };
    });

    const { durationS, deployments } = schedule(lines, robots, r => move(r, hub));
    const batches = lines.map(({ startS, batch }) => {
      const soup = batch.portionsServed("soup"), pasta = batch.portionsServed("pasta");
      if (!batch.prepClockOut || !batch.finished || soup !== 25 || pasta !== 25 ||
          batch.history.length !== batch.jobCount || new Set(batch.history.map(j => j.id)).size !== batch.jobCount) {
        throw new Error(`Incomplete ${mode} line at ${startS}s: ${JSON.stringify(batch.history)}`);
      }
      return {
        startS, finishS: startS + batch.elapsedS, prepExitS: startS + batch.prepClockOut.atS,
        soup, pasta, soupDwellS: batch.soupDwellS, pastaDwellS: batch.pastaDwellS,
        staffedCookS: batch.humanOnShiftS, cookWorkS: batch.humanWorkS, robotWorkS: batch.robotWorkS,
        history: batch.history.map(job => ({ ...job, atS: job.atS + startS })),
      };
    });
    const robotOnShiftS = deployments.reduce((sum, d) => sum + d.releaseS - d.startS, 0);
    const robotWorkS = batches.reduce((sum, b) => sum + b.robotWorkS, 0);
    if (robotWorkS !== deployments.reduce((sum, d) => sum + d.workEndS - d.startS, 0)) {
      throw new Error("Robot assignment seconds disagree with the deployment log");
    }
    return {
      mode, labour, durationS, finished: true, batches, deployments, robotWorkS, robotOnShiftS,
      continuousRobotS: robots.length * durationS,
      staffedCookS: batches.reduce((sum, b) => sum + b.staffedCookS, 0),
      cookWorkS: batches.reduce((sum, b) => sum + b.cookWorkS, 0),
      utilisationPct: robotOnShiftS ? 100 * robotWorkS / robotOnShiftS : null,
      continuouslyStaffedUtilisationPct: robots.length ? 100 * robotWorkS / (robots.length * durationS) : null,
    };
  };
}

interface Pair {
  control: RunOutputs;
  mixed: RunOutputs;
}

/** Take paired differences before aggregating. Negative savings mean more time was needed. */
export function timeSavings(pairs: Pair[]) {
  if (pairs.length < 2 || pairs.some(({control, mixed}) => !control.finished || !mixed.finished)) {
    throw new Error("Need at least two completed pairs to compare time");
  }
  const saved = (field: "durationS" | "staffedCookS" | "cookWorkS") => {
    const values = pairs.map(({control, mixed}) => control[field] - mixed[field]);
    const {n, p10, p50, p90} = band(values);
    if (n !== pairs.length) throw new Error("Non-finite time in a paired shift");
    return {n, p10, p50, p90, improved: values.filter(v => v > 0).length};
  };
  return {serviceS: saved("durationS"), staffedCookS: saved("staffedCookS"), assignedCookS: saved("cookWorkS")};
}

export function breakEvenBands(pairs: Pair[]) {
  if (pairs.length < 2) throw new Error("A single pair cannot establish a break-even band");
  const staffed: number[] = [], active: number[] = [];
  for (const { control, mixed } of pairs) {
    if (!control.finished || !mixed.finished || control.robotOnShiftS !== 0 ||
        !Number.isFinite(mixed.robotOnShiftS) || mixed.robotOnShiftS <= 0) {
      throw new Error("Need a complete cooks-only control and completed robot deployments in every pair");
    }
    // Only the cook numerator changes. Both bases pay for the entire deployment.
    staffed.push(breakEvenPercent(mixed, control));
    active.push(100 * (control.cookWorkS - mixed.cookWorkS) / mixed.robotOnShiftS);
  }
  function range(values: number[]) {
    const { n, p10, p50, p90 } = band(values);
    if (n !== pairs.length) throw new Error("Non-finite break-even in a paired shift");
    return { n, min: Math.min(...values), p10, p50, p90, max: Math.max(...values) };
  }
  const staffedPct = range(staffed), activePct = range(active);
  return {
    staffedPct, activePct,
    basis: "Cook seconds saved per 100 deployed robot seconds, including the return to receiving. Active counts assigned cook time including travel and blocking.",
    verdict: staffedPct.max < 5
      ? activePct.max < 5
        ? "Structurally small economic headline. Both bases stay below 5% across the sampled shifts."
        : "Staffed savings stay below 5% throughout. Only the assigned-time basis reaches 5%."
      : "At least one sampled basis reaches 5%. This does not establish real-world savings.",
  };
}

if (import.meta.main) {
  const {values} = parseArgs({options: {
    supply: {type: "string", default: defaultSupply},
    help: {type: "boolean", short: "h"},
  }});
  if (values.help) {
    console.log("bun tools/kitchen_demo/commissary_shift.ts [--supply optimus,arm-dog]\n" +
      "Repeat a type for multiple robots, for example --supply arm-dog,arm-dog.\n" +
      "Each 75-cover simulation compares the chosen pool with cooks alone. Positive timeSaved values are seconds saved. " +
      "The recipe clock models travel and cooking without worker collisions.");
    process.exit(0);
  }
  const shift = await loadCommissary(values.supply);
  const file = parseFactorFile(factors);
  const labour = file.factors.find(f => f.id === "labour");
  if (!labour) throw new Error("The shift study requires a labour bracket");
  const draws = Array.from({ length: 10 }, (_, i) => ({
    seed: i + 1, multiple: resolveFactors(file, i + 1).values.labour,
  }));
  const pairs: Pair[] = [];
  const continuous: Pair[] = [];
  // Include the bracket ends and nominal case explicitly in the empirical range.
  for (const { seed, multiple } of [
    ...draws, { seed: "low", multiple: labour.low }, { seed: "nominal", multiple: labour.nominal },
    { seed: "high", multiple: labour.high },
  ]) {
    if (multiple === undefined) throw new Error(`Missing labour draw for ${seed}`);
    const control = shift("prep-relief", multiple);
    const mixed = shift("prep-relief-supply", multiple);
    console.log(JSON.stringify({ seed, control, mixed }));
    pairs.push({ control, mixed });
    continuous.push({ control, mixed: { ...mixed, robotOnShiftS: mixed.continuousRobotS } });
  }
  console.log(JSON.stringify({
    model: "Recipe clock, three 25-cover minestrone lines at 90 s spacing, common receiving door, 0.6 m/s routes. No inter-worker contacts.",
    supply: supplyRoster(values.supply), timeSaved: timeSavings(pairs),
    labour, ensemble: "10 paired seeded labour draws plus low, nominal and high. Empirical bands over all 13 pairs.",
    releasedAtReceiving: breakEvenBands(pairs),
    continuouslyDeployed: breakEvenBands(continuous),
    comparison: "Same dispatch and return trips. The continuous counterfactual pays the entire pool between jobs and through final service.",
  }));
}
