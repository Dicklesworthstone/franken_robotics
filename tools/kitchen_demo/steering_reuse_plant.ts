/** Simulator adapter shared by source-only validation and sealed transfer.
 * A policy receives two measured channels. Geometry, floor zones, scoring
 * poses and the opposite-reflection control stay in the experiment. */
import type {Compound} from './steering_compound';
import {chassis,steeringGain,wheelAction} from './steering_default';
import type {Lane} from './steering_lane';
import {frozenRoute} from './steering_lane_study';
import {elapsed,startClock} from './steering_native_study';
import {breaker,forward,project,width,type Action,type Context,type Observation} from './steering_policy';
import {add,auditSteering,final,FlatSteering,hash,legStarts,nativeKind,routes,validation,
  type Arm,type Body,type Start} from './steering_reuse';

export type Plant = Parameters<typeof frozenRoute>[1];
type World = Parameters<typeof frozenRoute>[2];
type Protocol = Parameters<typeof frozenRoute>[3];
type Mode = Parameters<typeof frozenRoute>[9];
export type Systems = {plant:Plant; world?:World; protocol:Protocol};
export type Weights = {primary:Float64Array; backup:Float64Array};
type Suite = 'validation'|'primary'|'unbounded'|'omitted'|'wrong-sign'|'wet'|'load'|'bends'|'wrong-bends';
export interface Trial {
  suite:Suite; index:number; initial:Start; side:1|-1;
}
export const walker=(body:Body)=>body==='g1'||body==='optimus';
const cases=(suite:Suite,starts:readonly Start[],side:1|-1=1):Trial[]=>
  starts.map((initial,index)=>({suite,index,initial,side}));
export const sourceCases=()=>cases('validation',validation);
export function targetCases(body:Body,selected:boolean) {
  const legs=walker(body);
  const starts=legs?legStarts.map(([d,y]):Start=>[d,y,0]):final;
  const panel=cases('primary',starts);
  if (!legs) panel.push(...cases('unbounded',starts));
  if (selected) {
    const pair=starts.slice(0,2);
    if (legs) panel.push(...cases('omitted',starts),...cases('wrong-sign',starts),...cases('load',pair));
    panel.push(...cases('wet',pair));
    for(const side of [1,-1] as const) panel.push(...cases('bends',pair,side),...cases('wrong-bends',pair,side));
  }
  return panel;
}

/** Fit only at the source. Both gain arms pay for the two steering probes.
 * A non-restoring load is a refused model, never a denominator change. */
export type Denial = 'uninformative steering model'|'non-restoring steering response'|null;
export function sourceDecision(arm:Arm,weights:Weights):{
    gain:number|null;denial:Denial;calibrationCalls:number} {
  const native=nativeKind(arm)!==undefined;
  let flat=false;
  for(const net of [weights.primary,weights.backup]) {
    try { auditSteering(net,native); }
    catch(error) {
      if (!(error instanceof FlatSteering)) throw error;
      flat=true;
    }
  }
  if(flat) return {gain:null,denial:'uninformative steering model',calibrationCalls:0};
  if (arm!=='Default' && arm!=='Gain') return {gain:1,denial:null,calibrationCalls:0};
  try { return {gain:steeringGain(x=>forward(weights.primary,x)),denial:null,calibrationCalls:2}; }
  catch(error) {
    if (error instanceof Error && error.message==='non-restoring steering response') {
      return {gain:null,denial:'non-restoring steering response',calibrationCalls:2};
    }
    throw error;
  }
}

export function policy(body:Body,arm:Arm,weights:Weights,gain:number,limited:boolean) {
  const base=chassis(body), wheels=base===body, fixed=arm==='Fixed';
  const projection=arm==='Projected'||arm==='Default';
  if (!(gain>0 && gain<=3) || (arm!=='Default' && arm!=='Gain' && gain!==1)) {
    throw new Error('invalid source gain');
  }
  const hidden=new Float64Array(width);
  const head=(x:Observation)=>forward(weights.primary,x,hidden);
  let calls=0, fallback=0, diagnostic=0, samples=0, cpu_us=0, wall_us=0;
  let first:string|null=null;
  const actions:Action[]=[];
  function decide(x:Observation,ctx:Context) {
    const t=startClock(), reason=breaker(ctx,base);
    let action:Action;
    if(reason) {
      fallback++;
      if(fixed) action=[0,0,1];
      else {
        action=forward(weights.backup,x,hidden);
        calls++;
      }
      if (first===null) {
        first=reason;
        const expected=fixed?[0,0,1]:forward(weights.backup,x);
        if (!fixed) diagnostic++;
        if(action.some((v,i)=>v!==expected[i])) throw new Error('delayed raw transfer');
      }
    } else {
      const out:Action=fixed?[Math.tanh(x[0]),1,0]:projection?project(head,x):head(x);
      calls+=fixed?0:projection?2:1;
      action=!wheels?out:limited?wheelAction(out,x[1],gain):[out[0]*gain,out[1],out[2]];
    }
    const dt=elapsed(t);
    cpu_us+=dt.cpu_us;
    wall_us+=dt.wall_us;
    samples++;
    actions.push(action);
    return action;
  }
  return {decide,counts:()=>({calls,fallback}),
    audit:()=>({samples,calls,fallback,first,diagnostic,actions:hash(actions),inference:{cpu_us,wall_us}})};
}

function layout(body:Body,trial:Trial,trained?:Compound) {
  const {suite,side}=trial;
  if ((suite==='validation')!==(trained===undefined) || suite==='validation'&&body!=='ackermann') {
    throw new Error('validation cannot use destination data');
  }
  const legs=walker(body);
  const mode:Mode=!legs||suite==='omitted'?'omitted':suite==='wrong-sign'?'wrong-sign':'support';
  const condition=suite==='load'||suite==='wet'?suite:'dry';
  const base:Lane={x:legs?10:6.4,y:legs?12:condition==='wet'?7.2:14,yaw:0,revision:1,units:'m,rad'};
  const bend=(suite==='bends'||suite==='wrong-bends')?routes(side,trained):null;
  const frame=bend?(suite==='bends'?bend.fitted:bend.wrong):base;
  const truth=bend?.truth??base;
  const input=hash({body,trial,mode,condition,frame,truth});
  return {mode,condition,frame,truth,input,legs} as const;
}

export function evaluate(systems:Systems,body:Body,arm:Arm,weights:Weights,gain:number|null,
  trial:Trial,trained?:Compound,denial:Denial=null) {
  const {plant,world,protocol}=systems;
  const {suite,initial}=trial;
  const start=startClock();
  const {mode,condition,frame,truth,input,legs}=layout(body,trial,trained);
  const identity={...trial,input};
  if ((gain===null)!==(denial!==null)) throw new Error('missing refusal or unexpected gain');
  if (gain===null) return {...identity,pass:false,refusal:denial,
    cost:elapsed(start),result:null};
  const actor=policy(body,arm,weights,gain,suite!=='unbounded');
  try {
    const {poses,commands,...r}=frozenRoute(body,plant,world,protocol,initial,frame,truth,actor,condition,mode);
    const audit=actor.audit();
    const ticks=legs?480:150;
    const expected=condition==='wet'?0:condition==='load'?protocol.loadTick:null;
    if (audit.samples!==ticks || commands.length!==ticks || audit.fallback!==r.fallback ||
        expected!==null && (r.firstFallback===null || r.firstFallback>expected) ||
        condition==='wet' && audit.first!=='terrain' ||
        condition==='load' && r.firstFallback===expected && audit.first!=='payload') {
      throw new Error('missing feedback or late fallback');
    }
    const rmsM=Math.sqrt(poses.reduce((s,p)=>s+p.y*p.y,0)/poses.length);
    const rmsRad=Math.sqrt(poses.reduce((s,p)=>s+p.yaw*p.yaw,0)/poses.length);
    const result={...r,audit,rmsM,rmsRad,commands:hash(commands),trace:hash([poses,commands])};
    return {...identity,pass:r.pass,refusal:null,cost:elapsed(start),result};
  } catch(error) {
    if (!(error instanceof Error && ['ambiguous compound projection',
      'compound projection did not converge'].includes(error.message))) throw error;
    // Preserve the failed start and the commands leading up to the refusal.
    return {...identity,pass:false,refusal:error.message,cost:elapsed(start),result:null,partial:actor.audit()};
  }
}
export type Outcome=ReturnType<typeof evaluate>;

const nonnegative=(x:unknown)=>typeof x==='number'&&Number.isFinite(x)&&x>=0;
const natural=(x:unknown)=>nonnegative(x)&&Number.isSafeInteger(x);
const fingerprint=(x:unknown)=>typeof x==='string'&&/^[a-f0-9]{64}$/.test(x);

/** Source and target sweeps must prove the same task and telemetry.
 * A producer-supplied pass flag cannot determine a stopping point. */
export function checkOutcome(r:Outcome,trial:Trial,body:Body,arm:Arm,gain:number|null,
  trained?:Compound,loadTick?:number,denial:Denial=null) {
  const {legs,mode,input}=layout(body,trial,trained);
  const g=r.result;
  if (r.input!==input || r.suite!==trial.suite||r.side!==trial.side||r.index!==trial.index||
      hash(r.initial)!==hash(trial.initial)||r.pass!==(g?.pass??false)||add(r.cost).wall_us<=0||
      (gain===null)!==(denial!==null) || denial!==null&&r.refusal!==denial) throw new Error('trial substitution');
  if (!g) {
    if (r.result!==null || (gain===null?
        'partial' in r || !(denial==='uninformative steering model' ||
         denial==='non-restoring steering response'&&(arm==='Default'||arm==='Gain')):
        !['bends','wrong-bends'].includes(r.suite)||
        !r.refusal||!['ambiguous compound projection','compound projection did not converge'].includes(r.refusal)||
        !('partial' in r)||!fingerprint(r.partial.actions))) throw new Error('false refusal');
    return;
  }
  const ticks=legs?480:150;
  const pass=g.progress>=3 && Math.abs(g.error)<=.07 && Math.abs(g.heading)<=.08 &&
    g.peak<=1.3 && g.force===0 && !g.fallen;
  const projected=arm==='Projected'||arm==='Default';
  const calls=arm==='Fixed'?0:(ticks-g.fallback)*(projected?2:1)+g.fallback;
  if(r.refusal!==null || ![g.trace,g.commands,g.audit.actions].every(fingerprint)||
      g.audit.calls!==calls||g.pass!==pass||g.audit.samples!==ticks||g.audit.fallback!==g.fallback||
      g.audit.diagnostic!==Number(arm!=='Fixed'&&g.fallback>0)||add(g.audit.inference).wall_us<=0||
      typeof g.fallen!=='boolean'||!natural(g.fallback)||g.fallback>ticks||
      (g.firstFallback===null)!==(g.audit.first===null)||
      g.fallback!==(g.firstFallback===null?0:ticks-g.firstFallback)||
      g.firstFallback!==null&&(!natural(g.firstFallback)||g.firstFallback>=ticks)||
      r.suite==='wet'&&(g.firstFallback!==0||g.audit.first!=='terrain')||
      r.suite==='load'&&(loadTick===undefined||g.firstFallback===null||g.firstFallback>loadTick||
        g.firstFallback===loadTick&&g.audit.first!=='payload')||
      ![g.progress,g.error,g.heading].every(Number.isFinite)||
      ![g.peak,g.force,g.rmsM,g.rmsRad,g.slip].every(nonnegative)) {
    throw new Error('invalid task, physics or fallback');
  }
  if(legs) {
    if(!('supportSamples' in g)||g.supportSamples!==(mode==='omitted'?0:ticks)||
       g.supportBypass===undefined||!natural(g.supportBypass)||g.supportBypass>g.supportSamples||
       g.supportBypass<g.fallback&&mode!=='omitted'||
       ![g.qpFailures,g.initialFailures,g.stances,g.slip].every(natural)||
       ![g.peakRatio,g.jointOverS,g.peakUse,g.maxSlipM,g.calibrationUs,g.loadedS,g.slideM].every(nonnegative)||
       !(nonnegative(g.minMu)||g.minMu===null&&g.loadedS===0)) throw new Error('incomplete walker readback');
  } else if(!('split' in g)||![g.split,g.minMu].every(nonnegative)) {
    throw new Error('incomplete wheel readback');
  }
}
