import type { KitchenMeasurements } from "./meal_thermal";

const cupL = 0.2365882365;
const broccoliKg = 5.25 * 0.45359237;
const juiceKg = 0.5 * cupL * 1.03;
const margarineKg = 0.5 * cupL * 0.95;

/** Ohio's Menus that Move, spring K–8, Lemon Broccoli, 25 half-cup portions. */
export const lemonBroccoliRecipe = {
  name: "Lemon broccoli",
  source: "https://web.archive.org/web/20240629030310id_/https://education.ohio.gov/getattachment/Topics/Other-Resources/Food-and-Nutrition/Resources-and-Tools-for-Food-and-Nutrition/Menus-that-Move/ES_Spring_Recipes.pdf.aspx#page=25",
  cookedMassSource: "https://fns-prod.azureedge.us/sites/default/files/resource-files/110473%20Broccoli%20No%20Salt%20Added%20Frozen.pdf",
  thermalSource: "https://handbook.ashrae.org/handbooks/R18/SI/r18_ch19/r18_ch19_si.aspx",
  lemonWashSource: "https://www.fda.gov/food/buy-store-serve-safe-food/selecting-and-serving-produce-safely",
  freezerSource: "https://ask.fsis.usda.gov/article/What-is-the-right-temperature-for-the-freezer",
  portions: 25, cupsPerPortion: 0.5, steamMinS: 300, steamMaxS: 480, hotHoldC: (135 - 32) * 5/9,
  panSizeM: [12 * 0.0254, 20 * 0.0254, 2 * 0.0254],
  broccoliKg, juiceCups: 0.5, margarineCups: 0.5, juiceKg, margarineKg,
  // Approximate masses for two whole lemons and the two published liquid volumes.
  wholeLemons: 2, wholeLemonKg: 0.220, cookedBroccoliKg: 25 * 0.092,
} as const;

export const lemonBroccoliDocks = {
  freezer: { fixture: "walkin-freezer-10x14", interaction: "handle_pull" },
  combi: { fixture: "combi-rollin-1", interaction: "pan_seat_mid_rail" },
  warmer: { fixture: "holding-cab-1", interaction: "handle_pull" },
} as const;

// Labour estimates are active seconds. The steamer and holding cabinet run in parallel with crew work.
export const lemonBroccoliJobs = [
  { id:"broccoli-stock", label:"Load frozen florets in the combi steamer", from:"freezer", to:"combi", role:"carry", seconds:18, cargo:"broccoli-stock", after:[] },
  { id:"lemon-wash", label:"Collect, rinse and squeeze the whole lemons at the prep sink", from:"cooler", to:"sink", role:"prep", seconds:36, cargo:"side-lemons", after:[] },
  { id:"lemon-dressing", label:"Measure the fresh lemon juice and liquid margarine for the florets", from:"sink", to:"combi", role:"prep", seconds:22, cargo:"side-dressing", after:["lemon-wash"] },
  { id:"broccoli-finish", label:"Probe and drain the florets, then toss with lemon and margarine", from:"combi", to:"combi", role:"chef", seconds:20, after:["broccoli-stock","lemon-dressing"] },
  { id:"broccoli-hold", label:"Transfer the covered broccoli pan into hot holding", from:"combi", to:"warmer", role:"chef", seconds:16, cargo:"side-pan", after:["broccoli-finish"] },
  { id:"broccoli-pass", label:"Carry the hot broccoli pan to the serving pass", from:"warmer", to:"pass", role:"chef", seconds:16, cargo:"side-pan", after:["broccoli-hold"] },
  { id:"broccoli-serve", label:"Fill five family-style broccoli bowls", from:"pass", to:"pass", role:"chef", seconds:35, after:["broccoli-pass"] },
] as const;

export type BroccoliJob = typeof lemonBroccoliJobs[number]["id"];
export type BroccoliCargo = "broccoli-stock" | "side-lemons" | "side-dressing" | "side-pan";
const jobs = new Map<BroccoliJob, typeof lemonBroccoliJobs[number]>(lemonBroccoliJobs.map(j => [j.id,j]));
export const isBroccoliJob = (id: string): id is BroccoliJob => jobs.has(id as BroccoliJob);

// ASHRAE Handbook of Refrigeration, chapter 19, table 3, broccoli: J/(kg·K), J/kg and °C.
const coldCp = 1_820, warmCp = 4_010, fusionJkg = 303_000, freezingC = -0.6;
const freezerC = -18, ambientC = 22, dressingC = 8;
// The neighboring FrankenSim vegetable-pectin-softening material card places thermal onset at 355.15 K.
// A further 25 s above onset is this scenario's texture endpoint. It is not a microbiological lethality model.
const textureC = 82, textureDwellS = 25;
const latentSteamJkg = 2_257_000;
// Effective single-pan heat conductance fitted to the midpoint of Ohio's cook-time range at sea level.
// Frozen sensible heat, fusion, and thawed sensible heat each contribute to the time to reach 82 °C.
const steamConductance = broccoliKg * (
  coldCp * Math.log((100 - freezerC)/(100 - freezingC)) + fusionJkg/(100 - freezingC) +
  warmCp * Math.log((100 - freezingC)/(100 - textureC))
) / ((lemonBroccoliRecipe.steamMinS + lemonBroccoliRecipe.steamMaxS)/2 - textureDwellS);

type Stage = "freezer"|"loading"|"steaming"|"dressed"|"to-warmer"|"holding"|"to-pass"|"pass"|"served";
export interface BroccoliDish { portions: number; cups: number; kg: number }

/** One physical pan of frozen broccoli. Food enthalpy is relative to fully frozen florets at their melting point. */
export class LemonBroccoliSide {
  stage: Stage = "freezer";
  readonly completed = new Set<BroccoliJob>();
  private readonly picked = new Set<BroccoliJob>();
  readonly dishes: BroccoliDish[] = [];
  steamSeconds = 0;
  tenderSeconds = 0;
  hotHoldSeconds = 0;
  hotHoldBreached = false;
  steamHeatJ = 0;
  ambientHeatJ = 0;
  drainedKg = 0;
  rindKg = 0;
  panKg = 0;
  private enthalpyJ = broccoliKg * coldCp * (freezerC - freezingC);
  private dressedC = 0;
  private readonly dressingCapacity = juiceKg * 3_900 + margarineKg * 2_000;
  private readonly dressedCapacity = lemonBroccoliRecipe.cookedBroccoliKg * warmCp + this.dressingCapacity;

  constructor(readonly lab: Pick<KitchenMeasurements, "boilingC">) {
    if (!Number.isFinite(lab.boilingC) || lab.boilingC < 50 || lab.boilingC > 120) throw new RangeError("Invalid steamer boiling point");
  }
  get temperatureC() {
    if (this.completed.has("broccoli-finish")) return this.dressedC;
    const h = this.enthalpyJ / broccoliKg;
    return freezingC + (h < 0 ? h/coldCp : h > fusionJkg ? (h - fusionJkg)/warmCp : 0);
  }
  /** Fraction of the batch's initially freezable water that remains ice. */
  get iceFraction() { return Math.max(0, Math.min(1, 1 - this.enthalpyJ/(fusionJkg*broccoliKg))); }
  get condensateKg() { return this.steamHeatJ / latentSteamJkg; }
  get overcookSeconds() { return Math.max(0, this.steamSeconds - lemonBroccoliRecipe.steamMaxS); }
  get finished() { return this.stage === "served"; }

  /** Source mass plus condensing steam is accounted for in food, peel, pan drain and plated portions. */
  massBalance() {
    const sourcedKg = broccoliKg + lemonBroccoliRecipe.wholeLemonKg + margarineKg + this.condensateKg;
    const inProcessKg = this.completed.has("broccoli-finish") ? 0 : broccoliKg + this.condensateKg +
      this.cargoKg("side-lemons") + this.cargoKg("side-dressing");
    const servedKg = this.dishes.reduce((total, d) => total + d.kg, 0);
    return { sourcedKg, inProcessKg, panKg:this.panKg, servedKg, rindKg:this.rindKg, drainedKg:this.drainedKg,
      residualKg:sourcedKg-inProcessKg-this.panKg-servedKg-this.rindKg-this.drainedKg };
  }

  /** Cargo weight at this moment; juice is weighed only after pressing, and the discarded peel leaves at the sink. */
  cargoKg(cargo: BroccoliCargo) {
    switch (cargo) {
      case "broccoli-stock": return this.completed.has("broccoli-stock") ? 0 : broccoliKg;
      case "side-lemons": return this.completed.has("lemon-wash") ? 0 : lemonBroccoliRecipe.wholeLemonKg + margarineKg;
      case "side-dressing": return this.completed.has("lemon-wash") && !this.completed.has("broccoli-finish") ? juiceKg + margarineKg : 0;
      case "side-pan": return this.panKg;
    }
  }

  ready(id: BroccoliJob) {
    const job = jobs.get(id)!;
    if (this.completed.has(id) || !job.after.every(k => this.completed.has(k))) return false;
    if (id === "broccoli-finish") return this.stage === "steaming" && this.steamSeconds >= lemonBroccoliRecipe.steamMinS && this.tenderSeconds >= textureDwellS;
    if (id === "broccoli-pass") return this.picked.has(id) || (!this.hotHoldBreached && this.temperatureC >= lemonBroccoliRecipe.hotHoldC);
    if (id === "broccoli-serve") return this.stage === "pass" && !this.hotHoldBreached && this.temperatureC >= lemonBroccoliRecipe.hotHoldC;
    return true;
  }

  /** Called when the crew's accepted grasp takes possession at the source station. */
  pickup(id: BroccoliJob) {
    const job = jobs.get(id)!;
    if (!this.ready(id) || job.from === job.to || this.picked.has(id)) return false;
    this.picked.add(id);
    if (id === "broccoli-stock") this.stage = "loading";
    if (id === "broccoli-hold") this.stage = "to-warmer";
    if (id === "broccoli-pass") this.stage = "to-pass";
    return true;
  }

  /** Called only after a real station action or placement. Repeated requests cannot duplicate mass or portions. */
  complete(id: BroccoliJob) {
    const job = jobs.get(id)!;
    if (!this.ready(id) || (job.from !== job.to && !this.picked.has(id))) return false;
    if (id === "broccoli-stock") this.stage = "steaming";
    if (id === "lemon-wash") this.rindKg = lemonBroccoliRecipe.wholeLemonKg - juiceKg;
    if (id === "broccoli-finish") {
      // USDA's 92 g per cooked ½ cup estimates the drip loss. Steam condensate drains with that liquid.
      this.drainedKg = broccoliKg - lemonBroccoliRecipe.cookedBroccoliKg + this.condensateKg;
      this.panKg = lemonBroccoliRecipe.cookedBroccoliKg + juiceKg + margarineKg;
      const hotCapacity = lemonBroccoliRecipe.cookedBroccoliKg * warmCp;
      this.dressedC = (hotCapacity*this.temperatureC + this.dressingCapacity*dressingC)/this.dressedCapacity;
      this.stage = "dressed";
    }
    if (id === "broccoli-hold") this.stage = "holding";
    if (id === "broccoli-pass") this.stage = "pass";
    if (id === "broccoli-serve") {
      for (let bowls = 5; bowls > 0; bowls--) {
        const kg = this.panKg/bowls;
        this.dishes.push({portions:5, cups:5*lemonBroccoliRecipe.cupsPerPortion, kg});
        this.panKg -= kg;
      }
      this.stage = "served";
    }
    this.completed.add(id);
    return true;
  }

  /** Steamer temperature comes from the real pressure-dependent FrankenSim lab measurement. */
  advance(dt: number, equipment: {steamOn?: boolean; holdingOn?: boolean} = {}) {
    if (!Number.isFinite(dt) || dt < 0 || dt > 60) throw new RangeError("Side clock requires 0–60 finite seconds");
    if (dt === 0 || this.stage === "freezer" || this.finished) return;
    // Integrate the fusion transition and continuous probe dwell at subsecond resolution.
    for (let remaining = dt; remaining > 0;) {
      const seconds = Math.min(0.5, remaining);
      remaining -= seconds;
      const before = this.temperatureC;
      if (this.stage === "loading" || this.stage === "steaming") {
        const steam = this.stage === "steaming" && equipment.steamOn !== false;
        const sourceC = steam ? this.lab.boilingC : ambientC;
        const conductance = steam ? steamConductance : 3.5;
        const capacity = broccoliKg * (this.enthalpyJ < 0 ? coldCp : warmCp);
        const heatJ = this.iceFraction > 0 && this.iceFraction < 1 ?
          conductance * (sourceC - before) * seconds :
          capacity * (sourceC - before) * -Math.expm1(-conductance * seconds / capacity);
        this.enthalpyJ += heatJ;
        if (steam) {
          this.steamSeconds += seconds;
          this.steamHeatJ += heatJ;
          const after = this.temperatureC;
          if (before >= textureC && after >= textureC) this.tenderSeconds += seconds;
          else if (after > textureC && after > before) this.tenderSeconds += seconds*(after-textureC)/(after-before);
          else this.tenderSeconds = 0;
        } else {
          this.ambientHeatJ += heatJ;
          this.tenderSeconds = 0;
        }
      } else {
        const held = this.stage === "holding" && equipment.holdingOn !== false;
        // Covered pan at a 65 °C holding setpoint, or exchanging sensible heat with room air in transit.
        const targetC = held ? 65 : ambientC;
        this.dressedC += (targetC - before) * -Math.expm1(-(held ? 18 : 5) * seconds/this.dressedCapacity);
        if (this.dressedC < lemonBroccoliRecipe.hotHoldC) this.hotHoldBreached = true;
        if (this.stage === "holding" && this.dressedC >= lemonBroccoliRecipe.hotHoldC) this.hotHoldSeconds += seconds;
      }
    }
  }
}
