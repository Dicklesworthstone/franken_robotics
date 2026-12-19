import {test, expect} from 'bun:test';
import {acquire, nativeController, nativePanel, panelBytes, prefixes, supervisor, verifyTraining,
  type NativePoint, type Timing} from './steering_native';
import {centreline, digest, forward, freeze, initial, learn, tie, type Action} from './steering_policy';
import {drive, native, teacher, track, type WheelTick} from './steering_study';
import {learner} from './steering_orbit';
import {steeringPanel, wheelAction} from './steering_default';
import {compareStarts,referenceModels,wheelCases} from './steering_native_study';

const seed = 11;
test('a timing record cannot silently substitute a different factorization, source or cost',async()=>{
  const plant=await native();
  try {
    const input=acquire(plant,seed);
    // Metadata boundary cases only. These counts are not experiment data.
    const rows:Timing[]=prefixes.slice(0,2).map(n=>({
      seed,steps:n,kind:'Schur',source:digest(input.prefix(n).bytes),model:'w:'+'1'.repeat(64),
      raw:'w:'+'2'.repeat(64),virtual:n,features:n,validation_features:2,
      backup_forwards:12*n,backup_backwards:12*n,ranks:[9,8],factors:[9,8],fallback:false,defect:0,
      setup_ns:10,preprocess_ns:n,features_and_moments_ns:n,backup_ns:2*n,averaging_ns:12,
      prepare_ns:3,solve_ns:4,export_ns:5,elapsed_ns:10*n,
    }));
    const check=(xs:Timing[],cpu=51,wall=71)=>verifyTraining(seed,'Schur',input,24,xs,cpu,wall);
    check(rows);
    for(const bad of [{factors:'9,8'},{ranks:['9',8]},{ranks:[8,9]},{fallback:undefined},
      {fallback:true},{source:rows[0]!.source},{elapsed_ns:120},{backup_ns:1},{setup_ns:11},
      {features:48},{backup_forwards:0},{virtual:12},{solve_ns:NaN},{export_ns:-1}]) {
      expect(()=>check([rows[0]!,Object.assign({},rows[1],bad)])).toThrow();
    }
    expect(()=>check(rows.slice(1))).toThrow();
    expect(()=>check(rows,0)).toThrow();
    expect(()=>check(rows,1,Infinity)).toThrow();
  } finally {plant.free?.();}
});
const makePanel = async () => {
  const plant = await native();
  try {
    const input=acquire(plant,seed), fit=learner(seed,'B'), raw=initial(seed);
    const files=new Map<string,Buffer>(), points: NativePoint[]=[];
    for (const [i,clip] of input.data.entries()) {
      fit.update(clip.samples);
      learn(raw,clip.samples,'raw');
      const steps=(i+1)*12;
      if (!prefixes.includes(steps)) continue;
      const player=freeze(fit.snapshot()), backup=freeze(raw);
      files.set(steps+'.safetensors',player.bytes);
      files.set(steps+'-raw.safetensors',backup.bytes);
      points.push({seed,steps,kind:'Schur',source:digest(input.prefix(steps).bytes),model:player.id,raw:backup.id});
    }
    // Independent TypeScript fixture for the decoder only. The E2E study
    // admits archives from the native Rust trainer in a separate process.
    return {points,bytes:panelBytes(points),read:(file:string)=>files.get(file)!};
  } finally {plant.free?.();}
};

test('pinned native panel binds all prefixes, the frozen map and each raw backup',async()=>{
  const {bytes,points,read}=await makePanel();
  const pin=digest(bytes);
  const load=nativePanel(bytes,pin);
  expect(points.map(p=>p.steps)).toEqual([12,24,48,96,192,384,768]);
  for (const p of points) {
    const model=load(p,read);
    expect(model.model).toBe(p.model);
    const first=model.weights().primary;
    first.fill(0);
    expect(model.weights().primary).not.toEqual(first);
    expect(()=>load({...p,kind:'Ordinary'},read)).toThrow();
    expect(()=>load({...p,raw:p.model},read)).toThrow();
    expect(()=>load({...p,source:digest('other')},read)).toThrow();
    expect(()=>load({...p,seed:23},read)).toThrow();
    expect(()=>load(p,file=>file.includes('-raw')?read(p.steps+'.safetensors'):read(file))).toThrow();
    expect(()=>steeringPanel(bytes,pin)(seed,p.steps,read)).toThrow();
  }
  expect(()=>nativePanel(bytes,digest('unrelated'))).toThrow();
  for (const malformed of [points.slice(1),[...points,points[0]!]]) {
    const changed=panelBytes(malformed);
    expect(()=>nativePanel(changed,digest(changed))).toThrow();
  }
  for (const field of ['group','featureMap','backup']) {
    const changed=Buffer.from(JSON.stringify({...JSON.parse(bytes.toString()),[field]:'stale'}));
    expect(()=>nativePanel(changed,digest(changed))).toThrow();
  }
  const p=points[0]!;
  const zero=initial(seed); tie(zero); zero.fill(0,48);
  for (const [weights,reason] of [[zero,'uninformative'],[initial(23),'frozen']] as const){
    const fake=freeze(weights);
    const changed=panelBytes([{...p,model:fake.id},...points.slice(1)]);
    const loadFake=nativePanel(changed,digest(changed));
    expect(()=>loadFake(p,file=>file==='12.safetensors'?fake.bytes:read(file))).toThrow(reason);
  }
});

test('every observed tick must have a live centreline and the correct label',()=>{
  const input:[number,number]=[-1.3,1.1], action=teacher(input);
  const row:WheelTick={input,action,t:11,ctx:centreline('ackermann'),cmd:drive('ackermann',action),force:0,split:0,slip:0};
  expect(supervisor(3,row)[0]).toBe(47);
  for (const changed of [{force:1},{split:1e-9},{t:12},{action:[0,0,0] as Action},
    {action:[0,.81,NaN] as Action}]) expect(()=>supervisor(3,{...row,...changed})).toThrow();
  for (const changed of [{sensorY:.001},{payloadY:1e-7},{goalY:1},{terrain:'patch' as const},
      {calibration:'old'},{body:'diff-drive' as const},{signs:[1,1,-1,1,1]}]) {
    expect(()=>supervisor(3,{...row,ctx:{...row.ctx,...changed}})).toThrow();
  }
});

test('match the actual command on both chassis, fall back on the first lost tick and never delay braking',async()=>{
  const {points,bytes,read}=await makePanel();
  const point=points[0]!, checkpoint=nativePanel(bytes,digest(bytes))(point,read);
  const plant=await native();
  try {
    for (const body of ['ackermann','diff-drive'] as const){
      for (const limited of [false,true]) {
        const controller=nativeController(body,checkpoint,limited);
        let count=0;
        track(plant,body,[.31,.12,.1],controller.decide,false,150,row=>{
          const predicted=forward(checkpoint.weights().primary,row.input);
          const command=limited?wheelAction(predicted,row.input[1],1):predicted;
          expect(row.action).toEqual(command);
          expect(row.cmd).toEqual(drive(body,command));
          count++;
        });
        expect(count).toBe(150);
        const first=controller.step([.25,.3],{...centreline(body),payloadY:.02});
        expect(first.action).toEqual(forward(checkpoint.weights().backup,[.25,.3]));
        expect(first.reason).toBe('payload');
        expect(controller.counts()).toEqual({primary:150,backup:1,calls:151,bypassTick:150});
      }
    }
  }finally {plant.free?.();}
  expect(wheelAction([.1,.2,.8],.9,1)).toEqual([.1,.2,.8]);
  expect(wheelAction([.2,.9,.1],.3,1)).toEqual([.2,.4,0]);
  expect(wheelAction([.8,.6,.5],.85,1)).toEqual([.52,.75,0]);
});

test('replay counts every call and refuses substituted, missing, nonfinite and mislabelled outcomes',async()=>{
  const plant=await native();
  try {
    const refs=referenceModels(seed,acquire(plant,seed));
    expect(()=>wheelCases(plant,'ackermann','Schur',true,refs,new Map(),12)).toThrow('missing');
    const {result,bytes}=wheelCases(plant,'diff-drive','P',false,refs,new Map(),12);
    expect(digest(bytes)).toBe(result.trace);
    expect(result.counts.calls).toBe(20*150*2);
    expect(()=>compareStarts([result])).toThrow('incomplete');
    expect(()=>compareStarts([result,result])).toThrow('invalid');
    const damaged=(mutate:(r:typeof result)=>void)=>{
      const r=structuredClone(result);
      mutate(r);
      expect(()=>compareStarts([r])).toThrow('invalid');
    };
    damaged(r=>{r.counts.calls--;});
    damaged(r=>{r.runs[1]!.index=0;});
    damaged(r=>{r.runs[2]!.pass=!r.runs[2]!.pass;});
    damaged(r=>{r.runs[3]!.force=NaN;});
    damaged(r=>{r.runs[4]!.slip=-1;});
    damaged(r=>{Object.assign(r,{maximum:null});});
    damaged(r=>{r.backup='';});
    damaged(r=>{r.trace='';});
  } finally {plant.free?.();}
});
