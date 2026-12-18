/** bun tools/kitchen_demo/steering_sign_study.ts wheels NEW_DIR
 * bun tools/kitchen_demo/steering_sign_study.ts replay DIR PIN
 * bun tools/kitchen_demo/steering_sign_study.ts walk DIR PIN FROM TO
 * FROM and TO are seed indices in [0,48], excluding TO. */
import assert from 'node:assert/strict';
import {mkdirSync,readFileSync,writeFileSync} from 'node:fs';
import {join} from 'node:path';
import {arm,atBudget,byMethod,compare,cost,methods,optimizer,panel,prefixes,usesBackup,type Method,type Row} from './steering_sign';
import {breaker,centreline,defect,digest,epochs,forward,freeze,project,reload,rng,type Observation,type Sample} from './steering_policy';
import {bodies,clipLength,tests,ticks} from './steering_results';
import {audit,controller,native,teacher,track,validateSplit} from './steering_study';
import {bindings,verify,walk,type Trial} from './steering_walk';

type Plant = Awaited<ReturnType<typeof native>>;
type Start = Parameters<typeof track>[2];
const cpu = () => {const t=process.cpuUsage(); return t.user+t.system};
const hash = (x:unknown) => digest(JSON.stringify(x));
const random = rng(5414729);
const starts = Array.from({length:tests/2},():Start=>[.1+.8*random(),-.32+.64*random(),random()])
  .flatMap(([y,a,v]):Start[]=>[[y,a,v],[-y,-a,v]]);
const file = (dir:string,id:string) => join(dir,id.slice(2)+'.safetensors');
const rotate = (i:number) => methods.slice(i%methods.length).concat(methods.slice(0,i%methods.length));

function score(env:Plant,m:Method,w:Float64Array,raw:Float64Array) {
  let calls=0;
  const before=cpu();
  const passed = bodies.map(body=>{
    const a=controller(w,arm(m),body,raw);
    const runs=starts.map(s=>track(env,body,s,a.decide));
    assert.equal(a.counts().fallback,0);
    calls+=a.counts().calls;
    return runs.filter(r=>r.pass).length;
  });
  const evalUs=cpu()-before;
  // These extra audits are outside every arm's budget.
  const predict=(x:Observation)=>m==='P'?project(z=>forward(w,z),x):forward(w,x);
  const residual=Math.max(...starts.map(([y,,v])=>defect(predict([y,v]),predict([-y,v]))));
  if (usesBackup(m)) for (const body of bodies) {
    const a=controller(w,arm(m),body,raw);
    const wet=track(env,body,starts[0]!, (x,ctx)=>{
      assert.equal(breaker(ctx,body),'terrain');
      const action=a.decide(x,ctx);
      assert.deepEqual(action,forward(raw,x));
      return action;
    },true);
    assert.equal(a.counts().fallback,ticks);
    assert(Number.isFinite(wet.slip));
  }
  return {passed,calls,evalUs,defect:residual};
}

// The 64-clip trainer is source-pinned by the walker archives. Draw the
// same starts here and collect only this study's shorter native prefix.
export function signClips(env:Plant,seed:number) {
  const draw=rng(seed ^ 0x93cf0);
  const train=Array.from({length:prefixes.at(-1)!},():Start=>
    [1.8*(draw()-.5),.7*(draw()-.5),1.1*draw()]);
  validateSplit(train,starts);
  const begin=cpu();
  return train.map(start=>{
    const samples:Sample[]=[];
    const run=track(env,'ackermann',start,input=>{
      const label=teacher(input);
      samples.push({input,label});
      return label;
    },false,clipLength);
    assert(run.split===0 && run.force===0,'asymmetric training trajectory');
    return {start,samples,cpu_us:cpu()-begin};
  });
}

function fit(env:Plant,seed:number,index:number,archives:Map<string,Buffer>) {
  const demos=signClips(env,seed);
  const fitUs=byMethod(()=>0),reloadUs=byMethod(()=>0);
  const learners=byMethod(m=>{
    if(m==='P')return null;
    const t=cpu(),a=optimizer(seed,m);
    fitUs[m]+=cpu()-t;
    return a;
  });
  const row:Row=byMethod(()=>[]);
  for (const [i,clip] of demos.entries()) {
    const clips=i+1, order=rotate(index+i);
    for (const m of order) {
      const learner=learners[m];
      if (!learner || m==='F') continue;
      const t=cpu();
      learner.update(clip.samples);
      fitUs[m]+=cpu()-t;
    }
    if (!prefixes.includes(clips)) continue;
    const heads=byMethod(m=>{
      const learner=learners[m];
      if(!learner)return null;
      const t=cpu(),model=freeze(learner.snapshot()),w=reload(model.bytes,model.id);
      reloadUs[m]+=cpu()-t;
      archives.set(model.id,model.bytes);
      return {id:model.id,w};
    });
    const raw=heads.R;
    assert(raw,'missing fallback head');
    for (const m of order) {
      const source=m==='P'?'A':m, head=heads[source]!;
      const result=score(env,m,head.w,raw.w),prev=row[m].at(-1);
      // Acquire the shared native clips once. Include raw backup fitting
      // and in-memory export + reload. Disk writes happen after scoring.
      const charge=(us:Record<Method,number>)=>us[source]+(usesBackup(m)?us.R:0);
      row[m].push({seed,clips,id:head.id,passed:result.passed,defect:result.defect,
        acquireUs:clip.cpu_us,fitUs:charge(fitUs),reloadUs:charge(reloadUs),
        calls:(prev?.calls??0)+result.calls,evalUs:(prev?.evalUs??0)+result.evalUs});
    }
  }
  return row;
}

function work(rows:Row[]) {
  return byMethod(m=>{
    const steps=prefixes.at(-1)!*clipLength, mirrors=m==='A'||m==='P'?steps:0;
    const paths=Number(usesBackup(m))+Number(m!=='L' && m!=='F');
    const views=epochs*(steps*paths+mirrors);
    return {steps,mirrors,rawBackup:usesBackup(m),scalarFitSamples:m==='L'?steps:0,
      sgdForward:views,sgdBackward:views,updates:epochs*prefixes.at(-1)!*paths,
      evalCalls:rows[0]?.[m].at(-1)?.calls,meanCpuUs:rows.reduce((v,r)=>v+cost(r[m].at(-1)!),0)/rows.length};
  });
}

// Capture ordered pair IDs, both observations and all four actions. A
// maximum alone cannot distinguish two different equivariant policies.
export function measurePairs(bytes:Buffer,id:string) {
  const w=reload(bytes,id),events:object[]=[];
  const result=audit(w,'paired',event=>events.push(event));
  assert.throws(()=>audit(w,'raw'),/bypassed/);
  const trace=hash({id,precision:'f64',mode:'paired',context:centreline('ackermann'),events});
  return {id,trace,...result};
}

type Measurement=ReturnType<typeof measurePairs>;
const untimedId=(rows:Row[])=>hash(rows.map(r=>byMethod(m=>r[m].map(({seed,clips,id,passed,defect})=>
  ({seed,clips,id,passed,defect})))));

async function wheels(dir:string) {
  mkdirSync(dir);
  const env=await native();
  try {
    const ceiling=bodies.map(b=>starts.filter(s=>track(env,b,s,teacher).pass).length);
    const constant=bodies.map(b=>starts.filter(s=>track(env,b,s,()=>[0,.8,0]).pass).length);
    assert(constant.every((n,i)=>n<ceiling[i]!));
    fit(env,2781,0,new Map());
    const archives=new Map<string,Buffer>();
    const rows=panel.map((seed,i)=>fit(env,seed,i,archives));
    const results=compare(rows);
    const untimed=untimedId(rows);
    for(const [id,bytes] of archives) writeFileSync(file(dir,id),bytes,{flag:'wx'});
    const paired=rows.flatMap(row=>row.P.map(({id})=>measurePairs(readFileSync(file(dir,id)),id)));
    const data=JSON.stringify({costVersion:2,starts,rows,paired,untimed,ceiling,constant});
    writeFileSync(join(dir,'panel.json'),data,{flag:'wx'});
    return {pin:digest(data),untimed,ceiling,constant,work:work(rows),results};
  } finally { env.free?.(); }
}

function readPanel(dir:string,pin:string) {
  const bytes=readFileSync(join(dir,'panel.json'));
  if(digest(bytes)!==pin)throw new Error('changed steering panel');
  let data:{costVersion?:number;starts:Start[];rows:Row[];paired:Measurement[];untimed:string};
  try { data=JSON.parse(bytes.toString()); }
  catch (cause) { throw new Error('invalid steering panel',{cause}); }
  if(hash(data.starts)!==hash(starts))throw new Error('changed starts');
  const rows:Row[]=data.rows;
  // Old pinned panels charged the raw fit and reload to A as well as
  // P. Recover the standalone A times without changing any saved file.
  if(data.costVersion===undefined) {
    for(const r of rows) for(const [j,a] of r.A.entries()) {
      const raw=r.R[j];
      assert(raw,'missing raw backup');
      a.fitUs-=raw.fitUs;
      a.reloadUs-=raw.reloadUs;
    }
  } else if(data.costVersion!==2) throw new Error('unknown steering costs');
  compare(rows);
  assert.equal(untimedId(rows),data.untimed,'changed checkpoint results');
  return data;
}

export function openPanel(dir:string,pin:string) {
  return readPanel(dir,pin).rows;
}

// A separate process has no trained heads in memory. Re-run the actual
// dry drives and spill checks, without fitting or reusing the timed scores.
async function replay(dir:string,pin:string) {
  const {rows,paired,untimed}=readPanel(dir,pin);
  assert.equal(paired.length,rows.length*prefixes.length);
  const bytes=(id:string)=>readFileSync(file(dir,id));
  const env=await native();
  let pairs=0,rawMax=0,projectedMax=0,projectedCalls=0,drives=0;
  try {
    for(const row of rows) for(const [j,p] of row.P.entries()) {
      const measured=measurePairs(bytes(p.id),p.id);
      assert.deepEqual(measured,paired[pairs++],'paired trace or measured defect changed');
      rawMax=Math.max(rawMax,measured.rawMax);
      projectedMax=Math.max(projectedMax,measured.projectedMax);
      projectedCalls+=measured.projected_calls;
      const backup=row.R[j];
      assert(backup);
      const raw=reload(bytes(backup.id),backup.id);
      for(const m of methods) {
        const current=row[m][j];
        assert(current);
        const result=score(env,m,reload(bytes(current.id),current.id),raw);
        assert.deepEqual(result.passed,current.passed,'changed wheel outcomes');
        assert.equal(result.defect,current.defect,'changed start defect');
        assert.equal(result.calls,current.calls-(row[m][j-1]?.calls??0),'changed forward count');
        drives+=starts.length*bodies.length;
      }
    }
    return {pin,untimed,drives,heads:pairs,rawMax,projectedMax,projectedCalls};
  } finally {env.free?.()}
}

// Make every selection before observing either target body. Reuse an
// identical trial across budgets, never a raw fallback from a later fit.
export function transfer(rows:Row[],from:number,to:number) {
  if(!Number.isInteger(from)||!Number.isInteger(to)||from<0||to>panel.length||from>=to)throw new Error('invalid seed range');
  const trials:{m:Method;trial:Trial}[]=[];
  const indices=new Map<string,number>();
  const choices=[];
  for(let i=from;i<to;i++) for(const m of methods) for(const clips of [1,8]){
    const j=prefixes.indexOf(clips), row=rows[i]!, point=row[m][j]!;
    const cap=cost(row.A[j]!), selected=atBudget(row[m],cap,clips);
    for(const body of ['g1','optimus'] as const) {
      const schedule=(p:typeof point)=>{
        const key=[i,m,p.clips,body].join('/');
        const existing=indices.get(key);
        if(existing!==undefined)return existing;
        const raw=row.R[prefixes.indexOf(p.clips)]?.id;
        assert(raw,'missing fallback identity');
        const index=trials.length;
        trials.push({m,trial:{body,seed:p.seed,steps:p.clips*clipLength,start:i%8,arm:arm(m),
          condition:'dry',frame:'support',model:p.id,raw}});
        indices.set(key,index);
        return index;
      };
      choices.push({body,m,seed:point.seed,steps:clips*clipLength,cap,
        experience:schedule(point),wheelCpu:selected?schedule(selected):null});
    }
  }
  return {trials,choices};
}

async function walkers(dir:string,pin:string,from:number,to:number) {
  const {trials,choices}=transfer(openPanel(dir,pin),from,to);
  const heads=new Map<string,Float64Array>();
  for(const {trial} of trials) for(const id of [trial.model,trial.raw]) {
    assert(id,'missing model identity');
    if(!heads.has(id))heads.set(id,reload(readFileSync(file(dir,id)),id));
  }
  const b=await bindings();
  const outcomes=trials.map(({m,trial})=>({m,...verify(walk(b,trial,heads),trial,heads)}));
  const replay=(index:number)=>{
    const run=outcomes[index];
    assert(run,'missing walker replay');
    return run;
  };
  const summarize=(budget:'experience'|'wheelCpu')=>['g1','optimus'].flatMap(body=>[12,96].map(steps=>({
    body,steps,methods:byMethod(m=>{
      const matched=choices.filter(c=>c.m===m && c.body===body && c.steps===steps);
      assert.equal(matched.length,to-from);
      const runs=matched.flatMap(c=>c[budget]===null?[]:[replay(c[budget])]);
      const count=(f:(o:typeof runs[number]['outcome'])=>boolean)=>runs.filter(r=>f(r.outcome)).length;
      return {starts:matched.length,missing:matched.length-runs.length,passed:count(o=>o.pass),
        falls:count(o=>o.fallen),hits:count(o=>o.force>0),
        slips:count(o=>o.slip.slips>0),jointOverages:count(o=>o.jointOverS>0),
        solverFailures:count(o=>o.initialFailures+o.qpFailures>0)};
    }),
  })));
  const results=summarize('experience'),wheelCpu=summarize('wheelCpu');
  const data=JSON.stringify({pin,from,to,outcomes,choices});
  writeFileSync(join(dir,`walk-${from}-${to}.json`),data,{flag:'wx'});
  return {from,to,trials:trials.length,digest:hash(choices.map(c=>replay(c.experience).digest)),results,wheelCpu};
}

if(import.meta.main) {
  const [mode,dir,pin,from,to]=process.argv.slice(2);
  if(mode==='wheels' && dir && process.argv.length===4)console.log(JSON.stringify(await wheels(dir)));
  else if(mode==='replay' && dir && pin && process.argv.length===5)console.log(JSON.stringify(await replay(dir,pin)));
  else if(mode==='walk' && dir && pin && process.argv.length===7)
    console.log(JSON.stringify(await walkers(dir,pin,Number(from),Number(to))));
  else throw new Error('Use wheels NEW_DIR, replay DIR PIN or walk DIR PIN FROM TO');
}
