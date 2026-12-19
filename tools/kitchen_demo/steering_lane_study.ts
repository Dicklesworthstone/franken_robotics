/** No arguments runs the default planner on all four bodies.
 * --learn TRACE.json emits a lane for the requested launch frame and side.
 * --imitate [BODY [INDEX]] learns dry routes from the measured tug positions.
 * --learn-compound TRACE.json fits two shifts. --compound [BODY [INDEX]] tests transfer.
 * --drive LANE.json BODY [START] executes a saved route in a fresh process.
 * Archived comparison, once per body (ackermann, diff-drive, g1, optimus):
 * bun tools/kitchen_demo/steering_lane_study.ts FRAMES_DIR BODY
 * Uses the original support study's first and last seeds. No training. */
import {readFileSync} from 'node:fs';
import {join} from 'node:path';
import {ARCHETYPE_CATALOG} from '../../web/src/kitchen/frankensim_physics';
import {WORLD_SETTLE_S, WorldFleet} from '../../web/src/kitchen/world_fleet';
import {worldRobotModels} from '../../web/src/kitchen/world_models';
import {openPanel, writeAnalysis} from './steering_frames';
import {lane, laneFeedback, lanePolicy, wrap, type Curve, type Lane, type LaneActor, type Pose} from './steering_lane';
import {learnLane} from './steering_imitation';
import {learnCompound, placeCompound, type Compound} from './steering_compound';
import {breaker, centreline, digest, forward, reload, rng, type Action, type Body, type Observation} from './steering_policy';
import {clipLength, interval, ticks} from './steering_results';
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

// Independent evaluation in the Bernstein basis for the control points
// (0,0,0,1,1,1). Do not score using the planner's projection.
function transition(curve:Compound,x:number) {
  const first=x<=curve.firstRunM;
  const length=first?curve.firstRunM:curve.secondRunM;
  const h=first?curve.firstRiseM:curve.secondRiseM;
  const t=Math.min(1,Math.max(0,(first?x:x-curve.firstRunM)/length)), v=1-t;
  const y=(first?0:curve.firstRiseM)+h*(10*t**3*v*v+5*t**4*v+t**5);
  const slope=30*h*t*t*v*v/length;
  return {y,slope,k:60*h*(t*v*v-t*t*v)/(length*length*Math.hypot(1,slope)**3)};
}

// Independent scoring in the initial tangent frame. Use the circle centre
// or bisect the normal equation instead of replaying the planner's solver.
function reference(frame: Lane, p: Pose) {
  const {curve} = frame;
  if (!curve || (curve.kind==='arc' && curve.curvaturePerM===0)) return {...p,k:0};
  if (curve.kind === 'arc') {
    const k = curve.curvaturePerM, r = 1/k;
    const a = Math.atan2(p.x*Math.sign(k),(r-p.y)*Math.sign(k));
    return {x:a*r,y:r-Math.sign(k)*Math.hypot(p.x,r-p.y),yaw:wrap(p.yaw-a),k};
  }
  if (curve.kind === 'compound') {
    let lo=Math.min(0,p.x),hi=Math.max(p.x,curve.firstRunM+curve.secondRunM);
    for(let i=0;i<52;i++){
      const x=(lo+hi)/2,q=transition(curve,x);
      if(x-p.x+(q.y-p.y)*q.slope<0) lo=x;
      else hi=x;
    }
    const x=(lo+hi)/2,q=transition(curve,x),a=Math.atan(q.slope);
    return {x,y:(p.y-q.y)*Math.cos(a)-(p.x-x)*Math.sin(a),yaw:wrap(p.yaw-a),k:q.k};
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
function planner(frame: Lane, body: Platform, head: Head, mode: Mode, frozen?: LaneActor) {
  const chassis = isWalker(body) ? 'ackermann' : body;
  const ctx = centreline(chassis), axis = original(body);
  const path = lane(frame);
  const actor = frozen ? laneFeedback(frame,body,frozen) :
    mode === 'default' ? lanePolicy(frame,body) : head && lanePolicy(frame,chassis,head.tied,head.raw);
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
    if (frozen) {
      const p = reference(frame,path.local(r));
      near(input[0],-p.y*Math.cos(p.yaw)-1.15*Math.sin(p.yaw),'frozen lateral observation');
      near(input[1],r.vxBody,'frozen speed');
      return {request:isWalker(body) ? twist(action) : drive(body,action), reason};
    }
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
    if (frozen) {
      // A bumper on the scoring route is an observed failure. Preserve
      // the actual triggering sample including a contact before loadTick.
      if(fallback!==(firstFallback===null?0:n-firstFallback) ||
        expected!==null && (firstFallback===null || firstFallback>expected)) {
        throw new Error('late frozen fallback');
      }
    } else if (actor && (actor.counts().calls !== (mode === 'default' ? 0 : n) ||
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
  } else if (frame.curve?.kind === 'compound') {
    progress=0;
    for(let i=0;i<512;i++)progress+=x/512*Math.hypot(1,transition(frame.curve,x*(i+.5)/512).slope);
  }
  const pass = progress >= 3 && Math.abs(y) <= .07 && Math.abs(yaw) <= .08 && peak <= 1.3 && force === 0 && !fallen;
  return {poses,commands,pass,progress,error:y,heading:yaw,peak,force,fallen};
}

function wheels(plant: Plant, body: Body, initial: readonly [number,number,number], frame: Lane,
  head: Head, mode: Mode, condition: Condition, truth = frame, samples?: Pick<Pose,'x'|'y'>[], through=120,
  frozen?:LaneActor) {
  const s = ARCHETYPE_CATALOG[body]!, {path,step,ctx,finish} = planner(frame,body,head,mode,frozen);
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
  const local = () => ({...read(),...relative(truth,path.local(read()))});
  const poses = [local()], commands: Command[] = [];
  let peak = Math.abs(offset), force = 0, slip = 0, split = 0, minMu = Infinity;
  for (let k=0;k<ticks;k++) {
    if (samples && k%10===0 && k<=through) samples.push({x:state[1]!,y:state[2]!});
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
  if(samples && through===ticks)samples.push({x:state[1]!,y:state[2]!});
  return {...score(truth,poses,commands,peak,force,false),...finish(condition,ticks,0),slip,minMu,split,
    jointOverS:null,qpFailures:null,peakRatio:null,slideM:null};
}

function biped(b: World, protocol: ReturnType<typeof setup>, body: Walker, start: number, frame: Lane,
  head: Head, mode: Mode, condition: Condition, truth = frame,
  trial?: {actor:LaneActor;initial:readonly [number,number];transport:'support'|'omitted'|'wrong-sign'}) {
  const {path,step,ctx,finish} = planner(frame,body,head,mode,trial?.actor);
  const {starts,horizon,wet,loadTick} = protocol;
  const [offset,heading] = trial?.initial ?? starts[start]!;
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
    const local = () => ({...read(),...relative(truth,path.local(read()))});
    const initial = local(), poses = [initial], commands: Command[] = [];
    let fallen = r.fallen, peak = Math.max(Math.abs(offset),Math.abs(initial.y));
    const initialFailures = r.controller.qpFailures;
    let reference: Soles|undefined;
    let calibrationUs=0, supportBypass=0, supportSamples=0;
    for (let k=0;k<horizon;k++) {
      if (condition === 'load' && k === loadTick) {
        fleet.payload(body,1.2,.12);
        ctx.payloadY = .12;
      }
      if (r.bumper.sinceSpawn.peakN > 0) ctx.contact = 'bumper';
      const {request,reason} = step(k,read());
      const feet = r.controller.feet.map(f=>[Number(f.stance),f.fz,...f.at]);
      const modeFrame=trial?.transport??'support';
      const issued = (()=>{
        if(modeFrame==='omitted')return {...request,vy:0,why:reason};
        const stamp=trial && k===0 ? cpu() : 0;
        const now = sample(fleet,body,r);
        near(now.time,WORLD_SETTLE_S+elapsed(k),'world clock');
        const cmd=transport(modeFrame,request,reason,spawn.yaw,reference ??= now,now,now.time,r.yaw,feet);
        if (trial && k===0) calibrationUs=cpu()-stamp;
        supportSamples++;
        if (cmd.why!==null) supportBypass++;
        return cmd;
      })();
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
    return {...score(truth,poses,commands,peak,r.bumper.sinceSpawn.peakN,fallen),...finish(condition,horizon,loadTick),
      slip:r.slip.slips,slideM:r.slip.slideM,jointOverS,peakRatio,qpFailures,
      ...(trial && {calibrationUs,supportSamples,supportBypass,initialFailures,
        minMu:r.slip.minMu,peakUse:r.slip.peakUse,maxSlipM:r.slip.maxSlipM,
        stances:r.slip.stances,loadedS:r.slip.loadedS})};
  } finally {
    fleet.dispose();
  }
}

type Run = ReturnType<typeof wheels> | ReturnType<typeof biped>;

/** Sixteen measured positions, including the final pose. The downstream
 * fitter has no access to the requested bend parameters. */
export function tugDemonstration(plant: Plant, source: Lane) {
  const points:Pick<Pose,'x'|'y'>[]=[];
  const demo=wheels(plant,'ackermann',[0,0,0],source,null,'default','dry',source,points,ticks);
  if(!demo.pass || demo.slip || demo.fallback || points.length!==16) {
    throw new Error('invalid source demonstration '+source.revision);
  }
  return {points,yaw:source.yaw,units:source.units};
}

/** Run a study actor on the same physical course as the published planner.
 * The withheld scoring geometry has no path to the actor or initial pose. */
export function frozenRoute(body:Platform, plant:Plant, world:World|undefined, protocol:ReturnType<typeof setup>,
    start:readonly [number,number,number], frame:Lane, truth:Lane, actor:LaneActor,
    condition:Condition, transportMode:'support'|'omitted'|'wrong-sign') {
  if (isWalker(body)) {
    if (!world || start[2]!==0) throw new Error('walker requires rest and an articulated world');
    return biped(world,protocol,body,0,frame,null,'full',condition,truth,
      {actor,initial:[start[0],start[1]],transport:transportMode});
  }
  if (condition==='load' || transportMode!=='omitted') throw new Error('unsupported wheel intervention');
  return wheels(plant,body,start,frame,null,'full',condition,truth,undefined,120,actor);
}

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

// One dry demonstration per course. Hold back its geometry from the fit
// and score in the original frame, even for incorrect control lanes.
export async function imitationStudy(bodies: readonly Platform[] = platforms, only?: number) {
  if (!bodies.length || bodies.some(body=>!platforms.includes(body))) throw new Error('unknown body');
  const seed = 910007, random = rng(seed);
  const take = (lo: number,hi: number) => lo+(hi-lo)*random();
  const routes = Array.from({length:16},(_,i)=>{
    const k = (i%4<2?1:-1)*take(.08,.46), w = take(3.2,5.85);
    const curve: Curve = i%2===0 ? {kind:'arc',curvaturePerM:k}
      : {kind:'sine',wavelengthM:w,amplitudeM:k*(w/(2*Math.PI))**2};
    const yaw = take(-Math.PI,Math.PI);
    const source = {...position(14,15,yaw,i+1),curve};
    const target = position(take(10,17),take(11,16),wrap(yaw+take(1,5)),i+35);
    return {i,source,target};
  });
  if (only!==undefined && (!Number.isInteger(only) || !routes[only])) throw new Error('unknown course');
  const protocol = setup({expected:''});
  const starts = [...heldOut,...[...protocol.starts,...extraStarts].map(([y,a])=>[y,a,0] as const)];
  const plant = await native();
  try {
    const panel = routes.filter(({i})=>only===undefined || i===only).map(({i,source,target})=>{
      const points: {x:number; y:number}[] = [];
      const demo = wheels(plant,'ackermann',[0,0,0],source,null,'default','dry',source,points);
      if (!demo.pass || demo.slip || demo.fallback || points.length!==13) throw new Error('invalid source');
      const trace = {points,yaw:source.yaw,units:source.units};
      const fit = learnLane(trace);
      const noise = rng(911000+i*10), perturb = () => 2*noise()-1;
      const noisy = learnLane({units:trace.units,yaw:wrap(trace.yaw+perturb()*Math.PI/900),
        points:points.map(p=>({x:p.x+perturb()*.003,y:p.y+perturb()*.003}))});
      return {i,trace,truth:source.curve,target,fit,noisy};
    });
    // No destination has run yet. Each controller receives the very same
    // fitted functions, including the one for the perturbed demonstration.
    const b = bodies.some(isWalker) ? await bindings() : undefined;
    return bodies.map(body=>evaluate(body,b,panel));
  } finally {
    plant.free?.();
  }

  function evaluate(body: Platform, b: World|undefined, panel: {
    i: number; trace: Parameters<typeof learnLane>[0]; truth: Curve; target: Lane;
    fit: ReturnType<typeof learnLane>; noisy: ReturnType<typeof learnLane>;
  }[]) {
    const run = (frame: Lane, truth: Lane, start: number) => {
      const {poses,commands,...r} = isWalker(body)
        ? biped(b!,protocol,body,start,frame,null,'default','dry',truth)
        : wheels(plant,body,starts[start]!,frame,null,'default','dry',truth);
      // A straight crossing of an S bend can hit the terminal tolerances.
      // Keep completion unchanged and measure the whole track separately.
      const rmsM = Math.sqrt(poses.reduce((sum,p)=>sum+p.y*p.y,0)/poses.length);
      const rmsRad = Math.sqrt(poses.reduce((sum,p)=>sum+p.yaw*p.yaw,0)/poses.length);
      return {...r,rmsM,rmsRad,trace:digest(JSON.stringify([poses,commands]))};
    };
    const rows = panel.flatMap(({i,truth,target,fit,noisy})=>([1,-1] as const).flatMap(side=>{
      const curve: Curve = truth.kind==='arc' ? {...truth,curvaturePerM:side*truth.curvaturePerM}
        : {...truth,amplitudeM:side*truth.amplitudeM};
      const known = {...target,curve};
      const copy = fit.at(target,1), learned = fit.at(target,side);
      const perturbed = noisy.at(target,side);
      const circle = {...target,curve:{kind:'arc' as const,curvaturePerM:side*fit.circle.curvaturePerM}};
      const ids = isWalker(body) ? [(i+(side===-1?2:0))%protocol.starts.length] : starts.map((_,j)=>j);
      return ids.map(start=>{
        const base = run(known,known,start), result = run(learned,known,start);
        const reused = side===1 ? result : run(copy,known,start);
        return {i,start,side,known:base,learned:result,noisy:run(perturbed,known,start),
          straight:run(target,known,start),noMirror:reused,circle:run(circle,known,start)};
      });
    }));
    const methods = ['learned','noisy','known','straight','noMirror','circle'] as const;
    const totals = methods.map(method=>{
      const faults = rows.filter(row=>{
        const r = row[method];
        return r.slip || r.force || r.fallen || r.jointOverS || r.qpFailures || r.fallback;
      }).length;
      const wins = rows.filter(r=>r.learned.pass && !r[method].pass).length;
      const losses = rows.filter(r=>!r.learned.pass && r[method].pass).length;
      const meanRmsM = rows.reduce((sum,r)=>sum+r[method].rmsM,0)/rows.length;
      const meanRmsRad = rows.reduce((sum,r)=>sum+r[method].rmsRad,0)/rows.length;
      return {method,passes:rows.filter(r=>r[method].pass).length,faults,wins,losses,meanRmsM,meanRmsRad};
    });
    const courses = panel.map(({i,trace,truth,target,fit,noisy})=>({i,trace,truth,target,
      learned:fit.at(target,1).curve,noisy:noisy.at(target,1).curve,rmsM:fit.rmsM,maxM:fit.maxM}));
    const clean = totals.filter(r=>r.method==='learned'||r.method==='noisy').every(r=>
      r.passes>=.9*rows.length && r.faults===0);
    return {body,seed,courses,totals,count:rows.length,clean,rows};
  }
}

const cpu = () => {const t=process.cpuUsage();return t.user+t.system};

// Score the trajectory against the withheld route even when the controller
// receives a straight line or a demonstration with the wrong handedness.
function laneReplay(body:Platform,plant:Plant,world:World|undefined,protocol:ReturnType<typeof setup>,
  start:number,frame:Lane,truth:Lane) {
  const before=cpu();
  const {poses,commands,...r}=isWalker(body)
    ? biped(world!,protocol,body,start,frame,null,'default','dry',truth)
    : wheels(plant,body,heldOut[start]!,frame,null,'default','dry',truth);
  const cpuUs=cpu()-before;
  if(!poses.length)throw new Error('empty trajectory');
  const rmsM=Math.sqrt(poses.reduce((a,p)=>a+p.y*p.y,0)/poses.length);
  const rmsRad=Math.sqrt(poses.reduce((a,p)=>a+p.yaw*p.yaw,0)/poses.length);
  // Poses are expressed against the scoring lane, which a saved-lane
  // replay cannot know. The actual body commands must still agree.
  return {...r,rmsM,rmsRad,cpuUs,commandHash:digest(JSON.stringify(commands)),
    trace:digest(JSON.stringify([poses,commands]))};
}

export async function compoundStudy(bodies:readonly Platform[]=platforms,only?:number) {
  if(!bodies.length || bodies.some(body=>!platforms.includes(body)))throw new Error('unknown body');
  const seed=642125,random=rng(seed),protocol=setup({expected:''});
  const run=()=>1.55+.60*random();
  const rise=(d:number,sign:number)=>sign*d*d*(.25+.18*random())*Math.sqrt(3)/10;
  const courses=Array.from({length:16},(_,i)=>{
    const a=run(),b=run(),yaw=2*Math.PI*random()-Math.PI;
    const curve:Compound={kind:'compound',firstRunM:a,secondRunM:b,
      firstRiseM:rise(a,i%2?1:-1),secondRiseM:rise(b,i%4<2?1:-1)};
    const source={...position(14,15,yaw,i+1),curve};
    const target=position(10+7*random(),11+5*random(),wrap(yaw+1+4*random()),35+i);
    return {i,source,target};
  });
  if(only!==undefined && (!Number.isInteger(only)||!courses[only]))throw new Error('unknown course');
  const plant=await native();
  try {
    const panel=courses.filter(({i})=>only===undefined||i===only).map(({i,source,target})=>{
      const before=cpu();
      const trace=tugDemonstration(plant,source);
      const acquireUs=cpu()-before;
      const t=cpu(),fit=learnCompound(trace);
      return {i,trace,fit,acquireUs,fitUs:cpu()-t,truth:source.curve,target};
    });
    const pin=digest(JSON.stringify(panel.map(({i,trace,fit})=>({i,trace,fit}))));
    const world=bodies.some(isWalker)?await bindings():undefined;
    return bodies.map(body=>{
      const rows=panel.flatMap(({i,fit,truth,target})=>([1,-1] as const).flatMap(side=>{
        const known={...target,curve:{...truth,firstRiseM:truth.firstRiseM*side,secondRiseM:truth.secondRiseM*side}};
        const learned=placeCompound(fit.curve,target,side),equal=placeCompound(fit.equal,target,side);
        const starts=isWalker(body)?[(i+(side===-1?2:0))%protocol.starts.length]:heldOut.map((_,j)=>j);
        return starts.map(start=>{
          const replay=(route:Lane)=>laneReplay(body,plant,world,protocol,start,route,known);
          const result=replay(learned);
          return {i,side,start,learned:result,known:replay(known),equal:replay(equal),straight:replay(target),
            noMirror:side===1?result:replay(placeCompound(fit.curve,target,1))};
        });
      }));
      const startsPerSide=isWalker(body)?1:heldOut.length;
      if(!rows.length || rows.length!==panel.length*2*startsPerSide)throw new Error('incomplete panel');
      const methods=['learned','known','equal','straight','noMirror'] as const;
      const totals=methods.map(method=>{
        const runs=rows.map(r=>r[method]);
        const count=(p:(r:typeof runs[number])=>boolean)=>runs.filter(p).length;
        return {method,passes:count(r=>r.pass),falls:count(r=>r.fallen),bumper:count(r=>r.force>0),
          slips:count(r=>r.slip>0),overloads:count(r=>!!r.jointOverS),qpFailures:count(r=>!!r.qpFailures),
          faults:count(r=>!!(r.slip||r.force||r.fallen||r.jointOverS||r.qpFailures||r.fallback)),
          meanRmsM:runs.reduce((s,r)=>s+r.rmsM,0)/runs.length,
          meanRmsRad:runs.reduce((s,r)=>s+r.rmsRad,0)/runs.length,
          meanCpuUs:runs.reduce((s,r)=>s+r.cpuUs,0)/runs.length};
      });
      // A course and both of its reflections stay together during resampling.
      const means=(m:'learned'|'equal')=>panel.map(({i})=>{
        const pair=rows.filter(r=>r.i===i);
        if(pair.length!==2*startsPerSide)throw new Error('unpaired route');
        return pair.reduce((s,r)=>s+r[m].rmsM,0)/pair.length;
      });
      const deltaM=panel.length===16?interval(means('learned'),means('equal')):null;
      const learned=totals[0];
      if(!learned || learned.method!=='learned')throw new Error('missing learned runs');
      const clean=learned.passes>=.9*rows.length && learned.faults===0;
      return {body,seed,pin,panel,totals,deltaM,count:rows.length,clean,rows};
    });
  } finally {plant.free?.()}
}

if (import.meta.main) {
  const [dir,body,index] = process.argv.slice(2);
  if (dir==='--drive') {
    const platform=index as Platform, arg=process.argv[5], start=arg===undefined?0:Number(arg);
    if (!body || !platforms.includes(platform) || process.argv.length>6 || arg==='') {
      throw new Error('expected --drive LANE.json BODY [START]');
    }
    const protocol=setup({expected:''});
    if (!Number.isInteger(start) || start<0 || start>=(isWalker(platform)?protocol.starts.length:heldOut.length)) {
      throw new Error('unknown start');
    }
    const bytes=readFileSync(body==='-'?0:body);
    let frame:Lane;
    try {
      frame=JSON.parse(bytes.toString());
    } catch {
      throw new Error('invalid lane JSON');
    }
    lane(frame);
    const plant=await native();
    try {
      const world=isWalker(platform)?await bindings():undefined;
      const r=laneReplay(platform,plant,world,protocol,start,frame,frame);
      const clean=r.pass && !r.slip && !r.force && !r.fallen && !r.jointOverS && !r.qpFailures && !r.fallback;
      await writeAnalysis({body:platform,start,route:digest(bytes),...r,clean});
      if (!clean)process.exitCode=1;
    } finally {plant.free?.()}
  } else if (dir==='--learn' || dir==='--learn-compound') {
    const file = body;
    if (!file || process.argv.length!==4) throw new Error('expected --learn TRACE.json');
    const bytes = readFileSync(file==='-' ? 0 : file,'utf8');
    let trace;
    try {
      trace = JSON.parse(bytes);
    } catch {
      throw new Error('invalid demonstration JSON');
    }
    if (!trace || !trace.target || typeof trace.target!=='object') throw new Error('missing target frame');
    const {target,side} = trace;
    const result = dir==='--learn' ? learnLane(trace).at(target,side)
      : placeCompound(learnCompound(trace).curve,target,side);
    lane(result); // Check the target frame and projection before emitting it.
    const {x,y,yaw,units,revision,curve} = result;
    await writeAnalysis({x,y,yaw,units,revision,curve});
  } else if (dir==='--imitate' || dir==='--compound') {
    if (process.argv.length>5 || index==='') throw new Error('expected '+dir+' [BODY [INDEX]]');
    const run=dir==='--compound'?compoundStudy:imitationStudy;
    const results = await run(body ? [body as Platform] : platforms,index===undefined ? undefined : Number(index));
    for (const result of results) {
      await writeAnalysis(result);
      if (!result.clean) process.exitCode = 1;
    }
  } else if (dir && body) await writeAnalysis(await study(dir,body as Platform));
  else for (const platform of dir ? [dir as Platform] : platforms) {
    const result = await defaultStudy(platform);
    await writeAnalysis(result);
    if (!result.clean || result.passes !== result.count) process.exitCode = 1;
  }
}
