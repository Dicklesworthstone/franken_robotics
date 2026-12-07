import type { KitchenAabb } from "./lie_fleet";
import type { FloorPoint } from "./meal_service";

interface Block {
  loX: number;
  hiX: number;
  loY: number;
  hiY: number;
}

/** Route a standing worker to an actual fixture socket; an unreachable socket has no path. */
export class KitchenWalkMap {
  private readonly blocks: Block[];
  private readonly size = 0.20;
  private readonly cols: number;
  private readonly rows: number;
  private readonly open: Uint8Array;

  constructor(
    private width: number,
    private depth: number,
    obstacles: KitchenAabb[],
    private radius: number,
    height: number,
  ) {
    this.cols = Math.ceil(width / this.size);
    this.rows = Math.ceil(depth / this.size);
    this.blocks = obstacles.filter((b) => b.min_m[2] < height && b.max_m[2] > 0.025).map((b) => ({
      loX: b.min_m[0] - radius,
      hiX: b.max_m[0] + radius,
      loY: b.min_m[1] - radius,
      hiY: b.max_m[1] + radius,
    }));
    this.open = new Uint8Array(this.rows * this.cols);
    for (let i = 0; i < this.open.length; i++) {
      const p = this.point(i);
      this.open[i] = Number(this.clear(p, p));
    }
  }
  private point(i: number): FloorPoint {
    return [(i % this.cols + 0.5) * this.size, (Math.floor(i / this.cols) + 0.5) * this.size];
  }
  clear(a: FloorPoint, b: FloorPoint): boolean {
    for (const p of [a, b]) {
      if (
        p[0] < this.radius || p[0] > this.width - this.radius || p[1] < this.radius ||
        p[1] > this.depth - this.radius
      ) return false;
    }
    for (const block of this.blocks) {
      let enter = 0, leave = 1;
      for (const i of [0, 1] as const) {
        const lo = i === 0 ? block.loX : block.loY, hi = i === 0 ? block.hiX : block.hiY, d = b[i] - a[i];
        if (Math.abs(d) < 1e-10) {
          if (a[i] < lo || a[i] > hi) {
            leave = -1;
            break;
          }
        } else {
          const t0 = (lo - a[i]) / d, t1 = (hi - a[i]) / d;
          enter = Math.max(enter, Math.min(t0, t1));
          leave = Math.min(leave, Math.max(t0, t1));
        }
      }
      if (enter <= leave) return false;
    }
    return true;
  }
  private nearby(p: FloorPoint) {
    const col = Math.floor(p[0] / this.size), row = Math.floor(p[1] / this.size);
    let nearest = -1, best = Infinity;
    for (let y = Math.max(0, row - 2); y <= Math.min(this.rows - 1, row + 2); y++) {
      for (let x = Math.max(0, col - 2); x <= Math.min(this.cols - 1, col + 2); x++) {
        const i = y * this.cols + x;
        if (!this.open[i]) continue;
        const q = this.point(i), d = Math.hypot(p[0] - q[0], p[1] - q[1]);
        if (d < best && this.clear(p, q)) {
          nearest = i;
          best = d;
        }
      }
    }
    return nearest;
  }
  route(start: FloorPoint, goal: FloorPoint): FloorPoint[] {
    if (this.clear(start, goal)) return [goal];
    const first = this.nearby(start), last = this.nearby(goal);
    if (first < 0 || last < 0) return [];
    // Grid edges have equal length. Mark when enqueuing so each cell enters at most once.
    const parent = new Int32Array(this.open.length).fill(-1), queue = new Int32Array(this.open.length);
    queue[0] = first;
    parent[first] = first;
    let read = 0, write = 1;
    while (read < write && parent[last] === -1) {
      const at = queue[read++]!, x = at % this.cols, y = Math.floor(at / this.cols);
      for (const [nx, ny] of [[x - 1, y], [x + 1, y], [x, y - 1], [x, y + 1]] as const) {
        if (nx < 0 || nx >= this.cols || ny < 0 || ny >= this.rows) continue;
        const i = ny * this.cols + nx;
        if (parent[i] === -1 && this.open[i] && this.clear(this.point(at), this.point(i))) {
          parent[i] = at;
          queue[write++] = i;
        }
      }
    }
    if (parent[last] === -1) return [];
    const raw: FloorPoint[] = [goal];
    for (let i = last; i !== first; i = parent[i]!) raw.push(this.point(i));
    raw.push(this.point(first));
    raw.reverse();
    const turns: FloorPoint[] = [];
    let origin = start;
    for (let i = 0; i < raw.length;) {
      let furthest = i;
      while (furthest + 1 < raw.length && this.clear(origin, raw[furthest + 1]!)) furthest++;
      origin = raw[furthest]!;
      turns.push(origin);
      i = furthest + 1;
    }
    return turns;
  }
}
