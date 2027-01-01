import { type KitchenMeasurements, Stockpot } from "./meal_thermal";
import { FamilyBowl, familyBowl, type FamilyBowlSpec, hotHoldC, PortionDraw, type PortionTemperature } from "./family_bowl";
import type { KitchenAppliances } from "./appliances";
import type { PotFillReading } from "./meal_pot_filler";
import type { ServingLadleReading } from "./serving_ladle";
import type { ServingPastaReading } from "./serving_pasta";
import {
  type BroccoliCargo,
  isBroccoliJob,
  lemonBroccoliDocks,
  lemonBroccoliJobs,
  LemonBroccoliSide,
  servingShelf,
} from "./meal_side";

/** USDA CACFP adult minestrone, 25-serving batch. Keep the pasta separate through hot holding. */
export const minestroneSource =
  "https://fns-prod.azureedge.us/sites/default/files/resource-files/Minestrone%20Soup%20As%20Vegetable%2025%20Servings.pdf";
const ounceKg = 0.028349523125;
export const adultSoupPortionKg = 8.5 * ounceKg;
const cupKgWater = 0.2365882365;
export const minestroneIngredients = {
  onionKg: 4.5 * ounceKg,
  carrotKg: 11 * ounceKg,
  cabbageKg: 3 * ounceKg,
  celeryKg: 4 * ounceKg,
  spinachKg: 4 * ounceKg,
  zucchiniKg: 4 * ounceKg,
  tomatoPasteKg: 8 * ounceKg,
  beansDrainedKg: 34.25 * ounceKg,
  macaroniDryKg: 25 * ounceKg,
  pastaWaterKg: 24 * cupKgWater,
  firstWaterKg: 0.5 * cupKgWater,
  brothWaterKg: 13 * cupKgWater,
  // Measured recipe volumes converted to approximate masses for the bulk heat balance.
  beefBaseAndSeasoningKg: 0.088,
  oilKg: 0.054,
} as const;
const ingredients = minestroneIngredients;
const produceKg = ingredients.onionKg + ingredients.carrotKg + ingredients.cabbageKg +
  ingredients.celeryKg + ingredients.spinachKg + ingredients.zucchiniKg;
export interface SoupIngredientMass {
  waterKg: number;
  pasteKg: number;
  seasoningKg: number;
  beansKg: number;
}
export interface SoupLadleMass {
  /** Occupancy from the collision-accepted kettle pose during the two-handle pour. */
  kettleOnRing?: boolean;
  scoopedKg: number;
  returnedKg: number;
  depositedKg: number;
  spilledKg: number;
  remainingKg: number;
  probeC: number | null;
  complete: boolean;
  /** Direct flow from the tilted kettle, included in the corresponding gross counters above. */
  tippedKg?: number;
  tippedDepositedKg?: number;
  tippedSpilledKg?: number;
  tippedAirborneKg?: number;
}
export interface PastaDrainMass {
  sourceWaterKg: number;
  retainedWaterKg: number;
  freeWaterInBasketKg: number;
  drainedWaterKg: number;
  runoffKg: number;
  airborneWaterKg?: number;
  waterSpilledKg?: number;
  basketFoodKg: number;
  pastaInPanKg: number;
  oilInPanKg: number;
  pastaSpilledKg: number;
  oilSpilledKg: number;
  spilledKg: number;
  complete: boolean;
}
const soupDose = {
  waterKg: ingredients.brothWaterKg,
  pasteKg: ingredients.tomatoPasteKg,
  seasoningKg: ingredients.beefBaseAndSeasoningKg,
  beansKg: ingredients.beansDrainedKg,
};
const soupFields = ["waterKg", "pasteKg", "seasoningKg", "beansKg"] as const;

export type Station =
  | "cooler"
  | "pantry"
  | "sink"
  | "dish-return"
  | "board"
  | "soup"
  | "pasta"
  | "pass"
  | keyof typeof lemonBroccoliDocks;
export type MealMenu = "minestrone" | "soup-and-broccoli";
export const mealCrews = {
  hybrid: {cooks: 2, fleet: "all"},
  "optimus-dog": {cooks: 2, fleet: "pair"},
  human: {cooks: 2, fleet: "none"},
  "one-cook": {cooks: 1, fleet: "none"},
  "one-cook-g1": {cooks: 1, fleet: "valves"},
  "one-cook-mobile": {cooks: 1, fleet: "mobile"},
  "one-cook-supply": {cooks: 1, fleet: "pair"},
  "one-cook-supply-g1": {cooks: 1, fleet: "all"},
  "one-cook-dog": {cooks: 1, fleet: "dog"},
  "prep-relief": {cooks: 2, fleet: "none"},
  "prep-relief-supply": {cooks: 2, fleet: "pair"},
} as const;
export type MealCrew = keyof typeof mealCrews;
export function hasPrepHandoff(mode: MealCrew) {
  return mode === "prep-relief" || mode === "prep-relief-supply";
}
export function isSupplyCrew(mode: MealCrew): boolean {
  return mode === "one-cook-supply" || mode === "one-cook-supply-g1" || mode === "one-cook-dog" || mode === "prep-relief-supply";
}
export function isMealCrew(value: unknown): value is MealCrew {
  return typeof value === "string" && Object.hasOwn(mealCrews, value);
}
export function mealCrew(value: string | null): MealCrew {
  return isMealCrew(value) ? value : "hybrid";
}
type CabinetHeat = { steamOn: boolean; holdingOn: boolean };
export type MealStart = "storage" | "pass";
export type MealRole = "cook" | "humanoid" | "arm-dog" | "mobile-arm";
export type FloorPoint = [number, number];
export interface MealWorker {
  id: string;
  role: MealRole;
  /** Physical end effector of the installed body. Legacy crew records omit this field. */
  tool?: import("./work_grip").WorkToolKind | "button-pad" | null;
  archetype?: string;
  /** A worker retracting a hand from the last task still occupies its station. */
  available?: boolean;
  /** The cook is making room for a neighbour who is carrying a meal lot. */
  clearingLoadedCarrier?: boolean;
  position: FloorPoint;
  /** Live workcells require the accepted hand to reach the object or workstation. */
  handReady?: (assignment: MealAssignment) => boolean;
  /** Delivery whose held vessel has measured upward support at its assigned seat. */
  supportedDelivery?: JobId;
  atDock?: (assignment: MealAssignment) => boolean;
}
export interface MealDock {
  approach: FloorPoint;
  work: [number, number, number];
  yaw: number;
  fixture: string;
  supportingFixture?: string;
}
export type MealStations = Record<Station, MealDock>;
export interface FixtureRow {
  fixture_id: string;
  pose: { x_m: number; y_m: number; z_m: number; yaw_rad: number };
  sockets: { socket_id: string; kind: string; local_pos_m: number[] }[];
}

/** Transform the actual 3200 ft² commissary's authored contact sockets into Blender-world metres. */
export function mealStations(fixtures: FixtureRow[]): MealStations {
  function fixture(id: string) {
    const result = fixtures.find((f) => f.fixture_id === id);
    if (!result) throw new Error("Meal station fixture missing: " + id);
    return result;
  }
  function socket(f: FixtureRow, name: string): [number, number, number] {
    const socket = f.sockets.find((s) => s.socket_id === name);
    if (!socket) throw new Error("Meal station socket missing: " + f.fixture_id + "/" + name);
    const [x, y, z] = socket.local_pos_m as [number, number, number];
    const pose = f.pose, c = Math.cos(pose.yaw_rad), s = Math.sin(pose.yaw_rad);
    return [pose.x_m + x * c - y * s, pose.y_m + x * s + y * c, pose.z_m + z];
  }
  function dock(id: string, interaction: string, supportingId = id): MealDock {
    const item = fixture(id), support = fixture(supportingId);
    const work = socket(item, interaction), stance = socket(support, "stance_front");
    const normal: FloorPoint = [-Math.sin(support.pose.yaw_rad), Math.cos(support.pose.yaw_rad)];
    const lateral: FloorPoint = [normal[1], -normal[0]];
    if (id.startsWith("walkin-")) {
      // Put the receiving shelf behind the closed leaf, aligned to the clear doorway.
      const offset = (stance[0] - work[0]) * lateral[0] + (stance[1] - work[1]) * lateral[1] + 0.14;
      work[0] += offset * lateral[0] + 0.34 * normal[0];
      work[1] += offset * lateral[1] + 0.34 * normal[1];
      work[2] -= 0.06;
    }
    if (id === "veg-sink-prep-1") {
      // FrankenSim's grip_R is on the faucet. The 48-inch sink's right drainboard
      // spans x=0.64…1.219 m at counter height; set down the tray on that steel.
      work[0] += 0.58 * lateral[0] - 0.13 * normal[0];
      work[1] += 0.58 * lateral[1] - 0.13 * normal[1];
      work[2] -= 0.14;
    }
    if (id === "preptable-prep-4") {
      // The left end holds the original prep equipment. Fit the heated pass between
      // the end of that board and the table edge, clear of the surveyed weighing scales.
      work[0] += 0.520 * lateral[0];
      work[1] += 0.520 * lateral[1];
    }
    const offset = (work[0] - stance[0]) * lateral[0] + (work[1] - stance[1]) * lateral[1];
    stance[0] += offset * lateral[0];
    stance[1] += offset * lateral[1];
    const approach: FloorPoint = [stance[0], stance[1]];
    return { approach, work, fixture: id, supportingFixture: supportingId, yaw: Math.atan2(normal[1], normal[0]) };
  }
  return {
    cooler: dock("walkin-cooler-14x16", "handle_pull"),
    pantry: dock("shelving-pack-1", "pan_seat_mid"),
    sink: dock("veg-sink-prep-1", "grip_R"),
    "dish-return": dock("dish-soiled-table", "pan_seat_center"),
    board: dock("board-prep-1", "pan_seat_board", "preptable-prep-3"),
    soup: dock("range-6b-1", "pan_seat_front_center"),
    pasta: dock("range-6b-2", "pan_seat_front_center"),
    pass: dock("preptable-prep-4", "pan_seat_center"),
    freezer: dock(lemonBroccoliDocks.freezer.fixture, lemonBroccoliDocks.freezer.interaction),
    combi: dock(lemonBroccoliDocks.combi.fixture, lemonBroccoliDocks.combi.interaction),
    warmer: dock(lemonBroccoliDocks.warmer.fixture, lemonBroccoliDocks.warmer.interaction),
  };
}

type Cargo = "produce" | "base" | "beans" | "dry-pasta" | "soup-pan" | "pasta-pan" | BroccoliCargo;
type JobId = typeof soupJobs[number]["id"] | typeof lemonBroccoliJobs[number]["id"];
interface JobSpec {
  id: string;
  label: string;
  from: Station;
  to: Station;
  role: "carry" | "prep" | "chef";
  seconds: number;
  cargo?: Cargo;
  after: readonly string[];
}
// Labour times are scenario assumptions in active seconds. The simmer durations come from USDA.
/** Jobs whose measured progress runs only while a physical flow does (the pot filler's): not scaled as labour. */
const METERED_JOBS: ReadonlySet<string> = new Set(["water"]);
const soupJobs = [
  {
    id: "board-setup",
    label: "Wash the board and set out the chef’s knife",
    from: "board",
    to: "board",
    role: "chef",
    seconds: 22,
    after: [],
  },
  {
    id: "produce",
    label: "Collect chilled vegetables",
    from: "cooler",
    to: "sink",
    role: "carry",
    seconds: 8,
    cargo: "produce",
    after: [],
  },
  {
    id: "base",
    label: "Stage tomato, stock base and seasoning",
    from: "pantry",
    to: "soup",
    role: "carry",
    seconds: 8,
    cargo: "base",
    after: [],
  },
  {
    id: "dry",
    label: "Stage whole-grain macaroni and oil",
    from: "pantry",
    to: "pasta",
    role: "carry",
    seconds: 8,
    cargo: "dry-pasta",
    after: [],
  },
  {
    id: "water",
    label: "Fill pasta pot and light burner",
    from: "pasta",
    to: "pasta",
    role: "chef",
    seconds: 28,
    after: [],
  },
  {
    id: "wash",
    label: "Wash and drain the produce",
    from: "sink",
    to: "sink",
    role: "prep",
    seconds: 90,
    after: ["produce"],
  },
  {
    id: "board",
    label: "Carry washed produce to the board",
    from: "sink",
    to: "board",
    role: "carry",
    seconds: 6,
    cargo: "produce",
    after: ["wash"],
  },
  {
    id: "knife",
    label: "Trim, dice and chop the vegetables",
    from: "board",
    to: "board",
    role: "chef",
    seconds: 220,
    after: ["board", "board-setup"],
  },
  {
    id: "soup-water",
    label: "Meter half a cup of water into the soup kettle",
    from: "soup",
    to: "soup",
    role: "chef",
    seconds: 4,
    after: ["board"],
  },
  {
    id: "load-veg",
    label: "Bring the cut vegetables to the soup pot",
    from: "board",
    to: "soup",
    role: "prep",
    seconds: 16,
    cargo: "produce",
    after: ["knife", "soup-water"],
  },
  {
    id: "return-veg-tray",
    label: "Take the empty vegetable tray to the soiled-dish table",
    from: "soup",
    to: "dish-return",
    role: "chef",
    seconds: 8,
    cargo: "produce",
    after: ["load-veg"],
  },
  {
    id: "beans",
    label: "Drain and stage great northern beans",
    from: "pantry",
    to: "soup",
    role: "prep",
    seconds: 28,
    cargo: "beans",
    after: ["base"],
  },
  {
    id: "pasta-in",
    label: "Stir macaroni into boiling water",
    from: "pasta",
    to: "pasta",
    role: "chef",
    seconds: 20,
    after: ["dry", "water"],
  },
  {
    id: "drain",
    label: "Lift basket, drain and toss pasta with oil",
    from: "pasta",
    to: "pasta",
    role: "chef",
    seconds: 28,
    after: ["pasta-in"],
  },
  {
    id: "broth",
    label: "Add broth, tomato paste and seasoning",
    from: "soup",
    to: "soup",
    role: "chef",
    seconds: 28,
    after: ["return-veg-tray", "base"],
  },
  {
    id: "beans-in",
    label: "Fold beans into the simmering soup",
    from: "soup",
    to: "soup",
    role: "chef",
    seconds: 20,
    after: ["broth", "beans"],
  },
  {
    id: "probe",
    label: "Probe soup before hot service",
    from: "soup",
    to: "soup",
    role: "chef",
    seconds: 15,
    after: ["beans-in"],
  },
  {
    id: "pasta-pass",
    label: "Carry covered pasta pan to service",
    from: "pasta",
    to: "pass",
    role: "prep",
    seconds: 14,
    cargo: "pasta-pan",
    after: ["drain"],
  },
  {
    id: "soup-pass",
    label: "Carry covered soup pan to service",
    from: "soup",
    to: "pass",
    role: "chef",
    seconds: 18,
    cargo: "soup-pan",
    after: ["probe"],
  },
  {
    id: "serve",
    label: "Ladle soup and pasta into five shared dishes",
    from: "pass",
    to: "pass",
    role: "chef",
    seconds: 85,
    after: ["pasta-pass", "soup-pass"],
  },
] as const satisfies readonly JobSpec[];

export type MealAction = "walk" | "carry" | "prep" | "idle";
export interface MealAssignment {
  id: JobId;
  worker: string;
  phase: "collect" | "deliver";
  progress: number;
  station: Station;
}
export interface MealLot {
  at: Station | "in-pot" | "served";
  holder: string | null;
  kg: number;
}
export interface ServedDish {
  soupKg: number;
  pastaKg: number;
}
export class KitchenMealService {
  appliances?: KitchenAppliances;
  readonly soupKettle: Stockpot;
  readonly soupLadle: Stockpot;
  readonly soupInFlight: Stockpot;
  readonly soupHotel: Stockpot;
  readonly servingLadle: Stockpot;
  readonly servingStream: Stockpot;
  /** The food each family bowl received, kept at the temperature it left the holding pan (no tare). */
  readonly familySoup: Stockpot[];
  readonly pastaInLadle: Stockpot;
  readonly pastaInFlight: Stockpot;
  readonly familyPasta: Stockpot[];
  /** The five unheated porcelain dishes that food lands in, as thermal bodies. */
  readonly familyBowls: FamilyBowl[];
  /** Each credited portion: its holding-pan temperature, the dish right after it landed, and after the declared delay. */
  readonly portionTemperatures: PortionTemperature[] = [];
  /** The hotel temperature of the measured share now being served, booked at each withdrawal. */
  private readonly soupDraw = new PortionDraw();
  private readonly pastaDraw = new PortionDraw();
  private servingPastaKg = 0;
  private servingPastaGuestLandedKg = 0;
  private pastaReading?: ServingPastaReading;
  servingPastaSpilledHeatJ = 0;
  servingSpilledHeatJ = 0;
  private servingSoupKg = 0;
  private servingGuestLandedKg = 0;
  soupHeldAtPass = false;
  private servingReading?: ServingLadleReading;
  private ladled: SoupLadleMass | undefined;
  spilledSoupHeatJ = 0;
  carriedSoupSpilledKg = 0;
  get soupProbeC() {
    return this.ladled?.probeC ?? null;
  }
  spillCarriedSoup(worker: string, kg: number) {
    const lot = this.lots["soup-pan"], job = this.assignments.get(worker);
    if (lot.holder !== worker || job?.id !== "soup-pass" || job.phase !== "deliver" ||
      !Number.isFinite(kg) || kg <= 0 || kg > this.soupHotel.contentsKg + 1e-10) return;
    const before = this.soupHotel.contentsKg;
    this.spilledSoupHeatJ += this.soupHotel.transferMixedKg(null, kg);
    this.carriedSoupSpilledKg += before - this.soupHotel.contentsKg;
    lot.kg = this.soupHotel.contentsKg;
  }
  get soup() {
    return this.startAt === "pass" || this.ladled && this.completed.has("probe")
      ? this.soupHotel
      : this.soupKettle;
  }
  readonly pastaKettle: Stockpot;
  readonly pastaBasket: Stockpot;
  readonly pastaDrainStream: Stockpot;
  spilledDrainHeatJ = 0;
  readonly pastaHotel: Stockpot;
  private drained: PastaDrainMass | undefined;
  get pasta() {
    return this.startAt === "pass" || this.drained && this.completed.has("drain")
      ? this.pastaHotel
      : this.pastaKettle;
  }
  get heatJ() {
    return this.soupKettle.suppliedJ + this.soupHotel.suppliedJ + this.pastaKettle.suppliedJ +
      this.pastaHotel.suppliedJ;
  }
  readonly completed = new Set<JobId>();
  readonly assignments = new Map<string, MealAssignment>();
  readonly history: { id: JobId; worker: string; atS: number }[] = [];
  private waitingSince = new Map<JobId, number>();
  private interrupted = new Map<JobId, number>();
  private blockedCarriers = new Map<JobId, Set<string>>();
  readonly pickupHandoffs: { job: JobId; worker: string; fixture: string; atS: number }[] = [];
  /** Workers that are down: they get no job until they stand again. */
  readonly down = new Set<string>();
  /** Workers that cannot go on with their job because of what lies on the floor, and what that is. */
  readonly blockedBy = new Map<string, string>();
  /** Jobs the crew took over from a worker that was down, and the food that went to the floor with it. */
  readonly takeovers: { job: JobId; worker: string; atS: number; lost?: Cargo; lostKg: number }[] = [];
  /** Trays of raw vegetables behind the first one on the cooler's gravity-flow shelf. */
  spareProduceTrays: number;
  readonly lots: Record<Cargo, MealLot>;
  readonly dishes: ServedDish[] = [];
  private portionCount = { soup: 0, pasta: 0 };
  readonly side: LemonBroccoliSide;
  readonly cutting: ReturnType<KitchenMeasurements["createCarrotCutting"]>;
  private jobs: readonly JobSpec[];
  elapsedS = 0;
  // Worker-seconds on assigned jobs, including travel and blocked time.
  humanWorkS = 0;
  robotWorkS = 0;
  // Worker-seconds staffed throughout the shift, including unassigned time.
  humanOnShiftS = 0;
  robotOnShiftS = 0;
  prepClockOut?: { atS: number; position: FloorPoint };
  get prepHandoffDue() {
    return hasPrepHandoff(this.mode) && this.startAt === "storage" && !this.prepClockOut &&
      this.completed.has("return-veg-tray");
  }
  soupDwellS = 0;
  fillingWater = false;
  pastaFill?: PotFillReading;
  washingProduce = false;
  rinseValveOpen = false;
  rinseFlowFraction = 0;
  pastaDwellS = 0;
  pastaHotSeconds = 0;
  drainedKg = 0;
  readonly vegetableLoadKg = produceKg;
  readonly dryMacaroniKg = ingredients.macaroniDryKg;
  macaroniInPotKg = 0;
  spilledMacaroniKg = 0;
  vegetablesInSoupKg = 0;
  spilledVegetablesKg = 0;
  readonly firstWater = { receivedKg: 0, spilledKg: 0, complete: false };
  readonly soupReceived: SoupIngredientMass = { waterKg: 0, pasteKg: 0, seasoningKg: 0, beansKg: 0 };
  readonly soupSpilled: SoupIngredientMass = { waterKg: 0, pasteKg: 0, seasoningKg: 0, beansKg: 0 };
  constructor(
    readonly stations: MealStations,
    readonly lab: KitchenMeasurements,
    readonly mode: MealCrew,
    readonly menu: MealMenu = "minestrone",
    readonly startAt: MealStart = "storage",
    /** The family bowls: the rendered porcelain dish at room temperature unless a pre-warm is declared. */
    readonly bowlSpec: FamilyBowlSpec = familyBowl(),
  ) {
    this.spareProduceTrays = startAt === "pass" ? 0 : 1;
    this.side = new LemonBroccoliSide(lab);
    this.cutting = lab.createCarrotCutting();
    this.jobs = menu === "soup-and-broccoli" ? [...soupJobs, ...lemonBroccoliJobs] : soupJobs;
    this.soupKettle = new Stockpot(lab, 2.2, "20qt");
    this.soupLadle = new Stockpot(lab, 0.18);
    this.soupInFlight = new Stockpot(lab, 0);
    this.soupHotel = new Stockpot(lab, 0.65);
    // These three inventories track the sensible heat of the transported food.
    this.servingLadle = new Stockpot(lab, 0);
    this.servingStream = new Stockpot(lab, 0);
    this.familySoup = Array.from({ length: 5 }, () => new Stockpot(lab, 0));
    this.pastaInLadle = new Stockpot(lab, 0);
    this.pastaInFlight = new Stockpot(lab, 0);
    this.familyPasta = Array.from({length: 5}, () => new Stockpot(lab, 0));
    this.familyBowls = Array.from({ length: 5 }, () => new FamilyBowl(bowlSpec));
    this.pastaKettle = new Stockpot(lab, 1.2, "8qt");
    this.pastaBasket = new Stockpot(lab, 0.34);
    this.pastaDrainStream = new Stockpot(lab, 0);
    this.pastaHotel = new Stockpot(lab, 0.65);
    function lot(at: MealLot["at"], kg: number): MealLot {
      return { at, kg, holder: null };
    }
    this.lots = {
      produce: lot("cooler", produceKg),
      base: lot("pantry", ingredients.tomatoPasteKg + ingredients.beefBaseAndSeasoningKg),
      beans: lot("pantry", ingredients.beansDrainedKg),
      "dry-pasta": lot("pantry", ingredients.macaroniDryKg + ingredients.oilKg),
      "soup-pan": lot("soup", 0),
      "pasta-pan": lot("pasta", 0),
      "broccoli-stock": lot(
        "freezer",
        menu === "soup-and-broccoli" ? this.side.cargoKg("broccoli-stock") : 0,
      ),
      "side-lemons": lot("cooler", menu === "soup-and-broccoli" ? this.side.cargoKg("side-lemons") : 0),
      "side-dressing": lot("sink", 0),
      "side-pan": lot("combi", 0),
    };
    if (startAt === "pass") {
      // Opening stock for a serving shift. No preparation time, heat input or
      // staffing is charged to this clock. The full shift starts with raw lots.
      const temp = servingShelf.setpointC;
      this.soup.temperatureC = temp;
      this.pasta.temperatureC = temp;
      this.soup.add(
        produceKg + this.lots.base.kg + this.lots.beans.kg,
        ingredients.firstWaterKg + ingredients.brothWaterKg,
        temp,
      );
      this.pasta.add(ingredients.macaroniDryKg + ingredients.oilKg, ingredients.pastaWaterKg, temp);
      this.pasta.drainPasta(ingredients.macaroniDryKg);
      for (
        const id of [
          "produce",
          "base",
          "beans",
          "dry-pasta",
          "broccoli-stock",
          "side-lemons",
          "side-dressing",
        ] as const
      ) {
        this.lots[id] = lot("in-pot", 0);
      }
      this.lots["soup-pan"] = lot("pass", this.soup.contentsKg);
      this.lots.produce = lot("dish-return", 0);
      this.lots["pasta-pan"] = lot("pass", this.pasta.contentsKg);
      if (menu === "soup-and-broccoli") {
        this.side.stockPreparedPan(temp);
        this.lots["side-pan"] = lot("pass", this.side.panKg);
      }
      // Satisfy the dispatch prerequisites. History contains only observed work
      // after opening, so a stocked pass cannot earn a full-shift comparison.
      for (const job of this.jobs) {
        if (job.id !== "serve" && job.id !== "broccoli-serve") this.completed.add(job.id as JobId);
      }
    }
  }
  private spec(id: JobId): JobSpec {
    return this.jobs.find((j) => j.id === id)!;
  }
  /**
   * Scale the scenario labour seconds before the shift starts: every job's by `multiplier`, and each job named in
   * `perJob` by its own multiple as well (`shift_factors.ts`, the headless runner's `--factors`). 1 leaves them as
   * written; the page never calls this. The pasta kettle's fill is not labour: measured, its progress runs only
   * while the filler's flow does, so its seconds stay as written (scaled past the fill's own duration, it never
   * ended).
   */
  scaleLabour(multiplier: number, perJob: Readonly<Record<string, number>> = {}) {
    if (this.elapsedS > 0 || this.history.length) throw new Error("Scale labour before the shift starts");
    for (const [id, m] of [["all", multiplier], ...Object.entries(perJob)] as const) {
      if (!(m > 0 && Number.isFinite(m))) throw new RangeError(`labour multiple for ${id} must be positive, not ${m}`);
    }
    for (const id of Object.keys(perJob)) {
      if (!this.jobs.some((j) => j.id === id)) throw new Error(`no job ${id} on this menu`);
      if (METERED_JOBS.has(id)) throw new Error(`job ${id} is metered by its flow, not labour`);
    }
    if (multiplier === 1 && Object.values(perJob).every((m) => m === 1)) return;
    this.jobs = this.jobs.map((j) => METERED_JOBS.has(j.id) ? j : { ...j, seconds: j.seconds * multiplier * (perJob[j.id] ?? 1) });
  }
  label(id: JobId) {
    return this.spec(id).label;
  }
  /** A job's labour seconds as this shift runs it (scaled by `scaleLabour`). */
  jobSeconds(id: JobId) {
    return this.spec(id).seconds;
  }
  cargo(id: JobId) {
    return this.spec(id).cargo;
  }
  remainingWorkS(a: MealAssignment) {
    const job = this.spec(a.id);
    return Math.max(0, job.seconds / (job.from === job.to ? 1 : 2) - a.progress);
  }
  get jobCount() {
    return this.startAt === "pass" ? (this.menu === "minestrone" ? 1 : 2) : this.jobs.length;
  }
  get finished() {
    return this.completed.has("serve") && (this.menu === "minestrone" || this.side.finished);
  }
  portionsServed(component: "soup" | "pasta" | "broccoli") {
    return component === "broccoli"
      ? this.side.dishes.reduce((n, d) => n + d.portions, 0)
      : this.portionCount[component];
  }
  /** Credited portions whose dish was below `limitC` right after the portion landed. */
  portionsLandedBelow(limitC = hotHoldC) {
    return this.portionTemperatures.filter((p) => p.landingC < limitC).length;
  }
  /** Move `kg` of food into family bowl `i`. Its porcelain shares the heat of the food as it left its source (a
   * holding pan, the ladle or the stream: none of them is a range kettle, so its temperature is read before the move). */
  private land(from: Stockpot, to: Stockpot, kg: number, i: number) {
    const foodKg = to.foodKg, waterKg = to.waterKg, temperatureC = from.temperatureC;
    from.transferMixedKg(to, kg);
    this.familyBowls[i]!.receive(to.foodKg - foodKg, to.waterKg - waterKg, temperatureC);
  }
  /** Withdraw `kg` from a holding pan into a carrier, booking the temperature it left the pan at on the guest's share. */
  private draw(pan: Stockpot, carrier: Stockpot, kg: number, share: PortionDraw) {
    const foodKg = carrier.foodKg, waterKg = carrier.waterKg, joules = pan.transferMixedKg(carrier, kg);
    share.book(carrier.foodKg - foodKg, carrier.waterKg - waterKg, joules);
  }
  /** The recipe's control point is the holding pan ("Hold for hot service at 140 °F or higher"). The dish is reported. */
  private recordPortion(component: "soup" | "pasta", ordinal: number, bowl: number, drawnC: number) {
    const dish = this.familyBowls[bowl]!;
    this.portionTemperatures.push({
      component, ordinal, bowl, atS: this.elapsedS, drawnC, landingC: dish.temperatureC,
      afterDelayC: dish.after(dish.spec.delayS),
    });
  }
  /** Allocate the measured hot batch to 25 covers in five shared bowls. */
  servingTargetKg(component: "soup", ordinal: number) {
    if (component !== "soup" || !Number.isInteger(ordinal) || ordinal < 0 || ordinal >= 25) return 0;
    const lot = this.lots["soup-pan"];
    if (!this.servingSoupKg && lot.at === "pass" && !lot.holder) this.servingSoupKg = this.soup.contentsKg;
    return this.servingSoupKg / 25;
  }
  get soupAtPass() {
    const kgPerGuest = this.servingTargetKg("soup", 0);
    return {
      kgPerGuest,
      adultPortionsByWeight: Math.floor(this.servingSoupKg / adultSoupPortionKg),
      heldKg: this.servingLadle.contentsKg,
      airborneKg: this.servingStream.contentsKg,
      tippedKg: this.servingReading?.tippedKg ?? 0,
      landedKg: this.servingReading?.landedKg ?? 0,
      spilledKg: this.servingReading?.spilledKg ?? 0,
      returnedKg: this.servingReading?.returnedKg ?? 0,
    };
  }
  /** Reconcile accepted scoop, flight and catch measurements before crediting a guest's share. */
  receiveServingLadle(worker: string, reading: ServingLadleReading): boolean {
    const { ordinal, settledKgByBowl: bowls } = reading, job = this.assignments.get(worker);
    if (job?.id !== "serve" || job.station !== "pass" || reading.component !== "soup" ||
      !Number.isInteger(ordinal) || ordinal < 0 || ordinal >= 25 || bowls.length !== this.familySoup.length ||
      ![reading.withdrawnKg, reading.tippedKg ?? 0, reading.returnedKg, reading.landedKg, reading.spilledKg,
        reading.heldKg, reading.airborneKg, ...bowls].every(kg => Number.isFinite(kg) && kg >= 0)) return false;
    const previous = this.servingReading;
    const taken = reading.withdrawnKg - (previous?.withdrawnKg ?? 0);
    const tipped = (reading.tippedKg ?? 0) - (previous?.tippedKg ?? 0);
    const back = reading.returnedKg - (previous?.returnedKg ?? 0);
    const spilled = reading.spilledKg - (previous?.spilledKg ?? 0);
    const landed = reading.landedKg - (previous?.landedKg ?? 0);
    const caught = bowls.map((kg, i) => kg - (previous?.settledKgByBowl[i] ?? 0));
    const launched = reading.airborneKg - (previous?.airborneKg ?? 0) + back + spilled + landed;
    const epsilon = 1e-8;
    if ([taken, tipped, back, spilled, landed, ...caught].some(kg => kg < 0) || launched < tipped - epsilon ||
      tipped > taken + epsilon ||
      taken > this.soup.contentsKg + epsilon ||
      Math.abs(caught.reduce((sum, kg) => sum + kg, 0) - landed) > epsilon ||
      Math.abs(this.servingLadle.contentsKg + taken - launched - reading.heldKg) > epsilon ||
      Math.abs(reading.withdrawnKg - reading.returnedKg - reading.landedKg - reading.spilledKg -
        reading.airborneKg - reading.heldKg) > epsilon) return false;
    if (ordinal !== this.portionCount.soup) {
      return ordinal === previous?.ordinal && !taken && !back && !spilled && !landed && Math.abs(launched) <= epsilon;
    }
    const lot = this.lots["soup-pan"], target = this.servingTargetKg("soup", ordinal);
    if (lot.at !== "pass" || lot.holder || target <= 0 || taken - tipped > epsilon && this.soup.temperatureC < 60) return false;
    this.draw(this.soup, this.servingStream, tipped, this.soupDraw);
    this.draw(this.soup, this.servingLadle, Math.max(0, taken - tipped), this.soupDraw);
    this.servingLadle.transferMixedKg(this.servingStream, Math.max(0, launched - tipped));
    this.servingStream.transferMixedKg(this.soup, back);
    this.servingSpilledHeatJ += this.servingStream.transferMixedKg(null, spilled);
    for (const [i, kg] of caught.entries()) {
      if (!kg) continue;
      this.land(this.servingStream, this.familySoup[i]!, kg, i);
      const dish = this.dishes[i] ??= { soupKg: 0, pastaKg: 0 };
      dish.soupKg = this.familySoup[i]!.contentsKg;
    }
    lot.kg = this.soup.contentsKg;
    this.servingReading = { ...reading, settledKgByBowl: [...bowls] };
    const bowl = Math.floor(ordinal / 5);
    this.servingGuestLandedKg += caught[bowl]!;
    // The gate is this share's own temperature as it left the hotel, not the dish's and not the bowl's earlier food.
    const drawnC = this.soupDraw.temperatureC;
    if ((reading.heldKg <= epsilon && reading.airborneKg <= epsilon || ordinal < 24 && (reading.tippedKg ?? 0) > 0 && caught[bowl]! > 0) &&
      this.familySoup[bowl]!.contentsKg + epsilon >= (1 + ordinal % 5) * target && drawnC >= hotHoldC &&
      this.servingGuestLandedKg > 0) {
      this.recordPortion("soup", ordinal, bowl, drawnC);
      this.soupDraw.close();
      this.portionCount.soup++;
      this.servingGuestLandedKg = 0;
    }
    return true;
  }
  get pastaAtPass() {
    return this.pastaReading;
  }
  pastaScoopKg(ordinal: number) {
    const lot = this.lots["pasta-pan"];
    if (ordinal !== this.portionCount.pasta || ordinal >= 25 || lot.at !== "pass" || lot.holder || this.pasta.temperatureC < 60) return 0;
    if (!this.servingPastaKg) this.servingPastaKg = this.pasta.contentsKg + this.familyPasta.reduce((sum, dish) => sum + dish.contentsKg, 0);
    const bowl = Math.floor(ordinal / 5);
    return Math.max(0, Math.min(this.pasta.contentsKg,
      (ordinal % 5 + 1) * this.servingPastaKg / 25 - this.familyPasta[bowl]!.contentsKg));
  }
  get initialPastaAtPassKg() { return this.servingPastaKg; }

  /** Reconcile cumulative, funded cooked-elbow movements, including any coating oil and retained water. */
  receiveServingPasta(worker: string, r: ServingPastaReading) {
    const job = this.assignments.get(worker), prev = this.pastaReading, bowls = r.settledKgByBowl;
    if (job?.id !== "serve" || job.station !== "pass" || !Number.isInteger(r.ordinal) || r.ordinal < 0 || r.ordinal >= 25 ||
      bowls.length !== this.familyPasta.length || ![r.withdrawnKg, r.heldKg, r.airborneKg, r.spilledKg, ...bowls].every(x => Number.isFinite(x) && x >= 0)) return false;
    const take = r.withdrawnKg - (prev?.withdrawnKg ?? 0), lost = r.spilledKg - (prev?.spilledKg ?? 0);
    const caught = bowls.map((kg, i) => kg - (prev?.settledKgByBowl[i] ?? 0));
    const landed = caught.reduce((a, b) => a + b, 0);
    const launch = r.airborneKg - (prev?.airborneKg ?? 0) + lost + landed, eps = 1e-8;
    if (take < -eps || lost < -eps || launch < -eps || caught.some(x => x < -eps) ||
      Math.abs(this.pastaInLadle.contentsKg + take - launch - r.heldKg) > eps ||
      Math.abs(r.withdrawnKg - r.heldKg - r.airborneKg - r.spilledKg - bowls.reduce((a, b) => a + b, 0)) > eps) return false;
    if (r.ordinal !== this.portionCount.pasta) return r.ordinal === prev?.ordinal &&
      take === 0 && lost === 0 && landed === 0 && Math.abs(launch) <= eps;
    const request = this.pastaScoopKg(r.ordinal);
    if (take > request + eps) return false;
    this.draw(this.pasta, this.pastaInLadle, Math.max(0, take), this.pastaDraw);
    this.pastaInLadle.transferMixedKg(this.pastaInFlight, Math.max(0, launch));
    this.servingPastaSpilledHeatJ += this.pastaInFlight.transferMixedKg(null, Math.max(0, lost));
    caught.forEach((kg, i) => {
      if (kg <= 0) return;
      this.land(this.pastaInFlight, this.familyPasta[i]!, kg, i);
      (this.dishes[i] ??= {soupKg: 0, pastaKg: 0}).pastaKg = this.familyPasta[i]!.contentsKg;
    });
    this.lots["pasta-pan"].kg = this.pasta.contentsKg;
    this.pastaReading = {...r, settledKgByBowl: [...bowls]};
    const family = Math.floor(r.ordinal / 5), dish = this.familyPasta[family]!, drawnC = this.pastaDraw.temperatureC;
    this.servingPastaGuestLandedKg += Math.max(0, caught[family]!);
    // As for soup, the gate is this share's elbows as they left the hotel, not the dish or the bowl's earlier elbows.
    if (this.servingPastaGuestLandedKg > 0 && r.heldKg <= eps && r.airborneKg <= eps && this.servingPastaKg > 0 &&
      dish.contentsKg + eps >= (r.ordinal % 5 + 1) * this.servingPastaKg / 25 && drawnC >= hotHoldC) {
      this.recordPortion("pasta", r.ordinal, family, drawnC);
      this.pastaDraw.close();
      this.portionCount.pasta++;
      this.servingPastaGuestLandedKg = 0;
    }
    return true;
  }
  /** Transfer the next guest's share in a planning run without a physical serving station. */
  servePortion(component: "soup" | "pasta" | "broccoli", ordinal: number): boolean {
    if (component === "soup" && this.servingReading || component === "pasta" && this.pastaReading) return false;
    if (component === "broccoli") {
      const served = this.side.servePortion(ordinal);
      if (served) this.lots["side-pan"].kg = this.side.panKg;
      return served;
    }
    if (
      !Number.isInteger(ordinal) || ordinal < 0 || ordinal >= 25 || ordinal !== this.portionCount[component]
    ) return false;
    const lot = this.lots[component === "soup" ? "soup-pan" : "pasta-pan"], pot = this[component];
    if (lot.at !== "pass" || lot.holder || pot.contentsKg <= 0 || pot.temperatureC < 60) return false;
    const bowl = Math.floor(ordinal / 5), dish = this.dishes[bowl] ?? { soupKg: 0, pastaKg: 0 };
    this.dishes[bowl] = dish;
    const drawnC = pot.temperatureC;
    if (component === "soup") {
      // Prepared shifts can switch to the physical service station between covers.
      // Keep the original batch share and the food already in each bowl.
      this.servingTargetKg("soup", ordinal);
      this.land(pot, this.familySoup[bowl]!, pot.contentsKg / (25 - ordinal), bowl);
      dish.soupKg = this.familySoup[bowl]!.contentsKg;
    } else {
      this.pastaScoopKg(ordinal);
      this.land(pot, this.familyPasta[bowl]!, pot.contentsKg / (25 - ordinal), bowl);
      dish.pastaKg = this.familyPasta[bowl]!.contentsKg;
    }
    this.recordPortion(component, ordinal, bowl, drawnC);
    this.portionCount[component]++;
    lot.kg = pot.contentsKg;
    return true;
  }
  private eligible(worker: MealWorker, job: JobSpec) {
    const filler = job.id === "soup-water" || job.id === "water";
    if (worker.role !== "cook") {
      if (mealCrews[this.mode].fleet === "none") return false;
      if (worker.role === "mobile-arm" || worker.archetype === "mobile-manipulator") {
        return worker.archetype === "mobile-manipulator" && worker.tool === "button-pad" &&
          job.id === "water" && !isSupplyCrew(this.mode);
      }
      const specialist = this.mode === "one-cook-supply-g1" &&
        (worker.archetype === "g1" && filler || worker.archetype === "optimus" && job.id === "pasta-pass");
      if (isSupplyCrew(this.mode) && !specialist && job.from !== "cooler" && job.from !== "pantry" && job.from !== "sink") return false;
    }
    const hand = worker.tool === undefined
      ? (worker.id.startsWith("g1-") ? "palm-support" : "pinch")
      : worker.tool;
    if (!hand || (hand === "palm-support" && job.cargo)) return false;
    // Regrasping the rear bar on the pitched drainboard needs the cook's
    // side reach or the humanoid's articulated fingertip approach over the lip.
    if (job.from === "sink" && job.cargo === "produce") return worker.role === "cook" || worker.role === "humanoid";
    if (filler) {
      return worker.role === "cook" || (worker.archetype === "g1" && hand === "palm-support");
    }
    if (worker.archetype === "g1" && hand === "palm-support") return false;
    return worker.role === "cook" ||
      (job.role !== "chef" && (worker.role === "humanoid" || job.role === "carry"));
  }
  /** The accepted tray reports cumulative mass crossing the pot mouth or falling outside it. */
  receiveVegetables(worker: string, receivedKg: number, spilledKg: number) {
    const delivery = this.assignments.get(worker), tray = this.lots.produce;
    if (delivery?.id !== "load-veg" || delivery.phase !== "deliver" || tray.holder !== worker) return false;
    if (
      !Number.isFinite(receivedKg) || !Number.isFinite(spilledKg) ||
      receivedKg < this.vegetablesInSoupKg || spilledKg < this.spilledVegetablesKg ||
      receivedKg + spilledKg > this.vegetableLoadKg + 1e-9
    ) return false;
    const spill = Math.min(spilledKg, this.vegetableLoadKg - this.vegetablesInSoupKg);
    const intoPot = Math.max(this.vegetablesInSoupKg, Math.min(receivedKg, this.vegetableLoadKg - spill));
    if (intoPot > this.vegetablesInSoupKg) this.soup.add(intoPot - this.vegetablesInSoupKg, 0, this.appliances?.produceC ?? 8);
    this.vegetablesInSoupKg = intoPot;
    this.spilledVegetablesKg = spill;
    tray.kg = Math.max(0, this.vegetableLoadKg - intoPot - spill);
    return true;
  }
  /** The cook removes the carton from the staged carrier; its oil bottle stays for draining. */
  receivePastaWater(reading: PotFillReading) {
    const previous = this.pastaFill;
    if (!Object.values(reading).every(Number.isFinite) ||
      Math.min(reading.drawnKg, reading.receivedKg, reading.airborneKg, reading.spilledKg) < -1e-9 ||
      reading.receivedKg > ingredients.pastaWaterKg + 1e-8 ||
      reading.drawnKg + 1e-9 < (previous?.drawnKg ?? 0) ||
      reading.receivedKg + 1e-9 < (previous?.receivedKg ?? 0) ||
      reading.spilledKg + 1e-9 < (previous?.spilledKg ?? 0) ||
      Math.abs(reading.drawnKg - reading.receivedKg - reading.spilledKg - reading.airborneKg) > 1e-8) {
      throw new Error("Invalid pasta pot-filler mass balance");
    }
    const entered = reading.receivedKg - (previous?.receivedKg ?? 0);
    if (entered > 0) this.pastaKettle.add(0, entered, reading.supplyC);
    this.pastaFill = reading;
  }
  receiveMacaroni(worker: string, receivedKg: number, spilledKg: number) {
    const job = this.assignments.get(worker), lot = this.lots["dry-pasta"];
    if (job?.id !== "pasta-in" || lot.at !== "pasta" || lot.holder) return false;
    if (
      !Number.isFinite(receivedKg) || !Number.isFinite(spilledKg) ||
      receivedKg < this.macaroniInPotKg || spilledKg < this.spilledMacaroniKg ||
      receivedKg + spilledKg > this.dryMacaroniKg + 1e-9
    ) return false;
    const spill = Math.min(spilledKg, this.dryMacaroniKg - this.macaroniInPotKg);
    const intoPot = Math.max(this.macaroniInPotKg, Math.min(receivedKg, this.dryMacaroniKg - spill));
    if (intoPot > this.macaroniInPotKg) this.pasta.add(intoPot - this.macaroniInPotKg, 0, 22);
    this.macaroniInPotKg = intoPot;
    this.spilledMacaroniKg = spill;
    lot.kg = ingredients.oilKg + Math.max(0, this.dryMacaroniKg - intoPot - spill);
    return true;
  }
  /** Receive cumulative crossings from the active pour. The water supply is separate from the pantry carrier. */
  receiveSoupAddition(
    worker: string,
    received: SoupIngredientMass,
    spilled: SoupIngredientMass,
    withdrawn = false,
  ) {
    const job = this.assignments.get(worker)?.id;
    if (job === "soup-water") {
      const r = received.waterKg, s = spilled.waterKg, prev = this.firstWater;
      if (
        !Number.isFinite(r) || !Number.isFinite(s) || r < prev.receivedKg || s < prev.spilledKg ||
        r + s > ingredients.firstWaterKg + 1e-9 ||
        (["pasteKg", "seasoningKg", "beansKg"] as const).some((key) =>
          received[key] !== 0 || spilled[key] !== 0
        )
      ) return false;
      const inPot = Math.min(r, ingredients.firstWaterKg - Math.min(s, ingredients.firstWaterKg));
      const added = inPot - prev.receivedKg;
      if (added > 0) this.soupKettle.add(0, added, 21);
      prev.receivedKg = Math.max(inPot, prev.receivedKg);
      prev.spilledKg = s;
      prev.complete ||= withdrawn && s === 0 && inPot >= ingredients.firstWaterKg - 1e-9;
      return true;
    }
    if (job !== "broth" && job !== "beans-in") return false;
    const beans = job === "beans-in", lot = this.lots[beans ? "beans" : "base"];
    if (lot.at !== "soup" || lot.holder) return false;
    for (const key of soupFields) {
      const r = received[key], s = spilled[key];
      if (!Number.isFinite(r) || !Number.isFinite(s) || r < 0 || s < 0) return false;
      if (beans !== (key === "beansKg")) {
        if (r !== 0 || s !== 0) return false;
      } else if (r < this.soupReceived[key] || s < this.soupSpilled[key] || r + s > soupDose[key] + 1e-9) {
        return false;
      }
    }
    let foodKg = 0, waterKg = 0, leftOnTray = 0;
    for (const key of soupFields) {
      if (beans !== (key === "beansKg")) continue;
      const r = Math.min(received[key], soupDose[key]), s = Math.min(spilled[key], soupDose[key] - r);
      const added = r - this.soupReceived[key];
      if (key === "waterKg") waterKg += added;
      else {
        foodKg += added;
        leftOnTray += Math.max(0, soupDose[key] - r - s);
      }
      this.soupReceived[key] = r;
      this.soupSpilled[key] = s;
    }
    if (foodKg || waterKg) this.soup.add(foodKg, waterKg, 21);
    lot.kg = leftOnTray;
    return true;
  }
  /** A lifted strainer, the kettle it drains into, and the receiving hotel pan each keep their own heat and mass. */
  receivePastaDrain(worker: string, r: PastaDrainMass) {
    const lot = this.lots["dry-pasta"], prev = this.drained;
    if (this.assignments.get(worker)?.id !== "drain" || lot.at !== "pasta" || lot.holder) return false;
    const dry = this.macaroniInPotKg, wetKg = dry + r.retainedWaterKg;
    const airborne = r.airborneWaterKg ?? 0, waterSpill = r.waterSpilledKg ?? 0;
    const previousSpill = prev?.waterSpilledKg ?? 0;
    const monotonic = [
      "drainedWaterKg",
      "pastaInPanKg",
      "oilInPanKg",
      "pastaSpilledKg",
      "oilSpilledKg",
    ] as const;
    if (
      ![
        r.retainedWaterKg,
        r.sourceWaterKg,
        r.freeWaterInBasketKg,
        r.runoffKg,
        r.spilledKg,
        r.basketFoodKg,
        airborne,
        waterSpill,
        ...monotonic.map((key) => r[key]),
      ].every((x) => Number.isFinite(x) && x >= 0) ||
      monotonic.some((key) => r[key] < (prev?.[key] ?? 0)) || !dry ||
      r.retainedWaterKg > r.sourceWaterKg || r.drainedWaterKg > r.sourceWaterKg - r.retainedWaterKg + 1e-8 ||
      r.pastaInPanKg + r.pastaSpilledKg > wetKg + 1e-8 ||
      r.oilInPanKg + r.oilSpilledKg > ingredients.oilKg + 1e-8 ||
      waterSpill < previousSpill || r.runoffKg < (prev?.runoffKg ?? 0) ||
      Math.abs(r.spilledKg - r.pastaSpilledKg - r.oilSpilledKg - waterSpill) > 1e-9 ||
      prev && (prev.sourceWaterKg !== r.sourceWaterKg || prev.retainedWaterKg !== r.retainedWaterKg)
    ) return false;
    if (!r.drainedWaterKg) {
      return !r.complete && !r.pastaInPanKg && !r.oilInPanKg && !r.spilledKg &&
        airborne + r.freeWaterInBasketKg + r.retainedWaterKg <= r.sourceWaterKg + 1e-8;
    }
    if (
      Math.abs(r.sourceWaterKg - r.drainedWaterKg - r.freeWaterInBasketKg - r.retainedWaterKg - airborne - waterSpill) > 1e-8 ||
      r.runoffKg > r.drainedWaterKg + 1e-9
    ) return false;
    if (
      r.complete && (r.spilledKg > 0 || airborne > 1e-9 || r.freeWaterInBasketKg > 1e-7 ||
        r.pastaInPanKg < wetKg - 1e-8 || r.oilInPanKg < ingredients.oilKg - 1e-9)
    ) return false;
    if (!prev) {
      // The immersed basket starts at the water temperature. Water below the
      // lifted mesh stays in the original steel kettle throughout service.
      const kettle = this.pastaKettle;
      const liftedWater = r.retainedWaterKg + r.freeWaterInBasketKg + airborne + waterSpill;
      if (kettle.foodKg + 1e-9 < dry || kettle.waterKg + 1e-8 < liftedWater) {
        return false;
      }
      this.pastaBasket.temperatureC = kettle.temperatureC;
      kettle.transferMass(
        this.pastaBasket,
        dry,
        Math.min(kettle.waterKg, liftedWater),
      );
      this.pastaBasket.transferMass(this.pastaDrainStream, 0, airborne + waterSpill);
    } else {
      const released = prev.freeWaterInBasketKg - r.freeWaterInBasketKg;
      const returned = r.drainedWaterKg - prev.drainedWaterKg;
      if (released < 0 || released > this.pastaBasket.waterKg + 1e-8 ||
          returned + waterSpill - previousSpill > this.pastaDrainStream.waterKg + released + 1e-8) return false;
      this.pastaBasket.transferMass(this.pastaDrainStream, 0, Math.min(this.pastaBasket.waterKg, released));
      this.pastaDrainStream.transferMass(this.pastaKettle, 0, Math.min(this.pastaDrainStream.waterKg, returned));
    }
    this.spilledDrainHeatJ += this.pastaDrainStream.transferMass(
      null, 0, Math.min(this.pastaDrainStream.waterKg, waterSpill - previousSpill),
    );
    const dryFraction = dry / wetKg;
    const received = r.pastaInPanKg - (prev?.pastaInPanKg ?? 0);
    const lost = r.pastaSpilledKg - (prev?.pastaSpilledKg ?? 0);
    this.pastaBasket.transferMass(this.pastaHotel, received * dryFraction, received * (1 - dryFraction));
    this.pastaBasket.transferMass(null, lost * dryFraction, lost * (1 - dryFraction));
    const oil = r.oilInPanKg - (prev?.oilInPanKg ?? 0);
    if (oil > 0) this.pastaHotel.add(oil, 0, 22);
    lot.kg = Math.max(0, ingredients.oilKg - r.oilInPanKg - r.oilSpilledKg);
    this.lots["pasta-pan"].kg = this.pastaHotel.contentsKg;
    this.drainedKg = r.drainedWaterKg;
    this.drained = { ...r };
    return true;
  }
  /** Preserve the stirred soup's food, water and heat on every accepted scoop, return, landing and spill. */
  receiveSoupLadle(worker: string, r: SoupLadleMass) {
    if (this.assignments.get(worker)?.id !== "probe" || !this.completed.has("beans-in")) return false;
    const prev = this.ladled;
    const totals = ["scoopedKg", "returnedKg", "depositedKg", "spilledKg"] as const;
    if (
      totals.some((k) => !Number.isFinite(r[k]) || r[k] < (prev?.[k] ?? 0)) ||
      !Number.isFinite(r.remainingKg) || r.remainingKg < 0 ||
      (r.probeC !== null && !Number.isFinite(r.probeC))
    ) return false;
    const taken = r.scoopedKg - (prev?.scoopedKg ?? 0), back = r.returnedKg - (prev?.returnedKg ?? 0);
    const pan = r.depositedKg - (prev?.depositedKg ?? 0), lost = r.spilledKg - (prev?.spilledKg ?? 0);
    const inTransit = r.scoopedKg - r.returnedKg - r.depositedKg - r.spilledKg;
    const tipped = (r.tippedKg ?? 0) - (prev?.tippedKg ?? 0);
    const landed = (r.tippedDepositedKg ?? 0) - (prev?.tippedDepositedKg ?? 0);
    const spilled = (r.tippedSpilledKg ?? 0) - (prev?.tippedSpilledKg ?? 0);
    const airborne = r.tippedAirborneKg ?? 0;
    if (
      ![tipped, landed, spilled, airborne].every((kg) => Number.isFinite(kg) && kg >= 0) ||
      tipped > taken + 1e-8 || landed > pan + 1e-8 || spilled > lost + 1e-8 ||
      Math.abs(this.soupInFlight.contentsKg + tipped - landed - spilled - airborne) > 1e-8 ||
      inTransit < airborne - 1e-8
    ) return false;
    if (
      taken > this.soupKettle.contentsKg + 1e-8 || inTransit < -1e-8 ||
      Math.abs(r.remainingKg - (this.soupKettle.contentsKg - taken + back)) > 1e-6
    ) return false;
    if (
      r.complete && (r.probeC === null || r.probeC < (165 - 32) * 5 / 9 || r.depositedKg <= 0 ||
        r.spilledKg > 0 || inTransit > 1e-8)
    ) return false;
    this.soupKettle.transferMixedKg(this.soupInFlight, tipped);
    this.soupKettle.transferMixedKg(this.soupLadle, Math.max(0, taken - tipped));
    this.soupLadle.transferMixedKg(this.soupKettle, back);
    this.soupInFlight.transferMixedKg(this.soupHotel, landed);
    this.soupLadle.transferMixedKg(this.soupHotel, Math.max(0, pan - landed));
    this.spilledSoupHeatJ += this.soupInFlight.transferMixedKg(null, spilled) +
      this.soupLadle.transferMixedKg(null, Math.max(0, lost - spilled));
    this.lots["soup-pan"].kg = this.soupHotel.contentsKg;
    this.ladled = { ...r, kettleOnRing: r.kettleOnRing ?? prev?.kettleOnRing };
    return true;
  }
  // The temperature gates are the recipe's own critical control points (minestroneSource): "Heat to 165 °F or
  // higher for at least 15 seconds" (the 73.9 °C probe and drain gates) and "Hold for hot service at 140 °F or
  // higher" (the 60 °C pass and portion gates). The FDA Food Code's hot-holding floor (3-501.16) is 135 °F (57 °C),
  // so 60 °C is the stricter of the two. The 15, 30 and 20 min simmer dwells are the recipe's steps too.
  private processReady(id: JobId) {
    if (isBroccoliJob(id)) return this.completed.has("beans-in") && this.side.ready(id);
    switch (id) {
      case "pasta-in":
        // Start with boiling water. Keep stirring while the cold elbows absorb heat;
        // the separate drain gate counts cooking time only near the boiling point.
        return this.macaroniInPotKg > 0 || this.pasta.temperatureC >= this.lab.boilingC - 0.25;
      case "drain":
        return Boolean(this.drained) || this.pastaDwellS >= 8 * 60 && this.pastaHotSeconds >= 15;
      case "broth":
        return this.soupDwellS >= 15 * 60;
      case "beans-in":
        return this.soupDwellS >= 30 * 60;
      case "probe":
        return this.soupDwellS >= 20 * 60 && this.soup.temperatureC >= (165 - 32) * 5 / 9;
      case "pasta-pass":
        return this.pasta.temperatureC >= 60;
      case "soup-pass":
        return this.soup.temperatureC >= 60;
      case "serve": {
        // When the last portion leaves its pan, the hot food occupies the steel
        // ladle or the stream. Checking the empty, cooling pan would erase the
        // cook's earned serving work in the interval before the real bowl receipt.
        const hot = (served: number, stock: Stockpot, held: Stockpot, flight: Stockpot) => {
          if (served === 25) return true;
          const occupied = [stock, held, flight].filter(pot => pot.contentsKg > 1e-8);
          return occupied.length > 0 && occupied.every(pot => pot.temperatureC >= 60);
        };
        return hot(this.portionsServed("soup"), this.soup, this.servingLadle, this.servingStream) &&
          hot(this.portionsServed("pasta"), this.pasta, this.pastaInLadle, this.pastaInFlight);
      }
      default:
        return true;
    }
  }
  private updateHeat(dt: number, trayAtSink: boolean, cabinetHeat?: CabinetHeat) {
    const pastaPan = this.lots["pasta-pan"], soupPan = this.lots["soup-pan"], sidePan = this.lots["side-pan"];
    const seated = (pan: MealLot) => pan.at === "pass" && !pan.holder && pan.kg > 0 && (pan !== soupPan || !this.soupHeldAtPass);
    const occupied = [pastaPan, soupPan, sidePan].filter(seated).length;
    const shelf = {
      limitW: occupied ? servingShelf.ratedW * servingShelf.transferEfficiency / occupied : 0,
      setpointC: servingShelf.setpointC,
    };
    if (this.appliances) {
      const produce = this.lots.produce;
      this.appliances.advance(
        dt,
        this.menu === "soup-and-broccoli" ? this.side : undefined,
        seated(sidePan) ? shelf.limitW : 0,
        trayAtSink ? undefined : { kg: produce.kg, inCooler: produce.at === "cooler" && !produce.holder, washing: false },
      );
    } else if (this.menu === "soup-and-broccoli") {
      this.side.advance(dt, { ...cabinetHeat, passHeatW: seated(sidePan) ? shelf.limitW : 0 });
    }
    // Each center ring heats its kettle. The receiving hotels sit on the outer grate
    // and the adjoining idle griddle until a carrier seats them on the heated pass.
    const pastaOnRing = this.completed.has("water") && !this.completed.has("drain") &&
      pastaPan.at === "pasta" && !pastaPan.holder &&
      ![...this.assignments.values()].some((a) => a.id === "drain");
    this.pasta.advance(dt, seated(pastaPan) ? "pass" : pastaOnRing ? "boil" : "off", shelf);
    if (this.drained) {
      this.pastaBasket.advance(dt, "off");
      (this.completed.has("drain") ? this.pastaKettle : this.pastaHotel).advance(dt, "off");
    }
    const simmer = this.completed.has("load-veg") && !this.completed.has("probe") &&
      soupPan.at === "soup" && !soupPan.holder;
    const ringSetting = this.ladled?.kettleOnRing === false ? "carried" : "simmer";
    this.soup.advance(dt, seated(soupPan) ? "pass" : simmer ? ringSetting : "off", shelf);
    if (this.ladled) {
      this.soupLadle.advance(dt, "off");
      (this.completed.has("probe") ? this.soupKettle : this.soupHotel).advance(dt, "off");
    }
    // The served dishes cool in room air; an empty dish waits at its declared start temperature.
    for (const dish of this.familyBowls) dish.advance(dt);
    if (this.completed.has("load-veg") && this.soup.temperatureC >= this.lab.boilingC - 8) {
      this.soupDwellS += dt;
    }
    if (this.completed.has("pasta-in") && !this.completed.has("drain")) {
      if (this.pasta.temperatureC >= this.lab.boilingC - 3) this.pastaDwellS += dt;
      this.pastaHotSeconds = this.pasta.temperatureC >= (165 - 32) * 5 / 9 ? this.pastaHotSeconds + dt : 0;
    }
  }
  private commit(job: JobId) {
    if (isBroccoliJob(job)) {
      if (!this.side.complete(job)) throw new Error("Side dish is not ready for " + job);
      if (job === "broccoli-stock") this.lots["broccoli-stock"].at = "in-pot";
      if (job === "lemon-wash") {
        this.lots["side-dressing"].kg = this.side.cargoKg("side-dressing");
        this.lots["side-lemons"].at = "in-pot";
      }
      if (job === "broccoli-finish") {
        this.lots["side-dressing"].at = "in-pot";
        this.lots["side-pan"].kg = this.side.panKg;
      }
      if (job === "broccoli-serve") this.lots["side-pan"].at = "served";
    }
    switch (job) {
      case "knife":
        this.cutting.dispose();
        break;
      case "pasta-in":
        this.pasta.add(
          Math.max(0, this.dryMacaroniKg - this.macaroniInPotKg - this.spilledMacaroniKg),
          0,
          22,
        );
        this.macaroniInPotKg = this.dryMacaroniKg - this.spilledMacaroniKg;
        this.lots["dry-pasta"].kg = ingredients.oilKg;
        break;
      case "drain":
        if (!this.drained) {
          this.drainedKg = this.pasta.drainPasta(this.macaroniInPotKg);
          this.pasta.add(this.lots["dry-pasta"].kg, 0, 22);
        }
        this.lots["dry-pasta"].kg = 0;
        this.lots["dry-pasta"].at = "in-pot";
        this.lots["pasta-pan"].kg = this.drained ? this.pastaHotel.contentsKg : this.pasta.contentsKg;
        break;
      case "soup-water":
        // The recipe-only scheduler has no valve. The staffed kitchen supplies each increment from its tap.
        if (!this.firstWater.complete) {
          this.soupKettle.add(
            0,
            Math.max(0, ingredients.firstWaterKg - this.firstWater.receivedKg - this.firstWater.spilledKg),
            21,
          );
          this.firstWater.receivedKg = ingredients.firstWaterKg - this.firstWater.spilledKg;
        }
        break;
      case "load-veg":
        this.soup.add(this.lots.produce.kg, 0, this.appliances?.produceC ?? 8);
        this.vegetablesInSoupKg += this.lots.produce.kg;
        this.lots.produce.kg = 0;
        this.lots.produce.at = "soup";
        this.soupDwellS = 0;
        break;
      case "broth":
        this.soup.add(
          this.lots.base.kg,
          Math.max(0, soupDose.waterKg - this.soupReceived.waterKg - this.soupSpilled.waterKg),
          21,
        );
        for (const key of ["waterKg", "pasteKg", "seasoningKg"] as const) {
          this.soupReceived[key] = soupDose[key] - this.soupSpilled[key];
        }
        this.lots.base.kg = 0;
        this.lots.base.at = "in-pot";
        this.soupDwellS = 0;
        break;
      case "beans-in":
        this.soup.add(this.lots.beans.kg, 0, 21);
        this.soupReceived.beansKg = soupDose.beansKg - this.soupSpilled.beansKg;
        this.lots.beans.kg = 0;
        this.lots.beans.at = "in-pot";
        this.soupDwellS = 0;
        break;
      case "probe":
        this.lots["soup-pan"].kg = this.ladled ? this.soupHotel.contentsKg : this.soup.contentsKg;
        break;
      case "serve":
        for (const component of ["soup", "pasta"] as const) {
          for (let i = this.portionCount[component]; i < 25; i++) {
            if (!this.servePortion(component, i)) {
              throw new Error("Serving requires both hot pans at the pass");
            }
          }
        }
        this.lots["pasta-pan"].at = "served";
        this.lots["soup-pan"].at = "served";
        break;
    }
    this.completed.add(job);
  }
  private dispatch(crew: MealWorker[], clearing: readonly Station[]) {
    const active = [...this.assignments.values()];
    const claimed = new Set(active.map((a) => a.id));
    const booked = new Set(active.flatMap((a) => [a.station, this.spec(a.id).to]));
    for (const station of clearing) booked.add(station);
    // Give the waiting replacement first use of a newly cleared station. Otherwise
    // the robot that just withdrew can immediately reserve the same shelf for another job.
    const pending = [...this.blockedCarriers.keys()].filter(id => !this.completed.has(id) && !claimed.has(id));
    const queue = pending.length
      ? [...pending.map(id => this.spec(id)), ...this.jobs.filter(job => !pending.includes(job.id as JobId))]
      : this.jobs;
    for (const job of queue) {
      const id = job.id as JobId;
      if (
        this.completed.has(id) || claimed.has(id) || booked.has(job.from) || booked.has(job.to) ||
        !job.after.every((dep) => this.completed.has(dep as JobId)) || !this.processReady(id)
      ) continue;
      const [x, y] = this.stations[job.from].approach;
      const refused = this.blockedCarriers.get(id);
      const eligible = crew.filter((w) => this.eligible(w, job) && !this.down.has(w.id));
      const unblocked = refused && eligible.filter((w) => !refused.has(w.id));
      const capable = unblocked?.length ? unblocked : eligible;
      const since = this.waitingSince.get(id) ?? this.elapsedS;
      this.waitingSince.set(id, since);
      // A stock run can wait for an assigned carrier while the cooks stay on their line.
      // A cook takes over if the queue has waited a full prep cycle without a robot.
      const reserveCarrier = mealCrews[this.mode].fleet !== "none" && job.role === "carry" && capable.some((w) =>
        w.role !== "cook"
      ) &&
        this.elapsedS - since < 90;
      const free = capable.filter((w) =>
        w.available !== false && !this.assignments.has(w.id) && (!reserveCarrier || w.role !== "cook")
      );
      // Keep ingredient handoffs at the prep bench local. For a trip to hot holding,
      // let an available carrier free the cook to stay with the other kettles.
      const preparedHere = job.role === "prep" && job.cargo && job.to !== "pass"
        ? this.history.filter((h) => job.after.includes(h.id) && this.spec(h.id).to === job.from)
        : [];
      const cost = (w: MealWorker) => {
        const walk = Math.hypot(w.position[0] - x, w.position[1] - y);
        const adjacent = walk <= 1.1 && preparedHere.some((h) => h.worker === w.id);
        return walk +
          (w.role === "cook" && (job.role !== "chef" || id === "soup-water") && !adjacent ? 18 : 0);
      };
      const clearCook = free.some(w => w.role === "cook" && !w.clearingLoadedCarrier);
      const candidates = clearCook ? free.filter(w => !w.clearingLoadedCarrier) : free;
      candidates.sort((a, b) => cost(a) - cost(b) || a.id.localeCompare(b.id));
      // At the pasta range a free cook can press the cap directly. G1 needs an aisle-side
      // arm raise before stepping in. Let it cover the station when cooks are occupied.
      const worker = id === "water" && clearCook ? candidates.find(w => w.role === "cook") : candidates[0];
      if (!worker) continue;
      this.waitingSince.delete(id);
      this.assignments.set(worker.id, {
        id,
        worker: worker.id,
        phase: "collect",
        progress: this.interrupted.get(id) ?? 0,
        station: job.from,
      });
      this.interrupted.delete(id);
      claimed.add(id);
      booked.add(job.from);
      booked.add(job.to);
    }
  }
  action(worker: MealWorker): MealAction {
    const a = this.assignments.get(worker.id);
    if (!a) return "idle";
    const p = this.stations[a.station].approach;
    if (
      worker.atDock
        ? worker.atDock(a)
        : Math.hypot(worker.position[0] - p[0], worker.position[1] - p[1]) < 0.24
    ) return "prep";
    return a.phase === "deliver" ? "carry" : "walk";
  }
  /** Release an obstructed, unheld pickup only when an eligible colleague can take it. */
  passBlockedPickup(worker: string, fixture: string, crew: MealWorker[]) {
    const assignment = this.assignments.get(worker);
    if (!assignment || assignment.phase !== "collect") return false;
    const job = this.spec(assignment.id), lot = job.cargo && this.lots[job.cargo];
    if (!lot || lot.holder || lot.at !== job.from) return false;
    const tried = this.blockedCarriers.get(assignment.id) ?? new Set<string>();
    const available = crew.some((w) =>
      w.id !== worker && !tried.has(w.id) && !this.down.has(w.id) &&
      w.available !== false && !this.assignments.has(w.id) && this.eligible(w, job)
    );
    if (!available) return false;
    tried.add(worker);
    this.blockedCarriers.set(assignment.id, tried);
    this.pickupHandoffs.push({ job: assignment.id, worker, fixture, atS: this.elapsedS });
    this.assignments.delete(worker);
    return true;
  }
  /** The crew takes over the job of a worker that is down. Vegetables it carried are on the floor: they count as
   * waste, and the tray behind them in the cooler is fetched, washed and brought to the board instead. Any other load
   * exists once, so the job stays with the worker, which may still get up with it. */
  takeOver(id: string) {
    this.down.add(id);
    const a = this.assignments.get(id);
    if (!a) return undefined;
    const cargo = this.spec(a.id).cargo, lost = cargo && this.lots[cargo].holder === id ? cargo : undefined;
    if (lost && (lost !== "produce" || this.completed.has("knife") || !this.spareProduceTrays)) return undefined;
    const taken = { job: a.id, worker: id, atS: this.elapsedS, lost, lostKg: lost ? this.lots[lost].kg : 0 };
    this.takeovers.push(taken);
    this.assignments.delete(id);
    if (!lost) {
      this.interrupted.set(a.id, a.progress);
      return taken;
    }
    this.spareProduceTrays--;
    this.lots.produce = { at: "cooler", kg: produceKg, holder: null };
    this.appliances?.restockProduce();
    for (const redo of ["produce", "wash", "board"] as const) {
      this.completed.delete(redo);
      this.interrupted.delete(redo);
      this.blockedCarriers.delete(redo);
      this.waitingSince.delete(redo);
    }
    return taken;
  }
  /** Return an unfinished, unheld job to the crew when its worker's body is changed. */
  releaseWorker(id: string) {
    const job = this.assignments.get(id);
    if (job?.phase === "deliver") throw new Error("Place the carried load before changing this robot");
    for (const tried of this.blockedCarriers.values()) tried.delete(id);
    if (!job) return;
    this.interrupted.set(job.id, job.progress);
    this.assignments.delete(id);
  }
  advance(
    dt: number,
    crew: MealWorker[],
    portions: "recipe" | "measured" = "recipe",
    clearing: readonly Station[] = [],
    cabinetHeat?: CabinetHeat,
    rinseCoverage?: () => number,
    rinseFlow?: number,
    deployedRobotCount?: number,
  ) {
    if (!Number.isFinite(dt) || dt <= 0 || dt > 2.5) {
      throw new Error("Meal clock requires a finite step in (0, 2.5] s");
    }
    if (this.finished) return;
    this.elapsedS += dt;
    const tray = this.lots.produce;
    const sinkKg = tray.at === "sink" && !tray.holder ? tray.kg : undefined;
    let sprayS = 0;
    this.fillingWater = portions === "measured" && (this.pastaFill?.flowKgS ?? 0) > 0;
    this.washingProduce = false;
    if (rinseFlow !== undefined && (!Number.isFinite(rinseFlow) || rinseFlow < 0 || rinseFlow > 1)) {
      throw new RangeError("Invalid applied rinse flow");
    }
    this.rinseFlowFraction = rinseFlow ?? 0;
    this.rinseValveOpen = this.rinseFlowFraction > 0;
    this.updateHeat(dt, sinkKg !== undefined, cabinetHeat);
    this.dispatch(crew, clearing);
    if (mealCrews[this.mode].fleet !== "none") {
      const robots = deployedRobotCount ?? crew.reduce((n, worker) => n + Number(worker.role !== "cook"), 0);
      this.robotOnShiftS += robots * dt;
    }
    for (const worker of crew) {
      if (worker.role === "cook") this.humanOnShiftS += dt;
      const a = this.assignments.get(worker.id);
      if (!a) continue;
      if (worker.role === "cook") this.humanWorkS += dt;
      else this.robotWorkS += dt;
      const job = this.spec(a.id), dock = this.stations[a.station].approach;
      if (
        worker.atDock
          ? !worker.atDock(a)
          : Math.hypot(worker.position[0] - dock[0], worker.position[1] - dock[1]) > 0.24
      ) continue;
      if (!this.processReady(a.id)) {
        // A cold heel stops service, but cannot undo physical work already
        // witnessed in the diners' bowls. An unserved job must still restart.
        const served = a.id === "serve" && ((this.servingReading?.landedKg ?? 0) > 1e-8 ||
          this.pastaReading?.settledKgByBowl.some(kg => kg > 1e-8));
        if (!served) a.progress = 0;
        continue;
      }
      if (worker.handReady && !worker.handReady(a)) continue;
      const transfer = job.from !== job.to;
      const lot = job.cargo ? this.lots[job.cargo] : undefined;
      if (
        lot && (a.phase === "collect" ? lot.at !== job.from || lot.holder !== null : lot.holder !== worker.id)
      ) continue;
      // A measured robot delivery has no timer fallback. Otherwise a ready
      // hand could lose custody in mid-air when the recipe dwell expires.
      const robotPlacement = portions === "measured" && worker.role !== "cook" && a.phase === "deliver" &&
        (a.id === "produce" || a.id === "pasta-pass");
      if (robotPlacement && (!worker.atDock || !worker.handReady || worker.supportedDelivery !== a.id)) continue;
      const measuredWater = a.id === "water" && portions === "measured";
      let active = measuredWater ? (this.fillingWater ? dt : 0) : Math.min(dt, this.remainingWorkS(a));
      if (a.id === "water" && portions === "recipe") {
        this.pasta.add(0, ingredients.pastaWaterKg * active / job.seconds, 18);
        this.fillingWater = true;
      }
      if (a.id === "wash") {
        // A lever can stay open while a hand withdraws or the tray moves.
        // Only the recipe clock infers flow from time spent at the sink.
        if (sinkKg === undefined || !(sinkKg > 0)) continue;
        if (portions === "measured" && (!worker.atDock || !worker.handReady)) continue;
        this.rinseFlowFraction = rinseFlow ?? (portions === "recipe" && active > 0 ? 1 : 0);
        this.rinseValveOpen = this.rinseFlowFraction > 0;
        const fraction = portions === "recipe" ? 1 : rinseCoverage?.() ?? 0;
        if (!Number.isFinite(fraction) || fraction < 0 || fraction > 1) throw new RangeError("Invalid rinse exposure");
        active = Math.min(dt * fraction * this.rinseFlowFraction, this.remainingWorkS(a));
        sprayS = active;
        this.washingProduce = active > 0;
      }
      a.progress += active;
      // A measured maneuver already charges the worker through approach and placement.
      // Transfer custody on the supported seat. Holding the tray through a second,
      // timed dwell lets the balancing robot lift it back off the drainboard.
      const transferred = portions === "measured" &&
        (a.id === "soup-water" && this.firstWater.complete || a.id === "drain" && this.drained?.complete ||
          a.id === "probe" && this.ladled?.complete ||
          a.id === "broccoli-finish" && this.side.finishComplete ||
          robotPlacement);
      if (a.progress < job.seconds / (transfer ? 2 : 1) && !transferred) continue;
      if (portions === "measured") {
        if (a.id === "water" && (this.pastaFill?.receivedKg ?? 0) < ingredients.pastaWaterKg - 1e-8) continue;
        if (a.id === "soup-water" && !this.firstWater.complete) continue;
        if (a.id === "knife" && this.cutting.snapshot().strokes === 0) continue;
        if (
          a.id === "load-veg" && a.phase === "deliver" &&
          this.vegetablesInSoupKg < this.vegetableLoadKg - 1e-9
        ) continue;
        if (a.id === "pasta-in" && this.macaroniInPotKg < this.dryMacaroniKg - 1e-9) continue;
        if (a.id === "drain" && !this.drained?.complete) continue;
        if (a.id === "probe" && !this.ladled?.complete) continue;
        if (a.id === "broccoli-finish" && !this.side.finishComplete) continue;
        if (
          a.id === "broth" &&
          (["waterKg", "pasteKg", "seasoningKg"] as const).some((k) =>
            this.soupReceived[k] < soupDose[k] - 1e-9
          )
        ) continue;
        if (a.id === "beans-in" && this.soupReceived.beansKg < soupDose.beansKg - 1e-9) continue;
        if (a.id === "serve" && (this.portionsServed("soup") !== 25 || this.portionsServed("pasta") !== 25)) {
          continue;
        }
        if (a.id === "broccoli-serve" && this.portionsServed("broccoli") !== 25) continue;
      }
      if (transfer && a.phase === "collect") {
        if (isBroccoliJob(a.id)) {
          if (!this.side.pickup(a.id)) continue;
          if (a.id === "lemon-dressing" && lot) lot.kg = this.side.cargoKg("side-dressing");
        }
        if (lot) lot.holder = worker.id;
        a.phase = "deliver";
        a.station = job.to;
        a.progress = 0;
        continue;
      }
      if (lot) {
        lot.holder = null;
        lot.at = job.to;
      }
      this.commit(a.id);
      this.history.push({ id: a.id, worker: worker.id, atS: this.elapsedS });
      this.assignments.delete(worker.id);
    }
    if (sinkKg !== undefined) this.appliances?.advanceSinkTray(dt, sinkKg, sprayS);
  }
}
