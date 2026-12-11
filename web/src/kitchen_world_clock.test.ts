import {expect, test} from 'bun:test';
import {readFileSync} from 'node:fs';
import {initKitchenWasm} from './kitchen/badas_edge';
import {EyeSafetyHistory, eyeWorldSample, type EyeSafetyLabel} from './kitchen/eye_safety';
import {KitchenStaffCrew, parseStaffManifest} from './kitchen/kitchen_staff';
import {BUILTIN_COMMISSARY, CommissaryFleetController} from './kitchen/lie_fleet';
import {WORLD_CLOCK, worldElapsed} from './kitchen/world_clock';
import {WorldFleet, WORLD_SETTLE_S} from './kitchen/world_fleet';
import {worldRobotModels} from './kitchen/world_models';

test('whole solver periods follow accumulated time through rate changes and tiny steps', () => {
  for (const pattern of [[1/32], [1/30], [.002, .001, .004, .0001, 1/32, 1/60, .1]]) {
    let time = 0, elapsed = 0, worst = 0;
    for (let i = 0; i < 3200; ++i) {
      const next = time + pattern[i % pattern.length]!;
      const dt = worldElapsed(time, next);
      if (dt < 0 || Math.abs(dt * 250 - Math.round(dt * 250)) > 1e-10) throw Error('fractional or negative period');
      elapsed += dt;
      time = next;
      worst = Math.max(worst, Math.abs(elapsed - time));
    }
    expect(worst).toBeLessThanOrEqual(.002000001);
  }
  expect(worldElapsed(0, 8/32)).toBe(.252);
  expect(worldElapsed(0, 1)).toBe(1);
});

test('the 32 Hz G1 and staff clocks keep complete native horizons and reject a skipped physics period', async () => {
  const pkg = new URL('../static/kitchen/world/', import.meta.url);
  const b = await import(new URL('frob_kitchen_world.js', pkg).href);
  b.initSync({module:new WebAssembly.Module(readFileSync(new URL('frob_kitchen_world_bg.wasm', pkg)))});
  await initKitchenWasm();
  const f = new CommissaryFleetController({...BUILTIN_COMMISSARY,static_aabbs:[]},'patrol',undefined,true,'fixed-map');
  expect(f.initializeNativeMechanics()).toBe(true);
  const id = f.addRobot('g1','g1-clock',{position:[7.35,8.7,0],yaw:Math.PI/2});
  for (const r of [...f.robots]) if (r.id !== id) f.removeRobot(r.id);
  f.setGoalPosition(id,[7.35,11,0]);
  const crew = new KitchenStaffCrew(parseStaffManifest(await Bun.file(
    new URL('../static/kitchen/staff/staff_rig_manifest.json', import.meta.url)).json()));
  expect(crew.dispatch({staff_id:'cook',seq:1,preset:'p50',activity:'walk',at:{x:2,y:3,yaw:0},goal:{x:4,y:3}})).toBe(true);
  const prior = new Map<string,[number,number,number]>();
  const world = new WorldFleet(b,worldRobotModels());
  f.useWorldPhysics(world);
  const good = new EyeSafetyHistory(id), broken = new EyeSafetyHistory(id);
  const labels: EyeSafetyLabel[] = [];
  let missed = 0, peak = 0, shorter = 0;
  try {
    for (let i = 1; i <= 384; ++i) {
      const previous = world.timeS ?? WORLD_SETTLE_S;
      const p = f.step(1/32,{source:'idle',frame_seq:0,speed_mps:0,accel_mps2:0,steering_rad:0,collision_risk:0,latency_ms:0});
      const t = world.timeS!;
      peak = Math.max(peak, Math.abs(t - WORLD_SETTLE_S - i/32));
      if (t-previous < .03) shorter++;
      expect(p.sim_time_s).toBe(i/32);
      const sample = eyeWorldSample(p, world, id, f.map, crew.step(1/32), prior);
      if (i === 1) { expect(sample).toBeNull(); continue; }
      if (!sample) throw Error('missing staff sample at tick ' + i);
      good.observe(i, p.sim_time_s, 1, world.builds, sample, (_, label) => labels.push(label));
      broken.observe(i, p.sim_time_s, 1, world.builds, {...sample,t:t+(i >= 181 ? .004 : 0)}, () => missed++);
      if (i % 4 === 0) {
        const frame = {robot_id:id,generation:1,exposure_tick:i,capture_time_s:i/32,x_m:sample.x,y_m:sample.y,yaw_rad:sample.yaw};
        good.expose(frame);
        broken.expose(frame);
      }
    }
    console.log('G1 camera and world clocks', {elapsed:world.timeS!-WORLD_SETTLE_S,peak,shorter,labels:labels.length});
    expect(peak).toBeLessThanOrEqual(.002000001);
    expect(shorter).toBe(72);
    expect(world.timeS!-WORLD_SETTLE_S).toBeCloseTo(12,9);
    expect(labels).toHaveLength(44);
    expect(missed).toBe(0);
    for (const label of labels) {
      expect(label.world_clock).toBe(WORLD_CLOCK);
      expect(label.through_tick-label.exposure_tick).toBe(205);
      expect(label.through_world_s-label.t).toBeGreaterThanOrEqual(6.4);
      expect(label.through_world_s-label.t-label.reading_dt_s).toBeLessThan(6.4);
      expect(label.future).toHaveLength(64);
    }
  } finally { world.dispose(); }
}, 45000);
