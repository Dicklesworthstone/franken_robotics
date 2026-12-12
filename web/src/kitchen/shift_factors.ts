/**
 * Seeded factor brackets for the headless meal shift (`kitchen_service_mechanics.ts --factors file --seed N`).
 *
 * A factor file names each uncertain input of the shift, its bracket, its nominal (today's) value and where that value
 * comes from (`assumed`, `generic` or `published-anchor`). A run takes each factor at its nominal value, at a pinned
 * value or bracket end (`--at id=low|high|nominal|<number>`), or drawn within its bracket from a counter-based stream
 * keyed by (seed, factor): the same seed gives the same draws in any order and any process, and no factor's draw
 * depends on another's. Nothing here reads a clock or `Math.random`.
 *
 * With no factor file the runner applies nothing, so its output is unchanged; at their nominal values the factors
 * are applied as exact identities (multiplying by 1, the default walk speed, a zero offset).
 */
import { ARCHETYPE_CATALOG } from "./frankensim_physics";

export type Provenance = "assumed" | "generic" | "published-anchor";
export const PROVENANCES: readonly Provenance[] = ["assumed", "generic", "published-anchor"];

/** How each factor reaches the shift, and the values it may take. */
export const FACTOR_KINDS = {
  /** Multiple of every job's scenario labour seconds (`labour:<job>` scales one job's). */
  labour: { unit: "x", min: 0.25, max: 4 },
  /** Multiple of the nominal pan and tray tares the carriers bear. */
  tare: { unit: "x", min: 0.25, max: 4 },
  /** The cooks' walking speed [m/s]. */
  "cook-walk-speed": { unit: "m/s", min: 0.3, max: 2 },
  /** Multiple of every robot archetype's speed cap. */
  "robot-speed-cap": { unit: "x", min: 0.25, max: 2 },
  /** World physics read this many ticks late (planar physics has no reading delay). */
  "read-delay": { unit: "ticks", min: 0, max: 8, integer: true },
  /** Each robot's start pose moved by up to this much in x and in y [m]. */
  "start-jitter": { unit: "m", min: 0, max: 0.25 },
  /** Multiple of the range burners' full input. */
  "burner-power": { unit: "x", min: 0.25, max: 4 },
  /** Multiple of the vessels' heat loss (range-pot emissivity, off-range lumped coefficient). */
  "pot-heat-loss": { unit: "x", min: 0.25, max: 3 },
  /** Mechanics steps per second (1/30 s or 1/32 s steps). */
  "step-rate": { unit: "steps/s", min: 20, max: 60, integer: true },
  /** Ticks by which the one-second cooking and report cadence is offset from the first tick. */
  "start-offset": { unit: "ticks", min: 0, max: 59, integer: true },
} as const;
export type FactorKind = keyof typeof FACTOR_KINDS;

export interface FactorSpec {
  id: string;
  low: number;
  high: number;
  nominal: number;
  /** A discrete factor's values (its bracket is their range). */
  values?: number[];
  provenance: Provenance;
  /** Where the nominal value and the bracket come from. */
  source: string;
}

export interface FactorFile {
  schema: "frob.shift-factors/1";
  factors: FactorSpec[];
}

export const FACTOR_SCHEMA = "frob.shift-factors/1";

/** The kind of a factor id (`labour:knife` is a labour factor). */
export function factorKind(id: string): FactorKind | null {
  const kind = id.startsWith("labour:") && id.length > "labour:".length ? "labour" : id;
  return Object.hasOwn(FACTOR_KINDS, kind) ? kind as FactorKind : null;
}

/**
 * Validate a parsed factor file; returns it typed, or throws naming the first fault. `jobs`, when given, are the job
 * ids a `labour:<job>` factor may name.
 */
export function parseFactorFile(json: unknown, jobs?: readonly string[]): FactorFile {
  const fail = (where: string, why: string): never => { throw new Error(`factor file: ${where}: ${why}`); };
  if (!json || typeof json !== "object" || Array.isArray(json)) fail("root", "must be an object");
  const file = json as Record<string, unknown>;
  if (file.schema !== FACTOR_SCHEMA) fail("schema", `must be "${FACTOR_SCHEMA}"`);
  for (const key of Object.keys(file)) if (key !== "schema" && key !== "factors") fail(key, "unknown field");
  if (!Array.isArray(file.factors) || !file.factors.length) fail("factors", "must be a non-empty array");
  const seen = new Set<string>();
  const factors = (file.factors as unknown[]).map((raw, i): FactorSpec => {
    const at = `factors[${i}]`;
    if (!raw || typeof raw !== "object" || Array.isArray(raw)) fail(at, "must be an object");
    const f = raw as Record<string, unknown>;
    for (const key of Object.keys(f)) {
      if (!["id", "low", "high", "nominal", "values", "provenance", "source"].includes(key)) fail(`${at}.${key}`, "unknown field");
    }
    if (typeof f.id !== "string") return fail(`${at}.id`, "must be a string");
    const kind = factorKind(f.id);
    if (!kind) fail(`${at}.id`, `unknown factor "${f.id}" (known: ${Object.keys(FACTOR_KINDS).join(", ")}, labour:<job>)`);
    if (kind === "labour" && f.id !== "labour" && jobs && !jobs.includes(f.id.slice("labour:".length))) {
      fail(`${at}.id`, `no job "${f.id.slice("labour:".length)}" in this menu`);
    }
    if (seen.has(f.id)) fail(`${at}.id`, `"${f.id}" appears twice`);
    seen.add(f.id);
    const rule = FACTOR_KINDS[kind!];
    for (const key of ["low", "high", "nominal"] as const) {
      const v = f[key];
      if (typeof v !== "number" || !Number.isFinite(v)) fail(`${at}.${key}`, "must be a finite number");
      if ((v as number) < rule.min || (v as number) > rule.max) fail(`${at}.${key}`, `${v} ${rule.unit} is outside [${rule.min}, ${rule.max}]`);
      if ("integer" in rule && !Number.isInteger(v)) fail(`${at}.${key}`, "must be a whole number");
    }
    const low = f.low as number, high = f.high as number, nominal = f.nominal as number;
    if (!(low <= high)) fail(at, `low ${low} is above high ${high}`);
    if (nominal < low || nominal > high) fail(`${at}.nominal`, `${nominal} lies outside [${low}, ${high}]`);
    let values: number[] | undefined;
    if (f.values !== undefined) {
      if (!Array.isArray(f.values) || f.values.length < 2) fail(`${at}.values`, "must list at least two values");
      values = f.values as number[];
      for (const v of values) {
        if (typeof v !== "number" || !Number.isFinite(v) || v < low || v > high) fail(`${at}.values`, `${v} lies outside [${low}, ${high}]`);
        if ("integer" in rule && !Number.isInteger(v)) fail(`${at}.values`, `${v} must be a whole number`);
      }
      if (new Set(values).size !== values.length) fail(`${at}.values`, "repeats a value");
      if (!values.includes(low) || !values.includes(high) || !values.includes(nominal)) {
        fail(`${at}.values`, "must include low, high and nominal");
      }
    }
    if (!PROVENANCES.includes(f.provenance as Provenance)) fail(`${at}.provenance`, `must be one of ${PROVENANCES.join(", ")}`);
    if (typeof f.source !== "string" || !f.source.trim()) fail(`${at}.source`, "must name where the value comes from");
    return { id: f.id, low, high, nominal, ...(values ? { values } : {}), provenance: f.provenance as Provenance, source: f.source as string };
  });
  return { schema: FACTOR_SCHEMA, factors };
}

const MASK64 = (1n << 64n) - 1n;

/** splitmix64's finalizer: a bijective 64-bit mix. */
function mix64(z: bigint): bigint {
  z = (z + 0x9e3779b97f4a7c15n) & MASK64;
  z = ((z ^ (z >> 30n)) * 0xbf58476d1ce4e5b9n) & MASK64;
  z = ((z ^ (z >> 27n)) * 0x94d049bb133111ebn) & MASK64;
  return z ^ (z >> 31n);
}

/**
 * The `index`-th uniform draw in [0, 1) of the stream keyed by (seed, key): a 64-bit FNV-1a hash of the key's UTF-16
 * code units, mixed with the seed and the counter by splitmix64. Pure: no state, no clock.
 */
export function keyedUniform(seed: number, key: string, index = 0): number {
  if (!Number.isSafeInteger(seed) || seed < 0) throw new RangeError(`seed must be a whole number from 0, not ${seed}`);
  if (!Number.isSafeInteger(index) || index < 0) throw new RangeError(`draw index must be a whole number from 0, not ${index}`);
  let h = 0xcbf29ce484222325n;
  for (let i = 0; i < key.length; i++) h = ((h ^ BigInt(key.charCodeAt(i))) * 0x100000001b3n) & MASK64;
  const z = mix64(mix64(h ^ BigInt(seed)) ^ BigInt(index));
  return Number(z >> 11n) / 2 ** 53;
}

export type Pin = "low" | "high" | "nominal" | number;

export interface ResolvedFactors {
  seed: number | null;
  values: Record<string, number>;
  how: Record<string, "nominal" | "pinned" | "drawn">;
  provenance: Record<string, Provenance>;
}

/** Parse `--at` arguments (`id=low|high|nominal|<number>`). */
export function parsePins(args: readonly string[]): Record<string, Pin> {
  const pins: Record<string, Pin> = {};
  for (const arg of args) {
    const m = /^([a-z:-]+)=(low|high|nominal|-?[0-9.]+(?:e-?[0-9]+)?)$/.exec(arg);
    if (!m) throw new Error(`--at ${arg}: expected <factor>=low|high|nominal|<number>`);
    if (Object.hasOwn(pins, m[1]!)) throw new Error(`--at ${m[1]} given twice`);
    pins[m[1]!] = m[2] === "low" || m[2] === "high" || m[2] === "nominal" ? m[2] : Number(m[2]);
  }
  return pins;
}

/**
 * Each factor's value for one run: pinned (`--at`), else drawn from (seed, factor) when a seed is given, else nominal.
 * A continuous factor is drawn uniformly within its bracket; a discrete one uniformly among its values (or whole
 * numbers of its bracket).
 */
export function resolveFactors(file: FactorFile, seed: number | null, pins: Readonly<Record<string, Pin>> = {}): ResolvedFactors {
  for (const id of Object.keys(pins)) if (!file.factors.some((f) => f.id === id)) throw new Error(`--at ${id}: no such factor in the file`);
  const out: ResolvedFactors = { seed, values: {}, how: {}, provenance: {} };
  for (const f of file.factors) {
    const pin = pins[f.id], integer = "integer" in FACTOR_KINDS[factorKind(f.id)!];
    let value: number;
    if (pin !== undefined) {
      value = pin === "low" ? f.low : pin === "high" ? f.high : pin === "nominal" ? f.nominal : pin;
      if (!(value >= f.low && value <= f.high)) throw new Error(`--at ${f.id}=${pin}: outside [${f.low}, ${f.high}]`);
      if (f.values && !f.values.includes(value)) throw new Error(`--at ${f.id}=${pin}: not one of ${f.values.join(", ")}`);
      if (integer && !Number.isInteger(value)) throw new Error(`--at ${f.id}=${pin}: must be a whole number`);
      out.how[f.id] = "pinned";
    } else if (seed !== null) {
      const u = keyedUniform(seed, f.id);
      value = f.values ? f.values[Math.floor(u * f.values.length)]!
        : integer ? f.low + Math.floor(u * (f.high - f.low + 1)) : f.low + u * (f.high - f.low);
      out.how[f.id] = "drawn";
    } else {
      value = f.nominal;
      out.how[f.id] = "nominal";
    }
    out.values[f.id] = value;
    out.provenance[f.id] = f.provenance;
  }
  return out;
}

/** A factor's value, or its kind's identity when the file does not name it. */
export function factorValue(r: ResolvedFactors, id: string, identity: number): number {
  return Object.hasOwn(r.values, id) ? r.values[id]! : identity;
}

/** Resolve the clock actually used by the runner. A partial factor file leaves unrelated options alone. */
export function shiftTiming(factors: ResolvedFactors | undefined, world: boolean, delay: string, cameraStepS?: number) {
  const requested = Number(delay);
  if (!delay.trim() || !Number.isInteger(requested) || requested < 0 || requested > 8) {
    throw new Error("--read-delay is a whole number of ticks, 0 to 8");
  }
  if (!world && requested) throw new Error("--read-delay applies to world physics");
  const drawnDelay = factors?.values["read-delay"];
  if (drawnDelay !== undefined && requested) throw new Error("Give the reading delay by --read-delay or by the factor file, not both");
  const readDelay = world ? drawnDelay ?? requested : 0;
  const rate = factors?.values["step-rate"];
  const dt = cameraStepS ?? 1 / (rate ?? 30);
  const startOffset = factors?.values["start-offset"] ?? 0;
  if (startOffset >= Math.round(1 / dt)) throw new Error("The start offset must be under one second of ticks");
  const inactive: string[] = [];
  if (!world && drawnDelay) inactive.push("read-delay");
  if (cameraStepS && rate !== undefined && rate !== Math.round(1 / dt)) {
    if (rate !== 30) throw new Error("A step-rate factor needs the service clock");
    inactive.push("step-rate");
  }
  return { readDelay, dt, startOffset, inactive };
}

/** Per-job labour multiples: the global `labour` factor times each `labour:<job>` factor. */
export function labourMultiples(r: ResolvedFactors): { all: number; perJob: Record<string, number> } {
  const perJob: Record<string, number> = {};
  for (const [id, v] of Object.entries(r.values)) if (id.startsWith("labour:")) perJob[id.slice("labour:".length)] = v;
  return { all: factorValue(r, "labour", 1), perJob };
}

/** Scale every robot archetype's speed cap in place (a scale of 1 changes nothing). Returns the archetypes scaled. */
export function scaleRobotSpeedCaps(scale: number): string[] {
  if (scale === 1) return [];
  if (!(scale > 0)) throw new RangeError(`robot speed cap scale must be positive, not ${scale}`);
  const ids: string[] = [];
  for (const spec of Object.values(ARCHETYPE_CATALOG)) {
    spec.max_speed_mps *= scale;
    ids.push(spec.id);
  }
  return ids;
}

/** Each robot's start offset [m] for a jitter radius: x and y each uniform in [-radius, radius], keyed by the robot. */
export function startJitter(seed: number, radius: number, robotIds: readonly string[]): Map<string, [number, number]> {
  const out = new Map<string, [number, number]>();
  if (radius === 0) return out;
  for (const id of robotIds) {
    out.set(id, [radius * (2 * keyedUniform(seed, "start-jitter:" + id, 0) - 1), radius * (2 * keyedUniform(seed, "start-jitter:" + id, 1) - 1)]);
  }
  return out;
}
