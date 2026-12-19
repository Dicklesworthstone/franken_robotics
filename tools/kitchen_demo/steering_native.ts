/** Opt-in offline trainer and loader. Never accepted by steeringPanel.
 * The caller supplies the panel pin and the independent source prefix. */
import {readFileSync} from 'node:fs';
import {join} from 'node:path';
import {ARCHETYPE_CATALOG} from '../../web/src/kitchen/frankensim_physics';
import {breaker, channels, digest, forward, initial, reload, tie, width,
  type Action, type Body, type Context, type Observation} from './steering_policy';
import {demonstrations, teacher, type WheelTick} from './steering_study';
import {clipLength, clips} from './steering_results';
import {wheelAction} from './steering_default';

type Plant = Parameters<typeof demonstrations>[0];
export const prefixes = clips.map(n => n*clipLength);
export const kinds = ['Schur','Analytic','Literal','Ordinary'] as const;
export type Kind = typeof kinds[number];
export const featureMap = '16-tanh:seeded-adjacent-swap:free-intercept:mean-ridge-0.001/1';
export const group = 'C2:centre-v1:lateral_m-,forward_mps+>steer_rad-,throttle+,brake+/1';
const wheelbase = ARCHETYPE_CATALOG.ackermann!.wheelbase_m;
const validateSeed = (seed: number) => {
  if (!Number.isSafeInteger(seed) || seed<0 || seed>0xffff_ffff) throw new Error('invalid steering seed');
};

export function supervisor(clip: number, row: WheelTick) {
  const {t,ctx,input,action,split,force} = row;
  if (breaker(ctx,'ackermann') || split!==0 || force!==0 || !Number.isSafeInteger(t) ||
    t<0 || t>=clipLength || input.length!==2 || input[1]<0 || !input.every(Number.isFinite) ||
    action.length!==3 || !action.every(Number.isFinite) || action.some((a,i)=>a!==teacher(input)[i])) {
    throw new Error('unverified steering tick');
  }
  return [clip*clipLength+t,[...input,...action],ctx.body,ctx.calibration,wheelbase,
    ctx.sensorY,ctx.payloadY,ctx.goalY,ctx.terrain,ctx.contact,force,split,[...ctx.signs]];
}

function cpu() { const u=process.cpuUsage(); return u.user+u.system; }

export function acquire(plant: Plant, seed: number) {
  validateSeed(seed);
  const start=performance.now(), work=cpu();
  const line = (a: unknown) => JSON.stringify(a)+'\n';
  const held: Observation[] = [[-.222,1.08],[.222,1.08]];
  const header = line(['frob.steering-source/1',seed,channels,...held.map(x=>[...x,...teacher(x)])]);
  const evidence = Array.from({length:clips.at(-1)!},()=>[] as ReturnType<typeof supervisor>[]);
  const acquisition: {cpu_us:number; wall_us:number}[]=[];
  const data=demonstrations(plant,seed,'ackermann',(i,row)=>{
    if (row.t!==evidence[i]!.length) throw new Error('repeated or missing steering tick');
    evidence[i]!.push(supervisor(i,row));
    if (row.t===clipLength-1) acquisition.push({cpu_us:cpu()-work,wall_us:(performance.now()-start)*1e3});
  });
  // Prefix costs must include preparing that prefix for the native
  // learner. Do not charge an early checkpoint for encoding future clips.
  const prep=cpu(), prepStart=performance.now();
  let encoded=header;
  const saved = new Map<number,{bytes:Buffer;cost:{cpu_us:number;wall_us:number};
    collection:{cpu_us:number;wall_us:number};preparation:{cpu_us:number;wall_us:number}}>();
  data.forEach(({start,samples},i)=>{
    if (evidence[i]!.length!==clipLength || samples.length!==clipLength) throw new Error('incomplete clip');
    encoded+=line([start,evidence[i]]);
    const steps=(i+1)*clipLength;
    if (!prefixes.includes(steps)) return;
    const bytes=Buffer.from(encoded);
    const preparation={cpu_us:cpu()-prep,wall_us:(performance.now()-prepStart)*1e3};
    const collection=acquisition[i]!;
    const cost={cpu_us:collection.cpu_us+preparation.cpu_us,wall_us:collection.wall_us+preparation.wall_us};
    saved.set(steps,{bytes,collection,preparation,cost});
  });
  function prefix(steps: number) {
    const row=saved.get(steps);
    if (!row) throw new Error('unsupported prefix');
    return {bytes:Buffer.from(row.bytes),cost:{...row.cost},collection:{...row.collection},
      preparation:{...row.preparation}};
  }
  return {data,prefix};
}
export type Source = ReturnType<typeof acquire>;

export interface NativePoint {
  seed: number; steps: number; kind: Kind; source: string; model: string; raw: string;
}
export interface Timing extends NativePoint {
  virtual: number; features: number; validation_features: number;
  backup_forwards: number; backup_backwards: number;
  ranks: number[]; factors: number[]; fallback: boolean; defect: number;
  setup_ns: number; preprocess_ns: number; features_and_moments_ns: number;
  backup_ns: number; averaging_ns: number; prepare_ns: number; solve_ns: number;
  export_ns: number; elapsed_ns: number;
}
const id = /^w:[0-9a-f]{64}$/;
const hash = /^[0-9a-f]{64}$/;
export const folder = (dir: string, seed: number, kind: Kind) => join(dir,String(seed)+'-'+kind);

/** A solver fallback changes what was timed. Scalars that stringify as
 * arrays, missing flags and negative or non-cumulative costs are invalid. */
export function verifyTraining(seed: number, kind: Kind, input: Source, stop: number,
  rows: Timing[], cpu_us: number, elapsed_us: number) {
  validateSeed(seed);
  if (!kinds.includes(kind) || !prefixes.includes(stop) || !Array.isArray(rows) ||
      rows.length!==prefixes.indexOf(stop)+1) throw new Error('missing prefix');
  if (!Number.isSafeInteger(cpu_us) || cpu_us<=0 || !Number.isFinite(elapsed_us) ||
      elapsed_us<=0) throw new Error('invalid training costs');
  const dims=(got:number[],expected:number[])=>Array.isArray(got) &&
    got.length===expected.length && expected.every((v,i)=>got[i]===v);
  let last: Timing | undefined;
  for (const [i,r] of rows.entries()) {
    const n=prefixes[i]!;
    const stages=[r.setup_ns,r.preprocess_ns,r.features_and_moments_ns,r.backup_ns,
      r.averaging_ns,r.prepare_ns,r.solve_ns,r.export_ns];
    if (r.seed!==seed || r.kind!==kind || r.steps!==n || r.source!==digest(input.prefix(n).bytes) ||
       typeof r.model!=='string' || typeof r.raw!=='string' || !id.test(r.model) || !id.test(r.raw) ||
       r.model===r.raw || r.virtual!==(kind==='Ordinary'?0:n) ||
       r.features!==n*(kind==='Literal'?2:1) || r.validation_features!==2 ||
       r.backup_forwards!==12*n || r.backup_backwards!==12*n ||
       !Number.isFinite(r.defect) || r.defect<0 || (kind!=='Ordinary' && r.defect>1e-10) ||
       r.fallback!==false || !dims(r.factors,kind==='Schur'?[9,8]:[17]) ||
       !dims(r.ranks,kind==='Schur'?[9,8]:[]) ||
       ![...stages,r.elapsed_ns].every(t=>Number.isSafeInteger(t)&&t>=0&&t<=r.elapsed_ns) ||
       r.elapsed_ns<=0 || (last && (r.setup_ns!==last.setup_ns || r.elapsed_ns<=last.elapsed_ns ||
         r.preprocess_ns<last.preprocess_ns || r.backup_ns<last.backup_ns ||
         r.features_and_moments_ns<last.features_and_moments_ns))) {
      throw new Error('invalid native model, training counts or source');
    }
    last=r;
  }
}

export function trainNative(binary: string, dir: string, seed: number, kind: Kind,
  input: Source, stop=prefixes.at(-1)!) {
  validateSeed(seed);
  if (!kinds.includes(kind)) throw new Error('unknown native fit');
  const source=input.prefix(stop).bytes;
  const start=performance.now();
  const run=Bun.spawnSync([binary,kind.toLowerCase(),folder(dir,seed,kind)],
    {stdin:source, stdout:'pipe',stderr:'pipe'});
  const elapsed_us=(performance.now()-start)*1e3;
  if (run.exitCode!==0 || run.stderr.length) {
    throw new Error('native steering fit '+run.exitCode+': '+run.stderr.toString());
  }
  const cpu_us=Number(run.resourceUsage.cpuTime.total);
  const rows=run.stdout.toString().trim().split('\n').map(line=>JSON.parse(line) as Timing);
  verifyTraining(seed,kind,input,stop,rows,cpu_us,elapsed_us);
  return {rows,elapsed_us,cpu_us};
}

export function panelBytes(points: NativePoint[]) {
  return Buffer.from(JSON.stringify({format:'frob.steering-native/1',featureMap,group,
    backup:'raw-sgd:12-epochs-per-clip/1',points:points.map(({seed,steps,kind,source,model,raw})=>
      ({seed,steps,kind,source,model,raw}))}));
}

/** The external digest freezes arm attribution, source, backup and all
 * seven choices. The loaded files cannot introduce their own digests. */
export function nativePanel(bytes: Buffer, pin: string) {
  if (!hash.test(pin) || digest(bytes)!==pin) throw new Error('changed native panel');
  const {points}: {points: NativePoint[]} = JSON.parse(bytes.toString());
  if (!Array.isArray(points) || !points.length || !panelBytes(points).equals(bytes)) {
    throw new Error('unsupported feature, group, backup or panel format');
  }
  const models = new Map<string,NativePoint>();
  const identities = new Map<string,string>();
  const counts = new Map<string,number>();
  for (const point of points) {
    const {seed,steps,kind,source,model,raw}=point;
    validateSeed(seed);
    const series=seed+'-'+kind, key=series+'-'+steps, origin=seed+'-'+steps;
    if (!kinds.includes(kind) || !prefixes.includes(steps) || models.has(key) ||
        typeof source!=='string' || !hash.test(source) || typeof model!=='string' || !id.test(model) ||
        typeof raw!=='string' || !id.test(raw) || model===raw) throw new Error('invalid native checkpoint');
    const identity=source+'/'+raw;
    if (identities.has(origin) && identities.get(origin)!==identity) throw new Error('mismatched raw or source');
    identities.set(origin,identity);
    models.set(key,point);
    counts.set(series,(counts.get(series)??0)+1);
  }
  if ([...counts.values()].some(n=>n!==prefixes.length)) throw new Error('missing native prefixes');
  return (query: Omit<NativePoint,'model'>, read: (file: string)=>Buffer) => {
    const {seed,kind,steps}=query;
    validateSeed(seed);
    const point=models.get(seed+'-'+kind+'-'+steps);
    if (!point || kind!==point.kind || steps!==point.steps ||
      query.source!==point.source || query.raw!==point.raw) throw new Error('source, model kind or backup mismatch');
    const primary=reload(read(steps+'.safetensors'),point.model);
    const backup=reload(read(steps+'-raw.safetensors'),point.raw);
    const expected=initial(seed);
    tie(expected);
    if (!primary.subarray(0,width*3).every((v,i)=>v===expected[i])) {
      throw new Error('changed frozen hidden map');
    }
    // A zero or constant model can exhibit perfect reflection parity.
    for (const net of [primary,backup]) {
      const left=forward(net,[-.4,.6]), right=forward(net,[.4,.6]);
      if (Math.abs(left[0]-right[0])<1e-12) throw new Error('uninformative steering model');
    }
    return Object.freeze({...point, auditCalls:4,
      weights:()=>({primary:primary.slice(),backup:backup.slice()})});
  };
}

export type NativeCheckpoint = ReturnType<ReturnType<typeof nativePanel>>;
export function readNative(dir: string, panel: ReturnType<typeof nativePanel>, point: NativePoint) {
  return panel(point, file=>readFileSync(join(folder(dir,point.seed,point.kind),file)));
}

export function nativeController(body: Body, checkpoint: NativeCheckpoint, limited: boolean) {
  const {primary,backup}=checkpoint.weights(), hidden=new Float64Array(width);
  let calls=0, fallback=0, bypassTick: number|null=null;
  function step(x: Observation, ctx: Context) {
    if (x.length!==2 || !x.every(Number.isFinite) ||
      ![ctx.sensorY,ctx.payloadY,ctx.goalY].every(Number.isFinite)) throw new Error('invalid observation');
    const reason=breaker(ctx,body);
    if (reason) {
      bypassTick??=calls;
      fallback++;
    }
    const network=forward(reason ? backup : primary,x,hidden);
    calls++;
    const action: Action = limited && !reason ? wheelAction(network,x[1],1) : network;
    return {network,action,reason};
  }
  return {step,decide:(x: Observation, ctx: Context)=>step(x,ctx).action,
    counts:()=>({calls,primary:calls-fallback,backup:fallback,bypassTick})};
}
