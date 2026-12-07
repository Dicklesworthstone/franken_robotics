import type { KitchenTwinSim } from "../../static/kitchen/thermal/fs_kitchen_engine";

type WorldPoint = { readonly x: number; readonly y: number; readonly z: number };

export interface CarrotCut {
  timeS: number;
  pushM: number;
  sliceM: number;
  slicePushRatio: number;
  modelSlicePushRatio: number;
  /** Equivalent prior strokes at this draw ratio, the integer wear input accepted by the lab. */
  modelPriorCuts: number;
  pushForceN: number;
  fractureWorkJ: number;
  frictionHeatJ: number;
  energyResidualJ: number;
  edgeRadiusUm: number;
  pieces: number;
  receipt: string;
}

/** Track a knife's accepted motion at the horizontal cutting board. The lab evaluates a
 * reference carrot cut (45 mm wide and deep, 0.06 m/s nominal push) at the observed draw ratio. */
export class CarrotCutting {
  private sim?: KitchenTwinSim;
  private disposed = false;
  private previous?: { x: number; y: number; z: number; touching: boolean };
  private time = -Infinity;
  private lowestY = Infinity;
  private topY = Infinity;
  private sliceM = 0;
  private latched = false;
  private strokes = 0;
  private fractureWorkJ = 0;
  private frictionHeatJ = 0;
  private last: CarrotCut | null = null;

  constructor(private readonly createSim: () => KitchenTwinSim, private readonly skinM = 0.0015) {
    if (!Number.isFinite(skinM) || skinM <= 0) throw new RangeError("Invalid knife contact skin");
  }

  /** All three sockets come from the accepted metal transform. A null gap means no active
   * steel-edge/carrot contact. Y is vertical in the renderer's world coordinates. */
  observe(timeS: number, belly: WorldPoint, heel: WorldPoint, tip: WorldPoint, gapM: number | null) {
    if (this.disposed) throw new Error("This cutting shift has ended");
    if (
      ![timeS, belly.x, belly.y, belly.z, heel.x, heel.z, tip.x, tip.z].every(Number.isFinite) ||
      (gapM !== null && !Number.isFinite(gapM))
    ) throw new RangeError("Invalid knife motion");
    if (timeS <= this.time) return null;
    this.time = timeS;
    const previous = this.previous;
    const touching = gapM !== null && gapM <= this.skinM;
    this.previous = { x: belly.x, y: belly.y, z: belly.z, touching };
    // Require a measurable upstroke to arm the next cut. Losing contact for a frame
    // inside one descending stroke cannot count the same cut twice.
    if (belly.y - this.lowestY > 2 * this.skinM) this.arm(belly.y);
    if (!previous?.touching || !touching) {
      if (!this.latched) this.arm(belly.y);
      return null;
    }
    if (belly.y >= this.lowestY) return null;
    const descent = this.lowestY - belly.y;
    this.lowestY = belly.y;
    if (this.latched) return null;
    const dx = tip.x - heel.x, dz = tip.z - heel.z, length = Math.hypot(dx, dz);
    if (length <= this.skinM) {
      this.arm(belly.y);
      return null;
    }
    // Count motion along the steel edge on the board plane during fresh downward travel.
    const draw = Math.abs((belly.x - previous.x) * dx + (belly.z - previous.z) * dz) / length;
    this.sliceM += draw * descent / (previous.y - belly.y);
    const pushM = this.topY - belly.y;
    if (pushM <= this.skinM || gapM === null || gapM >= 0) return null;
    const cut = this.solve(timeS, pushM, this.sliceM);
    this.latched = true;
    this.strokes++;
    this.fractureWorkJ += cut.fractureWorkJ;
    this.frictionHeatJ += cut.frictionHeatJ;
    this.last = cut;
    return cut;
  }

  private arm(height: number) {
    this.lowestY = this.topY = height;
    this.latched = false;
    this.sliceM = 0;
  }

  private solve(timeS: number, pushM: number, sliceM: number): CarrotCut {
    const sim = this.sim ??= this.createSim();
    const slicePushRatio = sliceM / pushM, modelSlicePushRatio = Math.min(8, slicePushRatio);
    const priorCuts = this.wearAt(sim, modelSlicePushRatio);
    // One stage bisects one reference carrot. The upstream demo's trigger adds 25 wear
    // cycles. Restore the carried edge wear afterward. Both methods evaluate fs-solid's
    // cutting component and topological split.
    const configure = () => sim.set_prep_config(0, modelSlicePushRatio, priorCuts, 1, 36);
    configure();
    sim.trigger_knife_cut();
    configure();
    const state = sim.snapshot(), split = sim.prep_spatial_detail();
    const cut = {
      timeS,
      pushM,
      sliceM,
      slicePushRatio,
      modelSlicePushRatio,
      modelPriorCuts: priorCuts,
      pushForceN: state[111]!,
      edgeRadiusUm: state[112]!,
      pieces: split[15]!,
      fractureWorkJ: split[16]!,
      frictionHeatJ: split[17]!,
      energyResidualJ: split[18]!,
      receipt: sim.split_receipt_hex(),
    };
    if (
      !(cut.pushForceN > 0 && cut.fractureWorkJ > 0 && cut.frictionHeatJ >= 0 &&
        cut.edgeRadiusUm > 0 && Number.isFinite(cut.energyResidualJ) && cut.pieces === 2 &&
        /^[0-9a-f]{16}$/.test(cut.receipt))
    ) throw new Error("FrankenSim rejected the carrot split");
    return cut;
  }

  private wearAt(sim: KitchenTwinSim, ratio: number) {
    const last = this.last;
    if (!last) return 0;
    const following = Math.min(last.modelPriorCuts + 1, 5000);
    if (Math.abs(ratio - last.modelSlicePushRatio) < 1e-9) return following;
    // The binding reconstructs all previous wear at the CURRENT draw ratio. Match the
    // last accepted radius to the nearest available integer input at the new ratio.
    // An output radius already includes one stroke, so n prior strokes use input n-1.
    const radiusBefore = (n: number) => {
      if (!n) return 5; // initial_edge_radius_m in FrankenSim's PrepSpatialRig
      sim.set_prep_config(0, ratio, n - 1, 1, 36);
      return sim.snapshot()[112]!;
    };
    let lo = 0, hi = following, lower = radiusBefore(0), higher = radiusBefore(hi);
    while (higher < last.edgeRadiusUm && hi < 5000) {
      lo = hi;
      lower = higher;
      hi = Math.min(2 * hi, 5000);
      higher = radiusBefore(hi);
    }
    while (hi - lo > 1) {
      const mid = Math.floor((hi + lo) / 2), radius = radiusBefore(mid);
      if (radius < last.edgeRadiusUm) {
        lo = mid;
        lower = radius;
      } else {
        hi = mid;
        higher = radius;
      }
    }
    return last.edgeRadiusUm - lower < higher - last.edgeRadiusUm ? lo : hi;
  }

  /** A change of worker, task or grasp clears any incomplete stroke and retains the knife's wear. */
  endStroke() {
    this.previous = undefined;
    this.time = -Infinity;
    this.arm(Infinity);
  }

  snapshot() {
    return {
      strokes: this.strokes,
      fractureWorkJ: this.fractureWorkJ,
      frictionHeatJ: this.frictionHeatJ,
      last: this.last,
    };
  }

  dispose() {
    this.sim?.free();
    this.sim = undefined;
    this.disposed = true;
    this.endStroke();
  }
}
