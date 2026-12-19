import {test,expect} from 'bun:test';
import {readFileSync} from 'node:fs';
import {affordable, auditSteering, checkSplit, choose, cohort, final, hash, methods, milestone, paired,
  routes, validation, type Look} from './steering_reuse';
import {prefixes} from './steering_native';
import {centreline,digest,forward,initial} from './steering_policy';
import {learner} from './steering_orbit';
import {lane} from './steering_lane';
import {checkOutcome,evaluate,sourceCases,targetCases,policy,sourceDecision} from './steering_reuse_plant';
import {observations,readPinned} from './steering_reuse_study';
import {difference,joint} from './steering_reuse_results';
import {heldOut,native,track} from './steering_study';
import {setup} from './steering_walk';
import {steeringPolicy} from './steering_default';
import {bodies} from './steering_reuse';

function fixture():Look[] {
  // Synthetic boundary cases for the selection algorithm only.
  const split=hash(validation);
  const fixed='w:'+hash('fixed');
  const origin=(arm:string)=>({Projected:'Ordinary',Gain:'Schur',Default:'Augmented'}[arm]??arm);
  return cohort.flatMap(seed=>methods.flatMap(arm=>prefixes.map(steps=>({
    seed,arm,steps,source:hash([seed,steps]),
    model:arm==='Fixed'?fixed:'w:'+hash([origin(arm),seed,steps]),
    raw:arm==='Fixed'?fixed:'w:'+hash(['SGD',seed,steps]),
    stage:'source' as const,body:'ackermann' as const,split,passes:steps===24?17:18,
    cold:{cpu_us:steps*100,wall_us:steps*90},cached:{cpu_us:steps*96,wall_us:steps*80},refused:false,
  }))));
}

test('whole reflection orbits separate train, validation, final and legacy starts',()=>{
  const train=Array.from({length:64},(_,i):typeof final[number]=>[i/1000,.007,.6]);
  checkSplit(train);
  const [d,y,v]=validation[0]!;
  for(const x of [[-d,-y,v],[-d,-y,v/2],final[1]!,train[10]!]) {
    const copy=train.slice();
    copy[1]=[x[0]!,x[1]!,x[2]!];
    expect(()=>checkSplit(copy)).toThrow();
  }
  expect(()=>checkSplit(train,final)).toThrow();
  expect(()=>checkSplit(train,validation,[...final.slice(0,18),...final.slice(0,2)])).toThrow();
  expect(()=>checkSplit(train,validation,final.slice().reverse().slice(1))).toThrow();
});

test('a missed checkpoint breaks the streak and the final cost remains charged',()=>{
  expect(milestone([18,17,19,18,0,0,0])).toEqual({steps:96,censored:false});
  expect(milestone([18,17,19,0,0,17,20])).toEqual({steps:768,censored:true});
  expect(milestone([18,17,19,0,0,18,18])).toEqual({steps:768,censored:false});
  expect(()=>milestone([18,19])).toThrow();
  expect(()=>milestone([20,17,18,19,17,21,0])).toThrow();
  const rows=fixture().slice(0,7);
  expect(affordable(rows,1199)).toBeNull();
  expect(affordable(rows,1200)).toBe(12);
  expect(affordable(rows,2399)).toBe(12);
  expect(affordable(rows,2400)).toBe(24);
  rows[1]!.refused=true;
  expect(affordable(rows,2400)).toBe(12);
  for (const x of [-1,.5,NaN,Infinity]) expect(()=>affordable(rows,x)).toThrow();
  rows[1]!.cold.cpu_us=1200;
  expect(()=>affordable(rows,4800)).toThrow();
});

test('target substitutions cannot choose weights, splits, budgets or source milestones',()=>{
  const source=fixture();
  const before=choose(source);
  expect(before.every(c=>c.steps===96&&!c.censored)).toBe(true);
  const mixed=source.map((row,i)=>({...row,target:{return:i/31,chosen:12}}));
  // A caller must pass the explicit source fields. Unrecognized measurements
  // cannot even change the bytes of the resulting choices.
  expect(hash(choose(mixed))).toBe(hash(before));
  for(const edit of [{seed:11},{arm:'unknown'},{steps:24},{raw:'w:'+hash('substitute')},
      {model:[source[0]!.model]},{raw:[source[0]!.raw]},{source:[source[0]!.source]},
      {model:source[0]!.raw},{model:'w:'+hash('swap')},{cached:{cpu_us:1,wall_us:0}},
      {stage:'target'},{body:'g1'},{split:hash(final)},{refused:true},{passes:21}]) {
    const altered=source.slice();
    altered[0]=Object.assign({},source[0],edit);
    expect(()=>choose(altered)).toThrow();
  }
  expect(()=>choose(source.slice(7))).toThrow();
  const swapped=source.slice().reverse();
  expect(hash(choose(swapped))).toBe(hash(before));
});

test('paired bootstrap uses every original seed exactly once in its input',()=>{
  const a=cohort.map((seed,i)=>({seed,value:i+1}));
  expect(paired(a,a,true)).toEqual({estimate:1,low:1,high:1});
  expect(()=>paired(a,a.slice().reverse())).toThrow();
  expect(()=>paired(a.slice(1),a.slice(1))).toThrow();
  expect(()=>paired(a,[a[1]!,...a.slice(1)])).toThrow();
});

test('constant parity is insufficient and wrong reflection changes the observed route',()=>{
  expect(()=>auditSteering(initial(34).fill(0))).toThrow();
  const fixed=learner(53,'F').snapshot();
  expect(auditSteering(fixed)[0]![0]).toBeLessThan(0);
  const {truth,wrong}=routes(-1);
  const pose=lane(truth).world({x:1.75,y:truth.curve.firstRiseM,yaw:0});
  const reading={...pose,revision:truth.revision,tick:1,vxBody:.5};
  expect(Math.abs(lane(truth).observe(1,reading)[0])).toBeLessThan(1e-12);
  expect(Math.abs(lane(wrong).observe(1,reading)[0])).toBeGreaterThan(.3);
});

test('case denominators include each control and both signs without fitting to a destination',()=>{
  expect(sourceCases().length).toBe(20);
  for(const body of bodies) {
    const legs=body==='g1'||body==='optimus';
    const rows=targetCases(body,true);
    expect(rows.length).toBe(legs?36:50);
    expect(new Set(rows.map(hash)).size).toBe(rows.length);
    expect(targetCases(body,false).length).toBe(legs?8:40);
    for(const sign of [1,-1]) {
      for(const suite of ['bends','wrong-bends']) {
        expect(rows.filter(r=>r.suite===suite && r.side===sign).length).toBe(2);
      }
    }
  }
});

test('a flat checkpoint costs every planned start, a corrupt checkpoint still aborts',async()=>{
  const primary=initial(719137).fill(0);
  primary[48]=.52;
  const backup=initial(719137);
  const plant=await native();
  const protocol=setup({expected:''});
  try {
    for(const arm of methods) {
      for(const weights of [{primary,backup},{primary:backup,backup:primary}]) {
        const {gain,denial,calibrationCalls}=sourceDecision(arm,weights);
        expect([gain,denial,calibrationCalls]).toEqual([null,'uninformative steering model',0]);
        const starts=sourceCases();
        const results=starts.map(t=>evaluate({plant,protocol},
          'ackermann',arm,weights,gain,t,undefined,denial));
        expect(results.length).toBe(20);
        for(const [i,r] of results.entries()) {
          expect([r.pass,r.result,r.refusal]).toEqual([false,null,denial]);
          checkOutcome(r,starts[i]!,'ackermann',arm,gain,undefined,undefined,denial);
          expect(()=>checkOutcome(r,starts[i]!,'ackermann',arm,1)).toThrow();
        }
      }
    }
    expect(()=>sourceDecision('Ordinary',{primary,backup:backup.fill(NaN)})).toThrow('nonfinite prediction');
    expect(()=>sourceDecision('Schur',{primary,backup:new Float64Array()})).toThrow('invalid head input');
  } finally { plant.free?.(); }
});

test('offline default exactly follows the shipped actor and switches on the triggering sample',()=>{
  const primary=learner(43,'F').snapshot(), backup=initial(43);
  const weights={primary,backup};
  const {gain}=sourceDecision('Default',weights);
  expect(gain).toBeGreaterThan(0);
  for(const body of bodies) {
    const ctx=centreline(body==='diff-drive'?body:'ackermann');
    const actual=policy(body,'Default',weights,gain!,true);
    const expected=steeringPolicy(body,{seed:43,steps:96,augment:'a',raw:'b',weights:()=>weights});
    for (const y of [-.2,.13,.44]) expect(actual.decide([y,.25],ctx)).toEqual(expected.decide([y,.25],ctx));
    ctx.payloadY=.12;
    expect(actual.decide([-.4,.85],ctx)).toEqual(expected.decide([-.4,.85],ctx));
    expect(actual.counts()).toEqual(expected.counts());
    expect(actual.audit().first).toBe('payload');
    const projected=policy(body,'Projected',weights,1,true);
    expect(projected.decide([.18,.1],ctx)).toEqual(forward(backup,[.18,.1]));
    expect(projected.counts()).toEqual({calls:1,fallback:1});
    expect(policy(body,'Fixed',weights,1,true).decide([0,.1],ctx)).toEqual([0,0,1]);
  }
});

test('only an external byte pin opens the requested panel',()=>{
  const file=import.meta.path;
  const bytes=readFileSync(file);
  expect(readPinned(file,digest(bytes)).equals(bytes)).toBe(true);
  expect(()=>readPinned(file,hash('new panel'))).toThrow();
  expect(()=>readPinned(file,[digest(bytes)] as unknown as string)).toThrow();
});

test('joint success requires four bodies and a single missed walker start matters',()=>{
  expect(joint([.9,.9,1,1])).toBe(true);
  expect(joint([1,1,1,.875])).toBe(false);
  expect(()=>joint([1,1,1])).toThrow();
  expect(()=>joint([NaN,1,1,1])).toThrow();
});

test('real historical wheel replay binds actions, ignores only timing and preserves losses',async()=>{
  const plant=await native();
  try {
    const systems={plant,protocol:setup({expected:''})};
    const primary=learner(11,'F').snapshot();
    const weights={primary,backup:primary};
    const initial=heldOut[0]!;
    const trial={suite:'validation' as const,initial,index:0,side:1 as const};
    const run=()=>evaluate(systems,'ackermann','Fixed',weights,1,trial);
    const a=run(), b=run();
    if(!a.result||!b.result)throw new Error('unanticipated refusal');
    const direct=track(plant,'ackermann',initial,policy('ackermann','Fixed',weights,1,true).decide);
    expect(a.result.audit.samples).toEqual(150);
    expect(a.result.progress).toBeCloseTo(direct.progress,10);
    expect(a.result.heading).toBeCloseTo(direct.heading,10);
    expect(a.pass).toBe(true);
    checkOutcome(a,trial,'ackermann','Fixed',1);
    expect(()=>checkOutcome({...a,cost:{cpu_us:40,wall_us:0}},trial,'ackermann','Fixed',1)).toThrow();
    for(const g of [{force:3},{heading:.09},{progress:1},{fallen:true},{split:null},
        {audit:{...a.result.audit,calls:150}}]) {
      const fake=structuredClone(a);
      Object.assign(fake.result!,g);
      expect(()=>checkOutcome(fake,trial,'ackermann','Fixed',1)).toThrow();
    }
    b.cost.cpu_us+=123;
    b.result.audit.inference.cpu_us+=135;
    expect(observations([a])).toEqual(observations([b]));
    b.result.audit.actions=hash('different actions');
    expect(observations([a])).not.toEqual(observations([b]));
    expect(difference(null,a).lost).toBe(true);
    b.result.slip=1;
    a.result.slip=0;
    expect(difference(b,a).faults).toContain('slip');
    a.result.slip=.5;
    expect(difference(b,a).worsened).toContain('slip');
    a.result.peak=0;
    expect(difference(b,a).worsened).toContain('peak');
    expect(()=>difference({...b,index:1},a)).toThrow();
    expect(()=>evaluate(systems,'g1','Fixed',weights,1,trial)).toThrow();
  } finally {plant.free?.();}
});
