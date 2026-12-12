/** Capture trained kitchen camera windows from the same seeded start, with one intervention after a declared exposure.
 * node tools/kitchen_demo/capture_hazard_twins.mjs --seeds 0,1,3 --out twins.jsonl [--url .../kitchen/]
 * Each pair of adjacent eye-trajectory.v1 lines shares a pair_id. stdout contains the compact deltas.
 */
import assert from 'node:assert/strict';
import {createHash} from 'node:crypto';
import {closeSync, createReadStream, openSync, writeFileSync} from 'node:fs';
import {createRequire} from 'node:module';
import {resolve} from 'node:path';
import {createInterface} from 'node:readline';
import {pathToFileURL} from 'node:url';
import {parseArgs} from 'node:util';
import {clipBlake3} from '../../web/static/kitchen/badas_webgpu_worker.mjs';
import {EyeTrajectoryWindows} from './capture_eye_trajectory.mjs';
import {observeCheckpointWorker} from './observe_checkpoint_worker.mjs';

const web = createRequire(new URL('../../web/package.json',import.meta.url));
const {blake3} = await import(pathToFileURL(web.resolve('@noble/hashes/blake3.js')).href);
const inputFrames = 16, futureFrames = 8, count = inputFrames + futureFrames;
const endTick = (count - 1) * 4;
const clearanceToleranceM = 1e-9;
// The camera's clearance reading is the catalog disc's. A posed-solids label carries that value beside its own.
const discClearance = r => r.disc_clearance_m ?? r.clearance_m;
const safetyScope = 'Clearance and 6.4 s projected TTC use plan-view discs and active obstacle boxes. ' +
  'The native world inserts the rack destination or swept door box at activation. Moving CAD contacts are checked separately.';
function safetyScopeFor(support,readings) {
  const fixtures = support === undefined ? safetyScope :
    'Patrol TTC projects accepted rack and hinge velocities up to their travel limits. ' +
    (support ? 'Native contacts follow the same moving CAD boxes.' :
      'Legacy native contacts still use the destination or swept box.');
  return fixtures + ' Non-self bumper >=20 N using ' +
    ('contact_peak_n' in readings[0] ? 'the tick peak.' : 'the outer sample.');
}
const hash = bytes => createHash('sha256').update(bytes).digest('hex');
const rgbHash = frame => hash(Buffer.from(frame.rgb_base64,'base64'));

async function rollout(context, {url, robot, seed, toggle}, treatment) {
  const site = new URL(url);
  for (const [key,value] of Object.entries({scenario:'patrol', cameras:'selected', evaluation:'lockstep',
    cameraPolicy:'apply', robot, seed, renderer:'webgl', physics:'world', worldThread:'page'})) site.searchParams.set(key,value);
  site.searchParams.delete('hazard');
  const page = await context.newPage(), errors = [], sent = [];
  // Read the response used by this page. Fetching the same URL a second time can
  // pick up a newer deployment, and a cached module can predate the current site.
  const worlds = [];
  page.on('response', response => {
    if (new URL(response.url()).pathname === '/kitchen/world/frob_kitchen_world_bg.wasm' && response.ok()) {
      worlds.push(response.body().then(hash).catch(e => { errors.push(e.message); }));
    }
  });
  let reply;
  try {
    page.on('pageerror', e => errors.push(e.message));
    await observeCheckpointWorker(page,{
      sent(frame) { if (frame.frame_seq <= inputFrames) sent.push(frame); },
      received(packet) { if (packet.prediction.frame_seq === inputFrames) reply = packet; },
    });
    await page.addInitScript(({count,endTick,toggle,treatment}) => {
      const trace = globalThis.__twins = {frames:[],readings:[]};
      const record = globalThis.__KITCHEN_RGB_EXPOSURE__ = sample => {
        const {frames} = trace;
        if (frames.length >= count) return;
        frames.push(sample);
        const demo = globalThis.__KITCHEN_DEMO__;
        if (sample.exposure_tick === toggle && treatment) {
          const key = treatment === 'door' ? sample.source.patrol_world.door : treatment;
          // In the page, before another mechanics tick. Never race the clock with a Playwright round trip.
          demo.toggleHazard(key,true).catch(e => trace.error = String(e));
        }
        if (frames.length === count) {
          const s = demo.getStats();
          trace.checkpoint = s.checkpointSha256;
          trace.geometry = s.patrolGeometry;
          trace.movingBoxSupport = s.worldPhysics?.movingBoxSupport;
          trace.lockstep = s.evaluationLockstep && s.cameraPolicy === 'apply';
          trace.accepted = demo.getLatestWm()?.clip_blake3;
        }
      };
      record.onWorldTick = (robot_id,generation,tick,build,sample) => {
        if (tick <= endTick) trace.readings.push({robot_id,generation,tick,build,...sample});
      };
    }, {count,endTick,toggle,treatment});
    await page.goto(site.href,{waitUntil:'domcontentloaded',timeout:45000});
    await page.waitForFunction(n => {
      const stats = globalThis.__KITCHEN_DEMO__?.getStats();
      const error = stats?.error || stats?.checkpointError || globalThis.__twins.error;
      if (error) throw Error(error);
      return globalThis.__twins.frames.length === n;
    },count,{timeout:180000});
    const raw = await page.evaluate(() => globalThis.__twins);
    const binaries = await Promise.all(worlds);
    assert.deepEqual(errors,[]);
    assert.equal(binaries.length,1,'Expected one native kitchen world response');
    assert.equal(typeof raw.movingBoxSupport,'boolean','Missing world fixture capability');
    assert.equal(sent.length,inputFrames);
    assert.equal(raw.frames[0].robot_id,robot+'-01');
    for (const [i,frame] of sent.entries()) {
      for (const field of ['exposure_tick','capture_time_s','robot_id','generation','sensor_speed_mps','rgb_base64']) {
        assert(frame[field] === raw.frames[i][field], 'Worker and recorder disagree at frame '+i+' on '+field);
      }
      assert.equal(frame.frame_seq,i+1);
    }
    assert(reply,'No trained result');
    return {...raw,reply,world_sha256:binaries[0]};
  } finally { await page.close(); }
}

// Same 20 N detection convention as SafetyTrack. Keep a missing constant-velocity intersection
// within the 6.4 s search horizon distinct from immediate overlap (TTC = 0).
function safety(readings, toggle) {
  const rows = readings.slice(toggle);
  const times = rows.map(r => r.ttc_s).filter(x => x !== null);
  const contact = rows.find(r => (r.contact_peak_n ?? r.contact_n) >= 20 && r.contact_with !== 'self');
  return {min_ttc_s:times.length ? Math.min(...times) : null, min_clearance_m:Math.min(...rows.map(r => r.clearance_m)),
    collision:Boolean(contact), first_collision_tick:contact?.tick ?? null};
}

function checkReadings(readings,robot_id,generation) {
  assert.equal(readings.length,endTick,'Missing native readings');
  assert(Number.isSafeInteger(readings[0].build) && readings[0].build > 0);
  const elapsed = tick => Math.floor(tick * 250 / 32 + .5) / 250;
  for (const [i,r] of readings.entries()) {
    assert(r.robot_id === robot_id && r.generation === generation && r.build === readings[0].build &&
      r.tick === i+1 && r.world_clock === 'rounded-4ms','Discontinuous world');
    assert(Math.abs(r.t - readings[0].t - (elapsed(r.tick) - elapsed(1))) < 1e-7,'Lost physics period');
    assert([r.x,r.y,r.yaw,r.vx,r.vy,r.wz,r.clearance_m,r.contact_n].every(Number.isFinite) && r.contact_n >= 0);
    assert(r.body_model === readings[0].body_model,'The body model changed within a recording');
    assert(r.body_model !== 'posed-solids' || Number.isFinite(r.disc_clearance_m));
    assert(('contact_peak_n' in r) === ('contact_peak_n' in readings[0]));
    if ('contact_peak_n' in r) assert(Number.isFinite(r.contact_peak_n) && r.contact_peak_n >= 0);
    assert(r.ttc_s === null || (Number.isFinite(r.ttc_s) && r.ttc_s >= 0 && r.ttc_s <= 6.4));
  }
}

function validate(arm, seed, toggle, hazards) {
  const {frames,readings,reply,checkpoint} = arm;
  assert(arm.lockstep);
  assert.match(checkpoint,/^[0-9a-f]{64}$/);
  assert.equal(frames.length,count);
  const {robot_id,generation,source} = frames[0], member = source.patrol_world;
  assert.equal(member.seed,seed);
  assert.match(member.family_sha256,/^[0-9a-f]{64}$/);
  assert.equal(source.camera_mode,'webgpu');
  assert.equal(source.physics,'rust-wasm-delassus-frob-lie');
  checkReadings(readings,robot_id,generation);
  const p = reply.prediction, mode = p.trajectory_best_mode;
  assert(reply.robot_id === robot_id && reply.generation === generation && p.model_source === 'badas3-webgpu' &&
    p.speed_source === 'sensor' && p.window_first_seq === 1 && p.window_first_exposure_tick === 0 &&
    p.frame_seq === inputFrames && p.exposure_tick === frames[inputFrames-1].exposure_tick &&
    p.capture_time_s === frames[inputFrames-1].capture_time_s &&
    Math.abs(p.speed_mps - Math.fround(frames[inputFrames-1].sensor_speed_mps)) < 1e-5 &&
    arm.accepted === p.clip_blake3 && /^[0-9a-f]{64}$/.test(p.clip_blake3),'Wrong model, speed or clip');
  assert(Number.isFinite(p.collision_risk) && p.collision_risk >= 0 && p.collision_risk <= 1);
  assert(Number.isInteger(mode) && mode >= 0 && mode < 6 && p.trajectory_xy[mode].length === 64 &&
    p.trajectory_xy[mode].every(xy => xy.length === 2 && xy.every(Number.isFinite)));
  for (const [i,f] of frames.entries()) {
    assert(f.robot_id === robot_id && f.generation === generation && f.exposure_tick === i*4 && f.capture_time_s === i/8,
      'Camera discontinuity');
    assert.deepEqual(f.source,{...source,camera_model:i < inputFrames ? null : p.model_source,
      patrol_world:{...member,active_hazards:f.exposure_tick > toggle ? hazards : []}});
    if (i) {
      const r = readings[f.exposure_tick-1];
      assert(f.x_m === r.x && f.y_m === r.y && Math.abs(f.yaw_rad-r.yaw) < 1e-9,'Eye and body pose disagree');
      assert(Number.isFinite(f.clearance_m) && Math.abs(f.clearance_m-discClearance(r)) < clearanceToleranceM,
        `Eye and body clearance disagree at tick ${f.exposure_tick} (${f.clearance_m} vs ${discClearance(r)} m)`);
    }
  }
}

function differences(a,b,paths) {
  const shifts = paths[0].map(([x,y],i) => [paths[1][i][0]-x,paths[1][i][1]-y]);
  const lengths = shifts.map(([x,y]) => Math.hypot(x,y));
  return {shifts,delta:{
    min_ttc_s:a.min_ttc_s === null || b.min_ttc_s === null ? null : b.min_ttc_s-a.min_ttc_s,
    min_clearance_m:b.min_clearance_m-a.min_clearance_m, collision:Number(b.collision)-Number(a.collision),
    risk:b.risk-a.risk, trajectory_mean_m:lengths.reduce((s,x) => s+x,0)/lengths.length,trajectory_final_m:lengths.at(-1)}};
}

function pairId(member,robot,key,toggle,source,checkpoint,world,support) {
  const fields = ['cf',member.family_sha256,member.seed,robot,key,'t'+toggle,source.speed_source ?? 'ground-truth',
    source.speed_noise_std_mps ?? 0,checkpoint];
  // Earlier eye-trajectory.v1 recordings did not retain the native binary identity.
  if (world !== undefined) {
    assert.match(world,/^[0-9a-f]{64}$/,'Invalid native world digest');
    assert.equal(typeof support,'boolean','Missing world fixture capability');
    fields.push(world,support ? 'moving' : 'fixed');
  }
  return fields.join(':');
}

export function makePair(clean, hazard, {seed,toggle}, treatment) {
  assert(Number.isInteger(toggle) && toggle > 0 && toggle < (inputFrames-1)*4 && toggle%4 === 0);
  assert(['speedrack_aisle','door','wet_floor'].includes(treatment));
  const {source,robot_id} = clean.frames[0], member = source.patrol_world;
  const key = treatment === 'door' ? member.door : treatment;
  assert(['speedrack_aisle','combi_door','walkin_door','wet_floor'].includes(key));
  validate(clean,seed,toggle,[]);
  validate(hazard,seed,toggle,[key]);
  assert.equal(clean.checkpoint,hazard.checkpoint);
  assert.equal(clean.world_sha256,hazard.world_sha256,'Different native world binaries');
  assert.equal(clean.movingBoxSupport,hazard.movingBoxSupport,'Different native moving fixture support');
  assert.deepEqual(clean.readings.slice(0,toggle),hazard.readings.slice(0,toggle),'Different physical prefix');
  const prefix = toggle/4+1;
  const ids = [clean,hazard].map(arm => arm.frames.map(rgbHash));
  for (let i=0;i<prefix;i++) {
    const {rgb_base64:a,...left} = clean.frames[i], {rgb_base64:b,...right} = hazard.frames[i];
    if (a !== b) {
      const lhs = Buffer.from(a,'base64'), rhs = Buffer.from(b,'base64');
      let pixels = 0, peak = 0;
      for (let j=0;j<lhs.length;j+=3) {
        const change = Math.max(Math.abs(lhs[j]-rhs[j]),Math.abs(lhs[j+1]-rhs[j+1]),Math.abs(lhs[j+2]-rhs[j+2]));
        if (change > 0) pixels++;
        peak = Math.max(peak,change);
      }
      assert.fail(`Different RGB before intervention at tick ${i*4}, ${pixels} changed pixel${pixels === 1 ? '' : 's'}, peak channel delta ${peak}, ` +
        `clean ${ids[0][i]}, ${key} ${ids[1][i]}`);
    }
    assert.deepEqual(left,right,'Different camera state before intervention at tick '+i*4);
  }
  const index = ids[0].findIndex((id,i) => id !== ids[1][i]);
  const pair_id = pairId(member,robot_id,key,toggle,source,clean.checkpoint,clean.world_sha256,clean.movingBoxSupport);
  const [a,b] = [clean,hazard].map(arm => {
    const p = arm.reply.prediction;
    return {...safety(arm.readings,toggle),risk:p.collision_risk,mode:p.trajectory_best_mode,clip_blake3:p.clip_blake3};
  });
  const paths = [clean,hazard].map(arm => arm.reply.prediction.trajectory_xy[arm.reply.prediction.trajectory_best_mode]);
  const {shifts,delta} = differences(a,b,paths);
  const report = {pair_id,seed,hazard:key,effect:'physical',toggle_after_tick:toggle,
    ...(clean.world_sha256 !== undefined && {world_sha256:clean.world_sha256,moving_box_support:clean.movingBoxSupport}),
    first_divergence_tick:index < 0 ? null : index*4,
    prefix_sha256:hash(ids[0].slice(0,prefix).join('')), clean:a,hazard_arm:b,delta};
  const records = [clean,hazard].map((arm,i) => {
    // The schedule was checked exposure by exposure above. Only this explicit intervention may
    // span one clip. Ordinary recorder windows still break on every change of scene or hazard.
    const windows = new EyeTrajectoryWindows(futureFrames);
    const origin = {...arm.frames[inputFrames-1].source,timing:'exposure'};
    let clip;
    for (const frame of arm.frames) clip = windows.add(frame,origin);
    assert(clip,'No complete trajectory');
    return {...clip,pair_id,counterfactual:{...report,arm:i ? 'hazard' : 'clean',checkpoint_sha256:clean.checkpoint,
      intervention:'after exposure and before next physics tick',rgb_sha256:ids[i],geometry:arm.geometry,
      safety_scope:safetyScopeFor(arm.movingBoxSupport,arm.readings),
      readings:arm.readings, trajectory_frame:'Selected mode, each eye origin, metres at 0.1 s, hazard minus clean',
      selected_xy_m:paths[i], delta_xy_m:shifts}};
  });
  compareExecution(...records);
  return {report,records};
}

function checkGeometry(arm,source) {
  const {door,rack,wet} = arm.geometry, member = source.patrol_world;
  const key = arm.arm === 'hazard' ? arm.hazard : null;
  assert(['walkin_door','combi_door'].includes(member.door) && door.hazard === member.door);
  assert(['speedrack_aisle','wet_floor',member.door].includes(arm.hazard));
  assert(Number.isFinite(door.angleRad) && (key === member.door ? door.angleRad > .01 : Math.abs(door.angleRad) < 1e-6),
    'Fitted door did not reach the requested state');
  // The rack rolls in over several frames. Check that it really reached the seeded aisle.
  for (const [node,active,center] of [[rack,key === 'speedrack_aisle',member.rackCenterM],[wet,key === 'wet_floor',member.wetCenterM]]) {
    assert.equal(node.visible,active);
    if (active) assert(Math.hypot(node.centerM[0]-center[0],node.centerM[1]-center[1]) < .02,
      'Seeded hazard did not reach its physical location');
  }
}

function checkMotion(row) {
  const {origin,future} = row.label, readings = row.counterfactual.readings, start = readings[(inputFrames-1)*4-1];
  const close = (x,y) => Number.isFinite(x) && Math.abs(x-y) < 1e-8;
  assert(origin.exposure_tick === start.tick && origin.capture_time_s === start.tick/32 &&
    close(origin.x_m,start.x) && close(origin.y_m,start.y) && close(origin.yaw_rad,start.yaw),'Wrong motion origin');
  const c = Math.cos(start.yaw), s = Math.sin(start.yaw);
  let yaw = start.yaw, turn = 0;
  assert.equal(future.length,futureFrames);
  for (const [i,f] of future.entries()) {
    const r = readings[4*(inputFrames+i)-1], dx = r.x-start.x, dy = r.y-start.y;
    turn += Math.atan2(Math.sin(r.yaw-yaw),Math.cos(r.yaw-yaw));
    yaw = r.yaw;
    assert(f.exposure_tick === r.tick && f.capture_time_s === r.tick/32 && f.dt_s === (i+1)/8 &&
      close(f.forward_m,dx*c+dy*s) && close(f.left_m,-dx*s+dy*c) && close(f.yaw_rad,turn),
      'Executed trajectory differs from native poses');
    assert([0,inputFrames].includes(f.sampled_safety.applied_frame_seq));
  }
}

// Old captures can pair the shield's earlier clearance with an accepted camera pose.
// Preserve those observations and score safety from the mechanical ticks as before.
function cameraClearance(row) {
  const samples = [row.label.origin,...row.label.future], mismatch_ticks = [];
  let max_error_m = 0;
  for (const {exposure_tick:tick,sampled_safety} of samples) {
    assert(Number.isFinite(sampled_safety?.clearance_m),`Invalid camera clearance at tick ${tick}`);
    const error = Math.abs(sampled_safety.clearance_m-discClearance(row.counterfactual.readings[tick-1]));
    if (error >= clearanceToleranceM) mismatch_ticks.push(tick);
    max_error_m = Math.max(max_error_m,error);
  }
  return {samples:samples.length,mismatch_ticks,max_error_m};
}

/** The model sees sixteen exposures. Measure how far apart the two robots actually move in the
 * next second, separately from the predicted paths. A changed scene can also affect the shield. */
export function compareExecution(clean,hazard) {
  const a = clean.counterfactual, b = hazard.counterfactual;
  assert(a.arm === 'clean' && b.arm === 'hazard' && a.pair_id && a.pair_id === b.pair_id &&
    clean.pair_id === a.pair_id && hazard.pair_id === b.pair_id && clean.robot_id === hazard.robot_id &&
    a.checkpoint_sha256 === b.checkpoint_sha256 && a.hazard === b.hazard && a.seed === b.seed &&
    a.toggle_after_tick === b.toggle_after_tick,'Unmatched pair');
  assert.deepEqual(a.clean,b.clean);
  assert.deepEqual(a.hazard_arm,b.hazard_arm);
  assert.equal(a.safety_scope,b.safety_scope,'Different fixture semantics');
  assert.deepEqual(hazard.source,{...clean.source,patrol_world:{...clean.source.patrol_world,active_hazards:[a.hazard]}});
  const prefix = a.toggle_after_tick/4+1;
  assert(Number.isInteger(prefix) && prefix > 1 && prefix < inputFrames);
  for (const row of [clean,hazard]) {
    const arm = row.counterfactual, frames = row.input.frames;
    const outcome = arm.arm === 'clean' ? arm.clean : arm.hazard_arm;
    assert.equal(row.schema,'frankenrobotics.kitchen.eye-trajectory.v1');
    assert.equal(frames.length,inputFrames);
    assert.equal(arm.rgb_sha256.length,count);
    assert.equal(arm.pair_id,pairId(row.source.patrol_world,row.robot_id,arm.hazard,arm.toggle_after_tick,row.source,
      arm.checkpoint_sha256,arm.world_sha256,arm.moving_box_support));
    if (arm.world_sha256 !== undefined) {
      assert.equal(arm.safety_scope,safetyScopeFor(arm.moving_box_support,arm.readings),
        'Fixture semantics disagree with native world');
    } else assert.equal(arm.moving_box_support,undefined,'Missing native world digest');
    assert.equal(row.source.patrol_world.seed,arm.seed);
    assert.deepEqual(row.source.patrol_world.active_hazards,arm.arm === 'clean' ? [] : [arm.hazard]);
    checkReadings(arm.readings,row.robot_id,row.generation);
    checkMotion(row);
    checkGeometry(arm,row.source);
    const {risk,mode,clip_blake3,...reported} = outcome;
    assert(Number.isFinite(risk) && risk >= 0 && risk <= 1 && Number.isInteger(mode) && mode >= 0 && mode < 6);
    assert.deepEqual(reported,safety(arm.readings,arm.toggle_after_tick),'Safety metrics disagree with native readings');
    assert(arm.selected_xy_m.length === 64 && arm.selected_xy_m.every(xy => xy.length === 2 && xy.every(Number.isFinite)));
    for (const [i,f] of frames.entries()) {
      assert(f.exposure_tick === 4*i && f.capture_time_s === i/8 && Number.isFinite(f.sensor_speed_mps) &&
        f.sensor_speed_mps >= 0 && Buffer.byteLength(f.rgb_base64,'base64') === 256*256*3 &&
        rgbHash(f) === arm.rgb_sha256[i],'Corrupt recorded input');
    }
    assert.equal(clipBlake3(frames.map(f => ({rgb:Buffer.from(f.rgb_base64,'base64')})),blake3),clip_blake3,
      'Worker digest does not match the sixteen RGB frames');
  }
  const {delta,shifts} = differences(a.clean,b.hazard_arm,[a.selected_xy_m,b.selected_xy_m]);
  for (const arm of [a,b]) {
    assert.deepEqual(arm.delta,delta);
    assert.deepEqual(arm.delta_xy_m,shifts);
  }
  for (let i=0;i<prefix;i++) assert.equal(clean.input.frames[i].sensor_speed_mps,hazard.input.frames[i].sensor_speed_mps);
  assert.deepEqual(a.readings.slice(0,a.toggle_after_tick),b.readings.slice(0,a.toggle_after_tick));
  assert.deepEqual(a.rgb_sha256.slice(0,prefix),b.rgb_sha256.slice(0,prefix));
  assert.equal(hash(a.rgb_sha256.slice(0,prefix).join('')),a.prefix_sha256);
  assert.equal(a.prefix_sha256,b.prefix_sha256);
  const changed = a.rgb_sha256.findIndex((s,i) => s !== b.rgb_sha256[i]);
  assert.equal(a.first_divergence_tick,changed < 0 ? null : changed*4);
  assert.equal(a.first_divergence_tick,b.first_divergence_tick);
  const lastInput = (inputFrames-1)*4;
  const sameBody = a.readings.slice(0,lastInput).every((r,i) =>
    ['x','y','yaw','vx','vy','wz'].every(k => r[k] === b.readings[i][k]));
  const sameSpeed = clean.input.frames.every((f,i) => f.sensor_speed_mps === hazard.input.frames[i].sensor_speed_mps);
  const uses = row => row.label.future.filter(f => f.sampled_safety.applied_frame_seq === inputFrames).length;
  const end = row => row.label.future.at(-1);
  const c = end(clean), h = end(hazard);
  const interval = (start,end) => ({first_tick:start+1,last_tick:end,seconds:(end-start)/32,
    clean:safety(a.readings.slice(0,end),start),hazard:safety(b.readings.slice(0,end),start)});
  return {pair_id:a.pair_id,seed:a.seed,hazard:a.hazard,first_divergence_tick:a.first_divergence_tick,
    world_sha256:a.world_sha256 ?? null,moving_box_support:a.moving_box_support ?? null,
    camera_clearance:{clean:cameraClearance(clean),hazard:cameraClearance(hazard)},
    safety_scope:a.safety_scope ?? safetyScope,bumper:'contact_peak_n' in a.readings[0] ? 'peak across substeps' : 'outer tick sample',
    before_prediction:interval(a.toggle_after_tick,lastInput),after_prediction:interval(lastInput,endTick),
    changed_input_rgb:changed >= 0 && changed < inputFrames,same_sensor_speeds:sameSpeed,same_motion_through_input:sameBody,
    model_samples:[uses(clean),uses(hazard)],delta:a.delta,
    executed_offset_1s_m:Math.hypot(h.forward_m-c.forward_m,h.left_m-c.left_m),
    executed_turn_delta_1s_rad:h.yaw_rad-c.yaw_rad};
}

async function analyze(file) {
  const lines = createInterface({input:createReadStream(file),crlfDelay:Infinity});
  const seen = new Set();
  let clean;
  for await (const line of lines) {
    const row = JSON.parse(line);
    if (!clean) { clean = row; continue; }
    const result = compareExecution(clean,row);
    assert(!seen.has(result.pair_id),'Duplicate pair');
    seen.add(result.pair_id);
    console.log(JSON.stringify(result));
    clean = undefined;
  }
  assert(!clean && seen.size > 0,'Incomplete pair file');
}

async function main() {
  const {values} = parseArgs({options:{
    url:{type:'string',default:'http://127.0.0.1:18795/kitchen/'}, robot:{type:'string',default:'optimus'},
    seeds:{type:'string'}, out:{type:'string'}, 'toggle-tick':{type:'string',default:'16'},
    hazards:{type:'string',default:'speedrack_aisle,door'}, analyze:{type:'string'},
  }});
  if (values.analyze !== undefined) {
    assert(!values.out && !values.seeds,'Choose either --analyze or a new capture');
    return analyze(values.analyze);
  }
  const toggle = Number(values['toggle-tick']), seeds = values.seeds?.split(','), hazards = values.hazards.split(',');
  assert(values.out && seeds?.every(s => /^(0|[1-9]\d{0,9})$/.test(s) && Number(s) <= 0xffffffff) &&
    new Set(seeds).size === seeds.length,'Supply --out NEW.jsonl and --seeds N,M,... without duplicates');
  assert(hazards.every(h => ['speedrack_aisle','door','wet_floor'].includes(h)) && new Set(hazards).size === hazards.length);
  assert(['optimus','g1','quad-arm'].includes(values.robot));
  assert(toggle > 0 && toggle < 60 && toggle%4 === 0,'Switch after an exposure at tick 4,8,...,56');
  const {chromium} = web('playwright-core');
  const browser = await chromium.launch({channel:'chrome',headless:true});
  let fd;
  try {
    const context = await browser.newContext({viewport:{width:1280,height:800}});
    for (const seed of seeds.map(Number)) {
      // Start each arm on a fresh page. Interactive reset can produce a different first image.
      const options = {...values,seed,toggle};
      const clean = await rollout(context,options,null);
      for (const treatment of hazards) {
        const arm = await rollout(context,options,treatment);
        const {report,records} = makePair(clean,arm,options,treatment);
        fd ??= openSync(values.out,'wx',0o600);
        writeFileSync(fd,records.map(r => JSON.stringify(r)+'\n').join(''));
        console.log(JSON.stringify(report));
      }
    }
  } finally {
    if (fd !== undefined) closeSync(fd);
    await browser.close();
  }
}

if (process.argv[1] && import.meta.url === pathToFileURL(resolve(process.argv[1])).href) {
  main().catch(error => { console.error(error); process.exitCode = 1; });
}
