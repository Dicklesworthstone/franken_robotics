/** Stream the shift's raw actuator traces in the layout read by tests/actuator_duty.rs.
 * Each world build starts a new file per robot. Joint columns follow body_q_names, before figure renaming. */
import { mkdirSync } from "node:fs";
import type { KitchenWorldHandle } from "./frankensim_world";
import type { TorqueSink } from "./world_fleet";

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

export function openDutyLog(dir: string) {
  mkdirSync(dir, { recursive: true });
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
          columns: ["t", "span", ...names.flatMap(j => ["q", "qd", "tau", "peak", "energy"].map(c => `${j}:${c}`))],
          rows: 0, firstS: t, lastS: t },
      };
      logs.set(id, log);
    }
    const row = new Float32Array(2 + 5 * joints.size);
    row[0] = t;
    row[1] = spanS;
    let k = 0;
    for (const j of joints.values()) {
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
