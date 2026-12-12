/**
 * The physics switch restarts the chosen kitchen shift using planar kinematics or FrankenSim's world.
 * The panel shows the focal robot's bumper force and footprint estimates against low fixture boxes and
 * world-tracked robots. It tallies events observed at HUD updates.
 */
import { ARCHETYPE_CATALOG } from "./frankensim_physics";
import type { CommissaryFleetController } from "./lie_fleet";
import type { KitchenMealService } from "./meal_service";
import { COLLISION_N, NEAR_MISS_MPS, NEAR_MISS_TTC_S, sampleFromWorld, type FloorBox, type SafetySample } from "./safety_labels";
import { WORLD_ARCHETYPES, type WorldPhysics, type WorldRobotReading } from "./world_fleet";
import { WorldWorkerFleet } from "./world_worker_fleet";
import { includeMovingFixtures, physicalFixtures } from "./moving_fixtures";

type ShiftSetup = Pick<KitchenMealService, "mode" | "menu" | "startAt">;
const worldTitle = "FrankenSim simulates the feet, contacts and carried loads of Optimus, G1 and the arm-dog. Click to restart with planar physics.";
const footprintScope = "This footprint estimate covers fixture boxes starting below 1 m and robots with live world readings.";

export function useWorldPhysics(query: URLSearchParams) {
  return query.get("physics") !== "planar";
}

/** The page's address with world physics on or off. */
export function physicsHref(href: string, world: boolean, shift?: ShiftSetup | null): string {
  const url = new URL(href);
  url.searchParams.set("physics", world ? "world" : "planar");
  if (shift) {
    url.searchParams.set("crew", shift.mode);
    url.searchParams.set("menu", shift.menu);
    url.searchParams.set("opening", shift.startAt);
  }
  return url.toString();
}

/** The header's physics switch: shows which physics runs, and reloads the kitchen with the other. */
export function initPhysicsSwitch(query: URLSearchParams, shift?: () => ShiftSetup | null | undefined) {
  const button = document.getElementById("physics-mode") as HTMLButtonElement | null;
  if (!button) return;
  const world = useWorldPhysics(query);
  button.dataset.world = String(world);
  // Built once; each frame only the world's step time changes ("FrankenSim" is dropped on a phone's header).
  button.replaceChildren();
  if (world) {
    const wide = document.createElement("span"), mode = document.createElement("span"), step = document.createElement("span");
    wide.className = "wide-only";
    wide.textContent = "FrankenSim ";
    mode.id = "world-physics-status";
    mode.textContent = "world starting";
    step.id = "physics-step";
    button.append(wide, mode, step);
  } else {
    button.append("Planar physics");
  }
  button.title = world
    ? worldTitle
    : "Robots move on the planar fleet model. Click to run them in FrankenSim's world, under whole-body control.";
  button.addEventListener("click", () => location.assign(physicsHref(location.href, !world, shift?.())));
}

/** A robot's contact and close-call tally over the shift, counted as each begins. */
export interface Tally {
  contacts: number;
  close: number;
  touching: boolean;
  closing: boolean;
}

const tallies = new Map<string, Tally>();
/** The simulation time last shown: a reset takes it back, and the shift's tallies start again. */
let lastSimS = -Infinity;

/** The tally after one more sample: a contact or a close call counts once, when it begins. */
export function tally(t: Tally | undefined, s: SafetySample): Tally {
  const e = sampleEvents(s), was = t ?? { contacts: 0, close: 0, touching: false, closing: false };
  return {
    contacts: was.contacts + (e.contact && !was.touching ? 1 : 0),
    close: was.close + (e.close && !was.closing ? 1 : 0),
    touching: e.contact,
    closing: e.close,
  };
}

/** Whether a sample is a contact (as the labels count a collision) or a close call (a near miss as it happens). */
export function sampleEvents(s: SafetySample): { contact: boolean; close: boolean } {
  return {
    contact: s.contact_peak_n >= COLLISION_N && s.contact_with !== "self",
    close: s.ttc_s !== null && s.ttc_s > 0 && s.ttc_s < NEAR_MISS_TTC_S && (s.ttc_speed_mps ?? 0) >= NEAR_MISS_MPS,
  };
}

function what(id: string | null): string {
  return id === "static" ? "fixture" : id ?? "—";
}

/** Each world robot's contacts over the last tick, for `getStats`, in the world-safety frames' terms: the strongest
 * total force from one other body over the tick's substeps (what the collision label reads) and at its end [N], what
 * it was from and on which link, the tick's contact impulse [N·s], and the substep the peak was read in [s]. */
export function worldContactStats(world: Pick<WorldPhysics, "has" | "read">, ids: readonly string[]) {
  const out: Record<string, { contact_peak_n: number; contact_n: number; contact_with: string | null;
    contact_link: string | null; contact_impulse_ns: number; substep_s: number }> = {};
  for (const id of ids) {
    const r = world.has(id) ? world.read(id) : null;
    if (!r) continue;
    const b = r.bumper;
    out[id] = { contact_peak_n: b.forceN, contact_n: b.lastN, contact_with: b.with, contact_link: b.link,
      contact_impulse_ns: b.impulseNs, substep_s: b.substepS };
  }
  return out;
}

/** Each world robot's joint torques since the world was built, for `getStats`, when the page reads them back
 * (`?torques=1`): per joint (figure names), its rated effort, largest delivered |torque| and their ratio [N·m], time
 * above the effort [s] and energy [J]. Robots without a readback are left out. */
export function worldTorqueStats(world: Pick<WorldPhysics, "has" | "read">, ids: readonly string[]) {
  const out: Record<string, NonNullable<WorldRobotReading["torque"]>> = {};
  for (const id of ids) {
    const t = world.has(id) ? world.read(id)?.torque : undefined;
    if (t) out[id] = t;
  }
  return out;
}

/** The contact KPI for a sample: its value, its tooltip, and its tone. The force is the strongest total force from one
 * other body over the tick's substeps (what the collision label reads); the tooltip adds the tick's contact impulse and
 * the substep the force was read in. */
export function contactKpi(s: SafetySample, fallen: boolean): { text: string; title: string; tone?: "hit" } {
  if (fallen) return { text: "Fallen", title: "Its body is down", tone: "hit" };
  const n = s.contact_peak_n.toFixed(0);
  const detail = ` (${s.contact_impulse_ns.toFixed(2)} N·s this tick; peak read in a ${(s.substep_s * 1000).toFixed(0)} ms substep)`;
  if (sampleEvents(s).contact) return { text: `${n} N`, title: `On its ${s.contact_link} from ${what(s.contact_with)}${detail}`, tone: "hit" };
  return {
    text: "None",
    title: s.contact_peak_n <= 0 ? "No non-floor bumper force reported"
      : s.contact_with === "self" ? `${n} N between its own links`
      : `${n} N from ${what(s.contact_with)}, under the ${COLLISION_N} N of a contact${detail}`,
  };
}

function set(id: string, value: string, title?: string, tone?: "warn" | "hit") {
  const el = document.getElementById(id);
  if (!el) return;
  el.textContent = value;
  if (title !== undefined) el.title = title;
  el.style.color = tone === "hit" ? "#ff695d" : tone === "warn" ? "#f2c37f" : "";
}

/**
 * Each frame: every world robot's contacts and close calls counted, and the focal robot's shown (its world contact
 * also as the shield's HIT, which otherwise reads the planar model's bumper).
 */
export function updateWorldView(controller: CommissaryFleetController, focal: string | null) {
  const world = controller.worldPhysics, row = document.getElementById("world-kpis");
  if (!world) { if (row) row.hidden = true; return; }
  const error = world instanceof WorldWorkerFleet ? world.error : null;
  const button = document.getElementById("physics-mode"), mode = document.getElementById("world-physics-status");
  if (button) button.title = error ? `FrankenSim world unavailable (${error.split("\n")[0]}). Click to restart with planar physics.` : worldTitle;
  if (controller.sim_time_s < lastSimS) tallies.clear();
  lastSimS = controller.sim_time_s;
  const readings = new Map<string, WorldRobotReading>();
  const archetype = new Map<string, string>();
  for (const r of controller.robots) {
    const q = !error && r.joints.physics === "frankensim-world" && world.has(r.id) ? world.read(r.id) : null;
    if (!q) continue;
    readings.set(r.id, q);
    archetype.set(r.id, r.archetype_id);
  }
  const waiting = !readings.size && controller.robots.some(r => WORLD_ARCHETYPES.has(r.archetype_id));
  if (mode) mode.textContent = error ? "world unavailable" : waiting ? "world starting" : "world physics";
  const step = document.getElementById("physics-step");
  if (step) step.textContent = readings.size ? ` · ${world.lastStepMs.toFixed(0)} ms` : "";
  const moving = controller.movingFixtures;
  const boxes: FloorBox[] = physicalFixtures(controller.activeObstacles(), moving !== undefined).filter((o) => o.min_m[2] < 1)
    .map((o) => ({ id: o.id, min: [o.min_m[0], o.min_m[1]], max: [o.max_m[0], o.max_m[1]] }));
  const radius = (id: string) => ARCHETYPE_CATALOG[archetype.get(id) ?? ""]?.collision_radius_m ?? 0.3;
  let shown: SafetySample | null = null;
  for (const id of readings.keys()) {
    const body = ARCHETYPE_CATALOG[archetype.get(id) ?? ""];
    const s = includeMovingFixtures(sampleFromWorld(controller.sim_time_s, id, readings, radius, boxes),
      radius(id), body?.height_m ?? 1, moving, controller.fixtureStepS);
    tallies.set(id, tally(tallies.get(id), s));
    if (id === focal) shown = s;
  }
  if (row) row.hidden = !shown;
  if (!shown || !focal) {
    for (const id of ["world-contact", "world-ttc", "world-gap", "world-tally"]) set(id, "—", "");
    return;
  }
  const s: SafetySample = shown, e = sampleEvents(s), t = tallies.get(focal)!;
  const kpi = contactKpi(s, readings.get(focal)!.fallen);
  set("world-contact", kpi.text, kpi.title, kpi.tone);
  set("world-ttc", s.ttc_s === null ? "> 6.4 s" : `${s.ttc_s.toFixed(1)} s`,
    s.ttc_s === null ? `6.4 s projection at the current velocity. ${footprintScope}` : `To ${what(s.ttc_with)}, closing at ${(s.ttc_speed_mps ?? 0).toFixed(2)} m/s. ${footprintScope}`,
    e.close ? "warn" : undefined);
  set("world-gap", `${Math.max(0, s.clearance_m).toFixed(2)} m`, `Footprint to ${what(s.nearest)}. ${footprintScope}`);
  set("world-tally", `${t.contacts} · ${t.close}`, "Events observed at HUD updates during this shift. Contacts require at least 20 N. A footprint approach requires less than 0.5 s to contact and a closing speed of at least 0.15 m/s.",
    t.contacts ? "warn" : undefined);
  if (e.contact) set("risk", `HIT ${s.contact_peak_n.toFixed(0)}N`, undefined, "hit");
}
