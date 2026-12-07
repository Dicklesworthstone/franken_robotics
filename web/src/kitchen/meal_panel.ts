import { KitchenMealService, type MealMenu, type MealWorker } from "./meal_service";

const elapsed = (s: number) => `${Math.floor(s / 60)}m ${Math.floor(s % 60).toString().padStart(2, "0")}s`;
export class ServicePanel {
  private status = document.querySelector<HTMLElement>("#meal-status")!;
  private progress = document.querySelector<HTMLProgressElement>("#meal-progress")!;
  private readings = document.querySelector<HTMLElement>("#meal-readings")!;
  private start = document.querySelector<HTMLButtonElement>("#meal-start")!;
  private heat = document.querySelector<HTMLButtonElement>("#meal-heat")!;
  private mode = document.querySelector<HTMLSelectElement>("#meal-crew")!;
  private menu = document.querySelector<HTMLSelectElement>("#meal-menu")!;
  private lastUpdate = -Infinity;
  private completed = new Map<string, { sec: number; humanSec: number; robotSec: number }>();
  constructor(start: (mode: "hybrid" | "human", menu: MealMenu) => void, advanceHeat: () => void) {
    this.start.disabled = false;
    this.start.onclick = () =>
      start(
        this.mode.value === "human" ? "human" : "hybrid",
        this.menu.value === "minestrone" ? "minestrone" : "soup-and-broccoli",
      );
    this.heat.onclick = advanceHeat;
  }
  update(
    batch: KitchenMealService | null,
    crew: MealWorker[],
    heatAllowed: boolean,
    contactCount: number,
    force = false,
  ) {
    const now = performance.now();
    if (!force && now - this.lastUpdate < 500) return;
    this.lastUpdate = now;
    this.heat.disabled = !heatAllowed;
    this.start.textContent = batch && !batch.finished ? "Restart service" : "Start service";
    if (!batch) {
      this.status.textContent = "Service ready";
      this.progress.value = 0;
      this.readings.replaceChildren();
      return;
    }
    this.progress.max = batch.jobCount;
    this.progress.value = batch.completed.size;
    this.status.textContent = batch.finished
      ? `Five family dishes at the pass · ${elapsed(batch.elapsedS)}`
      : `${batch.completed.size}/${batch.jobCount} steps · ${elapsed(batch.elapsedS)}`;
    const list = document.createDocumentFragment();
    const metric = (name: string, value: string) => {
      const term = document.createElement("dt"), detail = document.createElement("dd");
      term.textContent = name;
      detail.textContent = value;
      list.append(term, detail);
    };
    for (const w of crew) {
      const a = batch.assignments.get(w.id);
      if (a) metric(w.id, `${batch.label(a.id)} · ${batch.action(w)}`);
    }
    if (batch.pasta.contentsKg > 0) {
      metric(
        "Pasta pot",
        `${batch.pasta.temperatureC.toFixed(1)} °C · ${batch.pasta.contentsKg.toFixed(2)} kg`,
      );
    }
    if (batch.soup.contentsKg > 0) {
      metric("Soup pot", `${batch.soup.temperatureC.toFixed(1)} °C · ${batch.soup.contentsKg.toFixed(2)} kg`);
    }
    if (batch.menu === "soup-and-broccoli") {
      metric("Lemon broccoli", `${batch.side.stage} · ${batch.side.temperatureC.toFixed(1)} °C`);
    }
    if (batch.completed.has("knife")) {
      metric(
        "Carrot cut · FrankenSim",
        `${batch.lab.carrotForceN.toFixed(1)} N · ${batch.lab.carrotFractureJ.toFixed(3)} J per model cut`,
      );
    }
    metric("Active labour", `${elapsed(batch.humanWorkS)} human · ${elapsed(batch.robotWorkS)} robot`);
    metric("Swept contacts this step", String(contactCount));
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
      this.completed.set(batch.menu + "/" + batch.mode, {
        sec: batch.elapsedS,
        humanSec: batch.humanOnShiftS,
        robotSec: batch.robotOnShiftS,
      });
    }
    const mixed = this.completed.get(batch.menu + "/hybrid"),
      human = this.completed.get(batch.menu + "/human");
    if (mixed && human) {
      metric("Completed shifts", `Mixed ${elapsed(mixed.sec)} · cooks only ${elapsed(human.sec)}`);
      const paidSaved = human.humanSec - mixed.humanSec;
      if (paidSaved > 0 && mixed.robotSec > 0) {
        metric(
          "Break-even hourly robot cost",
          `${(100 * paidSaved / mixed.robotSec).toFixed(1)}% of the loaded hourly cost of one cook`,
        );
      } else metric("Labour cost", "The measured mixed shift saved no staffed cook time");
    }
    this.readings.replaceChildren(list);
  }
}
