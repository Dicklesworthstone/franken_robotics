/** Stream the shift's raw actuator traces in the layout read by tests/actuator_duty.rs.
 * Each world build starts a new file per robot. Joint columns follow body_q_names, before figure renaming. */
import { mkdirSync, readdirSync } from "node:fs";
import { join } from "node:path";
import type { KitchenWorldHandle } from "./frankensim_world";
import type { ShiftSummary } from "./shift_report";
import { figureJointName, type TorqueSink } from "./world_fleet";

interface Log {
  world: KitchenWorldHandle;
  sink: ReturnType<ReturnType<typeof Bun.file>["writer"]>;
  meta: { robot: string; archetype: string; joints: string[]; effortNm: number[]; columns: string[]; rows: number;
    firstS: number; lastS: number };
  path: string;
}

async function close(log: Log) {
  await log.sink.end();
  await Bun.write(`${log.path}.json`, JSON.stringify(log.meta));
}

const columns = (names: string[]) =>
  ["t", "span", ...names.flatMap(j => ["q", "qd", "tau", "peak", "energy"].map(c => `${j}:${c}`))];

export function openDutyLog(dir: string) {
  mkdirSync(dir, { recursive: true });
  if (readdirSync(dir).some(file => /\.(json|f32)$/.test(file))) {
    throw new Error("Use a fresh duty log directory to avoid mixing shifts");
  }
  const logs = new Map<string, Log>(), builds = new Map<string, number>();
  const pending: Promise<void>[] = [];
  const write: TorqueSink = (world, id, archetype, spanS, joints) => {
    const t = world.time(), q = world.body_q(id), qd = world.body_v(id);
    let log = logs.get(id);
    if (log?.world !== world) {
      if (log) pending.push(close(log));
      const n = (builds.get(id) ?? 0) + 1;
      builds.set(id, n);
      const path = `${dir}/${id}.${n}`, names = [...joints.keys()];
      log = {
        world, path, sink: Bun.file(`${path}.f32`).writer(),
        meta: { robot: id, archetype, joints: names, effortNm: Array.from(joints.values(), j => j.effortNm),
          columns: columns(names),
          rows: 0, firstS: t, lastS: t },
      };
      logs.set(id, log);
    }
    const row = new Float32Array(2 + 5 * joints.size);
    row[0] = t;
    row[1] = spanS;
    let k = 0;
    if (joints.size !== log.meta.joints.length) throw new Error(`${id}: joint count changed within build`);
    for (const [name, j] of joints) {
      if (name !== log.meta.joints[k] || j.effortNm !== log.meta.effortNm[k]) {
        throw new Error(`${id}: joint order or effort changed within build`);
      }
      const o = 2 + 5 * k;
      row[o] = q[7 + k]!;
      row[o + 1] = qd[6 + k]!;
      row[o + 2] = j.lastNm;
      row[o + 3] = j.peakNm;
      row[o + 4] = j.energyJ;
      k++;
    }
    log.sink.write(row);
    log.meta.lastS = t;
    log.meta.rows++;
  };
  return { write, finish() {
    for (const log of logs.values()) pending.push(close(log));
    logs.clear();
    return Promise.all(pending);
  } };
}

// Same generic motor classes and assumed assignments as actuator_duty.rs at 8a991432.
// The constant-parameter reference below uses the published fs-control preset fields
// (frankensim 9090fceeea). A prescribed load can exceed the motor's capabilities.
interface Motor {
  name: string;
  ratio: number;
  kt: number; // N·m/A, numerically equal to Ke in these SI presets
  amps: number; // continuous
  ohm: number;
  busV: number;
  thermalKPerW: number;
  capacityJPerK: number;
  derateC: number;
}

const go2: Motor = { name: "unitree_go2_qdd_hip_class", ratio: 6.33, kt: .118, amps: 11.5,
  ohm: .18, busV: 28.8, thermalKPerW: 2, capacityJPerK: 95, derateC: 90 };
const g1Knee: Motor = { name: "unitree_g1_7520_22_class", ratio: 22.5, kt: .105, amps: 15.5,
  ohm: .16, busV: 48, thermalKPerW: 1.4, capacityJPerK: 160, derateC: 95 };
const g1Hip: Motor = { ...g1Knee, name: "unitree_g1_7520_14_class", ratio: 4.5 * (1 + 48 / 22) };
const large: Motor = { name: "cycloidal_hip_class", ratio: 35, kt: .13, amps: 13.5,
  ohm: .20, busV: 48, thermalKPerW: 1.5, capacityJPerK: 175, derateC: 100 };
const shoulder: Motor = { name: "optimus_rotary_shoulder_class", ratio: 100, kt: .11, amps: 8.5,
  ohm: .28, busV: 52, thermalKPerW: 1.8, capacityJPerK: 130, derateC: 100 };

function motorFor(body: string, joint: string, effort: number): Motor | undefined {
  if (body === "g1") {
    if (/knee|hip_roll/.test(joint)) return g1Knee;
    if (joint.includes("hip") || joint === "waist_yaw_joint") return g1Hip;
    if (effort >= 20) return go2;
  }
  if (body === "optimus") {
    if (/hip\.(pitch|roll)|knee|ankle/.test(joint)) return large;
    if (effort >= 100) return shoulder;
    if (effort >= 10) return go2;
  }
  if (body === "quad-arm" || body === "arm-dog") return go2;
}

/** Analytic reference for the native drivetrain replay. Each last-substep torque is held
 * for its actual span. No current limiting, friction, inductance, gear losses or feedback. */
export class WindingDemand {
  temperatureC = 25;
  peakC = 25;
  copperJ = 0;
  overVoltageS = 0;
  hotS = 0;
  worstWindowNm?: number;
  private window: number[] = [];
  private start = 0;
  private spanS = 0;
  private tau2s = 0;
  constructor(readonly motor: Motor) {}

  step(dt: number, torque: number, velocity: number) {
    if (!Number.isFinite(dt) || !(dt > 0) || !Number.isFinite(torque) || !Number.isFinite(velocity)) {
      throw new RangeError("WindingDemand.step requires finite positive dt and finite torque and velocity");
    }
    const m = this.motor;
    const current = torque / (m.kt * m.ratio);
    const watts = current * current * m.ohm;
    this.copperJ += watts * dt;
    const thermalS = m.thermalKPerW * m.capacityJPerK;
    const gain = -Math.expm1(-dt / thermalS);
    this.temperatureC += (25 + watts * m.thermalKPerW - this.temperatureC) * gain;
    this.peakC = Math.max(this.peakC, this.temperatureC);
    if (this.temperatureC >= m.derateC) this.hotS += dt;
    if (Math.abs(current * m.ohm + m.kt * m.ratio * velocity) > m.busV) this.overVoltageS += dt;

    // Mirror Replay::step in actuator_duty.rs. Keep whole samples, including across rebuilds.
    // Advance a cursor instead of moving thousands of entries on every tick.
    this.window.push(dt, torque * torque * dt);
    this.spanS += dt;
    this.tau2s += torque * torque * dt;
    while (this.spanS > thermalS && this.start < this.window.length) {
      this.spanS -= this.window[this.start++]!;
      this.tau2s -= this.window[this.start++]!;
    }
    if (this.start >= 16384) {
      this.window = this.window.slice(this.start);
      this.start = 0;
    }
    if (this.spanS >= .999 * thermalS) {
      this.worstWindowNm = Math.max(this.worstWindowNm ?? 0, Math.sqrt(Math.max(0, this.tau2s) / this.spanS));
    }
  }
}

/** Read one robot build at a time. Reset the time origin at each rebuild, keeping winding heat. */
export async function readDuty(dir: string, shift: ShiftSummary) {
  if (shift.physics !== "world" || !shift.torqueModels || !shift.torques || !shift.coverage ||
      !Object.keys(shift.torqueModels).length || shift.aborted || ["interrupted", "wall", "memory"].includes(shift.outcome)) {
    throw new Error("A terminal world shift with torque readback is required");
  }
  const files = new Set(readdirSync(dir).filter(file => /\.(json|f32)$/.test(file)));
  const result = [];
  let robotTicks = 0;
  for (const [id, model] of Object.entries(shift.torqueModels)) {
    const totals = shift.torques[id], expected = shift.coverage.byRobot[id]?.ticks;
    if (!totals || !expected || !model.jointCount || model.sampledTicks !== expected || Object.keys(totals).length !== model.jointCount) {
      throw new Error(`${id}: incomplete shift torque coverage`);
    }
    const joints = new Map(Object.entries(totals).map(([name, joint]) => [name, {
      name, joint, peakNm: 0, lastPeakNm: 0, peakSpeed: 0, energyJ: 0, tau2s: 0, demand: undefined as WindingDemand | undefined,
    }]));
    let timeS = 0, rows = 0;
    let order: string[] | undefined;
    for (let n = 1; files.has(`${id}.${n}.json`); n++) {
      const stem = `${id}.${n}`;
      files.delete(stem + ".json");
      if (!files.delete(stem + ".f32")) throw new Error(`${stem}: missing binary trace`);
      const meta: Log["meta"] = await Bun.file(join(dir, stem + ".json")).json();
      const names = order ??= meta.joints;
      if (meta.robot !== id || meta.archetype !== model.archetype || meta.joints.length !== joints.size ||
          meta.effortNm.length !== joints.size || !Number.isSafeInteger(meta.rows) || meta.rows < 1 ||
          meta.joints.some((name, i) => name !== names[i]) ||
          JSON.stringify(meta.columns) !== JSON.stringify(columns(meta.joints))) {
        throw new Error(`${stem}: inconsistent joint layout`);
      }
      const channels = meta.joints.map((raw, i) => {
        const channel = joints.get(figureJointName(meta.archetype, raw));
        if (!channel || !(channel.joint.effortNm > 0) || channel.joint.effortNm !== meta.effortNm[i]) {
          throw new Error(`${stem}: unexpected joint ${raw}`);
        }
        const motor = motorFor(meta.archetype, raw, channel.joint.effortNm);
        if (motor) channel.demand ??= new WindingDemand(motor);
        return channel;
      });
      if (new Set(channels).size !== joints.size) throw new Error(`${stem}: duplicate joint`);
      const width = meta.columns.length, file = Bun.file(join(dir, stem + ".f32"));
      if (file.size !== meta.rows * width * 4) throw new Error(`${stem}: trace byte count differs from metadata`);
      const data = new Float32Array(await file.arrayBuffer());
      if (data[0] !== Math.fround(meta.firstS) || data[data.length - width] !== Math.fround(meta.lastS)) {
        throw new Error(`${stem}: time endpoints differ`);
      }
      let previous = 0;
      for (let offset = 0; offset < data.length; offset += width) {
        const t = data[offset]!, dt = data[offset + 1]!;
        // Times and spans are rounded independently to f32. Bound the two endpoint rounding errors.
        if (!Number.isFinite(t) || !Number.isFinite(dt) || dt <= 0 || t <= previous ||
            (offset && Math.abs(t - previous - dt) > t * 2 ** -23)) {
          throw new Error(`${stem}: invalid physical time at row ${offset / width}`);
        }
        previous = t;
        timeS += dt;
        rows++;
        let k = offset + 2;
        for (const channel of channels) {
          const q = data[k]!, v = data[k + 1]!, tau = data[k + 2]!, peak = data[k + 3]!, energy = data[k + 4]!;
          if (!Number.isFinite(q + v + tau + peak + energy) || peak < Math.abs(tau) || energy < 0) {
            throw new Error(`${stem}: invalid ${channel.name} sample at row ${offset / width}`);
          }
          channel.peakNm = Math.max(channel.peakNm, peak);
          channel.lastPeakNm = Math.max(channel.lastPeakNm, Math.abs(tau));
          channel.peakSpeed = Math.max(channel.peakSpeed, Math.abs(v));
          channel.energyJ += energy;
          channel.tau2s += tau * tau * dt;
          channel.demand?.step(dt, tau, v);
          k += 5;
        }
      }
    }
    if (rows !== expected) throw new Error(`${id}: expected ${expected} world ticks, read ${rows}`);
    robotTicks += rows;
    for (const { name, joint, energyJ, peakNm, lastPeakNm, peakSpeed, tau2s, demand } of joints.values()) {
      // Peak and |work| were also accumulated in f64 before the raw trace was quantized.
      if (Math.fround(joint.peakNm) !== peakNm || !Number.isFinite(joint.energyJ) ||
          Math.abs(energyJ - joint.energyJ) > 1e-7 * joint.energyJ) {
        throw new Error(`${id}/${name}: trace peak or energy disagrees with shift`);
      }
      const rmsNm = Math.sqrt(tau2s / timeS);
      const m = demand?.motor;
      const continuousNm = m && m.kt * m.ratio * m.amps;
      result.push({ id, name, archetype: model.archetype, timeS, rows, peakNm, lastPeakNm, peakSpeed, energyJ, rmsNm, continuousNm,
        peakAt: joint.peakAt, effortNm: joint.effortNm, demand });
    }
  }
  if (files.size) throw new Error(`Unexpected duty file ${files.values().next().value}`);
  if (robotTicks !== shift.coverage.worldRobotTicks || Object.keys(shift.torques).length !== Object.keys(shift.torqueModels).length ||
      Object.keys(shift.coverage.byRobot).length !== Object.keys(shift.torqueModels).length) {
    throw new Error("Incomplete world robot coverage");
  }
  return result;
}

type JointDuty = Awaited<ReturnType<typeof readDuty>>[number];

/** The native audit prints rounded JSON lines among the test harness output. Check the
 * joint identity, time, torque moments and rating before attaching a modeled temperature. */
function nativeRows(log: string, rows: JointDuty[]) {
  const byKey = new Map<string, Record<string, unknown>>();
  for (const line of log.split("\n")) {
    if (!line.startsWith('{"robot":')) continue;
    const row = JSON.parse(line) as Record<string, unknown>;
    const key = row.robot + "/" + figureJointName(String(row.archetype), String(row.joint));
    if (byKey.has(key)) throw new Error(`Duplicate replay joint ${key}`);
    byKey.set(key, row);
  }
  if (byKey.size !== rows.length) throw new Error(`Expected ${rows.length} drivetrain rows, got ${byKey.size}`);
  return rows.map(row => {
    const key = row.id + "/" + row.name, r = byKey.get(key);
    const m = row.demand?.motor;
    if (!r || r.archetype !== row.archetype || r.effortNm !== row.effortNm || r.preset !== (m?.name ?? "none")) {
      throw new Error(`${key}: wrong drivetrain joint or preset`);
    }
    if (!m) return undefined;
    const number = (field: string) => {
      const value = r[field];
      if (typeof value !== "number" || !Number.isFinite(value) || value < 0) {
        throw new Error(`${key}: invalid replay ${field}`);
      }
      return value;
    };
    if (r.presetProvenance !== "generic" || !String(r.mapping).startsWith("assumed:") ||
        Math.abs(number("timeS") - row.timeS) > .050001 ||
        Math.abs(number("rmsNm") - row.rmsNm) > .000501 ||
        Math.abs(number("peakTauNm") - row.lastPeakNm) > .000501 ||
        Math.abs(number("worstThermalWindowRmsNm") - (row.demand?.worstWindowNm ?? 0)) > .000501 ||
        Math.abs(number("continuousNm") - m.kt * m.ratio * m.amps) > .005001) {
      throw new Error(`${key}: drivetrain replay does not match recorded duty`);
    }
    const hotS = number("deratedS"), overVoltageS = number("voltageLimitedS"), clippedS = number("clippedS");
    if (Math.max(hotS, overVoltageS, clippedS) > row.timeS + .005001) throw new Error(`${key}: replay exceeds physical duration`);
    return { peakC: number("maxWindingC"), copperJ: number("copperJ"), rmsA: number("rmsCurrentA"), hotS, overVoltageS, clippedS };
  });
}

export function dutyMarkdown(shift: ShiftSummary, rows: JointDuty[], replay?: string) {
  const native = replay !== undefined ? nativeRows(replay, rows) : undefined;
  const modeled = rows.filter(r => r.continuousNm !== undefined);
  const over = rows.filter(r => r.continuousNm && r.rmsNm > r.continuousNm);
  const windows = modeled.filter(r => r.demand?.worstWindowNm !== undefined);
  const sustained = windows.filter(r => r.continuousNm && (r.demand?.worstWindowNm ?? 0) > r.continuousNm);
  const trigger = rows.filter(r => r.continuousNm && r.peakNm > .5 * r.continuousNm);
  const gate = trigger.length ? `Audit triggered by ${trigger.length} joints above half their assumed continuous torque.` :
    shift.outcome === "finished" && modeled.length === rows.length ? "No joint exceeded half its assumed continuous torque." :
    "Insufficient coverage to rule out a duty bottleneck.";
  const out = ["", "### Joint duty", "", gate,
    `Meal time was ${shift.elapsedS.toFixed(1)} s (outcome ${shift.outcome}).` +
      (shift.heatOnlyS ? ` Cooking advanced ${shift.heatOnlyS.toFixed(1)} s with the world parked.` : ""),
    "Only recorded physical spans contribute to the load and temperature calculations. Parked intervals have no measured heating or cooling.",
    `RMS torque exceeded the generic continuous rating on ${over.length} of ${modeled.length} mapped joints. ` +
      `${rows.length - modeled.length} joints have no motor class. All class assignments are assumed.`,
    "Peaks and absolute work use the world substeps. RMS uses the last torque held over each recorded step.",
    windows.length
      ? `Over one thermal time constant (within 0.1%), ${sustained.length} of ${windows.length} joints exceeded continuous torque in at least one RMS window.`
      : "No joint has enough recorded time for a full thermal window.",
    native ? "FrankenSim drivetrain replay with prescribed motion. Hot time measures thermal derating. Voltage time measures voltage limiting." :
      "First-order demand estimate with an ideal gearbox, fixed resistance, a 25 °C start and no clipping. " +
      "Hot time counts samples at or above the derating threshold. Voltage time counts signed resistive and back-EMF demand outside the bus. " +
      "Actual motor temperatures and delivered motion under derating remain unverified.",
    "", "| Robot | Joint | Physical s | Peak N·m | Peak job | Peak rad/s | Absolute work J | RMS N·m | Assumed class | Continuous N·m | RMS / continuous | Window s | Worst RMS N·m | RMS A | Copper J | Peak °C | Hot s | Voltage s |" + (native ? " Clipped s |" : ""),
    "|---|---|---:|---:|---|---:|---:|---:|---|---:|---:|---:|---:|---:|---:|---:|---:|---:|" + (native ? "---:|" : "")];
  for (const [i, r] of rows.entries()) {
    const m = r.demand?.motor, thermal = native ? native[i] : r.demand;
    const amps = native ? native[i]?.rmsA : m && r.rmsNm / (m.kt * m.ratio);
    const fields = [r.id, r.name, r.timeS, r.peakNm, r.peakAt?.job, r.peakSpeed, r.energyJ, r.rmsNm,
      m?.name, r.continuousNm, r.continuousNm && r.rmsNm / r.continuousNm,
      m && m.thermalKPerW * m.capacityJPerK, r.demand?.worstWindowNm, amps,
      thermal?.copperJ, thermal?.peakC, thermal?.hotS, thermal?.overVoltageS];
    if (native) fields.push(native[i]?.clippedS);
    out.push("| " + fields.map(x => typeof x === "number" ? x.toFixed(3) : x ?? "–").join(" | ") + " |");
  }
  return out.join("\n") + "\n";
}
