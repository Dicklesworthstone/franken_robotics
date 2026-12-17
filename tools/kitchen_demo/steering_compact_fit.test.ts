import {expect,test} from 'bun:test';
import {compactSize,denseSize,expand,loadActor,pack,walkerActor} from './steering_compact';
import {fitGradient,fitter,methods,weights} from './steering_compact_fit';
import {costReport,rotate} from './steering_fit_study';
import {forward,freeze,gradient,initial,learn,reload,tie,type Sample} from './steering_policy';
import {clips,seeds} from './steering_results';
import {demonstrations,heldOut,native,track} from './steering_study';
import {bindings,verify,walk,type Trial} from './steering_walk';

const samples: Sample[] = [
  {input:[.46,.61],label:[.16,.77,-.1]},
  {input:[-.32,.91],label:[-.27,.71,.04]},
  {input:[0,.3],label:[.13,.8,.06]},
];
const ordinary = initial(11), paired = ordinary.slice();
tie(paired);
const params = pack(paired);

function close(a: Float64Array,b: Float64Array,eps = 1e-13) {
  expect(a.length).toBe(b.length);
  for (let i = 0; i < a.length; i++) expect(Math.abs(a[i]!-b[i]!)).toBeLessThan(eps);
}

// Independent loss with a deliberately nonzero consistency penalty off
// the fixed subspace and a nonzero steering target even at the fixed input.
function loss(w: Float64Array, mirror: boolean) {
  let sum = 0;
  for (const {input,label} of samples) {
    const a = forward(w,input), b = forward(w,[-input[0],input[1]]);
    for (let k = 0; k < 3; k++) {
      const d = a[k]!-label[k]!, reflected = k===0 ? -b[k]! : b[k]!;
      sum += mirror ? .25*(d*d+(reflected-label[k]!)**2)+.1*(a[k]!-reflected)**2 : .5*d*d;
    }
  }
  return sum;
}

function numeric(x: Float64Array, f:(w: Float64Array)=>number) {
  return x.map((v,i) => {
    const a = x.slice(), b = x.slice(), e = 1e-5;
    a[i] = v+e;
    b[i] = v-e;
    return (f(a)-f(b))/(2*e);
  });
}

test('all dense coordinates differentiate both views including off-manifold consistency', () => {
  for (const mirror of [true,false]) {
    const g = fitGradient(ordinary,samples,mirror?'augment':'raw');
    const ref = new Float64Array(denseSize);
    for (const sample of samples) gradient(ordinary,sample,mirror,ref);
    close(g,ref);
    close(g,numeric(ordinary,w => loss(w,mirror)),1e-9);
  }
});

test('the induced gradient halves precisely the paired derivatives, including on the fixed axis', () => {
  const g = fitGradient(params,samples,'compact');
  const derivative = numeric(params,p => loss(expand(p),false));
  const multiplicity = (i:number) => i<compactSize-2 ? 2 : 1;
  close(g,derivative.map((v,i) => v/multiplicity(i)),1e-9);
  const unscaled = expand(derivative), induced = expand(g);
  expect(unscaled.some((v,i) => Math.abs(v-induced[i]!)>.01)).toBe(true);
  expect(Math.abs(derivative.at(-2)!/2-g.at(-2)!)).toBeGreaterThan(.01);
  for (const clip of [samples,samples.slice(-1)]) {
    const raw = fitGradient(paired,clip,'raw');
    const projected = raw.slice();
    tie(projected);
    const aug = fitGradient(paired,clip,'augment');
    const direct = expand(fitGradient(params,clip,'compact'));
    close(direct,projected);
    close(direct,aug);
    expect(raw.some((v,i) => Math.abs(v-direct[i]!)>.01)).toBe(true);
    const step = (w: Float64Array,d: Float64Array) => w.map((v,i) => v-.09*d[i]!/clip.length);
    const dense = step(paired,raw);
    tie(dense);
    close(dense,step(paired,aug));
    close(dense,expand(step(params,fitGradient(params,clip,'compact'))));
    expect(forward(dense,[0,.3])[0]).toBe(0);
  }
});

test('stored native tug prefixes match the original 12-epoch optimizer on every arm', async () => {
  const plant = await native();
  try {
    const data = demonstrations(plant,11).map(row => row.samples);
    for (const method of methods) {
      const reference = (method==='raw' || method==='augment' ? ordinary : paired).slice();
      const fit = fitter(method);
      const snapshots = fit(11,data);
      expect(snapshots).toHaveLength(clips.length);
      for (const [i,clip] of data.entries()) {
        learn(reference,clip,method==='raw' ? 'raw' : method==='compact'||method==='tied' ? 'tied' : 'augment');
        const index = clips.indexOf(i+1);
        if (index<0) continue;
        const snap = snapshots[index]!;
        expect(snap.length).toBe(method==='compact'?compactSize:denseSize);
        close(weights(method,snap),reference);
      }
      const expected = snapshots.at(-1)!.slice();
      fit(47,data);
      expect(fit(11,data).at(-1)).toEqual(expected);
    }
    expect(() => fitter('compact')(11,data.slice(1))).toThrow('horizon');
    expect(() => fitter('matched')(11,[samples,...data.slice(1)])).toThrow('clip');
  } finally {
    plant.free?.();
  }
});

test('bad gradients, input shapes and mixed coordinate systems fail before export', () => {
  expect(() => fitGradient(paired,samples,'compact')).toThrow('coordinates');
  expect(() => fitGradient(params,samples,'raw')).toThrow('coordinates');
  expect(() => fitGradient(params,[],'compact')).toThrow('clip');
  expect(() => fitGradient(params,[{input:[0,NaN],label:[1,2,3]}],'compact')).toThrow('clip');
  expect(() => fitGradient(params,[{input:[0,.2],label:[1,Infinity,3]}],'compact')).toThrow('clip');
  expect(() => weights('compact',ordinary)).toThrow('coefficients');
  expect(() => weights('augment',params)).toThrow('snapshot');
  expect(() => pack(ordinary)).toThrow('subspace');
});

test('timing order is balanced and both clocks must qualify with backups charged separately', () => {
  const panel = [11,12,13,14,15].flatMap(n => seeds.map(s => n*10000+s));
  for (const m of methods) for (let j = 0; j < methods.length; j++) {
    expect(panel.filter((_,i)=>rotate(i)[j]===m)).toHaveLength(10);
  }
  const price = (cpu:number,wall:number) => ({train:{cpu,wall},save:{cpu:1,wall:1},ids:[] as string[]});
  const rows = panel.map((seed,i) => ({seed,input:'',order:rotate(i),acquire:{cpu:50,wall:50},results:{
    compact:price(6,6),tied:price(15,15),matched:price(10,10),augment:price(10,10),raw:price(6,6),
  }}));
  const report = costReport(rows);
  expect(report.trainingThreshold).toBe(true);
  expect(report.fullThreshold).toBe(false);
  expect(report.costs[0]!.byMethod.matched.fullRatio.estimate).toBeCloseTo(64/61,12);
  expect(report.costs[0]!.byMethod.matched.equalBackupRatio.estimate).toBeCloseTo(64/68,12);
  expect(report.work.compact.forward*2).toBe(report.work.matched.forward);
  rows[0]!.results.compact.train.wall = 100;
  expect(costReport(rows).trainingThreshold).toBe(false);
  expect(() => costReport(rows.slice(1))).toThrow('unmatched');
  expect(() => costReport([rows[1]!,...rows.slice(1)])).toThrow('unmatched');
  rows[0]!.results.raw.train.cpu = 0;
  expect(() => costReport(rows)).toThrow('invalid timing');
});

test('a real fitted checkpoint drives native wheels and a walker, rejects substitutions and reverts at the load tick', async () => {
  const plant = await native();
  try {
    const data = demonstrations(plant,11).map(d => d.samples);
    const compact = fitter('compact')(11,data);
    const model = freeze(expand(compact[3]!)), raw = freeze(fitter('raw')(11,data)[3]!);
    const stale = freeze(expand(compact[2]!));
    const broken = Buffer.from(model.bytes);
    broken[broken.length-1]! ^= 1;
    expect(() => loadActor('compact','ackermann',{...model,bytes:broken},raw)).toThrow('mismatch');
    expect(() => loadActor('compact','ackermann',{...model,id:stale.id},raw)).toThrow('mismatch');
    const w = reload(model.bytes,model.id), original = reload(raw.bytes,raw.id);
    const a = loadActor('compact','diff-drive',model,raw);
    const wet = track(plant,'diff-drive',heldOut[0]!,a.decide,true);
    expect(wet).toEqual(track(plant,'diff-drive',heldOut[0]!,x=>forward(original,x),true));
    expect(a.counts()).toEqual({calls:150,fallback:150});
    const b = await bindings(), heads = new Map([[model.id,w],[raw.id,original]]);
    const trial:Trial = {body:'optimus',seed:11,steps:96,start:0,condition:'load',arm:'tied',
      model:model.id,raw:raw.id,frame:'support'};
    const run = walk(b,trial,heads,72,walkerActor('compact',model,raw));
    expect(verify(run,trial,heads,72).outcome.firstFallback).toBe(60);
    expect(run.trace[0]!.action).toEqual(forward(w,run.trace[0]!.input));
    expect(run.trace[60]!.action).toEqual(forward(original,run.trace[60]!.input));
    expect(() => walkerActor('compact',model,stale)(w,'tied','ackermann',original)).toThrow('binding');
  } finally { plant.free?.(); }
});
