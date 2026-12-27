import { expect, test } from "bun:test";
import * as wasm from "../static/kitchen/thermal/fs_kitchen_engine.js";
import { measureKitchenLab } from "./kitchen/meal_thermal";
import { LemonBroccoliSide, lemonBroccoliDocks, lemonBroccoliJobs, lemonBroccoliRecipe as recipe, servingShelf, type BroccoliJob } from "./kitchen/meal_side";

wasm.initSync({module:await Bun.file(new URL("../static/kitchen/thermal/fs_kitchen_engine_bg.wasm",import.meta.url)).arrayBuffer()});
const seaLevel = measureKitchenLab(wasm);
const mountain = measureKitchenLab(wasm,83_400);
const scene = await Bun.file(new URL("../static/kitchen/assets/commissary_catering_3200.scene3d.v1.json",import.meta.url)).json();
const transfer = (side: LemonBroccoliSide, id: BroccoliJob) => {
  expect(side.pickup(id)).toBe(true);
  expect(side.complete(id)).toBe(true);
  expect(Math.abs(side.massBalance().residualKg)).toBeLessThan(1e-12);
};
function load(lab = seaLevel) {
  const side = new LemonBroccoliSide(lab);
  transfer(side,"broccoli-stock");
  transfer(side,"lemon-wash");
  transfer(side,"lemon-dressing");
  return side;
}
function steam(side: LemonBroccoliSide,dt = 0.5) {
  for (let t = 0; t < 1_200 && !side.ready("broccoli-finish"); t += dt) side.advance(dt);
  expect(side.ready("broccoli-finish")).toBe(true);
  return side.steamSeconds;
}

test("25 portions originate in the actual walk-in freezer and steam on the authored combi rack", () => {
  expect(recipe.broccoliKg).toBeCloseTo(2.3813599425, 10);
  expect(recipe.juiceCups).toBe(0.5);
  expect(recipe.margarineCups).toBe(0.5);
  for (const dock of Object.values(lemonBroccoliDocks)) {
    const fixture = scene.fixtures.find((x:{fixture_id:string}) => x.fixture_id===dock.fixture);
    expect(fixture.sockets.some((s:{socket_id:string}) => s.socket_id===dock.interaction)).toBe(true);
    expect(fixture.sockets.some((s:{socket_id:string}) => s.socket_id==="stance_front")).toBe(true);
  }
  expect(lemonBroccoliJobs.find(j=>j.id==="broccoli-stock")!.to).toBe("combi");
  expect(lemonBroccoliJobs.find(j=>j.id==="lemon-wash")!.to).toBe("sink");
  const side = new LemonBroccoliSide(seaLevel);
  for (let t=0;t<600;t+=15) side.advance(15);
  expect(side.temperatureC).toBe(-18);
  expect(side.iceFraction).toBe(1);
  expect(side.steamHeatJ).toBe(0);
  expect(side.complete("broccoli-stock")).toBe(false);
  expect(side.ready("lemon-dressing")).toBe(false);
  expect(side.cargoKg("side-dressing")).toBe(0);
  expect(side.pickup("broccoli-stock")).toBe(true);
  side.advance(30);
  expect(side.temperatureC).toBeGreaterThan(-18);
  expect(side.steamSeconds).toBe(0);
  transfer(side,"lemon-wash");
  expect(side.cargoKg("side-lemons")).toBe(0);
  expect(side.cargoKg("side-dressing") + side.rindKg).toBeCloseTo(recipe.wholeLemonKg + recipe.margarineKg, 12);
});

test("thawing consumes latent heat at a fixed melting point before any hot-core dwell is credited", () => {
  const side = load();
  let firstIce = 0, secondIce = 0, firstT = 0;
  for (let t=0;t<150;t++) {
    side.advance(1);
    if (t===24) { firstIce=side.iceFraction; firstT=side.temperatureC; }
    if (t===60) secondIce=side.iceFraction;
  }
  expect(firstIce).toBeGreaterThan(secondIce);
  expect(secondIce).toBeGreaterThan(0);
  expect(firstT).toBeCloseTo(-0.6,8);
  expect(side.tenderSeconds).toBe(0);
  expect(side.complete("broccoli-finish")).toBe(false);
  const elapsed = steam(side);
  expect(elapsed).toBeGreaterThanOrEqual(recipe.steamMinS);
  expect(elapsed).toBeLessThanOrEqual(recipe.steamMaxS);
  expect(side.tenderSeconds).toBeGreaterThanOrEqual(25);
  expect(side.temperatureC).toBeGreaterThan(82);
  expect(side.iceFraction).toBe(0);
  // Independently add the sensible warm-up, fusion and thawed heating energies.
  const energy = recipe.broccoliKg * (1_820*17.4 + 303_000 + 4_010 * (side.temperatureC + 0.6));
  expect(side.steamHeatJ + side.ambientHeatJ).toBeCloseTo(energy,5);
  expect(Math.abs(side.massBalance().residualKg)).toBeLessThan(1e-12);
});

test("pressure, power and exposure change when the batch can leave the steamer", () => {
  expect(mountain.boilingC).toBeLessThan(seaLevel.boilingC-3);
  const baseline=load(), altitude=load(mountain), otherStep=load(), powerOff=load();
  expect(steam(altitude)).toBeGreaterThan(steam(baseline)+12);
  expect(Math.abs(steam(otherStep,2.0)-baseline.steamSeconds)).toBeLessThanOrEqual(2);
  for (let t=0;t<750;t+=5) powerOff.advance(5,{steamOn:false});
  expect(powerOff.ready("broccoli-finish")).toBe(false);
  expect(powerOff.steamHeatJ).toBe(0);
  expect(powerOff.temperatureC).toBeLessThan(22);
  baseline.advance(60); baseline.advance(60);
  expect(baseline.overcookSeconds).toBeGreaterThan(0);
});

test("opening the combi preserves cooked texture and gives credit only for time the core actually stays hot", () => {
  const partial = load(), nearlyCooked = load();
  for (let i = 0; i < 6000 && partial.tenderSeconds < 1; i++) partial.advance(.1);
  expect(partial.tenderSeconds).toBeGreaterThanOrEqual(1);
  const air = { steamOn: false, combiAirC: 22 };
  const earlySteam = partial.steamSeconds;
  for (let i = 0; i < 400 && partial.temperatureC >= 82; i++) partial.advance(.5, air);
  expect(partial.temperatureC).toBeLessThan(82);
  expect(partial.steamSeconds).toBe(earlySteam);
  expect(partial.tenderSeconds).toBe(0);
  expect(partial.ready("broccoli-finish")).toBe(false);

  for (let i = 0; i < 6000 && nearlyCooked.tenderSeconds < 24.8; i++) nearlyCooked.advance(.1);
  expect(nearlyCooked.tenderSeconds).toBeGreaterThanOrEqual(24.8);
  expect(nearlyCooked.ready("broccoli-finish")).toBe(false);
  const steamSeconds = nearlyCooked.steamSeconds, steamHeatJ = nearlyCooked.steamHeatJ;
  nearlyCooked.advance(.5, air);
  expect(nearlyCooked.temperatureC).toBeGreaterThan(82);
  expect(nearlyCooked.ready("broccoli-finish")).toBe(true);
  for (let i = 0; i < 100 && nearlyCooked.temperatureC >= recipe.hotHoldC; i++) nearlyCooked.advance(60, air);
  expect(nearlyCooked.temperatureC).toBeLessThan(recipe.hotHoldC);
  expect(nearlyCooked.tenderSeconds).toBe(25);
  expect(nearlyCooked.steamSeconds).toBe(steamSeconds);
  expect(nearlyCooked.steamHeatJ).toBe(steamHeatJ);
  expect(nearlyCooked.complete("broccoli-finish")).toBe(true);
  transfer(nearlyCooked, "broccoli-hold");
  expect(nearlyCooked.ready("broccoli-pass")).toBe(false);
  expect(nearlyCooked.servePortion(0)).toBe(false);
});

test("five family-style dishes retain every portion and close food, discard and condensing-steam mass", () => {
  const side = load();
  steam(side);
  const before = side.temperatureC;
  expect(side.complete("broccoli-finish")).toBe(true);
  expect(side.temperatureC).toBeLessThan(before);
  expect(side.drainedKg-side.condensateKg).toBeCloseTo(recipe.broccoliKg-25*0.092,12);
  transfer(side,"broccoli-hold");
  for (let t=0;t<600;t+=4) side.advance(4);
  expect(side.hotHoldSeconds).toBe(600);
  expect(side.temperatureC).toBeGreaterThan(recipe.hotHoldC);
  transfer(side,"broccoli-pass");
  expect(side.servePortion(1)).toBe(false);
  const panBefore=side.panKg;
  for(let i=0;i<6;i++)expect(side.servePortion(i)).toBe(true);
  expect(side.servePortion(5)).toBe(false);
  expect(side.dishes.map(d=>d.portions)).toEqual([5,1]);
  expect(side.panKg).toBeCloseTo(panBefore*19/25,12);
  expect(Math.abs(side.massBalance().residualKg)).toBeLessThan(1e-12);
  expect(side.complete("broccoli-serve")).toBe(true);
  expect(side.complete("broccoli-serve")).toBe(false);
  expect(side.dishes).toHaveLength(5);
  expect(side.dishes.reduce((n,d)=>n+d.portions,0)).toBe(25);
  for (const d of side.dishes) { expect(d.cups).toBe(2.5); expect(d.kg).toBeCloseTo(0.50684,4); }
  expect(side.panKg).toBe(0);
  expect(side.massBalance().servedKg).toBeCloseTo(recipe.cookedBroccoliKg + recipe.juiceKg + recipe.margarineKg,12);
  expect(Math.abs(side.massBalance().residualKg)).toBeLessThan(1e-12);
});

test("a cold holding cabinet and extended counter time withhold food from hot service", () => {
  const side = load();
  steam(side); side.complete("broccoli-finish"); transfer(side,"broccoli-hold");
  for (let t=0;t<2_400;t+=30) side.advance(30,{holdingOn:false});
  expect(side.temperatureC).toBeLessThan(recipe.hotHoldC);
  expect(side.pickup("broccoli-pass")).toBe(false);
  expect(side.complete("broccoli-serve")).toBe(false);
  expect(side.dishes).toHaveLength(0);
  for (let t=0;t<2_400;t+=30) side.advance(30);
  expect(side.temperatureC).toBeGreaterThan(recipe.hotHoldC);
  expect(side.hotHoldBreached).toBe(true);
  expect(side.pickup("broccoli-pass")).toBe(false);
  const delayed = load();
  steam(delayed); delayed.complete("broccoli-finish"); transfer(delayed,"broccoli-hold");
  expect(delayed.pickup("broccoli-pass")).toBe(true);
  for (let t=0;t<2_400;t+=30) delayed.advance(30);
  expect(delayed.complete("broccoli-pass")).toBe(true);
  expect(delayed.complete("broccoli-serve")).toBe(false);
  expect(delayed.massBalance().panKg).toBeGreaterThan(2.5);
});

test("the real service shelf's one-third power share holds the remaining half cups while an unpowered pan cools",()=>{
  const share=servingShelf.ratedW*servingShelf.transferEfficiency/3;
  const pans=[load(),load()];
  for(const side of pans){
    steam(side);side.complete("broccoli-finish");transfer(side,"broccoli-hold");
    // An offered station circuit cannot supply a carried pan.
    expect(side.pickup("broccoli-pass")).toBe(true);side.advance(8,{passHeatW:share});
    expect(side.passHeatJ).toBe(0);expect(side.complete("broccoli-pass")).toBe(true);
    for(let i=0;i<19;i++)expect(side.servePortion(i)).toBe(true);
  }
  const [warm,cold]=pans as [LemonBroccoliSide,LemonBroccoliSide];
  for(let t=0;t<1500;t+=5){warm.advance(5,{passHeatW:share});cold.advance(5);}
  expect(warm.passHeatJ).toBeGreaterThan(0);expect(warm.passHeatJ).toBeLessThanOrEqual(1500*share);
  expect(warm.temperatureC).toBeCloseTo(servingShelf.setpointC,1);expect(cold.temperatureC).toBeLessThan(recipe.hotHoldC);
  expect(warm.servePortion(19)).toBe(true);expect(cold.servePortion(19)).toBe(false);
  expect(warm.massBalance().residualKg).toBeCloseTo(0,10);
});

test("a declared cooked pan starts at the pass with paid-in food mass and zero credited work, heat or portions",()=>{
  const side=new LemonBroccoliSide(seaLevel),full=recipe.cookedBroccoliKg+recipe.juiceKg+recipe.margarineKg;
  for(const t of [NaN,-1,seaLevel.boilingC+1])expect(()=>side.stockPreparedPan(t)).toThrow(RangeError);
  side.stockPreparedPan(68);
  expect(side.stage).toBe("pass");expect(side.temperatureC).toBe(68);expect(side.iceFraction).toBe(0);
  expect([side.steamSeconds,side.tenderSeconds,side.hotHoldSeconds,side.steamHeatJ,side.ambientHeatJ,side.passHeatJ]).toEqual([0,0,0,0,0,0]);
  expect(side.dishes).toHaveLength(0);expect(side.completed.size).toBe(0);
  expect(side.massBalance()).toEqual({sourcedKg:full,inProcessKg:0,panKg:full,servedKg:0,rindKg:0,drainedKg:0,residualKg:0});
  expect(side.cargoKg("side-pan")).toBe(full);
  for(const raw of ["broccoli-stock","side-lemons","side-dressing"] as const)expect(side.cargoKg(raw)).toBe(0);
  for(const job of lemonBroccoliJobs)expect(side.ready(job.id)).toBe(job.id==="broccoli-serve");
  expect(()=>side.stockPreparedPan(70)).toThrow();
  expect(side.servePortion(1)).toBe(false);
  for(let i=0;i<25;i++){
    side.advance(1,{passHeatW:100});expect(side.servePortion(i)).toBe(true);expect(side.servePortion(i)).toBe(false);
  }
  expect(side.complete("broccoli-serve")).toBe(true);expect([...side.completed]).toEqual(["broccoli-serve"]);
  expect(side.passHeatJ).toBeGreaterThan(0);expect(side.passHeatJ).toBeLessThanOrEqual(2500);
  expect(side.dishes.map(d=>d.portions)).toEqual([5,5,5,5,5]);expect(side.panKg).toBe(0);
  expect(side.massBalance().servedKg).toBeCloseTo(full,12);
  const tooCold=new LemonBroccoliSide(seaLevel);tooCold.stockPreparedPan(55);
  expect(tooCold.ready("broccoli-serve")).toBe(false);expect(tooCold.servePortion(0)).toBe(false);
  const inFlight=new LemonBroccoliSide(seaLevel);expect(inFlight.pickup("lemon-wash")).toBe(true);
  expect(()=>inFlight.stockPreparedPan(68)).toThrow();expect(inFlight.cargoKg("broccoli-stock")).toBe(recipe.broccoliKg);
});

test("cooling of an empty steel pass pan after all 25 portions are served does not latch hotHoldBreached", () => {
  const side = new LemonBroccoliSide(seaLevel);
  side.stockPreparedPan(68);
  for (let i = 0; i < 25; i++) expect(side.servePortion(i)).toBe(true);
  expect(side.panKg).toBe(0);
  expect(side.stage).toBe("pass");
  expect(side.hotHoldBreached).toBe(false);
  // Empty steel pan cools below 135 °F while chef finishes returning the ladle prior to complete("broccoli-serve").
  for (let t = 0; t < 180; t += 10) side.advance(10, { passHeatW: 250 });
  expect(side.temperatureC).toBeLessThan(recipe.hotHoldC);
  expect(side.hotHoldBreached).toBe(false);
  expect(side.ready("broccoli-serve")).toBe(true);
  expect(side.complete("broccoli-serve")).toBe(true);
});
