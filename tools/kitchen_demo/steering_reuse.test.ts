import {test,expect} from 'bun:test';
import {affordable, auditSteering, checkSplit, choose, cohort, final, hash, methods, milestone, paired,
  routes, validation, type Look} from './steering_reuse';
import {prefixes} from './steering_native';
import {initial} from './steering_policy';
import {learner} from './steering_orbit';
import {lane} from './steering_lane';

function fixture():Look[] {
  // Synthetic boundary cases for the selection algorithm only.
  const split=hash(validation);
  return cohort.flatMap(seed=>methods.flatMap(arm=>prefixes.map(steps=>({
    seed,arm,steps,source:hash([seed,steps]),model:'w:'+hash([arm,seed,steps]),raw:'w:'+hash([steps,seed]),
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
