/** bun tools/kitchen_demo/docking_geometry.ts > /path/to/new-run.jsonl
 * Isolate the position feedback term on a dry floor. This measures simulated
 * time to the controller's own dock predicate, not controller CPU cost. */
import {execFileSync} from 'node:child_process';
import {initKitchenWasm} from '../../web/src/kitchen/badas_edge';
import {
  BUILTIN_COMMISSARY, CommissaryFleetController, quatFromRpy, type TranslationLaw,
} from '../../web/src/kitchen/lie_fleet';

const laws: TranslationLaw[] = ['log', 'body', 'half-angle'];
const bodies = ['ackermann', 'mecanum', 'quad-mammal', 'mobile-manipulator'];
const headings = Array.from({length: 72}, (_, i) => 5 * (i - 35));
const hz = 30, limit = 30 * hz;
const backend = 'rust-wasm-delassus-frob-lie';
const idle = {source: 'idle', frame_seq: 0, latency_ms: 0, speed_mps: 0, steering_rad: 0, accel_mps2: 0, collision_risk: 0};

export interface Trial {
  body: string;
  heading_deg: number;
  law: TranslationLaw;
  ticks: number;
  docked: boolean;
  peak_lateral_m: number;
  peak_bumper_n: number;
}

function approach(fleet: CommissaryFleetController, body: string, heading_deg: number, law: TranslationLaw): Trial {
  fleet.reset(); // also clears native contacts and suspensions
  const robot = fleet.robots.find(r => r.archetype_id === body);
  if (!robot) throw new Error(`Missing default robot ${body}`);
  for (const peer of [...fleet.robots]) if (peer !== robot) fleet.removeRobot(peer.id);
  const yaw = heading_deg * Math.PI / 180;
  robot.pose = {t: [15, 15, 0], q: quatFromRpy(0, 0, yaw)};
  robot.yaw_rad = yaw;
  fleet.setTaskPath(robot.id, [[17, 15, 0]], 'Straight dock', {yaw: 0, toleranceM: .05});
  let peak_lateral_m = 0, peak_bumper_n = 0;
  for (let ticks = 1; ticks <= limit; ticks++) {
    const frame = fleet.step(1 / hz, idle, undefined, law);
    if (frame.engine_backend !== backend) throw new Error('Lost native kitchen mechanics');
    const packet = frame.robots[0]!;
    const force = packet.mechanics.contact.bumper_force_n;
    if (![...robot.pose.t, ...robot.pose.q, ...robot.linear_vel_mps, ...robot.angular_vel_rps,
      force, ...packet.lie_control.xi_error_6d].every(Number.isFinite)) {
      throw new Error(`Non-finite state at ${body}/${heading_deg}/${law} tick ${ticks}`);
    }
    peak_lateral_m = Math.max(peak_lateral_m, Math.abs(robot.pose.t[1] - 15));
    peak_bumper_n = Math.max(peak_bumper_n, force);
    const docked = fleet.isTaskDocked(robot.id);
    if (docked || ticks === limit) return {body, heading_deg, law, ticks, docked, peak_lateral_m, peak_bumper_n};
  }
  throw new Error('Invalid docking horizon');
}

export async function sweep(): Promise<Trial[]> {
  if (!(await initKitchenWasm())?.WasmKitchenPhysics) throw new Error('Native kitchen WASM required');
  const fleet = new CommissaryFleetController({...BUILTIN_COMMISSARY, room_width_m: 30, room_depth_m: 30, static_aabbs: []});
  if (!fleet.initializeNativeMechanics()) throw new Error('Native kitchen ABI unavailable');
  const rows: Trial[] = [];
  try {
    for (const body of bodies) for (const heading of headings) {
      for (const law of laws) rows.push(approach(fleet, body, heading, law));
    }
  } finally {
    fleet['wasmPhysics']?.free?.();
  }
  return rows;
}

export function summarize(rows: Trial[]) {
  const indexed = new Map<string, Trial>();
  for (const row of rows) {
    const key = `${row.body}/${row.heading_deg}/${row.law}`;
    if (indexed.has(key)) throw new Error(`Duplicate trial ${key}`);
    if (!bodies.includes(row.body) || !headings.includes(row.heading_deg) || !laws.includes(row.law) ||
      !Number.isInteger(row.ticks) || row.ticks < 1 || row.ticks > limit || typeof row.docked !== 'boolean' ||
      (!row.docked && row.ticks !== limit) || ![row.peak_lateral_m, row.peak_bumper_n].every(v => Number.isFinite(v) && v >= 0)) {
      throw new Error(`Invalid trial ${key}`);
    }
    indexed.set(key, row);
  }
  const mean = (values: number[]) => values.length ? values.reduce((a, b) => a + b, 0) / values.length : null;
  return bodies.flatMap(body => laws.map(law => {
    const times: number[] = [], deltas: number[] = [], lateral: number[] = [];
    let contacts = 0;
    for (const heading of headings) {
      const key = `${body}/${heading}`;
      const row = indexed.get(`${key}/${law}`), base = indexed.get(`${key}/log`);
      if (!row || !base) throw new Error(`Missing trial in ${key}`);
      lateral.push(row.peak_lateral_m);
      if (row.peak_bumper_n > 0) contacts++;
      if (!row.docked) continue;
      times.push(row.ticks / hz);
      if (base.docked) deltas.push((row.ticks - base.ticks) / hz);
    }
    times.sort((a, b) => a - b);
    return {
      body, law, attempts: headings.length, docked: times.length, timeouts: headings.length - times.length,
      mean_docked_s: mean(times), p95_docked_s: times[Math.ceil(.95 * times.length) - 1] ?? null,
      paired_docked: deltas.length, mean_paired_delta_vs_log_s: mean(deltas),
      mean_peak_lateral_m: mean(lateral), trials_with_bumper_force: contacts,
    };
  }));
}

if (import.meta.main) {
  const git = (...args: string[]) => execFileSync('git', args, {cwd: import.meta.dir, encoding: 'utf8'}).trim();
  const revision = git('rev-parse', 'HEAD');
  const changes = git('status', '--porcelain', '--', 'docking_geometry.ts', '../../web/src/kitchen',
    '../../web/src/figures', '../../web/static/kitchen/pkg');
  const rows = await sweep();
  const groups = summarize(rows);
  console.log(JSON.stringify({kind: 'setup', revision, changes, backend, hz, max_ticks: limit,
    distance_m: 2, tolerance_m: .05, goal_yaw_rad: 0, camera: 'idle', floor: 'dry'}));
  for (const row of rows) console.log(JSON.stringify({kind: 'trial', backend, ...row}));
  for (const group of groups) console.log(JSON.stringify({kind: 'summary', ...group}));
}
