/**
 * Log every world robot joint's configuration, velocity and delivered torque at each world step of a headless meal
 * shift, for the offline actuator duty and thermal audit (frob-kitchen-world-actuator-duty-audit-yhefu; the replay is
 * apps/kitchen_world_wasm/tests/actuator_duty.rs).
 *
 * Use it as the runner of tools/kitchen_demo/world_shift.sh, with DUTY_LOG_DIR set:
 *   DUTY_LOG_DIR=<dir> RUNNER=web/src/kitchen_actuator_duty_log.ts tools/kitchen_demo/world_shift.sh ... world ...
 * It turns on the world's torque readback, which moves nothing: the readback on and off are bit-identical
 * (tests/torque_readback.rs, reading_the_torques_back_changes_nothing). Then it runs the ordinary runner,
 * kitchen_service_mechanics.ts, with the same arguments.
 *
 * For each robot it writes `<id>.<n>.json`: archetype, joints in readback order, rated efforts, the column layout and
 * the row count. It also writes `<id>.<n>.f32`, rows of float32:
 * [world time, step span, then per joint q, qd, τ_last, |τ|_peak, energy].
 * Here τ_last is the torque of the step's last substep, |τ|_peak is the largest |τ| over its substeps, and energy is
 * Σ|τ·v′|·h over them. `<n>` counts the world builds the robot appears in: a rebuilt world starts a new file.
 */
import { mkdirSync } from "node:fs";
import { WorldFleet } from "./kitchen/world_fleet";

const dir = process.env.DUTY_LOG_DIR;
if (!dir) throw new Error("DUTY_LOG_DIR is required");
mkdirSync(dir, { recursive: true });

type Handle = {
  set_torque_readback(on: boolean): void;
  take_torques(id: string): Float64Array | number[];
  body_q(id: string): Float64Array | number[];
  body_v(id: string): Float64Array | number[];
  time(): number;
};
type Fleet = { world: Handle | null; members: Map<string, { id: string; archetype: string; joints: string[] }> };
const FIELDS = 5;

interface Log {
  world: Handle;
  sink: ReturnType<ReturnType<typeof Bun.file>["writer"]>;
  meta: { robot: string; archetype: string; joints: string[]; effortNm: number[]; columns: string[]; rows: number;
    firstS: number; lastS: number };
  path: string;
}
const logs = new Map<string, Log>();
const builds = new Map<string, number>();

function open(world: Handle, id: string, archetype: string, joints: string[], effort: number[]): Log {
  const n = (builds.get(id) ?? 0) + 1;
  builds.set(id, n);
  const path = `${dir}/${id}.${n}`;
  return {
    world, path, sink: Bun.file(`${path}.f32`).writer(),
    meta: { robot: id, archetype, joints, effortNm: effort,
      columns: ["t", "span", ...joints.flatMap((j) => ["q", "qd", "tau", "peak", "energy"].map((c) => `${j}:${c}`))],
      rows: 0, firstS: Number.NaN, lastS: Number.NaN },
  };
}

async function close(log: Log) {
  await log.sink.end();
  await Bun.write(`${log.path}.json`, JSON.stringify(log.meta));
}

const step = WorldFleet.prototype.step;
const armed = new WeakSet<object>();
WorldFleet.prototype.step = function (this: WorldFleet, dt: number, moving?: Parameters<WorldFleet["step"]>[1]) {
  const fleet = this as unknown as Fleet, world = fleet.world;
  if (world && !armed.has(world)) {
    world.set_torque_readback(true);
    armed.add(world);
    // Drop whatever the readback holds from before this step.
    for (const m of fleet.members.values()) world.take_torques(m.id);
  }
  step.call(this, dt, moving);
  if (!world) return;
  for (const m of fleet.members.values()) {
    const v = world.take_torques(m.id);
    if (!v.length) continue;
    const n = v[0]!;
    if (n !== m.joints.length) throw new Error(`${m.id}: ${n} readback joints, ${m.joints.length} named`);
    let log = logs.get(m.id);
    if (log && log.world !== world) {
      void close(log);
      log = undefined;
    }
    if (!log) {
      log = open(world, m.id, m.archetype, m.joints, Array.from({ length: n }, (_, k) => v[3 + 7 * k]!));
      logs.set(m.id, log);
    }
    const q = world.body_q(m.id), qd = world.body_v(m.id), t = world.time();
    const row = new Float32Array(2 + FIELDS * n);
    row[0] = t;
    row[1] = v[1]!;
    for (let k = 0; k < n; k++) {
      const o = 2 + FIELDS * k, r = 3 + 7 * k;
      row[o] = q[7 + k]!;
      row[o + 1] = qd[6 + k]!;
      row[o + 2] = v[r + 1]!;
      row[o + 3] = v[r + 2]!;
      row[o + 4] = v[r + 5]!;
    }
    log.sink.write(row);
    if (!log.meta.rows) log.meta.firstS = t;
    log.meta.lastS = t;
    log.meta.rows++;
  }
};

let closing: Promise<unknown> | null = null;
function finish() {
  closing ??= Promise.all([...logs.values()].map(close));
  return closing;
}
process.on("beforeExit", () => void finish());
const exit = process.exit.bind(process);
process.exit = ((code?: number) => {
  void finish().then(() => exit(code));
}) as typeof process.exit;

await import("./kitchen_service_mechanics");
await finish();
