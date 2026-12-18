/** Learn a dry lane once in its starting tangent frame. Reflections act on
 * the signed geometry only, never on a robot, a payload or a sensor. */
import type {Curve, Lane, Pose} from './steering_lane';

type Point = Pick<Pose,'x'|'y'>;
export interface Demonstration {
  units: 'm,rad';
  yaw: number;
  points: readonly Point[];
}

type Fit = {curve: Curve; rmsM: number; maxM: number};

// Both models have one linear coefficient at fixed frequency. Solve on
// the admissible interval, then check the residual of that actual curve.
const bounded = (value: number, limit: number) => Math.max(-limit,Math.min(limit,value));

// A good fit on a short prefix need not identify the next metre. Screen
// plausible competitors out to the five-metre horizon of the wheel trial.
function prediction(curve: Curve, x: number) {
  if (curve.kind === 'arc') {
    const k = curve.curvaturePerM;
    if (Math.abs(k*x) >= 1) return null;
    return {y:k*x*x/(1+Math.sqrt(1-(k*x)**2)),yaw:Math.asin(k*x)};
  }
  const w = 2*Math.PI/curve.wavelengthM;
  return {y:curve.amplitudeM*(1-Math.cos(w*x)),yaw:Math.atan(curve.amplitudeM*w*Math.sin(w*x))};
}

function disagrees(a: Curve,b: Curve) {
  for (let i=1;i<=20;i++) {
    const p = prediction(a,i/4), q = prediction(b,i/4);
    if (!p || !q || Math.abs(p.y-q.y)>.07 || Math.abs(p.yaw-q.yaw)>.08) return true;
  }
  return false;
}

export function learnLane(trace: Demonstration) {
  const {points,yaw,units} = trace;
  if (units !== 'm,rad' || !Number.isFinite(yaw) || Math.abs(yaw)>Math.PI ||
      !Array.isArray(points) || points.length<13 || points.length>512) throw new Error('invalid demonstration');
  const c = Math.cos(yaw), s = Math.sin(yaw);
  const local: Point[] = [];
  let length = 0, xx = 0, xy = 0, monotone = true;
  for (const [i,p] of points.entries()) {
    if (!p || !Number.isFinite(p.x) || !Number.isFinite(p.y)) throw new Error('invalid position');
    const dx = p.x-points[0]!.x, dy = p.y-points[0]!.y;
    const x = c*dx+s*dy, y = c*dy-s*dx;
    local.push({x,y});
    if (!i) continue;
    const prev = local[i-1]!, a = x-prev.x, b = y-prev.y, d = Math.hypot(a,b);
    if (!(d>=.01 && d<=.55) || (i===1 && a<.95*d)) throw new Error('invalid sampling or launch');
    if (i>1) {
      const last = local[i-2]!, u = prev.x-last.x, v = prev.y-last.y;
      if (a*u+b*v<.90*d*Math.hypot(u,v)) throw new Error('discontinuous demonstration');
    }
    monotone &&= a>0;
    length += d;
    // k*(x²+y²)/2 = y for a circle tangent to the initial x axis.
    const r = (x*x+y*y)/2;
    xx += r*r;
    xy += r*y;
  }
  if (length<3.5 || length>6) throw new Error('unsupported demonstration length');
  // A straight observed after rotating world coordinates can carry a
  // roundoff-sized lateral component. Give it a unique representation.
  const k = local.every(p=>Math.abs(p.y)<1e-12) ? 0 : bounded(xy/xx,.5);
  let squared = 0, max = 0;
  for (const {x,y} of local) {
    const e = (2*y-k*(x*x+y*y))/(1+Math.hypot(k*x,1-k*y));
    squared += e*e;
    max = Math.max(max,Math.abs(e));
  }
  const circle: Fit = {curve:{kind:'arc',curvaturePerM:k},rmsM:Math.sqrt(squared/local.length),maxM:max};
  let best = circle;
  const candidates = [circle];
  if (monotone && circle.maxM>=1e-12) {
    // For each wavelength solve amplitude by linear least squares. Scanning
    // 3..6 m at 5 mm spacing avoids committing to a local minimum.
    const basis = new Float64Array(local.length);
    for (let j=600;j<=1200;j++) {
      const wavelengthM = j/200, w = 2*Math.PI/wavelengthM;
      let ff = 0, fy = 0;
      for (let i=0;i<local.length;i++) {
        const {x,y} = local[i]!;
        const f = 1-Math.cos(w*x);
        basis[i] = f;
        ff += f*f;
        fy += f*y;
      }
      // Leave room for rounding when the planner computes |a*w*w|.
      const amplitudeM = bounded(fy/ff,(.5-Number.EPSILON)/(w*w));
      let err = 0, peak = 0;
      for (let i=0;i<local.length;i++) {
        const e = local[i]!.y-amplitudeM*basis[i]!;
        err += e*e;
        peak = Math.max(peak,Math.abs(e));
      }
      const rmsM = Math.sqrt(err/local.length);
      if (rmsM>.012 || peak>.025) continue;
      const candidate: Fit = {curve:{kind:'sine',amplitudeM,wavelengthM},rmsM,maxM:peak};
      candidates.push(candidate);
      if (rmsM<best.rmsM) best = candidate;
    }
  }
  const {curve,rmsM,maxM} = best;
  const curvature = curve.kind === 'arc' ? curve.curvaturePerM : curve.amplitudeM*(2*Math.PI/curve.wavelengthM)**2;
  if (!(Math.abs(curvature)<=.5 && rmsM<=.012 && maxM<=.025)) throw new Error('unsupported lane geometry');
  for (const other of candidates) {
    if (other!==best && other.rmsM<=rmsM+.002 && other.maxM<=.025 && disagrees(curve,other.curve)) {
      throw new Error('ambiguous lane geometry');
    }
  }
  function at(target: Lane, side: 1|-1): Lane {
    if (side!==1 && side!==-1) throw new Error('invalid reflection');
    if ('curve' in target) throw new Error('target already has a curve');
    const shape: Curve = curve.kind === 'arc' ? {kind:'arc',curvaturePerM:side*curve.curvaturePerM}
      : {kind:'sine',wavelengthM:curve.wavelengthM,amplitudeM:side*curve.amplitudeM};
    return {...target,curve:shape};
  }
  return {at,rmsM,maxM,lengthM:length,circle:Object.freeze({kind:'arc',curvaturePerM:k} as const)};
}
