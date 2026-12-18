/** bun tools/kitchen_demo/steering_sign_study.ts wheels NEW_DIR
 * bun tools/kitchen_demo/steering_sign_study.ts walk DIR PIN FROM TO
 * FROM and TO are seed indices in [0,48], excluding TO. */
import assert from 'node:assert/strict';
import {mkdirSync,readFileSync,writeFileSync} from 'node:fs';
import {join} from 'node:path';
import {arm,byMethod,compare,cost,methods,optimizer,panel,prefixes,type Method,type Row} from './steering_sign';
import {breaker,defect,digest,epochs,forward,freeze,project,reload,rng,type Observation} from './steering_policy';
import {bodies,clipLength,tests,ticks} from './steering_results';
import {audit,controller,demonstrations,native,teacher,track,validateSplit} from './steering_study';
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
  if (m!=='R' && m!=='A') for (const body of bodies) {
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

function fit(env:Plant,seed:number,index:number,archives:Map<string,Buffer>) {
  const demos=demonstrations(env,seed).slice(0,prefixes.at(-1));
  validateSplit(demos.map(d=>d.start),starts);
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
      const charge=(us:Record<Method,number>)=>us[source]+(m==='R'?0:us.R);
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
    const paths=m==='R'||m==='L'||m==='F'?1:2;
    const views=epochs*(steps*paths+mirrors);
    return {steps,mirrors,sgdForward:views,sgdBackward:views,updates:epochs*prefixes.at(-1)!*paths,
      evalCalls:rows[0]?.[m].at(-1)?.calls,meanCpuUs:rows.reduce((v,r)=>v+cost(r[m].at(-1)!),0)/rows.length};
  });
}

// Bind every timed and untimed measurement to the archive selected for
// that seed. The untimed identity alone is used for cold comparisons.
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
    const untimed=hash(rows.map(r=>byMethod(m=>r[m].map(({seed,clips,id,passed,defect})=>({seed,clips,id,passed,defect})))));
    for(const [id,bytes] of archives) writeFileSync(file(dir,id),bytes,{flag:'wx'});
    const paired=rows.flatMap(row=>row.P.map(({id})=>{
      const w=reload(readFileSync(file(dir,id)),id);
      const result=audit(w,'paired');
      assert.throws(()=>audit(w,'raw'),/bypassed/);
      return {id,...result};
    }));
    const data=JSON.stringify({starts,rows,paired,untimed,ceiling,constant});
    writeFileSync(join(dir,'panel.json'),data,{flag:'wx'});
    return {pin:digest(data),untimed,ceiling,constant,work:work(rows),results};
  } finally { env.free?.(); }
}

export function openPanel(dir:string,pin:string) {
  const bytes=readFileSync(join(dir,'panel.json'));
  if(digest(bytes)!==pin)throw new Error('changed steering panel');
  let data:{starts:Start[];rows:Row[]};
  try { data=JSON.parse(bytes.toString()); }
  catch (cause) { throw new Error('invalid steering panel',{cause}); }
  if(hash(data.starts)!==hash(starts))throw new Error('changed starts');
  const rows:Row[]=data.rows;
  compare(rows);
  return rows;
}

async function walkers(dir:string,pin:string,from:number,to:number) {
  if(!Number.isInteger(from)||!Number.isInteger(to)||from<0||to>panel.length||from>=to)throw new Error('invalid seed range');
  const rows=openPanel(dir,pin);
  const heads=new Map<string,Float64Array>();
  const trials:{m:Method;trial:Trial}[]=[];
  for(let i=from;i<to;i++) for(const m of methods) for(const clips of [1,8]){
    const j=prefixes.indexOf(clips), row=rows[i]!, point=row[m][j]!, raw=row.R[j]?.id;
    assert(raw,'missing fallback identity');
    for(const id of [point.id,raw]) if(!heads.has(id))heads.set(id,reload(readFileSync(file(dir,id)),id));
    for(const body of ['g1','optimus'] as const) {
      trials.push({m,trial:{body,seed:point.seed,steps:clips*clipLength,start:i%8,arm:arm(m),
        condition:'dry',frame:'support',model:point.id,raw}});
    }
  }
  const b=await bindings();
  const outcomes=trials.map(({m,trial})=>({m,...verify(walk(b,trial,heads),trial,heads)}));
  const data=JSON.stringify({pin,from,to,outcomes});
  writeFileSync(join(dir,`walk-${from}-${to}.json`),data,{flag:'wx'});
  const results=['g1','optimus'].flatMap(body=>[12,96].map(steps=>({
    body,steps,methods:byMethod(m=>{
      const runs=outcomes.filter(o=>o.m===m && o.trial.body===body && o.trial.steps===steps);
      assert.equal(runs.length,to-from);
      const count=(f:(o:typeof runs[number]['outcome'])=>boolean)=>runs.filter(r=>f(r.outcome)).length;
      return {starts:runs.length,passed:count(o=>o.pass),falls:count(o=>o.fallen),hits:count(o=>o.force>0),
        slips:count(o=>o.slip.slips>0),jointOverages:count(o=>o.jointOverS>0),
        solverFailures:count(o=>o.initialFailures+o.qpFailures>0)};
    }),
  })));
  return {from,to,trials:trials.length,digest:hash(outcomes.map(o=>o.digest)),results};
}

if(import.meta.main) {
  const [mode,dir,pin,from,to]=process.argv.slice(2);
  if(mode==='wheels' && dir && process.argv.length===4)console.log(JSON.stringify(await wheels(dir)));
  else if(mode==='walk' && dir && pin && process.argv.length===7)
    console.log(JSON.stringify(await walkers(dir,pin,Number(from),Number(to))));
  else throw new Error('Use wheels NEW_DIR or walk DIR PIN FROM TO');
}
