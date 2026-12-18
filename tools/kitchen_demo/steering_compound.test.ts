import {expect,test} from 'bun:test';
import {fileURLToPath} from 'node:url';
import {compoundProfile,learnCompound,placeCompound,type Compound} from './steering_compound';
import {lane,lanePolicy,type Lane} from './steering_lane';
import {compoundStudy} from './steering_lane_study';
import {centreline,digest} from './steering_policy';

const target={x:14,y:12,yaw:2.74,units:'m,rad',revision:9} as const;
const shape:Compound={kind:'compound',firstRunM:1.65,secondRunM:2.1,firstRiseM:.192,secondRiseM:-.283};
function demonstration(yaw:number,sign=1) {
  // Independently integrate the derivative 30t²(1-t)².
  const f=(x:number)=>x<0?0:x>1?1:10*x**3-15*x**4+6*x**5;
  const points=Array.from({length:17},(_,i)=>{
    const x=.30*i, y=sign*(.192*f(x/1.65)-.283*f((x-1.65)/2.1));
    return {x:3+x*Math.cos(yaw)-y*Math.sin(yaw),y:7+x*Math.sin(yaw)+y*Math.cos(yaw)};
  });
  return {points,yaw,units:'m,rad' as const};
}

test('fit unequal runs after a rigid motion and reuse the same curve under reflection',()=>{
  for(const yaw of [Math.PI,-Math.PI+.0001,.7]){
    const src=demonstration(yaw);
    const fit=learnCompound(src);
    expect(fit.rmsM).toBeLessThan(1e-12);
    expect(fit.curve.firstRunM).toBe(shape.firstRunM);
    expect(fit.curve.secondRunM).toBe(shape.secondRunM);
    src.points[1]={x:100,y:-50};
    const flipped=placeCompound(fit.curve,target,-1);
    expect(flipped.curve.firstRiseM).toBeCloseTo(-shape.firstRiseM,11);
    expect(flipped.curve.secondRiseM).toBeCloseTo(-shape.secondRiseM,11);
    expect(placeCompound(flipped.curve,target,-1).curve).toEqual(fit.curve);
    expect(()=>placeCompound(fit.curve,flipped,1)).toThrow('already');
    const refit=learnCompound(demonstration(target.yaw,-1));
    const a=lanePolicy(flipped,'g1'),b=lanePolicy({...target,curve:refit.curve},'g1');
    const ctx=centreline('ackermann');
    for(const [tick,x] of [.42,1.4,2.2,3.25,4.6].entries()){
      const r={...lane(target).world({x,y:-.04,yaw:.12}),tick,revision:9,vxBody:.3};
      const actual=a.at(tick,r,ctx).action,expected=b.at(tick,r,ctx).action;
      actual.forEach((v,i)=>expect(v).toBeCloseTo(expected[i]!,10));
    }
  }
});

test('both joins have continuous normal and curvature and the projection recovers an offset foot',()=>{
  const curve={...shape},profile=compoundProfile(curve),path=lane({...target,curve});
  curve.firstRiseM=-.4;
  for(const x of [0,1.65,3.75])for(const dx of [-1e-8,0,1e-8]){
    const p=profile.at(x+dx);
    expect(Math.abs(p.slope)).toBeLessThan(1e-12);
    expect(Math.abs(p.bend)).toBeLessThan(1e-6);
  }
  for(const x of [-.1,.35,1.1,1.65,1.92,3.2,3.75,4.8]) {
    const p=profile.at(x),a=Math.atan(p.slope);
    const d=-.41;
    const pose=path.world({x:x-d*Math.sin(a),y:p.y+d*Math.cos(a),yaw:a});
    const v=path.measure(3,{...pose,tick:3,revision:9,vxBody:.5});
    expect(v.input[0]).toBeCloseTo(-d,10);
    expect(v.curvature).toBeCloseTo(p.bend/(1+p.slope**2)**1.5,10);
    expect(Math.abs(v.curvature)).toBeLessThanOrEqual(.5);
  }
  expect(()=>profile.foot(2,10)).toThrow('ambiguous');
});

test('reject malformed, reversed, sparse and off-family traces and invalid geometry',()=>{
  const src=demonstration(0),points=src.points;
  for (const sample of [{...src,yaw:NaN},{...src,points:points.slice(0,15)},
    {...src,points:points.toReversed()},{...src,points:points.filter((_,i)=>i!==7)},
    {...src,points:points.map((p,i)=>i===6?{x:p.x,y:NaN}:p)},
    {...src,points:points.map(p=>({...p,y:p.y+.2*(p.x-3)}))}]){
    expect(()=>learnCompound(sample)).toThrow();
  }
  expect(()=>learnCompound({...src,units:'inches' as 'm,rad'})).toThrow();
  const tilted=points.map((p,i)=>({x:p.x,y:7+.035*i}));
  expect(()=>learnCompound({...src,points:tilted})).toThrow('unsupported');
  for(const d of [{firstRunM:1.4},{secondRunM:NaN},{firstRiseM:.45},{secondRiseM:Infinity}]) {
    expect(()=>lane({...target,curve:{...shape,...d}})).toThrow();
  }
  expect(()=>placeCompound(shape,target,0 as 1)).toThrow();
});

test('sampling boundaries survive rotation and both shifts remain bounded with noisy observations',()=>{
  for(const yaw of [0,.9,Math.PI,-2.41]) {
    const points=Array.from({length:15},(_,i)=>{
      const x=i<11?i*.4:4+.1*(i-10);
      return {x:12+x*Math.cos(yaw),y:14+x*Math.sin(yaw)};
    });
    const result=learnCompound({units:'m,rad',yaw,points});
    expect(result.maxM).toBeLessThan(1e-12);
  }
  const src=demonstration(.9);
  const noisy=learnCompound({...src,points:src.points.map(({x,y},i)=>
    ({x:x+.003*Math.sin(i),y:y+.003*Math.cos(3*i)}))});
  expect(noisy.rmsM).toBeLessThan(.006);
  const actual=compoundProfile(noisy.curve),expected=compoundProfile(shape);
  for(let i=0;i<=100;i++) {
    const p=actual.at(i*.05);
    expect(Math.abs(p.bend)).toBeLessThanOrEqual(.5);
    expect(Math.abs(p.y-expected.at(i*.05).y)).toBeLessThan(.012);
  }
});

test('the four controllers stop without curvature feedforward on the triggering sample',()=>{
  const route=placeCompound(shape,target,1);
  for(const body of ['ackermann','diff-drive','g1','optimus'] as const){
    const ctx=centreline(body==='diff-drive'?body:'ackermann'), actor=lanePolicy(route,body);
    const pose=lane(route).world({x:.4,y:0,yaw:0});
    const r={...pose,vxBody:.25,revision:9,tick:3};
    expect(actor.at(3,r,ctx).action[0]).toBeGreaterThan(0);
    for(const fault of [{terrain:'patch'},{payloadY:.12},{contact:'bumper'}] as const){
      expect(actor.at(3,r,{...ctx,...fault}).action).toEqual([0,0,1]);
    }
    expect(()=>actor.at(4,r,ctx)).toThrow('stale');
    expect(actor.counts()).toEqual({calls:0,fallback:3});
  }
});

test('one measured source serves both chassis and the held-out scoring detects the wrong turn',async()=>{
  const [a,d]=await compoundStudy(['ackermann','diff-drive'],1);
  if(!a || !d)throw new Error('missing trial');
  expect(a.pin).toBe(d.pin);
  expect(a.panel).toBe(d.panel);
  expect(a.panel[0]?.trace.points).toHaveLength(16);
  for(const result of [a,d]){
    expect(result.count).toBe(40);
    expect(result.clean).toBe(true);
    expect(result.deltaM).toBeNull();
    const left=result.rows.filter(r=>r.side===-1);
    expect(left.some(r=>r.learned.pass && !r.noMirror.pass)).toBe(true);
    for(const row of left)expect(row.learned.trace).not.toBe(row.noMirror.trace);
  }
});

test('fit from stdin, reload and execute the serialized route in another process',async()=>{
  const path=fileURLToPath(new URL('./steering_lane_study.ts',import.meta.url));
  function run(input:string,...args:string[]){
    const child=Bun.spawnSync([process.execPath,path,...args],{
      stdin:Buffer.from(input),stdout:'pipe',stderr:'pipe',timeout:10000,
    });
    return {status:child.exitCode,out:child.stdout.toString(),err:child.stderr.toString()};
  }
  const [source]=await compoundStudy(['diff-drive'],1);
  const course=source?.panel[0];
  const trial=source?.rows.find(r=>r.start===0 && r.side===-1);
  if(!course || !trial)throw new Error('missing transfer trial');
  const trace={...course.trace,target:course.target,side:-1};
  const saved=run(JSON.stringify(trace),'--learn-compound','-');
  expect(saved.err).toBe('');
  expect(saved.status).toBe(0);
  const frame:Lane=await new Response(saved.out).json();
  expect(frame).toEqual(placeCompound(course.fit.curve,course.target,-1));
  const replay=run(saved.out,'--drive','-','diff-drive','0');
  expect(replay.err).toBe('');
  expect(replay.status).toBe(0);
  expect(await new Response(replay.out).json()).toMatchObject({clean:true,route:digest(saved.out),
    body:'diff-drive',start:0,commandHash:trial.learned.commandHash});
  const malformed=run('{','--drive','-','ackermann');
  expect(malformed.status).not.toBe(0);
  expect(malformed.err).toMatch(/invalid lane JSON/);
  const bad=run(saved.out,'--drive','-','g1','4');
  expect(bad.status).not.toBe(0);
  expect(bad.out).toBe('');
  expect(bad.err).toMatch(/unknown start/);
},30000);
