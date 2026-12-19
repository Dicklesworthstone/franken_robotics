/** Offline study, frob-orbit-reuse-cost-lffnm. Each command runs in its
 * own E0 envelope. Always supply the pin printed by the previous step.
 *
 * bun tools/kitchen_demo/steering_reuse_study.ts protocol RUST_EXAMPLE
 * ... fit NEW_DIR RUST_EXAMPLE PROTOCOL_PIN
 * ... cold DIR CHOICE_PIN RUST_EXAMPLE
 * ... test DIR CHOICE_PIN BODY SEED_INDEX
 * ... replay DIR CHOICE_PIN BODY SEED_INDEX ORIGINAL_SHARD_PIN
 * Then use steering_reuse_results.ts to verify and reduce the shards.
 * One shard is one seed and body. Files are exclusive, including failures.
 */
import {appendFileSync,mkdirSync,readFileSync,writeFileSync} from 'node:fs';
import {join} from 'node:path';
import {ARCHETYPE_CATALOG} from '../../web/src/kitchen/frankensim_physics';
import {learnCompound} from './steering_compound';
import {steeringPanel} from './steering_default';
import {tugDemonstration} from './steering_lane_study';
import {acquire,folder,kinds,nativePanel,panelBytes,prefixes,readNative,trainNative,
  type NativePoint,type Source,type Timing} from './steering_native';
import {elapsed,rotated,startClock} from './steering_native_study';
import {learner} from './steering_orbit';
import {digest,epochs,forward,freeze,reload} from './steering_policy';
import {add,bodies,checkSplit,choose,cohort,demonstration,hash,methods,nativeKind,protocol,protocolId,
  validation,type Arm,type Body,type Choice,type Cost,type Look} from './steering_reuse';
import {checkOutcome,evaluate,sourceCases,sourceDecision,targetCases,walker,type Denial,
  type Outcome,type Plant,type Systems,type Weights} from './steering_reuse_plant';
import {clipLength} from './steering_results';
import {native} from './steering_study';
import {bindings,setup} from './steering_walk';

const save=(path:string,data:unknown)=>writeFileSync(path,JSON.stringify(data),{flag:'wx'});
const saveBytes=(path:string,data:Buffer)=>writeFileSync(path,data,{flag:'wx'});
const emit=(event:string,fields:object)=>console.log(JSON.stringify({event,...fields}));
const fileId=(path:string)=>digest(readFileSync(path));
const trialDir=(dir:string,seed:number,arm:Arm,steps:number)=>join(dir,[seed,arm,steps].join('-'));
const tag=(seed:number,arm:Arm)=>seed+'/'+arm;
const zero=()=>add();

function provenance(binary:string) {
  const files=['reuse','reuse_plant','reuse_study','reuse_results','lane','lane_study','compound',
    'native','native_study','policy','default','support','orbit','orbit_study','results','study'].map(
      name=>'steering_'+name+'.ts');
  files.push('../../web/src/kitchen/frankensim_physics.ts','../../web/src/kitchen/badas_edge.ts',
    '../../web/src/figures/archetypes.ts','../../web/src/kitchen/patrol_world_family.ts',
    '../../web/src/kitchen/world_models.ts','../../web/static/kitchen/pkg/frob_kitchen_wasm.js',
    '../../web/static/kitchen/pkg/frob_kitchen_wasm_bg.wasm',
    '../../crates/frob-weights/examples/steering_orbit_fit.rs',
    '../../crates/frob-weights/src/steering/orbit.rs','../../crates/frob-learn/src/policy/orbit.rs');
  const wheels=['ackermann','diff-drive'].map(body=>[body,hash(ARCHETYPE_CATALOG[body])]);
  return {protocol,protocolId,binary,wheels,walk:setup({expected:''}),
    hashes:files.map(file=>[file,fileId(join(import.meta.dir,file))])};
}

export function readPinned(path:string,pin:string) {
  const bytes=readFileSync(path);
  if(typeof pin!=='string' || !/^[a-f0-9]{64}$/.test(pin) || digest(bytes)!==pin) {
    throw new Error('changed study artifact '+path);
  }
  return bytes;
}

interface Point {
  model:string; raw:string; source:string; steps:number;
  original:number; virtual:number; features:number; backwards:number; backupForwards:number; backupBackwards:number;
  native?:Timing;
  local?:{setup:Cost;training:Cost;backup:Cost;export:Cost};
}

// Produce each candidate in a new directory. A single invocation writes
// the entire nested prefix through stop. The cold policy pays for every
// invocation so far. The streaming comparison pays for only the last one.
function fitPrefix(root:string,binary:string,input:Source,seed:number,arm:Arm,stop:number) {
  const start=startClock();
  const dir=trialDir(root,seed,arm,stop);
  mkdirSync(dir);
  const kind=nativeKind(arm);
  if(kind) {
    const fit=trainNative(binary,dir,seed,kind,input,stop);
    const points:Point[]=fit.rows.map(t=>({steps:t.steps,model:t.model,raw:t.raw,source:t.source,
      original:t.steps,virtual:t.virtual,features:t.features,backwards:0,backupForwards:t.backup_forwards,
      backupBackwards:t.backup_backwards,native:t}));
    // Parent elapsed already includes waiting on the child. Process CPU
    // excludes it. Include both native user and system CPU from wait4.
    return {points,cost:add(elapsed(start),{cpu_us:fit.cpu_us,wall_us:0}),
      child:{cpu_us:fit.cpu_us,wall_us:fit.elapsed_us}};
  }
  const fixed=arm==='Fixed',raw=arm==='SGD',augment=arm==='Augmented'||arm==='Default';
  if(!fixed&&!raw&&!augment&&arm!=='Tied')throw new Error('unknown SGD arm');
  const fit=learner(seed,fixed?'F':raw?'R':augment?'G':'D');
  const backup=fixed||raw?null:learner(seed,'R');
  const setup=elapsed(start);
  let training=zero(),backupCost=zero(),serialization=zero();
  const points:Point[]=[];
  for (let i=0;i<stop/clipLength;i++) {
    if (!fixed) {
      const t=startClock();
      fit.update(input.data[i]!.samples);
      training=add(training,elapsed(t));
      if (backup) {
        const b=startClock();
        backup.update(input.data[i]!.samples);
        backupCost=add(backupCost,elapsed(b));
      }
    }
    const n=(i+1)*clipLength;
    if (!prefixes.includes(n)) continue;
    const t=startClock(),model=freeze(fit.snapshot()),other=backup?freeze(backup.snapshot()):model;
    saveBytes(join(dir,n+'.safetensors'),model.bytes);
    if(backup)saveBytes(join(dir,n+'-raw.safetensors'),other.bytes);
    serialization=add(serialization,elapsed(t));
    const original=fixed?0:n, virtual=augment?n:0;
    if(fit.calls()!==(original+virtual)*epochs || backup&&backup.calls()!==n*epochs) {
      throw new Error('SGD visit accounting');
    }
    points.push({steps:n,model:model.id,raw:other.id,source:digest(input.prefix(n).bytes),original,virtual,
      features:fit.calls(),backwards:fit.calls(),backupForwards:backup?.calls()??0,backupBackwards:backup?.calls()??0,
      local:{setup,training,backup:backupCost,export:serialization}});
  }
  return {points,cost:elapsed(start),child:zero()};
}

function unpack(dir:string,seed:number,arm:Arm,p:Point,panel?:ReturnType<typeof nativePanel>):Weights {
  const {steps,model,raw,source}=p;
  const root=trialDir(dir,seed,arm,steps);
  const kind=nativeKind(arm);
  if(kind && panel) return readNative(root,panel,{seed,steps,kind,source,model,raw}).weights();
  const path=kind?folder(root,seed,kind):root;
  const read=(other:boolean)=>readFileSync(join(path,steps+(other?'-raw':'')+'.safetensors'));
  if(arm==='Default'&&(steps===96||steps===768)) {
    const bytes=Buffer.from(JSON.stringify({points:[{seed,steps,augment:model,raw}]}));
    return steeringPanel(bytes,digest(bytes))(seed,steps,file=>read(file.includes('-raw-'))).weights();
  }
  const primary=reload(read(false),model);
  return {primary,backup:model===raw?primary:reload(read(true),raw)};
}

interface SourceResult {
  look:Look; point:Point; gain:number|null; denial:Denial; calibrationCalls:number; costs:{
    acquisition:Cost; preparation:Cost; fit:Cost; child:Cost; reload:Cost; calibration:Cost; validation:Cost;
  }; validation:Outcome[];
}
interface State {fits:Cost; tests:Cost; points:Point[]}
function sourceRow(dir:string,binary:string,systems:Systems,seed:number,input:Source,arm:Arm,steps:number,state:State):SourceResult {
  const {points,cost,child}=fitPrefix(dir,binary,input,seed,arm,steps);
  const point=points.at(-1)!;
  if(points.length!==state.points.length+1 || point.steps!==steps ||
    state.points.some((old,i)=>old.model!==points[i]!.model||old.raw!==points[i]!.raw||old.source!==points[i]!.source)) {
    throw new Error('streaming prefix differs from cold fit');
  }
  state.points.push(point);
  const t=startClock(), weights=unpack(dir,seed,arm,point), reload=elapsed(t);
  const c=startClock(), decision=sourceDecision(arm,weights), calibration=elapsed(c);
  const {gain,denial}=decision;
  const validationStart=startClock();
  const results=sourceCases().map(trial=>evaluate(systems,'ackermann',arm,weights,gain,trial,undefined,denial));
  const validationCost=elapsed(validationStart);
  state.fits=add(state.fits,cost);
  state.tests=add(state.tests,reload,calibration,validationCost);
  const data=input.prefix(steps);
  const acquisition=arm==='Fixed'?zero():data.collection;
  const preparation=arm==='Fixed'?zero():data.preparation;
  const shared=add(acquisition,preparation,state.tests);
  const look:Look={seed,arm,steps,source:point.source,model:point.model,raw:point.raw,
    stage:'source',body:'ackermann',split:hash(validation),passes:results.filter(r=>r.pass).length,
    refused:gain===null,cold:add(shared,state.fits),cached:add(shared,cost)};
  return {look,point,...decision,
    costs:{acquisition,preparation,fit:cost,child,reload,calibration,validation:validationCost},validation:results};
}

function seedCurve(dir:string,binary:string,systems:Systems,seed:number,index:number) {
  const input=acquire(systems.plant,seed);
  checkSplit(input.data.map(d=>d.start));
  const rows:SourceResult[]=[];
  const states=new Map<Arm,State>();
  for (const arm of methods) states.set(arm,{fits:zero(),tests:zero(),points:[]});
  let discrepancy=0;
  for (const [i,steps] of prefixes.entries()) {
    for(const arm of rotated(methods,index+i)) {
      rows.push(sourceRow(dir,binary,systems,seed,input,arm,steps,states.get(arm)!));
    }
    const get=(arm:Arm)=>unpack(dir,seed,arm,states.get(arm)!.points.at(-1)!);
    const reference=get('SGD').primary;
    const backup=get('Schur').backup;
    // Independent numerical check across the language boundary, including
    // the raw fallback. No native archive ever substitutes the JS backup.
    for(const trial of validation) {
      const x:[number,number]=[trial[0],trial[2]];
      const a=forward(backup,x), b=forward(reference,x);
      discrepancy=Math.max(discrepancy,...a.map((v,j)=>Math.abs(v-b[j]!)));
    }
    if (!(discrepancy<=1e-10)) throw new Error('backup implementations disagree');
  }
  return {seed,discrepancy,rows};
}

type SeedCurve=ReturnType<typeof seedCurve>;
function measureRoute(plant:Plant) {
  const t=startClock();
  const trace=tugDemonstration(plant,demonstration);
  const acquisition=elapsed(t);
  const f=startClock(), fit=learnCompound(trace);
  const fitCost=elapsed(f);
  return {trace,fit,acquisition,fitCost};
}

function sourcePanel(points:SourceResult[]) {
  const native:NativePoint[]=[];
  for(const {look} of points) {
    const kind=kinds.find(k=>k===look.arm);
    if(kind) {
      const {seed,steps,model,source,raw}=look;
      native.push({seed,steps,kind,model,source,raw});
    }
  }
  const bytes=panelBytes(native);
  return nativePanel(bytes,digest(bytes));
}

interface Decision {
  inputs:ReturnType<typeof provenance>; sources:{seed:number;pin:string}[];
  choices:Choice[]; route:ReturnType<typeof measureRoute>;
}
function fit(dir:string,binary:string,expected:string,systems:Systems):Decision {
  const t=startClock();
  const inputs=provenance(fileId(binary));
  if (hash(inputs)!==expected) throw new Error('protocol not frozen for these inputs');
  mkdirSync(dir);
  const sources=[];
  const looks:Look[]=[];
  for (const [index,seed] of cohort.entries()) {
    const curve=seedCurve(dir,binary,systems,seed,index);
    const pin=hash(curve);
    save(join(dir,seed+'.json'),curve);
    sources.push({seed,pin});
    looks.push(...curve.rows.map(r=>r.look));
    emit('source',{index,seed,rows:curve.rows.length,pin,discrepancy:curve.discrepancy});
  }
  const choices=choose(looks);
  const route=measureRoute(systems.plant);
  const witness=hash(inputs);
  if(witness!==hash(provenance(fileId(binary)))) throw new Error('input drift during fitting');
  const decision={inputs,sources,choices,route};
  save(join(dir,'choices.json'),decision);
  const pin=hash(decision);
  openStudy(dir,pin);
  emit('sealed',{pin,protocol:witness,models:looks.length,count:choices.length,cost:elapsed(t)});
  return decision;
}

function verifyCurve(curve:SeedCurve) {
  const states=new Map<Arm,State>();
  const trials=sourceCases();
  for(const {look,point,gain,denial,calibrationCalls,costs,validation:rows} of curve.rows) {
    const {arm,steps,seed}=look;
    const st=states.get(arm)??{fits:zero(),tests:zero(),points:[] as Point[]};
    st.fits=add(st.fits,costs.fit);
    st.tests=add(st.tests,costs.reload,costs.calibration,costs.validation);
    const common=add(costs.acquisition,costs.preparation,st.tests);
    if (curve.seed!==seed || steps!==prefixes[st.points.length] || steps!==point.steps ||
        point.model!==look.model || point.raw!==look.raw || point.source!==look.source ||
        hash(add(common,st.fits))!==hash(look.cold) || hash(add(common,costs.fit))!==hash(look.cached) ||
        look.refused!==(gain===null) || point.original!==(arm==='Fixed'?0:steps) ||
        calibrationCalls!==((arm==='Default'||arm==='Gain')&&denial!=='uninformative steering model'?2:0) ||
        rows.length!==trials.length || gain!==null&&(!(gain>0&&gain<=3)||!Number.isFinite(gain)) ||
        look.passes!==rows.filter(r=>r.pass).length) throw new Error('unverified validation or prefix');
    rows.forEach((r,i)=>checkOutcome(r,trials[i]!,'ackermann',arm,gain,undefined,undefined,denial));
    st.points.push(point);
    states.set(arm,st);
  }
  if(!Number.isFinite(curve.discrepancy)||!(curve.discrepancy>=0 && curve.discrepancy<=1e-10)) {
    throw new Error('backup parity');
  }
}

export function openStudy(dir:string,pin:string) {
  const sealed:Decision=JSON.parse(readPinned(join(dir,'choices.json'),pin).toString());
  if (hash(sealed.inputs)!==hash(provenance(sealed.inputs.binary)) ||
      sealed.sources.length!==cohort.length || hash(learnCompound(sealed.route.trace))!==hash(sealed.route.fit)) {
    throw new Error('wrong build, protocol or learned trajectory');
  }
  const points:SourceResult[]=sealed.sources.flatMap(({seed,pin},index)=>{
    if(seed!==cohort[index])throw new Error('wrong source seed');
    const curve:SeedCurve=JSON.parse(readPinned(join(dir,seed+'.json'),pin).toString());
    if(curve.seed!==seed)throw new Error('swapped source');
    verifyCurve(curve);
    return curve.rows;
  });
  const choices=choose(points.map(p=>p.look));
  if(hash(choices)!==hash(sealed.choices))throw new Error('changed source selection');
  const panel=sourcePanel(points);
  const byId=new Map(points.map(p=>[tag(p.look.seed,p.look.arm)+'/'+p.look.steps,p]));
  function point(seed:number,arm:Arm,steps:number) {
    const r=byId.get(tag(seed,arm)+'/'+steps);
    if(!r)throw new Error('unknown study point');
    return r;
  }
  function load(seed:number,arm:Arm,steps:number) {
    const sample=point(seed,arm,steps);
    // A source refusal has no executable policy. Verify both pinned
    // archives and the refusal instead of constructing a controller.
    const flat=sample.denial==='uninformative steering model';
    const weights=unpack(dir,seed,arm,sample.point,flat?undefined:panel);
    if(flat && sourceDecision(arm,weights).denial!==sample.denial) throw new Error('false source refusal');
    // The destination sees the stored source gain. No gain fitting,
    // threshold change or checkpoint choice can use target observations.
    return {weights,gain:sample.gain,denial:sample.denial};
  }
  return {sealed,choices,point,load,pin};
}
export type Study=ReturnType<typeof openStudy>;

// The replay excludes only clock readings. The identity includes every
// command, state, fallback, physical counter and refusal in order.
export function observations(rows:Outcome[]) {
  return hash(rows.map(({cost,...r})=>{
    const {result,...identity}=r;
    if(!result) return 'partial' in r?{...identity,partial:{...r.partial,inference:undefined}}:identity;
    return {...identity,result:{...result,calibrationUs:undefined,audit:{...result.audit,inference:undefined}}};
  }));
}

function verifyCold(dir:string,pin:string,binary:string,systems:Systems) {
  const study=openStudy(dir,pin);
  if(fileId(binary)!==study.sealed.inputs.binary)throw new Error('different training executable');
  const root=join(dir,'cold');
  mkdirSync(root);
  const route=measureRoute(systems.plant);
  if(hash(route.trace)!==hash(study.sealed.route.trace)||hash(route.fit)!==hash(study.sealed.route.fit)) {
    throw new Error('changed tug demonstration');
  }
  const proofs=[];
  const runs=[];
  for(const index of [0,cohort.length-1]) {
    const seed=cohort[index]!;
    const curve=seedCurve(root,binary,systems,seed,index);
    verifyCurve(curve);
    const comparison=curve.rows.map(r=>{
      const {arm,steps,model,raw,source}=r.look;
      const prior=study.point(seed,arm,steps);
      const observed=observations(r.validation);
      if(prior.look.model!==model || prior.look.raw!==raw || prior.look.source!==source ||
          observed!==observations(prior.validation) || prior.gain!==r.gain) {
        throw new Error('cold checkpoint or action drift');
      }
      return {seed,arm,steps,model,raw,source,observed};
    });
    proofs.push(...comparison);
    save(join(root,seed+'.json'),curve);
    runs.push({seed,pin:hash(curve)});
  }
  const receipt={pin,proofs,route,runs};
  save(join(root,'replay.json'),receipt);
  emit('cold',{pin,hash:hash(receipt),count:proofs.length});
}

export function verifyColdReplay(dir:string,study:Study,pin:string) {
  const root=join(dir,'cold');
  const cold=JSON.parse(readPinned(join(root,'replay.json'),pin).toString());
  if(cold.pin!==study.pin||hash(cold.route.trace)!==hash(study.sealed.route.trace)||
      hash(cold.route.fit)!==hash(study.sealed.route.fit)||cold.runs.length!==2) throw new Error('wrong cold replay');
  let checked=0;
  for (const [i,seed] of [cohort[0],cohort.at(-1)!].entries()) {
    const run=cold.runs[i];
    if(run.seed!==seed) throw new Error('wrong replay seed');
    const curve:SeedCurve=JSON.parse(readPinned(join(root,seed+'.json'),run.pin).toString());
    verifyCurve(curve);
    if(curve.seed!==seed||curve.rows.length!==methods.length*prefixes.length)throw new Error('incomplete replay');
    for(const row of curve.rows) {
      const {arm,steps,model,raw,source}=row.look;
      const original=study.point(seed,arm,steps);
      const observed=observations(row.validation);
      unpack(root,seed,arm,row.point);
      if(original.look.model!==model||original.look.raw!==raw||original.look.source!==source||
          observed!==observations(original.validation)||original.gain!==row.gain||
          hash({seed,arm,steps,model,raw,source,observed})!==hash(cold.proofs[checked++])) {
        throw new Error('invalid replay evidence');
      }
    }
  }
  if(checked!==cold.proofs.length) throw new Error('extra replay');
  return checked;
}

export function shardPath(dir:string,body:Body,seed:number,replay=false) {
  return join(dir,[body,seed,replay?'replay':'test'].join('-')+'.jsonl');
}

function runPoint(study:Study,systems:Systems,body:Body,choice:Choice,steps:number) {
  const {arm,seed}=choice;
  const t=startClock();
  const {weights,gain,denial}=study.load(seed,arm,steps);
  const reload=elapsed(t);
  const {look}=study.point(seed,arm,steps);
  const tests=targetCases(body,choice.steps===steps);
  const rows=tests.map(trial=>evaluate(systems,body,arm,weights,gain,trial,study.sealed.route.fit.curve,denial));
  return {seed,body,arm,steps,model:look.model,raw:look.raw,gain,reload,rows,actions:observations(rows)};
}
export type Result=ReturnType<typeof runPoint>;

export function readShard(bytes:Buffer,study:Study,body:Body,seed:number) {
  const [first,...events]=bytes.toString().trimEnd().split('\n');
  const header=JSON.parse(first!);
  if(header.pin!==study.pin||header.seed!==seed||header.body!==body ||
      events.length!==methods.length*prefixes.length)throw new Error('incomplete shard');
  const seen=new Set<string>();
  const rows:Result[]=events.map(line=>JSON.parse(line));
  for(const result of rows) {
    const {arm,steps}=result;
    const {look,gain,denial}=study.point(seed,arm,steps);
    const key=arm+'/'+steps;
    const selected=study.choices.find(c=>c.seed===seed&&c.arm===arm)!.steps===steps;
    const tests=targetCases(body,selected);
    if(result.seed!==seed||result.body!==body||result.model!==look.model||result.raw!==look.raw||
       result.gain!==gain||seen.has(key)||result.rows.length!==tests.length||
       result.actions!==observations(result.rows)||add(result.reload).wall_us<=0) throw new Error('wrong shard identity');
    seen.add(key);
    for(const [i,r] of result.rows.entries()) {
      checkOutcome(r,tests[i]!,body,arm,gain,study.sealed.route.fit.curve,study.sealed.inputs.walk.loadTick,denial);
    }
  }
  return rows;
}

function shard(dir:string,pin:string,body:Body,index:number,systems:Systems,original?:string) {
  const seed=cohort[index]!;
  if(!seed||!bodies.includes(body)||!Number.isInteger(index)) throw new Error('unknown task');
  const t=startClock(), study=openStudy(dir,pin);
  if(original && index!==0 && index!==cohort.length-1) throw new Error('not a replay seed');
  const previous=original?readShard(readPinned(shardPath(dir,body,seed),original),study,body,seed):null;
  const file=shardPath(dir,body,seed,!!original);
  writeFileSync(file,JSON.stringify({pin,body,seed,original})+'\n',{flag:'wx'});
  let n=0, starts=0, refusals=0;
  for(const [i,steps] of prefixes.entries()) {
    for(const arm of rotated(methods,index+i+bodies.indexOf(body))) {
      const choice=study.choices.find(c=>c.arm===arm&&c.seed===seed)!;
      const result=runPoint(study,systems,body,choice,steps);
      appendFileSync(file,JSON.stringify(result)+'\n');
      if(previous && previous[n]!.actions!==result.actions) {
        throw new Error('target state or action drift '+tag(seed,arm)+'/'+steps);
      }
      n++;
      starts+=result.rows.length;
      refusals+=result.rows.filter(r=>r.refusal).length;
    }
    emit('prefix',{body,seed,steps,n,starts,refusals,cost:elapsed(t)});
  }
  const bytes=readFileSync(file);
  readShard(bytes,study,body,seed);
  if(hash(provenance(study.sealed.inputs.binary))!==hash(study.sealed.inputs))throw new Error('code drift');
  emit(original?'replay':'test',{pin,body,seed,n,starts,refusals,hash:digest(bytes),cost:elapsed(t)});
}

if(import.meta.main) {
  const [task,...args]=Bun.argv.slice(2);
  const [dir,pin,arg,index,original]=args;
  if(task==='protocol' && args.length===1) {
    const inputs=provenance(fileId(dir!));
    emit('protocol',{pin:hash(inputs),inputs});
  } else {
    if(!dir || !pin || !arg)throw new Error('missing directory, pin or executable');
    const t=startClock(),plant=await native();
    try {
      const systems:Systems={plant,protocol:setup({expected:''})};
      if((task==='fit'||task==='cold') && args.length===3) {
        if(task==='fit') fit(dir,pin,arg,systems);
        else verifyCold(dir,pin,arg,systems);
      } else if((task==='test'&&args.length===4||task==='replay'&&args.length===5)&&
          bodies.includes(arg as Body)&&index!==undefined&&/^(0|[1-9][0-9]*)$/.test(index)) {
        if (task==='replay'&&!original)throw new Error('missing replay pin');
        if(walker(arg as Body))systems.world=await bindings();
        emit('setup',{task,arg,index,cost:elapsed(t)});
        shard(dir,pin,arg as Body,Number(index),systems,original);
      } else throw new Error('invalid operation');
    } finally {plant.free?.();}
  }
}
