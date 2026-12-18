import {expect,test} from 'bun:test';
import assert from 'node:assert/strict';
import {WORLD_SUBSTEP_S as dt} from '../../web/src/kitchen/world_fleet';
import {contactForceZ,gravity,observe,type SolvedStep} from './contact_sensors';
import {cases,command,drive,key} from './contact_turns';
import {bindings} from './steering_walk';

const rest=():SolvedStep=>({
  layout:{id:'walker',body:'g1',joints:['a','b'],feet:['left_ankle_roll_link','right_ankle_roll_link']},
  time:0,q:Float64Array.of(0,0,0,1,0,0,0,0,0),v:Float64Array.of(0,0,0,0,0,0,0,0),fz:[5,5.1],
});

test('specific force uses body axes at the end of the interval, gyro already has body axes',()=>{
  const a=rest(),b={...rest(),time:dt};
  const level=observe(a,b);
  expect(level.specificMps2).toEqual([0,0,gravity]);
  expect(level.switches).toEqual([false,true]);
  b.v[2]=-gravity*dt;
  expect(Math.hypot(...observe(a,b).specificMps2)).toBeLessThan(1e-12);
  b.q.set([Math.SQRT1_2,0,0,Math.SQRT1_2,.7,-.2],3);
  b.v.set([dt,2*dt,0,.1,.2,.3]);
  const sample=observe(a,b);
  expect(sample.specificMps2[0]).toBeCloseTo(2,12);
  expect(sample.specificMps2[1]).toBeCloseTo(-1,12);
  expect(sample.gyroRadS).toEqual([.1,.2,.3]);
  expect(sample.encodersRad).toEqual([.7,-.2]);
  b.q.fill(0);
  expect(sample.encodersRad).toEqual([.7,-.2]);
});

test('translation and a common yaw leave tilted proprioception unchanged across the quaternion double cover',()=>{
  const a=rest(), b={...rest(),time:dt};
  a.v.set([.7,.2,.1]);
  b.v.set([.701,.199,.104,.2,-.1,.5]);
  b.q.set([.8,.6,0,0],3);
  const reference=observe(a,b);
  for(const angle of [Math.PI/4,-1.9,Math.PI,2*Math.PI]) {
    const transform=(s:SolvedStep)=>{
      const {q,v}=s, c=Math.cos(angle),d=Math.sin(angle),w=Math.cos(angle/2),z=Math.sin(angle/2);
      const next={...s,q:q.slice(),v:v.slice()};
      next.q.set([10,-6,3,w*q[3]!,w*q[4]!,z*q[4]!,z*q[3]!]);
      next.v.set([c*v[0]!-d*v[1]!,d*v[0]!+c*v[1]!]);
      return next;
    };
    const sample=observe(transform(a),transform(b));
    expect({...sample,specificMps2:[]}).toEqual({...reference,specificMps2:[]});
    for(const [j,f] of reference.specificMps2.entries()) expect(sample.specificMps2[j]).toBeCloseTo(f,10);
  }
});

test('reject bad clocks, missing or swapped channels, invalid rotations and nonfinite differences',()=>{
  const a=rest(),b={...rest(),time:dt};
  for(const time of [0,2*dt,dt/2,NaN,Infinity]) expect(()=>observe(a,{...b,time})).toThrow();
  for(const fz of [[],[1],[1,NaN],[2,3,4]])expect(()=>observe(a,{...b,fz})).toThrow();
  for(const change of [{id:'other'},{feet:a.layout.feet.toReversed()},{joints:['b','a']},{joints:['a','a']},{joints:[]}]){
    expect(()=>observe(a,{...b,layout:{...b.layout,...change}})).toThrow(/layout/);
  }
  expect(()=>observe(a,{...b,q:b.q.slice(1)})).toThrow();
  expect(()=>observe(a,{...b,v:b.v.slice(1)})).toThrow();
  expect(()=>observe(a,{...b,q:b.q.slice().fill(0)})).toThrow(/rotation/);
  b.v[0]=Number.MAX_VALUE;
  expect(()=>observe(a,b)).toThrow(/specific/);
  a.v[0]=NaN;
  expect(()=>observe(a,b)).toThrow(/data/);
});

test('reconstruct signed forces in the normal and both tangent directions',()=>{
  const records=new Float64Array(3*18);
  for(let k=0;k<3;k++){
    const i=18*k;
    records.set([0,1],i);
    records[i+[7,14,17][k]!]=1;
    records[i+9+k]=2**k;
  }
  expect(contactForceZ(records,1)).toBe(7);
  expect(contactForceZ(records,0)).toBe(-7);
  expect(contactForceZ(records,2)).toBe(0);
  expect(()=>contactForceZ(records.slice(1),0)).toThrow();
  records[9]=NaN;
  expect(()=>contactForceZ(records,1)).toThrow();
});

test('paired controls preserve the integrated twist and relative load onset',()=>{
  expect(cases(false)).toHaveLength(16);
  const all=cases(true);
  expect(all).toHaveLength(64);
  expect(new Set(all.map(key)).size).toBe(64);
  for(const c of all) {
    const u=command(c);
    expect(u.vx*u.steps*dt).toBeCloseTo(.9,13);
    expect(u.wz*u.steps*dt).toBeCloseTo(c.side*1.65,13);
    expect(u.loadAfter).toBe(c.loaded?u.steps/5:null);
  }
});

test('a loaded turn uses current contacts on the exact sample the right foot lifts on both bodies',async()=>{
  const b=await bindings();
  for(const body of ['g1','optimus'] as const) {
    const {sensors,truth,metrics}=drive(b,{body,wet:false,loaded:true,yaw:Math.PI/4,side:1,dilation:1});
    expect(sensors.samples).toHaveLength(1250);
    expect(truth.steps).toHaveLength(1250);
    expect(metrics.maxForceResidualN).toBeLessThan(1e-8);
    expect(metrics.maxLagResidualN).toBeLessThan(1e-8);
    expect(metrics.firstFallS).toBeNull();
    const edge=sensors.samples[74],lag=truth.steps[74];
    assert(edge && lag);
    expect(lag.controllerN[1]).toBeGreaterThan(200);
    expect(edge.switches[1]).toBeFalse();
    expect(edge.fzN[1]).toBe(0);
    expect(Object.keys(edge).sort()).toEqual(['encodersRad','endS','fzN','gyroRadS','specificMps2','switches']);
    let stale=0;
    for(const [i,s] of sensors.samples.entries()){
      const t=truth.steps[i];
      assert(t && t.endS===s.endS && Math.abs(s.endS-truth.initial.endS-(i+1)*dt)<1e-9);
      assert(s.encodersRad.length===sensors.layout.joints.length);
      stale+=t.controllerN.filter((n,j)=>(n>5)!==s.switches[j]).length;
    }
    expect(stale).toBeGreaterThan(0);
    expect(metrics.staleOff+metrics.staleOn).toBe(stale);
  }
},30000);
