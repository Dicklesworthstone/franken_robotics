import assert from 'node:assert/strict';
import {createRequire} from 'node:module';
import {test} from 'node:test';
import {pathToFileURL} from 'node:url';
import {clipBlake3} from '../../web/static/kitchen/badas_webgpu_worker.mjs';
import {compareExecution,makePair} from './capture_hazard_twins.mjs';

// Deterministic schema inputs for checking the comparison math. The live browser exercises the model.
const robot_id = 'optimus-01', generation = 1, options = {seed:3,toggle:16};
const rgb = [0,1].map(value => Buffer.alloc(256*256*3,value).toString('base64'));
const web = createRequire(new URL('../../web/package.json',import.meta.url));
const {blake3} = await import(pathToFileURL(web.resolve('@noble/hashes/blake3.js')).href);
const digest = [false,true].map(seen => clipBlake3(Array.from({length:16},(_,i) =>
  ({rgb:Buffer.from(rgb[Number(seen && i > 4)],'base64')})),blake3));
function trace(key) {
  const seen = key === 'speedrack_aisle', accepted = digest[Number(seen)];
  const frames = Array.from({length:24},(_,i) => {
    const switched = key && i*4 > options.toggle;
    return {robot_id,generation,exposure_tick:i*4,capture_time_s:i/8, width:256,height:256,
      rgb_base64:rgb[Number(Boolean(seen && switched))],sensor_speed_mps:0,x_m:0,y_m:0,yaw_rad:0,
      shield_active:false,bumper_force_n:0,clearance_m:1,applied_frame_seq:i < 16 ? 0 : 16,
      source:{generation,physics:'rust-wasm-delassus-frob-lie',camera_mode:'webgpu',camera_model:i<16?null:'badas3-webgpu',
        patrol_world:{seed:options.seed,family_sha256:'7'.repeat(64),rackCenterM:[7,8],door:'walkin_door',
          active_hazards:switched?[key]:[]}}};
  });
  const readings = Array.from({length:92},(_,i) => ({
    robot_id,generation,tick:i+1,build:1,world_clock:'rounded-4ms',t:.5+Math.round((i+1)*250/32)/250,
    x:0,y:0,yaw:0,vx:0,vy:0,wz:0,clearance_m:1,ttc_s:null,contact_n:0,contact_with:null,
  }));
  const path = Array.from({length:64},() => seen ? [3,4] : [0,0]);
  const prediction = {model_source:'badas3-webgpu',speed_source:'sensor',window_first_seq:1,window_first_exposure_tick:0,
    frame_seq:16,exposure_tick:60,capture_time_s:1.875,speed_mps:0,clip_blake3:accepted,
    collision_risk:seen ? .75 : .25,trajectory_best_mode:seen ? 1 : 0,trajectory_xy:[path,path]};
  const geometry = {door:{hazard:'walkin_door',angleRad:key === 'walkin_door' ? 1.9 : 0},
    wet:{visible:false},rack:{visible:seen,centerM:[7,8]}};
  return {frames,readings,geometry,accepted,reply:{robot_id,generation,prediction},lockstep:true,checkpoint:'2'.repeat(64)};
}

test('paired camera windows preserve the prefix and score intervening contacts, TTC and selected paths', () => {
  const clean = trace(), hazard = trace('speedrack_aisle');
  clean.readings[20].ttc_s = .8;
  Object.assign(hazard.readings[20],{clearance_m:-.25,ttc_s:0,contact_n:20,contact_with:'static'});
  Object.assign(clean.readings[18],{contact_n:500,contact_with:'self'});
  const {records,report} = makePair(clean,hazard,options,'speedrack_aisle');
  assert.equal(report.first_divergence_tick,20);
  assert.equal(report.hazard_arm.first_collision_tick,21);
  assert.deepEqual(report.delta,{min_ttc_s:-.8,min_clearance_m:-1.25,collision:1,risk:.5,
    trajectory_mean_m:5,trajectory_final_m:5});
  assert.deepEqual(records.map(r => r.counterfactual.arm),['clean','hazard']);
  for (const r of records) {
    assert.equal(r.pair_id,report.pair_id);
    assert.equal(r.schema,'frankenrobotics.kitchen.eye-trajectory.v1');
    assert.equal(r.input.frames.length,16);
    assert.equal(r.label.future.length,8);
    assert.equal(r.counterfactual.effect,'physical');
    assert.deepEqual(r.counterfactual.delta_xy_m[63],[3,4]);
    assert(!('readings' in r.input));
  }
  console.log('test switch',report.toggle_after_tick,'first RGB divergence',report.first_divergence_tick);
});

test('the pair records which module handled moving contacts and refuses mixed evidence', () => {
  const clean = trace(), hazard = trace('speedrack_aisle');
  clean.movingBoxSupport = false;
  hazard.movingBoxSupport = true;
  assert.throws(() => makePair(clean,hazard,options,'speedrack_aisle'), /Different native/);
  for (const support of [false,true]) {
    clean.movingBoxSupport = hazard.movingBoxSupport = support;
    const {records:[a,b]} = makePair(clean,hazard,options,'speedrack_aisle');
    assert.match(compareExecution(a,b).safety_scope,support ? /same moving CAD/ : /Legacy native/);
    b.counterfactual.safety_scope = 'unknown';
    assert.throws(() => compareExecution(a,b), /Different fixture/);
  }
});

test('the actual native world distinguishes pairs and replay checks both arms against that identity', () => {
  const clean = trace(), hazard = trace('speedrack_aisle');
  const pair = () => makePair(clean,hazard,options,'speedrack_aisle');
  const old = pair();
  assert.equal(compareExecution(...old.records).world_sha256,null);
  clean.world_sha256 = 'a'.repeat(64);
  hazard.world_sha256 = 'b'.repeat(64);
  assert.throws(pair,/Different native world binaries/);
  hazard.world_sha256 = clean.world_sha256;
  assert.throws(pair,/Missing world fixture/);
  clean.movingBoxSupport = hazard.movingBoxSupport = false;
  const fixed = pair();
  assert.notEqual(fixed.report.pair_id,old.report.pair_id);
  clean.world_sha256 = hazard.world_sha256 = 'b'.repeat(64);
  assert.notEqual(fixed.report.pair_id,pair().report.pair_id);
  clean.movingBoxSupport = hazard.movingBoxSupport = true;
  const {records} = pair();
  const result = compareExecution(...records);
  assert.equal(result.world_sha256,clean.world_sha256);
  assert.equal(result.moving_box_support,true);
  for (const corrupt of [
    ([a]) => a.counterfactual.world_sha256 = 'a'.repeat(64),
    ([,b]) => b.counterfactual.moving_box_support = false,
    rows => rows.forEach(r => r.counterfactual.safety_scope = fixed.records[0].counterfactual.safety_scope),
  ]) {
    const copy = structuredClone(records);
    corrupt(copy);
    assert.throws(() => compareExecution(...copy),String(corrupt));
  }
});

test('a physically enabled but unseen door is retained, missing TTC stays null', () => {
  const clean = trace(), hazard = trace('walkin_door');
  clean.readings[68].ttc_s = .4;
  const {report} = makePair(clean,hazard,options,'door');
  assert.equal(report.first_divergence_tick,null);
  assert.equal(report.hazard,'walkin_door');
  assert.equal(report.delta.risk,0);
  assert.equal(report.delta.min_ttc_s,null);
  assert.equal(report.delta.trajectory_mean_m,0);
  hazard.geometry.door.angleRad = 0;
  assert.throws(() => makePair(clean,hazard,options,'door'),/Fitted door/);
});

test('a contact between outer readings counts in a peak-capable world', () => {
  const clean = trace(), hazard = trace('speedrack_aisle');
  for (const arm of [clean,hazard]) for (const r of arm.readings) r.contact_peak_n = 0;
  Object.assign(hazard.readings[72],{contact_peak_n:21,contact_with:'static'});
  const {report,records} = makePair(clean,hazard,options,'speedrack_aisle');
  assert.equal(report.hazard_arm.first_collision_tick,73);
  assert.equal(report.delta.collision,1);
  const scores = compareExecution(...records);
  assert.equal(scores.before_prediction.hazard.collision,false);
  assert.equal(scores.before_prediction.seconds,1.375);
  assert.equal(scores.after_prediction.hazard.first_collision_tick,73);
  assert.equal(scores.after_prediction.seconds,1);
  assert.equal(scores.bumper,'peak across substeps');
});

test('replay verifies the actual worker clip, the labels and both copies of the differences', () => {
  const {records} = makePair(trace(),trace('speedrack_aisle'),options,'speedrack_aisle');
  for (const corrupt of [
    ([,b]) => b.counterfactual.readings[21].clearance_m = -.01,
    ([,b]) => b.label.future[0].forward_m += 1,
    rows => rows.forEach(r => r.counterfactual.delta.risk = 99),
    rows => rows.forEach(r => r.counterfactual.clean.clip_blake3 = 'f'.repeat(64)),
    ([a]) => a.counterfactual.selected_xy_m[0][1] += .3,
    ([,b]) => b.input.frames[0].sensor_speed_mps = .2,
  ]) {
    const [a,b] = structuredClone(records);
    corrupt([a,b]);
    assert.throws(() => compareExecution(a,b),String(corrupt));
  }
});

test('a matching footprint overlap survives capture and replay without inventing a bumper hit', () => {
  const hazard = trace('speedrack_aisle');
  hazard.frames.at(-1).clearance_m = -.03;
  Object.assign(hazard.readings.at(-1),{clearance_m:-.03,ttc_s:0});
  const {records} = makePair(trace(),hazard,options,'speedrack_aisle');
  const result = compareExecution(...records);
  assert.equal(records[1].label.future.at(-1).sampled_safety.clearance_m,-.03);
  assert.deepEqual(result.camera_clearance.hazard,{samples:9,mismatch_ticks:[],max_error_m:0});
  assert.equal(result.after_prediction.hazard.min_clearance_m,-.03);
  assert.equal(result.after_prediction.hazard.collision,false);
});

test('replay locates stale origin and future clearances without rewriting archived observations', () => {
  const {records:[a,b]} = makePair(trace(),trace('speedrack_aisle'),options,'speedrack_aisle');
  a.label.origin.sampled_safety.clearance_m = .75;
  b.label.future[0].sampled_safety.clearance_m = .5;
  b.label.future[7].sampled_safety.clearance_m = -.25;
  const result = compareExecution(a,b);
  assert.deepEqual(result.camera_clearance.clean,{samples:9,mismatch_ticks:[60],max_error_m:.25});
  assert.deepEqual(result.camera_clearance.hazard,{samples:9,mismatch_ticks:[64,92],max_error_m:1.25});
  assert.equal(b.label.future[7].sampled_safety.clearance_m,-.25);
  assert.equal(result.after_prediction.hazard.min_clearance_m,1);
  b.label.future[0].sampled_safety.clearance_m = null;
  assert.throws(() => compareExecution(a,b), /Invalid camera clearance/);
});

test('model inputs, command uptake and actual movement can differ independently', () => {
  const hazard = trace('speedrack_aisle');
  hazard.frames.at(-1).x_m = .031;
  hazard.readings.at(-1).x = .031;
  hazard.frames[17].applied_frame_seq = 0;
  const {records:[a,b]} = makePair(trace(),hazard,options,'speedrack_aisle');
  const result = compareExecution(a,b);
  assert(result.changed_input_rgb && result.same_motion_through_input && result.same_sensor_speeds);
  assert.deepEqual(result.model_samples,[8,7]);
  assert.equal(result.executed_offset_1s_m,.031);
  assert.throws(() => compareExecution(b,a));
  b.input.frames[2].rgb_base64 = rgb[1];
  assert.throws(() => compareExecution(a,b),/Corrupt recorded input/);
});

test('one changed pixel rejects the pair and identifies the two pre-intervention captures', () => {
  const clean = trace(), hazard = trace('walkin_door');
  const before = Buffer.from(hazard.frames[0].rgb_base64,'base64');
  before[30] = 2;
  before[32] = 3;
  hazard.frames[0].rgb_base64 = before.toString('base64');
  assert.throws(() => makePair(clean,hazard,options,'door'),
    /tick 0, 1 changed pixel, peak channel delta 3, clean [a-f0-9]{64}, walkin_door [a-f0-9]{64}/);
});

test('reject changed prefixes, wrong treatment, rebuilds, stale inference and missing observations', () => {
  for (const corrupt of [
    a => a.frames[4].rgb_base64 = rgb[1],
    a => a.frames[4].sensor_speed_mps = .1,
    a => a.readings[15].yaw = .01,
    a => a.frames[5].clearance_m = -.2,
    a => a.readings[91].clearance_m = .75,
    a => a.frames[5].source.patrol_world.active_hazards = [],
    a => a.frames[23].generation++,
    a => a.readings[16].build++,
    a => a.readings[17].t += .004,
    a => a.readings.pop(),
    a => a.reply.prediction.frame_seq++,
    a => a.reply.prediction.speed_source = 'head',
    a => a.reply.prediction.trajectory_xy[1][2][1] = Infinity,
    a => a.accepted = 'f'.repeat(64),
    a => a.accepted = a.reply.prediction.clip_blake3 = 'f'.repeat(64),
    a => a.geometry.rack.visible = false,
    a => a.lockstep = false,
  ]) {
    const bad = trace('speedrack_aisle');
    corrupt(bad);
    assert.throws(() => makePair(trace(),bad,options,'speedrack_aisle'),String(corrupt));
  }
});

test('a posed-solids label is compared with the camera through its disc clearance', () => {
  const posed = arm => {
    for (const r of arm.readings) Object.assign(r,{body_model:'posed-solids',disc_clearance_m:r.clearance_m,disc_ttc_s:r.ttc_s,clearance_m:.4});
    return arm;
  };
  const {report,records} = makePair(posed(trace()),posed(trace('speedrack_aisle')),options,'speedrack_aisle');
  assert.equal(report.delta.min_clearance_m,0);
  assert.equal(records[1].counterfactual.readings[20].clearance_m,.4);
  const wrong = posed(trace('speedrack_aisle'));
  wrong.readings[91].disc_clearance_m = .75;
  assert.throws(() => makePair(posed(trace()),wrong,options,'speedrack_aisle'),/Eye and body clearance disagree at tick 92/);
  const mixed = posed(trace('speedrack_aisle'));
  mixed.readings[50].body_model = 'catalog-disc';
  assert.throws(() => makePair(posed(trace()),mixed,options,'speedrack_aisle'),/body model changed/);
});
