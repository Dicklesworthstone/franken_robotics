/** Offline, one robot on a bare floor. Run with Bun from the checkout.
 *   contact_turns.ts capture NEW_DIR [--paired]
 *   contact_turns.ts replay DIR PIN
 * No estimator or policy is given the scoring stream. */
import assert from 'node:assert/strict';
import {mkdirSync,readFileSync,writeFileSync} from 'node:fs';
import {join} from 'node:path';
import type {KitchenWorldBindings} from '../../web/src/kitchen/frankensim_world';
import {WorldFleet,WORLD_SETTLE_S,WORLD_SUBSTEP_S as dt} from '../../web/src/kitchen/world_fleet';
import {worldRobotModels} from '../../web/src/kitchen/world_models';
import {gravity,observe,solvedStep,switchN,type Observation,type SolvedStep} from './contact_sensors';
import {digest} from './steering_policy';
import {bindings} from './steering_walk';
import type {Walker} from './steering_support';

const patch={id:'spill',bounds:[9,11,13,15],mu:.28,outer:.03,width:.06,smooth:true} as const;
const models=worldRobotModels();
export interface Turn {
  body:Walker;
  yaw:number;
  wet:boolean;
  loaded:boolean;
  side:1|-1;
  dilation:1|2;
}

export function cases(paired:boolean) {
  const turns:Turn[]=[];
  for(const body of ['g1','optimus'] as const) for(const yaw of [0,Math.PI/4]) {
    for(const wet of [false,true]) for(const loaded of [false,true]) {
      for(const side of [1,-1] as const) for(const dilation of [1,2] as const) {
        if (paired || (side===1 && dilation===1)) turns.push({body,yaw,wet,loaded,side,dilation});
      }
    }
  }
  return turns;
}

export function key(c:Turn) {
  return [c.body,c.yaw===0?'0':'45',c.wet?'wet':'dry',c.loaded?'load':'free',
    c.side===1?'left':'right',c.dilation].join('-');
}

// exp(T ξ) = exp((d T) (ξ/d)). The nominal endpoint is common.
// The gait, torque, contact state and physical wall time need not agree.
export function command(c:Turn) {
  return {steps:1250*c.dilation,vx:.18/c.dilation,wz:c.side*.33/c.dilation,
    loadAfter:c.loaded?250*c.dilation:null};
}

function base(s:SolvedStep) {
  return {endS:s.time,pose:Array.from(s.q.subarray(0,7)),velocity:Array.from(s.v.subarray(0,3))};
}

export function drive(b:KitchenWorldBindings,c:Turn) {
  const {body,yaw}=c, {steps,vx,wz,loadAfter}=command(c);
  let pending:SolvedStep|undefined, maxForceResidualN=0;
  const fleet=new WorldFleet(b,models,null,{torqueReadback:true,slipReadback:true,
    floorZones:c.wet?[patch]:[]},(world,id,kind,span)=>{
    if (pending || id!==body || kind!==body || !(Math.abs(span-dt)<1e-9)) throw new Error('unexpected native step');
    const {step,maxResidualN}=solvedStep(world,id,body);
    maxForceResidualN=Math.max(maxForceResidualN,maxResidualN);
    pending=step;
  });
  function advance() {
    fleet.step(dt);
    const now=pending;
    pending=undefined;
    if (!now || fleet.builds!==1 || fleet.timeS!==now.time) throw new Error('missing or stale native step');
    return now;
  }
  try {
    fleet.sync([{id:body,archetype:body,x:10,y:12,yaw}],[]);
    // First post-settle sample supplies v(t0) for the initial interval.
    let previous=advance();
    const start=fleet.read(body);
    assert(start && !start.fallen && Math.abs(previous.time-WORLD_SETTLE_S-dt)<1e-9);
    const initial=base(previous), samples:Observation[]=[], truth=[];
    let staleOn=0,staleOff=0,maxPhaseErrorN=0,maxLagResidualN=0;
    let firstFallS:number|null=null;
    fleet.command(body,vx,0,wz);
    for(let i=0;i<steps;i++) {
      if(i===loadAfter) fleet.payload(body,1.2,.12);
      const now=advance(), sample=observe(previous,now), r=fleet.read(body);
      assert(r && r.controller.feet.length===2,'missing foot telemetry');
      const controllerN=r.controller.feet.map(f=>f.fz);
      for(const [j,n] of controllerN.entries()) {
        maxLagResidualN=Math.max(maxLagResidualN,Math.abs(n-previous.fz[j]!));
        maxPhaseErrorN=Math.max(maxPhaseErrorN,Math.abs(n-now.fz[j]!));
        if ((n>switchN)!==sample.switches[j]) {
          if(n>switchN) staleOn++; else staleOff++;
        }
      }
      if(r.fallen)firstFallS??=(i+1)*dt;
      samples.push(sample);
      truth.push({...base(now),controllerN,fallen:r.fallen});
      previous=now;
    }
    assert(maxLagResidualN<=1e-8,'unexpected controller sampling phase');
    const last=fleet.read(body);
    assert(last?.slip && last.torque,'missing physical readback');
    const dx=last.station[0]-start.station[0],dy=last.station[1]-start.station[1];
    const x=Math.cos(yaw)*dx+Math.sin(yaw)*dy,y=Math.cos(yaw)*dy-Math.sin(yaw)*dx;
    const theta=steps*dt*wz, radius=vx/wz, turn=last.yaw-start.yaw-theta;
    const metrics={maxForceResidualN,maxLagResidualN,maxPhaseErrorN,staleOn,staleOff,firstFallS,
      slips:last.slip.slips,slideM:last.slip.slideM,qpFailures:last.controller.qpFailures-start.controller.qpFailures,
      jointOverS:Object.values(last.torque).reduce((n,j)=>n+j.overS,0),
      stationErrorM:Math.hypot(x-radius*Math.sin(theta),y-radius*(1-Math.cos(theta))),
      yawErrorRad:Math.abs(Math.atan2(Math.sin(turn),Math.cos(turn)))};
    assert(Object.values(metrics).every(v=>v===null || Number.isFinite(v)),'invalid turn metrics');
    return {sensors:{layout:previous.layout,dt,switchN,samples},truth:{initial,steps:truth},metrics};
  } finally {fleet.dispose()}
}

function sources() {
  const paths=['contact_turns.ts','contact_sensors.ts','steering_walk.ts','steering_policy.ts',
    '../../web/src/kitchen/world_fleet.ts','../../web/src/kitchen/frankensim_world.ts',
    '../../web/static/kitchen/world/frob_kitchen_world.js','../../web/static/kitchen/world/frob_kitchen_world_bg.wasm'];
  return {files:paths.map(path=>[path,digest(readFileSync(join(import.meta.dir,path)))]),
    models:digest(JSON.stringify(models)),dt,switchN,gravity,patch};
}

function pinned(path:string,pin:string) {
  const bytes=readFileSync(path);
  if(digest(bytes)!==pin) throw new Error('digest mismatch for '+path);
  return bytes;
}

function readJson(path:string,pin:string) {
  const bytes=pinned(path,pin);
  try {return JSON.parse(bytes.toString());}
  catch(cause) {throw new Error('invalid recording '+path,{cause});}
}

function panel(dir:string,pin:string) {
  const data: {paired:boolean;source:ReturnType<typeof sources>;runs:Record<string,{sensors:string}>} =
    readJson(join(dir,'turns.json'),pin);
  assert(typeof data.paired==='boolean');
  assert.deepEqual(data.source,sources(),'changed turn sources');
  assert.deepEqual(Object.keys(data.runs),cases(data.paired).map(key),'incomplete turn panel');
  return data;
}

/** Load the recorded inputs without opening a truth file. */
export function readSensors(dir:string,pin:string,name:string):ReturnType<typeof drive>['sensors'] {
  const {runs}=panel(dir,pin);
  if(!Object.hasOwn(runs,name))throw new Error('unknown turn');
  const run=runs[name];
  assert(run);
  return readJson(join(dir,name+'.sensors.json'),run.sensors);
}

async function run(dir:string,mode:boolean|string) {
  const paired=typeof mode==='boolean'?mode:panel(dir,mode).paired;
  const b=await bindings();
  if(typeof mode==='boolean')mkdirSync(dir);
  const source=sources();
  function stream(name:string,data:unknown) {
    const path=join(dir,name+'.json'), content=JSON.stringify(data), id=digest(content);
    if(typeof mode==='boolean')writeFileSync(path,content,{flag:'wx'});
    else pinned(path,id);
    return id;
  }
  const runs=Object.fromEntries(cases(paired).map(c=>{
    const name=key(c), {sensors,truth,metrics}=drive(b,c);
    const entry={turn:c,command:command(c),metrics,
      sensors:stream(name+'.sensors',sensors),truth:stream(name+'.truth',truth)};
    console.log(JSON.stringify({name,...entry}));
    return [name,entry];
  }));
  const pin=stream('turns',{paired,source,runs});
  if(typeof mode==='string')assert.equal(pin,mode);
  console.log(JSON.stringify({pin,turns:Object.keys(runs).length}));
}

if(import.meta.main){
  const [op,dir,arg,...extra]=process.argv.slice(2);
  if(op==='capture' && dir && (arg===undefined || arg==='--paired') && !extra.length)await run(dir,arg==='--paired');
  else if(op==='replay' && dir && arg && !extra.length)await run(dir,arg);
  else throw new Error('Use capture NEW_DIR [--paired] or replay DIR PIN');
}
