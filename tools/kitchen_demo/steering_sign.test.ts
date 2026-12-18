import {expect,test} from 'bun:test';
import assert from 'node:assert/strict';
import {fitGradient} from './steering_compact_fit';
import {centreline,defect,epochs,forward,freeze,initial,reload,width} from './steering_policy';
import {bodies,clipLength,tests,ticks} from './steering_results';
import {atBudget,byMethod,compare,cost,optimizer,panel,prefixes,projectSigns,usesBackup,type Point} from './steering_sign';
import {audit,controller,demonstrations,heldOut,native,track,validateSplit} from './steering_study';
import {measurePairs,transfer} from './steering_sign_study';

test('sign projection is idempotent, removes exactly the cross terms and preserves odd steering',()=>{
  const w=initial(17).fill(1);
  projectSigns(w);
  const once=w.slice();
  projectSigns(w);
  expect(w).toEqual(once);
  // Eight lateral and eight speed weights, eight even biases, eight
  // steering, sixteen pedal weights and two even output biases.
  expect(w.filter(x=>x!==0)).toHaveLength(50);
  expect(forward(w,[0,.41])[0]).toBe(0);
  expect(forward(w,[.35,.6])[0]).toBeGreaterThan(0);
  expect(defect(forward(w,[.28,.6]),forward(w,[-.28,.6]))).toBe(0);
  expect(()=>projectSigns(w.subarray(1))).toThrow();
  w[0]=NaN;
  expect(()=>projectSigns(w)).toThrow();
});

test('sign updates agree with full reflected training projected onto the same hidden representation',async()=>{
  const env=await native();
  try {
    const seed=8123333, fit=optimizer(seed,'S'), ref=initial(seed);
    projectSigns(ref);
    for(const clip of demonstrations(env,seed).slice(0,4)){
      fit.update(clip.samples);
      for(let epoch=0;epoch<epochs;epoch++){
        const g=fitGradient(ref,clip.samples,'augment');
        for(let k=0;k<ref.length;k++)ref[k]!-=.09*g[k]!/clipLength;
        projectSigns(ref);
      }
      const model=freeze(fit.snapshot()), actual=reload(model.bytes,model.id);
      expect(Math.max(...actual.map((x,j)=>Math.abs(x-ref[j]!)))).toBeLessThan(1e-12);
      expect(audit(actual,'paired').rawMax).toBeLessThan(1e-14);
      // A zero defect from one call cannot attest to paired evaluation.
      expect(()=>audit(actual,'raw')).toThrow(/bypassed/);
    }
    expect(()=>fit.update([])).toThrow();
  } finally {env.free?.()}
});

test('a mirrored start leaks across the split and neither a constant nor reversed steering can certify the task',async()=>{
  expect(()=>validateSplit([[.4,-.2,.1]],[[-.4,.2,.1]])).toThrow();
  const env=await native();
  try {
    const seed=8123333,fit=optimizer(seed,'A');
    for(const clip of demonstrations(env,seed).slice(0,8))fit.update(clip.samples);
    const model=freeze(fit.snapshot()), w=reload(model.bytes,model.id);
    const changed=w.slice(),bias=3*width;
    changed[bias]=-changed[bias]!;
    for(let k=bias+3;k<bias+3+width;k++)changed[k]=-changed[k]!;
    const reverse=freeze(changed);
    expect(()=>reload(reverse.bytes,model.id)).toThrow();
    const bad=reload(reverse.bytes,reverse.id);
    const actual=measurePairs(model.bytes,model.id),reversed=measurePairs(reverse.bytes,reverse.id);
    expect(reversed.trace).not.toBe(actual.trace);
    expect(reversed.rawMax).toBe(actual.rawMax);
    expect(reversed.projectedMax).toBe(actual.projectedMax);
    expect(actual.projected_calls).toBe(4*actual.pairs);
    expect(measurePairs(Buffer.from(model.bytes),model.id)).toEqual(actual);
    expect(()=>measurePairs(reverse.bytes,model.id)).toThrow(/identity/);
    const missing=Buffer.from(model.bytes);
    const offset=missing.indexOf('output.bias');
    assert(offset>=0);
    missing.write('output.skip',offset);
    expect(()=>measurePairs(missing,model.id)).toThrow(/layout/);
    expect(audit(w,'paired').projectedMax).toBe(0);
    expect(audit(bad,'paired').projectedMax).toBe(0);
    expect(defect([0,.8,0],[0,.8,0])).toBe(0);
    for(const b of bodies){
      const passes=(head:Float64Array)=>{
        const a=controller(head,'paired',b,w);
        const count=heldOut.filter(x=>track(env,b,x,a.decide).pass).length;
        expect(a.counts()).toEqual({calls:2*ticks*tests,fallback:0});
        return count;
      };
      expect(passes(w)).toBeGreaterThan(passes(bad));
      expect(heldOut.filter(x=>track(env,b,x,()=>[0,.8,0]).pass).length).toBeLessThan(tests);
      const a=controller(bad,'paired',b,w);
      expect(a.decide([.2,.4],{...centreline(b),terrain:'patch'})).toEqual(forward(w,[.2,.4]));
      expect(a.counts()).toEqual({calls:1,fallback:1});
    }
  } finally {env.free?.()}
});

test('bound native demonstration collection at source, preserving the exact prefix',async()=>{
  const env=await native();
  try {
    const seed=8163542;
    const full=demonstrations(env,seed);
    const short=demonstrations(env,seed,'ackermann',2);
    expect(short).toHaveLength(2);
    for(const [i,d] of short.entries()){
      const reference=full[i];
      assert(reference);
      expect(d.start).toEqual(reference.start);
      expect(d.samples).toEqual(reference.samples);
      expect(d.samples).toHaveLength(clipLength);
    }
    for(const n of [0,1.5,NaN,full.length+1]){
      expect(()=>demonstrations(env,seed,'ackermann',n)).toThrow();
    }
  } finally {env.free?.()}
});

function fixture(){
  return panel.map(seed=>byMethod(m=>prefixes.map((clips,i):Point=>({
    seed,clips,id:'w:'+'a'.repeat(64),passed:[tests,tests],defect:0,
    acquireUs:10*clips,fitUs:(m==='P'?4:2)*clips,reloadUs:(m==='P'?2:1)*clips,evalUs:clips,
    calls:(i+1)*tests*ticks*2*(m==='P'?2:1),
  }))));
}

test('charge the last affordable prefix, including exact ties and missing observations',()=>{
  const rows=fixture(), first=rows[0]!, curve=first.S;
  const cap=cost(curve[1]!);
  expect(atBudget(curve,cap,2)).toBe(curve[1]);
  expect(atBudget(curve,cap-1,2)).toBe(curve[0]);
  expect(atBudget(curve,0,2)).toBeUndefined();
  expect(()=>atBudget(curve,NaN,2)).toThrow();
  expect(()=>atBudget(curve,cap,3)).toThrow();
  for(const row of rows) {
    const early=row.S[0]!;
    early.fitUs++;
  }
  const r=compare(rows)[0]!;
  expect(r.experience.S.delta.estimate).toBe(0);
  expect(r.cpu.S.missing).toBe(panel.length);
  expect(r.cpu.S.curve[0]).toBe(0);
  expect(r.cpu.S.delta.estimate).toBeCloseTo(-1/prefixes.length,10);
  expect(r.win).toBe(false);
});

test('a fast later checkpoint must never supply future labels to an earlier CPU comparison',()=>{
  const rows=fixture(), row=rows[panel.indexOf(8163542)]!;
  for(const p of row.A) p.evalUs*=100;
  const current=row.R[4],later=row.R[5];
  assert(current && later);
  current.passed=[0,0];
  later.passed=[10,10];
  const cap=cost(row.A[4]!);
  expect(cost(later)).toBeLessThan(cap);
  expect(atBudget(row.R,cap,16)).toBe(current);
  for(const result of compare(rows)){
    expect(result.cpu.R.curve[4]).toBe((panel.length-1)*tests);
    expect(result.cpu.R.curve[5]).toBe((panel.length-1)*tests+10);
  }
});

test('only guarded controllers pay for the raw backup, including P over A',()=>{
  expect(byMethod(usesBackup)).toEqual({A:false,R:false,S:true,T:true,P:true,L:true,F:true});
  const rows=fixture(), row=rows[0]!;
  const p=row.P[0],a=row.A[0],s=row.S[0],raw=row.R[0];
  assert(p && a && s && raw);
  p.fitUs=a.fitUs;
  expect(()=>compare(rows)).toThrow(/paired/);
  p.fitUs+=raw.fitUs;
  s.reloadUs=0;
  expect(()=>compare(rows)).toThrow(/backup/);
});

test('transfer chooses the affordable frozen model and its own raw backup before target replay',()=>{
  const rows=fixture(),row=rows[0]!;
  for(const [i,p] of row.R.entries())p.id='w:'+String(i).repeat(64);
  const {choices,trials}=transfer(rows,0,1);
  expect(choices).toHaveLength(7*2*2);
  for(const c of choices){
    const full=trials[c.experience]?.trial;
    assert(full);
    expect(full.steps).toBe(c.steps);
    if(c.m!=='P')expect(c.wheelCpu).toBe(c.experience);
    else if(c.steps===12)expect(c.wheelCpu).toBeNull();
    else {
      assert(c.wheelCpu!==null);
      const early=trials[c.wheelCpu]?.trial;
      assert(early);
      expect(early.steps).toBe(48);
      const backup=row.R[2];
      assert(backup);
      expect(early.raw).toBe(backup.id);
      expect(early.raw).not.toBe(full.raw);
      expect(early.body).toBe(c.body);
      expect(early.start).toBe(full.start);
    }
  }
  expect(trials).toHaveLength(choices.length+2);
  expect(()=>transfer(rows,1,1)).toThrow();
});

test('time to target requires two consecutive hits and never averages away a censored seed',()=>{
  const rows=fixture(), first=rows[0]!;
  for(const [j,p] of first.S.entries())p.passed=[j%2===0?18:17,j<2?17:18];
  const [tug,diff]=compare(rows).map(r=>r.timeToTarget.S);
  expect(tug).toEqual({firstHits:[0,47,0,0,0,0],censored:1,meanTransitions:null,meanCpuUs:null});
  expect(diff).toEqual({firstHits:[0,47,0,1,0,0],censored:0,meanTransitions:(47*24+96)/48,
    meanCpuUs:(47*2+8)*14/48});
});

test('refuse a different seed, duplicate time, budget hole, missing call or mismatched paired head',()=>{
  const rows=fixture(),row=rows[0]!;
  for(const patch of [{seed:1},{clips:2},{fitUs:Infinity},{fitUs:0},{calls:1},{id:'w:'+'b'.repeat(64)}]){
    const original=row.P[0]!;
    row.P[0]={...original,...patch};
    expect(()=>compare(rows)).toThrow();
    row.P[0]=original;
  }
  const early=row.S[0]!, saved=early.fitUs;
  early.fitUs=cost(row.S[1]!);
  expect(()=>compare(rows)).toThrow();
  early.fitUs=saved;
  row.R.pop();
  expect(()=>compare(rows)).toThrow();
});
