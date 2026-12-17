/** No arguments runs the default planner on all four bodies.
 * Archived comparison, once per body (ackermann, diff-drive, g1, optimus):
 * bun tools/kitchen_demo/steering_lane_study.ts FRAMES_DIR BODY
 * Uses the original support study's first and last seeds. No training. */
import {readFileSync} from 'node:fs';
import {join} from 'node:path';
import {ARCHETYPE_CATALOG} from '../../web/src/kitchen/frankensim_physics';
import {WORLD_SETTLE_S, WorldFleet} from '../../web/src/kitchen/world_fleet';
import {worldRobotModels} from '../../web/src/kitchen/world_models';
import {openPanel, writeAnalysis} from './steering_frames';
import {lane, lanePolicy, wrap, type Lane, type Pose} from './steering_lane';
import {breaker, centreline, digest, forward, reload, type Action, type Body, type Observation} from './steering_policy';
import {clipLength, ticks} from './steering_results';
import {controller, drive, heldOut, native, track} from './steering_study';
import {sample, transport, type Soles, type Walker} from './steering_support';
import {bindings, elapsed, extraStarts, setup, twist, verify, walk, type Trial} from './steering_walk';

const source = '5d0863cc4eddf1c367da16d0b5e25daa62ecd703d22e35668d18994a52052f89';
type Panel = ReturnType<typeof openPanel>;
type Platform = Body | Walker;
type Mode = 'default' | 'full' | 'no-position' | 'no-heading';
type Condition = 'dry' | 'wet' | 'load';
type Plant = Awaited<ReturnType<typeof native>>;
type World = Awaited<ReturnType<typeof bindings>>;
type Motion = Pose & {vxBody: number; vyBody: number; yawRate: number};
type Command = {vx: number; vy: number; omega: number};
const isWalker = (body: Platform): body is Walker => body === 'g1' || body === 'optimus';
const fixed = ([y]: Observation): Action => [Math.tanh(y),1,0];
const angles = [0, Math.PI/6, -1.1, Math.PI/2, Math.PI, -Math.PI+1e-6, .731];
const position = (x: number,y: number,yaw: number,revision: number): Lane => ({x,y,yaw,revision,units:'m,rad'});
const original = (body: Platform) => isWalker(body) ? position(10,12,0,1) : position(6.4,14,0,1);

function checkpoint(dir: string, panel: Panel, seed: number, steps: number) {
  function load(arm: 'tied'|'raw') {
    const p = panel.points.find(r => r.seed === seed && r.steps === steps && r.arm === arm);
    if (!p) throw new Error('missing checkpoint');
    const bytes = readFileSync(join(dir,[seed,arm,steps/clipLength].join('-')+'.safetensors'));
    return {id:p.model,bytes,w:reload(bytes,p.model),passes:p.passes};
  }
  return {seed,steps,tied:load('tied'),raw:load('raw')};
}
type Head = ReturnType<typeof checkpoint> | null;

function near(a: number, b: number, what: string) {
  if (!Number.isFinite(a) || !Number.isFinite(b) || Math.abs(a-b) > 1e-11) throw new Error('mismatched '+what);
}

// Independent scoring in the initial tangent frame. Use the circle centre
// or bisect the normal equation instead of replaying the planner's solver.
function reference(frame: Lane, p: Pose) {
  const {curve} = frame;
  if (!curve) return {...p,k:0};
  if (curve.kind === 'arc') {
    const k = curve.curvaturePerM, r = 1/k;
    const a = Math.atan2(p.x*Math.sign(k),(r-p.y)*Math.sign(k));
    return {x:a*r,y:r-Math.sign(k)*Math.hypot(p.x,r-p.y),yaw:wrap(p.yaw-a),k};
  }
  const w = 2*Math.PI/curve.wavelengthM, a = curve.amplitudeM;
  let lo = p.x-2, hi = p.x+2;
  for (let i=0;i<50;i++) {
    const u = (lo+hi)/2;
    if (u-p.x+(a*(1-Math.cos(w*u))-p.y)*a*w*Math.sin(w*u) < 0) lo = u;
    else hi = u;
  }
  const x = (lo+hi)/2, angle = Math.atan(a*w*Math.sin(w*x));
  return {x,y:(p.y-a*(1-Math.cos(w*x)))/Math.cos(angle),yaw:wrap(p.yaw-angle),
    k:a*w*w*Math.cos(w*x)*Math.cos(angle)**3};
}

function relative(frame: Lane, p: Pose): Pose {
  if (!frame.curve) return p;
  const {x,y,yaw} = reference(frame,p);
  return {x,y,yaw};
}

// Both mutants corrupt the feedback only. Launch, native state, scoring
// and the measured world-frame support axes always use the real frame.
function planner(frame: Lane, body: Platform, head: Head, mode: Mode) {
  const chassis = isWalker(body) ? 'ackermann' : body;
  const ctx = centreline(chassis), axis = original(body);
  const path = lane(frame);
  const actor = mode === 'default' ? lanePolicy(frame,body) : head && lanePolicy(frame,chassis,head.tied,head.raw);
  const tug = ARCHETYPE_CATALOG.ackermann;
  if (!tug) throw new Error('missing tug physics');
  const wheelbase = tug.wheelbase_m;
  let firstFallback: number|null = null;
  const c = Math.cos(frame.yaw), s = Math.sin(frame.yaw);
  function step(k: number, r: Motion) {
    const measured = {...r,revision:frame.revision,tick:k};
    if (mode === 'no-position') {
      Object.assign(measured,path.world({x:r.x-axis.x,y:r.y-axis.y,yaw:0}),{yaw:r.yaw});
    } else if (mode === 'no-heading') measured.yaw = wrap(r.yaw+frame.yaw);
    const reason = breaker(ctx,chassis);
    const decision = actor?.at(k,measured,ctx);
    const input = decision?.input ?? path.observe(k,measured);
    const action = decision?.action ?? fixed(input);
    if (decision && decision.reason !== reason) throw new Error('changed context');
    if (reason && actor) firstFallback ??= k;
    if (mode === 'default') {
      const p = reference(frame,path.local(r));
      const y = -p.y*Math.cos(p.yaw)-1.15*Math.sin(p.yaw);
      near(input[0],y,'default lateral observation');
      near(input[1],r.vxBody,'default speed');
      const steer = Math.max(-.52,Math.min(.52,Math.tanh(y)));
      const angle = Math.atan2(Math.tan(steer)+p.k*wheelbase,1);
      const speed = isWalker(body) ? 1 : Math.max(0,Math.min(1,r.vxBody+.10));
      const expected: Action = reason ? [0,0,1] : [angle,speed,0];
      const command = (a: Action) => isWalker(body) ? twist(a) : drive(body,a);
      const request = command(action), wanted = command(expected);
      near(request.vx,wanted.vx,'default speed command');
      near(request.omega,wanted.omega,'default turn command');
      return {request,reason};
    }

    // Reconstruct the signed distance from the world normal. Compute the
    // bearing from dot and cross products, independently of angle wrapping.
    const lateral = mode === 'no-position' ? r.y-axis.y : (r.y-frame.y)*c-(r.x-frame.x)*s;
    const a = Math.cos(r.yaw), b = Math.sin(r.yaw);
    const along = mode === 'no-heading' ? a : a*c+b*s;
    const across = mode === 'no-heading' ? b : b*c-a*s;
    const check: Observation = [-lateral*along-1.15*across,r.vxBody];
    near(input[0],check[0],'lateral observation');
    near(input[1],check[1],'speed');
    const expected = head ? forward(reason ? head.raw.w : head.tied.w,check) : fixed(check);
    action.forEach((v,i) => near(v,expected[i]!,'action'));
    if (head && reason) {
      const raw = forward(head.raw.w,input);
      if (action.some((v,i) => v !== raw[i])) throw new Error('raw backup missed triggering tick');
    }
    const request = isWalker(body) ? twist(action) : drive(body,action);
    const wanted = isWalker(body) ? twist(expected) : drive(body,expected);
    near(request.vx,wanted.vx,'body speed');
    near(request.omega,wanted.omega,'body turn');
    return {request,reason};
  }
  function finish(condition: Condition, n: number, loadTick: number) {
    const expected = condition === 'wet' ? 0 : condition === 'load' ? loadTick : null;
    const fallback = actor?.counts().fallback ?? 0;
    if (actor && (actor.counts().calls !== (mode === 'default' ? 0 : n) ||
        firstFallback !== expected || fallback !== (expected === null ? 0 : n-expected))) {
      throw new Error('incorrect fallback timing');
    }
    return {firstFallback,fallback};
  }
  return {ctx,path,step,finish};
}

function score(frame: Lane, poses: Motion[], commands: Command[], peak: number, force: number, fallen: boolean) {
  const {x,y,yaw} = poses.at(-1)!;
  if (poses.length !== commands.length+1 || ![peak,force].every(Number.isFinite) ||
      poses.some(p=>!Object.values(p).every(Number.isFinite)) ||
      commands.some(p=>!Object.values(p).every(Number.isFinite))) throw new Error('invalid trace');
  let progress = x;
  if (frame.curve?.kind === 'sine') {
    const w = 2*Math.PI/frame.curve.wavelengthM, a = frame.curve.amplitudeM;
    progress = 0;
    for (let i=0;i<512;i++) progress += x/512*Math.hypot(1,a*w*Math.sin(w*x*(i+.5)/512));
  }
  const pass = progress >= 3 && Math.abs(y) <= .07 && Math.abs(yaw) <= .08 && peak <= 1.3 && force === 0 && !fallen;
  return {poses,commands,pass,progress,error:y,heading:yaw,peak,force,fallen};
}

function wheels(plant: Plant, body: Body, initial: readonly [number,number,number], frame: Lane,
  head: Head, mode: Mode, condition: Condition) {
  const s = ARCHETYPE_CATALOG[body]!, {path,step,ctx,finish} = planner(frame,body,head,mode);
  const [offset,heading,v] = initial;
  const k = frame.curve?.kind === 'arc' ? frame.curve.curvaturePerM : 0;
  const spawn = path.world({x:0,y:offset,yaw:heading});
  const goal = path.world(k ? {x:Math.sin(4*k)/k,y:(1-Math.cos(4*k))/k,yaw:4*k} : {x:4,y:0,yaw:0});
  const wet = condition === 'wet';
  if (wet) ctx.terrain = 'patch';
  plant.clear_state();
  // apps/kitchen_wasm/src/lib.rs, BODY_INPUT_STRIDE. Identical mechanical
  // and motor limits to track(), with the start and goal in world metres.
  const state = Float64Array.of(1,spawn.x,spawn.y,spawn.yaw,v,0,0,
    Math.max(s.hull_half_len_m,s.wheelbase_m*.48),Math.max(s.hull_half_wid_m,s.track_width_m*.52),
    s.mass_kg,s.inertia_zz_kgm2,s.wheelbase_m,s.track_width_m,s.com_height_m,
    goal.x,goal.y,goal.yaw,0,0,0,s.stall_torque_nm/(s.wheel_radius_m*s.mass_kg));
  const read = (): Motion => ({x:state[1]!,y:state[2]!,yaw:state[3]!,
    vxBody:state[4]!,vyBody:state[5]!,yawRate:state[6]!});
  const local = () => ({...read(),...relative(frame,path.local(read()))});
  const poses = [local()], commands: Command[] = [];
  let peak = Math.abs(offset), force = 0, slip = 0, split = 0, minMu = Infinity;
  for (let k=0;k<ticks;k++) {
    const {request} = step(k,read());
    state[17] = request.vx;
    state[19] = request.omega;
    commands.push({vx:state[17],vy:state[18]!,omega:state[19]});
    for (let sub=0;sub<2;sub++) {
      const out = plant.step_fleet(30,30,1/60,wet,state);
      if (out.length !== 30 || !out.every(Number.isFinite)) throw new Error('invalid wheel transition');
      state.set(out.subarray(0,6),1);
      force = Math.max(force,out[21]!);
      slip = Math.max(slip,out[9]!);
      minMu = Math.min(minMu,out[10]!);
      split = Math.max(split,Math.abs(out[15]!-out[16]!),Math.abs(out[17]!-out[18]!));
      peak = Math.max(peak,Math.abs(local().y));
      if (force > 0) ctx.contact = 'bumper';
    }
    poses.push(local());
  }
  return {...score(frame,poses,commands,peak,force,false),...finish(condition,ticks,0),slip,minMu,split,
    jointOverS:null,qpFailures:null,peakRatio:null,slideM:null};
}

function biped(b: World, protocol: ReturnType<typeof setup>, body: Walker, start: number, frame: Lane,
  head: Head, mode: Mode, condition: Condition) {
  const {path,step,ctx,finish} = planner(frame,body,head,mode);
  const {starts,horizon,wet,loadTick} = protocol;
  const [offset,heading] = starts[start]!;
  const spawn = path.world({x:0,y:offset,yaw:heading});
  if (condition === 'wet') ctx.terrain = 'patch';
  const fleet = new WorldFleet(b,worldRobotModels(),null,{
    torqueReadback:true,slipReadback:true,floorZones:condition === 'wet' ? [wet] : [],
  });
  try {
    fleet.sync([{id:body,archetype:body,...spawn}],[]);
    let r = fleet.read(body)!;
    const read = (): Motion => ({x:r.station[0],y:r.station[1],yaw:r.yaw,
      vxBody:r.vxBody,vyBody:r.vyBody,yawRate:r.yawRate});
    const local = () => ({...read(),...relative(frame,path.local(read()))});
    const initial = local(), poses = [initial], commands: Command[] = [];
    let fallen = r.fallen, peak = Math.max(Math.abs(offset),Math.abs(initial.y));
    const initialFailures = r.controller.qpFailures;
    let reference: Soles|undefined;
    for (let k=0;k<horizon;k++) {
      if (condition === 'load' && k === loadTick) {
        fleet.payload(body,1.2,.12);
        ctx.payloadY = .12;
      }
      if (r.bumper.sinceSpawn.peakN > 0) ctx.contact = 'bumper';
      const {request,reason} = step(k,read());
      const feet = r.controller.feet.map(f=>[Number(f.stance),f.fz,...f.at]);
      const now = sample(fleet,body,r);
      near(now.time,WORLD_SETTLE_S+elapsed(k),'world clock');
      const issued = transport('support',request,reason,spawn.yaw,reference ??= now,now,now.time,r.yaw,feet);
      if (reason && (issued.why !== reason || issued.vy !== 0 || issued.vx !== request.vx)) {
        throw new Error('support transport active on fallback');
      }
      near(Math.hypot(issued.vx,issued.vy),request.vx,'transported speed');
      near(issued.omega,request.omega,'transported turn');
      const {vx,vy,omega} = issued;
      commands.push({vx,vy,omega});
      fleet.command(body,vx,vy,omega);
      fleet.step(elapsed(k+1)-elapsed(k));
      r = fleet.read(body)!;
      poses.push(local());
      peak = Math.max(peak,Math.abs(poses.at(-1)!.y));
      fallen ||= r.fallen;
    }
    near(fleet.timeS ?? -1,WORLD_SETTLE_S+elapsed(horizon),'final clock');
    const joints = Object.values(r.torque ?? {});
    if (!joints.length || !r.slip) throw new Error('missing physical readback');
    const jointOverS = joints.reduce((n,j)=>n+j.overS,0);
    const peakRatio = Math.max(...joints.map(j=>j.peakRatio));
    const qpFailures = r.controller.qpFailures-initialFailures;
    if (![jointOverS,peakRatio,qpFailures,r.slip.slips,r.slip.slideM].every(Number.isFinite)) {
      throw new Error('nonfinite physical readback');
    }
    return {...score(frame,poses,commands,peak,r.bumper.sinceSpawn.peakN,fallen),...finish(condition,horizon,loadTick),
      slip:r.slip.slips,slideM:r.slip.slideM,jointOverS,peakRatio,qpFailures};
  } finally {
    fleet.dispose();
  }
}

type Run = ReturnType<typeof wheels> | ReturnType<typeof biped>;

// Re-run the unchanged axis protocols and verify the complete walker
// command trace before using the new runner as a paired reference.
function verifyAxis(body: Platform, start: number, head: NonNullable<Head>, base: Run, plant?: Plant, b?: World) {
  const {seed,steps,tied,raw} = head;
  if (base.fallback) throw new Error('unexpected original-axis fallback');
  if (!isWalker(body)) {
    const actor = controller(tied.w,'tied',body,raw.w);
    const truth = track(plant!,body,heldOut[start]!,actor.decide);
    for (const key of ['progress','error','heading','peak','force','slip'] as const) near(base[key],truth[key],key);
    if (base.pass !== truth.pass || actor.counts().fallback) throw new Error('wheel replay drift');
    return;
  }
  const t: Trial = {body,start,condition:'dry',arm:'tied',seed,steps,model:tied.id,raw:raw.id,frame:'support'};
  const heads = new Map([[tied.id,tied.w],[raw.id,raw.w]]);
  const direct = walk(b!,t,heads);
  const {outcome:r} = verify(direct,t,heads);
  if (r.pass !== base.pass || r.fallen !== base.fallen || r.slip.slips !== base.slip ||
      r.qpFailures !== base.qpFailures || r.jointOverS !== base.jointOverS) throw new Error('walker replay drift');
  for (const [i,row] of direct.trace.entries()) {
    const measured = base.poses[i+1]!;
    near(measured.x,row.after[0]!-10,'progress');
    near(measured.y,row.after[1]!-12,'lateral');
    near(wrap(measured.yaw-row.after[2]!),0,'heading');
    near(measured.vxBody,row.after[3]!,'speed');
    for (const key of ['vx','vy','omega'] as const) near(base.commands[i]![key],row.issued![key],key);
  }
}

function compare(base: Run, r: Run) {
  if (base.poses.length !== r.poses.length) throw new Error('unpaired runs');
  let xyM = 0, yawRad = 0, speedMps = 0, rateRadS = 0, commandMps = 0, turnRadS = 0;
  for (const [k,p] of r.poses.entries()) {
    const q = base.poses[k]!;
    xyM = Math.max(xyM,Math.hypot(p.x-q.x,p.y-q.y));
    yawRad = Math.max(yawRad,Math.abs(wrap(p.yaw-q.yaw)));
    speedMps = Math.max(speedMps,Math.hypot(p.vxBody-q.vxBody,p.vyBody-q.vyBody));
    rateRadS = Math.max(rateRadS,Math.abs(p.yawRate-q.yawRate));
  }
  for (const [k,p] of r.commands.entries()) {
    const q = base.commands[k]!;
    commandMps = Math.max(commandMps,Math.hypot(p.vx-q.vx,p.vy-q.vy));
    turnRadS = Math.max(turnRadS,Math.abs(p.omega-q.omega));
  }
  const max = {xyM,yawRad,speedMps,rateRadS,commandMps,turnRadS};
  const newFailure = (r.fallen && !base.fallen) || (r.force > 0 && base.force === 0) ||
    (r.qpFailures ?? 0) > (base.qpFailures ?? 0) || (r.jointOverS ?? 0) > (base.jointOverS ?? 0) ||
    r.slip > base.slip+1e-11 || r.fallback > base.fallback;
  return {max,newFailure,changed:Object.values(max).some(x=>x>1e-11),
    gain:r.pass && !base.pass,loss:!r.pass && base.pass};
}

function record(head: Head, start: number, frame: Lane, mode: Mode, condition: Condition, base: Run, r: Run) {
  const {poses,commands,...outcome} = r;
  return {seed:head?.seed ?? null,steps:head?.steps ?? 0,model:head?.tied.id ?? null,raw:head?.raw.id ?? null,
    start,frame,mode,condition,...outcome,...compare(base,r),trace:digest(JSON.stringify([poses,commands]))};
}
type Row = ReturnType<typeof record>;

function totals(rows: Row[], walker: boolean) {
  const sum = (f: (r: Row)=>number) => rows.reduce((n,r)=>n+f(r),0);
  const max = (f: (r: Row)=>number) => Math.max(...rows.map(f));
  const keys = ['xyM','yawRad','speedMps','rateRadS','commandMps','turnRadS'] as const;
  return {n:rows.length,passes:sum(r=>+r.pass),gains:sum(r=>+r.gain),losses:sum(r=>+r.loss),
    changed:sum(r=>+r.changed),newFailures:sum(r=>+r.newFailure),fallbackTicks:sum(r=>r.fallback),
    max:Object.fromEntries(keys.map(k=>[k,max(r=>r.max[k])])),
    bumps:sum(r=>+(r.force>0)),peakSlipRatio:walker ? null : max(r=>r.slip),
    slips:walker ? sum(r=>r.slip) : null,slideM:walker ? sum(r=>r.slideM!) : null,
    falls:walker ? sum(r=>+r.fallen) : null,qpFailures:walker ? sum(r=>r.qpFailures!) : null,
    jointOverS:walker ? sum(r=>r.jointOverS!) : null,peakRatio:walker ? max(r=>r.peakRatio!) : null};
}

export async function study(dir: string, body: Platform) {
  if (!['ackermann','diff-drive','g1','optimus'].includes(body)) throw new Error('unknown body');
  const panel = openPanel(dir,source), {protocol} = panel;
  const walker = isWalker(body);
  const seeds = [protocol.panelSeeds[0]!,protocol.panelSeeds.at(-1)!];
  const heads = seeds.flatMap(seed=>[96,768].map(steps=>checkpoint(dir,panel,seed,steps)));
  const variants = angles.map((a,i)=>position(15,15,a,i+2)).filter(f=>!walker || f.revision >= 6);
  const count = walker ? protocol.starts.length : heldOut.length;
  const b = walker ? await bindings() : undefined;
  const plant = walker ? undefined : await native();
  const rows: Row[] = [];
  try {
    for (const head of [...heads,null]) {
      let passed = 0;
      for (let start=0;start<count;start++) {
        const run = (frame: Lane, mode: Mode = 'full', condition: Condition = 'dry') => isWalker(body)
          ? biped(b!,protocol,body,start,frame,head,mode,condition)
          : wheels(plant!,body,heldOut[start]!,frame,head,mode,condition);
        const axis = original(body), base = run(axis);
        if (head) verifyAxis(body,start,head,base,plant,b);
        passed += +base.pass;
        rows.push(record(head,start,axis,'full','dry',base,base));
        for (const frame of variants) {
          const modes: Mode[] = !walker || frame.yaw === .731 ? ['full','no-position','no-heading'] : ['full'];
          for (const mode of modes) rows.push(record(head,start,frame,mode,'dry',base,run(frame,mode)));
        }
        if (head && start === 0) {
          // Leave both physical wet regions at their native world coordinates.
          const patch = position(axis.x,walker ? axis.y : 7.2,.731,9);
          rows.push(record(head,start,patch,'full','wet',base,run(patch,'full','wet')));
          if (walker) {
            const loaded = variants.at(-1)!;
            rows.push(record(head,start,loaded,'full','load',base,run(loaded,'full','load')));
          }
        }
      }
      if (head && !isWalker(body) && passed !== head.tied.passes[body]) throw new Error('source count drift');
    }
  } finally {
    plant?.free?.();
  }
  const dry = rows.filter(r=>r.condition === 'dry');
  const primary = dry.filter(r=>r.model && r.mode === 'full' && r.frame.revision !== 1);
  const summary = totals(primary,walker);
  if (summary.n !== heads.length*count*variants.length) throw new Error('incomplete panel');
  const group = (model: boolean, mode: Mode) => totals(dry.filter(r=>!!r.model === model &&
    r.mode === mode && r.frame.revision !== 1),walker);
  return {body,source,seeds,protocol:digest(JSON.stringify(protocol)),axis:totals(dry.filter(r=>
    r.model && r.frame.revision === 1),walker),primary:summary,fixed:group(false,'full'),
    noPosition:group(true,'no-position'),noHeading:group(true,'no-heading'),
    meetsDryCriteria:summary.passes >= .9*summary.n && summary.newFailures === 0 && summary.losses === 0,
    controls:rows.filter(r=>r.condition !== 'dry').map(r=>[r.condition,r.firstFallback,r.fallback]),rows};
}

const platforms = ['ackermann','diff-drive','g1','optimus'] as const;

/** Exercise the normal no-checkpoint entry point on the shipped simulators.
 * Keep the archived fixed control and its historical speed schedule separate. */
export async function defaultStudy(body: Platform) {
  if (!platforms.includes(body)) throw new Error('unknown body');
  const walker = isWalker(body), protocol = setup({expected:''});
  const plant = walker ? undefined : await native();
  const b = walker ? await bindings() : undefined;
  const axis = original(body);
  const wheelStarts = [...heldOut,...[...protocol.starts,...extraStarts].map(([y,a])=>[y,a,0] as const)];
  const frames: Lane[] = [axis];
  for (const sign of [1,-1]) {
    for (const k of [.25,.5]) frames.push({...axis,revision:frames.length+1,
      curve:{kind:'arc',curvaturePerM:sign*k}});
    frames.push({...axis,revision:frames.length+1,
      curve:{kind:'sine',amplitudeM:sign*2/Math.PI**2,wavelengthM:4}});
  }
  function run(frame: Lane, start: number, condition: Condition) {
    const {poses,commands,...outcome} = isWalker(body)
      ? biped(b!,protocol,body,start,frame,null,'default',condition)
      : wheels(plant!,body,wheelStarts[start]!,frame,null,'default',condition);
    return {frame,start,condition,...outcome,trace:digest(JSON.stringify([poses,commands]))};
  }
  try {
    const starts = walker ? protocol.starts : wheelStarts;
    const runs = frames.flatMap(frame => starts.map((_,i)=>run(frame,i,'dry')));
    const controls = [run({...frames[1]!,y:walker ? axis.y : 7.2},0,'wet')];
    if (walker) controls.push(run(frames[1]!,0,'load'));
    const passes = runs.filter(r=>r.pass).length;
    const clean = runs.every(r=>!r.slip && !r.force && !r.fallen && !r.jointOverS && !r.qpFailures && !r.fallback);
    return {body,passes,count:runs.length,clean,runs,controls};
  } finally {
    plant?.free?.();
  }
}

if (import.meta.main) {
  const [dir,body] = process.argv.slice(2);
  if (dir && body) await writeAnalysis(await study(dir,body as Platform));
  else for (const platform of dir ? [dir as Platform] : platforms) {
    const result = await defaultStudy(platform);
    await writeAnalysis(result);
    if (!result.clean || result.passes !== result.count) process.exitCode = 1;
  }
}
