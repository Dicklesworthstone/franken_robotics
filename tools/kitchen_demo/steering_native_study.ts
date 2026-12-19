/** Offline comparison on the original fixed 10 + 50 seed cohort.
 *   bun tools/kitchen_demo/steering_native_study.ts fit NEW_DIR RUST_EXAMPLE
 *   bun tools/kitchen_demo/steering_native_study.ts wheels DIR PANEL_PIN FROM TO
 *   bun tools/kitchen_demo/steering_native_study.ts cold DIR PANEL_PIN RUST_EXAMPLE NEW_DIR
 *   bun tools/kitchen_demo/steering_native_study.ts summary DIR PANEL_PIN
 * [FROM,TO) are cohort indices. Keep the unbounded and limited replays.
 */
import {mkdirSync,readFileSync,writeFileSync} from 'node:fs';
import {join} from 'node:path';
import {acquire, folder, kinds, nativeController, nativePanel, panelBytes, prefixes, readNative, trainNative,
  type Kind, type NativeCheckpoint, type NativePoint, type Source} from './steering_native';
import {wheelAction} from './steering_default';
import {actor, learner, methods, source, type Method} from './steering_orbit';
import {panel} from './steering_orbit_study';
import {breaker, centreline, defect, digest, forward, freeze, project, reload, width,
  type Action, type Body, type Observation} from './steering_policy';
import {bodies, seeds, ticks} from './steering_results';
import {drive, heldOut, native, track} from './steering_study';

type Plant = Awaited<ReturnType<typeof native>>;
type Arm = Kind | Method;
const arms: Arm[]=[...kinds,...methods];
const historical = [seeds,panel.slice(seeds.length)];
const save = (name:string, data:unknown)=>writeFileSync(name,JSON.stringify(data),{flag:'wx'});
const cpu = ()=>{const c=process.cpuUsage();return c.user+c.system;};
export const startClock=()=>({c:cpu(),w:performance.now()});
export function elapsed(t: ReturnType<typeof startClock>){
  return {cpu_us:cpu()-t.c,wall_us:(performance.now()-t.w)*1e3};
}
export function rotated<T>(xs:readonly T[],index:number) {
  const offset=index%xs.length;
  return [...xs.slice(offset),...xs.slice(0,offset)];
}

function fit(plant: Plant,dir:string,binary:string,cohort:number[]) {
  mkdirSync(dir);
  const points:NativePoint[]=[];
  for (const [i,seed] of cohort.entries()) {
    const demos=acquire(plant,seed);
    const training=rotated(kinds,i).map(kind=>trainNative(binary,dir,seed,kind,demos));
    const source=demos.prefix(768).bytes;
    writeFileSync(join(dir,seed+'-source.jsonl'),source,{flag:'wx'});
    save(join(dir,seed+'-costs.json'),{
      collection:prefixes.map(steps=>{
        const {cost,collection,preparation}=demos.prefix(steps);
        return {steps,...cost,collection,preparation};
      }),training,
    });
    points.push(...training.flatMap(r=>r.rows));
  }
  const bytes=panelBytes(points);
  const pin=digest(bytes);
  nativePanel(bytes,pin);
  writeFileSync(join(dir,'native.json'),bytes,{flag:'wx'});
  return {pin,points};
}

export function openPanel(dir:string,pin:string,cohort:readonly number[],expected:readonly Kind[]=kinds){
  const bytes=readFileSync(join(dir,'native.json'));
  const load=nativePanel(bytes,pin);
  const {points}: {points:NativePoint[]} = JSON.parse(bytes.toString());
  const index=new Map(points.map(p=>[[p.seed,p.steps,p.kind].join('/'),p]));
  if (points.length!==cohort.length*expected.length*prefixes.length ||
    new Set(cohort).size!==cohort.length ||
    cohort.some(seed=>prefixes.some(n=>expected.some(m=>!index.has([seed,n,m].join('/')))))) {
    throw new Error('wrong native cohort');
  }
  return (seed:number,steps:number,kind:Kind,input:Source) => {
    const point=index.get([seed,steps,kind].join('/'));
    if (!point || point.source!==digest(input.prefix(steps).bytes)) throw new Error('training input changed');
    return readNative(dir,load,point);
  };
}

export function referenceModels(seed:number,input:Source) {
  const all=Array.from(new Set(methods.map(source)));
  const models=new Map<string,{w:Float64Array; id:string; calls:number}>();
  const costs=[];
  for (const m of rotated(all,seed)) {
    const fit=learner(seed,m);
    for (const [i,clip] of input.data.entries()){
      const steps=(i+1)*12;
      const training=startClock();
      if (m!=='F') fit.update(clip.samples);
      const update=elapsed(training);
      if (!prefixes.includes(steps)){
        costs.push({m,steps,update});
        continue;
      }
      const start=startClock();
      const {id,bytes}=freeze(fit.snapshot());
      const w=reload(bytes,id);
      costs.push({m,steps,update,snapshot:elapsed(start)});
      models.set(m+steps,{id,w,calls:fit.calls()});
    }
  }
  return {costs,get:(m:Method,n:number)=>models.get(source(m)+n)!};
}

const channels=['lateral_m','forward_mps','network_steer','network_throttle','network_brake',
  'command_steer','command_throttle','command_brake','vx_mps','yaw_rate_rad_s','peak_bumper_n','peak_slip'];
const same=(a:number[],b:number[])=>{
  if (!a.every(Number.isFinite) || !b.every(Number.isFinite) || a.length!==b.length) throw new Error('invalid action');
  return Math.max(...a.map((x,i)=>Math.abs(x-b[i]!)));
};
const labels={Schur:'B',Analytic:'B',Literal:'E',Ordinary:'U'} as const;

function auditCheckpoint(checkpoint: NativeCheckpoint, ref:ReturnType<typeof referenceModels>) {
  const {primary,backup}=checkpoint.weights();
  const oracle=ref.get(labels[checkpoint.kind],checkpoint.steps).w;
  const raw=ref.get('R',checkpoint.steps).w;
  let max=0,mirror=0,calls=0;
  for (const y of [0,.01,.11,.41,.92,1.3]) for (const v of [0,.65,.82,1.08]) {
    const x:Observation=[y,v], gx:Observation=[-y,v];
    const a=forward(primary,x), b=forward(primary,gx);
    mirror=Math.max(mirror,defect(a,b));
    max=Math.max(max,same(a,forward(oracle,x)),same(b,forward(oracle,gx)),
      same(forward(backup,x),forward(raw,x)),same(forward(backup,gx),forward(raw,gx)));
    calls+=8;
  }
  if (max>1e-10 || (checkpoint.kind!=='Ordinary' && mirror>1e-10)) throw new Error('readout or backup mismatch');
  // Synthesize a context change between two real calls. The next
  // measured action must come from this same seed and prefix's backup.
  const control=nativeController('ackermann',checkpoint,true);
  const lane=centreline('ackermann'),x:Observation=[-.15,.85];
  control.decide(x,lane);
  const action=control.decide(x,{...lane,sensorY:.01});
  const counts=control.counts();
  if (counts.bypassTick!==1 || counts.backup!==1 || same(action,forward(backup,x))!==0) throw new Error('late fallback');
  return {max,mirror,calls:calls+checkpoint.auditCalls+counts.calls+1,bypassTick:counts.bypassTick,action};
}

export function wheelCases(plant:Plant,body:Body,arm:Arm,limited:boolean,ref:ReturnType<typeof referenceModels>,
  loaded:Map<Kind,NativeCheckpoint>,steps:number) {
  const checkpoint=loaded.get(arm as Kind);
  if (kinds.includes(arm as Kind) && (!checkpoint || checkpoint.steps!==steps || checkpoint.kind!==arm)) {
    throw new Error('missing or substituted native readout');
  }
  const ctrl=checkpoint && nativeController(body,checkpoint,limited);
  const historicalModel=checkpoint?null:ref.get(arm as Method,steps);
  const id=checkpoint?.model ?? historicalModel!.id;
  const backup=checkpoint?.raw ?? ref.get('R',steps).id;
  const oracle=checkpoint && ref.get(labels[checkpoint.kind],steps).w;
  const hidden=new Float64Array(width);
  const trace=new Float64Array(heldOut.length*ticks*channels.length);
  let position=0,calls=0,extra=0,maximum=0;
  const projectAtTest=!checkpoint && actor(arm as Method)==='paired';
  const head=(x:Observation)=>{calls++;return forward(historicalModel!.w,x,hidden);};
  const runs=heldOut.map((start,index)=>{
    let network:Action;
    const outcome=track(plant,body,start,(x,ctx)=>{
      if (breaker(ctx,body)) throw new Error('lost reference context in dry comparison');
      if (ctrl) {
        const step=ctrl.step(x,ctx);
        network=step.network;
        return step.action;
      }
      network=projectAtTest?project(head,x):head(x);
      return limited?wheelAction(network,x[1],1):network;
    },false,ticks,row=>{
      const {input,action,cmd,force,slip}=row;
      const expected=limited?wheelAction(network,input[1],1):network;
      const check=drive(body,expected);
      if (same(action,expected)!==0 || cmd.vx!==check.vx || cmd.omega!==check.omega) {
        throw new Error('command not consumed');
      }
      if (oracle){
        maximum=Math.max(maximum,same(network,forward(oracle,input,hidden)));
        extra++;
      }
      trace.set([...input,...network,...action,cmd.vx,cmd.omega,force,slip],position);
      position+=channels.length;
    });
    return {index,...outcome};
  });
  const counts=ctrl?.counts() ?? {calls,primary:calls,backup:0,bypassTick:null};
  if (maximum>1e-10 || position!==trace.length || counts.calls!==ticks*heldOut.length*(projectAtTest?2:1) ||
      counts.backup!==0 || !trace.every(Number.isFinite)) throw new Error('unmatched steering or missing command');
  const bytes=Buffer.from(trace.buffer);
  return {bytes,result:{body,arm,limited,steps,model:id,backup,counts,extra,maximum,projectAtTest,
    trace:digest(bytes),runs}};
}
type WheelResult=ReturnType<typeof wheelCases>['result'];
type Run=WheelResult['runs'][number];
function delta(a:Run,b:Run){
  return {start:a.index,gained:+(a.pass&&!b.pass),lost:+(!a.pass&&b.pass),
    slipNew:+(a.slip>0 && b.slip===0),slipWorse:+(a.slip>b.slip && b.slip>0),
    previous:b.slip,now:a.slip};
}
type Change=ReturnType<typeof delta> & {steps:number;body:Body;kind:string;limited:boolean;arm:Arm};
export function compareStarts(rows:WheelResult[]) {
  const changes:Change[]=[];
  const xs=new Map<string,WheelResult>();
  for (const r of rows) {
    const key=[r.steps,r.body,r.arm,r.limited].join('/');
    const paired=r.arm==='P'||r.arm==='Q';
    const calls=ticks*heldOut.length*(paired?2:1);
    if (xs.has(key) || !bodies.includes(r.body) || !arms.includes(r.arm) ||
      !prefixes.includes(r.steps) || typeof r.limited!=='boolean' ||
      !Number.isFinite(r.maximum) || r.maximum<0 || r.maximum>1e-10 ||
      r.projectAtTest!==paired || r.counts.calls!==calls || r.counts.primary!==calls ||
      r.counts.backup!==0 || r.counts.bypassTick!==null ||
      r.extra!==(kinds.includes(r.arm as Kind)?ticks*heldOut.length:0) ||
      ![r.model,r.backup].every(id=>/^w:[0-9a-f]{64}$/.test(id)) || !/^[0-9a-f]{64}$/.test(r.trace) ||
      r.runs.length!==heldOut.length || r.runs.some((p,i)=>{
        const pass=p.progress>=3 && Math.abs(p.error)<=.07 && Math.abs(p.heading)<=.08 && p.peak<=1.3 && p.force===0;
        return p.index!==i || p.pass!==pass || ![p.progress,p.error,p.heading].every(Number.isFinite) ||
          ![p.peak,p.force,p.slip,p.minMu,p.split].every(x=>Number.isFinite(x)&&x>=0);
      })) throw new Error('invalid or unmatched steering observations');
    xs.set(key,r);
  }
  for (const steps of prefixes) for (const body of bodies) for (const arm of arms) for(const limited of [false,true]) {
    const read=(m:Arm,l:boolean)=>{
      const row=xs.get([steps,body,m,l].join('/'));
      if (!row) throw new Error('incomplete steering panel');
      return row.runs;
    };
    const current=read(arm,limited);
    const pairs=(a:Run[],b:Run[],kind:string)=>a.forEach((x,i)=>{
      const d=delta(x,b[i]!);
      if (d.gained||d.lost||d.slipNew||d.slipWorse) changes.push({kind,body,arm,steps,limited,...d});
    });
    if (limited) pairs(current,read(arm,false),'limiter');
    if (arm!=='Schur') pairs(read('Schur',limited),current,'schur-minus-arm');
  }
  if (xs.size!==prefixes.length*bodies.length*arms.length*2) throw new Error('unexpected replay');
  return changes;
}

function replay(plant:Plant,dir:string,pin:string,seed:number,cold:boolean){
  const open=openPanel(dir,pin,panel);
  const demos=acquire(plant,seed);
  if (!readFileSync(join(dir,seed+'-source.jsonl')).equals(demos.prefix(768).bytes)) throw new Error('source replay');
  const ref=referenceModels(seed,demos);
  const rows:WheelResult[]=[], audit=[], costs=[];
  const path=join(dir,seed+'-wheels');
  if (!cold) mkdirSync(path);
  for (const steps of prefixes) {
    const loaded=new Map<Kind,NativeCheckpoint>();
    for (const kind of kinds) {
      const start=startClock(), target=open(seed,steps,kind,demos);
      costs.push({steps,kind,stage:'reload',...elapsed(start)});
      const begin=startClock();
      audit.push({steps,kind,...auditCheckpoint(target,ref)});
      costs.push({steps,kind,stage:'audit',...elapsed(begin)});
      loaded.set(kind,target);
    }
    for (const body of bodies) for (const limited of [false,true]) {
      for (const arm of rotated(arms,panel.indexOf(seed)+prefixes.indexOf(steps))) {
        const start=startClock();
        const {bytes,result}=wheelCases(plant,body,arm,limited,ref,loaded,steps);
        costs.push({arm,steps,body,limited,stage:'evaluation-with-audit',...elapsed(start)});
        const name=join(path,rows.length+'.f64le');
        const stamp=startClock();
        if (cold){
          if (!readFileSync(name).equals(bytes)) throw new Error('changed command trace');
        } else writeFileSync(name,bytes,{flag:'wx'});
        costs.push({arm,steps,body,limited,stage:'trace-io',...elapsed(stamp)});
        rows.push(result);
      }
    }
  }
  const observation={pin,seed,channels,starts:heldOut,ticks,commandHz:30,physicsHz:60,gain:1,
    tensors:[['hidden.bias',[16]],['hidden.weight',[16,2]],['output.bias',[3]],['output.weight',[3,16]]],
    audit,rows,changes:compareStarts(rows)};
  if (cold) {
    if (JSON.stringify(observation)!==readFileSync(join(path,'results.json'),'utf8')) throw new Error('changed cold outcomes');
  } else {
    save(join(path,'results.json'),observation);
    save(join(path,'timings.json'),{reference:ref.costs,stages:costs});
  }
  return {seed,digest:digest(JSON.stringify(observation)),cells:rows.length,starts:rows.length*heldOut.length,
    maximum:Math.max(...audit.map(a=>a.max),...rows.map(r=>r.maximum))};
}

function summary(plant:Plant,dir:string,pin:string) {
  openPanel(dir,pin,panel);
  const cohorts=historical.map(cohort=>{
    const cells=new Map<string,{arm:Arm;steps:number;body:Body;limited:boolean;starts:number;pass:number;
      contacts:number;slips:number;peak:number;lost:number;gained:number;newSlip:number;worseSlip:number;
      limiterLoss:number;limiterGain:number;limiterNewSlip:number;limiterWorseSlip:number}>();
    let maximum=0;
    for (const seed of cohort) {
      // Replay every policy on the actual plant. This rechecks the source,
      // weights, raw backup, all consumed twists and measured outcomes.
      // Only summarize the same bytes that were just reproduced.
      const evidence=replay(plant,dir,pin,seed,true);
      const bytes=readFileSync(join(dir,seed+'-wheels','results.json'));
      if (digest(bytes)!==evidence.digest) throw new Error('results changed after verification');
      const result=JSON.parse(bytes.toString());
      if (result.seed!==seed || result.pin!==pin || JSON.stringify(result.starts)!==JSON.stringify(heldOut)) {
        throw new Error('mismatched observation');
      }
      const rows:WheelResult[]=result.rows;
      const changes=compareStarts(rows);
      if (JSON.stringify(changes)!==JSON.stringify(result.changes)) throw new Error('mismatched pair ledger');
      const key=(r:WheelResult|Change)=>[r.steps,r.body,r.arm,r.limited].join('/');
      for (const r of rows) {
        const {steps,body,arm,limited}=r;
        const c=cells.get(key(r))??{steps,body,arm,limited,starts:0,pass:0,contacts:0,slips:0,peak:0,
          lost:0,gained:0,newSlip:0,worseSlip:0,limiterLoss:0,limiterGain:0,limiterNewSlip:0,limiterWorseSlip:0};
        maximum=Math.max(maximum,r.maximum);
        for (const p of r.runs) {
          c.starts++;
          c.pass+=+p.pass;
          c.contacts+=+(p.force>0);
          c.slips+=+(p.slip>0);
          c.peak=Math.max(c.peak,p.slip);
        }
        cells.set(key(r),c);
      }
      for(const d of changes) {
        const c=cells.get(key(d))!;
        if (d.kind==='limiter') {
          c.limiterLoss+=d.lost;c.limiterGain+=d.gained;
          c.limiterNewSlip+=d.slipNew;c.limiterWorseSlip+=d.slipWorse;
        } else {
          c.lost+=d.lost;c.gained+=d.gained;c.newSlip+=d.slipNew;c.worseSlip+=d.slipWorse;
        }
      }
    }
    if (!(maximum<=1e-10) || [...cells.values()].some(c=>c.starts!==cohort.length*20)) {
      throw new Error('wrong cohort size or action discrepancy');
    }
    return {cohort,maximum,cells:[...cells.values()]};
  });
  return {pin,arms,cohorts};
}

// Exercise both sides of the actual process boundary. A failure to start
// the executable or open a file is not evidence of a rejected example.
function rejectChanges(binary:string,dir:string,pin:string,input:Source,seed:number) {
  const lines=input.prefix(12).bytes.toString().trimEnd().split('\n');
  const [start,ticks]=JSON.parse(lines[1]!) as [number[],unknown[][]];
  const rejected:string[]=[];
  for (const [name,index,value,expected] of [
    ['order',0,1,'Context'],['chassis',2,'diff-drive','unverified source lane'],
    ['sensor',5,.01,'Context'],['friction',11,.01,'Context'],
    ['sign',12,[-1,1,1,-1,1],'Context'],['sham',1,[.2,.1,0,0,0],'Supervisor'],
  ] as const) {
    const changed=structuredClone(ticks);
    changed[0]![index]=value;
    const stdin=Buffer.from(lines[0]+'\n'+JSON.stringify([start,changed])+'\n');
    const run=Bun.spawnSync([binary,'schur',join(dir,'reject-'+seed+'-'+name)],
      {stdin,stdout:'pipe',stderr:'pipe'});
    const diagnostic=run.stderr.toString();
    if (run.exitCode!==1 || run.stdout.length || !diagnostic.includes(expected)) {
      throw new Error('expected native rejection for '+name+': '+diagnostic);
    }
    rejected.push(name);
  }
  const bytes=readFileSync(join(dir,'native.json'));
  const {points}:{points:NativePoint[]}=JSON.parse(bytes.toString());
  const point=points.find(p=>p.kind==='Schur' && p.seed===seed && p.steps===12)!;
  const load=nativePanel(bytes,pin);
  const read=(file:string)=>readFileSync(join(folder(dir,seed,point.kind),file));
  const original=load(point,read);
  const zero=original.weights().primary;
  zero.fill(0,3*width);
  const fake=freeze(zero);
  const changed=panelBytes(points.map(p=>p===point?{...p,model:fake.id}:p));
  const forged=nativePanel(changed,digest(changed));
  for (const [name,reason,attempt] of [
    ['backup','head identity',()=>load(point,file=>read(file.replace('12-raw','24-raw')))],
    ['source','source, model',()=>load({...point,source:digest(input.prefix(24).bytes)},read)],
    ['zero','uninformative',()=>forged(point,file=>file==='12.safetensors'?fake.bytes:read(file))],
  ] as const) {
    try { attempt(); }
    catch (error) {
      if (!(error instanceof Error) || !error.message.includes(reason)) throw error;
      rejected.push(name);
      continue;
    }
    throw new Error('undetected model substitution: '+name);
  }
  return rejected;
}

async function main() {
    const [mode,dir,pinOrBinary,a,b]=process.argv.slice(2);
    if (!dir || !pinOrBinary) throw new Error('missing input');
    const plant=await native();
    try {
      if (mode==='summary') {
        console.log(JSON.stringify(summary(plant,dir,pinOrBinary)));
      } else if (mode==='fit') {
        const {pin,points}=fit(plant,dir,pinOrBinary,panel);
        console.log(JSON.stringify({pin,count:points.length}));
      } else if (mode==='wheels') {
        const begin=Number(a),end=Number(b);
        if (!Number.isInteger(begin)||!Number.isInteger(end)||begin<0||begin>=end||end>panel.length) {
          throw new Error('invalid half-open replay range');
        }
        for (const seed of panel.slice(begin,end)) console.log(JSON.stringify(replay(plant,dir,pinOrBinary,seed,false)));
      } else if (mode==='cold' && a && b) {
        const chosen=[panel[0]!,panel.at(-1)!];
        const frozen=openPanel(dir,pinOrBinary,panel);
        const {pin}=fit(plant,b,a,chosen);
        const cold=openPanel(b,pin,chosen);
        for (const seed of chosen) {
          const input=acquire(plant,seed);
          for (const steps of prefixes) for (const kind of kinds) {
            const first=frozen(seed,steps,kind,input), second=cold(seed,steps,kind,input);
            if (first.model!==second.model || first.raw!==second.raw) throw new Error('different cold weights');
          }
          const rejected=rejectChanges(a,b,pin,input,seed);
          console.log(JSON.stringify({...replay(plant,dir,pinOrBinary,seed,true),rejected}));
        }
      } else throw new Error('expected fit, wheels, summary or cold');
    } finally {plant.free?.();}
}

if (import.meta.main) await main();
