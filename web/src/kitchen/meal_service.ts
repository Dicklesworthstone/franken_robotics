import { type KitchenMeasurements, Stockpot } from "./meal_thermal";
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

export type Station =
  | "cooler"
  | "pantry"
  | "sink"
  | "board"
  | "soup"
  | "pasta"
  | "pass"
  | keyof typeof lemonBroccoliDocks;
export type MealMenu = "minestrone" | "soup-and-broccoli";
export type MealStart = "storage" | "pass";
export type MealRole = "cook" | "humanoid" | "arm-dog";
export type FloorPoint = [number, number];
export interface MealWorker {
  id: string;
  role: MealRole;
  /** Physical end effector of the installed body. Legacy crew records omit this field. */
  tool?: import("./work_grip").WorkToolKind | null;
  position: FloorPoint;
  /** Live workcells require the accepted hand to reach the object or workstation. */
  handReady?: (assignment: MealAssignment) => boolean;
  atDock?: (assignment: MealAssignment) => boolean;
}
export interface MealDock {
  approach: FloorPoint;
  work: [number, number, number];
  yaw: number;
  fixture: string;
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
    return { approach, work, fixture: id, yaw: Math.atan2(normal[1], normal[0]) };
  }
  return {
    cooler: dock("walkin-cooler-14x16", "handle_pull"),
    pantry: dock("shelving-pack-1", "pan_seat_mid"),
    sink: dock("veg-sink-prep-1", "grip_R"),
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
    id: "load-veg",
    label: "Bring the cut vegetables to the soup pot",
    from: "board",
    to: "soup",
    role: "prep",
    seconds: 16,
    cargo: "produce",
    after: ["knife"],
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
    after: ["load-veg", "base"],
  },
  {
    id: "beans-in",
    label: "Fold beans into the simmering soup",
    from: "soup",
    to: "soup",
    role: "prep",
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
    after: ["drain", "probe"],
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
  readonly soup: Stockpot;
  readonly pasta: Stockpot;
  readonly completed = new Set<JobId>();
  readonly assignments = new Map<string, MealAssignment>();
  readonly history: { id: JobId; worker: string; atS: number }[] = [];
  private waitingSince = new Map<JobId, number>();
  private interrupted = new Map<JobId, number>();
  readonly lots: Record<Cargo, MealLot>;
  readonly dishes: ServedDish[] = [];
  private portionCount = { soup: 0, pasta: 0 };
  readonly side: LemonBroccoliSide;
  readonly cutting: ReturnType<KitchenMeasurements["createCarrotCutting"]>;
  private readonly jobs: readonly JobSpec[];
  elapsedS = 0;
  humanWorkS = 0;
  robotWorkS = 0;
  humanOnShiftS = 0;
  robotOnShiftS = 0;
  soupDwellS = 0;
  fillingWater = false;
  washingProduce = false;
  pastaDwellS = 0;
  pastaHotSeconds = 0;
  drainedKg = 0;
  constructor(
    readonly stations: MealStations,
    readonly lab: KitchenMeasurements,
    readonly mode: "hybrid" | "human",
    readonly menu: MealMenu = "minestrone",
    readonly startAt: MealStart = "storage",
  ) {
    this.side = new LemonBroccoliSide(lab);
    this.cutting = lab.createCarrotCutting();
    this.jobs = menu === "soup-and-broccoli" ? [...soupJobs, ...lemonBroccoliJobs] : soupJobs;
    this.soup = new Stockpot(lab, 2.2);
    this.pasta = new Stockpot(lab, 1.2);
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
  label(id: JobId) {
    return this.spec(id).label;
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
  /** Transfer the next guest's share into its family bowl after a completed ladle stroke. */
  servePortion(component: "soup" | "pasta" | "broccoli", ordinal: number): boolean {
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
    const kg = pot.transferFraction(1 / (25 - ordinal));
    if (component === "soup") dish.soupKg += kg;
    else dish.pastaKg += kg;
    this.portionCount[component]++;
    lot.kg = pot.contentsKg;
    return true;
  }
  private eligible(worker: MealWorker, job: JobSpec) {
    if (this.mode === "human" && worker.role !== "cook") return false;
    const hand = worker.tool === undefined
      ? (worker.id.startsWith("g1-") ? "palm-support" : "pinch")
      : worker.tool;
    if (!hand || (hand === "palm-support" && job.cargo)) return false;
    return worker.role === "cook" ||
      (job.role !== "chef" && (worker.role === "humanoid" || job.role === "carry"));
  }
  private processReady(id: JobId) {
    if (isBroccoliJob(id)) return this.completed.has("beans-in") && this.side.ready(id);
    switch (id) {
      case "pasta-in":
        return this.pasta.temperatureC >= this.lab.boilingC - 0.25;
      case "drain":
        return this.pastaDwellS >= 8 * 60 && this.pastaHotSeconds >= 15;
      case "broth":
        return this.soupDwellS >= 15 * 60;
      case "beans-in":
        return this.soupDwellS >= 30 * 60;
      case "probe":
        return this.soupDwellS >= 20 * 60 && this.soup.temperatureC >= (165 - 32) * 5 / 9;
      case "pasta-pass":
      case "soup-pass":
      case "serve":
        return Math.min(this.soup.temperatureC, this.pasta.temperatureC) >= 60;
      default:
        return true;
    }
  }
  private updateHeat(dt: number) {
    const pastaPan = this.lots["pasta-pan"], soupPan = this.lots["soup-pan"], sidePan = this.lots["side-pan"];
    const seated = (pan: MealLot) => pan.at === "pass" && !pan.holder && pan.kg > 0;
    const occupied = [pastaPan, soupPan, sidePan].filter(seated).length;
    const shelf = {
      limitW: occupied ? servingShelf.ratedW * servingShelf.transferEfficiency / occupied : 0,
      setpointC: servingShelf.setpointC,
    };
    if (this.menu === "soup-and-broccoli") {
      this.side.advance(dt, { passHeatW: seated(sidePan) ? shelf.limitW : 0 });
    }
    this.pasta.advance(
      dt,
      seated(pastaPan)
        ? "pass"
        : !this.completed.has("water") || pastaPan.holder || pastaPan.at === "served"
        ? "off"
        : this.completed.has("drain")
        ? "hold"
        : "boil",
      shelf,
    );
    this.soup.advance(
      dt,
      seated(soupPan)
        ? "pass"
        : soupPan.holder || soupPan.at === "served"
        ? "off"
        : this.completed.has("probe")
        ? "hold"
        : "simmer",
      shelf,
    );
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
        this.pasta.add(ingredients.macaroniDryKg, 0, 22);
        this.lots["dry-pasta"].at = "in-pot";
        break;
      case "drain":
        this.drainedKg = this.pasta.drainPasta(ingredients.macaroniDryKg);
        this.pasta.add(ingredients.oilKg, 0, 22);
        this.lots["pasta-pan"].kg = this.pasta.contentsKg;
        break;
      case "load-veg":
        this.soup.add(produceKg, ingredients.firstWaterKg, 8);
        this.lots.produce.at = "in-pot";
        this.soupDwellS = 0;
        break;
      case "broth":
        this.soup.add(this.lots.base.kg, ingredients.brothWaterKg, 21);
        this.lots.base.at = "in-pot";
        this.soupDwellS = 0;
        break;
      case "beans-in":
        this.soup.add(this.lots.beans.kg, 0, 21);
        this.lots.beans.at = "in-pot";
        this.soupDwellS = 0;
        break;
      case "probe":
        this.lots["soup-pan"].kg = this.soup.contentsKg;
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
  private dispatch(crew: MealWorker[]) {
    const active = [...this.assignments.values()];
    const claimed = new Set(active.map((a) => a.id));
    const booked = new Set(active.flatMap((a) => [a.station, this.spec(a.id).to]));
    for (const job of this.jobs) {
      const id = job.id as JobId;
      if (
        this.completed.has(id) || claimed.has(id) || booked.has(job.from) || booked.has(job.to) ||
        !job.after.every((dep) => this.completed.has(dep as JobId)) || !this.processReady(id)
      ) continue;
      const [x, y] = this.stations[job.from].approach;
      const capable = crew.filter((w) => this.eligible(w, job));
      const since = this.waitingSince.get(id) ?? this.elapsedS;
      this.waitingSince.set(id, since);
      // A stock run can wait for an assigned carrier while the cooks stay on their line.
      // A cook takes over if the queue has waited a full prep cycle without a robot.
      const reserveCarrier = this.mode === "hybrid" && job.role === "carry" && capable.some((w) =>
        w.role !== "cook"
      ) &&
        this.elapsedS - since < 90;
      const free = capable.filter((w) =>
        !this.assignments.has(w.id) && (!reserveCarrier || w.role !== "cook")
      );
      // Leave knives and hot-pot work to an available cook; let robots do the carrying.
      const cost = (w: MealWorker) =>
        Math.hypot(w.position[0] - x, w.position[1] - y) +
        (w.role === "cook" && job.role !== "chef" ? 18 : 0);
      free.sort((a, b) => cost(a) - cost(b) || a.id.localeCompare(b.id));
      const worker = free[0];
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
  /** Return an unfinished, unheld job to the crew when its worker's body is changed. */
  releaseWorker(id: string) {
    const job = this.assignments.get(id);
    if (!job) return;
    if (job.phase === "deliver") throw new Error("Place the carried load before changing this robot");
    this.interrupted.set(job.id, job.progress);
    this.assignments.delete(id);
  }
  advance(dt: number, crew: MealWorker[], portions: "recipe" | "measured" = "recipe") {
    if (!Number.isFinite(dt) || dt <= 0 || dt > 2.5) {
      throw new Error("Meal clock requires a finite step in (0, 2.5] s");
    }
    if (this.finished) return;
    this.elapsedS += dt;
    this.fillingWater = false;
    this.washingProduce = false;
    this.updateHeat(dt);
    this.dispatch(crew);
    for (const worker of crew) {
      if (worker.role === "cook") this.humanOnShiftS += dt;
      else if (this.mode === "hybrid") this.robotOnShiftS += dt;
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
        a.progress = 0;
        continue;
      }
      if (worker.handReady && !worker.handReady(a)) continue;
      const transfer = job.from !== job.to;
      const lot = job.cargo ? this.lots[job.cargo] : undefined;
      if (
        lot && (a.phase === "collect" ? lot.at !== job.from || lot.holder !== null : lot.holder !== worker.id)
      ) continue;
      const active = Math.min(dt, this.remainingWorkS(a));
      if (a.id === "water") {
        this.pasta.add(0, ingredients.pastaWaterKg * active / job.seconds, 18);
        this.fillingWater = true;
      }
      if (a.id === "wash") this.washingProduce = true;
      a.progress += active;
      if (a.progress < job.seconds / (transfer ? 2 : 1)) continue;
      if (portions === "measured") {
        if (a.id === "knife" && this.cutting.snapshot().strokes === 0) continue;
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
  }
}
