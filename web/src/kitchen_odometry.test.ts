import {expect, test} from 'bun:test';
import {readFileSync} from 'node:fs';
import {initKitchenWasm} from './kitchen/badas_edge';
import {BUILTIN_COMMISSARY, CommissaryFleetController} from './kitchen/lie_fleet';
import {encoderKind, noisySpeed, SpeedOdometry, speedSettings, wheelSpeed} from './kitchen/odometry';
import {WorldFleet} from './kitchen/world_fleet';
import {worldRobotModels} from './kitchen/world_models';

test('stance odometry cancels yaw, rejects unloaded soles and never uses absolute displacement', () => {
  const sensor = new SpeedOdometry();
  const read = (x: number, yaw: number, fz: number, t: number, build = 1) => sensor.stance({
    yaw, controller: {com:[x,0,1], feet: [{at: [x+.2-t*.3,.1], fz}, {at: [x+t*4,.1], fz: 0}]},
  }, t, build);
  expect(read(0,0,100,0)).toBe(0);
  expect(read(3,1.1,100,.04)).toBeCloseTo(.3,9);
  expect(read(-5,-1,0,.08)).toBeCloseTo(.3,9);
  expect(Number.isNaN(read(1,0,0,.2))).toBe(true);
  expect(read(1,0,100,.24,2)).toBe(0);
  expect(encoderKind('g1',false)).toBe('unsupported');
  expect(encoderKind('g1',true)).toBe('stance-foot');
  expect(encoderKind('mecanum',true)).toBe('wheel');
});

test('wheel odometry removes yaw, retains lateral spin and measures actual slip in the planar plant', async () => {
  const start = {left_wheel_rad:0, right_wheel_rad:0};
  expect(wheelSpeed(start,{left_wheel_rad:1,right_wheel_rad:5,mecanum_side_rad:4},.1,.5)).toBeCloseTo(1,10);
  expect((await initKitchenWasm())?.WasmKitchenPhysics).toBeDefined();
  const f = new CommissaryFleetController({...BUILTIN_COMMISSARY,static_aabbs:[]},'patrol',undefined,true,'fixed-map');
  const id = f.addRobot('mecanum','wheel-test',{position:[7.35,8.7,0],yaw:Math.PI/2});
  for (const r of [...f.robots]) if (r.id !== id) f.removeRobot(r.id);
  f.setTaskPath(id,[[7.35,11,0]],'cross the patch');
  f.toggleHazard('wet_floor',true);
  const sensor = new SpeedOdometry();
  sensor.update(f.snapshot().robots[0]!,undefined,0);
  let error = 0;
  for (let i = 0; i < 24; i++) {
    const p = f.step(1/32,{source:'idle',frame_seq:0,speed_mps:0,accel_mps2:0,steering_rad:0,collision_risk:0,latency_ms:0});
    const r = p.robots[0]!;
    expect(p.engine_backend).toBe('rust-wasm-delassus-frob-lie');
    sensor.update(r,undefined,p.sim_time_s);
    expect(sensor.speed).toBeCloseTo(r.velocity.speed_mps * (1 + .35*r.mechanics.contact.slip_ratio),8);
    error = Math.max(error,sensor.speed-r.velocity.speed_mps);
  }
  expect(error).toBeGreaterThan(.001);
});

test('recorded world G1 trace tracks a dry walk, and the same estimator is wrong when the foot slips', async () => {
  const pkg = new URL('../static/kitchen/world/',import.meta.url);
  const b = await import(new URL('frob_kitchen_world.js',pkg).href);
  b.initSync({module:new WebAssembly.Module(readFileSync(new URL('frob_kitchen_world_bg.wasm',pkg)))});
  const models = worldRobotModels();
  function walk(wet: boolean) {
    const world = new WorldFleet(b,models), trace = [];
    try {
      world.sync([{id:'g1',archetype:'g1',x:7.35,y:8.7,yaw:Math.PI/2}],
        wet ? [{id:'hazard-spill-material',min_m:[6.55,7.2,0],max_m:[8.15,10.2,0]}] : []);
      world.command('g1',.3,0,0);
      for (let i = 0; i < 160; i++) {
        world.step(1/32);
        const r = world.read('g1')!;
        if (r.fallen) break;
        trace.push({time: world.timeS!, feet:r.controller.feet, com:r.controller.com, yaw:r.yaw, truth:Math.hypot(r.vxBody,r.vyBody)});
      }
    } finally { world.dispose(); }
    // The sensor reports no speed (NaN) once no foot has borne weight for 0.125 s: a G1 dropping off its sliding
    // feet before the world flags it as fallen. Those ticks are counted apart; every estimate it gives is scored.
    const sensor = new SpeedOdometry(), errors: number[] = [];
    let unknown = 0;
    for (const [i,{time,feet,com,yaw,truth}] of trace.entries()) {
      const speed = sensor.stance({yaw,controller:{feet,com}},time,1);
      if (!i) continue;
      if (Number.isNaN(speed)) unknown++;
      else errors.push(Math.abs(truth-speed));
    }
    const result = {wet,samples:errors.length,unknown,mae:errors.reduce((a,v)=>a+v,0)/errors.length,peak:Math.max(...errors)};
    console.log('G1 stance speed errors [m/s]',result);
    return result;
  }
  const dry = walk(false), wet = walk(true);
  expect([dry.samples, dry.unknown]).toEqual([159, 0]);
  expect(dry.mae).toBeLessThan(.03);
  expect(wet.samples).toBeGreaterThan(15);
  expect(wet.peak).toBeGreaterThan(dry.peak + .1);
},30000);

test('holonomic lateral encoders are opt-in outside mecanum', async () => {
  await initKitchenWasm();
  for (const enabled of [false, true]) {
    const f = new CommissaryFleetController({...BUILTIN_COMMISSARY,static_aabbs:[]},'patrol',undefined,true,'fixed-map',undefined,enabled);
    const id = f.addRobot('omni-3','sideways',{position:[7.35,8.7,0],yaw:0});
    for (const r of [...f.robots]) if (r.id !== id) f.removeRobot(r.id);
    f.setTaskPath(id,[[7.35,11,0]],'lateral travel');
    const sensor = new SpeedOdometry();
    sensor.update(f.snapshot().robots[0]!,undefined,0);
    const p = f.step(1/32,{source:'idle',frame_seq:0,speed_mps:0,accel_mps2:0,steering_rad:0,collision_risk:0,latency_ms:0});
    const r = p.robots[0]!;
    if (!enabled) expect(r.joints.mecanum_side_rad).toBeUndefined();
    else {
      sensor.update(r,undefined,p.sim_time_s);
      expect(Math.abs(r.joints.mecanum_side_rad!)).toBeGreaterThan(0);
      expect(sensor.speed).toBeCloseTo(r.velocity.speed_mps * (1 + .35*r.mechanics.contact.slip_ratio),8);
    }
  }
});

test('noise is opt-in and reproducible per run, robot and tick', () => {
  expect(speedSettings(new URLSearchParams())).toEqual({source:'ground-truth',sigma:0,bias:0});
  expect(speedSettings(new URLSearchParams('speed_source=odometry&speed_noise_std_mps=.1'))).toEqual({source:'odometry',sigma:.1,bias:0});
  for (const q of ['speed_source=unknown','speed_source=odometry&speed_noise_std_mps=-1','speed_noise_std_mps=',
    'speed_noise_std_mps=1.5','speed_bias=-0.6','speed_bias=x','speed_bias=']) {
    expect(() => speedSettings(new URLSearchParams(q))).toThrow();
  }
  expect(noisySpeed(1,0,1,2,'a')).toBe(1);
  const sample = noisySpeed(1,.1,1,2,'a');
  expect(sample).toBe(noisySpeed(1,.1,1,2,'a'));
  expect(new Set([sample,noisySpeed(1,.1,1,2,'b'),noisySpeed(1,.1,2,2,'a'),noisySpeed(1,.1,1,3,'a')]).size).toBe(4);
});

test('the paired-study sweep reads ground truth with seeded noise and bias, and off is the speed itself', () => {
  // The sweep's ground-truth factor levels (frob-kitchen-closed-loop-speed-appearance-sweeps-m3m5u).
  expect(speedSettings(new URLSearchParams('speed_noise_std_mps=0.05&speed_bias=-0.1')))
    .toEqual({source:'ground-truth',sigma:.05,bias:-.1});
  for (const speed of [0, .123456789, 1.7]) expect(noisySpeed(speed,0,9,40,'optimus-01',0)).toBe(speed);
  // Bias alone scales exactly; it never reads a negative speed.
  expect(noisySpeed(.8,0,9,40,'optimus-01',.1)).toBe(.8 * 1.1);
  expect(noisySpeed(.8,0,9,40,'optimus-01',-.1)).toBe(.8 * .9);
  // Noise on a biased reading: the same standard normal draw as unbiased noise, added to the biased speed.
  const z = (noisySpeed(5,.1,9,40,'optimus-01') - 5) / .1;
  expect(noisySpeed(5,.1,9,40,'optimus-01',.1)).toBeCloseTo(5.5 + .1 * z, 12);
  // Over many ticks the readout is unbiased at bias 0 with the declared spread (seeded, so exact on every run).
  const draws = Array.from({length: 4000}, (_, tick) => noisySpeed(2,.05,9,tick,'optimus-01') - 2);
  const mean = draws.reduce((a, b) => a + b) / draws.length;
  const sd = Math.sqrt(draws.reduce((a, b) => a + (b - mean) ** 2, 0) / (draws.length - 1));
  expect(Math.abs(mean)).toBeLessThan(.003);
  expect(Math.abs(sd - .05)).toBeLessThan(.003);
  expect(noisySpeed(.01,.1,9,40,'optimus-01')).toBeGreaterThanOrEqual(0);
});
