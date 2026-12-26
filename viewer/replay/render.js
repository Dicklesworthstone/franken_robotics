// Contact replay. Browser-native WebGL2 and Canvas, with no runtime dependencies.
(() => {
  'use strict';

  const $ = id => document.getElementById(id);
  const add = (parent, tag, value = '', css = '') => {
    const el = document.createElement(tag);
    el.className = css;
    el.textContent = value;
    parent.append(el);
    return el;
  };
  const clamp = (x, lo, hi) => Math.max(lo, Math.min(x, hi));
  const plus = (a,b) => a.map((v,i) => v+b[i]);
  const sub = (a,b) => a.map((v,i) => v-b[i]);
  const mul = (v,s) => v.map(x => x*s);
  const dot = (a,b) => a.reduce((v,x,i) => v+x*b[i], 0);
  const norm = v => Math.hypot(...v);
  const unit = v => mul(v, 1/(norm(v) || 1));
  const cross = ([x,y,z],[u,v,w]) => [y*w-z*v, z*u-x*w, x*v-y*u];
  const X = [1,0,0], Y = [0,1,0], Z = [0,0,1], ORIGIN = [0,0,0], BASIS = [X,Y,Z];
  const turn = (axes,v) => plus(plus(mul(axes[0],v[0]),mul(axes[1],v[1])),mul(axes[2],v[2]));
  function axes([w,x,y,z]) {
    const q = [x,y,z];
    return BASIS.map(v => plus(v,mul(cross(q,plus(mul(v,w),cross(q,v))),2)));
  }
  function body(pose) {
    return {p:pose.slice(0,3), axes:axes(pose.slice(3))};
  }
  function local(parent,child) {
    if (!parent) return child;
    return {
      p:plus(parent.p, turn(parent.axes,child.p)),
      axes:child.axes.map(v => turn(parent.axes,v))
    };
  }
  const seconds = t => t.toFixed(3) + ' s';
  const short = s => s.length > 19 ? s.slice(0,10)+'…'+s.slice(-5) : s;
  const colors = ['#005fae','#a34a0a'];
  const palette = [[.065,.405,.73],[.875,.356,.085]];
  const steel = [.195,.279,.355], charcoal = [.088,.147,.215], forceColor = [.595,.105,.637];
  const letter = i => i ? 'B' : 'A';
  function titleOf(run) {
    if (run.header.design==='quadruped-12') return 'Quadruped-12';
    if (run.header.design==='g1') return 'G1';
    const base=run.links[0].replaceAll('_',' ').trim();
    return base ? short(base[0].toUpperCase()+base.slice(1)) : 'Imported robot';
  }
  const poseAt=(frame,index) => frame[1][index];

  function block(packet,idx,kind) {
    const info=packet.blocks[idx];
    const text=$('frob-block-'+idx)?.textContent;
    if (!info || info.run_index!==Math.floor(idx/2) || info.kind!==kind ||
        !text || info.encoded_bytes!==text.length || info.bytes>15000000) {
      throw new Error('Missing replay block '+idx);
    }
    const raw=atob(text);
    if (info.bytes!==raw.length) throw new Error('Replay block '+idx+' has the wrong size');
    const bytes=new Uint8Array(raw.length);
    for (let i=0;i<raw.length;i++) bytes[i]=raw.charCodeAt(i);
    return bytes;
  }

  // One 48-byte row-major affine transform per link. Use the largest
  // diagonal near half turns so that the denominator stays away from zero.
  function transform(view,offset,cell) {
    const get=(i,j)=>view.getFloat32(offset+16*i+4*j,true);
    const diag=[get(0,0),get(1,1),get(2,2)];
    const trace=diag[0]+diag[1]+diag[2];
    const q=[0,0,0,0];
    if (trace>0) {
      const s=2*Math.sqrt(1+trace);
      q[0]=s/4;
      q[1]=(get(2,1)-get(1,2))/s;
      q[2]=(get(0,2)-get(2,0))/s;
      q[3]=(get(1,0)-get(0,1))/s;
    } else {
      const i=diag.indexOf(Math.max(...diag)), j=(i+1)%3, k=(i+2)%3;
      const s=2*Math.sqrt(1+diag[i]-diag[j]-diag[k]);
      q[0]=(get(k,j)-get(j,k))/s;
      q[i+1]=s/4;
      q[j+1]=(get(i,j)+get(j,i))/s;
      q[k+1]=(get(i,k)+get(k,i))/s;
    }
    const p=cell.map((v,i)=>8*v+get(i,3));
    if (!p.every(Number.isFinite) || !(Math.abs(norm(q)-1)<1e-5)) {
      throw new Error('Invalid body transform');
    }
    const rotation=unit(q);
    const columns=axes(rotation);
    for (let i=0;i<3;i++) for (let j=0;j<3;j++) {
      if (!(Math.abs(columns[j][i]-get(i,j))<1e-5)) throw new Error('Invalid rotation');
    }
    return p.concat(rotation);
  }

  function framesFor(packet,run,idx) {
    const bytes=block(packet,2*idx,'affine-f32-le');
    const poses=new DataView(bytes.buffer);
    const readings=block(packet,2*idx+1,'contact-json');
    const rows=JSON.parse(new TextDecoder('utf-8',{fatal:true}).decode(readings));
    const n=run.links.length, cell=run.anchor_cell;
    if (!n || cell.length!==3 || !cell.every(Number.isSafeInteger) ||
        rows.length!==run.header.frame_count || rows.length*n*48!==bytes.length) {
      throw new Error('Incomplete transform history');
    }
    return rows.map(([tick,contacts,channels],f)=>{
      const bodies=run.links.map((_,i)=>transform(poses,48*(n*f+i),cell));
      return [tick,bodies,contacts,channels];
    });
  }
  function nearest(times, time) {
    let a = 0, b = times.length-1;
    while (a < b) {
      const mid = a + Math.floor((b-a)/2);
      if (times[mid] < time) a = mid+1;
      else b = mid;
    }
    return a && time-times[a-1] < times[a]-time ? a-1 : a;
  }
  function support(frame) {
    return frame[2].reduce((f,c) => c[1] ? plus(f,c.slice(5,8)) : f, ORIGIN);
  }
  function viewAt(run,time) {
    const frame=nearest(run.times,time);
    const [tick,poses,arrows]=run.frames[frame];
    const ended=time>run.times.at(-1);
    // Hold the last pose for comparison. There is no measured force or
    // channel value beyond this run's last tick, even on a longer clock.
    return {frame,tick,poses,ended,
      arrows:ended ? [] : arrows,
      support:ended ? null : support(run.frames[frame]),
      channels:ended ? run.values[frame].map(()=>null) : run.values[frame]};
  }
  function prepare(run,idx) {
    const h = run.header;
    const at = tick => tick*h.step_s[0]/h.step_s[1];
    const times = run.frames.map(f => at(f[0]));
    if (h.frame_count !== times.length || times[0] !== 0 || run.frames.at(-1)[0] !== h.steps ||
        run.frames.some((f,j) => f[1].length !== run.links.length || (j && times[j] <= times[j-1]))) {
      throw new Error('Incomplete frame sequence');
    }
    const up = norm(h.gravity_m_s2) ? unit(mul(h.gravity_m_s2,-1)) : Z;
    const values = run.frames.map(f => [...f[3], f[0] ? dot(support(f),up) : null]);
    const shapes = run.shapes.map(s => ({...s,offset:body(s.local)}));
    const events = h.events.map(ev => ({...ev,time:at(ev.tick),idx}));
    return {...run,idx,shapes,events,times,values};
  }

  // Each triangle has local xyz and an outward normal. Use smooth normals for
  // solids of revolution and flat triangles for collision hulls and terrain.
  function triangles(kind, size) {
    const out = [];
    function triangle(a,b,c) {
      const n = unit(cross(sub(b,a),sub(c,a)));
      for (const v of [a,b,c]) out.push(...v,...n);
    }
    function face(a,b,c,d) {
      triangle(a,b,c); triangle(a,c,d);
    }
    if (kind === 'hull') {
      for (const [a,b,c] of size.triangles) triangle(size.vertices[a],size.vertices[b],size.vertices[c]);
    } else if (kind === 'heightfield') {
      const {rows,cols,points:p} = size;
      for (let r=0;r<rows-1;r++) for (let c=0;c<cols-1;c++) {
        const i=r*cols+c;
        triangle(p[i+cols], p[i], p[i+cols+1]);
        triangle(p[i], p[i+1], p[i+cols+1]);
      }
    } else if (kind === 'plane') {
      face([-1,-1,0],[1,-1,0],[1,1,0],[-1,1,0]);
    } else if (kind === 'box') {
      BASIS.forEach((axis,i) => {
        for (const side of [1,-1]) {
          const p=mul(axis,side), u=mul(BASIS[(i+1)%3],side), v=BASIS[(i+2)%3];
          face(sub(sub(p,u),v),sub(plus(p,u),v),plus(plus(p,u),v),plus(sub(p,u),v));
        }
      });
    } else if (kind === 'sphere' || kind === 'ellipsoid') {
      const point = (i,j) => {
        const a=i*Math.PI/12, b=j*Math.PI/12;
        const p=[Math.sin(a)*Math.cos(b),Math.sin(a)*Math.sin(b),Math.cos(a)];
        return p.concat(p);
      };
      for (let i=0;i<12;i++) for (let j=0;j<24;j++) {
        const a=point(i,j), b=point(i+1,j), c=point(i+1,j+1), d=point(i,j+1);
        if (i) out.push(...a,...b,...d);
        if (i<11) out.push(...d,...b,...c);
      }
    } else if (kind === 'cylinder' || kind === 'cone') {
      const cone = kind === 'cone';
      const ring = i => [Math.cos(i*Math.PI/16),Math.sin(i*Math.PI/16),0];
      for (let i=0;i<32;i++) {
        const u=ring(i), v=ring(i+1);
        const a=sub(u,Z), b=sub(v,Z), c=plus(v,Z), d=plus(u,Z);
        triangle(mul(Z,-1),b,a);
        if (cone) triangle(a,b,Z);
        else {
          triangle(Z,d,c);
          out.push(...a,...u,...b,...v,...c,...v,...a,...u,...c,...v,...d,...u);
        }
      }
    } else throw new Error('Unsupported geometry');
    return new Float32Array(out);
  }

  // Orthographic world projection. The grid lives in the actual plane's local
  // coordinates, and shadows are projected only onto a horizontal floor.
  function renderer(canvas,runs) {
    const gl = canvas.getContext('webgl2',{antialias:true,alpha:true,preserveDrawingBuffer:true});
    if (!gl) throw new Error('WebGL2 is unavailable. Enable graphics acceleration to see the scene.');
    const program = gl.createProgram();
    function shader(type,source) {
      const s=gl.createShader(type);
      gl.shaderSource(s,source); gl.compileShader(s);
      if (!gl.getShaderParameter(s,gl.COMPILE_STATUS)) throw new Error(gl.getShaderInfoLog(s));
      gl.attachShader(program,s);
    }
    shader(gl.VERTEX_SHADER,`#version 300 es
      layout(location=0) in vec3 point;
      layout(location=1) in vec3 normal;
      uniform mat3 rotation,camera;
      uniform vec3 center,offset,size,extent;
      uniform int mode;
      uniform float floorZ;
      out vec3 vNormal;
      out vec2 vPlane;
      void main(){
        vec3 p=rotation*(point*size)+offset;
        if(mode==2) {
          p.xy+=vec2(-0.24,0.32)*(p.z-floorZ);
          p.z=floorZ+0.00015;
        }
        vNormal=rotation*(normal/max(abs(size),vec3(0.000001)));
        vPlane=point.xy*size.xy;
        vec3 eye=transpose(camera)*(p-center);
        gl_Position=vec4(eye.xy/extent.xy,-eye.z/extent.z,1.);
      }`);
    shader(gl.FRAGMENT_SHADER,`#version 300 es
      precision highp float;
      precision highp int;
      in vec3 vNormal;
      in vec2 vPlane;
      uniform mat3 camera;
      uniform vec4 paint;
      uniform int mode;
      uniform float spacing;
      out vec4 pixel;
      float grid(float s) {
        vec2 a=vPlane/s;
        vec2 d=abs(fract(a-0.5)-0.5)/max(fwidth(a),vec2(0.00001));
        return 1.-smoothstep(0.0,0.93,min(d.x,d.y));
      }
      void main(){
        if(mode==1){
          vec3 c=mix(paint.rgb,vec3(0.52,0.62,0.71),0.28*grid(spacing)+0.28*grid(5.*spacing));
          pixel=vec4(c,paint.a);
        } else if(mode>1) {
          pixel=paint;
        } else {
          vec3 n=normalize(vNormal);
          if(dot(n,camera[2])<0.) n=-n;
          vec3 light=normalize(vec3(0.35,-0.68,0.91));
          float diffuse=0.57+0.44*max(0.,dot(light,n))+0.12*n.z;
          float rim=pow(1.-clamp(dot(camera[2],n),0.,1.),3.);
          float spec=pow(max(0.,dot(normalize(light+camera[2]),n)),35.);
          pixel=vec4(paint.rgb*diffuse+vec3(.09,.12,.145)*rim+.21*spec,paint.a);
        }
      }`);
    gl.linkProgram(program);
    if (!gl.getProgramParameter(program,gl.LINK_STATUS)) throw new Error(gl.getProgramInfoLog(program));
    gl.useProgram(program);
    const u = Object.fromEntries('rotation camera center offset size extent mode floorZ paint spacing'.split(' ')
      .map(key => [key,gl.getUniformLocation(program,key)]));
    const buffers = new Map();
    function mesh(key, array, usage=gl.STATIC_DRAW) {
      const vao=gl.createVertexArray(), buffer=gl.createBuffer();
      gl.bindVertexArray(vao);
      gl.bindBuffer(gl.ARRAY_BUFFER,buffer);
      gl.bufferData(gl.ARRAY_BUFFER,array,usage);
      for (let i=0;i<2;i++) {
        gl.enableVertexAttribArray(i);
        gl.vertexAttribPointer(i,3,gl.FLOAT,false,24,i*12);
      }
      buffers.set(key,{vao,buffer,count:array.length/6});
    }
    for (const kind of ['box','plane','sphere','cylinder','cone']) mesh(kind,triangles(kind));
    for (const run of runs) for (const s of run.shapes) {
      if (s.kind === 'hull' || s.kind === 'heightfield') mesh(s,triangles(s.kind,s.size));
    }
    mesh('line',new Float32Array(0),gl.DYNAMIC_DRAW);
    gl.enable(gl.DEPTH_TEST);
    gl.enable(gl.BLEND);
    gl.blendFunc(gl.SRC_ALPHA,gl.ONE_MINUS_SRC_ALPHA);
    gl.clearColor(0,0,0,0);
    let mode=0, alpha=1, extent=1, spacing=.1;
    function draw(key,p,a,d,color,batch=gl.TRIANGLES) {
      const item=buffers.get(key);
      gl.bindVertexArray(item.vao);
      gl.uniform3fv(u.offset,p); gl.uniformMatrix3fv(u.rotation,false,a.flat());
      gl.uniform3fv(u.size,d); gl.uniform1i(u.mode,mode);
      gl.uniform4fv(u.paint, mode===2 ? [.774,.822,.86,1] : [...color,alpha]);
      gl.drawArrays(batch,0,item.count);
    }
    function ball(p,r,color) {
      draw('sphere',p,BASIS,[r,r,r],color);
    }
    function beam(p,q,r,color,tip=false) {
      const v=sub(q,p), len=norm(v);
      if (len<1e-7) return;
      const n=unit(v), x=unit(cross(Math.abs(n[2])>.94?Y:Z,n));
      draw(tip?'cone':'cylinder',mul(plus(p,q),.5),[x,cross(n,x),n],[r,r,len*.5],color);
    }
    function lines(points,color) {
      if (!points.length) return;
      const item=buffers.get('line');
      gl.bindBuffer(gl.ARRAY_BUFFER,item.buffer);
      gl.bufferData(gl.ARRAY_BUFFER,new Float32Array(points),gl.DYNAMIC_DRAW);
      item.count=points.length/6;
      draw('line',ORIGIN,BASIS,[1,1,1],color,gl.LINES);
    }
    function geometry(s,t,color) {
      const {p,axes:a}=t;
      const [r,h] = Array.isArray(s.size) ? s.size : [];
      switch (s.kind) {
        case 'plane':
          mode=1;
          draw('plane',p,a,[extent*80,extent*80,1],color);
          mode=0;
          break;
        case 'box': draw('box',p,a,s.size,color); break;
        case 'ellipsoid': draw('sphere',p,a,s.size,color); break;
        case 'sphere': ball(p,r,color); break;
        case 'capsule':
          ball(plus(p,mul(a[2],h)),r,color);
          ball(sub(p,mul(a[2],h)),r,color);
          if (h>0) draw('cylinder',p,a,[r,r,h],color);
          break;
        case 'cylinder': draw('cylinder',p,a,[r,r,h],color); break;
        default: draw(s,p,a,[1,1,1],color);
      }
    }
    function pointsOf(s) {
      if (s.kind==='hull') return s.size.vertices;
      if (s.kind==='heightfield') return s.size.points;
      if (s.kind==='plane') return [];
      const [r,h] = s.size;
      const [x,y,z] = s.kind==='sphere' ? [r,r,r] : s.kind==='capsule' ? [r,r,h+r]
        : s.kind==='cylinder' ? [r,r,h] : s.size;
      return [[x,y,z],[x,y,-z],[x,-y,z],[x,-y,-z],[-x,y,z],[-x,y,-z],[-x,-y,z],[-x,-y,-z]];
    }
    function limits(run) {
      let lo = [Infinity,Infinity,Infinity], hi = lo.map(v=>-v);
      function include(p) {
        lo=lo.map((v,i) => Math.min(v,p[i]));
        hi=hi.map((v,i) => Math.max(v,p[i]));
      }
      const initial=run.links.map((_,i) => body(poseAt(run.frames[0],i)));
      for (const t of initial) include(t.p);
      for (const s of run.shapes) if (s.body !== null) {
        const t=local(initial[s.body],s.offset);
        for (const v of pointsOf(s)) include(plus(t.p,turn(t.axes,v)));
      }
      const radius=Math.max(.025,norm(sub(hi,lo))*.5);
      const center=mul(plus(lo,hi),.5);
      const track = run.frames.map(f => poseAt(f,0).slice(0,3));
      const movement=track.some(p => norm(sub(p,track[0])) > radius);
      return {radius,center,track,movement};
    }
    const bounds=runs.map(limits);
    const base=Math.max(...bounds.map(b => b.radius));
    const camera={yaw:-1.02,pitch:.43,zoom:1};
    function world(run) {
      const fixed=run.shapes.filter(s=>s.body===null);
      const floor=fixed.find(s => s.kind==='plane' && s.offset.axes[2][2]>.99999);
      const mu=(floor || fixed[0])?.mu[0] ?? 0;
      for (const s of fixed) {
        const tint=s.mu[0]===mu ? (s.kind==='plane' ? [.904,.936,.96] : [.59,.685,.752]) :
          s.mu[0] > mu ? [.447,.783,.773] : [.906,.691,.443];
        geometry(s,s.offset,tint);
      }
      if (floor) gl.uniform1f(u.floorZ,floor.offset.p[2]);
      return floor;
    }
    function robot(run,poseList) {
      const color=palette[run.idx];
      const nodes=poseList.map(body);
      const width=.034*bounds[run.idx].radius;
      if ($('skeleton').checked) {
        for (let i=0;i<nodes.length;i++) {
          const parent=run.parents[i];
          if (parent===null) continue;
          const p=nodes[parent].p, q=nodes[i].p;
          beam(p,q,width,steel);
          ball(q,width*1.45,charcoal);
          if (mode!==2) ball(plus(q,mul(nodes[i].axes[1],width)),width*.72,color);
        }
      }
      for (const s of run.shapes) if (s.body!==null) {
        const node=nodes[s.body], t=local(node,s.offset);
        const wheel=s.kind==='cylinder' && s.size[0]>s.size[1] && Math.abs(t.axes[2][2])<.5;
        const foot=s.kind==='sphere' && norm(sub(t.p,node.p))>s.size[0];
        if (foot && $('skeleton').checked) beam(node.p,t.p,width*.85,color);
        geometry(s,t,wheel || foot ? charcoal : color);
        if (mode===2) continue;
        if (wheel) {
          const [r,h]=s.size;
          const [u,,axle]=t.axes;
          draw('cylinder',t.p,t.axes,[r*.71,r*.71,h*1.02],color);
          draw('cylinder',t.p,t.axes,[r*.28,r*.28,h*1.09],steel);
          for (const sign of [-1,1]) {
            const p=plus(t.p,mul(axle,sign*h*1.05));
            beam(plus(p,mul(u,r*.34)),plus(p,mul(u,r*.62)),r*.035,[.98,.98,1]);
          }
        }
      }
    }
    function tracks(run,index) {
      const points=[];
      let last=new Map();
      for (let j=Math.max(0,index-480);j<=index;j++) {
        const positions=new Map();
        for (const c of run.frames[j][2]) if (c[1]) {
          const [p,n]=positions.get(c[0]) || [ORIGIN,0];
          positions.set(c[0],[plus(p,c.slice(2,5)),n+1]);
        }
        const current=new Map();
        for (const [id,[sum,n]] of positions) {
          const p=plus(mul(sum,1/n),mul(Z,base*.002));
          if (last.has(id)) points.push(...last.get(id),...Z,...p,...Z);
          current.set(id,p);
        }
        last=current;
      }
      mode=3;
      lines(points,palette[run.idx]); mode=0;
    }
    function contacts(run,arrows) {
      const scale=base*1.5/(run.header.weight_n || 1);
      for (const c of arrows) {
        const p=c.slice(2,5), vector=c.slice(5,8);
        const length=norm(vector)*scale;
        if (length<1e-7) continue;
        const d=unit(vector), color=c[8] ? [.955,.389,.04] : forceColor;
        const end=plus(p,mul(d,length)), h=Math.min(length*.5,base*.084);
        const shaft=sub(end,mul(d,h));
        ball(p,base*.018,color);
        beam(p,shaft,base*.009,color);
        beam(shaft,end,base*.033,color,true);
      }
    }
    function paint(views,split) {
      const width=canvas.clientWidth, height=canvas.clientHeight;
      const dpr=Math.min(2,window.devicePixelRatio || 1);
      const w=Math.round(width*dpr), h=Math.round(height*dpr);
      if (w!==canvas.width || h!==canvas.height) {
        canvas.width=w; canvas.height=h;
      }
      gl.clear(gl.COLOR_BUFFER_BIT|gl.DEPTH_BUFFER_BIT);
      const panes=split ? runs.length : 1;
      const {yaw:y,pitch:p,zoom}=camera;
      const eye=[Math.cos(y)*Math.cos(p),Math.sin(y)*Math.cos(p),Math.sin(p)];
      const right=unit(cross(Z,eye)), top=cross(eye,right);
      gl.uniformMatrix3fv(u.camera,false,[...right,...top,...eye]);
      const centers=bounds.map((b,i) => b.movement
        ? plus(b.center,sub(b.track[views[i].frame],b.track[0])) : b.center);
      const center=mul(centers.reduce(plus,ORIGIN),1/centers.length);
      const radius=base+(split ? 0 : Math.max(...centers.map(c=>norm(sub(center,c)))));
      const halfW=radius*1.23*Math.max(1,width/(height*panes))/zoom;
      const halfH=halfW*height*panes/width;
      extent=Math.max(halfW,halfH);
      spacing=Math.pow(10,Math.floor(Math.log10(halfW*.4)));
      if (halfW/spacing>12) spacing*=5;
      else if (halfW/spacing>7) spacing*=2;
      gl.uniform1f(u.spacing,spacing);
      gl.uniform3f(u.extent,halfW,halfH,Math.max(extent*35,base*10));
      const span=2*halfW*panes/width;
      let bar=spacing;
      while (bar/span<43) bar*=2;
      while (bar/span>105) bar/=2;
      $('scale').style.width=(bar/span)+'px';
      $('scale').textContent=Number((bar<1?bar*100:bar).toPrecision(3))+(bar<1?' cm':' m');
      for (let pane=0;pane<panes;pane++) {
        const set=split ? [runs[pane]] : runs;
        const x=Math.round(pane*w/panes), rightEdge=Math.round((pane+1)*w/panes);
        gl.viewport(x,0,rightEdge-x,h);
        gl.uniform3fv(u.center,split ? centers[pane] : center);
        const floor=world(set[0]);
        if (floor) {
          mode=2;
          for (const r of set) robot(r,views[r.idx].poses);
          mode=0;
        }
        if ($('tracks').checked) for (const r of set) tracks(r,views[r.idx].frame);
        for (const r of set) {
          if (!split && r.idx===1) {
            gl.depthFunc(gl.LEQUAL);
            alpha=.55;
          }
          robot(r,views[r.idx].poses);
          gl.depthFunc(gl.LESS);
          alpha=1;
        }
        if ($('forces').checked) {
          gl.disable(gl.DEPTH_TEST);
          for (const r of set) contacts(r,views[r.idx].arrows);
          gl.enable(gl.DEPTH_TEST);
        }
      }
    }
    return {camera,paint,complete:()=>gl.finish()};
  }
  function canvas2d(canvas) {
    const w=canvas.clientWidth, h=canvas.clientHeight, dpr=Math.min(2,devicePixelRatio || 1);
    const size=[Math.round(w*dpr), Math.round(h*dpr)];
    if (canvas.width!==size[0] || canvas.height!==size[1]) {
      [canvas.width,canvas.height]=size;
    }
    const c=canvas.getContext('2d');
    c.setTransform(dpr,0,0,dpr,0,0); c.clearRect(0,0,w,h);
    return {c,w,h};
  }
  const fmt=x => x===null ? '—' : Number(x.toPrecision(4)).toString();
  function plots(runs,duration,seek) {
    const labels=[
      ['Joint limit margin','rad'],['Travel margin','m'],['Peak joint torque','N·m'],
      ['Peak joint force','N'],['Kinetic energy','J'],['Support force','N']
    ];
    const plots=[];
    for (const [key,[label,unit]] of labels.entries()) {
      let lo=Infinity, hi=-Infinity;
      for (const r of runs) for (const row of r.values) if (row[key]!==null) {
        lo=Math.min(lo,row[key]); hi=Math.max(hi,row[key]);
      }
      if (!Number.isFinite(lo)) continue;
      const node=add($('charts'),'div','','plot');
      const name=add(node,'div',label,'label');
      const values=add(node,'div','','values');
      const readouts=runs.map((r,i) => {
        const s=add(values,'strong','','series'+letter(i));
        const out=add(s,'span');
        return {out,units:add(s,'span',unit,'unit')};
      });
      const graph=add(node,'canvas');
      graph.setAttribute('role','img');
      add(node,'small','Range '+fmt(lo)+' to '+fmt(hi)+' '+unit);
      const range=Math.max(hi-lo,Math.abs(hi)*.02,1e-7);
      const floor=(hi+lo-range)/2;
      graph.addEventListener('pointerdown',e => {
        const rect=graph.getBoundingClientRect();
        seek(duration*(e.clientX-rect.left)/rect.width);
      });
      plots.push((views,time) => {
        const {c,w,h}=canvas2d(graph);
        const xx=t => 3+(w-6)*t/duration;
        const yy=v => h-6-(h-12)*(v-floor)/range;
        c.lineWidth=1; c.strokeStyle='#e0e8f0';
        for (const y of [6,h/2,h-6]) {
          c.beginPath(); c.moveTo(0,y); c.lineTo(w,y); c.stroke();
        }
        const read=[];
        runs.forEach((r,i) => {
          const current=views[i].channels[key];
          const {out,units}=readouts[i];
          out.textContent=(runs.length>1?letter(i)+' ':'')+fmt(current);
          units.hidden=current===null;
          const value=current===null?'unavailable':fmt(current)+' '+unit;
          read.push(letter(i)+' '+(views[i].ended?'ended at '+seconds(r.times.at(-1)):value));
          c.strokeStyle=colors[i]; c.lineWidth=1.6;
          c.setLineDash(i ? [4,3] : []);
          c.beginPath();
          let begin=true;
          for (let j=0;j<r.times.length;j++) {
            const v=r.values[j][key];
            if (v===null) { begin=true; continue; }
            if (begin) c.moveTo(xx(r.times[j]),yy(v));
            else c.lineTo(xx(r.times[j]),yy(v));
            begin=false;
          }
          c.stroke(); c.setLineDash([]);
        });
        c.beginPath(); c.moveTo(xx(time),0); c.lineTo(xx(time),h);
        c.strokeStyle='#728aa0'; c.lineWidth=1; c.stroke();
        runs.forEach((r,i) => {
          const v=views[i].channels[key];
          if (v===null) return;
          c.fillStyle=colors[i]; c.strokeStyle='white'; c.lineWidth=1.5;
          c.beginPath(); c.arc(xx(r.times[views[i].frame]),yy(v),4,0,Math.PI*2); c.fill(); c.stroke();
        });
        graph.setAttribute('aria-label',label+' at '+seconds(time)+' · '+read.join(' · ')+
          ' · range '+fmt(lo)+' to '+fmt(hi)+' '+unit);
      });
    }
    return (views,time) => plots.forEach(draw => draw(views,time));
  }

  function show() {
    const packet=JSON.parse($('frob-header').textContent);
    const count=packet.runs.length;
    const worlds=new Set(packet.runs.map(r=>r.header.world_id));
    const [worldId]=worlds;
    if (packet.schema!=='frob.replay-packet/1' || packet.form!=='referee-contact' ||
        count<1 || count>2 || packet.blocks.length!==count*2 ||
        worlds.size!==1 || typeof worldId!=='string' || !/^w:[0-9a-f]{64}$/.test(worldId) ||
        packet.runs.some(r=> !/^r:[0-9a-f]{64}$/.test(r.header.run) ||
          !/^m:[0-9a-f]{64}$/.test(r.header.model_id) ||
          r.header.tier!=='referee' || r.header.determinism!=='D2' || r.header.reality!=='no-claim') ||
        [packet,packet.authorization,...packet.runs.map(r=>r.header)].some(h => !h || h.execution_authorized!==false ||
          h.hardware_safety_signoff!==false || h.sim_to_real_certified!==false)) {
      throw new Error('The packet identifiers or safety fields are incomplete.');
    }
    const runs=packet.runs.map((r,i)=>prepare({...r,frames:framesFor(packet,r,i)},i));
    const names=runs.map(titleOf);
    const title=count===2 && names[0]===names[1] ? names[0]+' · Run comparison' : names.join(' vs ');
    $('title').textContent=title;
    document.title=title+' · Run replay';
    $('evidence').textContent=Array.from(new Set(runs.map(r => r.header.evidence_class))).join(' / ');
    $('design').textContent=Array.from(new Set(runs.map(r => r.header.design))).map(short).join(' · ');
    $('world').textContent=short(worldId);
    $('profile').textContent=Array.from(new Set(runs.map(r=>r.header.contact_profile.name))).join(' · ');
    $('mode').hidden=count===1;
    const labels=[];
    for (const r of runs) {
      const h=r.header, tag=add($('tags'),'span','',r.idx?'key b':'key');
      add(tag,'i',letter(r.idx));
      const name=count===2 ? short(h.run) : titleOf(r);
      labels.push({name,node:add(tag,'span',name)});
      const list=add($('identities'),'section');
      add(list,'b',letter(r.idx)+' · '+h.design);
      const {failing_laws:laws,defects}=h.contact_profile;
      if (laws.length || defects.length) {
        $('detailLabel').textContent='Run details and contact limitations';
        if (laws.length) add(list,'p','Failed contact tests · '+laws.join(', '));
        if (defects.length) add(list,'p','Known defects · '+defects.join(', '));
      }
      for (const [key,value] of [
        ['Run',h.run],['Model',h.model_id],['World',h.world_id],['Contact',h.contact_profile.digest],
        ['Tier',h.tier],['Determinism',h.determinism],['Reality',h.reality],
        ['Stack',h.stack_receipt],['Final state',h.final_state_digest],['Mass',h.mass_kg+' kg'],
        ['Weight',h.weight_n+' N'],['Steps',h.steps],['Step',h.step_s.join('/')+' s'],
        ['Frames',h.frame_count],['Target rate',h.fps+' Hz']
      ]) add(list,'div',key+' · '+value);
    }
    const times=Array.from(new Set(runs.flatMap(r=>r.times))).sort((a,b)=>a-b);
    const duration=times.at(-1);
    const stage=$('stage'), scrub=$('scrub');
    let scene=null;
    try { scene=renderer(stage,runs); }
    catch (error) {
      stage.dataset.error='graphics';
      $('issue').hidden=false;
      $('issue').textContent=error.message;
      $('tools').hidden=true;
      $('scale').hidden=true;
    }
    const reduced=matchMedia('(prefers-reduced-motion: reduce)');
    const events=runs.flatMap(r=>r.events).sort((a,b)=>a.time-b.time || a.idx-b.idx);
    $('count').textContent=events.length ? 'Events · '+events.length : 'No recorded events';
    $('events').hidden=!events.length;
    const eventNames={slip:'Slip',limit:'Joint limit',brownout:'Brownout',failure:'Failure'};
    const eventColors={slip:'#a7530c',limit:'#753d93',brownout:'#546a00',failure:'#162b48'};
    const eventMap=new Map();
    const list=$('eventList');
    let shown=0;
    function moreEvents() {
      const next=Math.min(shown+100,events.length);
      for (;shown<next;shown++) {
        const ev=events[shown], j=nearest(times,ev.time);
        const button=add(list,'button');
        add(button,'b',letter(ev.idx)+' · '+eventNames[ev.kind]);
        add(button,'span',seconds(ev.time)+' · tick '+ev.tick);
        button.addEventListener('click',() => seek(ev.time));
        if (!eventMap.has(j)) eventMap.set(j,[]);
        eventMap.get(j).push(button);
      }
      more.hidden=shown===events.length;
    }
    const more=add($('events'),'button','Show more');
    more.addEventListener('click',moreEvents);
    moreEvents();
    function marks() {
      const {c,w,h}=canvas2d($('marks'));
      events.forEach(ev => {
        c.fillStyle=eventColors[ev.kind];
        c.fillRect((w-2)*ev.time/duration,ev.idx*h/count,2,h/count-1);
      });
    }
    const charts=plots(runs,duration,seek);
    for (let i=0;i<=4;i++) add($('ticks'),'span',Number((duration*i/4).toFixed(3))+' s');
    const last=times.length-1;
    // Compare runs can have different final partial frames. The thumb,
    // event marks and plots all use physical time, not the union's index.
    scrub.max=String(duration);
    $('end').textContent='/ '+seconds(duration);
    let cursor=0, previous=-1, split=false, current=[], startTime=0, startAt=0, playing=false;
    function draw() {
      const time=times[cursor];
      current=runs.map(r=>viewAt(r,time));
      scrub.value=String(time);
      scrub.setAttribute('aria-valuetext',seconds(time));
      scrub.parentElement.style.setProperty('--progress',time/duration*100+'%');
      $('panelTime').textContent=seconds(time);
      $('clock').textContent=seconds(time);
      $('frame').textContent='Frame '+(cursor+1)+' / '+times.length;
      $('prev').disabled=cursor===0;
      $('next').disabled=cursor===last;
      if (cursor!==previous) {
        for (const el of eventMap.get(previous)||[]) el.classList.remove('active');
        for (const el of eventMap.get(cursor)||[]) el.classList.add('active');
        previous=cursor;
      }
      if (scene && stage.clientWidth && stage.clientHeight) scene.paint(current,split);
      charts(current,time);
      $('observed').textContent=runs.map((r,i) => {
        const {ended,tick,arrows}=current[i];
        const end='Ended at '+seconds(r.times.at(-1));
        const label=ended ? end : labels[i].name;
        if (labels[i].node.textContent!==label) labels[i].node.textContent=label;
        return (count===2?letter(i)+' · ':'')+(ended ? end+' · final pose' :
          'Tick '+tick+' · '+arrows.filter(c=>c[1]).length+' world contacts');
      }).join('   /   ');
    }
    function stop() {
      playing=false;
      $('play').setAttribute('aria-label','Play');
      $('playIcon').setAttribute('d','M5 2l13 8-13 8z');
    }
    function select(j) {
      stop(); cursor=clamp(j,0,last); draw();
    }
    function seek(time) { select(nearest(times,time)); }
    function resume() {
      if (playing) { stop(); return; }
      if (cursor===last) cursor=0;
      startTime=performance.now(); startAt=times[cursor]; playing=true;
      $('play').setAttribute('aria-label','Pause');
      $('playIcon').setAttribute('d','M4 3h4v14H4zm8 0h4v14h-4z');
      requestAnimationFrame(advance);
    }
    function advance(now) {
      if (!playing) return;
      const t=startAt+Math.max(0,now-startTime)*Number($('speed').value)/1000;
      const index=nearest(times,t);
      if (cursor!==index || previous!==index) { cursor=index; draw(); }
      if (t>=duration) stop();
      else requestAnimationFrame(advance);
    }
    function compare(side) {
      split=side && count===2;
      $('overlay').setAttribute('aria-pressed',String(!split));
      $('split').setAttribute('aria-pressed',String(split));
      $('tags').style.justifyContent=split?'space-between':'flex-start';
      stage.parentElement.classList.toggle('divided',split);
      draw();
    }
    function camera(action,amount=0) {
      if (!scene) return;
      const state=scene.camera;
      if (action==='reset') Object.assign(state,{yaw:-1.02,pitch:.43,zoom:1});
      if (action==='zoom') state.zoom=clamp(state.zoom*amount,.15,12);
      if (action==='yaw') state.yaw+=amount;
      if (action==='pitch') state.pitch=clamp(state.pitch+amount,.025,1.53);
      draw();
    }
    $('play').onclick=resume;
    $('prev').onclick=()=>select(cursor-1);
    $('next').onclick=()=>select(cursor+1);
    $('reset').onclick=()=>camera('reset');
    $('plus').onclick=()=>camera('zoom',1.22);
    $('minus').onclick=()=>camera('zoom',1/1.22);
    $('overlay').onclick=()=>compare(false);
    $('split').onclick=()=>compare(true);
    $('speed').onchange=()=>{startTime=performance.now(); startAt=times[cursor];};
    scrub.oninput=()=>seek(Number(scrub.value));
    for (const id of ['forces','tracks','skeleton']) $(id).onchange=draw;
    let drag=null;
    stage.onpointerdown=e=>{
      if (!scene) return;
      drag={x:e.clientX,y:e.clientY,yaw:scene.camera.yaw,pitch:scene.camera.pitch};
      stage.setPointerCapture(e.pointerId);
    };
    stage.onpointermove=e=>{
      if (!drag) return;
      scene.camera.yaw=drag.yaw-(e.clientX-drag.x)/120;
      scene.camera.pitch=clamp(drag.pitch+(e.clientY-drag.y)/140,.025,1.53);
      draw();
    };
    stage.onlostpointercapture=()=>{drag=null;};
    stage.addEventListener('wheel',e=>{
      e.preventDefault(); camera('zoom',Math.exp(-e.deltaY*.001));
    },{passive:false});
    document.addEventListener('keydown',e=>{
      if (e.metaKey || e.ctrlKey || e.altKey || e.target.tagName==='SELECT') return;
      const key=e.key.toLowerCase();
      if (key===' ' && e.target.closest('button,summary,input[type=checkbox]')) return;
      const actions={
        arrowleft:()=>select(cursor-(e.shiftKey?10:1)),
        arrowright:()=>select(cursor+(e.shiftKey?10:1)),
        home:()=>select(0), end:()=>select(last), ' ':resume,
        a:()=>camera('yaw',-.13),d:()=>camera('yaw',.13),
        w:()=>camera('pitch',.09),s:()=>camera('pitch',-.09),
        '+':()=>camera('zoom',1.22),'-':()=>camera('zoom',1/1.22),r:()=>camera('reset')
      };
      if (Object.hasOwn(actions,key)) { e.preventDefault(); actions[key](); }
    });
    if (reduced.matches) $('speed').value='.5';
    reduced.addEventListener?.('change',()=>{if (reduced.matches) stop();});
    document.addEventListener('visibilitychange',()=>{if (document.hidden) stop();});
    new ResizeObserver(()=>{marks();draw();}).observe($('workspace'));
    marks(); draw();
    scene?.complete();
    // This readout is produced by the draw path, including the effective
    // quaternion normalization and the same frame selection used by the GPU.
    const initial=performance.now();
    window.frobReplay=Object.freeze({
      firstFrameMs:initial,
      graphics:!!scene,
      motionReduced:reduced.matches,
      read:()=>JSON.parse(JSON.stringify({time:times[cursor],cursor,split,playing,runs:current})),
      frame:(i,j)=>{
        if (!Number.isInteger(j) || !Number.isInteger(i) || !(i in runs) || !(j in runs[i].times))
          throw new RangeError('Recorded frame required');
        seek(runs[i].times[j]);
        return window.frobReplay.read();
      }
    });
  }
  try { show(); }
  catch (error) {
    $('issue').hidden=false;
    $('issue').textContent=error.message || 'This file could not be read.';
    throw error;
  }
})();
