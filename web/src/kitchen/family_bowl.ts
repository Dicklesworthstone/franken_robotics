/**
 * The unheated porcelain family bowl as a lumped thermal body.
 *
 * Hot service is gated on the holding pan, where the recipe puts the control point ("Hold for hot service at 140 °F
 * or higher", minestroneSource in meal_service.ts). A bowl does not change that gate. It changes what a guest
 * receives: the landed portion shares its heat with the porcelain, so the dish temperature right after the landing
 * and after a declared delay are reported per portion.
 */

/** The ivory family bowl's lathe profile as (radius, height) in metres. The outer run goes from the foot to the lip,
 * and the inner run returns from the lip to the centre of the floor. meal_props.ts renders this profile. */
export const familyBowlProfile: readonly (readonly [number, number])[] = [
  [0, 0], [0.061, 0], [0.070, 0.007], [0.085, 0.045], [0.098, 0.086],
  [0.098, 0.089], [0.094, 0.089], [0.081, 0.047], [0.066, 0.010], [0, 0.007],
];
const lip = 5;

/** Volume of the solid swept by a closed lathe profile, by Pappus' theorem. */
export function latheSolidM3(profile: readonly (readonly [number, number])[]) {
  let sum = 0;
  for (const [i, [r1, h1]] of profile.entries()) {
    const [r2, h2] = profile[(i + 1) % profile.length]!;
    sum += (r1 * r1 + r1 * r2 + r2 * r2) * (h2 - h1) / 3;
  }
  return Math.abs(Math.PI * sum);
}

/** Lateral area swept by an open run of a lathe profile (a chain of conical frustums). */
export function latheSurfaceM2(run: readonly (readonly [number, number])[]) {
  let area = 0;
  for (let i = 1; i < run.length; i++) {
    const [r1, h1] = run[i - 1]!, [r2, h2] = run[i]!;
    area += Math.PI * (r1 + r2) * Math.hypot(r2 - r1, h2 - h1);
  }
  return area;
}

/** Room air, as in meal_thermal.ts. */
export const roomC = 22;
/** The recipe's hot-holding control point: 140 °F. */
export const hotHoldC = (140 - 32) * 5 / 9;
// Engineering ToolBox: porcelain specific gravity 2.2-2.4 ("Ceramic Materials - Properties") and specific heat
// 1085 J/(kg K) ("Specific Heat of Common Materials").
const porcelainDensityKgM3 = 2300;
const porcelainHeatJkgK = 1085;
// The specific heats of the Stockpot inventories in meal_thermal.ts.
const foodHeatJkgK = 3600;
const waterHeatJkgK = 4184;
const contentsJK = (foodKg: number, waterKg: number) => foodKg * foodHeatJkgK + waterKg * waterHeatJkgK;

/**
 * The holding-pan temperature of one guest's share: every withdrawal since the previous credited portion, weighted by
 * the heat capacity it carried (as a Stockpot mixes). The receiving bowl's food is a different quantity: it mixes every
 * share that landed in the bowl. Food left in a carrier from an earlier draw keeps that draw's temperature.
 */
export class PortionDraw {
  private joules = 0;
  private joulesPerK = 0;
  private lastC = Number.NaN;
  /** Book food and water that left the pan carrying `joules` (the return value of Stockpot.transferMixedKg). */
  book(foodKg: number, waterKg: number, joules: number) {
    if (![foodKg, waterKg, joules].every(Number.isFinite) || foodKg < 0 || waterKg < 0) {
      throw new RangeError("Invalid drawn food");
    }
    const joulesPerK = contentsJK(foodKg, waterKg);
    if (joulesPerK <= 0) return;
    this.joules += joules;
    this.joulesPerK += joulesPerK;
    this.lastC = joules / joulesPerK;
  }
  /** NaN before the first withdrawal, so a share with no drawn food never passes the hot-holding gate. */
  get temperatureC() {
    return this.joulesPerK > 0 ? this.joules / this.joulesPerK : this.lastC;
  }
  /** The share was credited: later withdrawals belong to the next guest. */
  close() {
    this.joules = 0;
    this.joulesPerK = 0;
  }
}

export interface FamilyBowlSpec {
  ceramicKg: number;
  specificHeatJkgK: number;
  /** The dish temperature when the first portion lands: room air, or the dish taken from a plate warmer. */
  startC: number;
  outerAreaM2: number;
  innerAreaM2: number;
  openAreaM2: number;
  /** Natural convection plus radiation from the glazed porcelain to room air. A declared estimate. */
  wallHWm2K: number;
  /** The open food surface, including evaporation from hot soup and pasta. A declared estimate. */
  openHWm2K: number;
  /** The declared interval from landing to the table at which each portion's temperature is also reported. */
  delayS: number;
}

/** The rendered porcelain dish, at room temperature unless a pre-warm temperature is declared. */
export function familyBowl(startC = roomC): FamilyBowlSpec {
  if (!Number.isFinite(startC) || startC < 0 || startC > 100) throw new RangeError("Invalid bowl start temperature");
  const lipRadius = familyBowlProfile[lip + 1]![0];
  return {
    ceramicKg: latheSolidM3(familyBowlProfile) * porcelainDensityKgM3,
    specificHeatJkgK: porcelainHeatJkgK,
    startC,
    outerAreaM2: latheSurfaceM2(familyBowlProfile.slice(0, lip + 1)),
    innerAreaM2: latheSurfaceM2(familyBowlProfile.slice(lip + 1)),
    openAreaM2: Math.PI * lipRadius * lipRadius,
    wallHWm2K: 10,
    openHWm2K: 25,
    delayS: 120,
  };
}

/** Each landed portion equilibrates at once with the dish and the food already in it. */
export class FamilyBowl {
  temperatureC: number;
  contentsJK = 0;
  readonly wallJK: number;
  constructor(readonly spec: FamilyBowlSpec) {
    const values = [spec.ceramicKg, spec.specificHeatJkgK, spec.outerAreaM2, spec.innerAreaM2, spec.openAreaM2,
      spec.wallHWm2K, spec.openHWm2K, spec.delayS];
    if (!values.every((x) => Number.isFinite(x) && x >= 0) || !Number.isFinite(spec.startC)) {
      throw new RangeError("Invalid family bowl");
    }
    this.temperatureC = spec.startC;
    this.wallJK = spec.ceramicKg * spec.specificHeatJkgK;
  }
  get heatCapacityJK() {
    return this.wallJK + this.contentsJK;
  }
  get lossWK() {
    const s = this.spec;
    return s.outerAreaM2 * s.wallHWm2K + (this.contentsJK > 0 ? s.openAreaM2 * s.openHWm2K : s.innerAreaM2 * s.wallHWm2K);
  }
  /** Add food at its own temperature and return the dish temperature after the landing. */
  receive(foodKg: number, waterKg: number, temperatureC: number) {
    if (![foodKg, waterKg, temperatureC].every(Number.isFinite) || foodKg < 0 || waterKg < 0) {
      throw new RangeError("Invalid landed food");
    }
    const joulesPerK = contentsJK(foodKg, waterKg);
    if (joulesPerK > 0) {
      this.temperatureC = (this.heatCapacityJK * this.temperatureC + joulesPerK * temperatureC) /
        (this.heatCapacityJK + joulesPerK);
      this.contentsJK += joulesPerK;
    }
    return this.temperatureC;
  }
  /** An empty dish waits at its declared start temperature. Once served, it exchanges heat with the room. */
  advance(dt: number) {
    if (!Number.isFinite(dt) || dt < 0) throw new RangeError("Invalid bowl time step");
    if (this.contentsJK > 0) this.temperatureC = this.after(dt);
  }
  /** The dish temperature after `seconds` with no further food. */
  after(seconds: number) {
    return roomC + (this.temperatureC - roomC) * Math.exp(-this.lossWK * seconds / this.heatCapacityJK);
  }
}

export interface PortionTemperature {
  component: "soup" | "pasta";
  ordinal: number;
  bowl: number;
  atS: number;
  /** The guest's food as it left the holding pan. This is the temperature the hot-service gate checks. */
  drawnC: number;
  /** The dish right after the landing that completed the guest's share. */
  landingC: number;
  /** The same dish after the declared delay, with no further food. */
  afterDelayC: number;
}
