/** bun --smol tools/kitchen_demo/contact_forecast_study.ts PAIRED_DIR PIN NEW_FILE */
import assert from 'node:assert/strict';
import {readFileSync,writeFileSync} from 'node:fs';
import {join} from 'node:path';
import {arms,examples,fit,type Arm,type Example} from './contact_forecast';
import {cases,command,key,readSensors,type Turn} from './contact_turns';
import {digest} from './steering_policy';

export function score(rows:Example[],scores:number[][]) {
  let miss=0,fp=0,neg=0,onChange=0,changes=0;
  assert.equal(rows.length,scores.length);
  for(const [i,{input,future}] of rows.entries()) {
    const pair=scores[i]!;
    assert(pair.length===2 && Number.isFinite(pair[0]) && Number.isFinite(pair[1]));
    for(const j of [0,1] as const) {
      const err=Number((pair[j]!>0)!==(future[j]>0));
      miss+=err;
      if(future[j]<0) { neg++; fp+=err; }
      if(future[j]!==input.current[j]) { changes++; onChange+=err; }
    }
  }
  const n=rows.length*2;
  assert(neg>0 && neg<n && changes>0 && changes<n,'undefined class or transition error');
  return {n,miss,neg,fp,onChange,changes,error:miss/n,ber:(fp/neg+(miss-fp)/(n-neg))/2,
    transition:onChange/changes,steady:(miss-onChange)/(n-changes)};
}

// Keep the original 1 s dry, unloaded rule separate from post-hoc controls.
export function primary(ber:Record<Arm,number>) {
  return [ber.raw,ber.persist,ber.tied,ber.augmented].every(x=>x>=0 && x<=1)
    && ber.raw>0 && ber.persist>0 && ber.tied<=.8*ber.raw && ber.tied<=.8*ber.persist
    && ber.tied<=ber.augmented+1e-6;
}

function byArm<T>(f:(arm:Arm)=>T) {
  return Object.fromEntries(arms.map(a=>[a,f(a)])) as Record<Arm,T>;
}

function evaluate(train:Example[],held:{turn:Turn;rows:Example[]}[]) {
  const heads=byArm(a=>fit(train,a));
  return held.map(({turn,rows})=>{
    const predictions=byArm(a=>rows.map(r=>heads[a](r.input)));
    let maxGap=0;
    for(const [i,tied] of predictions.tied.entries()) for(const j of [0,1] as const) {
      maxGap=Math.max(maxGap,Math.abs(tied[j]-predictions.augmented[i]![j]));
    }
    assert(maxGap<1e-8,'tied and doubled ridge disagree');
    const scores=byArm(a=>({...score(rows,predictions[a]),digest:digest(JSON.stringify(predictions[a]))}));
    return {name:key(turn),wet:turn.wet,loaded:turn.loaded,maxGap,scores};
  });
}

// Isolate fitting on the same already constructed feature arrays. Median
// of nine batches after warmup. Exclude the timer from the replay digest.
function cost(rows:Example[],arm:Arm) {
  const times=[];
  const probe=rows.slice(0,8).map(r=>r.input);
  assert.equal(probe.length,8);
  for(let k=0;k<10;k++) {
    let check=0;
    const start=process.cpuUsage();
    for(const frame of probe) check+=fit(rows,arm)(frame)[0];
    const {user,system}=process.cpuUsage(start);
    assert(Number.isFinite(check));
    if(k) times.push((user+system)/8);
  }
  return times.sort((a,b)=>a-b)[4]!;
}

function study(dir:string,pin:string,path:string) {
  const panel=cases(true);
  function load(c:Turn) {
    const data=readSensors(dir,pin,key(c));
    assert(data.layout.body===c.body && data.dt===.004 && data.switchN===5);
    assert.equal(data.samples.length,command(c).steps);
    return data.samples;
  }
  const protocol=['contact_forecast.ts','contact_forecast_study.ts'].map(name=>
    [name,digest(readFileSync(join(import.meta.dir,name)))]);
  const summaries=[],results=[],timing=[];
  for(const source of ['g1','optimus'] as const) {
    const target=source==='g1'?'optimus':'g1';
    const origin=panel.find(t=>t.body===source && !t.wet && !t.loaded && t.yaw===0 && t.side===1 && t.dilation===1)!;
    const samples=load(origin);
    const held=panel.filter(t=>t.body===target && t.yaw===Math.PI/4)
      .map(turn=>({turn,rows:examples(load(turn))}));
    assert.equal(held.length,16);
    for(const seconds of [.25,.5,1,2,4]) {
      const ticks=Math.floor(seconds/.004),train=examples(samples,ticks);
      const trials=evaluate(train,held);
      results.push({source:key(origin),target,seconds,ticks,trainingRows:train.length,trials});
      if(seconds===1) timing.push({source,medianFitPlusOneCpuUs:byArm(a=>cost(train,a))});
      for(const wet of [false,true]) for(const loaded of [false,true]) {
        const subset=trials.filter(r=>r.wet===wet && r.loaded===loaded);
        assert.equal(subset.length,4);
        const ber=byArm(a=>subset.reduce((sum,t)=>sum+t.scores[a].ber,0)/subset.length);
        const signal=seconds===1 && !wet && !loaded ? primary(ber) : null;
        summaries.push({source,target,seconds,wet,loaded,ber,signal});
      }
    }
  }
  const checks=summaries.filter(s=>s.signal!==null);
  assert.equal(checks.length,2);
  const signal=checks.every(s=>s.signal);
  const record=JSON.stringify({pin,protocol,results,summaries,signal});
  const replayDigest=digest(record);
  writeFileSync(path,record,{flag:'wx'});
  assert.equal(digest(readFileSync(path)),replayDigest);
  for(const row of checks) console.log(JSON.stringify(row));
  console.log(JSON.stringify({pin,signal,timing,replayDigest}));
}

if(import.meta.main) {
  const [dir,pin,path,...extra]=process.argv.slice(2);
  if(!dir || !pin || !path || extra.length) throw new Error('expected PAIRED_DIR PIN NEW_FILE');
  study(dir,pin,path);
}
