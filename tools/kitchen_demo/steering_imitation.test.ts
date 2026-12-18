import {expect,test} from 'bun:test';
import {fileURLToPath} from 'node:url';
import {lanePolicy, type Lane} from './steering_lane';
import {centreline} from './steering_policy';
import {learnLane,type Demonstration} from './steering_imitation';

const target = {x:13,y:12,yaw:2.5,revision:7,units:'m,rad'} as const;
function demo(yaw:number, local:(i:number)=>[number,number]): Demonstration {
  const points=Array.from({length:13},(_,i)=>{
    const [x,y]=local(i);
    return {x:4+x*Math.cos(yaw)-y*Math.sin(yaw), y:8+x*Math.sin(yaw)+y*Math.cos(yaw)};
  });
  return {units:'m,rad',yaw,points};
}

test('a frozen fit reuses signed curvature after a frame change and never rewrites a known target',()=>{
  for(const yaw of [Math.PI-1e-9,-Math.PI,.21,-.93]) for(const k of [-.463,.312,0]) {
    const input=demo(yaw,i=>k ? [Math.sin(k*i*.31)/k,(1-Math.cos(k*i*.31))/k] : [.31*i,0]);
    const model=learnLane(input);
    expect(model.maxM).toBeLessThan(1e-10);
    input.points[3]!.y=100;
    for(const sign of [-1,1] as const){
      const emitted=model.at(target,sign);
      const {curve,...base}=emitted;
      expect(base).toEqual(target);
      expect(curve?.kind).toBe('arc');
      if(curve?.kind==='arc')expect(curve.curvaturePerM).toBeCloseTo(k*sign,10);
      expect(()=>model.at(emitted,1)).toThrow('already');
      expect(()=>model.at(target,0 as 1)).toThrow();
    }
  }
});

test('one signed S bend transfers like an explicit reflection and refit across the heading cut',()=>{
  for(const a of [-.137,.192]){
    const height=(x:number)=>a*(1-Math.cos(2*Math.PI*x/4.315));
    const src=demo(2.41,i=>[i*.31,height(i*.31)]);
    const fit=learnLane(src);
    for(const side of [-1,1] as const){
      const explicit=demo(-3.14,i=>[i*.31,side*height(i*.31)]);
      const rotated=learnLane(explicit).at(target,1).curve;
      const learned=fit.at(target,side).curve;
      if(learned?.kind!=='sine'||rotated?.kind!=='sine')throw Error('missed S bend');
      expect(learned.wavelengthM).toBe(4.315);
      expect(learned.amplitudeM).toBeCloseTo(a*side,11);
      expect(learned.amplitudeM).toBeCloseTo(rotated.amplitudeM,11);
      expect(learned.wavelengthM).toBe(rotated.wavelengthM);
    }
  }
});

test('refuse the 13-point arc and S bend ambiguity despite a millimetre training error',()=>{
  const arc=(x:number)=>(1-Math.sqrt(1-(.026*x)**2))/.026;
  const sine=(x:number)=>.03*(1-Math.cos(Math.PI*x/3));
  const points=Array.from({length:13},(_,i)=>{
    const x=.14*i, y=(arc(x)+sine(x))/2;
    expect(Math.abs(arc(x)-y)).toBeLessThan(.0011);
    expect(Math.abs(sine(x)-y)).toBeLessThan(.0011);
    return {x,y};
  });
  expect(Math.abs(arc(4.8)-sine(4.8))).toBeGreaterThan(.27);
  expect(()=>learnLane({units:'m,rad',yaw:0,points})).toThrow('length');
  // Dense early measurements can conceal uncertain extrapolation even
  // after the minimum travel requirement has been met.
  const uneven=Array.from({length:46},(_,i)=>{
    const x=i<40?.0101*i:39*.0101+(i-39)*(3.51-39*.0101)/6;
    return {x,y:.04*(1-Math.cos(2*Math.PI*x/3))+.01*Math.sin(5*x)};
  });
  expect(()=>learnLane({units:'m,rad',yaw:0,points:uneven})).toThrow('ambiguous');
});

test('bad units, broken sampling, missing positions, reverse travel and excessive curvature are refused',()=>{
  const src=demo(0,i=>[.31*i,0]);
  const broken=src.points.slice();
  broken[9]=broken[8]!;
  for (const points of [broken,src.points.slice(1),src.points.slice().reverse(),
      [...src.points,{x:NaN,y:0}],demo(0,i=>[Math.sin(.2*i)/.6,(1-Math.cos(.2*i))/.6]).points]){
    expect(()=>learnLane({...src,points})).toThrow();
  }
  expect(()=>learnLane({...src,yaw:Infinity})).toThrow();
  expect(()=>learnLane({...src,units:'cm' as 'm,rad'})).toThrow();
});

test('fit at the physical limit and reject excessive bends even after the constrained solve',()=>{
  for(const sign of [1,-1]){
    const k = .5*sign, a = k*4/(Math.PI**2);
    const arc = demo(-3.1,i=>[Math.sin(k*i*.32)/k,(1-Math.cos(k*i*.32))/k]);
    const turn = learnLane(arc).at(target,1).curve;
    if(turn?.kind!=='arc') throw new Error('expected arc');
    expect(turn.curvaturePerM).toBeCloseTo(k,11);
    expect(Math.abs(turn.curvaturePerM)).toBeLessThanOrEqual(.5);
    const bend = (scale:number)=>demo(-.723,i=>[i*.31,scale*a*(1-Math.cos(i*.31*Math.PI/2))]);
    const observed = learnLane(bend(1.01));
    const curve = observed.at(target,-1).curve;
    if(curve?.kind!=='sine') throw new Error('expected S bend');
    const w = 2*Math.PI/curve.wavelengthM;
    expect(Math.abs(curve.amplitudeM*w*w)).toBeLessThanOrEqual(.5);
    expect(Math.sign(curve.amplitudeM)).toBe(-sign);
    expect(observed.maxM).toBeLessThan(.01);
    expect(()=>learnLane(bend(1.6))).toThrow('unsupported');
  }
});

test('a saved mirrored fit turns right on all four platforms and stops on a context break',async()=>{
  const path = fileURLToPath(new URL('./steering_lane_study.ts',import.meta.url));
  const run = async (input:string)=>{
    const child = Bun.spawn([process.execPath,path,'--learn','-'],{
      stdin:'pipe',stdout:'pipe',stderr:'pipe',timeout:10_000,
    });
    child.stdin.write(input);
    child.stdin.end();
    const [status,stdout,stderr] = await Promise.all([
      child.exited,new Response(child.stdout).text(),new Response(child.stderr).text(),
    ]);
    return {status,stdout,stderr};
  };
  const k = .32;
  const source = demo(1.6,i=>[Math.sin(k*.32*i)/k,(1-Math.cos(k*.32*i))/k]);
  const request = {...source,target,side:-1};
  const reply = await run(JSON.stringify(request));
  expect(reply.stderr).toBe('');
  expect(reply.status).toBe(0);
  const frame: Lane = JSON.parse(reply.stdout);
  expect(frame).toEqual(learnLane(source).at(target,-1));
  for (const body of ['ackermann','diff-drive','g1','optimus'] as const) {
    const policy = lanePolicy(frame,body);
    const ctx = centreline(body==='diff-drive' ? body : 'ackermann');
    const at = (tick:number)=>policy.at(tick,{...target,vxBody:.1,tick},ctx);
    expect(at(0).action[0]).toBeLessThan(0);
    ctx.payloadY = .12;
    expect(at(1)).toMatchObject({reason:'payload',action:[0,0,1]});
    expect(policy.counts()).toEqual({calls:0,fallback:1});
  }
  for (const bad of ['{',JSON.stringify({...request,target:frame}),JSON.stringify({...request,side:0})]) {
    const result = await run(bad);
    expect(result.status).not.toBe(0);
    expect(result.stdout).toBe('');
    expect(result.stderr).toMatch(/invalid demonstration JSON|already has a curve|invalid reflection/);
  }
},30_000);

// Ordinary augmentation can also mirror all the samples in the destination
// frame and fit again. Compare actual actions, including away from launch.
function compareRefit(trace: Demonstration, start: Lane) {
  const anchor = trace.points[0]!;
  const c = Math.cos(trace.yaw+start.yaw), s = Math.sin(trace.yaw+start.yaw);
  const points = trace.points.map(p=>{
    const dx = p.x-anchor.x, dy = p.y-anchor.y;
    return {x:start.x+c*dx+s*dy,y:start.y+s*dx-c*dy};
  });
  const explicit = learnLane({units:trace.units,yaw:start.yaw,points}).at(start,1);
  const shared = learnLane(trace).at(start,-1);
  const a = lanePolicy(explicit,'diff-drive'), b = lanePolicy(shared,'diff-drive');
  const ctx = centreline('diff-drive');
  for (const [tick,p] of points.entries()) {
    const reading = {...p,yaw:start.yaw,tick,revision:start.revision,vxBody:.8};
    const expected = a.at(tick,reading,ctx).action;
    const actual = b.at(tick,reading,ctx).action;
    actual.forEach((v,i)=>expect(v).toBeCloseTo(expected[i]!,10));
  }
}

test('one recorded tug demonstration controls both wheel bodies under the withheld mirrored route',async()=>{
  const {imitationStudy} = await import('./steering_lane_study');
  const bodies = ['ackermann','diff-drive'] as const;
  const [a,d] = await imitationStudy(bodies,1);
  if (!a || !d) throw new Error('missing chassis');
  expect(a.courses[0]!.trace).toBe(d.courses[0]!.trace);
  expect(a.courses).toEqual(d.courses);
  expect(a.courses[0]?.trace.points).toHaveLength(13);
  for (const c of d.courses) compareRefit(c.trace,c.target);
  for (const result of [a,d]) {
    expect(result.count).toBe(56);
    expect(result.clean).toBe(true);
    expect(result.rows.filter(r=>r.side===-1)).toHaveLength(28);
    for (const r of result.rows) {
      expect(r.learned.pass && r.noisy.pass && r.known.pass).toBe(true);
      expect(r.learned.slip+r.learned.force+r.learned.fallback).toBe(0);
      if (r.side===1) expect(r.noMirror.trace).toBe(r.learned.trace);
    }
    expect(result.totals.find(r=>r.method==='noMirror')?.wins).toBeGreaterThan(0);
    const totals = (method: string) => result.totals.find(r=>r.method===method)!;
    // The diff-drive happens to finish on target even on a straight line.
    // Require that counterexample and distinguish the paths throughout.
    if (result.body==='diff-drive') expect(totals('straight').passes).toBe(56);
    else expect(totals('straight').wins).toBeGreaterThan(0);
    expect(totals('learned').meanRmsM).toBeLessThan(totals('straight').meanRmsM);
    expect(totals('learned').meanRmsRad).toBeLessThan(totals('straight').meanRmsRad);
    expect(Math.abs(totals('learned').meanRmsM-totals('known').meanRmsM)).toBeLessThan(.005);
    const [arc] = await imitationStudy([result.body],0);
    if (!arc) throw new Error('missing arc');
    if (arc.body==='diff-drive') for (const c of arc.courses) compareRefit(c.trace,c.target);
    expect(arc.totals.find(r=>r.method==='straight')?.wins).toBeGreaterThan(0);
    expect(arc.totals.find(r=>r.method==='learned')?.passes).toBe(56);
  }
  await expect(imitationStudy(['g1'],-1)).rejects.toThrow('unknown course');
},60_000);
