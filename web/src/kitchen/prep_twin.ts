/**
 * Digital twins of the kitchen's motor-driven prep equipment and portion scales, compiled from
 * `apps/kitchen_prep_wasm`:
 *
 * - every motor is FrankenSim's squirrel-cage induction machine (fs-phs), its equivalent circuit solved from
 *   the motor's nameplate, with its winding temperature and thermal protector;
 * - the rotary slicer's passes are cut by FrankenSim's rotary slicer (fs-solid: Atkins slice-push mechanics,
 *   Archard edge wear, fat smearing) on FrankenSim's food cards;
 * - the S-blade processor's batch is reduced by FrankenSim's population-balance comminution, fed the shaft
 *   power its motor delivers;
 * - the 20 qt planetary mixer works dough by a power-law Metzner–Otto mixing model with development and
 *   viscous heating on FrankenSim's dough cards;
 * - the portion scale is its load cell, filter, divisions and motion detection.
 *
 * The crate's module notes name every estimate. Step each twin with the kitchen's elapsed time; a step of up
 * to a few seconds is fine (the motors sub-step their supply cycles internally).
 */

/** Food codes the twins take. */
export const PrepFood = {
  rawCarrot: 0,
  rawOnion: 1,
  rawPotato: 2,
  agedCheddar: 3,
  rawBeef: 4,
  crustyBread: 5,
  breadDough60: 10,
  breadDough70: 11,
  pizzaDough62: 12,
} as const;
export type PrepFoodCode = (typeof PrepFood)[keyof typeof PrepFood];

/** The wasm-bindgen class `apps/kitchen_prep_wasm` exports (its `src/web.rs`). */
export interface PrepTwinHandle {
  add_slicer(roomC: number): number;
  slicer_switch(i: number, on: boolean): void;
  slicer_pass(
    i: number, food: number, tempC: number, widthM: number, heightM: number, thicknessM: number, carriageMS: number,
  ): void;
  step_slicer(i: number, dtS: number): Float64Array;
  add_processor(roomC: number): number;
  processor_load(i: number, food: number, massKg: number, pieceM: number, tempC: number): void;
  processor_unload(i: number): Float64Array;
  processor_switch(i: number, on: boolean): void;
  step_processor(i: number, dtS: number): Float64Array;
  add_mixer(roomC: number): number;
  mixer_load(i: number, food: number, massKg: number, tempC: number): void;
  mixer_unload(i: number): Float64Array;
  mixer_set(i: number, on: boolean, speed: number, guardClosed: boolean, bowlUp: boolean): void;
  step_mixer(i: number, dtS: number): Float64Array;
  add_scale(): number;
  scale_place(i: number, massKg: number, dropM: number): void;
  scale_remove(i: number, massKg: number): void;
  scale_tare(i: number): void;
  step_scale(i: number, dtS: number): Float64Array;
  free(): void;
}

export interface PrepTwinBindings {
  PrepTwin: (new () => PrepTwinHandle) & {
    slicer_fields(): string[];
    processor_fields(): string[];
    mixer_fields(): string[];
    scale_fields(): string[];
  };
}

let loading: Promise<PrepTwinBindings> | null = null;

/** Load the prep twin module the site serves at `/kitchen/prep/`. */
export function loadPrepTwin(url = "/kitchen/prep/frob_kitchen_prep.js"): Promise<PrepTwinBindings> {
  loading ??= (async () => {
    const bindings = await import(/* @vite-ignore */ url);
    await bindings.default();
    return bindings as PrepTwinBindings;
  })().catch((error) => {
    loading = null;
    throw error;
  });
  return loading;
}

const SLICER = [
  "motorRpm", "knifeRpm", "knifeAngleRad", "electricW", "lineCurrentA", "motorC", "carriage", "cutting",
  "edgeRadiusUm", "tripped", "stalled", "copperHeatW", "knifeWorkW", "slabs", "slicedKg", "slabMassKg",
  "slabWarmingK", "pushForceN", "sliceForceN", "fatSmearing", "bluntCrushing", "bruisedMoistureKg",
] as const;
const PROCESSOR = [
  "bladeRpm", "bladeAngleRad", "electricW", "lineCurrentA", "motorC", "shaftW", "batchKg", "batchC", "d50Mm",
  "d32Mm", "pieces", "fractureJ", "overheated", "tripped", "stalled", "loaded",
] as const;
const MIXER = [
  "hookRpm", "hookAngleRad", "orbitAngleRad", "motorRpm", "motorTorqueNm", "hookW", "electricW", "lineCurrentA",
  "motorC", "doughKg", "doughC", "doughRiseK", "specificWorkKjKg", "development", "consistencyPaSn", "tripped",
  "stalled", "interlocked",
] as const;
const SCALE = ["shownKg", "trueKg", "filteredKg", "stable", "overload", "deflectionMm", "electricW"] as const;

const FLAGS = new Set<string>([
  "cutting", "tripped", "stalled", "fatSmearing", "bluntCrushing", "overheated", "loaded", "interlocked", "stable",
  "overload",
]);

function named<K extends readonly string[]>(keys: K, values: Float64Array): Record<K[number], number | boolean> {
  if (values.length !== keys.length) throw new Error(`Prep twin returned ${values.length} values for ${keys.length} fields`);
  const out = {} as Record<K[number], number | boolean>;
  keys.forEach((k, i) => {
    (out as Record<string, number | boolean>)[k] = FLAGS.has(k) ? values[i] !== 0 : values[i]!;
  });
  return out;
}

export interface SlicerState {
  motorRpm: number; knifeRpm: number; knifeAngleRad: number; electricW: number; lineCurrentA: number; motorC: number;
  /** Carriage progress through the current pass, 0 at rest. */
  carriage: number; cutting: boolean; edgeRadiusUm: number; tripped: boolean; stalled: boolean; copperHeatW: number;
  knifeWorkW: number; slabs: number; slicedKg: number; slabMassKg: number; slabWarmingK: number; pushForceN: number;
  sliceForceN: number; fatSmearing: boolean; bluntCrushing: boolean; bruisedMoistureKg: number;
}
export interface ProcessorState {
  bladeRpm: number; bladeAngleRad: number; electricW: number; lineCurrentA: number; motorC: number; shaftW: number;
  batchKg: number; batchC: number; d50Mm: number; d32Mm: number; pieces: number; fractureJ: number;
  /** Past FrankenSim's 40 C degradation limit: emulsions break, herbs brown. */
  overheated: boolean; tripped: boolean; stalled: boolean; loaded: boolean;
}
export interface MixerState {
  hookRpm: number; hookAngleRad: number; orbitAngleRad: number; motorRpm: number; motorTorqueNm: number; hookW: number;
  electricW: number; lineCurrentA: number; motorC: number; doughKg: number; doughC: number;
  /** Dough temperature rise since it went in (the baker's friction factor) [K]. */
  doughRiseK: number; specificWorkKjKg: number;
  /** Consistency as a share of its developed peak. */
  development: number; consistencyPaSn: number; tripped: boolean; stalled: boolean; interlocked: boolean;
}
export interface ScaleState {
  /** The display, tared, in whole 2 g divisions (NaN while overloaded) [kg]. */
  shownKg: number; trueKg: number; filteredKg: number; stable: boolean; overload: boolean; deflectionMm: number;
  electricW: number;
}

export const stepSlicer = (t: PrepTwinHandle, i: number, dtS: number) => named(SLICER, t.step_slicer(i, dtS)) as unknown as SlicerState;
export const stepProcessor = (t: PrepTwinHandle, i: number, dtS: number) => named(PROCESSOR, t.step_processor(i, dtS)) as unknown as ProcessorState;
export const stepMixer = (t: PrepTwinHandle, i: number, dtS: number) => named(MIXER, t.step_mixer(i, dtS)) as unknown as MixerState;
export const stepScale = (t: PrepTwinHandle, i: number, dtS: number) => named(SCALE, t.step_scale(i, dtS)) as unknown as ScaleState;

/** The archetypes the prep twins stand for. A mixer fixture is not yet in the commissary's assembly. */
export const PREP_ARCHETYPES = {
  slicer: "NSF-SLICER-ROTARY",
  processor: "NSF-PROCESSOR-SBLADE",
  scale: "NSF-PORTION-SCALE-DIGI",
  mixer: "NSF-MIXER-PLANETARY-20QT",
} as const;

/** One twin per prep fixture of the assembly, keyed by fixture id. */
export function createPrepTwins(
  twin: PrepTwinHandle,
  fixtures: readonly { fixture_id: string; archetype_id: string }[],
  roomC: number,
) {
  const twins = new Map<string, { kind: keyof typeof PREP_ARCHETYPES; index: number }>();
  for (const f of fixtures) {
    if (f.archetype_id === PREP_ARCHETYPES.slicer) twins.set(f.fixture_id, { kind: "slicer", index: twin.add_slicer(roomC) });
    else if (f.archetype_id === PREP_ARCHETYPES.processor) {
      twins.set(f.fixture_id, { kind: "processor", index: twin.add_processor(roomC) });
    } else if (f.archetype_id === PREP_ARCHETYPES.scale) twins.set(f.fixture_id, { kind: "scale", index: twin.add_scale() });
    else if (f.archetype_id === PREP_ARCHETYPES.mixer) twins.set(f.fixture_id, { kind: "mixer", index: twin.add_mixer(roomC) });
  }
  return twins;
}

/** Field-name check against the module's own lists, so a reordered field cannot pass silently. */
export function checkPrepFields(bindings: PrepTwinBindings) {
  const snake = (k: string) => k.replace(/[A-Z]/g, (c) => "_" + c.toLowerCase());
  const lists: [readonly string[], string[]][] = [
    [SLICER, bindings.PrepTwin.slicer_fields()],
    [PROCESSOR, bindings.PrepTwin.processor_fields()],
    [MIXER, bindings.PrepTwin.mixer_fields()],
    [SCALE, bindings.PrepTwin.scale_fields()],
  ];
  for (const [mine, theirs] of lists) {
    const a = mine.map(snake).join(","), b = theirs.join(",");
    if (a !== b) throw new Error(`Prep twin fields changed: ${b} (expected ${a})`);
  }
}
