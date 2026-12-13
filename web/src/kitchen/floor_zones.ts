/**
 * The kitchen floor's wet and greasy zones as FrankenSim's world holds them (`apps/kitchen_world_wasm`, `FloorZone`),
 * and what the robots' feet did on the floor. Off unless a run asks for them (`?floorzones=`) or the page's wet_floor
 * hazard is on (`hazardFloorBoxes`): the world's floor is otherwise `DRY_FLOOR_MU` everywhere but under the patrol's
 * grease spill.
 *
 * The robots' controllers are not told of a zone: they plan with one friction whatever the floor is.
 */
import type { StanceReading } from "./frankensim_world";

export interface FloorZone {
  id: string;
  /** `[x0, y0, x1, y1]` in the kitchen frame [m]. */
  bounds: readonly [number, number, number, number];
  /** Friction of any contact with the floor inside it. */
  mu: number;
  /** Its edge: the friction runs from the dry floor's to `mu` over `width`, beginning `outer` outside the bounds [m],
   * straight or along a smoothstep. */
  outer: number;
  width: number;
  smooth: boolean;
}

/**
 * Where a working commissary's floor is wet or greasy. Chang et al. 2004 (Applied Ergonomics 35:401-408), quarry tile in
 * ten fast-food kitchens: sink areas 0.28 (SD 0.21), greasy areas 0.71-0.79, dry areas 0.90-0.91.
 *  - `sink`: the floor a robot stands on at the 48 in vegetable sink, at the sink mean.
 *  - `dish`: the planar drive's dish-pit apron, with its friction and edge (`surfaceFrictionAt`).
 *  - `range`: the aisle in front of the fryer, griddle and ranges, at the lowest greasy-area mean.
 */
export const SHIFT_FLOOR_ZONES: readonly FloorZone[] = [
  { id: "sink", bounds: [0.95, 17.4, 2.7, 18.4], mu: 0.28, outer: 0.35, width: 0.55, smooth: false },
  { id: "dish", bounds: [8.6, 15.2, 11.2, 18.4], mu: 0.24, outer: 0.35, width: 0.55, smooth: false },
  { id: "range", bounds: [13.0, 6.3, 14.2, 9.7], mu: 0.71, outer: 0.35, width: 0.55, smooth: false },
];

/**
 * The zones a run asks for: `shift` is every zone above at its own friction; `sink=0.14,dish=0.14` is those zones, at
 * those frictions. Anything else is refused.
 */
export function parseFloorZones(spec: string): FloorZone[] {
  if (spec === "shift") return [...SHIFT_FLOOR_ZONES];
  const seen = new Set<string>();
  return spec.split(",").map((part) => {
    const [, id, value] = /^([a-z]+)=(\d+(?:\.\d+)?)$/.exec(part.trim()) ?? [];
    const zone = SHIFT_FLOOR_ZONES.find((z) => z.id === id), mu = Number(value);
    if (!zone || !(mu <= 2) || seen.has(zone.id)) {
      throw new Error(`Floor zones are "shift" or a list of ${SHIFT_FLOOR_ZONES.map((z) => `${z.id}=<friction>`).join(", ")}, each once: ${spec}`);
    }
    seen.add(zone.id);
    return { ...zone, mu };
  });
}

/** The wet_floor hazard's zones in world physics: one floor-level box per zone above, `hazard-floor-<zone>` at its
 * bounds, which the world fleet puts on its floor at the zone's friction (`hazardFloorZone`). The friction sweep's
 * KILL-FILM rule put them there (`tools/kitchen_demo/friction_sweep_results.json`): at the sink-area mean, 48.5 % of 600
 * crossings ended otherwise than on the dry floor, against a 10 % threshold. The planar drive's hazard floor has only
 * the dish-pit apron among them (`surfaceFrictionAt`). */
export function hazardFloorBoxes(): { id: string; min_m: [number, number, number]; max_m: [number, number, number] }[] {
  return SHIFT_FLOOR_ZONES.map((z) => ({ id: `hazard-floor-${z.id}`, min_m: [z.bounds[0], z.bounds[1], 0], max_m: [z.bounds[2], z.bounds[3], 0] }));
}

/** The zone a `hazard-floor-<zone>` box stands for, at the box's bounds; undefined for any other box. */
export function hazardFloorZone(box: { id: string; min_m: readonly number[]; max_m: readonly number[] }): FloorZone | undefined {
  const zone = SHIFT_FLOOR_ZONES.find((z) => box.id === `hazard-floor-${z.id}`);
  return zone && { ...zone, bounds: [box.min_m[0]!, box.min_m[1]!, box.max_m[0]!, box.max_m[1]!] };
}

/** Zones as `KitchenWorldHandle.set_floor_zones` takes them, eight values each. */
export function floorZoneRows(zones: readonly FloorZone[]): Float64Array {
  return Float64Array.from(zones.flatMap((z) => [...z.bounds, z.mu, z.outer, z.width, z.smooth ? 1 : 0]));
}

/** A stance is a slip once its sole has moved this far from where it was planted [m]: 3 cm, about where slip-and-fall
 * studies put the line between a micro-slip and a slip the walker notices (usually credited to Leamon and Li 1990, taken
 * here from later papers that cite it). */
export const SLIP_M = 0.03;

/** A robot's stances, added up. */
export interface SlipTotals {
  stances: number;
  /** Stances whose sole moved more than `SLIP_M`. */
  slips: number;
  /** The farthest any sole moved from where it was planted, and that distance summed over the stances [m]. */
  maxSlipM: number;
  slipM: number;
  /** The path the feet's contact points slid on the floor [m], and for how long [s]. */
  slideM: number;
  slideS: number;
  /** Time the feet were loaded, summed over the feet [s]. */
  loadedS: number;
  /** Largest friction utilisation |f_t|/(μ·f_n) of a substep, and the lowest friction stood on (null before any). */
  peakUse: number;
  minMu: number | null;
}

export const noSlip = (): SlipTotals =>
  ({ stances: 0, slips: 0, maxSlipM: 0, slipM: 0, slideM: 0, slideS: 0, loadedS: 0, peakUse: 0, minMu: null });

/** Add one stance to a robot's totals. */
export function addStance(t: SlipTotals, s: StanceReading): SlipTotals {
  t.stances++;
  if (s.slipM > SLIP_M) t.slips++;
  t.maxSlipM = Math.max(t.maxSlipM, s.slipM);
  t.slipM += s.slipM;
  t.slideM += s.slideM;
  t.slideS += s.slideS;
  t.loadedS += s.loadedS;
  t.peakUse = Math.max(t.peakUse, s.peakUse);
  if (s.mu !== null) t.minMu = t.minMu === null ? s.mu : Math.min(t.minMu, s.mu);
  return t;
}
