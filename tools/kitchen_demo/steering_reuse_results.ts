/** Reduce only complete externally pinned runs. Pass the concatenated JSON
 * 'test', 'replay' and 'cold' events from the independent processes.
 *
 * bun tools/kitchen_demo/steering_reuse_results.ts DIR CHOICE_PIN EVENTS NEW_REPORT_DIR
 */
import {appendFileSync,mkdirSync,readFileSync,writeFileSync} from 'node:fs';
import {join} from 'node:path';
import {prefixes} from './steering_native';
import {add,bodies,budgets,cohort,hash,methods,milestone,paired,protocolId,
  type Arm,type Body,type Choice,type Cost} from './steering_reuse';
import {walker,type Outcome} from './steering_reuse_plant';
import {openStudy,readPinned,readShard,shardPath,verifyColdReplay,type Result,type Study} from './steering_reuse_study';

const key=(seed:number,arm:Arm,steps:number,body:Body)=>[seed,arm,steps,body].join('/');
const seedKey=(seed:number,arm:Arm)=>seed+'/'+arm;
const count=(rows:Outcome[],pred:(r:Outcome)=>boolean)=>rows.filter(pred).length;
const sum=(values:number[])=>values.reduce((a,b)=>a+b,0);
const max=(values:number[])=>values.reduce((a,b)=>Math.max(a,b),0);
const vector=(values:number[])=>cohort.map((seed,i)=>({seed,value:values[i]!}));
const compare=(a:number[],b:number[],ratio=false)=>{
  if(a.length!==cohort.length||b.length!==cohort.length)throw new Error('wrong bootstrap denominator');
  return paired(vector(a),vector(b),ratio);
};
const estimate=(values:number[])=>compare(values,values.map(()=>0));
const total=(rows:Outcome[])=>add(...rows.map(r=>r.cost));
const primary=(r:Outcome)=>r.suite==='primary';
const suites=['primary','unbounded','omitted','wrong-sign','wet','load','bends','wrong-bends'] as const;
const fields=['slip','force','qpFailures','initialFailures','jointOverS','peakRatio','maxSlipM','peakUse','peak'] as const;
type Measure=typeof fields[number];

function reading(r:Outcome,m:Measure) {
  const x=r.result;
  if(!x)return 0;
  const value=(x as Partial<Record<Measure,number|null>>)[m];
  if(value==null)return 0;
  if(typeof value!=='number'||!Number.isFinite(value)||value<0)throw new Error('invalid '+m);
  return value;
}

function exposure(r:Outcome) {
  if(!r.result || r.suite!=='wet')return false;
  return 'split' in r.result?r.result.split>.01:(r.result.minMu??Infinity)<.5;
}

function stats(rows:Outcome[]) {
  const runs=rows.flatMap(r=>r.result?[r.result]:[]);
  const mean=(field:'rmsM'|'rmsRad'|'progress')=>runs.length?sum(runs.map(r=>r[field]))/runs.length:null;
  return {starts:rows.length,passes:count(rows,r=>r.pass),refusals:rows.length-runs.length,
    slip:count(rows,r=>reading(r,'slip')>0),bumper:count(rows,r=>reading(r,'force')>0),
    overloads:count(rows,r=>reading(r,'jointOverS')>0||reading(r,'peakRatio')>1),
    falls:count(rows,r=>!!r.result?.fallen),exposed:count(rows,exposure),
    failures:Object.fromEntries(fields.map(m=>[m,{sum:sum(rows.map(r=>reading(r,m))),
      max:max(rows.map(r=>reading(r,m)))}])),
    fallbackStarts:count(rows,r=>!!r.result?.fallback),fallbackTicks:sum(runs.map(r=>r.fallback)),
    supportBypass:sum(runs.map(r=>'supportBypass' in r?r.supportBypass??0:0)),
    meanRmsM:mean('rmsM'),meanRmsRad:mean('rmsRad'),meanProgress:mean('progress'),
    cost:total(rows),inference:add(...runs.map(r=>r.audit.inference)),
    calls:sum(runs.map(r=>r.audit.calls)),calibrationCpuUs:sum(runs.map(r=>'calibrationUs' in r?r.calibrationUs??0:0))};
}

/** A missing affordable model is an observed miss. It has no measured
 * physical trace. Never infer an improvement in slip or torque from it. */
export function difference(candidate:Outcome|null,base:Outcome|null) {
  const a=candidate?.result,b=base?.result;
  if(candidate && base && (candidate.index!==base.index||candidate.side!==base.side||
      hash(candidate.initial)!==hash(base.initial))) throw new Error('unpaired starts');
  const gained=!!candidate?.pass&&!base?.pass,lost=!candidate?.pass&&!!base?.pass;
  const refused=!!candidate?.refusal&&!base?.refusal;
  const faults:string[]=[],worsened:string[]=[];
  if(a&&b&&candidate&&base) {
    if(a.fallen&&!b.fallen)faults.push('fall');
    for(const m of fields) {
      const x=reading(candidate,m),y=reading(base,m);
      const bound=m==='peakRatio'?1:0;
      if(x>bound&&y<=bound&&m!=='maxSlipM'&&m!=='peakUse'&&m!=='peak')faults.push(m);
      else if(x>y)worsened.push(m);
    }
  }
  return {gained,lost,refused,faults,worsened};
}

function admit(dir:string,study:Study,events:string) {
  const entries=events.trim().split('\n').filter(Boolean).map(line=>JSON.parse(line));
  const expected=cohort.length*bodies.length+2*bodies.length+1;
  if(entries.length!==expected)throw new Error('missing or duplicate receipts');
  const pins=new Map<string,string>();
  for(const e of entries) {
    const id=e.event==='cold'?'cold':[e.event,e.body,e.seed].join('/');
    if(e.pin!==study.pin || pins.has(id)||typeof e.hash!=='string') throw new Error('unbound shard pin');
    pins.set(id,e.hash);
  }
  const cold=verifyColdReplay(dir,study,pins.get('cold')!);
  const index=new Map<string,Result>();
  let starts=0,replayed=0;
  for(const seed of cohort)for(const body of bodies) {
    const id=body+'/'+seed;
    const pin=pins.get('test/'+id)!;
    const rows=readShard(readPinned(shardPath(dir,body,seed),pin),study,body,seed);
    for(const row of rows) {
      starts+=row.rows.length;
      index.set(key(seed,row.arm,row.steps,body),row);
    }
    if(seed===cohort[0]||seed===cohort.at(-1)) {
      const bytes=readPinned(shardPath(dir,body,seed,true),pins.get('replay/'+id)!);
      if(JSON.parse(bytes.toString().split('\n',1)[0]!).original!==pin)throw new Error('unbound replay');
      const matches=readShard(bytes,study,body,seed);
      for(const [i,r] of rows.entries()) {
        const copy=matches[i]!;
        if(copy.arm!==r.arm||copy.steps!==r.steps||copy.actions!==r.actions)throw new Error('cold drift');
        replayed+=r.rows.length;
      }
    }
  }
  const lookup=new Map(study.choices.map(c=>[seedKey(c.seed,c.arm),c]));
  const choice=(s:number,a:Arm)=>lookup.get(seedKey(s,a))!;
  const row=(s:number,a:Arm,t:number,b:Body)=>{
    const r=index.get(key(s,a,t,b));
    if(!r)throw new Error('unobserved cell');
    return r;
  };
  return {starts,replayed,cold,index,choice,row};
}
type Panel=ReturnType<typeof admit>;

export function joint(scores:number[]) {
  if(scores.length!==bodies.length || scores.some(x=>!(x>=0&&x<=1)))throw new Error('wrong body scores');
  return scores.every(x=>x>=.9);
}

function deployment(p:Panel,s:number,a:Arm,steps:number|null) {
  const results=steps===null?[]:bodies.map(b=>p.row(s,a,steps,b));
  const scores=bodies.map((body,i)=>{
    const cases=results[i]?.rows.filter(primary);
    if(!cases)return 0;
    if(cases.length!==(walker(body)?8:20))throw new Error('missing primary trial');
    return count(cases,r=>r.pass)/cases.length;
  });
  const reload=add(...results.map(r=>r.reload));
  const cases=results.flatMap(r=>r.rows);
  const dry=total(cases.filter(primary));
  const all=total(cases);
  return {steps,scores,joint:joint(scores),reload,dry,all,primary:add(reload,dry),full:add(reload,all)};
}

function costed(study:Study,p:Panel,c:Choice) {
  const {seed,arm,steps}=c;
  const selected=study.point(seed,arm,steps);
  const source=selected.look;
  const test=deployment(p,seed,arm,steps);
  const route=study.sealed.route;
  const trajectory=add(route.acquisition,route.fitCost);
  const data=c.curve.filter(x=>x.steps<=steps).map(r=>study.point(seed,arm,r.steps));
  const cold=(name:'fit'|'reload'|'calibration'|'validation')=>add(...data.map(s=>s.costs[name]));
  const cumulative=add(selected.costs.acquisition,selected.costs.preparation,
    cold('fit'),cold('reload'),cold('calibration'),cold('validation'));
  if(cumulative.cpu_us!==source.cold.cpu_us||Math.abs(cumulative.wall_us-source.cold.wall_us)>1e-5) {
    throw new Error('unaccounted source cost');
  }
  const components={acquisition:selected.costs.acquisition,preparation:selected.costs.preparation,
    coldFits:cold('fit'),cachedFit:selected.costs.fit,reload:cold('reload'),calibration:cold('calibration'),
    validation:cold('validation'),validationStarts:data.length*20,
    coldVirtualViews:sum(data.map(x=>x.point.virtual)),cachedVirtualViews:selected.point.virtual,
    backupForwards:sum(data.map(x=>x.point.backupForwards)),backwards:sum(data.map(x=>x.point.backwards+x.point.backupBackwards)),
    featureRows:sum(data.map(x=>x.point.features))};
  return {seed,arm,steps,physical:selected.point.original,censored:c.censored,source,components,test,
    // The fixed rule itself uses no data, weight file, validation or gain.
    // Keep its measured execution separate from the forced seven-look
    // comparator, which still pays for a common checkpoint envelope.
    ...(arm==='Fixed' && {directFixed:{dry:test.dry,full:add(trajectory,test.all),training:add()}}),
    primaryCold:add(source.cold,test.primary),primaryCached:add(source.cached,test.primary),
    fullCold:add(source.cold,trajectory,test.full),fullCached:add(source.cached,trajectory,test.full)};
}

type Selection=ReturnType<typeof costed>;
type PickSteps=(c:Choice)=>number|null;
const stopped:PickSteps=c=>c.steps;
function armReport(study:Study,p:Panel,arm:Arm) {
  const selected=cohort.map(s=>costed(study,p,p.choice(s,arm)));
  const body=bodies.map((body,i)=>{
    const curve=prefixes.map(steps=>{
      const points=cohort.map(s=>p.row(s,arm,steps,body));
      const dry=points.map(result=>result.rows.filter(primary));
      return {steps,stats:stats(dry.flat()),rate:estimate(dry.map(r=>count(r,t=>t.pass)/r.length))};
    });
    const stoppedRows=cohort.map(s=>p.row(s,arm,p.choice(s,arm).steps,body).rows);
    const tests=suites.flatMap(suite=>{
      const runs=stoppedRows.map(group=>group.filter(r=>r.suite===suite));
      return runs[0]!.length?[{suite,stats:stats(runs.flat()),
        rate:estimate(runs.map(xs=>count(xs,r=>r.pass)/xs.length))}]:[];
    });
    const retrospective=walker(body)?null:cohort.map(seed=>({seed,...milestone(prefixes.map(steps=>
      count(p.row(seed,arm,steps,body).rows,r=>primary(r)&&r.pass)))}));
    const rate=estimate(selected.map(x=>x.test.scores[i]!));
    return {body,rate,curve,tests,retrospective};
  });
  const budget=budgets.map((limit,i)=>{
    const rows=cohort.map(s=>{
      const c=p.choice(s,arm),steps=c.byBudget[i]!;
      const point=steps===null?null:study.point(s,arm,steps).look;
      if(point && point.cold.cpu_us>limit)throw new Error('budget exceeded');
      const target=deployment(p,s,arm,steps);
      return {seed:s,steps,source:point?.cold??add(),deployment:target.primary,
        scores:target.scores,joint:target.joint};
    });
    return {limit,unaffordable:rows.filter(r=>r.steps===null).length,rows,
      rates:bodies.map((_,j)=>estimate(rows.map(r=>r.scores[j]!))),
      joint:estimate(rows.map(r=>+r.joint))};
  });
  const sweep=Array.from(p.index.values()).filter(r=>r.arm===arm);
  const meanCost=(f:(s:Selection)=>Cost)=>({cpu_us:estimate(selected.map(s=>f(s).cpu_us)),
    wall_us:estimate(selected.map(s=>f(s).wall_us))});
  return {arm,selected,body,budget,joint:estimate(selected.map(s=>+s.test.joint)),
    physical:estimate(selected.map(s=>s.physical)),censored:selected.filter(s=>s.censored).length,
    cold:meanCost(s=>s.source.cold),cached:meanCost(s=>s.source.cached),
    primaryCold:meanCost(s=>s.primaryCold),primaryCached:meanCost(s=>s.primaryCached),
    ...(arm==='Fixed' && {directFixed:{dry:meanCost(s=>s.directFixed!.dry),full:meanCost(s=>s.directFixed!.full)}}),
    fullCold:meanCost(s=>s.fullCold),fullCached:meanCost(s=>s.fullCached),
    sweep:{reload:add(...sweep.map(r=>r.reload)),...stats(sweep.flatMap(r=>r.rows))}};
}
type Report=ReturnType<typeof armReport>;

function contrast(a:Report,b:Report) {
  const delta=(f:(s:Selection)=>number,ratio=false)=>compare(a.selected.map(f),b.selected.map(f),ratio);
  const costs=(f:(s:Selection)=>Cost)=>({cpu:delta(s=>f(s).cpu_us,true),wall:delta(s=>f(s).wall_us,true)});
  const matched=budgets.map((limit,i)=>{
    const diff=(f:(r:Report['budget'][number]['rows'][number])=>number)=>
      compare(a.budget[i]!.rows.map(f),b.budget[i]!.rows.map(f));
    return {limit,byBody:bodies.map((_,i)=>diff(r=>r.scores[i]!)),joint:diff(r=>+r.joint)};
  });
  return {arm:a.arm,base:b.arm,censored:a.censored+b.censored,
    steps:b.arm==='Fixed'?null:delta(s=>s.physical,true),
    source:costs(s=>s.source.cold),primary:costs(s=>s.primaryCold),full:costs(s=>s.fullCold),
    cached:costs(s=>s.fullCached),selected:bodies.map((_,i)=>delta(s=>s.test.scores[i]!)),
    joint:delta(s=>+s.test.joint),matched};
}

type Suite=Outcome['suite'];
type Write=(record:object)=>void;
function pairedCases(p:Panel,write:Write,candidate:Arm,base:Arm,scope:string,select:PickSteps,
    suite:Suite,reference:Suite=suite,applicable:readonly Body[]=bodies) {
  const rows=[];
  for(const body of applicable) {
    const wins=[],losses=[],effects=[];
    let slips=0,physical=0,worsened=0,refusals=0,denominator=0;
    for(const seed of cohort) {
      const a=select(p.choice(seed,candidate)),b=select(p.choice(seed,base));
      const get=(arm:Arm,n:number|null,which:Suite)=>n===null?null:
        p.row(seed,arm,n,body).rows.filter(r=>r.suite===which);
      const left=get(candidate,a,suite),right=get(base,b,reference);
      if(left&&right&&left.length!==right.length)throw new Error('unmatched control');
      // Matched budgets use the dry primary trials. Missing models retain
      // their full denominator even when neither side can afford a fit.
      const n=left?.length??right?.length??(walker(body)?8:20);
      if(!n)continue;
      let gain=0,lost=0;
      for(let i=0;i<n;i++) {
        const x=left?.[i]??null,y=right?.[i]??null;
        if(x&&y&&suite===reference&&x.input!==y.input)throw new Error('different course');
        const d=difference(x,y);
        gain+=+d.gained;
        lost+=+d.lost;
        slips+=+d.faults.includes('slip');
        physical+=+(d.faults.length>0);
        worsened+=+(d.worsened.length>0);
        refusals+=+d.refused;
        if(d.gained||d.lost||d.refused||d.faults.length||d.worsened.length) {
          const id=x??y!;
          write({seed,candidate,base,scope,suite,reference,body,a,b,index:id.index,side:id.side,
            initial:id.initial,...d,candidateTrace:x?.result?.trace,baseTrace:y?.result?.trace});
        }
      }
      denominator+=n;
      wins.push(gain);losses.push(lost);
      effects.push((gain-lost)/n);
    }
    if(denominator) rows.push({body,denominator,gains:sum(wins),losses:sum(losses),newSlips:slips,
      newFaults:physical,worsened,refusals,returnDelta:estimate(effects)});
  }
  return {candidate,base,scope,suite,reference,rows};
}

function regressions(p:Panel,write:Write) {
  const pairs:[Arm,Arm][]=[
    ...methods.filter(m=>m!=='Schur').map((m):[Arm,Arm]=>['Schur',m]),
    ['Projected','Ordinary'],['Gain','Schur'],['Augmented','SGD'],['Default','Augmented'],['Tied','SGD']];
  const out=[];
  for(const [a,b] of pairs) {
    for(const n of prefixes) for(const suite of ['primary','unbounded'] as const) {
      out.push(pairedCases(p,write,a,b,'steps-'+n,()=>n,suite));
    }
    for(const [i,limit] of budgets.entries()) {
      out.push(pairedCases(p,write,a,b,'cpu-'+limit,c=>c.byBudget[i]!,'primary'));
    }
    for(const suite of suites) out.push(pairedCases(p,write,a,b,'stopped',stopped,suite));
  }
  for(const a of methods) {
    for(const b of ['omitted','wrong-sign','unbounded'] as const) {
      // Restrict the reference to the bodies on which this control exists.
      const keep:Body[]=b==='unbounded'?['ackermann','diff-drive']:['g1','optimus'];
      out.push(pairedCases(p,write,a,a,'control',stopped,'primary',b,keep));
    }
    out.push(pairedCases(p,write,a,a,'control',stopped,'bends','wrong-bends'));
  }
  return out;
}

function summary(dir:string,pin:string,events:string,out:string) {
  const study=openStudy(dir,pin),p=admit(dir,study,events);
  mkdirSync(out);
  const changes=join(out,'differences.jsonl');
  writeFileSync(changes,'',{flag:'wx'});
  const reports=methods.map(a=>armReport(study,p,a));
  const report=(a:Arm)=>reports.find(r=>r.arm===a)!;
  const schur=report('Schur');
  const deltas=methods.filter(a=>a!=='Schur').map(a=>contrast(schur,report(a)));
  const ordinary=deltas.find(d=>d.base==='Ordinary')!;
  const analytic=deltas.find(d=>d.base==='Analytic')!;
  const paired=regressions(p,event=>appendFileSync(changes,JSON.stringify(event)+'\n'));
  const competitive=paired.filter(r=>r.candidate==='Schur'&&r.base!=='Schur'&&
    ['primary','bends','wet','load','unbounded'].includes(r.suite)).flatMap(r=>r.rows);
  const chosen=schur.body.flatMap(b=>b.tests.map(t=>({body:b.body,...t})));
  const exposure=chosen.filter(r=>r.suite==='wet');
  const controls=chosen.filter(r=>r.suite==='wet'||r.suite==='load');
  const fixedParity=report('Fixed').selected.every((s,i)=>
    s.test.scores.every((v,j)=>v>=schur.selected[i]!.test.scores[j]!));
  const checks={
    uncensored:ordinary.censored===0&&analytic.censored===0,
    sample:ordinary.steps!.high<=.70,
    cpu:analytic.full.cpu.high<1 && analytic.primary.cpu.high<1,
    joint:schur.selected.every(s=>s.test.joint),
    noLostPass:competitive.every(r=>!r.losses),
    noNewFailure:competitive.every(r=>!r.newFaults&&!r.refusals),
    noWorsePeak:competitive.every(r=>!r.worsened),
    asymmetric:controls.length===6&&controls.every(t=>t.stats.fallbackStarts===t.stats.starts)&&
      exposure.length===4&&exposure.every(t=>t.stats.exposed>0),
    exceedsFixed:!fixedParity,
  };
  const verdict={checks,merit:Object.values(checks).every(Boolean),fixedParity,
    defaults:'unchanged',qualification:'offline steering only'};
  const perBody=bodies.map(body=>({body,...stats(Array.from(p.index.values()).filter(r=>r.body===body)
    .flatMap(r=>r.rows))}));
  const summary={protocolId,pin,receipts:hash(events),starts:p.starts,replayed:p.replayed,cold:p.cold,
    perBody,reports,deltas,paired,verdict};
  const file=join(out,'results.json');
  writeFileSync(file,JSON.stringify(summary),{flag:'wx'});
  console.log(JSON.stringify({pin,protocolId,starts:p.starts,replayed:p.replayed,cold:p.cold,
    reports:reports.map(r=>({arm:r.arm,censored:r.censored,steps:r.physical.estimate,
      joint:r.joint.estimate,cpu_us:r.fullCold.cpu_us.estimate,
      rates:r.body.map(b=>b.rate.estimate)})),
    steps:ordinary.steps,fullCPU:analytic.full.cpu,primaryCPU:analytic.primary.cpu,
    verdict,hash:hash(summary),changes:hash(readFileSync(changes,'utf8'))}));
  return summary;
}

if(import.meta.main) {
  const args=Bun.argv.slice(2);
  if(args.length!==4)throw new Error('expected directory, choices pin, event log, new report directory');
  summary(args[0]!,args[1]!,readFileSync(args[2]!,'utf8'),args[3]!);
}
