import {expect,test} from 'bun:test';
import assert from 'node:assert/strict';
import {contactHistory,examples,fit,type Example} from './contact_forecast';
import {primary,score} from './contact_forecast_study';
import {cases,drive} from './contact_turns';
import {bindings} from './steering_walk';

function sample(i:number,left=true,right=false) {
  return {endS:i*.004,gyroRadS:[1,2,3],specificMps2:[4,5,6],
    switches:[left,right],fzN:[left?100:0,right?200:0]};
}

test('a sagittal mirror exchanges feet, preserves polar xz and axial y and reverses the odd block',()=>{
  const a=contactHistory(),b=contactHistory();
  for(let i=0;i<=40;i++) {
    const s=sample(i),u=a(s),v=b({...s,gyroRadS:[-1,2,-3],specificMps2:[4,-5,6],
      switches:[false,true],fzN:[0,100]});
    if(i<40) {
      expect(u).toBeNull();
      expect(v).toBeNull();
    } else {
      assert(u && v);
      expect(u.full.even).toEqual(v.full.even);
      expect(u.full.odd).toEqual(v.full.odd.map(x=>-x));
      expect(u.current).toEqual([v.current[1],v.current[0]]);
      expect(u.full.even[5]).toBe(2);
      expect(u.full.odd.slice(3,5)).toEqual([1,3]);
    }
  }
});

test('training charges for history and future, and a live window never sees the next reading',()=>{
  const data=Array.from({length:62},(_,i)=>sample(i,i<50));
  const first=examples(data,51);
  expect(first).toHaveLength(1);
  const [row]=first;
  assert(row);
  expect(row.future).toEqual([-1,-1]);
  const stream=contactHistory();
  for(let i=0;i<40;i++) stream(data[i]!);
  expect(stream(data[40]!)).toEqual(row.input);
  data[51]={...sample(51),endS:NaN};
  expect(examples(data,51)).toEqual(first);
  expect(()=>examples(data,52)).toThrow(/consecutive/);
  for(const n of [50,51.5,63]) expect(()=>examples(data,n)).toThrow(/prefix/);
  data[50]=sample(50);
  expect(examples(data,51)).toEqual([{input:row.input,future:[1,-1]}]);
});

test('reject stale time, bad channels, missing support and switches at the cutoff',()=>{
  const read=contactHistory();
  expect(()=>read(sample(0,false,false))).toThrow(/support/);
  read(sample(0));
  for(const i of [0,2]) expect(()=>read(sample(i))).toThrow(/consecutive/);
  expect(()=>read({...sample(1),gyroRadS:[1,2]})).toThrow(/vector/);
  expect(()=>read({...sample(1),specificMps2:[0,Infinity,0]})).toThrow(/vector/);
  expect(()=>read({...sample(1),fzN:[5,0]})).toThrow(/switches/);
  expect(()=>fit([],'tied')).toThrow(/empty/);
});

test('phase control uses a completed bout and flips exactly ten ticks before its predicted end',()=>{
  const data=Array.from({length:71},(_,i)=>sample(i,i<5 || (i>=25 && i<45)));
  // Off on [5,25), then again at 45. Expect contact at 65.
  const rows=examples(data),phase=fit([],'phase');
  const before=rows[14],at=rows[15];
  assert(before && at);
  expect(phase(before.input)[0]).toBe(-1);
  expect(phase(at.input)[0]).toBe(1);
  expect(fit([],'persist')(at.input)[0]).toBe(-1);
});

test('a constant row has the closed-form ridge solution including regularized bias',()=>{
  const rows=examples(Array.from({length:51},(_,i)=>sample(i)));
  const [row]=rows;
  assert(row);
  const frame=row.input;
  const norm=frame.full.odd.reduce((a,x)=>a+x*x,0);
  const value=norm/(norm+.001);
  for(const arm of ['tied','augmented'] as const) {
    const [l,r]=fit(rows,arm)(frame);
    expect(l).toBeCloseTo(value,11);
    expect(r).toBeCloseTo(-value,11);
  }
  const sum=frame.full.even.reduce((a,x)=>a+x*x,norm);
  expect(fit(rows,'raw')(frame)[0]).toBeCloseTo(sum/(sum+.001),11);
});

test('score counts changes, steady mistakes and balanced error without hiding a lost comparison',()=>{
  const [row]=examples(Array.from({length:51},(_,i)=>sample(i)));
  assert(row);
  const {input}=row;
  const rows:Example[]=[{input,future:[-1,1]},{input,future:[1,1]}];
  expect(score(rows,[[1,1],[-1,1]])).toEqual({
    n:4,miss:2,neg:1,fp:1,onChange:1,changes:3,error:.5,ber:2/3,transition:1/3,steady:1});
  expect(()=>score(rows,[[NaN,1],[1,1]])).toThrow();
  expect(()=>score(rows.slice(1),[[1,1]])).toThrow();
  const base={raw:.25,tied:.1,augmented:.1,persist:.2,switchOnly:.2,phase:.04,swapOnly:.2};
  expect(primary(base)).toBe(true);
  expect(primary({...base,persist:.11})).toBe(false);
  expect(primary({...base,augmented:.09})).toBe(false);
  expect(primary({...base,raw:.11})).toBe(false);
  expect(primary({...base,raw:0,tied:0})).toBe(false);
  expect(primary({...base,persist:Infinity})).toBe(false);
});

test('a G1 fit transfers to real Optimus intervals, matches augmentation and responds to history',async()=>{
  const b=await bindings();
  const rows=examples(drive(b,cases(true)[0]!).sensors.samples,250);
  const testCase=cases(true).find(t=>t.body==='optimus' && t.yaw>0 && t.side===-1 && !t.wet && !t.loaded)!;
  const held=examples(drive(b,testCase).sensors.samples);
  const tied=fit(rows,'tied'),augmented=fit(rows,'augmented'),wrong=fit(rows,'swapOnly');
  let gap=0,historyEffect=0,signEffect=0;
  for(const {input} of held) {
    const y=tied(input),a=augmented(input),w=wrong(input);
    const {even,odd}=input.full;
    const swapped=tied({...input,full:{even,odd:odd.map(v=>-v)}});
    const stale=tied({...input,full:{even,odd:odd.map((v,i)=>i<5?v:0)}});
    gap=Math.max(gap,Math.abs(y[0]-a[0]),Math.abs(y[1]-a[1]));
    historyEffect=Math.max(historyEffect,Math.abs(y[0]-stale[0]));
    signEffect=Math.max(signEffect,Math.abs(y[0]-w[0]));
    expect(swapped).toEqual([y[1],y[0]]);
  }
  expect(gap).toBeLessThan(1e-8);
  expect(historyEffect).toBeGreaterThan(.01);
  expect(signEffect).toBeGreaterThan(.01);
});
