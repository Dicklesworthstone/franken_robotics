/** bun tools/kitchen_demo/steering_orbit_results.ts DIR PANEL_PIN [wheels]
 * Writes the paired comparison to stdout. The wheels-only mode cannot
 * return a four-body verdict. All differences are block minus comparator. */
import {actor, methods, source, type Method} from './steering_orbit';
import {manifest, panel, schedule, shard, stages, tolerance, walkers, type Leg, type Wheel} from './steering_orbit_study';
import {bodies, clips, clipLength, interval, seeds, tests, ticks} from './steering_results';
import {setup} from './steering_walk';

const world = setup({expected:''});
type Training = ReturnType<typeof manifest>[number];
type Point = {
  seed: number; steps: number; body: string; m: Method; start: number; pass: boolean;
  falls: number; slip: number; qpFailures: number; overS: number;
};
const sum = (xs: number[]) => xs.reduce((a,b) => a+b,0);
const mean = (xs: number[]) => sum(xs)/xs.length;
const standby = (m: Method) => ['paired','tied'].includes(actor(m));
const key = (r: Point) => [r.seed,r.body,r.steps,r.start].join('/');
const finite = (...xs: number[]) => xs.every(x => Number.isFinite(x) && x>=0);

export function paired(block: Point[], reference: Point[], cohort: number[], starts: number) {
  const seen = new Set<string>(), changes = [], regressions = [];
  let newSlip = 0, newFall = 0, newFailure = 0, newOverage = 0;
  if (!block.length || !starts || block.length !== starts*cohort.length || reference.length !== block.length ||
      new Set(cohort).size !== cohort.length) throw new Error('incomplete pair');
  for (const [i,b] of block.entries()) {
    const other = reference[i]!;
    if (b.m !== 'B' || other.m !== reference[0]!.m || b.body !== block[0]!.body || b.steps !== block[0]!.steps ||
        b.start !== i%starts || b.seed !== cohort[Math.floor(i/starts)] || key(b) !== key(other) || seen.has(key(b)) ||
        [b,other].some(r => typeof r.pass !== 'boolean' || !finite(r.falls,r.slip,r.qpFailures,r.overS))) {
      throw new Error('invalid or unmatched start');
    }
    seen.add(key(b));
    if (b.pass !== other.pass) changes.push({seed:b.seed,start:b.start,blockPass:b.pass});
    if (b.slip>0 && other.slip===0) newSlip++;
    if (b.falls>0 && other.falls===0) newFall++;
    if (b.qpFailures>0 && other.qpFailures===0) newFailure++;
    if (b.overS>0 && other.overS===0) newOverage++;
    if (b.falls>other.falls || b.slip>other.slip || b.qpFailures>other.qpFailures || b.overS>other.overS) {
      regressions.push({b,other});
    }
  }
  const rates = (ps: Point[]) => cohort.map((_,i) =>
    ps.slice(i*starts,(i+1)*starts).filter(p => p.pass).length/starts);
  const gain = interval(rates(block),rates(reference));
  return {gain,changes,regressions,newSlip,newFall,newFailure,newOverage,
    clears:gain.low>.2 && regressions.length === 0};
}

function model(row: Training, m: Method, steps: number) {
  const point = row.arms.find(a => a.m === source(m))?.output.find(p => p.steps === steps);
  if (!point || (m === 'B' && point.calls !== steps) || (m === 'E' && point.calls !== 2*steps) ||
      (m === 'F' && point.calls !== 0)) throw new Error('missing model or wrong call count');
  return point.id;
}

export function checkedWheels(row: Training, rows: Wheel[]) {
  const expected = clips.flatMap(n => bodies.flatMap(body => methods.map(m => ({body,m,steps:n*clipLength}))));
  if (rows.length !== expected.length) throw new Error('incomplete wheel panel');
  const points: Point[] = [];
  for (const [i,r] of rows.entries()) {
    const {body,m,steps} = expected[i]!;
    const views = actor(m) === 'paired' ? 2 : 1;
    if (r.seed !== row.seed || r.m !== m || r.body !== body || r.steps !== steps ||
        r.model !== model(row,m,steps) || r.raw !== model(row,'R',steps) || r.runs.length !== tests ||
        r.counts.calls !== tests*ticks*views-(views-1)*r.counts.fallback ||
        r.teacherCalls.calls !== tests*ticks*views || r.teacherCalls.fallback !== 0 ||
        r.mse.length !== 3 || !finite(...r.mse,r.mean,r.maximum,r.evaluation.cpuUs,r.counts.fallback) ||
        r.mean !== mean(r.mse) || !/^[a-f0-9]{64}$/.test(r.commands)) throw new Error('invalid wheel result');
    for (const [start,v] of r.runs.entries()) {
      if (![v.progress,v.error,v.heading,v.peak,v.force,v.slip].every(Number.isFinite) ||
          v.pass !== (v.progress>=3 && Math.abs(v.error)<=.07 && Math.abs(v.heading)<=.08 && v.peak<=1.3 && v.force===0)) {
        throw new Error('invalid wheel outcome');
      }
      points.push({seed:r.seed,steps,body,m,start,pass:v.pass,slip:v.slip,falls:0,qpFailures:0,overS:0});
    }
  }
  return points;
}

export function checkedLegs(row: Training, steps: number, rows: Leg[]) {
  const expected = schedule(steps);
  if (rows.length !== expected.length) throw new Error('incomplete walk panel');
  const points: Point[] = [];
  for (const [i,r] of rows.entries()) {
    const {body,m,start,condition} = expected[i]!, t = r.trial, o = r.outcome;
    const fallback = m !== 'B' ? 0 : condition === 'wet' ? world.horizon : world.horizon-world.loadTick;
    if (r.m !== m || t.body !== body || t.start !== start || t.condition !== condition || t.frame !== 'support' ||
        t.seed !== row.seed || t.steps !== steps || t.arm !== actor(m) || t.model !== model(row,m,steps) ||
        t.raw !== model(row,'R',steps) || r.commands !== world.horizon ||
        !finite(r.maximum,r.bypass,o.fallback,o.calls,o.workJ,o.peakRatio,o.overloaded,o.slip.slips,o.qpFailures,o.jointOverS) ||
        o.calls !== (t.arm === 'paired' ? 2*world.horizon-o.fallback : world.horizon) ||
        (condition !== 'dry' && o.fallback !== fallback)) throw new Error('invalid walker or control result');
    if (condition === 'dry') points.push({seed:t.seed,steps,body,m,start,pass:o.pass,
      falls:Number(o.fallen),slip:o.slip.slips,qpFailures:o.qpFailures,overS:o.jointOverS});
  }
  return points;
}

function cost(rows: Training[], m: Method) {
  const time = (axis: 'cpuUs'|'wallUs') => {
    const average = (f: (r: Training) => number) => mean(rows.map(f));
    const fit = (r: Training, arm: Method) => r.arms.find(a => a.m === source(arm))!;
    const training = average(r => fit(r,m).fit[axis]);
    const archive = average(r => sum(fit(r,m).output.map(p => p.exportTime[axis])));
    const backup = standby(m) ? average(r => fit(r,'R').fit[axis]+sum(fit(r,'R').output.map(p => p.exportTime[axis]))) : 0;
    // F consumes no labels itself. Its raw standby still needs the tug data.
    const acquire = average(r => r.acquire[axis]);
    return {acquire,training,archive,backup,provisioned:acquire+training+archive+backup};
  };
  return {m,labels:m === 'F' ? 0 : clips.at(-1)!*clipLength,source:source(m),backup:standby(m) ? 'R' : null,
    calls:rows[0]!.arms.find(a => a.m === source(m))!.output.map(p => p.calls),cpuUs:time('cpuUs'),wallUs:time('wallUs')};
}

function summary(points: Point[], wheels: Wheel[], legs: Leg[], cohort: number[], full: boolean) {
  const selected = (seed: number) => cohort.includes(seed);
  const bodyRows = [...bodies,...(full ? walkers : [])].map(body => {
    const walking = body === 'g1' || body === 'optimus';
    const count = walking ? world.starts.length : tests;
    const checkpoints = (walking ? stages : clips.map(n => n*clipLength)).map(steps => {
      const cases = points.filter(p => p.steps === steps && p.body === body && selected(p.seed));
      const group = (m: Method) => cases.filter(p => p.m === m);
      const block = group('B');
      const wheel = wheels.filter(r => r.body === body && r.steps === steps && selected(r.seed));
      const leg = legs.filter(r => r.trial.body === body && r.trial.steps === steps && selected(r.trial.seed) &&
        r.trial.condition === 'dry');
      const maximum = Math.max(...wheel.map(r => r.maximum),...leg.map(r => r.maximum));
      const mses = (m: Method, channel?: number) => wheel.filter(r => r.m === m)
        .map(r => channel === undefined ? r.mean : r.mse[channel]!);
      const fits = methods.map(m => {
        const ps = group(m), ws = wheel.filter(r => r.m === m), ls = leg.filter(r => r.m === m);
        const passes = ps.filter(p => p.pass).length;
        const measured = walking ? ls.map(r => r.outcome) : ws.map(r => r.counts);
        const comparison = m === 'B' ? null : paired(block,ps,cohort,count);
        const times = [...ls,...ws].map(r => r.evaluation);
        return {m,passes,episodes:ps.length,rate:passes/ps.length,
          trainingSeeds:m === 'F' ? 0 : cohort.length,commands:ps.length*(walking ? world.horizon : ticks),
          calls:sum(measured.map(r => r.calls)),fallback:sum(measured.map(r => r.fallback)),
          falls:sum(ps.map(r => r.falls)),slip:sum(ps.map(r => r.slip)),qpFailures:sum(ps.map(r => r.qpFailures)),
          overS:sum(ps.map(r => r.overS)),cpuUs:sum(times.map(t => t.cpuUs)),wallUs:sum(times.map(t => t.wallUs)),
          ...(walking ? {bypass:sum(ls.map(r => r.bypass)),workJ:sum(ls.map(r => r.outcome.workJ)),
            peakRatio:Math.max(...ls.map(r => r.outcome.peakRatio)),overloaded:sum(ls.map(r => r.outcome.overloaded))}
            : {mse:[0,1,2].map(i => mean(ws.map(r => r.mse[i]!))),mean:mean(mses(m)),
              mseGap:interval(mses('B'),mses(m)),
              channelGaps:[0,1,2].map(i => interval(mses('B',i),mses(m,i))),
              teacherCalls:sum(ws.map(r => r.teacherCalls.calls)),
              fidelityUs:sum(ws.map(r => r.fidelity.cpuUs))}),comparison};
      });
      const arm = (m: Method) => fits.find(f => f.m === m)!;
      return {steps,maximum,parity:maximum<=tolerance && arm('E').comparison!.changes.length === 0,
        clears:arm('B').rate>=.9 && arm('D').comparison!.clears && arm('U').comparison!.clears,fits};
    });
    return {body,checkpoints};
  });
  const parity = bodyRows.every(b => b.checkpoints.every(p => p.parity));
  return {cohort,bodyRows,parity,fourBodyLearning:full ? parity && bodyRows.every(b => b.checkpoints[0]!.clears) : null};
}

export function results(dir: string, pin: string, full: boolean) {
  const rows = manifest(dir,pin), wheel: Wheel[] = [], legs: Leg[] = [], points: Point[] = [];
  for (const row of rows) {
    const ws: Wheel[] = shard(dir,pin,row.seed,'wheels');
    points.push(...checkedWheels(row,ws));
    wheel.push(...ws);
    if (full) for (const steps of stages) {
      const ls: Leg[] = shard(dir,pin,row.seed,String(steps));
      points.push(...checkedLegs(row,steps,ls));
      legs.push(...ls);
    }
  }
  for (const body of bodies) {
    const ids = new Set(wheel.filter(r => r.body === body).map(r => r.teacherId));
    if (ids.size !== 1) throw new Error('unpaired teacher traces');
  }
  const controls = legs.filter(r => r.trial.condition !== 'dry');
  const faultChanges = controls.filter(r => r.m === 'B').flatMap(r => {
    const t = r.trial;
    const raw = controls.find(a => a.m === 'R' && a.trial.body === t.body && a.trial.seed === t.seed &&
      a.trial.steps === t.steps && a.trial.condition === t.condition && a.trial.start === t.start);
    if (!raw) throw new Error('missing paired raw fault control');
    return raw.outcome.pass === r.outcome.pass ? [] : [{trial:t,blockPass:r.outcome.pass}];
  });
  return {pin,full,costs:methods.map(m => cost(rows,m)),wheeledEpisodes:wheel.length*tests,
    walkerEpisodes:legs.length,controls,faultChanges,all:summary(points,wheel,legs,panel,full),
    fresh:summary(points,wheel,legs,panel.slice(seeds.length),full)};
}

if (import.meta.main) {
  const [dir,pin,mode] = process.argv.slice(2);
  if (!dir || !pin || (mode && mode !== 'wheels')) throw new Error('expected DIR PIN [wheels]');
  console.log(JSON.stringify(results(dir,pin,mode !== 'wheels')));
}
