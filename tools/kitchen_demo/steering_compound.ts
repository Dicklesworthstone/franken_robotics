/** Two successive lateral shifts, once in the launch tangent frame.
 * Horizontal straight extensions join at zero slope and zero curvature. */
import type {Demonstration} from './steering_imitation';
import type {Lane} from './steering_lane';

export type Compound = {
  kind:'compound';
  firstRunM:number; firstRiseM:number;
  secondRunM:number; secondRiseM:number;
};

const ramp = (u:number) => u<=0 ? 0 : u>=1 ? 1 : u*u*u*(10+u*(6*u-15));
// The maximum absolute second derivative of the unit ramp is 10/sqrt(3).
const limit = (run:number) => run*run*Math.sqrt(3)/20;
const clamp = (h:number,run:number) => Math.min(limit(run),Math.max(-limit(run),h));

/** Snapshot and validate even when the lane was loaded from JSON. */
export function compoundProfile(shape:Compound) {
  const {firstRunM:a,secondRunM:b,firstRiseM:h,secondRiseM:k}=shape;
  if (![a,b,h,k].every(Number.isFinite) || a<1.5 || b<1.5 || a>2.2 || b>2.2 ||
    Math.abs(h)>limit(a) || Math.abs(k)>limit(b)) throw new Error('invalid compound geometry');
  const peak=.5*Math.max(Math.abs(h)/limit(a),Math.abs(k)/limit(b));
  function at(x:number) {
    const first=x<a, run=first?a:b, rise=first?h:k;
    const u=Math.min(1,Math.max(0,(first?x:x-a)/run)), t=u*(1-u);
    return {y:(first?0:h)+rise*ramp(u),slope:30*rise*t*t/run,bend:60*rise*t*(1-2*u)/(run*run)};
  }
  function foot(x:number,y:number) {
    // D''/2 = 1 + slope² + (height - y) * bend. A positive
    // lower bound gives a unique foot even across the internal join.
    if (peak*Math.max(Math.abs(y),Math.abs(y-h),Math.abs(y-h-k))>=1) {
      throw new Error('ambiguous compound projection');
    }
    let lo=Math.min(0,x),hi=Math.max(x,a+b),u=x;
    for(let i=0;i<56;i++) {
      const p=at(u), d=y-p.y, norm2=1+p.slope*p.slope;
      const residual=u-x-d*p.slope;
      if(Math.abs(residual)<1e-12) return {offset:d*Math.sqrt(norm2),
        tangent:Math.atan(p.slope),curvature:p.bend/norm2**1.5};
      if(residual>0)hi=u; else lo=u;
      const next=u-residual/(norm2-d*p.bend);
      u=next>lo && next<hi ? next : (lo+hi)/2;
    }
    throw new Error('compound projection did not converge');
  }
  return {at,foot};
}

export function placeCompound(shape:Compound,target:Lane,side:1|-1): Lane & {curve:Compound} {
  if (side!==1 && side!==-1) throw new Error('invalid reflection');
  if ('curve' in target) throw new Error('target already has a curve');
  return {...target,curve:{...shape,firstRiseM:side*shape.firstRiseM,secondRiseM:side*shape.secondRiseM}};
}

export function learnCompound({points,yaw,units}:Demonstration) {
  if(units!=='m,rad' || !Number.isFinite(yaw) || Math.abs(yaw)>Math.PI ||
     !Array.isArray(points) || points.length<15 || points.length>512) throw new Error('invalid demonstration');
  const origin=points[0];
  if(!origin)throw new Error('missing first measurement');
  const c=Math.cos(yaw),s=Math.sin(yaw);
  const local:{x:number;y:number}[]=[];
  for(const p of points) {
    if(!p || !Number.isFinite(p.x) || !Number.isFinite(p.y))throw new Error('invalid position');
    const dx=p.x-origin.x,dy=p.y-origin.y;
    const x=c*dx+s*dy, y=c*dy-s*dx, prev=local.at(-1);
    // Keep a spacing boundary invariant to roundoff after changing frame.
    if(!Number.isFinite(x) || !Number.isFinite(y) || (prev && (x-prev.x<.01-1e-12 || x-prev.x>.4+1e-12 ||
      Math.abs(y-prev.y)>.45*(x-prev.x)+1e-12))) throw new Error('invalid sampling or direction');
    local.push({x,y});
  }
  const end=local.at(-1)!;
  if(end.x<4.4-1e-12 || end.x>6+1e-12) throw new Error('incomplete route coverage');

  // At fixed join and finish the two heights enter linearly. Solve the
  // two-variable box problem on all four edges if the free fit violates
  // a curvature bound. The columns overlap, so independent clips are wrong.
  function fit(a:number,b:number) {
    let uu=0,uv=0,vv=0,uy=0,vy=0;
    for(const {x,y} of local) {
      const u=ramp(x/a),v=ramp((x-a)/b);
      uu+=u*u; uv+=u*v; vv+=v*v; uy+=u*y; vy+=v*y;
    }
    const det=uu*vv-uv*uv;
    if(!(det>0 && uu>0 && vv>0))throw new Error('unidentifiable route');
    const h=(vv*uy-uv*vy)/det,k=(uu*vy-uv*uy)/det;
    function evaluate(firstRiseM:number,secondRiseM:number) {
      let sum=0,maxM=0;
      for(const {x,y} of local) {
        const e=y-firstRiseM*ramp(x/a)-secondRiseM*ramp((x-a)/b);
        sum+=e*e;
        maxM=Math.max(maxM,Math.abs(e));
      }
      const curve:Compound={kind:'compound',firstRunM:a,secondRunM:b,firstRiseM,secondRiseM};
      return {curve,rmsM:Math.sqrt(sum/local.length),maxM};
    }
    if(Math.abs(h)<=limit(a) && Math.abs(k)<=limit(b))return evaluate(h,k);
    const edge=[];
    for(const side of [-1,1]){
      const p=side*limit(a),q=side*limit(b);
      edge.push(evaluate(p,clamp((vy-uv*p)/vv,b)),evaluate(clamp((uy-uv*q)/uu,a),q));
    }
    return edge.reduce((best,r)=>r.rmsM<best.rmsM?r:best);
  }
  let best=fit(2,2);
  for(let i=60;i<=88;i++)for(let j=60;j<=88;j++){
    const f=fit(i/40,j/40);
    if(f.rmsM<best.rmsM)best=f;
  }
  if(best.rmsM>.012 || best.maxM>.025)throw new Error('unsupported compound geometry');

  // Same samples and symmetry, but a fixed join and end. No optimizer.
  const i=local.findIndex(p=>p.x>=2),l=local[i-1]!,r=local[i]!;
  if(!l || !r || r.x<=l.x)throw new Error('missing route midpoint');
  const mid=clamp(l.y+(r.y-l.y)*(2-l.x)/(r.x-l.x),2);
  const equal:Compound={kind:'compound',firstRunM:2,secondRunM:2,
    firstRiseM:mid,secondRiseM:clamp(end.y-mid,2)};
  return {...best,equal};
}
