/**
 * The kitchen page's view of FrankenSim's world physics: the header's physics switch (planar kinematics or FrankenSim's
 * world, a reload either way, as the world is attached at boot), and for the focal robot in the world its contacts,
 * time to contact and footprint gap, with a tally over the shift, from the same ground truth the safety labels give
 * (`safety_labels.ts`).
 */
import { ARCHETYPE_CATALOG } from "./frankensim_physics";
import type { CommissaryFleetController } from "./lie_fleet";
import { COLLISION_N, NEAR_MISS_MPS, NEAR_MISS_TTC_S, sampleFromWorld, type FloorBox, type SafetySample } from "./safety_labels";
import type { WorldRobotReading } from "./world_fleet";

/** The page's address with world physics on or off. */
export function physicsHref(href: string, world: boolean): string {
  const url = new URL(href);
  if (world) url.searchParams.set("physics", "world");
  else url.searchParams.delete("physics");
  return url.toString();
}

/** The header's physics switch: shows which physics runs, and reloads the kitchen with the other. */
export function initPhysicsSwitch(query: URLSearchParams) {
  const button = document.getElementById("physics-mode") as HTMLButtonElement | null;
  if (!button) return;
  const world = query.get("physics") === "world";
  button.dataset.world = String(world);
  // Built once; each frame only the world's step time changes ("FrankenSim" is dropped on a phone's header).
  button.replaceChildren();
  if (world) {
    const wide = document.createElement("span"), step = document.createElement("span");
    wide.className = "wide-only";
    wide.textContent = "FrankenSim ";
    step.id = "physics-step";
    button.append(wide, "world physics", step);
  } else {
    button.append("Planar physics");
  }
  button.title = world
    ? "Every robot walks under whole-body control in FrankenSim's world: its feet, its contacts and the loads in its hands "
      + "are simulated. Click for the planar fleet model."
    : "Robots move on the planar fleet model. Click to run them in FrankenSim's world, under whole-body control.";
  button.addEventListener("click", () => location.assign(physicsHref(location.href, !world)));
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
    contact: s.contact_n >= COLLISION_N && s.contact_with !== "self",
    close: s.ttc_s !== null && s.ttc_s > 0 && s.ttc_s < NEAR_MISS_TTC_S && (s.ttc_speed_mps ?? 0) >= NEAR_MISS_MPS,
  };
}

function what(id: string | null): string {
  return id === "static" ? "fixture" : id ?? "—";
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
  if (row) row.hidden = !world;
  if (!world) return;
  const step = document.getElementById("physics-step");
  if (step) step.textContent = ` · ${world.lastStepMs.toFixed(0)} ms`;
  if (controller.sim_time_s < lastSimS) tallies.clear();
  lastSimS = controller.sim_time_s;
  const readings = new Map<string, WorldRobotReading>();
  const archetype = new Map<string, string>();
  for (const r of controller.robots) {
    const q = world.has(r.id) ? world.read(r.id) : null;
    if (!q) continue;
    readings.set(r.id, q);
    archetype.set(r.id, r.archetype_id);
  }
  if (!readings.size) return;
  const boxes: FloorBox[] = controller.activeObstacles().filter((o) => o.min_m[2] < 1)
    .map((o) => ({ id: o.id, min: [o.min_m[0], o.min_m[1]], max: [o.max_m[0], o.max_m[1]] }));
  const radius = (id: string) => ARCHETYPE_CATALOG[archetype.get(id) ?? ""]?.collision_radius_m ?? 0.3;
  let shown: SafetySample | null = null;
  for (const id of readings.keys()) {
    const s = sampleFromWorld(controller.sim_time_s, id, readings, radius, boxes);
    tallies.set(id, tally(tallies.get(id), s));
    if (id === focal) shown = s;
  }
  if (!shown || !focal) {
    for (const id of ["world-contact", "world-ttc", "world-gap", "world-tally"]) set(id, "—");
    return;
  }
  const s: SafetySample = shown, e = sampleEvents(s), t = tallies.get(focal)!;
  if (readings.get(focal)!.fallen) set("world-contact", "Fallen", "Its body is down", "hit");
  else if (e.contact) set("world-contact", `${s.contact_n.toFixed(0)} N`, `On its ${s.contact_link} from ${what(s.contact_with)}`, "hit");
  else {
    set("world-contact", "None", s.contact_n <= 0 ? "Only its feet on the floor"
      : s.contact_with === "self" ? `${s.contact_n.toFixed(0)} N between its own links`
      : `${s.contact_n.toFixed(0)} N from ${what(s.contact_with)}, under the ${COLLISION_N} N of a contact`);
  }
  set("world-ttc", s.ttc_s === null ? "> 6.4 s" : `${s.ttc_s.toFixed(1)} s`,
    s.ttc_s === null ? "Holding its velocity, it touches nothing within 6.4 s" : `To ${what(s.ttc_with)}, closing at ${(s.ttc_speed_mps ?? 0).toFixed(2)} m/s`,
    e.close ? "warn" : undefined);
  set("world-gap", `${Math.max(0, s.clearance_m).toFixed(2)} m`, `Footprint to ${what(s.nearest)}`);
  set("world-tally", `${t.contacts} · ${t.close}`, "This shift: contacts of 20 N or more · close calls (closing at 0.15 m/s or more, under 0.5 s from touching)",
    t.contacts ? "warn" : undefined);
  if (e.contact) set("risk", `HIT ${s.contact_n.toFixed(0)}N`, undefined, "hit");
}
