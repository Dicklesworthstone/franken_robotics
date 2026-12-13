import {expect, test} from "bun:test";
import {blake3} from "@noble/hashes/blake3.js";
import {bytesToHex, utf8ToBytes} from "@noble/hashes/utils.js";
import {
  BADAS_STEPS, BADAS_STEP_S, BADAS_WINDOW_S, COLLISION_N, LABEL_SPEC, NEAR_MISS_MPS, NEAR_MISS_TTC_S, SafetyTrack,
  badasRiskTarget, unicycleRepresentable, type SafetySample,
} from "./kitchen/safety_labels";
import {ContactSeverityMonitor, ISO_TS_15066_REGIONS} from "./kitchen/contact_severity";

const registry = new URL("../../registries/", import.meta.url);
const specBytes = new Uint8Array(await Bun.file(new URL("kitchen_safety_labels.json", registry)).arrayBuffer());
const spec = JSON.parse(new TextDecoder().decode(specBytes));
const fixture = await Bun.file(new URL("kitchen_safety_labels.fixture.json", registry)).json();
const rust = await Bun.file(new URL("../../crates/frob-worldmodel/src/kitchen_safety_labels.rs", import.meta.url)).text();

function rustConst(name: string): string {
  const m = rust.match(new RegExp(`pub const ${name}: [^=]+= ([^;]+);`));
  if (!m) throw new Error(`no ${name} in the Rust spec module`);
  return m[1]!.replace(/"/g, "");
}

test("the web constants come from the one spec file, whose pinned digest the Rust data engine pins too", () => {
  const domain = utf8ToBytes("kitchen-safety-labels");
  const digest = bytesToHex(blake3(new Uint8Array([...domain, 0, ...specBytes])));
  expect(digest, "registries/kitchen_safety_labels.json changed: give it a new id and pin its digest in " +
    "safety_labels.ts and kitchen_safety_labels.rs").toBe(LABEL_SPEC.b3);
  expect(rustConst("LABEL_SPEC_B3")).toBe(LABEL_SPEC.b3);
  expect(rustConst("LABEL_SPEC_ID")).toBe(LABEL_SPEC.id);
  expect(LABEL_SPEC.id).toBe("kitchen-safety-labels/3");
  expect([COLLISION_N, NEAR_MISS_TTC_S, NEAR_MISS_MPS, BADAS_STEP_S, BADAS_STEPS, BADAS_WINDOW_S]).toEqual([
    spec.collision.contact_n_at_least, spec.near_miss.ttc_s_below, spec.near_miss.closing_mps_at_least,
    spec.grid.step_s, spec.grid.steps, spec.grid.window_s]);
  expect([COLLISION_N, NEAR_MISS_TTC_S, NEAR_MISS_MPS].map(String))
    .toEqual(["COLLISION_N", "NEAR_MISS_TTC_S", "NEAR_MISS_CLOSING_MPS"].map(n => String(Number(rustConst(n)))));
  expect(spec.reality).toBe("no-claim");
  expect(spec.collision.provenance).toContain("assumed");
  expect(spec.near_miss.nexar_note).toContain("stand-in");
  // The body model was chosen by a rule declared before the measurement, recorded with the number that decided it.
  expect(spec.body_model.gate.decision).toBe("adopt posed solids");
  expect(spec.body_model.gate.share_changed).toBeGreaterThanOrEqual(0.1);
  expect(spec.body_model.robots).toContain("posed contact solids");
});

test("the shared fixture is labelled as its hand derivation says, as the Rust engine labels it", () => {
  expect(fixture.spec).toBe(LABEL_SPEC.id);
  const track = new SafetyTrack();
  for (const s of fixture.samples as SafetySample[]) track.push(s);
  expect(track.length).toBe(641);
  for (const want of fixture.expected) {
    const label = track.label(want.t)!;
    expect(label, `label at ${want.t}`).not.toBeNull();
    for (const key of ["collision_in_s", "near_miss_in_s", "event_in_s", "pfl_exceed_in_s", "v0_mps"] as const) {
      if (want[key] === null) expect(label[key], `${key} at ${want.t}`).toBeNull();
      else expect(Math.abs(label[key]! - want[key]), `${key} at ${want.t}`).toBeLessThanOrEqual(fixture.tolerance);
    }
    expect([label.badas_risk_target, label.near_miss, label.pfl_exceed, label.unicycle_representable], `at ${want.t}`)
      .toEqual([want.badas_risk_target, want.near_miss, want.pfl_exceed, want.unicycle_representable]);
    expect(label.label_spec).toEqual({id: LABEL_SPEC.id, b3: LABEL_SPEC.b3});
  }
  const straight = track.label(12.5)!;
  straight.future.forEach(([ahead, left, turned], k) => {
    expect(Math.abs(ahead - 0.025 * (k + 1)) + Math.abs(left) + Math.abs(turned)).toBeLessThan(1e-9);
  });
  expect(track.label(14)).toBeNull();
});

test("the pfl_exceed tier carries the limits and gaps the grading code uses", () => {
  const tier = spec.pfl_exceed, monitor = new ContactSeverityMonitor();
  expect([monitor.enterM, monitor.exitM]).toEqual([tier.enter_gap_m, tier.exit_gap_m]);
  expect(Object.keys(tier.regions)).toEqual(Object.keys(ISO_TS_15066_REGIONS));
  for (const [name, r] of Object.entries(ISO_TS_15066_REGIONS)) {
    expect(tier.regions[name], name).toEqual({quasi_static_n: r.quasiStaticN, spring_n_per_mm: r.springNPerMm,
      mass_kg: r.massKg, transient_factor: r.transientFactor, transient_provenance: r.transient});
  }
  expect(tier.note).toContain("no claim of conformity");
});

test("BADAS's window rule: inclusive positive bound, ambiguous band, negatives and an event already in view", () => {
  expect([0, 1.5, 1.5 + 1e-6, 5, 5 + 1e-6].map(d => badasRiskTarget(false, d))).toEqual([1, 1, null, null, 0]);
  expect(badasRiskTarget(false, null)).toBe(0);
  expect(badasRiskTarget(true, 0.5)).toBeNull();
});

test("unicycle representability: straight and arcs pass, sidestep, turning in place and reversing do not", () => {
  const steps = Array.from({length: BADAS_STEPS}, (_, k) => (k + 1) * BADAS_STEP_S);
  const straight = steps.map(t => [0.3 * t, 0, 0]), ahead = steps.map(() => [0.3, 0, 0]);
  expect(unicycleRepresentable(straight, ahead, 0.3)).toBe(true);
  const w = 0.2, arc = steps.map(t => [Math.sin(w * t) / w * 0.3, (1 - Math.cos(w * t)) / w * 0.3, w * t]);
  expect(unicycleRepresentable(arc, steps.map(() => [0.3, 0, w]), 0.3)).toBe(true);
  expect(unicycleRepresentable(steps.map(t => [0, 0.2 * t, 0]), steps.map(() => [0, 0.2, 0]), 0)).toBe(false);
  expect(unicycleRepresentable(steps.map(t => [0, 0, 0.4 * t]), steps.map(() => [0, 0, 0.4]), 0)).toBe(false);
  expect(unicycleRepresentable(steps.map(t => [-0.1 * t, 0, 0]), steps.map(() => [-0.1, 0, 0]), 0)).toBe(false);
  // Moving as commanded but placed 0.2 m off the unicycle's path: outside the 0.15 m projection bound.
  expect(unicycleRepresentable(straight.map(p => [p[0]!, p[1]! + 0.2, p[2]!]), ahead, 0.3)).toBe(false);
});
