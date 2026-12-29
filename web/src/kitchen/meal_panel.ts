import {
  KitchenMealService,
  hasPrepHandoff,
  mealCrew,
  mealCrews,
  type MealCrew,
  type MealMenu,
  type MealStart,
  type MealWorker,
  type Station,
} from "./meal_service";
import type { GraspOverlap } from "./meal_grasp_contacts";
import type { VegetableWrenchAudit } from "./meal_pour";
import type { MealWorkcell } from "./meal_workcell";
import type { SoupAdditionReceipt } from "./meal_soup_additions";
import shiftBands from "./shift_bands.json";
import labourBands from "./shift_labour_bands.json";
import { MIN_PANEL_PAIRS } from "./shift_screening";

const elapsed = (s: number) => `${Math.floor(s / 60)}m ${Math.floor(s % 60).toString().padStart(2, "0")}s`;
type RecipeRun = Pick<KitchenMealService, "menu" | "mode" | "startAt" | "history">;
type ShiftTotals = Pick<KitchenMealService, "elapsedS" | "humanWorkS" | "humanOnShiftS" | "robotOnShiftS">;

/** The last checked support and peak load over accepted steps of this pour. */
export function vegetableGripReading(audit?: VegetableWrenchAudit): string | undefined {
  if (!audit?.evaluatedSteps) return;
  const limit = audit.capacity.calibration;
  if (audit.slippedSteps) return `Grip slipped · ${limit} limits`;
  if (!audit.feasible) {
    const reason = {
      "separated-pads": "fingers apart",
      "past-give": "pad compression",
      "no-roller": "roller contact lost",
      "missing-support": "second hand lost",
      "pinch-exceeded": "pinch force",
      "wrist-torque-exceeded": "wrist torque",
      "hand-force-exceeded": "hand force",
      "friction-slip": "friction",
      unbalanced: "unbalanced load",
      ok: "checking support",
    }[audit.reason];
    return `Lift paused · ${reason} (${limit})`;
  }
  const support = {"two-hand": "Two hands", "single-hand": "One hand", "rack-only": "On rack", unsupported: "Unsupported"};
  return `${support[audit.mode]} · peak ${(100 * audit.maxSaturation).toFixed(1)}% of ${limit} limit`;
}

function cookOnlyCrew(mode: MealCrew) {
  if (hasPrepHandoff(mode)) return "prep-relief";
  return mealCrews[mode].cooks === 1 ? "one-cook" : "human";
}
function cookOnlyLabel(mode: MealCrew) {
  if (hasPrepHandoff(mode)) return "Cooks with prep handoff";
  return mealCrews[mode].cooks === 1 ? "One cook" : "Cooks only";
}

/** A measured p10-p90 band of one completed-shift output over seeded headless shifts (written by
 * tools/kitchen_demo/shift_screen.ts from an ensemble or clock study): only bands that cross a decision boundary or span more than
 * 20 % of their median are kept, and the panel shows those outputs as ranges. */
export interface MeasuredBand {
  menu: string;
  mixed: string;
  control: string;
  metric: (typeof crewRanges)[number][0] | "breakEven";
  crew: "mixed" | "control" | "pair";
  p10: number;
  p50: number;
  p90: number;
  n: number;
  /** The decision boundary the band crosses, when that is why it is kept (0 for the break-even; the other crew's
   * median for a crew output). */
  boundary?: number;
}

export function measuredBand(bands: readonly MeasuredBand[], menu: string, mixed: string, control: string,
  metric: MeasuredBand["metric"], crew: MeasuredBand["crew"]): MeasuredBand | undefined {
  return bands.find((b) => b.menu === menu && b.mixed === mixed && b.control === control && b.metric === metric && b.crew === crew &&
    Number.isSafeInteger(b.n) && b.n >= MIN_PANEL_PAIRS && [b.p10, b.p50, b.p90].every(Number.isFinite) &&
    b.p10 <= b.p50 && b.p50 <= b.p90);
}

/** A share in percent with enough places to tell small values apart. */
const percent = (x: number) => (Math.abs(x) < 1 ? x.toFixed(2) : x.toFixed(1));

// Interpolated percentiles can be fractional even for event counts.
const quantity = new Intl.NumberFormat("en-US", { maximumSignificantDigits: 7 });
const grams = (kg: number) => quantity.format(kg * 1000);
const crewRanges = [
  ["duration", "Shift duration", elapsed, ""],
  ["cookWork", "Cook time on jobs", elapsed, ""],
  ["staffedCook", "Staffed cook time", elapsed, ""],
  ["spilledKg", "Spilled mass", grams, " g"],
  ["contactPoints", "Scene contact points", quantity.format, ""],
  ["collisionEvents", "Robot collision events", quantity.format, ""],
  ["falls", "Falls", quantity.format, ""],
] as const;

interface RecordedShifts {
  study?: { rates?: readonly number[] };
  bands: readonly MeasuredBand[];
}

export const recordedStudies = { labour: labourBands as RecordedShifts, timing: shiftBands as RecordedShifts };

export class CrewJobComparison {
  // Keep only the latest raw history for each menu and crew. History grows by one entry per recipe job.
  private readonly runs = new Map<MealMenu, Partial<Record<RecipeRun["mode"], RecipeRun["history"]>>>();
  private readonly completed = new Map<MealMenu, Partial<Record<RecipeRun["mode"], ShiftTotals>>>();
  private readonly lastMixed = new Map<MealMenu, "hybrid" | "optimus-dog">();
  private readonly lastSingle = new Map<MealMenu, "one-cook-supply" | "one-cook-supply-g1" | "one-cook-dog" | "one-cook-g1" | "one-cook-mobile">();

  private mixedCrew(batch: Pick<RecipeRun, "mode" | "menu">) {
    if (hasPrepHandoff(batch.mode)) return "prep-relief-supply";
    if (mealCrews[batch.mode].cooks === 1) {
      if (batch.mode === "one-cook-supply" || batch.mode === "one-cook-supply-g1" || batch.mode === "one-cook-dog" ||
          batch.mode === "one-cook-g1" || batch.mode === "one-cook-mobile") {
        this.lastSingle.set(batch.menu, batch.mode);
      }
      return this.lastSingle.get(batch.menu) ?? "one-cook-supply";
    }
    if (batch.mode === "hybrid" || batch.mode === "optimus-dog") this.lastMixed.set(batch.menu, batch.mode);
    return this.lastMixed.get(batch.menu) ?? "hybrid";
  }

  /** The mixed crew and the cooks-only crew a completed-shift pair compares. */
  crews(batch: Pick<RecipeRun, "mode" | "menu">) {
    return { mixed: this.mixedCrew(batch), control: cookOnlyCrew(batch.mode) };
  }

  mixedLabel(batch: Pick<RecipeRun, "mode" | "menu">) {
    if (hasPrepHandoff(batch.mode)) return "Prep handoff + Optimus and arm-dog";
    if (mealCrews[batch.mode].cooks === 1) {
      const crew = this.mixedCrew(batch);
      if (crew === "one-cook-supply-g1") return "One cook + three robots on supplies, hot pasta and water";
      if (crew === "one-cook-g1") return "One cook + G1";
      if (crew === "one-cook-mobile") return "One cook + mobile arm";
      return crew === "one-cook-dog" ? "One cook + arm-dog" : "One cook + supply robots";
    }
    return this.lastMixed.get(batch.menu) === "optimus-dog" ? "Cooks + Optimus and arm-dog" : "Cooks and robots";
  }

  /** These simulations can be read on the first shift. They never populate the live pair. */
  recordedRanges(batch: Pick<RecipeRun, "menu" | "mode" | "startAt">, data: RecordedShifts = recordedStudies.labour) {
    const rows: [string, string][] = [];
    if (batch.startAt !== "storage") return rows;
    const { mixed, control } = this.crews(batch);
    const sizes = new Set<number>();
    const find = (metric: MeasuredBand["metric"], crew: MeasuredBand["crew"]) => {
      const b = measuredBand(data.bands, batch.menu, mixed, control, metric, crew);
      if (b) sizes.add(b.n);
      return b;
    };
    for (const [metric, name, format, unit] of crewRanges) {
      const ranges: string[] = [];
      for (const crew of ["mixed", "control"] as const) {
        const b = find(metric, crew);
        if (!b) continue;
        const label = crew === "mixed" ? this.mixedLabel(batch) : cookOnlyLabel(batch.mode);
        ranges.push(`${label} ${format(b.p10)}–${format(b.p90)}${unit}`);
      }
      if (ranges.length) rows.push([name, ranges.join(" · ")]);
    }
    const cost = find("breakEven", "pair");
    if (cost) rows.push(["Break-even robot rate", `${percent(cost.p10)} to ${percent(cost.p90)}% of one cook’s hourly cost`]);
    if (rows.length) {
      const rates = data.study?.rates;
      const clock = rates?.length ? ` · ${rates.join(" & ")} Hz` : "";
      rows.unshift(["Recorded planar shifts", `${[...sizes].sort((a, b) => a - b).join(" / ")} pairs${clock} · p10–p90`]);
    }
    return rows;
  }

  completedShifts(batch: Pick<RecipeRun, "menu" | "mode" | "startAt"> & ShiftTotals & { finished: boolean }) {
    if (batch.startAt !== "storage") return;
    const pair = this.completed.get(batch.menu) ?? {};
    const mixed = this.mixedCrew(batch);
    if (batch.finished) {
      const { elapsedS, humanWorkS, humanOnShiftS, robotOnShiftS } = batch;
      pair[batch.mode] = { elapsedS, humanWorkS, humanOnShiftS, robotOnShiftS };
      this.completed.set(batch.menu, pair);
    }
    const cooksOnly = pair[cookOnlyCrew(batch.mode)];
    if (pair[mixed] && cooksOnly) return { mixed: pair[mixed], cooksOnly };
  }

  observe(batch: RecipeRun) {
    if (batch.startAt !== "storage") return;
    const runs = this.runs.get(batch.menu) ?? {};
    runs[batch.mode] = batch.history;
    this.runs.set(batch.menu, runs);
    const mixed = this.mixedCrew(batch);
    const human = cookOnlyCrew(batch.mode);
    const other = runs[batch.mode === human ? mixed : human];
    if (!other) return;
    for (let i = batch.history.length - 1; i >= 0; i--) {
      const step = batch.history[i]!;
      const match = other.find(entry => entry.id === step.id);
      if (match) {
        return {
          id: step.id,
          humanS: batch.mode === human ? step.atS : match.atS,
          hybridS: batch.mode === human ? match.atS : step.atS,
        };
      }
    }
  }
}

function reading(name: string, value: string | string[]) {
  const term = document.createElement("dt"), detail = document.createElement("dd");
  term.textContent = name;
  if (typeof value === "string") {
    detail.textContent = value;
  } else {
    // Let a narrow panel wrap between the crews before breaking up a time range.
    for (const part of value) {
      const span = document.createElement("span");
      span.textContent = part;
      if (detail.childElementCount) detail.append(" · ");
      detail.append(span);
    }
  }
  return [term, detail];
}

function panelElement<T extends HTMLElement = HTMLElement>(selector: string) {
  const element = document.querySelector<T>(selector);
  if (!element) throw new Error(`Missing meal panel element ${selector}`);
  return element;
}

export class ServicePanel {
  private status = document.querySelector<HTMLElement>("#meal-status")!;
  private progress = document.querySelector<HTMLProgressElement>("#meal-progress")!;
  private comparison = document.querySelector<HTMLElement>("#meal-crew-comparison")!;
  private sharedStep = document.querySelector<HTMLElement>("#meal-shared-step")!;
  private crewTimes = document.querySelector<HTMLElement>("#meal-crew-times")!;
  private readings = panelElement("#meal-live");
  private study = panelElement("#meal-study");
  private variation = panelElement<HTMLSelectElement>("#meal-variation");
  private ranges = panelElement("#meal-ranges");
  private start = document.querySelector<HTMLButtonElement>("#meal-start")!;
  private heat = document.querySelector<HTMLButtonElement>("#meal-heat")!;
  private mode = document.querySelector<HTMLSelectElement>("#meal-crew")!;
  private menu = document.querySelector<HTMLSelectElement>("#meal-menu")!;
  private opening = document.querySelector<HTMLSelectElement>("#meal-opening")!;
  private lastUpdate = -Infinity;
  private lastHistory?: RecipeRun["history"];
  private lastTrayCarrier?: string;
  private trayGrip = document.querySelector<HTMLElement>("#tray-grip")!;
  private readonly rawCrew = new CrewJobComparison();

  private selection(): Pick<RecipeRun, "menu" | "mode" | "startAt"> {
    return {
      mode: mealCrew(this.mode.value),
      menu: this.menu.value === "soup-and-broccoli" ? "soup-and-broccoli" : "minestrone",
      startAt: this.opening.value === "pass" ? "pass" : "storage",
    };
  }

  constructor(
    start: (mode: MealCrew, menu: MealMenu, startAt: MealStart) => void,
    advanceHeat: () => void,
    showPass: () => void,
    showStation: (station: Station) => void,
    private readonly readFiller: () => SoupAdditionReceipt,
    private readonly readCabinets: () => { steamOn: boolean; holdingOn: boolean },
    private readonly readTrayGrip: MealWorkcell["trayGripFor"],
    private readonly readVegetableGrip: () => VegetableWrenchAudit | undefined,
  ) {
    this.start.disabled = false;
    this.start.onclick = () => {
      const { mode, menu, startAt } = this.selection();
      start(mode, menu, startAt);
    };
    for (const input of [this.mode, this.menu, this.opening]) {
      input.onchange = () => {
        if (!this.lastHistory) this.update(null, [], false, 0, true);
      };
    }
    this.heat.onclick = advanceHeat;
    const camera = document.querySelector<HTMLButtonElement>("#meal-view")!;
    camera.disabled = false;
    camera.onclick = showPass;
    const station = document.querySelector<HTMLSelectElement>("#meal-station-view")!;
    station.disabled = false;
    station.onchange = () => {
      if (!station.value) return;
      showStation(station.value as Station);
      const details = this.readings.closest("details");
      if (details) details.open = true;
    };
  }
  update(
    batch: KitchenMealService | null,
    crew: MealWorker[],
    heatAllowed: boolean,
    contactCount: number,
    force = false,
    handContacts: readonly GraspOverlap[] = [],
    focalRobot?: string,
  ) {
    const now = performance.now();
    const trayCarrier = focalRobot && batch?.lots.produce.holder === focalRobot ? focalRobot : undefined;
    if (!force && trayCarrier === this.lastTrayCarrier && batch?.history === this.lastHistory && now - this.lastUpdate < 500) return;
    this.lastTrayCarrier = trayCarrier;
    const grip = trayCarrier ? this.readTrayGrip(trayCarrier) : null;
    this.trayGrip.hidden = !grip;
    if (grip) {
      const gap = (m: number | null) => m === null ? "—" : `${(m * 1000).toFixed(2)} mm`;
      this.trayGrip.querySelector("#tray-pads")!.textContent = `${grip.side} · ${grip.gravityMomentNm === null ? "contact lost" : "both pads"}`;
      this.trayGrip.querySelector("#tray-pad-gaps")!.textContent = `Index ${gap(grip.indexGapM)} · Thumb ${gap(grip.thumbGapM)}`;
      this.trayGrip.querySelector("#tray-weight")!.textContent = `${grip.massKg.toFixed(2)} kg · ${grip.weightN.toFixed(1)} N`;
      this.trayGrip.querySelector("#tray-moment")!.textContent = grip.gravityMomentNm === null ? "—" : `${grip.gravityMomentNm.toFixed(2)} N·m`;
      this.trayGrip.querySelector("#tray-twist")!.textContent = grip.twistNm === null ? "—" : `${grip.twistNm.toFixed(2)} N·m`;
    }
    // A new batch owns the controls. Between restarts the operator can edit the next shift.
    if (batch && batch.history !== this.lastHistory) {
      this.menu.value = batch.menu;
      this.mode.value = batch.mode;
      this.opening.value = batch.startAt;
    }
    if (!batch || batch.history !== this.lastHistory) {
      // Keep the active crew pair while the operator edits the next shift.
      // The study picker also works when the simulation is paused.
      const comparison = batch ? this.rawCrew : new CrewJobComparison();
      const recipe = batch ?? this.selection();
      const showRanges = () => {
        const data = this.variation.value === "timing" ? recordedStudies.timing : recordedStudies.labour;
        const rows = comparison.recordedRanges(recipe, data);
        this.study.hidden = rows.length === 0;
        this.ranges.replaceChildren(...rows.flatMap(([name, value]) => reading(name, value.split(" · "))));
      };
      this.variation.onchange = showRanges;
      showRanges();
    }
    this.lastUpdate = now;
    this.lastHistory = batch?.history;
    this.heat.disabled = !heatAllowed;
    this.start.textContent = batch && !batch.finished ? "Restart service" : "Start service";
    const list = document.createDocumentFragment();
    const metric = (name: string, value: string) => list.append(...reading(name, value));
    if (!batch) {
      this.status.textContent = "Service ready";
      this.progress.value = 0;
      this.comparison.hidden = true;
      this.readings.replaceChildren(list);
      return;
    }
    const atPass = batch.startAt === "pass";
    const components = batch.menu === "minestrone"
      ? ["soup", "pasta"] as const
      : ["soup", "pasta", "broccoli"] as const;
    const served = components.reduce((total, component) => total + batch.portionsServed(component), 0);
    this.progress.max = atPass ? components.length * 25 : batch.jobCount;
    this.progress.value = atPass ? served : batch.completed.size;
    this.progress.setAttribute("aria-label", atPass ? "Portions served" : "Completed recipe steps");
    const startLabel = atPass ? "From cooked pans" : "From raw storage";
    const counts = atPass
      ? `${served}/${this.progress.max} portions`
      : `${batch.completed.size}/${batch.jobCount} steps`;
    this.status.textContent = batch.finished
      ? `${startLabel} · Served 25 guests · ${elapsed(batch.elapsedS)}`
      : `${startLabel} · ${counts} · ${elapsed(batch.elapsedS)}`;
    const shared = this.rawCrew.observe(batch);
    this.comparison.hidden = !shared;
    if (shared) {
      this.sharedStep.textContent = batch.label(shared.id);
      const baseline = cookOnlyLabel(batch.mode);
      this.crewTimes.textContent = `${baseline} ${shared.humanS.toFixed(1)} s · ${this.rawCrew.mixedLabel(batch)} ${shared.hybridS.toFixed(1)} s`;
    }
    for (const w of crew) {
      const a = batch.assignments.get(w.id);
      if (batch.down.has(w.id)) metric(w.id, a ? `Down with its load · ${batch.label(a.id)}` : "Down · the crew took over");
      else if (a) {
        const lies = batch.blockedBy.get(w.id);
        metric(w.id, `${batch.label(a.id)} · ${lies ? `waits: ${lies === "produce-spoiled" ? "the lost tray" : lies} lies in the way` : batch.action(w)}`);
      }
    }
    for (const t of batch.takeovers) {
      if (t.lost) metric("Vegetables on the floor", `${t.lostKg.toFixed(2)} kg · second tray from the cooler`);
    }
    if (batch.appliances) {
      const plant = batch.appliances.snapshot(batch);
      for (const [label, box] of [["Walk-in cooler", plant.cooler], ["Walk-in freezer", plant.freezer]] as const) {
        const degrees = Math.round(box.doorRad * 180 / Math.PI);
        const door = box.doorRad === 0 ? "sealed" : degrees === 0 ? "<1° open" : `${degrees}° open`;
        const plantState = box.defrost ? "defrosting" : box.coolingW > 0 ? `compressor ${Math.round(box.electricW)} W` : "compressor off";
        metric(label, `${box.airC.toFixed(1)} °C · ${door} · ${Math.round(box.infiltrationW)} W through door · ${plantState}` +
          (box.warmAlarm ? " · WARM ALARM" : box.doorAlarm ? " · door alarm" : ""));
      }
      const { ice, blastChiller } = plant;
      metric("Ice machine", ice.running
        ? `making ice ${(ice.harvestKgS * 3600).toFixed(1)} kg/h · ${Math.round(ice.electricW)} W · ${ice.iceKg.toFixed(1)} kg in bin`
        : `${ice.iceKg.toFixed(1)} kg in bin · ${ice.binFull ? "bin full" : "idle"}`);
      metric("Blast chiller", `${blastChiller.airC.toFixed(1)} °C holding · ${Math.round(blastChiller.electricW)} W`);
      if (plant.produceC !== null) metric("Raw vegetables", `${plant.produceC.toFixed(1)} °C`);
      if (batch.menu === "soup-and-broccoli") {
        metric("Combi cavity", `${plant.combi.airC.toFixed(1)} °C · ${(plant.combi.electricW / 1000).toFixed(1)} kW`);
        if (plant.combi.feedWaterKg !== undefined && plant.combi.electricJ > 0) {
          metric("Steam generator", `${plant.combi.feedWaterKg.toFixed(2)} kg feedwater · ${(plant.combi.electricJ / 3_600_000).toFixed(2)} kWh used`);
          if (batch.side.stage === "steaming") {
            metric("Steam heat into broccoli", `${(plant.combi.steamCondensationW / 1000).toFixed(2)} kW`);
          }
        }
        metric("Holding cabinet air", `${plant.holding.airC.toFixed(1)} °C · ${Math.round(plant.holding.electricW)} W`);
      }
      const soupRing = plant.range["range-6b-1"], pastaRing = plant.range["range-6b-2"];
      const gasJ = soupRing.gasJ + pastaRing.gasJ;
      if (gasJ > 0) {
        for (const [label, ring] of [["Soup burner · 20 qt", soupRing], ["Pasta burner · 8 qt", pastaRing]] as const) {
          metric(label, `${(ring.gasW / 1000).toFixed(2)} kW gas · ${(ring.panW / 1000).toFixed(2)} kW to pot`);
        }
        metric("Range gas used", `${(gasJ / 3_600_000).toFixed(3)} kWh`);
      }
    }
    if (batch.pastaFill && !batch.completed.has("pasta-in")) {
      const tap = batch.pastaFill;
      metric("8 qt pot filler", `${(tap.valveTravelM * 1000).toFixed(2)} mm · ${(tap.flowKgS * 1000).toFixed(1)} g/s`);
      metric("Tap water in pasta kettle", `${tap.receivedKg.toFixed(3)} kg at ${tap.supplyC.toFixed(0)} °C inlet`);
      if (tap.spilledKg > 0) metric("Tap water missed the kettle", `${(tap.spilledKg * 1000).toFixed(1)} g`);
    }
    if (batch.pasta.contentsKg > 0) {
      metric(
        batch.completed.has("drain") ? "Pasta hotel pan" : "Pasta pot",
        `${batch.pasta.temperatureC.toFixed(1)} °C · ${batch.pasta.contentsKg.toFixed(2)} kg`,
      );
    }
    for (
      const [name, vessel] of [["Soup stockpot", batch.soupKettle], [
        "Soup hotel pan",
        batch.soupHotel,
      ]] as const
    ) {
      if (vessel.contentsKg > 0) {
        metric(name, `${vessel.temperatureC.toFixed(1)} °C · ${vessel.contentsKg.toFixed(2)} kg`);
      }
    }
    if (batch.soupProbeC !== null) {
      metric("Immersed soup probe", `${batch.soupProbeC.toFixed(1)} °C`);
    }
    if (
      batch.startAt === "storage" && !batch.completed.has("load-veg") &&
      (batch.firstWater.receivedKg > 0 || [...batch.assignments.values()].some((a) => a.id === "soup-water"))
    ) {
      const filler = this.readFiller();
      metric(
        "Pot-filler valve",
        `${(filler.valveTravelM * 1000).toFixed(2)} mm · ${(filler.flowKgS * 1000).toFixed(1)} g/s`,
      );
      metric("First water in kettle", `${(batch.firstWater.receivedKg * 1000).toFixed(1)} g`);
      if (batch.firstWater.spilledKg > 0) {
        metric("Spilled water", `${(batch.firstWater.spilledKg * 1000).toFixed(1)} g`);
      }
    }
    if (
      batch.startAt === "storage" &&
      (batch.vegetablesInSoupKg || [...batch.assignments.values()].some((a) => a.id === "load-veg"))
    ) {
      metric(
        "Vegetables in stockpot",
        `${batch.vegetablesInSoupKg.toFixed(3)} / ${batch.vegetableLoadKg.toFixed(3)} kg`,
      );
      const grip = vegetableGripReading(this.readVegetableGrip());
      if (grip) metric("Vegetable tray grip", grip);
      if (batch.spilledVegetablesKg > 0) {
        metric("Spilled vegetables", `${batch.spilledVegetablesKg.toFixed(3)} kg`);
      }
    }
    if (
      batch.startAt === "storage" &&
      (batch.macaroniInPotKg || [...batch.assignments.values()].some((a) => a.id === "pasta-in"))
    ) {
      metric(
        "Dry macaroni added",
        `${batch.macaroniInPotKg.toFixed(3)} / ${batch.dryMacaroniKg.toFixed(3)} kg`,
      );
      if (batch.spilledMacaroniKg > 0) metric("Spilled macaroni", `${batch.spilledMacaroniKg.toFixed(3)} kg`);
      if (batch.pastaDwellS > 0 && !batch.completed.has("drain")) {
        metric("Macaroni time near boiling", elapsed(batch.pastaDwellS));
      }
    }
    if (batch.drainedKg > 0) metric("Water left in kettle", `${batch.pastaKettle.waterKg.toFixed(3)} kg`);
    const stock = batch.soupReceived;
    if (stock.waterKg + stock.pasteKg + stock.seasoningKg > 0) {
      metric(
        "Soup additions",
        `${stock.waterKg.toFixed(3)} kg water · ${stock.pasteKg.toFixed(3)} kg paste · ${
          stock.seasoningKg.toFixed(3)
        } kg base and herbs`,
      );
    }
    if (stock.beansKg > 0) metric("Beans added", `${stock.beansKg.toFixed(3)} kg`);
    if (batch.menu === "soup-and-broccoli") {
      metric("Lemon broccoli", `${batch.side.stage} · ${batch.side.temperatureC.toFixed(1)} °C`);
      if (batch.side.stage === "steaming") {
        metric(
          "Combi steam",
          this.readCabinets().steamOn
            ? `${elapsed(batch.side.steamSeconds)} applied`
            : "Waiting for door seal",
        );
      } else if (batch.side.stage === "holding") {
        metric("Holding cabinet", this.readCabinets().holdingOn ? "Door sealed" : "Door open");
      }
    }
    const cuts = batch.cutting.snapshot();
    if (cuts.last) {
      metric(
        "Knife strokes · FrankenSim",
        `${cuts.strokes} · ${cuts.last.pushForceN.toFixed(1)} N last cut · ${
          cuts.fractureWorkJ.toFixed(2)
        } J total model fracture work`,
      );
    }
    metric("Time on assigned jobs (includes waiting)", `${elapsed(batch.humanWorkS)} cooks · ${elapsed(batch.robotWorkS)} robots`);
    if (hasPrepHandoff(batch.mode) && !atPass) {
      metric("Prep cook", batch.prepClockOut ? `Clocked out at receiving · ${elapsed(batch.prepClockOut.atS)}`
        : batch.prepHandoffDue ? "Finishing handoff and walking to receiving" : "On shift");
      metric("Staffed time", `${elapsed(batch.humanOnShiftS)} cooks · ${elapsed(batch.robotOnShiftS)} robots`);
    }
    if (batch.startAt === "pass" || batch.lots["soup-pan"].at === "pass" || batch.finished) {
      metric("Portions served", components.map((c) => `${batch.portionsServed(c)}/25 ${c}`).join(" · "));
      const soup = batch.soupAtPass;
      const pasta = batch.pastaAtPass;
      if (pasta) {
        const grams = (kg: number) => (1000 * kg).toFixed(1) + " g";
        const caught = pasta.settledKgByBowl.reduce((total, kg) => total + kg, 0);
        metric("Serving macaroni", `${grams(pasta.heldKg)} in ladle · ${grams(pasta.airborneKg)} in flight · ${grams(caught)} in bowls · ${grams(pasta.spilledKg)} spilled`);
      }
      if (soup.kgPerGuest > 0) {
        metric("Family soup share", `${(soup.kgPerGuest * 1000).toFixed(1)} g per guest · 5 guests per bowl`);
        metric("At 8½ oz by weight", `${soup.adultPortionsByWeight} adult portions from the finished batch`);
        if (soup.landedKg || soup.spilledKg) metric("Ladled at the pass", `${soup.landedKg.toFixed(3)} kg in bowls · ${soup.spilledKg.toFixed(3)} kg spilled`);
      }
    }
    metric("Swept contacts this step", String(contactCount));
    const overlap = handContacts.reduce<GraspOverlap | undefined>(
      (worst, pair) =>
        pair.kind !== "pad-on-handle" && pair.contact.gap_m < -0.00001 &&
          (!worst || pair.contact.gap_m < worst.contact.gap_m)
          ? pair
          : worst,
      undefined,
    );
    if (overlap) {
      metric(
        "Unresolved solid overlap",
        `${overlap.worker} · ${overlap.prop} · ${(-1000 * overlap.contact.gap_m).toFixed(1)} mm`,
      );
    }
    if (batch.finished) {
      const first = batch.dishes[0]!;
      metric(
        "Each shared dish",
        `${first.soupKg.toFixed(2)} kg soup · ${first.pastaKg.toFixed(2)} kg macaroni`,
      );
      if (batch.side.finished) {
        metric(
          "Each broccoli bowl",
          `${batch.side.dishes[0]!.cups} cups · ${batch.side.dishes[0]!.kg.toFixed(2)} kg`,
        );
      }
    }
    const shifts = this.rawCrew.completedShifts(batch);
    if (shifts) {
      const { mixed, cooksOnly } = shifts;
      const times = (mixedS: number, cooksOnlyS: number) =>
        `${this.rawCrew.mixedLabel(batch)} ${elapsed(mixedS)} · ${cookOnlyLabel(batch.mode)} ${elapsed(cooksOnlyS)}`;
      metric("Completed shift duration", times(mixed.elapsedS, cooksOnly.elapsedS));
      metric("Cook time on assigned jobs", times(mixed.humanWorkS, cooksOnly.humanWorkS));
      metric("Staffed cook time", times(mixed.humanOnShiftS, cooksOnly.humanOnShiftS));
      const paidSaved = cooksOnly.humanOnShiftS - mixed.humanOnShiftS;
      if (paidSaved <= 0) {
        metric("Labour cost", "The measured mixed shift saved no staffed cook time");
      } else if (mixed.robotOnShiftS > 0) {
        metric(
          "Break-even hourly robot cost",
          `${percent(100 * paidSaved / mixed.robotOnShiftS)}% of the loaded hourly cost of one cook`,
        );
      }
    }
    this.readings.replaceChildren(list);
  }
}
