/**
 * Routes in space and time for the patrol a visitor watches.
 *
 * The corridor planner sends every robot down the same centre line, so two that meet head-on stop nose to nose for
 * good. Here each robot gets a timed route on a floor grid that keeps clear of the timed routes already given out.
 * The robot that manoeuvres worst chooses first, so the nimble ones step aside, wait, or back out of a narrow aisle.
 * The fleet controller still drives, and its shield and contact solver still have the last word.
 */
import {floorRectGap, type FloorRect} from "./patrol_footprint";
import type {MotionClass} from "./frankensim_physics";

export interface PatrolMover {
  id: string;
  x: number; y: number; yaw: number;
  /** Half extents of the chassis, and its height, in metres. */
  length: number; width: number; height: number;
  speed: number;
  motion: MotionClass;
  goal: readonly [number, number];
}
interface FloorBox { min_m: readonly number[]; max_m: readonly number[] }
interface Room { width: number; depth: number; boxes: readonly FloorBox[]; key: string }
interface Timed { x: Float64Array; y: Float64Array; yaw: Float64Array; count: number; from: number; goal: string; stop: readonly [number, number]; ends: boolean }

const CELL = 0.25, STEP_S = 0.15, HORIZON = 134, LOOK_S = 0.9, REPLAN_S = 0.6;
/** Chassis gaps in metres: never planned below the first, avoided below the second. */
const PEER_GAP = 0.12, PEER_EASY = 0.4, WALL_GAP = 0.06;
/** Below this gap the fleet controller's shield slows a robot and pushes it away. */
const SHIELD = 0.24;
/** How long a robot that chooses first leaves the others to make room before it counts on their having done so. */
const ROOM_S = 3;
const SEARCH = 2000, STALL_S = 4, PROMOTED_S = 9;
/** A robot has at most twelve moves, so a search never meets more states than this. The hash table stays under half full. */
const STATES = 12 * SEARCH + 1, SLOTS = 1 << 16;
const DIRS = [[1, 0], [1, 1], [0, 1], [-1, 1], [-1, 0], [-1, -1], [0, -1], [1, -1]] as const;
/** Steps spent turning on the spot by 0, 45, 90, 135 and 180 degrees before setting off. */
const TURN: Partial<Record<MotionClass, readonly number[]>> = {holonomic: [0, 1, 3, 4, 6]};
const TURN_ON_THE_SPOT = [0, 2, 5, 7, 9];
/** Backing speed the fleet controller allows, in metres a second. A holonomic base drives either way alike. */
const BACK_MPS = 0.22;
/** How strongly the search leans towards the goal. Above 1 it looks at far fewer places for a slightly longer route. */
const LEAN = 1.25;
/** Lower chooses first. */
const RANK: Partial<Record<MotionClass, number>> = {ackermann: 0, diff: 1, tracked: 1, balancer: 2, snake: 2, legged: 3, holonomic: 4};

/** One move of the search: cells crossed, the heading at its end, steps spent turning first and driving after, and extra seconds. */
interface Move { i: number; j: number; heading: number; turning: number; n: number; extra: number }

/** The moves open to a robot for each of its eight headings. */
function movesOf(m: PatrolMover): Move[][] {
  const steps = (cells: number, speed: number) => Math.max(1, Math.round(CELL * cells / (0.8 * speed * STEP_S)));
  const forward = m.speed, backward = m.motion === "holonomic" ? m.speed : BACK_MPS / 0.8;
  const turn = TURN[m.motion] ?? TURN_ON_THE_SPOT;
  return DIRS.map((_, from) => {
    const out: Move[] = [{i: 0, j: 0, heading: from, turning: 0, n: 2, extra: 0}];
    const drive = (d: number, speed: number, heading: number, turning: number, extra: number) => {
      const [i, j] = DIRS[d]!;
      out.push({i, j, heading, turning, n: steps(d % 2 ? Math.SQRT2 : 1, speed), extra});
    };
    if (m.motion !== "ackermann") {
      for (let d = 0; d < 8; d++) { const bend = Math.abs(d - from); drive(d, forward, d, turn[Math.min(bend, 8 - bend)]!, 0); }
      // Back up without turning far first.
      for (const side of [-1, 0, 1]) { const heading = (from + side + 8) % 8; drive((heading + 4) % 8, backward, heading, turn[Math.abs(side)]!, 0); }
      return out;
    }
    // A steered axle cannot turn on the spot. An eighth of a turn at its 0.9 m radius carries it three cells on and one across.
    const arc = (a: number, b: number) => {
      const axis = ((a % 2 ? b : a) + 8) % 8, across = (axis + (a % 2 ? a - b : b - a) * 2 + 8) % 8;
      return [3 * DIRS[axis]![0] + DIRS[across]![0], 3 * DIRS[axis]![1] + DIRS[across]![1]] as const;
    };
    drive(from, forward, from, 0, 0);
    drive((from + 4) % 8, backward, from, 0, 0.3);
    for (const side of [-1, 1]) {
      const to = (from + side + 8) % 8, near = from + side, [fi, fj] = arc(from, near), [bi, bj] = arc(near, from);
      out.push({i: fi, j: fj, heading: to, turning: 0, n: steps(3.2, forward), extra: 0.05});
      out.push({i: -bi, j: -bj, heading: to, turning: 0, n: steps(3.2, backward), extra: 0.35});
    }
    return out;
  });
}

class Heap {
  private keys: number[] = [];
  private items: number[] = [];
  get size() { return this.items.length; }
  push(key: number, item: number) {
    let i = this.items.length;
    this.keys.push(key); this.items.push(item);
    while (i > 0) {
      const up = (i - 1) >> 1;
      if (this.keys[up]! <= key) break;
      this.keys[i] = this.keys[up]!; this.items[i] = this.items[up]!;
      i = up;
    }
    this.keys[i] = key; this.items[i] = item;
  }
  pop(): number {
    const top = this.items[0]!, key = this.keys.pop()!, item = this.items.pop()!, n = this.items.length;
    if (n) {
      let i = 0;
      for (;;) {
        let next = 2 * i + 1;
        if (next >= n) break;
        if (next + 1 < n && this.keys[next + 1]! < this.keys[next]!) next++;
        if (this.keys[next]! >= key) break;
        this.keys[i] = this.keys[next]!; this.items[i] = this.items[next]!;
        i = next;
      }
      this.keys[i] = key; this.items[i] = item;
    }
    return top;
  }
}

export class PatrolTraffic {
  private readonly plans = new Map<string, Timed>();
  private readonly floors = new Map<string, Float64Array>();
  private readonly fields = new Map<string, Float64Array>();
  private readonly fits = new Map<string, Float32Array>();
  private readonly progress = new Map<string, {x: number; y: number; since: number}>();
  private readonly promoted = new Map<string, number>();
  private roomKey = "";
  private nx = 0;
  private ny = 0;
  /** The states a search has met: a cell and a step of the horizon, with the heading of the cheapest way there. Once moves have been
   * planned from a state its heading no longer changes. `slots` finds a state by its hash, and `used` names the search that filled
   * the slot. */
  private readonly states = new Int32Array(STATES);
  private readonly parent = new Int32Array(STATES);
  private readonly cost = new Float64Array(STATES);
  private readonly closed = new Uint8Array(STATES);
  private readonly slots = new Int32Array(SLOTS);
  private readonly used = new Uint32Array(SLOTS);
  private stamp = 0;

  reset() {
    this.plans.clear();
    this.progress.clear();
    this.promoted.clear();
  }

  /** Drop cached route, stall timer, and priority promotion for a robot whose body was removed or replaced. */
  forget(id: string) {
    this.plans.delete(id);
    this.progress.delete(id);
    this.promoted.delete(id);
  }

  /** Renew the oldest route. At most one search a tick keeps the frame time even. */
  update(now: number, room: Room, movers: readonly PatrolMover[]) {
    if (room.key !== this.roomKey) {
      this.roomKey = room.key;
      this.nx = Math.floor(room.width / CELL);
      this.ny = Math.floor(room.depth / CELL);
      this.floors.clear();
      this.fields.clear();
      this.fits.clear();
      this.plans.clear();
    }
    const active = new Set(movers.map(m => m.id));
    for (const id of [...this.plans.keys()]) if (!active.has(id)) this.plans.delete(id);
    for (const id of [...this.progress.keys()]) if (!active.has(id)) this.progress.delete(id);
    for (const id of [...this.promoted.keys()]) if (!active.has(id)) this.promoted.delete(id);
    for (const m of movers) {
      const plan = this.plans.get(m.id);
      if (plan && plan.goal !== m.goal.join()) this.plans.delete(m.id);
      const p = this.progress.get(m.id);
      const arrived = Math.hypot(m.goal[0] - m.x, m.goal[1] - m.y) < 0.5;
      if (!p || arrived || Math.hypot(m.x - p.x, m.y - p.y) > 0.3) this.progress.set(m.id, {x: m.x, y: m.y, since: now});
      else if (now - p.since > STALL_S && (this.promoted.get(m.id) ?? -Infinity) < now) {
        // It could not get out of the way. Let it choose first for a while, so the others make room.
        this.promoted.set(m.id, now + PROMOTED_S);
        p.since = now + PROMOTED_S;
      }
    }
    const order = [...movers].sort((a, b) => this.rank(a, now) - this.rank(b, now) || (a.id < b.id ? -1 : 1));
    let due: PatrolMover | undefined, oldest = REPLAN_S;
    for (const m of order) {
      const plan = this.plans.get(m.id);
      const age = !plan || plan.goal !== m.goal.join() ? Infinity : now - plan.from;
      if (age > oldest || age === Infinity && oldest !== Infinity) { due = m; oldest = age; }
    }
    if (due) this.plans.set(due.id, this.search(now, room, due, order));
  }

  /** Where the robot should be heading now, and whether its route has it wait or back up. */
  steer(m: Pick<PatrolMover, "id" | "x" | "y" | "yaw">, now: number): {x: number; y: number; wait: boolean; back: boolean} | undefined {
    const plan = this.plans.get(m.id);
    if (!plan) return undefined;
    const here = this.at(plan, now), last = plan.from + plan.count * STEP_S;
    let ahead = here, gear = 0;
    for (let t = now + STEP_S; t < last + STEP_S; t += STEP_S) {
      const p = this.at(plan, t), dx = p.x - ahead.x, dy = p.y - ahead.y;
      if (Math.hypot(dx, dy) > 0.005) {
        // Never look past the point where it changes between driving and backing up.
        const sign = dx * Math.cos(p.yaw) + dy * Math.sin(p.yaw) < 0 ? -1 : 1;
        if (gear && sign !== gear) break;
        gear = sign;
      }
      ahead = p;
      // While it still has to turn on the spot, look on to where it drives next.
      if (t >= now + LOOK_S && (Math.cos(p.yaw - m.yaw) > 0.9 || Math.hypot(p.x - here.x, p.y - here.y) > 0.2)) break;
    }
    const wait = Math.hypot(ahead.x - here.x, ahead.y - here.y) < 0.05 && Math.hypot(here.x - m.x, here.y - m.y) < 0.3, back = gear < 0;
    return {x: ahead.x, y: ahead.y, wait, back};
  }

  /** Whether the robot stands where its route ends, at the goal or at the nearest place it fits beside it. */
  besideGoal(m: Pick<PatrolMover, "id" | "x" | "y" | "goal">): boolean {
    const plan = this.plans.get(m.id);
    if (!plan || plan.goal !== m.goal.join()) return false;
    const last = plan.count - 1;
    return Math.hypot(plan.stop[0] - m.x, plan.stop[1] - m.y) < 0.35 || plan.ends && Math.hypot(plan.x[last]! - m.x, plan.y[last]! - m.y) < 0.2;
  }

  /** The rest of a robot's timed route, one point a second, for the floor display. */
  route(id: string, now: number): [number, number, number][] {
    const plan = this.plans.get(id), out: [number, number, number][] = [];
    if (!plan) return out;
    for (let t = now + 1; t < plan.from + plan.count * STEP_S; t += 1) {
      const p = this.at(plan, t), last = out.at(-1);
      if (!last || Math.hypot(p.x - last[0], p.y - last[1]) > 0.1) out.push([p.x, p.y, 0]);
    }
    return out;
  }

  /** A robot's whole timed route: where it means to be at each step. */
  timed(id: string): {x: number; y: number; yaw: number}[] {
    const plan = this.plans.get(id);
    return plan ? Array.from({length: plan.count}, (_, i) => ({x: plan.x[i]!, y: plan.y[i]!, yaw: plan.yaw[i]!})) : [];
  }

  private rank(m: PatrolMover, now: number) {
    return (this.promoted.get(m.id) ?? -Infinity) > now ? -1 : RANK[m.motion] ?? 2;
  }

  private at(plan: Timed, time: number) {
    const u = Math.max(0, Math.min(plan.count - 1, (time - plan.from) / STEP_S)), i = Math.min(plan.count - 1, Math.floor(u));
    const j = Math.min(plan.count - 1, i + 1), f = u - i;
    return {x: plan.x[i]! + (plan.x[j]! - plan.x[i]!) * f, y: plan.y[i]! + (plan.y[j]! - plan.y[i]!) * f, yaw: plan.yaw[j]!};
  }

  /** Free distance from each cell centre to the nearest wall or fixture this robot cannot drive under. */
  private floor(room: Room, height: number): Float64Array {
    const key = height.toFixed(2), known = this.floors.get(key);
    if (known) return known;
    const boxes = room.boxes.filter(b => b.min_m[2]! <= height + 0.04), out = new Float64Array(this.nx * this.ny);
    for (let j = 0; j < this.ny; j++) for (let i = 0; i < this.nx; i++) {
      const x = (i + 0.5) * CELL, y = (j + 0.5) * CELL;
      let d = Math.min(x, y, room.width - x, room.depth - y) - 0.04;
      for (const b of boxes) {
        d = Math.min(d, Math.hypot(Math.max(b.min_m[0]! - x, 0, x - b.max_m[0]!), Math.max(b.min_m[1]! - y, 0, y - b.max_m[1]!)));
      }
      out[j * this.nx + i] = d;
    }
    this.floors.set(key, out);
    return out;
  }

  /** The gap this chassis has to walls and fixtures in a cell at one of the eight headings, worked out when first asked for. */
  private fitting(room: Room, m: PatrolMover) {
    const key = [m.length.toFixed(2), m.width.toFixed(2), m.height.toFixed(2)].join("/");
    let known = this.fits.get(key);
    if (!known) this.fits.set(key, known = new Float32Array(this.nx * this.ny * 8).fill(NaN));
    const gaps = known, {nx} = this, reach = Math.hypot(m.length, m.width) + SHIELD;
    const boxes = room.boxes.filter(b => b.min_m[2]! <= m.height + 0.04).map(({min_m: a, max_m: b}) =>
      ({x: (a[0]! + b[0]!) / 2, y: (a[1]! + b[1]!) / 2, c: 1, s: 0, length: (b[0]! - a[0]!) / 2, width: (b[1]! - a[1]!) / 2}));
    return (cell: number, heading: number) => {
      const at = cell * 8 + heading, before = gaps[at]!;
      if (before === before) return before;
      const c = Math.cos(heading * Math.PI / 4), s = Math.sin(heading * Math.PI / 4);
      const body: FloorRect = {x: (cell % nx + 0.5) * CELL, y: (Math.floor(cell / nx) + 0.5) * CELL, c, s, length: m.length, width: m.width};
      const ex = Math.abs(c) * m.length + Math.abs(s) * m.width, ey = Math.abs(s) * m.length + Math.abs(c) * m.width;
      let gap = Math.min(body.x - ex, body.y - ey, room.width - body.x - ex, room.depth - body.y - ey) - 0.04;
      for (const b of boxes) {
        if (Math.abs(b.x - body.x) < b.length + reach && Math.abs(b.y - body.y) < b.width + reach) gap = Math.min(gap, floorRectGap(body, b).gap);
      }
      return gaps[at] = gap;
    };
  }

  /** Extra seconds a cell costs because the chassis cannot turn freely there. Infinity: it does not fit. */
  private squeeze(clear: number, m: PatrolMover) {
    if (clear < m.width + WALL_GAP) return Infinity;
    const turning = Math.hypot(m.length, m.width);
    return clear < turning ? 0.25 * (turning - clear) / Math.max(0.05, turning - m.width) : 0;
  }

  private steps(m: PatrolMover, diagonal: boolean) {
    return Math.max(1, Math.round(CELL * (diagonal ? Math.SQRT2 : 1) / (0.8 * m.speed * STEP_S)));
  }

  /** Seconds to the goal from every cell with nobody else about. */
  private field(room: Room, m: PatrolMover, floor: Float64Array): Float64Array {
    const key = [m.width.toFixed(2), m.length.toFixed(2), m.height.toFixed(2), m.speed.toFixed(2), m.goal.join()].join("/"), known = this.fields.get(key);
    if (known) return known;
    const {nx, ny} = this, out = new Float64Array(nx * ny).fill(Infinity), heap = new Heap();
    // A goal beside a fixture may lie in a cell the chassis cannot occupy: take the nearest it can.
    let start = -1, best = Infinity;
    for (let c = 0; c < out.length; c++) {
      if (this.squeeze(floor[c]!, m) === Infinity) continue;
      const d = Math.hypot((c % nx + 0.5) * CELL - m.goal[0], (Math.floor(c / nx) + 0.5) * CELL - m.goal[1]);
      if (d < best) { best = d; start = c; }
    }
    if (start >= 0) { out[start] = 0; heap.push(0, start); }
    const straight = this.steps(m, false) * STEP_S, diagonal = this.steps(m, true) * STEP_S, done = new Uint8Array(out.length);
    while (heap.size) {
      const c = heap.pop();
      if (done[c]) continue;
      done[c] = 1;
      const i = c % nx, j = (c - i) / nx;
      for (let d = 0; d < 8; d++) {
        const a = i + DIRS[d]![0], b = j + DIRS[d]![1];
        if (a < 0 || b < 0 || a >= nx || b >= ny) continue;
        const next = b * nx + a, tight = this.squeeze(floor[c]!, m);
        if (this.squeeze(floor[next]!, m) === Infinity) continue;
        const total = out[c]! + (d % 2 ? diagonal : straight) + tight;
        if (total < out[next]!) { out[next] = total; heap.push(total, next); }
      }
    }
    if (this.fields.size > 64) this.fields.clear();
    this.fields.set(key, out);
    return out;
  }

  private search(now: number, room: Room, m: PatrolMover, order: readonly PatrolMover[]): Timed {
    const floor = this.floor(room, m.height), field = this.field(room, m, floor), stop = field.indexOf(0);
    const fit = this.fitting(room, m);
    const pinch = (gap: number) => gap < WALL_GAP ? Infinity : gap < SHIELD ? 0.6 * (SHIELD - gap) / (SHIELD - WALL_GAP) : 0;
    const {nx, ny, states, closed, parent, cost, slots, used} = this, cells = nx * ny;
    let met = 0;
    const find = (state: number) => {
      let h = Math.imul(state >> 3, 0x9e3779b1) >>> 16;
      for (; used[h] === stamp; h = (h + 1) % SLOTS) if (states[slots[h]!]! >> 3 === state >> 3) return slots[h]!;
      used[h] = stamp; slots[h] = met; states[met] = state; cost[met] = Infinity; closed[met] = 0;
      return met++;
    };
    const mine = order.indexOf(m), stamp = ++this.stamp;
    // One that has stood too long stops being polite, or two of them wait for each other.
    const roomS = (this.promoted.get(m.id) ?? -Infinity) > now ? 1 : ROOM_S;
    // A steered axle cannot shuffle sideways onto the exact cell, so the next one will do.
    const moves = movesOf(m), arrived = m.motion === "ackermann" ? this.steps(m, true) * STEP_S : 0;
    // Everyone else's box at each step of the horizon. Those who choose later are solid only until they have had time to make room.
    const others = order.flatMap((o, i) => {
      if (o === m) return [];
      const plan = this.plans.get(o.id), first = i < mine;
      const boxes: FloorRect[] = [];
      for (let k = 0; k < HORIZON; k++) {
        const p = plan && (first || k * STEP_S >= 1) ? this.at(plan, now + k * STEP_S) : o;
        boxes.push({x: p.x, y: p.y, c: Math.cos(p.yaw), s: Math.sin(p.yaw), length: o.length, width: o.width});
      }
      // Bodies may already stand closer than a planned gap. A route may lead out of that, never further in.
      const now0 = floorRectGap({x: m.x, y: m.y, c: Math.cos(m.yaw), s: Math.sin(m.yaw), length: m.length, width: m.width}, boxes[0]!).gap;
      return [{boxes, first, least: Math.min(PEER_GAP, now0 - 0.01), reach: Math.hypot(o.length, o.width) + Math.hypot(m.length, m.width) + PEER_EASY}];
    });
    const body: FloorRect = {x: 0, y: 0, c: 1, s: 0, length: m.length, width: m.width};
    // Seconds of penalty for standing there at step k. Infinity: it would run into somebody.
    const meet = (x: number, y: number, yaw: number, k: number, resting = false) => {
      let penalty = 0;
      for (const o of others) {
        const box = o.boxes[Math.min(k, HORIZON - 1)]!;
        if (Math.hypot(box.x - x, box.y - y) > o.reach) continue;
        body.x = x; body.y = y; body.c = Math.cos(yaw); body.s = Math.sin(yaw);
        const gap = floorRectGap(body, box).gap;
        if (gap >= PEER_EASY) continue;
        // Standing on where it already stands is fine for as long as nobody comes any nearer.
        if (gap < (resting || k * STEP_S < 1.5 ? o.least : PEER_GAP) && (o.first || k * STEP_S < roomS)) return Infinity;
        penalty += (o.first ? 0.12 : 0.05) * (1 - Math.max(0, gap) / PEER_EASY);
      }
      return penalty;
    };
    const si = Math.max(0, Math.min(nx - 1, Math.floor(m.x / CELL))), sj = Math.max(0, Math.min(ny - 1, Math.floor(m.y / CELL)));
    const startDir = ((Math.round(m.yaw / (Math.PI / 4)) % 8) + 8) % 8;
    // Beside a table a robot may have room where it stands and none in the middle of its cell. It would count as wedged there and
    // stay for good, so begin in the nearest cell it fits in.
    let startCell = sj * nx + si, off = Infinity;
    if (fit(startCell, startDir) < WALL_GAP) {
      for (let b = Math.max(0, sj - 1); b <= Math.min(ny - 1, sj + 1); b++) for (let a = Math.max(0, si - 1); a <= Math.min(nx - 1, si + 1); a++) {
        const d = Math.hypot((a + 0.5) * CELL - m.x, (b + 0.5) * CELL - m.y);
        if (d < off && d < CELL && fit(b * nx + a, startDir) >= WALL_GAP) { off = d; startCell = b * nx + a; }
      }
    }
    // Until it moves, the robot is where it really stands. Moved to the middle of its cell it might touch a neighbour, and then
    // not even waiting would be allowed.
    const atStart = (cell: number, heading: number) => cell === startCell && heading === startDir;
    const heap = new Heap();
    const start = find(startCell * 8 + startDir);
    parent[start] = -1; cost[start] = 0;
    heap.push(0, start);
    let end = start, endScore = Infinity, longest = start, expanded = 0, through = false;
    while (heap.size && expanded < SEARCH) {
      const s = heap.pop();
      if (closed[s]) continue;
      closed[s] = 1;
      expanded++;
      const state = states[s]!, dir = state & 7, c = (state >> 3) % cells, k = ((state >> 3) - c) / cells, i = c % nx, j = (c - i) / nx;
      const left = field[c]!;
      // Best so far: closest to the goal, and still standing safely the longest.
      const score = (left === Infinity ? 1e3 : left) - 0.02 * k;
      if (score < endScore) { endScore = score; end = s; }
      if (state > states[longest]!) longest = s;
      if (left <= arrived || k >= HORIZON - 4) { end = s; through = true; break; }
      const home = atStart(c, dir), x = home ? m.x : (i + 0.5) * CELL, y = home ? m.y : (j + 0.5) * CELL, here = fit(c, dir);
      for (const {i: di, j: dj, heading, turning, n, extra: price} of moves[dir]!) {
        const a = i + di, b = j + dj, still = !di && !dj;
        if (a < 0 || b < 0 || a >= nx || b >= ny) continue;
        const next = b * nx + a, at = k + turning + n;
        if (at >= HORIZON) continue;
        // The tightest it gets: at the end, on every eighth of a turn on the spot, and half way along an arc.
        let gap = fit(next, heading);
        if (turning) for (let h = dir; h !== heading;) {
          h = (h + ((heading - dir + 8) % 8 > 4 ? 7 : 1)) % 8;
          gap = Math.min(gap, fit(c, h));
        }
        else if (Math.abs(di) + Math.abs(dj) > 2) gap = Math.min(gap, fit(Math.round(j + dj * 0.6) * nx + Math.round(i + di * 0.6), heading),
          fit(Math.round(j + dj * 0.4) * nx + Math.round(i + di * 0.4), dir));
        const tight = pinch(gap);
        // Only a robot already pressed against a fixture may touch one, and only to straighten up into more room. It must
        // never swing round where nothing but the length of the aisle fits it.
        const bend = Math.abs(heading - dir);
        if (tight === Infinity && !still && (here >= WALL_GAP || Math.min(bend, 8 - bend) > 1 || fit(next, heading) <= here)) continue;
        const yaw = heading * Math.PI / 4, swing = (((heading - dir + 12) % 8) - 4) * Math.PI / 4;
        let extra = price + (tight === Infinity ? 1 : still ? 0 : tight);
        // The others can only make it dearer, so ask about them last.
        const to = find((at * cells + next) * 8 + heading), least = cost[s]! + (turning + n) * STEP_S;
        if (closed[to] || cost[to]! <= least + extra) continue;
        // The corners swing out while it turns, so the floor has to be clear half way round and at the end of the turn.
        if (turning) {
          extra += turning / 2 * (meet(x, y, yaw - swing / 2, k + (turning >> 1)) + meet(x, y, yaw, k + turning));
        }
        const stay = atStart(next, heading), dx = (stay ? m.x : (a + 0.5) * CELL) - x, dy = (stay ? m.y : (b + 0.5) * CELL) - y;
        // The end of the move and, for a longer one, its middle. A body covers far more floor than one step does.
        for (let q = n; q > 0 && extra < Infinity; q -= 2) {
          const facing = home && stay ? m.yaw : turning ? yaw : yaw - swing * (1 - q / n);
          extra += Math.min(2, n) * meet(x + dx * q / n, y + dy * q / n, facing, k + turning + q, home && stay);
        }
        if (extra === Infinity) continue;
        const total = least + extra;
        if (cost[to]! <= total) continue;
        parent[to] = s; cost[to] = total; states[to] = (at * cells + next) * 8 + heading;
        heap.push(total + LEAN * (field[next] === Infinity ? 1e3 : field[next]!), to);
      }
    }
    // Boxed in: every way ends in somebody's path. Take the one that stays clear of them longest.
    if (!through && !heap.size) end = longest;
    const chain: number[] = [];
    for (let s = end; s >= 0; s = parent[s]!) chain.push(states[s]!);
    chain.reverse();
    const last = states[end]! >> 3, count = Math.floor(last / cells) + 1;
    const plan: Timed = {x: new Float64Array(count), y: new Float64Array(count), yaw: new Float64Array(count), count, from: now, goal: m.goal.join(),
      stop: stop < 0 ? [m.x, m.y] : [(stop % nx + 0.5) * CELL, (Math.floor(stop / nx) + 0.5) * CELL], ends: field[last % cells]! <= arrived};
    chain.forEach((s, n) => {
      const c = (s >> 3) % cells, k = ((s >> 3) - c) / cells, heading = s & 7, prior = n ? chain[n - 1]! : s;
      const home = atStart(c, heading), x = home ? m.x : (c % nx + 0.5) * CELL, y = home ? m.y : (Math.floor(c / nx) + 0.5) * CELL;
      const before = n ? Math.floor((prior >> 3) / cells) : 0, was = (prior >> 3) % cells;
      // It turns first, then drives.
      const from = prior & 7, di = c % nx - was % nx, dj = Math.floor(c / nx) - Math.floor(was / nx);
      const move = n ? moves[from]!.find(v => v.i === di && v.j === dj && v.heading === heading && v.turning + v.n === k - before) : undefined;
      const off = before + (move?.turning ?? 0), swing = (((heading - from + 12) % 8) - 4) * Math.PI / 4;
      for (let q = before; q <= k; q++) {
        const f = k > off ? Math.max(0, q - off) / (k - off) : 1, x0 = plan.x[before]!, y0 = plan.y[before]!;
        if (q === before && n) continue;
        plan.x[q] = n ? x0 + (x - x0) * f : x;
        plan.y[q] = n ? y0 + (y - y0) * f : y;
        plan.yaw[q] = home ? m.yaw : heading * Math.PI / 4 - (move?.turning ? 0 : swing * (1 - f));
      }
    });
    return plan;
  }
}
