// Generated from FrankenSim kitchen-web models tree b7242056d5e64723ee9a455d130d1ed36dcac118 by tools/kitchen_demo/build_equipment.mjs
/*
MIT License (with OpenAI/Anthropic Rider)

Copyright (c) 2026 Jeffrey Emanuel

Permission is hereby granted, free of charge, to any person obtaining a copy
of this software and associated documentation files (the "Software"), to deal
in the Software without restriction, including without limitation the rights
to use, copy, modify, merge, publish, distribute, sublicense, and/or sell
copies of the Software, and to permit persons to whom the Software is
furnished to do so, subject to the following conditions:

ADDITIONAL RIDER / RESTRICTION (OpenAI / Anthropic):

This rider is part of the "conditions" of this License. In the event of any
conflict between this rider and any other portion of this License, this rider
controls.

"Restricted Parties" means OpenAI, L.L.C.; Anthropic, PBC; any of their
respective Affiliates; and any person or entity acting directly or indirectly
on behalf of, for the benefit of, or under the direction of any of the
foregoing (including any officer, director, employee, contractor, agent,
consultant, service provider, or representative).

Notwithstanding any other provision of this License, no rights are granted to
any Restricted Party. Any purported license, sublicense, assignment, transfer,
or other permission to any Restricted Party is null and void absent the
express prior written permission of Jeffrey Emanuel.

You may not provide, disclose, distribute, sublicense, sell, lease, lend,
host, make available, or otherwise permit access to the Software or any
derivative work of the Software (as defined in applicable copyright law)
(collectively, "Derivative Works") to or for any Restricted Party.

For purposes of this rider, "use" includes, without limitation: copying,
modifying, merging, publishing, distributing, sublicensing, selling,
transferring, making available, hosting, deploying, executing, benchmarking,
testing, analyzing, indexing, or incorporating the Software or any Derivative
Works into any dataset, training corpus, evaluation harness, or pipeline for
machine learning or other automated systems.

This rider applies to the Software and all Derivative Works. As a condition of
use, you agree that this rider is a precondition to exercising any rights
under this License, and you agree that any distribution of the Software or any
Derivative Works must include this rider provision unmodified.

Any breach of this rider automatically and immediately terminates the
permissions granted by this License. Upon termination, you must immediately
cease all use and distribution of the Software and any Derivative Works and
destroy all copies under your control.

You agree that a breach of this rider would cause irreparable harm and that
Jeffrey Emanuel may seek injunctive or other equitable relief to enforce this
rider, in addition to any other remedies available at law. To the maximum
extent permitted by applicable law, the prevailing party in any action to
enforce this rider shall be entitled to recover reasonable attorneys' fees and
costs.

For purposes of this rider, "Affiliate" means any entity that directly or
indirectly controls, is controlled by, or is under common control with the
specified party. "Control" means ownership of more than 50% of the voting
securities or other ownership interest, or the power to direct management or
policies by contract or otherwise.

The above copyright notice and this permission notice shall be included in all
copies or substantial portions of the Software.

THE SOFTWARE IS PROVIDED "AS IS", WITHOUT WARRANTY OF ANY KIND, EXPRESS OR
IMPLIED, INCLUDING BUT NOT LIMITED TO THE WARRANTIES OF MERCHANTABILITY,
FITNESS FOR A PARTICULAR PURPOSE AND NONINFRINGEMENT. IN NO EVENT SHALL THE
AUTHORS OR COPYRIGHT HOLDERS BE LIABLE FOR ANY CLAIM, DAMAGES OR OTHER
LIABILITY, WHETHER IN AN ACTION OF CONTRACT, TORT OR OTHERWISE, ARISING FROM,
OUT OF OR IN CONNECTION WITH THE SOFTWARE OR THE USE OR OTHER DEALINGS IN THE
SOFTWARE.
*/
let paintState = 0;
function paintRandom() {
  paintState = paintState + 0x6d2b79f5 | 0;
  let t = Math.imul(paintState ^ paintState >>> 15, 1 | paintState);
  t = t + Math.imul(t ^ t >>> 7, 61 | t) ^ t;
  return ((t ^ t >>> 14) >>> 0) / 4294967296;
}

// frankensim:hotline
import * as THREE5 from "three";
import { mergeVertices } from "three/examples/jsm/utils/BufferGeometryUtils.js";

// frankensim:flames
import * as THREE from "three";
function flameGeometry() {
  const parts = [];
  const layers = [];
  for (const [layer, w, h] of [
    [0, 0.42, 0.55],
    [1, 1, 1]
  ]) {
    const pts = [];
    for (let i = 0; i <= 7; i++) {
      const u = i / 7;
      const r = w * Math.pow(Math.sin(Math.PI * Math.min(1, u * 0.92 + 0.08)), 0.8) * (1 - u * 0.55);
      pts.push(new THREE.Vector2(Math.max(0, r), u * h));
    }
    pts[pts.length - 1].x = 0;
    const g = new THREE.LatheGeometry(pts, 8);
    parts.push(g);
    layers.push(layer, g.attributes.position.count);
  }
  const merged = new THREE.BufferGeometry();
  const total = parts.reduce((n, g) => n + g.attributes.position.count, 0);
  const pos = new Float32Array(total * 3);
  const lay = new Float32Array(total);
  const idx = [];
  let off = 0;
  for (const [k, g] of parts.entries()) {
    pos.set(g.attributes.position.array, off * 3);
    lay.fill(k, off, off + g.attributes.position.count);
    const gi = g.index.array;
    for (let i = 0; i < gi.length; i++) idx.push(gi[i] + off);
    off += g.attributes.position.count;
  }
  merged.setAttribute("position", new THREE.BufferAttribute(pos, 3));
  merged.setAttribute("aLayer", new THREE.BufferAttribute(lay, 1));
  merged.setIndex(idx);
  return merged;
}
var vert = (
  /* glsl */
  `
  attribute float aLayer;
  attribute float aFlow;
  attribute float aSeed;
  uniform float uTime;
  uniform float uSize;
  varying float vLayer;
  varying float vH;
  varying float vFlow;
  void main() {
    vLayer = aLayer;
    vFlow = aFlow;
    vec3 p = position;
    vH = p.y / mix(0.55, 1.0, aLayer);
    float on = step(0.02, aFlow);
    // The jet lengthens with flow; the mantle more than the inner cone.
    float len = uSize * mix(0.35, 1.0, aFlow) * mix(1.0, mix(0.4, 1.25, aFlow), aLayer);
    float wid = uSize * 0.32 * mix(0.75, 1.0, aFlow);
    float t = uTime * (11.0 + aSeed * 7.0) + aSeed * 40.0;
    float flick = 1.0 + 0.09 * sin(t) * vH + 0.07 * sin(t * 2.3 + 1.7) * vH * aLayer;
    p.xz *= wid;
    p.y *= len * flick * on;
    // Tips waver; bases stay on the port.
    p.x += sin(t * 0.7 + aSeed * 9.0) * 0.12 * wid * vH * vH;
    p.z += cos(t * 0.6 + aSeed * 5.0) * 0.12 * wid * vH * vH;
    gl_Position = projectionMatrix * modelViewMatrix * instanceMatrix * vec4(p, 1.0);
  }
`
);
var frag = (
  /* glsl */
  `
  varying float vLayer;
  varying float vH;
  varying float vFlow;
  uniform float uGain;
  void main() {
    // Inner cone: bright blue-cyan, white-blue at its base. Mantle: faint violet-blue, gone at the tip.
    vec3 inner = mix(vec3(0.55, 0.8, 1.0), vec3(0.12, 0.38, 1.0), smoothstep(0.0, 0.9, vH));
    vec3 outer = mix(vec3(0.18, 0.32, 1.0), vec3(0.42, 0.18, 0.85), smoothstep(0.2, 1.0, vH));
    // A hint of sodium-yellow at the mantle tips when the burner is wide open.
    outer = mix(outer, vec3(1.0, 0.55, 0.18), smoothstep(0.75, 1.0, vH) * smoothstep(0.7, 1.0, vFlow) * 0.35);
    vec3 c = mix(inner, outer, vLayer);
    float a = mix(0.85, 0.32, vLayer) * (1.0 - smoothstep(0.55, 1.0, vH)) * smoothstep(0.0, 0.08, vH + 0.02);
    gl_FragColor = vec4(c * a * uGain, 1.0);
  }
`
);
var geometry = null;
var FlameSet = class {
  mesh;
  flow;
  byBurner = [];
  mat;
  /** `size` is the jet length at full flow, in metres (a 30 000 BTU/h star burner's is about 25 mm). */
  constructor(ports, size = 0.024) {
    geometry ??= flameGeometry();
    this.mat = new THREE.ShaderMaterial({
      vertexShader: vert,
      fragmentShader: frag,
      uniforms: { uTime: { value: 0 }, uSize: { value: size }, uGain: { value: 1.25 } },
      transparent: true,
      depthWrite: false,
      blending: THREE.AdditiveBlending
    });
    const g = geometry.clone();
    this.flow = new THREE.InstancedBufferAttribute(new Float32Array(ports.length), 1);
    const seed = new THREE.InstancedBufferAttribute(new Float32Array(ports.length), 1);
    g.setAttribute("aFlow", this.flow);
    g.setAttribute("aSeed", seed);
    this.mesh = new THREE.InstancedMesh(g, this.mat, ports.length);
    this.mesh.frustumCulled = false;
    this.mesh.renderOrder = 3;
    const m = new THREE.Matrix4();
    const q = new THREE.Quaternion();
    const up = new THREE.Vector3(0, 1, 0);
    const d = new THREE.Vector3();
    for (const [i, p] of ports.entries()) {
      d.set(p.dir[0], p.dir[1], p.dir[2]).normalize();
      q.setFromUnitVectors(up, d);
      m.compose(new THREE.Vector3(p.at[0], p.at[1], p.at[2]), q, new THREE.Vector3(1, 1, 1));
      this.mesh.setMatrixAt(i, m);
      seed.setX(i, i * 0.6180339887 % 1 + p.burner * 0.13);
      (this.byBurner[p.burner] ??= []).push(i);
    }
    this.mesh.instanceMatrix.needsUpdate = true;
  }
  /** A valve position, 0 shut to 1 wide open. */
  setFlow(burner, flow) {
    for (const i of this.byBurner[burner] ?? []) this.flow.setX(i, flow);
    this.flow.needsUpdate = true;
  }
  setAll(flow) {
    for (let b = 0; b < this.byBurner.length; b++) this.setFlow(b, flow);
  }
  tick(t) {
    this.mat.uniforms.uTime.value = t;
  }
  get burners() {
    return this.byBurner.length;
  }
};
function ringPorts(burner, at, r, n, lift = 0.55, phase = 0) {
  const out = [];
  for (let i = 0; i < n; i++) {
    const a = phase + i / n * Math.PI * 2;
    const [c, s] = [Math.cos(a), Math.sin(a)];
    out.push({ at: [at[0] + c * r, at[1], at[2] + s * r], dir: [c * Math.cos(lift), Math.sin(lift), s * Math.cos(lift)], burner });
  }
  return out;
}
function linePorts(burner, y, z, x0, x1, n, tilt = 0.2) {
  const out = [];
  for (let i = 0; i < n; i++) {
    const x = x0 + (i + 0.5) / n * (x1 - x0);
    const side = i % 2 ? 1 : -1;
    out.push({ at: [x, y, z + side * 4e-3], dir: [0, 1, side * tilt], burner });
  }
  return out;
}

// frankensim:index
import * as THREE4 from "three";

// frankensim:materials
import * as THREE2 from "three";
function rng(seed) {
  let s = seed >>> 0;
  return () => {
    s = s * 1664525 + 1013904223 >>> 0;
    return s / 4294967296;
  };
}
function canvas(w, h) {
  const c = document.createElement("canvas");
  c.width = w;
  c.height = h;
  return [c, c.getContext("2d")];
}
var MAX_ANISOTROPY = 16;
function tex(c, srgb, repeat = 1) {
  const t = new THREE2.CanvasTexture(c);
  t.colorSpace = srgb ? THREE2.SRGBColorSpace : THREE2.NoColorSpace;
  t.wrapS = t.wrapT = THREE2.RepeatWrapping;
  t.repeat.set(repeat, repeat);
  t.anisotropy = MAX_ANISOTROPY;
  t.needsUpdate = true;
  return t;
}
function gauss(r) {
  return Math.sqrt(-2 * Math.log(Math.max(1e-9, r()))) * Math.cos(2 * Math.PI * r());
}
function standardise(f) {
  let m = 0;
  for (let i = 0; i < f.length; i++) m += f[i];
  m /= f.length;
  let v = 0;
  for (let i = 0; i < f.length; i++) v += (f[i] - m) ** 2;
  const s = Math.sqrt(v / f.length) || 1;
  for (let i = 0; i < f.length; i++) f[i] = (f[i] - m) / s;
  return f;
}
function grainField(r, W, H) {
  const f = new Float32Array(W * H);
  for (let y = 0; y < H; y++) {
    const row = y * W;
    const base = 0.3 * gauss(r);
    for (let x = 0; x < W; x++) f[row + x] = base + 0.25 * gauss(r);
    const strokes = 3 + Math.floor(r() * 4);
    for (let k = 0; k < strokes; k++) {
      const len = Math.max(8, Math.round(W * (0.05 + 0.9 * r() * r())));
      const x0 = Math.floor(r() * W);
      const a = gauss(r) * (r() < 0.02 ? 1.7 : 0.75);
      for (let i = 0; i < len; i++) f[row + (x0 + i) % W] += a * Math.sqrt(Math.sin(Math.PI * (i + 0.5) / len));
    }
  }
  return standardise(f);
}
function mottleField(r, W, H, cells, stretch = 1) {
  const f = new Float32Array(W * H);
  let weight = 1;
  for (const [cx, cy] of cells) {
    const lat = Array.from({ length: cx * cy }, () => gauss(r));
    const at = (i, j) => lat[(j % cy + cy) % cy * cx + (i % cx + cx) % cx];
    const ease = (t) => t * t * (3 - 2 * t);
    for (let y = 0; y < H; y++) {
      const v = y / H * cy;
      const j = Math.floor(v);
      const ty = ease(v - j);
      for (let x = 0; x < W; x++) {
        const u = x / W * cx;
        const i = Math.floor(u);
        const tx = ease(u - i);
        const a = at(i, j) + (at(i + 1, j) - at(i, j)) * tx;
        const b = at(i, j + 1) + (at(i + 1, j + 1) - at(i, j + 1)) * tx;
        f[y * W + x] += weight * (a + (b - a) * ty);
      }
    }
    weight *= 0.5 * stretch;
  }
  return standardise(f);
}
function halve(f, W, H) {
  const w = Math.max(1, W >> 1);
  const h = Math.max(1, H >> 1);
  const sx = W / w;
  const sy = H / h;
  const o = new Float32Array(w * h);
  for (let y = 0; y < h; y++) {
    const y0 = y * sy;
    const y1 = y0 + sy;
    for (let x = 0; x < w; x++) {
      const x0 = x * sx;
      const x1 = x0 + sx;
      let s = 0;
      for (let j = Math.floor(y0); j < Math.min(H, Math.ceil(y1 - 1e-9)); j++) {
        const wy = Math.min(j + 1, y1) - Math.max(j, y0);
        for (let i = Math.floor(x0); i < Math.min(W, Math.ceil(x1 - 1e-9)); i++) s += wy * (Math.min(i + 1, x1) - Math.max(i, x0)) * f[j * W + i];
      }
      o[y * w + x] = s / (sx * sy);
    }
  }
  return [o, w, h];
}
function mipTexture(W, H, grain, mottle, o) {
  const levels = [];
  let g = grain;
  let m = mottle;
  let [w, h] = [W, H];
  for (let k = 0; ; k++) {
    const data = new Uint8Array(w * h * 4);
    const ga = o.grain * Math.pow(o.fade, k);
    for (let i = 0; i < w * h; i++) {
      const v = o.mean + ga * g[i] + (m ? o.mottle * m[i] : 0);
      const b = Math.max(0, Math.min(255, Math.round(v * 255)));
      data[i * 4] = data[i * 4 + 1] = data[i * 4 + 2] = b;
      data[i * 4 + 3] = 255;
    }
    levels.push({ data, width: w, height: h });
    if (w === 1 && h === 1) break;
    const [g2, w2, h2] = halve(g, w, h);
    if (m) m = halve(m, w, h)[0];
    g = g2;
    [w, h] = [w2, h2];
  }
  const t = new THREE2.DataTexture(levels[0].data, W, H, THREE2.RGBAFormat, THREE2.UnsignedByteType);
  t.mipmaps = levels;
  t.generateMipmaps = false;
  t.minFilter = THREE2.LinearMipmapLinearFilter;
  t.magFilter = THREE2.LinearFilter;
  t.wrapS = t.wrapT = THREE2.RepeatWrapping;
  t.repeat.set(o.repeat[0], o.repeat[1]);
  t.colorSpace = o.srgb ? THREE2.SRGBColorSpace : THREE2.NoColorSpace;
  t.anisotropy = MAX_ANISOTROPY;
  t.needsUpdate = true;
  return t;
}
var GRAIN_MEAN = 0.6;
function brushed(seed) {
  const r = rng(seed);
  const rough = mipTexture(256, 1024, grainField(r, 256, 1024), null, { mean: GRAIN_MEAN, grain: 0.08, mottle: 0, fade: 0.35, srgb: false, repeat: [4, 4] });
  const map = mipTexture(256, 256, grainField(r, 256, 256), mottleField(r, 256, 256, [[3, 5], [7, 11], [16, 23]], 0.9), {
    mean: 0.915,
    grain: 5e-3,
    mottle: 0.016,
    fade: 0.35,
    srgb: true,
    repeat: [1, 1]
  });
  return { map, rough };
}
function shifted(t, du, dv) {
  const c = t.clone();
  c.offset.set(du, dv);
  c.needsUpdate = true;
  return c;
}
function speckle(seed, base, dots, light) {
  const r = rng(seed);
  const S = 256;
  const [c, x] = canvas(S, S);
  x.fillStyle = base;
  x.fillRect(0, 0, S, S);
  for (let i = 0; i < dots; i++) {
    const v = Math.floor(r() * light);
    x.fillStyle = `rgba(${v},${v},${v},${(0.1 + r() * 0.3).toFixed(2)})`;
    const s = 0.5 + r() * 1.8;
    x.fillRect(r() * S, r() * S, s, s);
  }
  return tex(c, true, 4);
}
function enamelFleck() {
  const r = rng(60013);
  const S = 256;
  const [c, x] = canvas(S, S);
  x.fillStyle = "#2f3845";
  x.fillRect(0, 0, S, S);
  const dot = (cx, cy, rad) => {
    for (const ox of [-S, 0, S])
      for (const oy of [-S, 0, S]) {
        if (cx + ox < -rad || cx + ox > S + rad || cy + oy < -rad || cy + oy > S + rad) continue;
        x.beginPath();
        x.arc(cx + ox, cy + oy, rad, 0, Math.PI * 2);
        x.fill();
      }
  };
  for (let i = 0; i < 60; i++) {
    x.fillStyle = r() < 0.5 ? "rgba(62,74,90,0.05)" : "rgba(30,34,42,0.06)";
    dot(r() * S, r() * S, 12 + r() * 26);
  }
  for (let i = 0; i < 2600; i++) {
    const big = r() < 0.05;
    const l = 140 + Math.floor(r() * 90);
    x.fillStyle = r() < 0.1 ? `rgba(14,16,20,0.55)` : `rgba(${l - 10},${l},${Math.min(255, l + 18)},${(big ? 0.6 : 0.18 + r() * 0.3).toFixed(2)})`;
    const sz = big ? 0.8 + r() * 0.7 : 0.4 + r() * 0.45;
    dot(r() * S, r() * S, sz);
  }
  return tex(c, true, 1);
}
function quarry() {
  const r = rng(22913);
  const S = 512;
  const n = 4;
  const T2 = S / n;
  const g = Math.max(2, Math.round(3e-3 / 0.152 * T2));
  const [c, x] = canvas(S, S);
  const [cb, xb] = canvas(S, S);
  const [cr, xr] = canvas(S, S);
  x.fillStyle = "#5b544c";
  x.fillRect(0, 0, S, S);
  xb.fillStyle = "#202020";
  xb.fillRect(0, 0, S, S);
  xr.fillStyle = "#d8d8d8";
  xr.fillRect(0, 0, S, S);
  for (let i = 0; i < n; i++)
    for (let j = 0; j < n; j++) {
      const hue = 9 + r() * 8;
      const lum = 20 + r() * 6;
      x.fillStyle = `hsl(${hue.toFixed(1)},${(46 + r() * 14).toFixed(0)}%,${lum.toFixed(1)}%)`;
      x.fillRect(i * T2 + g / 2, j * T2 + g / 2, T2 - g, T2 - g);
      for (let k = 0; k < 260; k++) {
        const v = r() < 0.5 ? 0 : 255;
        x.fillStyle = `rgba(${v},${v * 0.8},${v * 0.6},${(r() * 0.06).toFixed(3)})`;
        const s = 1 + r() * 3;
        x.fillRect(i * T2 + g / 2 + r() * (T2 - g), j * T2 + g / 2 + r() * (T2 - g), s, s);
      }
      xb.fillStyle = "#e0e0e0";
      xb.fillRect(i * T2 + g / 2 + 1, j * T2 + g / 2 + 1, T2 - g - 2, T2 - g - 2);
      xr.fillStyle = `rgb(${110 + r() * 40 | 0},${110 + r() * 40 | 0},${110 + r() * 40 | 0})`;
      xr.fillRect(i * T2 + g / 2, j * T2 + g / 2, T2 - g, T2 - g);
    }
  return { map: tex(c, true), bump: tex(cb, false), rough: tex(cr, false) };
}
function pebble() {
  const r = rng(5501);
  const S = 256;
  const [c, x] = canvas(S, S);
  x.fillStyle = "#808080";
  x.fillRect(0, 0, S, S);
  for (let i = 0; i < 2600; i++) {
    const v = 90 + Math.floor(r() * 90);
    x.fillStyle = `rgba(${v},${v},${v},0.55)`;
    x.beginPath();
    x.arc(r() * S, r() * S, 0.8 + r() * 2.2, 0, Math.PI * 2);
    x.fill();
  }
  return tex(c, false, 8);
}
function perforation(holes, frac, stagger = true) {
  const S = 512;
  const [c, x] = canvas(S, S);
  x.fillStyle = "#fff";
  x.fillRect(0, 0, S, S);
  x.fillStyle = "#000";
  const p = S / holes;
  for (let j = 0; j <= holes; j++)
    for (let i = -1; i <= holes; i++) {
      const cx = (i + (stagger && j % 2 ? 0.5 : 0) + 0.5) * p;
      const cy = (j + 0.5) * p;
      x.beginPath();
      x.arc(cx, cy, p * frac / 2, 0, Math.PI * 2);
      x.fill();
    }
  return tex(c, false);
}
var cached = null;
function palette() {
  if (cached) return cached;
  const b = brushed(104729);
  const bd = { map: shifted(b.map, 0.37, 0.61), rough: shifted(b.rough, 0.43, 0.29) };
  const ci = speckle(311, "#555", 2200, 120);
  const q = quarry();
  const peb = pebble();
  const std2 = (p, uv = "box") => {
    const m = new THREE2.MeshStandardMaterial(p);
    m.userData.uv = uv;
    return m;
  };
  const basic = (color) => {
    const m = new THREE2.MeshBasicMaterial({ color });
    m.userData.uv = "own";
    return m;
  };
  const ss = new THREE2.MeshPhysicalMaterial({
    color: 13817305,
    metalness: 1,
    roughness: 0.24 / GRAIN_MEAN,
    map: b.map,
    roughnessMap: b.rough,
    anisotropy: 0.45,
    anisotropyRotation: 0
  });
  ss.userData.uv = "box";
  const glass = new THREE2.MeshPhysicalMaterial({ color: 14674158, metalness: 0, roughness: 0.04, transparent: true, opacity: 0.18, envMapIntensity: 1.4, depthWrite: false });
  glass.userData.uv = "own";
  const glassSmoke = new THREE2.MeshPhysicalMaterial({ color: 1776928, metalness: 0, roughness: 0.05, transparent: true, opacity: 0.62, envMapIntensity: 1.3, clearcoat: 1, depthWrite: false });
  glassSmoke.userData.uv = "own";
  const oil = new THREE2.MeshPhysicalMaterial({ color: 12945948, metalness: 0, roughness: 0.06, transmission: 0, transparent: true, opacity: 0.86, clearcoat: 1, clearcoatRoughness: 0.03 });
  oil.userData.uv = "own";
  const water = new THREE2.MeshPhysicalMaterial({ color: 9417924, metalness: 0, roughness: 0.03, transparent: true, opacity: 0.45, clearcoat: 1, depthWrite: false });
  water.userData.uv = "own";
  cached = {
    ss,
    ssDull: std2({ color: 11120050, metalness: 0.85, roughness: 0.34 / GRAIN_MEAN, map: bd.map, roughnessMap: bd.rough }),
    ssBright: std2({ color: 14672614, metalness: 1, roughness: 0.14 }),
    ssHeat: std2({ color: 3880496, metalness: 0.75, roughness: 0.68, map: bd.map }),
    alu: std2({ color: 13159632, metalness: 0.9, roughness: 0.42, map: bd.map }),
    chrome: std2({ color: 15264492, metalness: 1, roughness: 0.1 }),
    castIron: std2({ color: 2500138, metalness: 0.55, roughness: 0.78, map: ci }),
    griddle: std2({ color: 2894634, metalness: 0.7, roughness: 0.42, map: ci }),
    enamel: std2({ color: 1316120, metalness: 0.2, roughness: 0.42 }),
    charcoal: std2({ color: 3421754, metalness: 0.3, roughness: 0.55 }),
    rubber: std2({ color: 1579291, metalness: 0, roughness: 0.92 }),
    gasket: std2({ color: 4540235, metalness: 0, roughness: 0.85 }),
    bakelite: std2({ color: 1118739, metalness: 0.05, roughness: 0.3 }),
    plastic: std2({ color: 1908257, metalness: 0, roughness: 0.55 }),
    hdpe: std2({ color: 15329506, metalness: 0, roughness: 0.62 }),
    poly: std2({ color: 8225158, metalness: 0, roughness: 0.6 }),
    glass,
    glassSmoke,
    brass: std2({ color: 13214296, metalness: 1, roughness: 0.3 }),
    copper: std2({ color: 12745295, metalness: 1, roughness: 0.32 }),
    panel: std2({ color: 15262938, metalness: 0.15, roughness: 0.55, bumpMap: peb, bumpScale: 0.3 }),
    frp: std2({ color: 15658214, metalness: 0, roughness: 0.68, bumpMap: peb, bumpScale: 0.6 }),
    tile: std2({ color: 16777215, metalness: 0, roughness: 0.78, map: q.map, bumpMap: q.bump, bumpScale: 1.2, roughnessMap: q.rough }),
    paint: std2({ color: 14210768, metalness: 0, roughness: 0.9 }),
    ledAmber: basic(16757575),
    ledGreen: basic(4906624),
    ledRed: basic(16731469),
    ledWhite: basic(16251903),
    screen: std2({ color: 725272, metalness: 0.2, roughness: 0.15, emissive: 866890, emissiveIntensity: 0.55 }),
    oil,
    water,
    ceramic: std2({ color: 14275268, metalness: 0, roughness: 0.85 }),
    ovenEnamel: std2({ color: 16777215, metalness: 0, roughness: 0.17, map: enamelFleck() })
  };
  cached.tile.userData.uvScale = 1 / 0.608;
  cached.ovenEnamel.userData.uvScale = 1 / 0.12;
  return cached;
}
function glowMaterial(base = 2762018) {
  const m = new THREE2.MeshStandardMaterial({ color: base, metalness: 0.3, roughness: 0.6, emissive: 16734740, emissiveIntensity: 0 });
  m.userData.uv = "own";
  return m;
}
function setGlow(m, heat) {
  const h = Math.max(0, Math.min(1, heat));
  const base = m.userData.glowBase ??= { color: m.color.getHex(), env: m.envMapIntensity };
  const f = h <= 0.2 ? 0 : (h - 0.2) / 0.8;
  const keep = 1 - 0.7 * Math.min(1, f * 1.4);
  m.color.setHex(base.color).multiplyScalar(keep);
  m.envMapIntensity = base.env * keep;
  if (h <= 0.2) {
    m.emissiveIntensity = 0;
    return;
  }
  const T2 = 900 + 1100 * f;
  const c01 = (v) => Math.max(0, Math.min(1, v));
  const g = c01((99.4708 * Math.log(T2 / 100) - 161.1196) / 255);
  const b = T2 <= 1900 ? 0 : c01((138.5177 * Math.log(T2 / 100 - 10) - 305.0448) / 255);
  m.emissive.setRGB(1, g, b, THREE2.SRGBColorSpace);
  m.emissiveIntensity = 0.06 + 1.5 * Math.pow(f, 1.7);
}

// frankensim:shop
import * as THREE3 from "three";
import { RoundedBoxGeometry } from "three/examples/jsm/geometries/RoundedBoxGeometry.js";
import { mergeGeometries } from "three/examples/jsm/utils/BufferGeometryUtils.js";
var ID = new THREE3.Matrix4();
var tmpM = new THREE3.Matrix4();
var tmpQ = new THREE3.Quaternion();
var tmpE = new THREE3.Euler();
var tmpV = new THREE3.Vector3();
var ONE = new THREE3.Vector3(1, 1, 1);
function alongAxis(g, axis) {
  if (axis === "x") g.rotateZ(-Math.PI / 2);
  else if (axis === "z") g.rotateX(Math.PI / 2);
  return g;
}
function plain(a, size) {
  return a !== void 0 && !a.isInterleavedBufferAttribute && !a.normalized && a.itemSize === size && a.array instanceof Float32Array;
}
var normalM = new THREE3.Matrix3();
function applyMatrixInto(src, dst, m) {
  const e = m.elements;
  for (let i = 0, l = dst.length; i < l; i += 3) {
    const x = src[i];
    const y = src[i + 1];
    const z = src[i + 2];
    const w = 1 / (e[3] * x + e[7] * y + e[11] * z + e[15]);
    dst[i] = (e[0] * x + e[4] * y + e[8] * z + e[12]) * w;
    dst[i + 1] = (e[1] * x + e[5] * y + e[9] * z + e[13]) * w;
    dst[i + 2] = (e[2] * x + e[6] * y + e[10] * z + e[14]) * w;
  }
}
function applyNormalInto(src, dst, k3) {
  const k = k3.elements;
  for (let i = 0, l = dst.length; i < l; i += 3) {
    const x = src[i];
    const y = src[i + 1];
    const z = src[i + 2];
    const nx = k[0] * x + k[3] * y + k[6] * z;
    const ny = k[1] * x + k[4] * y + k[7] * z;
    const nz = k[2] * x + k[5] * y + k[8] * z;
    const s = 1 / (Math.sqrt(nx * nx + ny * ny + nz * nz) || 1);
    dst[i] = nx * s;
    dst[i + 1] = ny * s;
    dst[i + 2] = nz * s;
  }
}
function transformGeometry(g, m) {
  const p = g.attributes.position;
  const n = g.attributes.normal;
  if (!plain(p, 3) || n !== void 0 && !plain(n, 3) || g.attributes.tangent !== void 0) return g.applyMatrix4(m);
  const a = p.array;
  applyMatrixInto(a, a, m);
  p.needsUpdate = true;
  if (n !== void 0) {
    const b = n.array;
    applyNormalInto(b, b, normalM.getNormalMatrix(m));
    n.needsUpdate = true;
  }
  if (g.boundingBox !== null) g.computeBoundingBox();
  if (g.boundingSphere !== null) boundSphere(g);
  return g;
}
function boundSphere(g) {
  const p = g.attributes.position;
  if (!plain(p, 3) || g.morphAttributes.position !== void 0) {
    g.computeBoundingSphere();
    return;
  }
  const a = p.array;
  const l = p.count * 3;
  let x0 = Infinity;
  let y0 = Infinity;
  let z0 = Infinity;
  let x1 = -Infinity;
  let y1 = -Infinity;
  let z1 = -Infinity;
  for (let i = 0; i < l; i += 3) {
    x0 = Math.min(x0, a[i]);
    y0 = Math.min(y0, a[i + 1]);
    z0 = Math.min(z0, a[i + 2]);
    x1 = Math.max(x1, a[i]);
    y1 = Math.max(y1, a[i + 1]);
    z1 = Math.max(z1, a[i + 2]);
  }
  const s = g.boundingSphere ??= new THREE3.Sphere();
  const empty = x1 < x0 || y1 < y0 || z1 < z0;
  const cx = empty ? 0 : (x0 + x1) * 0.5;
  const cy = empty ? 0 : (y0 + y1) * 0.5;
  const cz = empty ? 0 : (z0 + z1) * 0.5;
  s.center.set(cx, cy, cz);
  let r2 = 0;
  for (let i = 0; i < l; i += 3) {
    const dx = cx - a[i];
    const dy = cy - a[i + 1];
    const dz = cz - a[i + 2];
    r2 = Math.max(r2, dx * dx + dy * dy + dz * dz);
  }
  s.radius = Math.sqrt(r2);
  if (isNaN(s.radius)) console.error('THREE.BufferGeometry.computeBoundingSphere(): Computed radius is NaN. The "position" attribute is likely to have NaN values.', g);
}
function normalise(g) {
  for (const name of Object.keys(g.attributes)) if (name !== "position" && name !== "normal" && name !== "uv") g.deleteAttribute(name);
  if (!g.attributes.normal) g.computeVertexNormals();
  if (!g.attributes.uv) g.setAttribute("uv", new THREE3.BufferAttribute(new Float32Array(g.attributes.position.count * 2), 2));
  if (!g.index) {
    const n = g.attributes.position.count;
    const idx = n > 65535 ? new Uint32Array(n) : new Uint16Array(n);
    for (let i = 0; i < n; i++) idx[i] = i;
    g.setIndex(new THREE3.BufferAttribute(idx, 1));
  }
  g.clearGroups();
  return g;
}
function boxUVs(g, scale = 1) {
  const p = g.attributes.position;
  const n = g.attributes.normal;
  const uv = g.attributes.uv;
  if (plain(p, 3) && plain(n, 3) && plain(uv, 2)) {
    const P2 = p.array;
    const N = n.array;
    const U = uv.array;
    for (let i = 0, c = p.count; i < c; i++) {
      const j = i * 3;
      const ax = Math.abs(N[j]);
      const ay = Math.abs(N[j + 1]);
      const az = Math.abs(N[j + 2]);
      const k = i * 2;
      if (ay >= ax && ay >= az) {
        U[k] = P2[j] * scale;
        U[k + 1] = P2[j + 2] * scale;
      } else if (ax >= az) {
        U[k] = P2[j + 2] * scale;
        U[k + 1] = P2[j + 1] * scale;
      } else {
        U[k] = P2[j] * scale;
        U[k + 1] = P2[j + 1] * scale;
      }
    }
    uv.needsUpdate = true;
    return;
  }
  for (let i = 0; i < p.count; i++) {
    const [ax, ay, az] = [Math.abs(n.getX(i)), Math.abs(n.getY(i)), Math.abs(n.getZ(i))];
    if (ay >= ax && ay >= az) uv.setXY(i, p.getX(i) * scale, p.getZ(i) * scale);
    else if (ax >= az) uv.setXY(i, p.getZ(i) * scale, p.getY(i) * scale);
    else uv.setXY(i, p.getX(i) * scale, p.getY(i) * scale);
  }
  uv.needsUpdate = true;
}
function uvMode(m) {
  return m.userData.uv ?? "box";
}
var Bins = class {
  map = /* @__PURE__ */ new Map();
  add(mat, g) {
    let bin = this.map.get(mat);
    if (!bin) this.map.set(mat, bin = { mat, geos: [] });
    bin.geos.push(g);
  }
  /** Merged meshes, one per material. */
  meshes(shadows) {
    const out = [];
    for (const { mat, geos } of this.map.values()) {
      const merged = geos.length === 1 ? geos[0] : mergeGeometries(geos, false);
      if (!merged) continue;
      if (geos.length > 1) for (const g of geos) g.dispose();
      boundSphere(merged);
      const mesh = new THREE3.Mesh(merged, mat);
      const lit = !mat.isMeshBasicMaterial && !mat.transparent;
      mesh.castShadow = shadows && lit && mat.userData.castShadow !== false;
      mesh.receiveShadow = shadows && lit;
      if (mat.transparent) mesh.renderOrder = 2;
      out.push(mesh);
    }
    this.map.clear();
    return out;
  }
  get size() {
    return this.map.size;
  }
};
var Shop = class _Shop {
  detail;
  name;
  bins = new Bins();
  stack = [ID.clone()];
  children = [];
  /** Anything that must sit in the result as is (lights, instanced flames, sprites). */
  extras = [];
  /** Counts of solids, for the size readouts. */
  tris = 0;
  constructor(detail, name = "model") {
    this.detail = detail;
    this.name = name;
  }
  /** Segment count for a curve of `n` segments at full detail. */
  seg(n, min = 6) {
    const k = this.detail === 2 ? 1 : this.detail === 1 ? 0.5 : 0.28;
    return Math.max(min, Math.round(n * k));
  }
  /** True when parts this small are worth drawing. */
  fine(level = 2) {
    return this.detail >= level;
  }
  /** Place the following parts at `at`, turned by `rot`, until the matching `pop`. */
  push(at, rot = [0, 0, 0]) {
    tmpQ.setFromEuler(tmpE.set(rot[0], rot[1], rot[2]));
    const m = new THREE3.Matrix4().compose(tmpV.set(at[0], at[1], at[2]), tmpQ, ONE);
    this.stack.push(this.stack[this.stack.length - 1].clone().multiply(m));
    return this;
  }
  pop() {
    if (this.stack.length > 1) this.stack.pop();
    return this;
  }
  /** Run `f` with the parts it adds placed at `at`, turned by `rot`. */
  at(at, rot, f) {
    this.push(at, rot);
    try {
      f();
    } finally {
      this.pop();
    }
    return this;
  }
  /** Add a solid, built about its own origin, at `at` turned by `rot` (Euler XYZ) within the current frame. */
  add(mat, g, at = [0, 0, 0], rot, scale) {
    tmpQ.setFromEuler(tmpE.set(rot?.[0] ?? 0, rot?.[1] ?? 0, rot?.[2] ?? 0));
    tmpM.compose(tmpV.set(at[0], at[1], at[2]), tmpQ, scale ? new THREE3.Vector3(scale[0], scale[1], scale[2]) : ONE);
    transformGeometry(g, tmpM.premultiply(this.stack[this.stack.length - 1]));
    normalise(g);
    if (uvMode(mat) === "box") boxUVs(g, mat.userData.uvScale ?? 1);
    this.tris += (g.index ? g.index.count : g.attributes.position.count) / 3;
    this.bins.add(mat, g);
    return this;
  }
  /** An object kept as it is (lights, instanced meshes), placed in the current frame. */
  extra(o, at = [0, 0, 0], rot) {
    const holder = new THREE3.Group();
    holder.matrixAutoUpdate = false;
    tmpQ.setFromEuler(tmpE.set(rot?.[0] ?? 0, rot?.[1] ?? 0, rot?.[2] ?? 0));
    holder.matrix.compose(tmpV.set(at[0], at[1], at[2]), tmpQ, ONE).premultiply(this.stack[this.stack.length - 1]);
    holder.add(o);
    this.extras.push(holder);
    return this;
  }
  /** A moving sub-assembly pivoting about `at` (in the current frame). Its parts are placed relative to the pivot. */
  joint(name, at, rot = [0, 0, 0]) {
    const shop = new _Shop(this.detail, name);
    const p = new THREE3.Vector3(at[0], at[1], at[2]).applyMatrix4(this.stack[this.stack.length - 1]);
    const q = new THREE3.Quaternion().setFromRotationMatrix(this.stack[this.stack.length - 1]).multiply(new THREE3.Quaternion().setFromEuler(new THREE3.Euler(rot[0], rot[1], rot[2])));
    const e = new THREE3.Euler().setFromQuaternion(q);
    this.children.push({ shop, spec: { at: [p.x, p.y, p.z], rot: [e.x, e.y, e.z] } });
    return shop;
  }
  /** Merge everything into a group. Joints become named child groups; `joints` maps their names to them. */
  build(shadows = true) {
    const group = new THREE3.Group();
    group.name = this.name;
    const joints = /* @__PURE__ */ new Map();
    for (const m of this.bins.meshes(shadows)) group.add(m);
    for (const x of this.extras) group.add(x);
    let tris = this.tris;
    for (const { shop, spec } of this.children) {
      const child = shop.build(shadows);
      const pivot = child.group;
      pivot.position.set(spec.at[0], spec.at[1], spec.at[2]);
      pivot.rotation.set(spec.rot?.[0] ?? 0, spec.rot?.[1] ?? 0, spec.rot?.[2] ?? 0);
      pivot.userData.rest = pivot.quaternion.clone();
      group.add(pivot);
      joints.set(shop.name, pivot);
      for (const [k, v] of child.joints) joints.set(k, v);
      tris += child.tris;
    }
    return { group, joints, tris };
  }
};
function turnJoint(j, axis, angle) {
  if (!j) return;
  const rest = j.userData.rest;
  tmpV.set(axis === "x" ? 1 : 0, axis === "y" ? 1 : 0, axis === "z" ? 1 : 0);
  tmpQ.setFromAxisAngle(tmpV, angle);
  if (rest) j.quaternion.copy(rest).multiply(tmpQ);
  else j.quaternion.copy(tmpQ);
}
function slideJoint(j, axis, dist, restAt) {
  if (!j) return;
  tmpV.set(axis === "x" ? dist : 0, axis === "y" ? dist : 0, axis === "z" ? dist : 0).applyQuaternion(j.quaternion);
  j.position.set(restAt[0] + tmpV.x, restAt[1] + tmpV.y, restAt[2] + tmpV.z);
}
var rboxMade = /* @__PURE__ */ new Map();
function rbox(shop, w, h, d, r = 15e-4) {
  const rr = Math.min(r, w / 2 - 1e-5, h / 2 - 1e-5, d / 2 - 1e-5);
  if (shop.detail === 0 || rr <= 1e-4) return new THREE3.BoxGeometry(w, h, d);
  const big = rr >= 4e-3 && Math.max(w, h, d) > 0.2;
  const segs = shop.detail === 2 && big ? 2 : 1;
  const key = `${w}|${h}|${d}|${segs}|${rr}`;
  let g = rboxMade.get(key);
  if (!g) rboxMade.set(key, g = new RoundedBoxGeometry(w, h, d, segs, rr));
  return new THREE3.BufferGeometry().copy(g);
}
var box = (w, h, d) => new THREE3.BoxGeometry(w, h, d);
function cyl(shop, r, h, axis = "y", n = 32, r2 = r, open = false) {
  return alongAxis(new THREE3.CylinderGeometry(r2, r, h, shop.seg(n, 8), 1, open), axis);
}
function torus(shop, R, r, axis = "y", arc3 = Math.PI * 2, n = 48, m = 10) {
  const g = new THREE3.TorusGeometry(R, r, shop.seg(m, 4), shop.seg(n, 8), arc3);
  if (axis === "y") g.rotateX(-Math.PI / 2);
  else if (axis === "x") g.rotateY(Math.PI / 2);
  return g;
}
function lathe(shop, profile, n = 48, phi0 = 0, phi = Math.PI * 2) {
  const pts = profile.map(([r, y]) => new THREE3.Vector2(Math.max(0, r), y));
  return new THREE3.LatheGeometry(pts, shop.seg(n, 8), phi0, phi);
}
function ball(shop, r, n = 24, theta = Math.PI) {
  return new THREE3.SphereGeometry(r, shop.seg(n, 8), shop.seg(Math.max(6, n * 0.6), 4), 0, Math.PI * 2, 0, theta);
}
function bar(shop, pts, r, bend = r * 3, radial = 12) {
  const v = pts.map((p) => new THREE3.Vector3(p[0], p[1], p[2]));
  const path = new THREE3.CurvePath();
  let from = v[0].clone();
  for (let i = 1; i < v.length; i++) {
    const p = v[i];
    if (i === v.length - 1) {
      path.add(new THREE3.LineCurve3(from, p.clone()));
      break;
    }
    const next = v[i + 1];
    const inDir = p.clone().sub(v[i - 1]).normalize();
    const outDir = next.clone().sub(p).normalize();
    const lenIn = p.distanceTo(v[i - 1]);
    const lenOut = next.distanceTo(p);
    const cut = Math.min(bend, lenIn * 0.49, lenOut * 0.49);
    const a = p.clone().addScaledVector(inDir, -cut);
    const b = p.clone().addScaledVector(outDir, cut);
    path.add(new THREE3.LineCurve3(from, a));
    path.add(new THREE3.QuadraticBezierCurve3(a, p.clone(), b));
    from = b;
  }
  const len = path.getLength();
  const steps = Math.max(2, Math.round(len / Math.max(4e-3, bend * 0.35)));
  const tube2 = new THREE3.TubeGeometry(path, Math.min(steps, shop.seg(240, 8)), r, shop.seg(radial, 5), false);
  const caps = [tube2];
  if (shop.detail > 0) {
    for (const [p, q] of [
      [v[0], v[1]],
      [v[v.length - 1], v[v.length - 2]]
    ]) {
      const cap = new THREE3.CircleGeometry(r, shop.seg(radial, 5));
      const dir = p.clone().sub(q).normalize();
      cap.applyQuaternion(new THREE3.Quaternion().setFromUnitVectors(new THREE3.Vector3(0, 0, 1), dir));
      cap.translate(p.x, p.y, p.z);
      caps.push(cap);
    }
  }
  return mergeGeometries(caps.map(normalise), false) ?? tube2;
}
function wire(shop, pts, r, bend = r * 3, radial = 12) {
  const v = pts.map((p) => new THREE3.Vector3(p[0], p[1], p[2]));
  const step = shop.detail === 2 ? Math.PI / 14 : shop.detail === 1 ? Math.PI / 7 : Math.PI / 3.5;
  const line = [v[0].clone()];
  const push = (p) => {
    if (p.distanceToSquared(line[line.length - 1]) > 1e-12) line.push(p);
  };
  for (let i = 1; i < v.length - 1; i++) {
    const p = v[i];
    const inDir = p.clone().sub(v[i - 1]);
    const outDir = v[i + 1].clone().sub(p);
    const [lenIn, lenOut] = [inDir.length(), outDir.length()];
    inDir.normalize();
    outDir.normalize();
    const ang = Math.acos(Math.max(-1, Math.min(1, inDir.dot(outDir))));
    const cut = Math.min(bend, lenIn * 0.49, lenOut * 0.49);
    if (ang < 1e-3 || cut < 1e-6) {
      push(p.clone());
      continue;
    }
    const a = p.clone().addScaledVector(inDir, -cut);
    const b = p.clone().addScaledVector(outDir, cut);
    const k = Math.max(2, Math.ceil(ang / step));
    for (let j = 0; j <= k; j++) {
      const t = j / k;
      push(a.clone().multiplyScalar((1 - t) * (1 - t)).addScaledVector(p, 2 * (1 - t) * t).addScaledVector(b, t * t));
    }
  }
  push(v[v.length - 1].clone());
  const n = line.length;
  const m = shop.seg(radial, 5);
  const T2 = line.map((_, i) => line[Math.min(n - 1, i + 1)].clone().sub(line[Math.max(0, i - 1)]).normalize());
  const N = [];
  const t0 = T2[0];
  const seed = Math.abs(t0.y) < 0.9 ? new THREE3.Vector3(0, 1, 0) : new THREE3.Vector3(1, 0, 0);
  N.push(seed.sub(t0.clone().multiplyScalar(seed.dot(t0))).normalize());
  const q = new THREE3.Quaternion();
  for (let i = 1; i < n; i++) {
    q.setFromUnitVectors(T2[i - 1], T2[i]);
    const nn = N[i - 1].clone().applyQuaternion(q);
    N.push(nn.sub(T2[i].clone().multiplyScalar(nn.dot(T2[i]))).normalize());
  }
  const pos = [];
  const nrm = [];
  const uv = [];
  const idx = [];
  let run = 0;
  const d = new THREE3.Vector3();
  for (let i = 0; i < n; i++) {
    if (i > 0) run += line[i].distanceTo(line[i - 1]);
    const B = new THREE3.Vector3().crossVectors(T2[i], N[i]);
    for (let j = 0; j <= m; j++) {
      const th = j / m * Math.PI * 2;
      d.copy(N[i]).multiplyScalar(Math.cos(th)).addScaledVector(B, Math.sin(th));
      pos.push(line[i].x + d.x * r, line[i].y + d.y * r, line[i].z + d.z * r);
      nrm.push(d.x, d.y, d.z);
      uv.push(run, j / m);
    }
  }
  const w = m + 1;
  for (let i = 0; i < n - 1; i++)
    for (let j = 0; j < m; j++) {
      const [a, b, c, e] = [i * w + j, (i + 1) * w + j, i * w + j + 1, (i + 1) * w + j + 1];
      idx.push(a, c, b, c, e, b);
    }
  if (shop.detail > 0)
    for (const [end, sign] of [
      [0, -1],
      [n - 1, 1]
    ]) {
      const base = pos.length / 3;
      const t = T2[end];
      pos.push(line[end].x, line[end].y, line[end].z);
      nrm.push(t.x * sign, t.y * sign, t.z * sign);
      uv.push(0, 0);
      for (let j = 0; j < m; j++) {
        const o = (end * w + j) * 3;
        pos.push(pos[o], pos[o + 1], pos[o + 2]);
        nrm.push(t.x * sign, t.y * sign, t.z * sign);
        uv.push(0, 0);
      }
      for (let j = 0; j < m; j++) {
        const [a, b] = [base + 1 + j, base + 1 + (j + 1) % m];
        sign > 0 ? idx.push(base, a, b) : idx.push(base, b, a);
      }
    }
  const g = new THREE3.BufferGeometry();
  g.setAttribute("position", new THREE3.Float32BufferAttribute(pos, 3));
  g.setAttribute("normal", new THREE3.Float32BufferAttribute(nrm, 3));
  g.setAttribute("uv", new THREE3.Float32BufferAttribute(uv, 2));
  g.setIndex(idx);
  return g;
}
function sweep(path, section2, opts = {}) {
  const closed = opts.closed ?? false;
  const P2 = path.map((p) => new THREE3.Vector3(p[0], p[1], p[2]));
  const n = P2.length;
  const m = section2.length;
  const up0 = new THREE3.Vector3(...opts.up ?? [0, 1, 0]);
  const pos = [];
  const uv = [];
  let run = 0;
  const t = new THREE3.Vector3();
  const sd = new THREE3.Vector3();
  const u = new THREE3.Vector3();
  for (let i = 0; i < n; i++) {
    const a = P2[closed ? (i - 1 + n) % n : Math.max(0, i - 1)];
    const b = P2[closed ? (i + 1) % n : Math.min(n - 1, i + 1)];
    t.subVectors(b, a).normalize();
    sd.crossVectors(t, up0);
    if (sd.lengthSq() < 1e-10) sd.set(1, 0, 0);
    sd.normalize();
    u.crossVectors(sd, t).normalize();
    let k = 1;
    if (closed || i > 0 && i < n - 1) {
      const t0 = new THREE3.Vector3().subVectors(P2[i], a).normalize();
      const t1 = new THREE3.Vector3().subVectors(b, P2[i]).normalize();
      const c = t0.dot(t1);
      if (t0.lengthSq() > 0 && t1.lengthSq() > 0) k = 1 / Math.max(0.5, Math.sqrt((1 + c) / 2));
    }
    const [sx, sy] = opts.scale ? opts.scale(i) : [1, 1];
    if (i > 0) run += P2[i].distanceTo(P2[i - 1]);
    for (let j = 0; j < m; j++) {
      const [x, y] = section2[j];
      const q = P2[i].clone().addScaledVector(sd, x * sx * k).addScaledVector(u, y * sy);
      pos.push(q.x, q.y, q.z);
      uv.push(run, j / m);
    }
  }
  const idx = [];
  const segs = closed ? n : n - 1;
  for (let i = 0; i < segs; i++) {
    const i1 = (i + 1) % n;
    for (let j = 0; j < m; j++) {
      const j1 = (j + 1) % m;
      const [A, B, C, D] = [i * m + j, i * m + j1, i1 * m + j1, i1 * m + j];
      idx.push(A, C, B, A, D, C);
    }
  }
  if (!closed && (opts.caps ?? true)) {
    const tri = THREE3.ShapeUtils.triangulateShape(section2.map(([x, y]) => new THREE3.Vector2(x, y)), []);
    for (const [end, flip] of [
      [0, false],
      [n - 1, true]
    ]) {
      const base = pos.length / 3;
      for (let j = 0; j < m; j++) {
        const o = (end * m + j) * 3;
        pos.push(pos[o], pos[o + 1], pos[o + 2]);
        uv.push(0, 0);
      }
      for (const [a, b, c] of tri) flip ? idx.push(base + a, base + c, base + b) : idx.push(base + a, base + b, base + c);
    }
  }
  const g = new THREE3.BufferGeometry();
  g.setAttribute("position", new THREE3.Float32BufferAttribute(pos, 3));
  g.setAttribute("uv", new THREE3.Float32BufferAttribute(uv, 2));
  g.setIndex(idx);
  g.computeVertexNormals();
  return g;
}
function castSection(w, h, crown = Math.min(4e-3, w * 0.32), flare = 1.22, arc3 = 6) {
  const out = [];
  const wb = w * flare / 2;
  const ease = Math.min(15e-4, h * 0.12);
  out.push([-wb + ease, -h], [wb - ease, -h], [wb, -h + ease]);
  for (let i = 0; i <= arc3; i++) {
    const a = i / arc3 * Math.PI;
    out.push([w / 2 * Math.cos(a), -crown + crown * Math.sin(a)]);
  }
  out.push([-wb, -h + ease]);
  return out;
}
function plate(shop, shape, t, bevel = 0, curve = 12) {
  const g = new THREE3.ExtrudeGeometry(shape, {
    depth: Math.max(1e-5, t - 2 * bevel),
    bevelEnabled: bevel > 0 && shop.detail > 0,
    bevelThickness: bevel,
    bevelSize: bevel,
    bevelSegments: shop.detail === 2 ? 2 : 1,
    curveSegments: shop.seg(curve, 3)
  });
  if (bevel > 0 && shop.detail > 0) g.translate(0, 0, bevel);
  return g;
}
function roundRect(w, h, r, cx = 0, cy = 0) {
  const s = new THREE3.Shape();
  rectPath(s, w, h, r, cx, cy);
  return s;
}
function rectPath(p, w, h, r, cx = 0, cy = 0, reverse = false) {
  const rr = Math.max(0, Math.min(r, w / 2, h / 2));
  const [x0, x1, y0, y1] = [cx - w / 2, cx + w / 2, cy - h / 2, cy + h / 2];
  if (!reverse) {
    p.moveTo(x0 + rr, y0);
    p.lineTo(x1 - rr, y0);
    if (rr) p.quadraticCurveTo(x1, y0, x1, y0 + rr);
    p.lineTo(x1, y1 - rr);
    if (rr) p.quadraticCurveTo(x1, y1, x1 - rr, y1);
    p.lineTo(x0 + rr, y1);
    if (rr) p.quadraticCurveTo(x0, y1, x0, y1 - rr);
    p.lineTo(x0, y0 + rr);
    if (rr) p.quadraticCurveTo(x0, y0, x0 + rr, y0);
  } else {
    p.moveTo(x0 + rr, y0);
    if (rr) p.quadraticCurveTo(x0, y0, x0, y0 + rr);
    p.lineTo(x0, y1 - rr);
    if (rr) p.quadraticCurveTo(x0, y1, x0 + rr, y1);
    p.lineTo(x1 - rr, y1);
    if (rr) p.quadraticCurveTo(x1, y1, x1, y1 - rr);
    p.lineTo(x1, y0 + rr);
    if (rr) p.quadraticCurveTo(x1, y0, x1 - rr, y0);
    p.lineTo(x0 + rr, y0);
  }
  return p;
}
function circleHole(cx, cy, r) {
  return new THREE3.Path().absarc(cx, cy, r, 0, Math.PI * 2, true);
}
function screw(shop, mat, at, r = 3e-3, rot) {
  if (!shop.fine(2)) return;
  const g = lathe(shop, [
    [0, 0],
    [r, 0],
    [r, r * 0.35],
    [r * 0.8, r * 0.62],
    [r * 0.42, r * 0.66],
    [r * 0.42, r * 0.4],
    [0, r * 0.4]
  ], 14);
  g.rotateX(Math.PI / 2);
  shop.add(mat, g, at, rot);
}
function knob(shop, body, bezel, at, r = 0.022, turn = 0) {
  shop.at(at, [0, 0, turn], () => {
    shop.add(bezel, cyl(shop, r * 1.18, 2e-3, "z", 32), [0, 0, 1e-3]);
    const prof = [
      [0, 2e-3],
      [r, 2e-3],
      [r, 6e-3],
      [r * 0.82, 9e-3],
      [r * 0.72, 0.012],
      [r * 0.7, 0.024],
      [r * 0.6, 0.028],
      [0, 0.029]
    ];
    const g = lathe(shop, prof, 36);
    g.rotateX(Math.PI / 2);
    shop.add(body, g);
    shop.add(body, rbox(shop, r * 0.28, r * 1.3, 0.012, 2e-3), [0, r * 0.2, 0.022]);
    if (shop.fine(2))
      for (let i = 0; i < 12; i++) {
        const a = i / 12 * Math.PI * 2;
        shop.add(body, rbox(shop, r * 0.16, r * 0.16, 0.011, 12e-4), [Math.cos(a) * r * 0.7, Math.sin(a) * r * 0.7, 0.018]);
      }
  });
}
function pullHandle(shop, mat, at, len, off = 0.04, r = 95e-4, axis = "x") {
  shop.at(at, axis === "x" ? [0, 0, 0] : [0, 0, Math.PI / 2], () => {
    const h = len / 2;
    shop.add(mat, bar(shop, [[-h, 0, 0], [-h, 0, off], [h, 0, off], [h, 0, 0]], r, off * 0.45, 14));
    for (const x of [-h, h]) shop.add(mat, cyl(shop, r * 1.5, 4e-3, "z", 16), [x, 0, 2e-3]);
  });
}
function caster(shop, wheel, metal, at, r = 0.05, brake = false) {
  const [x, y, z] = at;
  shop.add(metal, rbox(shop, 0.07, 6e-3, 0.07, 2e-3), [x, y - 3e-3, z]);
  shop.add(metal, cyl(shop, 0.012, 0.014, "y", 16), [x, y - 0.013, z]);
  const cy = r;
  for (const s of [-1, 1]) shop.add(metal, rbox(shop, 4e-3, y - 0.02 - cy + 0.012, r * 1.1, 15e-4), [x + s * 0.022, (y - 0.02 + cy - 0.012) / 2 + 6e-3, z - r * 0.25]);
  shop.add(metal, rbox(shop, 0.048, 6e-3, r * 1.1, 2e-3), [x, y - 0.022, z - r * 0.25]);
  const tread = lathe(shop, [
    [r * 0.55, -0.016],
    [r * 0.92, -0.016],
    [r, -0.01],
    [r, 0.01],
    [r * 0.92, 0.016],
    [r * 0.55, 0.016]
  ], 32);
  tread.rotateZ(Math.PI / 2);
  shop.add(wheel, tread, [x, cy, z - r * 0.4]);
  shop.add(metal, cyl(shop, r * 0.56, 0.03, "x", 20), [x, cy, z - r * 0.4]);
  shop.add(metal, cyl(shop, 6e-3, 0.05, "x", 10), [x, cy, z - r * 0.4]);
  if (brake && shop.fine(1)) shop.add(wheel, rbox(shop, 0.03, 6e-3, 0.03, 2e-3), [x, cy + r + 4e-3, z + r * 0.45], [-0.35, 0, 0]);
}
function bulletFoot(shop, mat, at, r = 0.02, h = 0.1) {
  shop.at(at, [0, 0, 0], () => {
    shop.add(mat, lathe(shop, [
      [0, 0],
      [r * 0.9, 0],
      [r, 6e-3],
      [r * 0.95, h * 0.35],
      [r * 0.72, h * 0.8],
      [r * 0.72, h],
      [0, h]
    ], 24));
  });
}
function roundLeg(shop, mat, x, z, y0, y1, r = 0.0205) {
  shop.add(mat, cyl(shop, r, y1 - y0 - 0.07, "y", 20), [x, (y0 + 0.07 + y1) / 2, z]);
  bulletFoot(shop, mat, [x, y0, z], r * 1.05, 0.075);
}

// frankensim:index
var registry = /* @__PURE__ */ new Map();
var fallbacks = [];
function register(builders) {
  for (const [id, b] of Object.entries(builders)) registry.set(id, b);
}
function buildFixture(id, e, detail, shadows = true) {
  const made2 = ahead.get(pieceKey(id, e, detail, shadows))?.pop();
  return made2 ? { ...made2, ext: e } : buildNow(id, e, detail, shadows);
}
var ahead = /* @__PURE__ */ new Map();
var pieceKey = (id, e, detail, shadows) => `${id}|${e.w}|${e.d}|${e.h}|${detail}|${shadows}`;
function buildNow(id, e, detail, shadows) {
  const b = registry.get(id) ?? fallbacks.find(([re]) => re.test(id))?.[1] ?? plainCase;
  const shop = new Shop(detail, id);
  const after = b(shop, e);
  const built = shop.build(shadows);
  built.group.name = id;
  const hooks = after ? after(built) : {};
  return { ...built, id, ext: e, hooks };
}
var plainCase = (s, e) => {
  s.add(palette().ssDull, new THREE4.BoxGeometry(e.w, e.h, e.d), [e.w / 2, e.h / 2, -e.d / 2]);
};

// frankensim:hotline
var TAU = Math.PI * 2;
var smooth = (a, b, x) => {
  const t = Math.max(0, Math.min(1, (x - a) / (b - a)));
  return t * t * (3 - 2 * t);
};
function starOutline(r, lobes, depth, n) {
  const p = [];
  const nrm = [];
  for (let i = 0; i < n; i++) {
    const a = i / n * Math.PI * 2;
    const rr = r + depth * Math.cos(lobes * a);
    const dr = -depth * lobes * Math.sin(lobes * a);
    const [x, y] = [rr * Math.cos(a), rr * Math.sin(a)];
    const [tx, ty] = [dr * Math.cos(a) - rr * Math.sin(a), dr * Math.sin(a) + rr * Math.cos(a)];
    const l = Math.hypot(tx, ty);
    p.push([x, y]);
    nrm.push([ty / l, -tx / l]);
  }
  return { p, nrm };
}
var made = /* @__PURE__ */ new Map();
function once(key, make) {
  let g = made.get(key);
  if (!g) made.set(key, g = make());
  return new THREE5.BufferGeometry().copy(g);
}
function slab(s, shape, len, bevel = 0, curve = 12) {
  const b = s.fine(1) ? bevel : 0;
  const g = new THREE5.ExtrudeGeometry(shape, {
    depth: Math.max(1e-5, len - 2 * b),
    bevelEnabled: b > 0,
    bevelThickness: b,
    bevelSize: b,
    bevelOffset: -b,
    bevelSegments: s.detail === 2 ? 2 : 1,
    curveSegments: s.seg(curve, 3)
  });
  if (b > 0) g.translate(0, 0, b);
  return g;
}
function starBurner(s, x, y, z, burner, r = 0.052) {
  const p = palette();
  const lobes = 6;
  const depth = r * 0.2;
  const n = s.detail === 2 ? 120 : s.detail === 1 ? 48 : 24;
  const { p: outline2, nrm } = starOutline(r, lobes, depth, n);
  const v2 = (pts) => pts.map(([a, b]) => new THREE5.Vector2(a, b));
  const ease = s.fine(2) ? 12e-4 : 0;
  const wall = once(`burner-wall|${s.detail}|${r}`, () => {
    const shape = new THREE5.Shape(v2(outline2));
    shape.holes.push(new THREE5.Path(v2(starOutline(r - 65e-4, lobes, depth * 0.9, n).p.reverse())));
    return slab(s, shape, 0.014, ease, 12).rotateX(-Math.PI / 2);
  });
  s.add(p.castIron, wall, [x, y - 8e-3, z]);
  const lid = once(
    `burner-lid|${s.detail}|${r}`,
    () => slab(s, new THREE5.Shape(v2(starOutline(r - 12e-4, lobes, depth * 0.97, n).p)), 34e-4, s.fine(2) ? 11e-4 : 0).rotateX(-Math.PI / 2)
  );
  s.add(p.castIron, lid, [x, y + 55e-4, z]);
  s.add(p.castIron, lathe(s, [
    [0.019, 85e-4],
    [0.017, 0.0105],
    [0.012, 0.0118],
    [0, 0.012]
  ], 28), [x, y, z]);
  s.add(p.castIron, lathe(s, [
    [0.0165, -0.072],
    [0.0172, -0.05],
    [0.019, -0.034],
    [r * 0.56, -0.02],
    [r * 0.74, -0.012],
    [r * 0.8, -75e-4]
  ], 32), [x, y, z]);
  const nPorts = s.fine(1) ? 36 : 24;
  const ports = [];
  for (let i = 0; i < nPorts; i++) {
    const k = Math.floor((i + 0.5) / nPorts * outline2.length);
    const [px, pz] = outline2[k];
    const [nx, nz] = nrm[k];
    ports.push({ at: [x + px, y - 1e-3, z - pz], dir: [nx * 0.85, 0.52, -nz * 0.85], burner });
    if (s.fine(2)) s.add(p.enamel, cyl(s, 8e-4, 5e-4, "x", 8), [x + px + nx * 15e-5, y - 1e-3, z - pz - nz * 15e-5], [0, Math.atan2(nz, nx), 0]);
  }
  return ports;
}
function planLoop(cx, cz, w, d, r, y, arc3) {
  const out = [];
  const c = [
    [cx + w / 2 - r, cz + d / 2 - r],
    [cx - w / 2 + r, cz + d / 2 - r],
    [cx - w / 2 + r, cz - d / 2 + r],
    [cx + w / 2 - r, cz - d / 2 + r]
  ];
  for (let k = 0; k < 4; k++)
    for (let i = 0; i <= arc3; i++) {
      const a = (k + i / arc3) * Math.PI / 2;
      out.push([c[k][0] + r * Math.cos(a), y, c[k][1] + r * Math.sin(a)]);
    }
  return out;
}
function castGrate(s, x, z, w, d, top, bzs, h = 0.034) {
  const p = palette();
  const bw = 0.0128;
  const fh = 0.024;
  const arc3 = s.fine(2) ? 6 : s.fine(1) ? 3 : 2;
  const sec = castSection(bw, fh, 32e-4, 1.22, arc3);
  s.add(p.castIron, sweep(planLoop(x, z, w - bw, d - bw, 0.014, top, s.fine(2) ? 5 : s.fine(1) ? 2 : 1), sec, { closed: true }));
  const xl = x - w / 2 + bw / 2;
  const xr = x + w / 2 - bw / 2;
  const zFront = z + d / 2 - bw / 2;
  const zBack = z - d / 2 + bw / 2;
  const order = [...bzs].sort((a, b) => b - a);
  const cuts = [];
  for (let i = 1; i < order.length; i++) {
    const zc = (order[i - 1] + order[i]) / 2;
    cuts.push(zc);
    s.add(p.castIron, sweep([[xl, top, zc], [xr, top, zc]], sec));
  }
  const st = s.fine(2) ? [[0, 1.22, 1], [0.3, 1.08, 0.86], [0.6, 0.92, 0.66], [0.82, 0.8, 0.52], [0.93, 0.72, 0.47], [0.985, 0.48, 0.42], [1, 0.16, 0.36]] : s.fine(1) ? [[0, 1.2, 1], [0.6, 0.9, 0.62], [0.93, 0.72, 0.46], [1, 0.3, 0.38]] : [[0, 1.15, 1], [1, 0.6, 0.45]];
  const rest = 0.056;
  for (const [bi, bz] of order.entries()) {
    const zHi = bi === 0 ? zFront : cuts[bi - 1];
    const zLo = bi === order.length - 1 ? zBack : cuts[bi];
    for (let k = 0; k < 8; k++) {
      const a = k / 8 * TAU + Math.PI / 4;
      const [c, sn] = [Math.cos(a), Math.sin(a)];
      const tx = c > 1e-6 ? (xr - x) / c : c < -1e-6 ? (xl - x) / c : Infinity;
      const tz = sn > 1e-6 ? (zHi - bz) / sn : sn < -1e-6 ? (zLo - bz) / sn : Infinity;
      const reach = Math.min(tx, tz);
      if (reach <= rest + 0.01) continue;
      const root = [x + c * reach, top, bz + sn * reach];
      const path = st.map(([t]) => [root[0] + (x + c * rest - root[0]) * t, top, root[2] + (bz + sn * rest - root[2]) * t]);
      s.add(p.castIron, sweep(path, sec, { scale: (i) => [st[i][1], st[i][2]] }));
    }
  }
  const footH = h - fh + 3e-3;
  const feet = [];
  for (const fz of [zFront - 4e-3, ...cuts, zBack + 4e-3]) for (const fx of [xl + 4e-3, xr - 4e-3]) feet.push([fx, fz]);
  for (const [fx, fz] of feet) s.add(p.castIron, cyl(s, 72e-4, footH, "y", 14, 98e-4), [fx, top - h + footH / 2, fz]);
}
function rangeKnob(j, r) {
  const p = palette();
  const prof = [
    [0, 4e-3],
    [r * 0.93, 4e-3],
    [r, 56e-4],
    [r * 0.985, 82e-4],
    [r * 0.86, 0.0102],
    [r * 0.8, 0.0118],
    [r * 0.79, 0.019],
    [r * 0.78, 0.0255],
    [r * 0.74, 0.0284],
    [r * 0.52, 0.0296],
    [0, 0.03]
  ];
  const g = once(`knob|${j.detail}|${r}`, () => {
    let g2 = lathe(j, prof, j.fine(2) ? 144 : 48);
    g2.rotateX(Math.PI / 2);
    if (j.fine(1)) {
      g2.deleteAttribute("uv");
      g2.deleteAttribute("normal");
      g2 = mergeVertices(g2, 1e-7);
      const P2 = g2.attributes.position;
      for (let i = 0; i < P2.count; i++) {
        const [vx, vy, vz] = [P2.getX(i), P2.getY(i), P2.getZ(i)];
        const rr = Math.hypot(vx, vy);
        const band = smooth(0.0118, 0.0136, vz) * (1 - smooth(0.0246, 0.0268, vz));
        if (band <= 0 || rr < 1e-6) continue;
        const f = Math.pow(0.5 + 0.5 * Math.cos(18 * Math.atan2(vy, vx)), 2.2);
        const k = 1 - 17e-4 * band * f / rr;
        P2.setXY(i, vx * k, vy * k);
      }
      g2.computeVertexNormals();
    }
    return g2;
  });
  j.add(p.bakelite, g);
  j.add(p.bakelite, rbox(j, 44e-4, r * 0.68, 32e-4, 12e-4), [0, r * 0.36, 0.0302]);
  if (j.fine(2)) j.add(p.ssBright, rbox(j, 14e-4, r * 0.5, 1e-3, 4e-4), [0, r * 0.42, 0.0316]);
}
var dialCache = /* @__PURE__ */ new Map();
function dialMaterial(kind) {
  const hit = dialCache.get(kind);
  if (hit) return hit;
  const S = 512;
  const c = document.createElement("canvas");
  c.width = c.height = S;
  const x = c.getContext("2d");
  const R = S / 2;
  const g = x.createLinearGradient(0, 0, 0, S);
  g.addColorStop(0, "#d4d7db");
  g.addColorStop(0.5, "#c3c7cc");
  g.addColorStop(1, "#d0d3d7");
  x.fillStyle = g;
  x.fillRect(0, 0, S, S);
  let seed = 911;
  const rnd = () => (seed = seed * 16807 % 2147483647) / 2147483647;
  for (let i = 0; i < 900; i++) {
    const v = 175 + Math.floor(rnd() * 70);
    x.fillStyle = `rgba(${v},${v},${v + 4},0.18)`;
    x.fillRect(rnd() * S, rnd() * S, 30 + rnd() * 200, 1);
  }
  x.strokeStyle = "rgba(40,42,46,0.55)";
  x.lineWidth = 4;
  x.beginPath();
  x.arc(R, R, R - 5, 0, TAU);
  x.stroke();
  const at = (phi, rad) => [R - rad * Math.sin(phi), R - rad * Math.cos(phi)];
  x.fillStyle = "#16181b";
  x.textAlign = "center";
  x.textBaseline = "middle";
  const label = (t2, phi, rad, size) => {
    x.font = `700 ${size}px "Helvetica Neue", Helvetica, Arial, sans-serif`;
    const [px, py] = at(phi, rad);
    x.fillText(t2, px, py);
  };
  if (kind === "burner") {
    label("OFF", 0, R * 0.83, 46);
    x.beginPath();
    const steps = 48;
    for (let i = 0; i <= steps; i++) {
      const phi = Math.PI / 2 + i / steps * (Math.PI / 2);
      const [px, py] = at(phi, R * 0.8 + (1 - i / steps) * 22);
      i ? x.lineTo(px, py) : x.moveTo(px, py);
    }
    for (let i = steps; i >= 0; i--) {
      const phi = Math.PI / 2 + i / steps * (Math.PI / 2);
      const [px, py] = at(phi, R * 0.8 - (1 - i / steps) * 18);
      x.lineTo(px, py);
    }
    x.closePath();
    x.fill();
    label("HI", Math.PI / 2 - 0.32, R * 0.8, 40);
    label("LO", Math.PI + 0.3, R * 0.8, 40);
    const [t0x, t0y] = at(0, R * 0.69);
    const [t1x, t1y] = at(0, R * 0.74);
    x.lineWidth = 6;
    x.strokeStyle = "#16181b";
    x.beginPath();
    x.moveTo(t0x, t0y);
    x.lineTo(t1x, t1y);
    x.stroke();
  } else {
    label("OFF", 0, R * 0.84, 40);
    const temps = [150, 200, 250, 300, 350, 400, 450, 500];
    temps.forEach((t2, i) => {
      const phi = 0.62 + i / (temps.length - 1) * (TAU - 1.24);
      label(String(t2), phi, R * 0.83, 34);
      const [a0x, a0y] = at(phi, R * 0.68);
      const [a1x, a1y] = at(phi, R * 0.72);
      x.lineWidth = 5;
      x.strokeStyle = "#16181b";
      x.beginPath();
      x.moveTo(a0x, a0y);
      x.lineTo(a1x, a1y);
      x.stroke();
    });
    label("\xB0F", Math.PI, R * 0.6, 30);
  }
  const t = new THREE5.CanvasTexture(c);
  t.colorSpace = THREE5.SRGBColorSpace;
  t.anisotropy = MAX_ANISOTROPY;
  const m = new THREE5.MeshStandardMaterial({ color: 16777215, map: t, metalness: 0.55, roughness: 0.34 });
  m.userData.uv = "own";
  dialCache.set(kind, m);
  return m;
}
function valveAngle(flow) {
  return flow <= 0.01 ? 0 : Math.PI / 2 + (1 - flow) * (Math.PI / 2);
}
function openRange(L2) {
  return (s, e) => {
    const p = palette();
    const { w, d, h } = e;
    const t = 12e-4;
    const legH = 0.152;
    const zf = -0.056;
    const zp = zf + 0.022;
    const deck = 0.88;
    const top = 0.914;
    const back = -d;
    const riserD = 0.095;
    const riserFront = back + riserD;
    const doorY0 = legH + 0.064;
    const doorY1 = 0.735;
    const panelY0 = 0.742;
    const kickTop = doorY0 - 4e-3;
    const railW = 0.064;
    const ledgeBack = -0.095;
    const cw = 0.67;
    const ch = 0.37;
    const cx = w / 2;
    const cy0 = doorY0 + 0.095;
    const czB = -0.73;
    const cz0 = zf - t;
    const ovenR = 0.024;
    for (const lx of [0.055, w - 0.055])
      for (const lz of [zf - 0.06, back + 0.06]) {
        s.add(p.ssDull, rbox(s, 0.064, 5e-3, 0.064, 15e-4), [lx, legH - 25e-4, lz]);
        if (s.fine(2)) for (const [bx2, bz] of [[-1, -1], [1, -1], [-1, 1], [1, 1]]) s.add(p.ssBright, cyl(s, 42e-4, 32e-4, "y", 6), [lx + bx2 * 0.024, legH - 66e-4, lz + bz * 0.024]);
        s.add(p.ss, lathe(s, [
          [0, 0.046],
          [0.0185, 0.046],
          [0.019, 0.05],
          [0.019, legH - 0.018],
          [0.021, legH - 0.012],
          [0.024, legH - 55e-4],
          [0.024, legH - 5e-3]
        ], 28), [lx, 0, lz]);
        s.add(p.chrome, cyl(s, 75e-4, 0.022, "y", 12), [lx, 0.036, lz]);
        if (s.fine(1)) s.add(p.ssBright, cyl(s, 0.012, 7e-3, "y", 6), [lx, 0.0275, lz]);
        s.add(p.ssBright, lathe(s, [
          [0, 0],
          [0.0235, 0],
          [0.025, 3e-3],
          [0.0235, 8e-3],
          [0.017, 0.017],
          [0.0105, 0.024],
          [0, 0.0245]
        ], 28), [lx, 0, lz]);
      }
    const sideTop = deck - 0.03;
    for (const sx of [t / 2, w - t / 2]) s.add(p.ss, rbox(s, t, sideTop - legH, zf - t - back, 5e-4), [sx, (legH + sideTop) / 2, (zf - t + back) / 2]);
    s.add(p.ssDull, rbox(s, w - 2 * t, h - t - legH, t, 5e-4), [w / 2, (legH + h - t) / 2, back + t / 2]);
    s.add(p.ssDull, rbox(s, w - 2 * t, t, zf - 6e-3 - t - back - t, 5e-4), [w / 2, legH + t / 2, (zf - 6e-3 - t + back + t) / 2]);
    if (s.fine(1)) {
      const gx = w - 0.11;
      const gy = 0.3;
      s.add(p.castIron, lathe(s, [
        [0.0134, 0],
        [0.024, 0],
        [0.024, 3e-3],
        [0.0175, 8e-3],
        [0.0134, 8e-3]
      ], 20).rotateX(-Math.PI / 2), [gx, gy, back]);
      s.add(p.castIron, cyl(s, 0.0134, 0.032, "z", 20), [gx, gy, back - 0.016]);
      s.add(p.castIron, lathe(s, [
        [0.0148, 0],
        [0.0168, 15e-4],
        [0.0168, 0.011],
        [0.0158, 0.0125],
        [0, 0.013]
      ], 6).rotateX(-Math.PI / 2), [gx, gy, back - 0.03]);
    }
    {
      const kw = w - 2 * t;
      const kh = kickTop - legH;
      const kick = new THREE5.Shape();
      rectPath(kick, kw, kh, 0, 0, 0);
      if (s.fine(1)) {
        const n = 13;
        for (let i = 0; i < n; i++) kick.holes.push(rectPath(new THREE5.Path(), 0.038, 9e-3, 45e-4, -kw / 2 + 0.09 + (kw - 0.18) * i / (n - 1), 4e-3, true));
        s.add(p.enamel, rbox(s, kw - 0.12, kh - 0.02, 4e-3), [w / 2, legH + kh / 2 + 4e-3, zf - 6e-3 - t - 0.025]);
      }
      s.add(p.ss, plate(s, kick, t, 0, 4), [w / 2, legH + kh / 2, zf - 6e-3 - t]);
    }
    const hingeX = cw / 2 + 0.018;
    {
      const fh = panelY0 - kickTop;
      const frame = new THREE5.Shape();
      rectPath(frame, w, fh, 0, 0, 0);
      const oy = cy0 + ch / 2 - (kickTop + fh / 2);
      frame.holes.push(rectPath(new THREE5.Path(), cw, ch, ovenR, 0, oy, true));
      if (s.fine(1)) for (const sx of [-1, 1]) frame.holes.push(rectPath(new THREE5.Path(), 6e-3, 0.026, 2e-3, sx * hingeX, doorY0 + 0.016 - (kickTop + fh / 2), true));
      s.add(p.ss, plate(s, frame, t), [w / 2, kickTop + fh / 2, zf - t]);
      if (s.fine(1)) for (const sx of [-1, 1]) s.add(p.enamel, rbox(s, 0.02, 0.04, 4e-3), [cx + sx * hingeX, doorY0 + 0.016, zf - 0.03]);
    }
    const dw = w - 0.05;
    const dh = doorY1 - doorY0;
    const door = s.joint("oven_door", [w / 2, doorY0, zf]);
    door.add(p.ss, rbox(door, dw, dh, 0.0205, 35e-4), [0, dh / 2, 15e-4 + 0.01025]);
    const hl = 0.32;
    const hy = 0.704 - doorY0;
    door.add(p.ssBright, wire(door, [[-hl, hy, 0.022], [-hl, hy, 0.046], [hl, hy, 0.046], [hl, hy, 0.022]], 0.0105, 0.017, 16));
    for (const sx of [-1, 1]) {
      door.add(p.ssBright, lathe(door, [
        [0, 0],
        [0.0175, 0],
        [0.0175, 12e-4],
        [0.0145, 42e-4],
        [0.0118, 62e-4],
        [0, 64e-4]
      ], 28).rotateX(Math.PI / 2), [sx * hl, hy, 0.022]);
    }
    if (door.fine(1)) {
      door.add(p.ovenEnamel, plate(door, roundRect(dw - 0.014, dh - 0.014, 8e-3), t), [0, dh / 2, 2e-4]);
      const bev = 7e-3;
      const pw = cw - 0.01 - 2 * bev;
      const ph = ch - 0.01 - 2 * bev;
      const py = cy0 + ch / 2 - doorY0;
      door.add(p.ovenEnamel, plate(door, roundRect(pw, ph, 0.022), 0.02, bev), [0, py, -0.0198]);
      if (door.fine(2)) {
        for (let i = 0; i < 9; i++) door.add(p.enamel, plate(door, roundRect(0.048, 65e-4, 3e-3), 8e-4), [-0.24 + i * 0.06, py + ph / 2 - 0.035, -0.0201 - 8e-4]);
        for (let i = 0; i < 4; i++) door.add(p.ssBright, cyl(door, 4e-3, 12e-4, "z", 10), [(i < 2 ? -1 : 1) * (pw / 2 - 0.012), py + (i % 2 ? 1 : -1) * (ph / 2 - 0.012), -0.0202]);
      }
      for (const sx of [-1, 1]) door.add(p.ss, rbox(door, 3e-3, 0.11, 0.014, 8e-4), [sx * hingeX, -5e-3, -0.014]);
    }
    if (s.fine(1)) {
      const tl = 12e-4;
      const R = ovenR;
      const cd = cz0 - czB;
      const ring = roundRect(cw + 2 * tl, ch + 2 * tl, R + tl);
      ring.holes.push(rectPath(new THREE5.Path(), cw, ch, R, 0, 0, true));
      s.add(p.ovenEnamel, new THREE5.ExtrudeGeometry(ring, { depth: cd, bevelEnabled: false, curveSegments: s.seg(8, 3) }), [cx, cy0 + ch / 2, czB]);
      s.add(p.ovenEnamel, plate(s, roundRect(cw + 2 * tl, ch + 2 * tl, R + tl), tl), [cx, cy0 + ch / 2, czB - tl]);
      s.add(p.enamel, plate(s, roundRect(0.24, 0.018, 9e-3), 8e-4), [cx, cy0 + ch - 0.04, czB]);
      if (s.fine(2))
        for (const sx of [-1, 1])
          for (let i = 0; i < 6; i++) s.add(p.enamel, plate(s, roundRect(0.012, 0.07, 6e-3), 8e-4).rotateX(-Math.PI / 2), [cx + sx * (cw / 2 - 0.035), cy0, czB + 0.07 + i * 0.1]);
      const levels = [0.19, 0.4, 0.61, 0.82].map((f) => cy0 + ch * f);
      const zA = cz0 - 0.045;
      const zB = czB + 0.045;
      const lx = cw / 2 - 0.012;
      for (const sx of [-1, 1]) {
        const xw = cx + sx * (cw / 2);
        const xr = cx + sx * lx;
        for (const zz of [zA, zB]) {
          s.add(p.chrome, wire(s, [[xw, cy0 + 0.03, zz], [xr, cy0 + 0.04, zz], [xr, cy0 + ch - 0.04, zz], [xw, cy0 + ch - 0.03, zz]], 26e-4, 8e-3, 8));
        }
        for (const y of levels) {
          s.add(p.chrome, wire(s, [[xr, y, zA + 4e-3], [xr - sx * 4e-3, y, zA - 0.01], [xr - sx * 4e-3, y, zB + 0.01], [xr, y, zB - 4e-3]], 24e-4, 0.01, 8));
        }
      }
      const rw = 2 * lx - 8e-3;
      const rd = zA - zB + 4e-3;
      for (const y0 of [levels[1], levels[2]]) {
        const y = y0 + 24e-4 + 32e-4;
        const zc = (zA + zB) / 2;
        const loop = planLoop(cx, zc, rw, rd, 0.016, y, s.fine(2) ? 4 : 2);
        s.add(p.chrome, sweep(loop, circleSection(32e-4, s.fine(2) ? 8 : 5), { closed: true, caps: false }));
        const n = s.fine(2) ? 26 : 13;
        for (let i = 1; i < n; i++) s.add(p.chrome, cyl(s, 21e-4, rd - 6e-3, "z", s.fine(2) ? 8 : 5), [cx - rw / 2 + rw * i / n, y + 4e-4, zc]);
        for (const f of [0.3, 0.7]) s.add(p.chrome, cyl(s, 26e-4, rw - 0.026, "x", 8), [cx, y - 43e-4, zc - rd / 2 + rd * f]);
        s.add(p.chrome, wire(s, [[cx - rw / 2 + 0.03, y, zc - rd / 2], [cx - rw / 2 + 0.03, y + 0.03, zc - rd / 2], [cx + rw / 2 - 0.03, y + 0.03, zc - rd / 2], [cx + rw / 2 - 0.03, y, zc - rd / 2]], 26e-4, 8e-3, 8));
      }
      if (s.fine(2)) {
        s.add(p.copper, cyl(s, 42e-4, 0.16, "z", 14), [cx - cw / 2 + 8e-3, cy0 + ch - 0.05, czB + 0.2]);
        s.add(p.copper, wire(s, [[cx - cw / 2 + 8e-3, cy0 + ch - 0.05, czB + 0.12], [cx - cw / 2 + 6e-3, cy0 + ch - 0.05, czB + 0.06], [cx - cw / 2 + 2e-3, cy0 + ch - 0.03, czB + 0.02], [cx - cw / 2, cy0 + ch - 0.03, czB]], 12e-4, 0.01, 6));
        for (const zz of [czB + 0.15, czB + 0.25]) s.add(p.ssDull, rbox(s, 3e-3, 0.014, 8e-3, 8e-4), [cx - cw / 2 + 15e-4, cy0 + ch - 0.05, zz]);
      }
    }
    {
      const qp = -zp;
      const qb = -ledgeBack;
      const rn = 0.011;
      const prof = new THREE5.Shape();
      prof.moveTo(qp, panelY0);
      prof.lineTo(qp, deck - rn);
      prof.absarc(qp + rn, deck - rn, rn, Math.PI, Math.PI / 2, true);
      prof.lineTo(qb, deck);
      prof.lineTo(qb, sideTop);
      prof.lineTo(-zf + 3e-3, sideTop);
      prof.lineTo(-zf + 3e-3, panelY0);
      prof.lineTo(qp, panelY0);
      const g = slab(s, prof, w - 2 * t, 8e-4, 10);
      g.rotateY(Math.PI / 2);
      s.add(p.ss, g, [t, 0, 0]);
      for (const ex of [-5e-4, w - t]) {
        const cap = slab(s, prof, t + 5e-4, 4e-4, 10);
        cap.rotateY(Math.PI / 2);
        s.add(p.ss, cap, [ex, 0, 0]);
      }
      if (s.fine(2)) for (const sx of [0.022, w - 0.022]) for (const sy of [panelY0 + 0.016, deck - 0.03]) screw(s, p.ssBright, [sx, sy, zp], 26e-4);
    }
    const knobY = (panelY0 + deck - 0.012) / 2;
    const valves = L2.xs.length * L2.zs.length;
    const slots = [3, 0, 4, 1, 5, 2, 6];
    const knobJoints = [];
    for (const [pos, id] of slots.entries()) {
      const kx = 0.07 + (w - 0.14) * pos / (slots.length - 1);
      const oven = id === valves;
      const kr = oven ? 0.0265 : 0.0245;
      const j = s.joint(`knob_${id}`, [kx, knobY, zp]);
      rangeKnob(j, kr);
      knobJoints[id] = `knob_${id}`;
      if (s.fine(2)) {
        const dial2 = new THREE5.CircleGeometry(oven ? 0.044 : 0.04, s.seg(64, 16));
        s.add(dialMaterial(oven ? "oven" : "burner"), dial2, [kx, knobY, zp + 4e-4]);
      } else if (s.fine(1)) s.add(p.ssBright, cyl(s, oven ? 0.044 : 0.04, 8e-4, "z", 32), [kx, knobY, zp + 4e-4]);
      if (s.fine(1)) {
        s.add(p.ssBright, lathe(s, [
          [42e-4, 0],
          [95e-4, 0],
          [95e-4, 8e-4],
          [78e-4, 24e-4],
          [42e-4, 26e-4]
        ], 28).rotateX(Math.PI / 2), [kx, knobY, zp + 6e-4]);
        s.add(p.chrome, cyl(s, 31e-4, 9e-3, "z", 12), [kx, knobY, zp + 45e-4]);
      }
    }
    for (const sx of [-6e-4, w - railW]) s.add(p.ss, rbox(s, railW + 6e-4, deck - sideTop, ledgeBack - riserFront - t, 15e-4), [sx + (railW + 6e-4) / 2, (deck + sideTop) / 2, (ledgeBack + riserFront + t) / 2]);
    s.add(p.ss, rbox(s, w - 2 * railW, 0.02, -0.7 - riserFront - t, 15e-4), [w / 2, deck - 0.01, (-0.7 + riserFront + t) / 2]);
    const pitch = (v) => v.length > 1 ? Math.min(...v.slice(1).map((x, i) => x - v[i])) : 0.3;
    const gw = pitch(L2.xs) - 4e-3;
    for (let i = 1; i < L2.xs.length; i++) s.add(p.ssHeat, rbox(s, 0.03, 0.018, ledgeBack + 0.7, 2e-3), [(L2.xs[i - 1] + L2.xs[i]) / 2, deck - 9e-3, (ledgeBack - 0.7) / 2]);
    {
      const tz0 = ledgeBack - 6e-3;
      const tz1 = riserFront + t + 6e-3;
      const tw = w - 2 * t - 0.012;
      const ty = 0.752;
      s.add(p.ssHeat, rbox(s, tw, 16e-4, tz0 - tz1, 6e-4), [w / 2, ty, (tz0 + tz1) / 2]);
      if (s.fine(1)) {
        for (const zz of [tz0, tz1]) s.add(p.ssHeat, rbox(s, tw, 0.024, 16e-4, 6e-4), [w / 2, ty + 0.012, zz]);
        for (const xx of [w / 2 - tw / 2, w / 2 + tw / 2]) s.add(p.ssHeat, rbox(s, 16e-4, 0.0232, tz0 - tz1 - 4e-4, 6e-4), [xx, ty + 0.0116, (tz0 + tz1) / 2]);
        s.add(p.ssHeat, cyl(s, 3e-3, tw - 12e-4, "x", 10), [w / 2, ty + 0.024, tz0]);
      }
    }
    const ports = [];
    const burnerY = deck + 8e-3;
    const pz = -(L2.zs[0] + L2.zs[L2.zs.length - 1]) / 2;
    const gd = -0.07 - -0.725;
    const gz = (-0.07 + -0.725) / 2;
    let burner = 0;
    for (const bz of L2.zs)
      for (const bx2 of L2.xs) {
        ports.push(...starBurner(s, bx2, burnerY, -bz, burner++));
        if (s.fine(1)) {
          const off = bz < 0.4 ? -0.036 : 0.036;
          const vy = burnerY - 0.082;
          const path = [[bx2 + off, vy, -0.075], [bx2 + off, vy, -bz + (bz < 0.4 ? 0.07 : 0.08)], [bx2, vy, -bz]];
          s.add(p.castIron, wire(s, path, 0.0145, 0.05, s.fine(2) ? 14 : 8));
          s.add(p.castIron, cyl(s, 0.0168, 0.02, "y", 16), [bx2, vy + 8e-3, -bz]);
          if (s.fine(2)) {
            s.add(p.castIron, cyl(s, 0.019, 0.028, "z", 18, 0.0165), [bx2 + off, vy, -0.087]);
            s.add(p.brass, cyl(s, 62e-4, 0.016, "z", 6), [bx2 + off, vy, -0.068]);
          }
        }
      }
    for (const bx2 of L2.xs) {
      castGrate(s, bx2, gz, gw, gd, top, L2.zs.map((z) => -z));
      if (s.fine(1)) {
        s.add(p.ssDull, cyl(s, 42e-4, 0.016, "y", 12), [bx2, deck - 55e-4, pz]);
        s.add(p.ssHeat, lathe(s, [
          [45e-4, 0],
          [9e-3, 2e-3],
          [95e-4, 9e-3],
          [85e-4, 95e-4],
          [85e-4, 25e-4],
          [45e-4, 1e-3]
        ], 16), [bx2, deck - 4e-3, pz]);
        s.add(p.ssDull, wire(s, [[bx2, deck - 0.013, pz], [bx2, deck - 0.05, pz], [bx2 - 0.065, deck - 0.075, pz + 0.04], [bx2 - 0.065, deck - 0.085, -0.075]], 16e-4, 0.012, 6));
        for (const bz of L2.zs) {
          const z1 = -bz + (bz < 0.4 ? -0.062 : 0.062);
          const z0 = pz + (bz < 0.4 ? 0.012 : -0.012);
          const y0 = deck - 4e-3;
          const y1 = burnerY - 6e-3;
          const len = Math.hypot(z1 - z0, y1 - y0);
          const pitchA = Math.atan2(y1 - y0, Math.abs(z1 - z0)) * (z1 > z0 ? -1 : 1);
          s.at([bx2, (y0 + y1) / 2, (z0 + z1) / 2], [pitchA, 0, 0], () => {
            s.add(p.ssHeat, rbox(s, 0.014, 12e-4, len - 6e-4, s.fine(2) ? 4e-4 : 0), [0, -5e-3, 0]);
            for (const sx of [-1, 1]) s.add(p.ssHeat, rbox(s, 12e-4, 0.01, len, s.fine(2) ? 4e-4 : 0), [sx * 66e-4, 0, 0]);
          });
        }
      }
      ports.push(...ringPorts(valves, [bx2, deck + 6e-3, pz], 35e-4, 3, 1.25));
    }
    const shelfD = 0.27;
    const shelfLip = 0.038;
    for (const sx of [t / 2, w - t / 2]) s.add(p.ss, rbox(s, t, h - shelfLip - sideTop, riserD + t, 5e-4), [sx, (sideTop + h - shelfLip) / 2, back + (riserD + t) / 2]);
    {
      const rw = w - 2 * t;
      const y0 = 0.752;
      const rh = h - t - y0;
      const riser = new THREE5.Shape();
      rectPath(riser, rw, rh, 0, 0, 0);
      const fy = deck + 0.022 - (y0 + rh / 2);
      if (s.fine(1))
        for (let row = 0; row < 3; row++)
          for (let i = 0; i < 6; i++) riser.holes.push(rectPath(new THREE5.Path(), 0.118, 0.011, 55e-4, -rw / 2 + 0.085 + i * ((rw - 0.17) / 5), fy + row * 0.022, true));
      s.add(p.ss, plate(s, riser, t, 0, 4), [w / 2, y0 + rh / 2, riserFront]);
      s.add(p.enamel, rbox(s, rw - 0.04, 0.09, 4e-3), [w / 2, deck + 0.044, riserFront - 0.03]);
    }
    {
      const prof = new THREE5.Shape();
      prof.moveTo(0, h);
      prof.lineTo(shelfD, h);
      prof.lineTo(shelfD, h - shelfLip);
      prof.lineTo(shelfD - 0.012, h - shelfLip);
      prof.lineTo(shelfD - 0.012, h - shelfLip + t);
      prof.lineTo(shelfD - t, h - shelfLip + t);
      prof.lineTo(shelfD - t, h - t);
      prof.lineTo(0, h - t);
      prof.lineTo(0, h);
      const g = slab(s, prof, w - 2 * t, 0, 4);
      g.rotateY(-Math.PI / 2);
      s.add(p.ss, g, [w - t, 0, back]);
      const end = new THREE5.Shape();
      rectPath(end, shelfD, shelfLip, 2e-3, shelfD / 2, h - shelfLip / 2);
      for (const ex of [0, w - t]) {
        const eg = slab(s, end, t, 4e-4, 4);
        eg.rotateY(-Math.PI / 2);
        s.add(p.ss, eg, [ex + t, 0, back]);
      }
      for (const sx of [0.03, w - 0.03]) {
        const tri = new THREE5.Shape([new THREE5.Vector2(0, 0), new THREE5.Vector2(shelfD - riserD - 0.012, 0), new THREE5.Vector2(0, -0.12)]);
        const gg = plate(s, tri, t);
        gg.rotateY(-Math.PI / 2);
        s.add(p.ss, gg, [sx + t / 2, h - t, riserFront + t]);
      }
    }
    return (b) => {
      const flames = new FlameSet(ports, 0.024);
      b.group.add(flames.mesh);
      flames.setAll(0);
      flames.setFlow(valves, 0.12);
      const hooks = {
        flames,
        burners: valves,
        open: (f) => turnJoint(b.joints.get("oven_door"), "x", f * (Math.PI / 2) * 0.98),
        tick: (tt) => flames.tick(tt)
      };
      const set = flames.setFlow.bind(flames);
      flames.setFlow = (i, f) => {
        set(i, f);
        if (i < valves) turnJoint(b.joints.get(knobJoints[i]), "z", valveAngle(f));
      };
      return hooks;
    };
  };
}
function circleSection(r, n) {
  return Array.from({ length: n }, (_, i) => [r * Math.cos(i / n * TAU), r * Math.sin(i / n * TAU)]);
}
register({
  "NSF-RANGE-GAS-6B": openRange({ xs: [0.18, 0.457, 0.734], zs: [0.22, 0.58] })
});

// frankensim:cooking
import * as THREE6 from "three";
import { mergeGeometries as mergeGeometries2, toCreasedNormals } from "three/examples/jsm/utils/BufferGeometryUtils.js";
function sheet(s, w, h, d, r = 8e-4) {
  return s.fine(2) ? rbox(s, w, h, d, r) : box(w, h, d);
}
function pipe(s, pts, r, bend = r * 3, radial = 12) {
  const v = pts.map((q) => new THREE6.Vector3(q[0], q[1], q[2]));
  const rad = s.seg(radial, 5);
  const parts = [];
  const up = new THREE6.Vector3(0, 1, 0);
  const straight = (a, b) => {
    const len = a.distanceTo(b);
    if (len < 1e-5) return;
    const g = new THREE6.CylinderGeometry(r, r, len, rad, 1, true);
    g.applyQuaternion(new THREE6.Quaternion().setFromUnitVectors(up, b.clone().sub(a).normalize()));
    g.translate((a.x + b.x) / 2, (a.y + b.y) / 2, (a.z + b.z) / 2);
    parts.push(g);
  };
  let from = v[0].clone();
  for (let i = 1; i < v.length - 1; i++) {
    const [p0, p1, p2] = [v[i - 1], v[i], v[i + 1]];
    const cut = Math.min(bend, p0.distanceTo(p1) * 0.49, p1.distanceTo(p2) * 0.49);
    const a = p1.clone().addScaledVector(p1.clone().sub(p0).normalize(), -cut);
    const b = p1.clone().addScaledVector(p2.clone().sub(p1).normalize(), cut);
    straight(from, a);
    if (cut > 1e-5) parts.push(new THREE6.TubeGeometry(new THREE6.QuadraticBezierCurve3(a, p1.clone(), b), s.seg(6, 2), r, rad, false));
    from = b;
  }
  straight(from, v[v.length - 1]);
  if (s.fine(1))
    for (const [e0, e1] of [[v[0], v[1]], [v[v.length - 1], v[v.length - 2]]]) {
      const c = new THREE6.CircleGeometry(r, rad);
      c.applyQuaternion(new THREE6.Quaternion().setFromUnitVectors(new THREE6.Vector3(0, 0, 1), e0.clone().sub(e1).normalize()));
      c.translate(e0.x, e0.y, e0.z);
      parts.push(c);
    }
  for (const g of parts) for (const k of Object.keys(g.attributes)) if (k !== "position" && k !== "normal" && k !== "uv") g.deleteAttribute(k);
  return mergeGeometries2(parts, false) ?? parts[0];
}
function flangedLeg(s, x, z, h, r = 0.019) {
  const p = palette();
  const fh = Math.min(0.03, h * 0.3);
  const y0 = s.fine(2) ? fh + 4e-3 : fh;
  s.add(p.ss, cyl(s, r, h - y0, "y", 20), [x, y0 + (h - y0) / 2, z]);
  s.add(p.ssBright, lathe(s, [
    [0, 0],
    [r * 1.5, 0],
    [r * 1.58, 5e-3],
    [r * 1.18, fh * 0.45],
    [r * 0.8, fh],
    [0, fh]
  ], 24), [x, 0, z]);
  if (s.fine(2)) s.add(p.ssBright, new THREE6.CylinderGeometry(r * 1.2, r * 1.2, 8e-3, 6), [x, fh + 4e-3, z]);
}
function bulletLeg(s, x, z, h, r = 0.019) {
  const p = palette();
  const fh = Math.min(0.055, h * 0.36);
  s.add(p.ss, cyl(s, r, h - fh + 2e-3, "y", 20), [x, fh + (h - fh) / 2 - 1e-3, z]);
  s.add(p.ssBright, lathe(s, [[0, 0], [r * 0.5, 0], [r * 0.78, 4e-3], [r * 1, fh * 0.32], [r * 1.12, fh * 0.78], [r * 1.1, fh], [0, fh]], 24), [x, 0, z]);
  if (s.fine(1)) s.add(p.ssBright, new THREE6.CylinderGeometry(r * 1.22, r * 1.22, 9e-3, 6), [x, fh + 45e-4, z]);
  if (s.fine(2)) {
    for (let k = 0; k < 4; k++) s.add(p.ssDull, torus(s, r * 0.82, 9e-4, "y", Math.PI * 2, 18, 4), [x, fh - 2e-3 - k * 22e-4, z]);
    s.add(p.ss, cyl(s, r * 1.3, 0.012, "y", 22), [x, h - 6e-3, z]);
  }
}
function louvres(s, at, w, h, n, mat, rot = [0, 0, 0]) {
  const p = palette();
  const m = mat ?? p.ss;
  s.at(at, rot, () => {
    s.add(p.enamel, box(w, h, 5e-4), [0, 0, 65e-5]);
    if (!s.fine(1)) return;
    const pitch = h / n;
    for (let i = 0; i < n; i++) s.add(m, sheet(s, w + 4e-3, pitch * 0.62, 9e-4, 3e-4), [0, -h / 2 + pitch * (i + 0.5), 24e-4], [-0.75, 0, 0]);
  });
}
function valveKnob(s, name, at, r = 0.021) {
  const p = palette();
  if (!s.fine(1)) {
    s.add(p.bakelite, cyl(s, r * 0.8, 0.026, "z", 10), [at[0], at[1], at[2] + 0.013]);
    return name;
  }
  const j = s.joint(name, at);
  if (s.fine(2)) knob(j, p.bakelite, p.ssBright, [0, 0, 0], r);
  else if (s.fine(1)) {
    j.add(p.ssBright, cyl(j, r * 1.18, 2e-3, "z", 16), [0, 0, 1e-3]);
    j.add(p.bakelite, lathe(j, [[0, 2e-3], [r, 2e-3], [r, 6e-3], [r * 0.72, 0.012], [r * 0.7, 0.024], [0, 0.029]], 16).rotateX(Math.PI / 2));
    j.add(p.bakelite, box(r * 0.28, r * 1.3, 0.012), [0, r * 0.2, 0.022]);
  }
  return name;
}
function zLinePorts(burner, y, x, z0, z1, n, tilt = 0.2) {
  return linePorts(burner, y, x, z0, z1, n, tilt).map((q) => ({ at: [q.at[2], q.at[1], q.at[0]], dir: [q.dir[2], q.dir[1], q.dir[0]], burner: q.burner }));
}
function portCount(s, n) {
  return s.fine(2) ? n : s.fine(1) ? Math.ceil(n * 0.45) : Math.ceil(n * 0.25);
}
function gasHooks(b, ports, valves, size, knobs) {
  const flames = new FlameSet(ports, size);
  b.group.add(flames.mesh);
  flames.setAll(0);
  if (flames.burners > valves) flames.setFlow(valves, 0.12);
  const set = flames.setFlow.bind(flames);
  flames.setFlow = (i, f) => {
    set(i, f);
    if (i < valves) turnJoint(b.joints.get(knobs[i]), "z", valveAngle(f));
  };
  return { flames, burners: valves, tick: (t) => flames.tick(t) };
}
function lampMaterial(color) {
  const m = new THREE6.MeshStandardMaterial({ color: 1707275, metalness: 0, roughness: 0.35, emissive: color, emissiveIntensity: 0 });
  m.userData.uv = "own";
  return m;
}
var Bubbles = class {
  constructor(mat, n, at, w, d, r = 4e-3, round = false) {
    this.at = at;
    this.w = w;
    this.d = d;
    this.r = r;
    const g = new THREE6.SphereGeometry(1, 8, 4, 0, Math.PI * 2, 0, Math.PI / 2);
    this.mesh = new THREE6.InstancedMesh(g, mat, n);
    this.mesh.frustumCulled = false;
    this.mesh.castShadow = false;
    this.mesh.count = 0;
    this.life = new Float32Array(n);
    for (let i = 0; i < n; i++) this.life[i] = i * 0.618034 % 1 * (0.5 + i % 3 * 0.2);
    this.round = round;
  }
  at;
  w;
  d;
  r;
  mesh;
  life;
  m = new THREE6.Matrix4();
  q = new THREE6.Quaternion();
  sc = new THREE6.Vector3();
  pos = new THREE6.Vector3();
  round;
  /** `rate` 0 is still, 1 a hard boil. */
  tick(t, rate) {
    const n = this.life.length;
    const k = Math.round(n * Math.min(1, Math.max(0, rate)));
    this.mesh.count = k;
    if (!k) return;
    const { sc, pos } = this;
    for (let i = 0; i < k; i++) {
      const period = 0.5 + i * 0.37 % 1 * 0.7;
      const ph = (t / period + this.life[i]) % 1;
      const cycle = Math.floor(t / period + this.life[i]);
      const h1 = Math.sin((i + 1) * 12.9898 + cycle * 78.233) * 43758.5453;
      const h2 = Math.sin((i + 1) * 39.3468 + cycle * 11.135) * 24634.6345;
      let u = h1 - Math.floor(h1) - 0.5;
      let v = h2 - Math.floor(h2) - 0.5;
      if (this.round) {
        const a = u * Math.PI * 2;
        const rr = Math.sqrt(v + 0.5) * 0.5;
        u = Math.cos(a) * rr;
        v = Math.sin(a) * rr;
      }
      const size = this.r * (0.5 + i * 0.7548 % 1) * Math.sin(Math.PI * Math.min(1, ph * 1.15));
      pos.set(this.at[0] + u * this.w, this.at[1], this.at[2] + v * this.d);
      sc.set(Math.max(1e-5, size), Math.max(1e-5, size * 0.7), Math.max(1e-5, size));
      this.m.compose(pos, this.q, sc);
      this.mesh.setMatrixAt(i, this.m);
    }
    this.mesh.instanceMatrix.needsUpdate = true;
  }
};
function wireGrid(s, mat, w, h, pitch, r, at, rot = [0, 0, 0]) {
  const nx = Math.max(1, Math.round(w / pitch));
  const ny = Math.max(1, Math.round(h / pitch));
  const wire3 = (len, axis) => s.fine(2) ? new THREE6.CylinderGeometry(r, r, len, 5, 1, true).rotateZ(axis === "x" ? Math.PI / 2 : 0) : axis === "x" ? box(len, r * 2, r * 2) : box(r * 2, len, r * 2);
  s.at(at, rot, () => {
    for (let i = 1; i < nx; i++) s.add(mat, wire3(h, "y"), [-w / 2 + i * w / nx, 0, r]);
    for (let j = 1; j < ny; j++) s.add(mat, wire3(w, "x"), [0, -h / 2 + j * h / ny, -r * 0.2]);
  });
}
var clamp01 = (v) => Math.min(1, Math.max(0, v));
var smooth2 = (a, b, x) => {
  const t = clamp01((x - a) / (b - a));
  return t * t * (3 - 2 * t);
};
function gridMesh(rows, closeU = false, closeV = false, flip = false) {
  const nu = rows.length;
  const nv = rows[0].length;
  const pos = new Float32Array(nu * nv * 3);
  const uv = new Float32Array(nu * nv * 2);
  for (let i = 0; i < nu; i++)
    for (let j = 0; j < nv; j++) {
      rows[i][j].toArray(pos, (i * nv + j) * 3);
      uv[(i * nv + j) * 2] = i / Math.max(1, nu - 1);
      uv[(i * nv + j) * 2 + 1] = j / Math.max(1, nv - 1);
    }
  const idx = [];
  for (let i = 0; i < (closeU ? nu : nu - 1); i++)
    for (let j = 0; j < (closeV ? nv : nv - 1); j++) {
      const a = i * nv + j;
      const b = (i + 1) % nu * nv + j;
      const c = i * nv + (j + 1) % nv;
      const d = (i + 1) % nu * nv + (j + 1) % nv;
      if (flip) idx.push(a, c, b, b, c, d);
      else idx.push(a, b, c, b, d, c);
    }
  const g = new THREE6.BufferGeometry();
  g.setAttribute("position", new THREE6.BufferAttribute(pos, 3));
  g.setAttribute("uv", new THREE6.BufferAttribute(uv, 2));
  g.setIndex(idx);
  g.computeVertexNormals();
  return g;
}
function sweepX(prof, x0, x1, flip = false) {
  return gridMesh([x0, x1].map((x) => prof.map(([z, y]) => new THREE6.Vector3(x, y, z))), false, false, flip);
}
function loopRR(x0, x1, z0, z1, r, n) {
  const rr = Math.max(1e-4, Math.min(r, (x1 - x0) / 2 - 1e-4, (z1 - z0) / 2 - 1e-4));
  const pts = [];
  const corners = [
    [x1 - rr, z1 - rr, Math.PI / 2],
    [x1 - rr, z0 + rr, 0],
    [x0 + rr, z0 + rr, -Math.PI / 2],
    [x0 + rr, z1 - rr, -Math.PI]
  ];
  for (const [cx, cz, a0] of corners)
    for (let k = 0; k <= n; k++) {
      const a = a0 - k / n * (Math.PI / 2);
      pts.push([cx + Math.cos(a) * rr, cz + Math.sin(a) * rr]);
    }
  return pts;
}
function loopNormals(loop) {
  const n = loop.length;
  let cx = 0;
  let cz = 0;
  for (const [x, z] of loop) {
    cx += x / n;
    cz += z / n;
  }
  return loop.map(([x, z], i) => {
    const [xa, za] = loop[(i + n - 1) % n];
    const [xb, zb] = loop[(i + 1) % n];
    let nx = -(zb - za);
    let nz = xb - xa;
    const l = Math.hypot(nx, nz) || 1;
    nx /= l;
    nz /= l;
    if (nx * (cx - x) + nz * (cz - z) < 0) [nx, nz] = [-nx, -nz];
    return [nx, nz];
  });
}
function sweepLoop(loop, prof, flip = false, closeV = false) {
  const nrm = loopNormals(loop);
  const rows = loop.map(([x, z], i) => prof.map(([ins, y]) => new THREE6.Vector3(x + nrm[i][0] * ins, y, z + nrm[i][1] * ins)));
  return gridMesh(rows, true, closeV, flip);
}
function loopCap(loop, y, ins = 0, down = false) {
  const nrm = loopNormals(loop);
  const n = loop.length;
  const pos = new Float32Array((n + 1) * 3);
  let cx = 0;
  let cz = 0;
  loop.forEach(([x, z], i) => {
    const px = x + nrm[i][0] * ins;
    const pz = z + nrm[i][1] * ins;
    pos.set([px, y, pz], i * 3);
    cx += px / n;
    cz += pz / n;
  });
  pos.set([cx, y, cz], n * 3);
  const uv = new Float32Array((n + 1) * 2);
  for (let i = 0; i <= n; i++) uv.set([pos[i * 3], -pos[i * 3 + 2]], i * 2);
  const idx = [];
  for (let i = 0; i < n; i++) down ? idx.push(n, (i + 1) % n, i) : idx.push(n, i, (i + 1) % n);
  const g = new THREE6.BufferGeometry();
  g.setAttribute("position", new THREE6.BufferAttribute(pos, 3));
  g.setAttribute("uv", new THREE6.BufferAttribute(uv, 2));
  g.setIndex(idx);
  g.computeVertexNormals();
  return g;
}
function ring2(ci, cy, r, n, a0 = 0) {
  const pts = [];
  for (let k = 0; k < n; k++) {
    const a = a0 + k / n * Math.PI * 2;
    pts.push([ci + Math.cos(a) * r, cy + Math.sin(a) * r]);
  }
  return pts;
}
function arc2(c, r, a0, a1, n) {
  const pts = [];
  for (let k = 0; k <= n; k++) {
    const a = a0 + (a1 - a0) * k / n;
    pts.push([c[0] + Math.cos(a) * r, c[1] + Math.sin(a) * r]);
  }
  return pts;
}
function drawnPan(s, w, d, h, rc, rb, t = 12e-4, bead2 = 3e-3) {
  const cs = s.fine(2) ? 4 : 2;
  const loop = loopRR(-w / 2, w / 2, -d / 2, d / 2, rc, cs);
  const cove2 = s.fine(2) ? 4 : 2;
  const rbi = Math.max(1e-3, rb - t);
  const inner = [[t, 0], [t, -h + t + rbi], ...arc2([t + rbi, -h + t + rbi], rbi, Math.PI, Math.PI * 1.5, cove2).slice(1)];
  const outer = [[0, 0], [0, -h + rb], ...arc2([rb, -h + rb], rb, Math.PI, Math.PI * 1.5, cove2).slice(1)];
  const parts = [sweepLoop(loop, inner), loopCap(loop, -h + t, t + rbi), sweepLoop(loop, outer, true), loopCap(loop, -h, rb, true)];
  if (bead2 > 0) parts.push(sweepLoop(loop, ring2(-bead2 + t, -bead2 * 0.9, bead2, s.seg(10, 6), 0), true, true));
  else parts.push(sweepLoop(loop, [[0, 0], [t, 0]], true));
  return mergeGeometries2(parts, false);
}
function rand(seed) {
  let s = seed >>> 0;
  return () => {
    s = s * 1664525 + 1013904223 >>> 0;
    return s / 4294967296;
  };
}
function canvas2d(w, h) {
  const c = document.createElement("canvas");
  c.width = w;
  c.height = h;
  return [c, c.getContext("2d")];
}
function canvasTex(c, srgb) {
  const t = new THREE6.CanvasTexture(c);
  t.colorSpace = srgb ? THREE6.SRGBColorSpace : THREE6.NoColorSpace;
  t.anisotropy = 8;
  t.needsUpdate = true;
  return t;
}
function mapUV(g, f) {
  if (!g.attributes.normal) g.computeVertexNormals();
  const p = g.attributes.position;
  const n = g.attributes.normal;
  const uv = new Float32Array(p.count * 2);
  for (let i = 0; i < p.count; i++) {
    const [u, v] = f(p.getX(i), p.getY(i), p.getZ(i), n.getX(i), n.getY(i), n.getZ(i));
    uv[i * 2] = u;
    uv[i * 2 + 1] = v;
  }
  g.setAttribute("uv", new THREE6.BufferAttribute(uv, 2));
  return g;
}
var plateCache = /* @__PURE__ */ new Map();
function seasonedPlate(n) {
  const hit = plateCache.get(n);
  if (hit) return hit;
  const r = rand(4211 + n * 97);
  const W = 400 * n;
  const H = 800;
  const [c, x] = canvas2d(W, H);
  const [cm, xm] = canvas2d(W / 2, H / 2);
  x.fillStyle = "#1e1813";
  x.fillRect(0, 0, W, H);
  xm.fillStyle = "rgb(0,120,70)";
  xm.fillRect(0, 0, W / 2, H / 2);
  const blob2 = (ctx, cx, cy, rad, col, a) => {
    const g = ctx.createRadialGradient(cx, cy, 0, cx, cy, rad);
    g.addColorStop(0, col.replace("A", a.toFixed(3)));
    g.addColorStop(1, col.replace("A", "0"));
    ctx.fillStyle = g;
    ctx.fillRect(cx - rad, cy - rad, rad * 2, rad * 2);
  };
  for (let i = 0; i < 220 * n; i++) {
    const v = r();
    blob2(x, r() * W, r() * H, 30 + r() * 140, v < 0.5 ? "rgba(10,8,6,A)" : v < 0.85 ? "rgba(52,38,26,A)" : "rgba(70,50,30,A)", 0.12 + r() * 0.22);
  }
  const edge = 0.055 * H;
  for (const [x0, y0, w0, h0, gx0, gy0, gx1, gy1] of [
    [0, 0, edge, H, 0, 0, edge, 0],
    [W - edge, 0, edge, H, W, 0, W - edge, 0],
    [0, 0, W, edge * 1.3, 0, 0, 0, edge * 1.3]
  ]) {
    const g = x.createLinearGradient(gx0, gy0, gx1, gy1);
    g.addColorStop(0, "rgba(104,86,62,0.85)");
    g.addColorStop(0.45, "rgba(78,66,58,0.55)");
    g.addColorStop(1, "rgba(40,32,26,0)");
    x.fillStyle = g;
    x.fillRect(x0, y0, w0, h0);
    const gm = xm.createLinearGradient(gx0 / 2, gy0 / 2, gx1 / 2, gy1 / 2);
    gm.addColorStop(0, "rgba(0,150,175,0.9)");
    gm.addColorStop(1, "rgba(0,150,175,0)");
    xm.fillStyle = gm;
    xm.fillRect(x0 / 2, y0 / 2, w0 / 2, h0 / 2);
  }
  for (let i = 0; i < 90 * n; i++) {
    const side = r() < 0.5;
    const px = side ? r() < 0.5 ? r() * edge : W - r() * edge : r() * W;
    const py = side ? r() * H : r() * edge;
    blob2(x, px, py, 6 + r() * 26, r() < 0.5 ? "rgba(70,78,104,A)" : "rgba(128,98,52,A)", 0.12 + r() * 0.2);
  }
  for (let k = 0; k < n; k++) {
    const cx = (k + 0.5) * (W / n) + (r() - 0.5) * 30;
    const cy = H * (0.6 + r() * 0.06);
    const rx = W / n * (0.42 + r() * 0.05);
    const ry = H * (0.36 + r() * 0.04);
    for (let j = 0; j < 4; j++) {
      x.save();
      x.translate(cx + (r() - 0.5) * 40, cy + (r() - 0.5) * 40);
      x.scale(1, ry / rx);
      const g = x.createRadialGradient(0, 0, 0, 0, 0, rx * (0.75 + j * 0.12));
      g.addColorStop(0, "rgba(104,98,90,0.5)");
      g.addColorStop(0.55, "rgba(82,76,68,0.32)");
      g.addColorStop(1, "rgba(60,52,44,0)");
      x.fillStyle = g;
      x.fillRect(-rx * 1.2, -rx * 1.2, rx * 2.4, rx * 2.4);
      x.restore();
      xm.save();
      xm.translate(cx / 2, cy / 2);
      xm.scale(1, ry / rx);
      const gm = xm.createRadialGradient(0, 0, 0, 0, 0, rx / 2 * (0.8 + j * 0.1));
      gm.addColorStop(0, "rgba(0,62,235,0.5)");
      gm.addColorStop(1, "rgba(0,62,235,0)");
      xm.fillStyle = gm;
      xm.fillRect(-rx, -rx, rx * 2, rx * 2);
      xm.restore();
    }
    for (let i = 0; i < 2600; i++) {
      const a = Math.sqrt(r()) * 0.98;
      const t = r() * Math.PI * 2;
      const px = cx + Math.cos(t) * rx * a;
      const py = cy + Math.sin(t) * ry * a;
      const ang = r() < 0.6 ? Math.PI / 2 + (r() - 0.5) * 0.5 : r() * Math.PI;
      const len = 5 + r() * r() * 70;
      const bright = r() < 0.55;
      const fade = 1 - a * 0.6;
      x.strokeStyle = bright ? `rgba(${160 + (r() * 50 | 0)},${152 + (r() * 46 | 0)},${140 + (r() * 40 | 0)},${((0.025 + r() * 0.05) * fade).toFixed(3)})` : `rgba(12,9,7,${(0.03 + r() * 0.07).toFixed(3)})`;
      x.lineWidth = 0.5 + r() * 1.1;
      x.beginPath();
      x.moveTo(px, py);
      x.lineTo(px + Math.cos(ang) * len, py + Math.sin(ang) * len);
      x.stroke();
      if (bright && i % 4 === 0) {
        xm.strokeStyle = "rgba(0,40,255,0.12)";
        xm.lineWidth = 0.6;
        xm.beginPath();
        xm.moveTo(px / 2, py / 2);
        xm.lineTo((px + Math.cos(ang) * len) / 2, (py + Math.sin(ang) * len) / 2);
        xm.stroke();
      }
    }
    for (let i = 0; i < 40; i++) {
      const t = r() * Math.PI * 2;
      const a = Math.sqrt(r()) * 0.8;
      const bright = r() < 0.6;
      blob2(x, cx + Math.cos(t) * rx * a, cy + Math.sin(t) * ry * a, 10 + r() * 40, bright ? "rgba(128,122,112,A)" : "rgba(22,16,12,A)", 0.1 + r() * 0.18);
    }
    for (let i = 0; i < 6; i++) {
      const sx = cx + (r() - 0.5) * rx;
      const sy = cy + (r() - 0.5) * ry;
      for (let q = 0; q < 26; q++) {
        x.strokeStyle = `rgba(170,162,150,${(0.03 + r() * 0.05).toFixed(3)})`;
        x.lineWidth = 0.7;
        x.beginPath();
        x.arc(sx + (r() - 0.5) * 8, sy + (r() - 0.5) * 8, 10 + r() * 40, r() * 6, r() * 6 + 1 + r() * 2);
        x.stroke();
      }
    }
  }
  {
    const g = x.createLinearGradient(0, H, 0, H - 26);
    g.addColorStop(0, "rgba(120,114,104,0.7)");
    g.addColorStop(1, "rgba(120,114,104,0)");
    x.fillStyle = g;
    x.fillRect(0, H - 26, W, 26);
  }
  for (let i = 0; i < 450 * n; i++) {
    const px = r() * W;
    const py = r() * H;
    const sz = 0.5 + r() * (r() < 0.04 ? 4 : 1.2);
    x.fillStyle = `rgba(6,5,4,${(0.15 + r() * 0.35).toFixed(2)})`;
    x.beginPath();
    x.arc(px, py, sz, 0, Math.PI * 2);
    x.fill();
    if (sz > 2.5) {
      xm.fillStyle = "rgba(0,230,40,0.7)";
      xm.fillRect(px / 2, py / 2, sz / 2, sz / 2);
    }
  }
  x.fillStyle = "#3a3734";
  x.fillRect(0, H - 6, W, 6);
  xm.fillStyle = "rgb(0,150,200)";
  xm.fillRect(0, H / 2 - 3, W / 2, 3);
  const map = canvasTex(c, true);
  const rm = canvasTex(cm, false);
  const m = new THREE6.MeshStandardMaterial({ color: 16777215, map, roughnessMap: rm, metalnessMap: rm, roughness: 1, metalness: 1, envMapIntensity: 1.1 });
  m.userData.uv = "own";
  plateCache.set(n, m);
  return m;
}
var DIAL_SLOT = { gas: 0, griddle: 1, power: 2, temp450: 3, fryer: 4, steps: 5 };
var LABEL_SLOT = { gas: 0, elec: 1, caution: 2, elec120: 3 };
var printCache = null;
function printMat() {
  if (printCache) return printCache;
  const S = 1024;
  const [c, x] = canvas2d(S, S);
  x.fillStyle = "#c9ccd0";
  x.fillRect(0, 0, S, S);
  const dial2 = (slot, marks, arcs = [], centre) => {
    const ox = slot % 4 * 256 + 128;
    const oy = Math.floor(slot / 4) * 256 + 128;
    const g = x.createRadialGradient(ox - 30, oy - 40, 10, ox, oy, 128);
    g.addColorStop(0, "#e3e5e8");
    g.addColorStop(1, "#b8bcc1");
    x.fillStyle = g;
    x.beginPath();
    x.arc(ox, oy, 127, 0, Math.PI * 2);
    x.fill();
    for (let i = 0; i < 900; i++) {
      const yy = oy - 127 + paintRandom() * 254;
      x.fillStyle = `rgba(255,255,255,${(paintRandom() * 0.08).toFixed(3)})`;
      x.fillRect(ox - 127, yy, 254, 1);
    }
    x.strokeStyle = "#141414";
    x.fillStyle = "#141414";
    x.lineWidth = 3;
    x.beginPath();
    x.arc(ox, oy, 123, 0, Math.PI * 2);
    x.stroke();
    for (const [a0, a1] of arcs) {
      x.lineWidth = 5;
      x.beginPath();
      x.arc(ox, oy, 76, -Math.PI / 2 - a1, -Math.PI / 2 - a0);
      x.stroke();
    }
    x.textAlign = "center";
    x.textBaseline = "middle";
    for (const m2 of marks) {
      const ang = -Math.PI / 2 - m2.a;
      const [cx, cy] = [Math.cos(ang), Math.sin(ang)];
      x.lineWidth = m2.major ? 5 : 3;
      x.beginPath();
      x.moveTo(ox + cx * 80, oy + cy * 80);
      x.lineTo(ox + cx * (m2.major ? 96 : 90), oy + cy * (m2.major ? 96 : 90));
      x.stroke();
      if (m2.text) {
        x.font = `bold ${m2.text.length > 3 ? 19 : 23}px sans-serif`;
        x.fillText(m2.text, ox + cx * 110, oy + cy * 110);
      }
    }
    if (centre) {
      x.font = "bold 15px sans-serif";
      x.fillText(centre, ox, oy + 66);
    }
  };
  const sweep3 = (a0, a1, labels, minors = 1) => {
    const out = [];
    const n = labels.length - 1;
    for (let k = 0; k <= n * (minors + 1); k++) {
      const major = k % (minors + 1) === 0;
      out.push({ a: a0 + (a1 - a0) * k / (n * (minors + 1)), major, text: major ? labels[k / (minors + 1)] : void 0 });
    }
    return out;
  };
  dial2(DIAL_SLOT.gas, [{ a: 0, text: "OFF", major: true }, { a: Math.PI / 2, text: "HI", major: true }, ...sweep3(Math.PI / 2, Math.PI, ["", "", "", "", ""]).slice(1, -1), { a: Math.PI, text: "LO", major: true }], [[Math.PI / 2, Math.PI]]);
  dial2(DIAL_SLOT.griddle, [{ a: 0, text: "OFF", major: true }, ...sweep3(Math.PI / 2, Math.PI, ["550", "450", "350", "250"], 1)], [], "\xB0F");
  dial2(DIAL_SLOT.power, [{ a: 0, text: "0", major: true }, ...sweep3(-0.25, -(0.25 + 1.1 * Math.PI), ["1", "2", "3", "4", "5", "6", "7", "8", "9", "10"], 1)], [], "POWER");
  dial2(DIAL_SLOT.temp450, [{ a: 0, text: "OFF", major: true }, ...sweep3(-0.3, -1.5 * Math.PI, ["100", "150", "200", "250", "300", "350", "400", "450"], 1)], [], "\xB0F");
  dial2(DIAL_SLOT.fryer, [{ a: 0, text: "OFF", major: true }, ...sweep3(-0.4, -1.5 * Math.PI, ["200", "250", "300", "350", "400"], 4)], [], "\xB0F");
  dial2(DIAL_SLOT.steps, [{ a: 0, text: "OFF", major: true }, ...sweep3(-0.3, -1.5 * Math.PI, ["1", "2", "3", "4", "5", "6", "7", "8", "9", "10"], 1)], [], "HEAT");
  const label = (slot, draw) => draw(slot % 2 * 512, 512 + Math.floor(slot / 2) * 256);
  const rating = (ox, oy, lines, title) => {
    x.fillStyle = "#d4d6d8";
    x.fillRect(ox, oy, 512, 256);
    for (let i = 0; i < 400; i++) {
      x.fillStyle = `rgba(255,255,255,${(paintRandom() * 0.1).toFixed(3)})`;
      x.fillRect(ox, oy + paintRandom() * 256, 512, 1);
    }
    x.strokeStyle = "#1a1a1a";
    x.lineWidth = 4;
    x.strokeRect(ox + 14, oy + 14, 484, 228);
    x.fillStyle = "#1a1a1a";
    x.fillRect(ox + 14, oy + 14, 484, 34);
    x.fillStyle = "#d4d6d8";
    x.font = "bold 22px sans-serif";
    x.textAlign = "center";
    x.textBaseline = "middle";
    x.fillText(title, ox + 256, oy + 32);
    x.textAlign = "left";
    x.fillStyle = "#1a1a1a";
    lines.forEach(([k, v], i) => {
      const y = oy + 66 + i * 27;
      x.font = "bold 15px sans-serif";
      x.fillText(k, ox + 26, y);
      x.font = "17px monospace";
      x.fillText(v, ox + 250, y);
      x.fillRect(ox + 246, y + 11, 236, 1);
    });
  };
  label(
    LABEL_SLOT.gas,
    (ox, oy) => rating(ox, oy, [["MODEL NO.", "CG-36-T"], ["SERIAL NO.", "4471 0926 18"], ["GAS", "NATURAL"], ["TOTAL INPUT", "90,000 BTU/HR"], ["MANIFOLD PRESS.", '4.0" W.C.'], ["MIN. CLEARANCE", 'SIDES 6"  BACK 6"']], "COMMERCIAL COOKING APPLIANCE")
  );
  label(
    LABEL_SLOT.elec,
    (ox, oy) => rating(ox, oy, [["MODEL NO.", "EK-40-3"], ["SERIAL NO.", "5528 1034 07"], ["VOLTS", "208 / 3 PH"], ["KW", "18.0"], ["AMPS", "50.0"], ["HZ", "60"]], "COMMERCIAL COOKING APPLIANCE")
  );
  label(
    LABEL_SLOT.elec120,
    (ox, oy) => rating(ox, oy, [["MODEL NO.", "IR-48-S"], ["SERIAL NO.", "6093 2210 45"], ["VOLTS", "120 / 1 PH"], ["WATTS", "1100"], ["AMPS", "9.2"], ["HZ", "60"]], "INFRARED FOOD WARMER")
  );
  label(LABEL_SLOT.caution, (ox, oy) => {
    x.fillStyle = "#f2c31b";
    x.fillRect(ox, oy, 512, 256);
    x.fillStyle = "#111";
    x.fillRect(ox + 12, oy + 12, 488, 232);
    x.fillStyle = "#f2c31b";
    x.fillRect(ox + 20, oy + 20, 472, 216);
    x.fillStyle = "#111";
    x.beginPath();
    x.moveTo(ox + 90, oy + 52);
    x.lineTo(ox + 150, oy + 160);
    x.lineTo(ox + 30, oy + 160);
    x.closePath();
    x.fill();
    x.fillStyle = "#f2c31b";
    x.font = "bold 70px sans-serif";
    x.textAlign = "center";
    x.textBaseline = "middle";
    x.fillText("!", ox + 90, oy + 122);
    x.fillStyle = "#111";
    x.font = "bold 46px sans-serif";
    x.fillText("CAUTION", ox + 330, oy + 80);
    x.font = "bold 26px sans-serif";
    x.fillText("HOT SURFACE", ox + 330, oy + 136);
    x.font = "18px sans-serif";
    x.fillText("DO NOT TOUCH WHEN IN USE", ox + 256, oy + 200);
  });
  const m = new THREE6.MeshStandardMaterial({ color: 16777215, map: canvasTex(c, true), metalness: 0.55, roughness: 0.38 });
  m.userData.uv = "own";
  printCache = m;
  return m;
}
function dialPlate(s, kind, at, r) {
  if (!s.fine(2)) return;
  const slot = DIAL_SLOT[kind];
  const [col, row] = [slot % 4, Math.floor(slot / 4)];
  const g = new THREE6.CylinderGeometry(r, r, 5e-4, s.seg(48, 16), 1).rotateX(Math.PI / 2);
  mapUV(g, (x, y, _z, _nx, _ny, nz) => nz > 0.5 ? [(col + 0.5 + x / r * 0.496) / 4, 1 - (row + 0.5 - y / r * 0.496) / 4] : [(col + 0.5) / 4, 1 - (row + 0.03) / 4]);
  s.add(printMat(), g, [at[0], at[1], at[2] + 35e-5]);
}
function ratingPlate(s, kind, at, w, h, rot = [0, 0, 0]) {
  if (!s.fine(1)) return;
  const p = palette();
  s.at(at, rot, () => {
    if (!s.fine(2)) {
      s.add(p.ssBright, box(w, h, 6e-4), [0, 0, 3e-4]);
      return;
    }
    const slot = LABEL_SLOT[kind];
    const [col, row] = [slot % 2, Math.floor(slot / 2)];
    const g = rbox(s, w, h, 6e-4, 2e-4);
    mapUV(g, (x, y, _z, _nx, _ny, nz) => nz > 0.5 ? [(col + 0.5 + x / w) / 2, 1 - (2 + row + 0.5 - y / h) / 4] : [(col + 0.02) / 2, 1 - (2 + row + 0.02) / 4]);
    s.add(printMat(), g, [0, 0, 3e-4]);
    if (kind !== "caution") for (const [sx, sy] of [[-1, -1], [1, -1], [-1, 1], [1, 1]]) s.add(p.ssBright, ball(s, 17e-4, 10, Math.PI / 2), [sx * (w / 2 - 45e-4), sy * (h / 2 - 45e-4), 5e-4], [Math.PI / 2, 0, 0]);
  });
}
function setRedHeat(m, heat, peak = 1.5) {
  const h = clamp01(heat);
  const k = smooth2(0.12, 1, h);
  m.emissive.setRGB(1, 0.07 + 0.25 * k * k, 8e-3 + 0.03 * k * k * k);
  m.emissiveIntensity = h <= 0.12 ? 0 : peak * Math.pow(k, 1.2);
}
function setCeramicHeat(m, heat, peak = 1.6) {
  const h = clamp01(heat);
  const k = smooth2(0.12, 1, h);
  m.userData.cold ??= m.color.getHex();
  m.color.setHex(m.userData.cold).multiplyScalar(1 - 0.85 * k);
  m.emissive.setRGB(1, 0.1 + 0.2 * k * k, 0.01 + 0.02 * k * k);
  m.emissiveIntensity = h <= 0.12 ? 0 : peak * Math.pow(k, 1.1);
}
function heatMaterial(base, glowMap, map = null, rough = 0.6, metal = 0.4) {
  const m = new THREE6.MeshStandardMaterial({ color: base, metalness: metal, roughness: rough, emissive: 16723968, emissiveIntensity: 0, emissiveMap: glowMap, map });
  m.userData.uv = "own";
  return m;
}
var radiantTex = null;
function radiantMaps() {
  if (radiantTex) return radiantTex;
  const r = rand(733);
  const [c, x] = canvas2d(256, 128);
  const [cb, xb] = canvas2d(256, 128);
  const g = x.createLinearGradient(0, 128, 0, 0);
  g.addColorStop(0, "#050302");
  g.addColorStop(0.35, "#2a1408");
  g.addColorStop(0.75, "#a8a8a8");
  g.addColorStop(1, "#ffffff");
  x.fillStyle = g;
  x.fillRect(0, 0, 256, 128);
  xb.fillStyle = "#57483a";
  xb.fillRect(0, 0, 256, 128);
  for (let i = 0; i < 500; i++) {
    const [px, py, s] = [r() * 256, r() * 128, 4 + r() * 22];
    x.fillStyle = `rgba(0,0,0,${(r() * 0.18).toFixed(3)})`;
    x.fillRect(px, py, s * 2, s * 0.5);
    const v = r();
    xb.fillStyle = v < 0.3 ? "rgba(52,58,92,0.25)" : v < 0.6 ? "rgba(140,104,58,0.22)" : "rgba(20,16,14,0.3)";
    xb.fillRect(px, py, s * 2, s * 0.6);
  }
  const a = canvasTex(c, true);
  const b = canvasTex(cb, true);
  for (const t of [a, b]) t.wrapS = THREE6.RepeatWrapping;
  radiantTex = [a, b];
  return radiantTex;
}
var ceramicTex = null;
function ceramicMaps() {
  if (ceramicTex) return ceramicTex;
  const S = 1024;
  const T2 = S / 2;
  const r = rand(4411);
  const [c, x] = canvas2d(S, S);
  const [ce, xe] = canvas2d(S, S);
  x.fillStyle = "#d4c9b3";
  x.fillRect(0, 0, S, S);
  xe.fillStyle = "#000000";
  xe.fillRect(0, 0, S, S);
  for (let ty = 0; ty < 2; ty++)
    for (let tx = 0; tx < 2; tx++) {
      const [mx, my] = [tx * T2 + T2 / 2 + (r() - 0.5) * 60, ty * T2 + T2 / 2 + (r() - 0.5) * 60];
      const v = 0.82 + r() * 0.18;
      const g = xe.createRadialGradient(mx, my, T2 * 0.05, mx, my, T2 * 0.75);
      g.addColorStop(0, `rgb(${255 * v | 0},${255 * v | 0},${255 * v | 0})`);
      g.addColorStop(0.7, `rgb(${200 * v | 0},${200 * v | 0},${200 * v | 0})`);
      g.addColorStop(1, `rgb(${120 * v | 0},${120 * v | 0},${120 * v | 0})`);
      xe.fillStyle = g;
      xe.fillRect(tx * T2, ty * T2, T2, T2);
      for (let k = 0; k < 6; k++) {
        const [px, py, rr] = [tx * T2 + r() * T2, ty * T2 + r() * T2, 20 + r() * 80];
        const gs = x.createRadialGradient(px, py, 0, px, py, rr);
        gs.addColorStop(0, `rgba(90,78,64,${(0.08 + r() * 0.12).toFixed(3)})`);
        gs.addColorStop(1, "rgba(90,78,64,0)");
        x.fillStyle = gs;
        x.fillRect(px - rr, py - rr, rr * 2, rr * 2);
      }
    }
  for (let k = 0; k < 160; k++) {
    const [px, py, rr] = [r() * S, r() * S, 14 + r() * 60];
    const hot = r() < 0.55;
    const gs = xe.createRadialGradient(px, py, 0, px, py, rr);
    gs.addColorStop(0, hot ? `rgba(255,255,255,${(0.08 + r() * 0.16).toFixed(3)})` : `rgba(0,0,0,${(0.05 + r() * 0.12).toFixed(3)})`);
    gs.addColorStop(1, hot ? "rgba(255,255,255,0)" : "rgba(0,0,0,0)");
    xe.fillStyle = gs;
    xe.fillRect(px - rr, py - rr, rr * 2, rr * 2);
  }
  const pitch = 8;
  x.fillStyle = "rgba(70,60,50,0.9)";
  xe.fillStyle = "rgba(0,0,0,0.55)";
  for (let j = 0; j < S / pitch; j++)
    for (let i = 0; i < S / pitch; i++) {
      const px = i * pitch + (j % 2 ? pitch / 2 : 0) + pitch / 2;
      const py = j * pitch + pitch / 2;
      x.beginPath();
      x.arc(px, py, 1.9, 0, Math.PI * 2);
      x.fill();
      xe.beginPath();
      xe.arc(px, py, 2.1, 0, Math.PI * 2);
      xe.fill();
    }
  for (const k of [0, 1, 2]) {
    for (const [ctx, col] of [[x, "#8a7f6d"], [xe, "#141414"]]) {
      ctx.fillStyle = col;
      const at = Math.min(S - 5, Math.max(0, k * T2 - 5));
      ctx.fillRect(at, 0, k === 1 ? 10 : 5, S);
      ctx.fillRect(0, at, S, k === 1 ? 10 : 5);
    }
  }
  const a = canvasTex(c, true);
  const b = canvasTex(ce, true);
  for (const tx of [a, b]) tx.anisotropy = 8;
  return ceramicTex = [a, b];
}
var rippleCache = null;
function rippleNormal() {
  if (rippleCache) return rippleCache;
  const S = 256;
  const r = rand(5150);
  const waves = Array.from({ length: 14 }, () => ({ kx: Math.round((r() - 0.5) * 12), ky: Math.round((r() - 0.5) * 12), ph: r() * 6.283, a: 0.4 + r() }));
  const amp = waves.map((w) => w.a / (1 + Math.hypot(w.kx, w.ky)));
  const hgt = (x, y) => {
    let acc = 0;
    for (let k = 0; k < waves.length; k++) {
      const w = waves[k];
      acc = acc + amp[k] * Math.sin((w.kx * x + w.ky * y) / S * 6.283 + w.ph);
    }
    return acc;
  };
  const W = S + 2;
  const hg = new Float64Array(W * W);
  for (let y = -1; y <= S; y++) for (let x = -1; x <= S; x++) hg[(y + 1) * W + x + 1] = hgt(x, y);
  const data = new Uint8Array(S * S * 4);
  for (let y = 0; y < S; y++)
    for (let x = 0; x < S; x++) {
      const o = (y + 1) * W + x + 1;
      const dx = (hg[o + 1] - hg[o - 1]) * 9;
      const dy = (hg[o + W] - hg[o - W]) * 9;
      const l = Math.hypot(dx, dy, 1);
      const i = (y * S + x) * 4;
      data[i] = (-dx / l * 0.5 + 0.5) * 255;
      data[i + 1] = (-dy / l * 0.5 + 0.5) * 255;
      data[i + 2] = (1 / l * 0.5 + 0.5) * 255;
      data[i + 3] = 255;
    }
  const t = new THREE6.DataTexture(data, S, S, THREE6.RGBAFormat);
  t.wrapS = t.wrapT = THREE6.RepeatWrapping;
  t.generateMipmaps = true;
  t.minFilter = THREE6.LinearMipmapLinearFilter;
  t.magFilter = THREE6.LinearFilter;
  t.needsUpdate = true;
  return rippleCache = t;
}
var oilCache = null;
function fryOil() {
  if (oilCache) return oilCache;
  const n = rippleNormal().clone();
  n.repeat.set(5, 5);
  n.needsUpdate = true;
  const m = new THREE6.MeshPhysicalMaterial({
    color: 4859396,
    metalness: 0,
    roughness: 0.015,
    transparent: true,
    opacity: 0.93,
    ior: 1.47,
    specularIntensity: 1,
    envMapIntensity: 1.25,
    normalMap: n,
    normalScale: new THREE6.Vector2(0.35, 0.35)
  });
  m.userData.uv = "own";
  return oilCache = m;
}
var foamCache = null;
function oilFoam() {
  if (foamCache) return foamCache;
  const m = new THREE6.MeshPhysicalMaterial({ color: 14263626, metalness: 0, roughness: 0.08, transparent: true, opacity: 0.55, clearcoat: 1, depthWrite: false });
  m.userData.uv = "own";
  return foamCache = m;
}
var redCache = null;
function redCap() {
  return redCache ??= new THREE6.MeshStandardMaterial({ color: 10686987, metalness: 0, roughness: 0.42 });
}
var reflectorCache = null;
function reflectorMat() {
  if (reflectorCache) return reflectorCache;
  const m = new THREE6.MeshStandardMaterial({ color: 15330286, metalness: 1, roughness: 0.07 });
  m.userData.uv = "own";
  return reflectorCache = m;
}
var ownCache = /* @__PURE__ */ new Map();
function ownGrain(m) {
  let o = ownCache.get(m);
  if (!o) {
    o = m.clone();
    o.userData = { ...m.userData, uv: "own" };
    ownCache.set(m, o);
  }
  return o;
}
var stockCache = null;
function stock() {
  if (stockCache) return stockCache;
  const n = rippleNormal().clone();
  n.repeat.set(2, 2);
  n.needsUpdate = true;
  const m = new THREE6.MeshPhysicalMaterial({
    color: 8014356,
    metalness: 0,
    roughness: 0.04,
    transparent: true,
    opacity: 0.9,
    ior: 1.34,
    specularIntensity: 1,
    envMapIntensity: 1.2,
    normalMap: n,
    normalScale: new THREE6.Vector2(0.1, 0.1)
  });
  m.userData.uv = "own";
  return stockCache = m;
}
var stockFoamCache = null;
function stockFoam() {
  return stockFoamCache ??= new THREE6.MeshStandardMaterial({ color: 13146714, roughness: 0.25, metalness: 0, transparent: true, opacity: 0.85 });
}
var castCache = null;
function castGrate2() {
  if (castCache) return castCache;
  const r = rand(9127);
  const S = 256;
  const [c, x] = canvas2d(S, S);
  const [cb, xb] = canvas2d(S, S);
  x.fillStyle = "#2b2a2a";
  x.fillRect(0, 0, S, S);
  xb.fillStyle = "#808080";
  xb.fillRect(0, 0, S, S);
  for (let i = 0; i < 9e3; i++) {
    const v = r() * 70 | 0;
    const [px, py, s] = [r() * S, r() * S, 0.6 + r() * 2.2];
    x.fillStyle = `rgba(${v},${v * 0.95},${v * 0.9},${(0.15 + r() * 0.35).toFixed(2)})`;
    x.fillRect(px, py, s, s);
    const b = r() < 0.5 ? 40 : 200;
    xb.fillStyle = `rgba(${b},${b},${b},${(0.2 + r() * 0.4).toFixed(2)})`;
    xb.beginPath();
    xb.arc(px, py, s * 0.7, 0, Math.PI * 2);
    xb.fill();
  }
  const map = canvasTex(c, true);
  const bump = canvasTex(cb, false);
  for (const t of [map, bump]) {
    t.wrapS = t.wrapT = THREE6.RepeatWrapping;
  }
  const m = new THREE6.MeshStandardMaterial({ color: 16777215, map, bumpMap: bump, bumpScale: 1.2, metalness: 0.45, roughness: 0.72 });
  m.userData.uvScale = 9;
  return castCache = m;
}
var NOSE = [0.289, -0.019, 0.013];
function zyPlate(s, pts, t, holes = []) {
  const sh = new THREE6.Shape(pts.map(([z, y]) => new THREE6.Vector2(-z, y)));
  for (const h of holes) sh.holes.push(new THREE6.Path(h.map(([z, y]) => new THREE6.Vector2(-z, y))));
  return plate(s, sh, t, 0, 8).rotateY(Math.PI / 2);
}
function xzPlate(s, outline2, t) {
  return plate(s, outline2, t, 0, 12).rotateX(-Math.PI / 2);
}
function bead(s, mat, a, b, r = 11e-4) {
  if (!s.fine(2)) return;
  s.add(mat, pipe(s, [a, b], r, r, 6));
}
function counterShell(s, e, o) {
  const p = palette();
  const { w, d } = e;
  const back = -d;
  const { legH, zf, yS } = o;
  const bodyD = zf - back;
  for (const lx of [0.045, w - 0.045])
    for (const lz of [zf - 0.05, back + 0.055]) {
      flangedLeg(s, lx, lz, legH + 2e-3, 0.016);
      s.add(p.ssDull, sheet(s, 0.05, 5e-3, 0.05, 1e-3), [lx, legH - 25e-4, lz]);
    }
  s.add(p.ssDull, sheet(s, w - 32e-4, 16e-4, bodyD - 12e-4), [w / 2, legH + 8e-4, (zf - 12e-4 + back) / 2]);
  const rr = 5e-3;
  const side = [[back, legH], [zf, legH], [zf, o.sideTop - rr], ...arc2([zf - rr, o.sideTop - rr], rr, 0, Math.PI / 2, s.seg(5, 2)).slice(1), [o.zTop1, o.sideTop], [o.zTop1, yS], [back, yS]];
  for (const x of [0, w - 16e-4]) s.add(p.ss, zyPlate(s, side, 16e-4), [x, 0, 0]);
  s.add(p.ssDull, sheet(s, w - 32e-4, yS - legH, 16e-4), [w / 2, (yS + legH) / 2, back + 8e-4]);
  s.add(p.ss, sheet(s, w - 32e-4, yS - o.splashBase, 16e-4), [w / 2, (yS + o.splashBase) / 2, o.zTop1 - 8e-4]);
  const capD = o.zTop1 - back + 16e-4;
  const capZ = (o.zTop1 + back) / 2 - 8e-4;
  const slots = Math.max(2, Math.round((w - 0.1) / 0.11));
  const sw = (w - 0.1) / slots;
  const slotZ = (zz) => o.zTop1 + (back - o.zTop1) * zz;
  if (s.fine(2)) {
    const cap = roundRect(w, capD, 0, w / 2, -capZ);
    for (let i = 0; i < slots; i++) for (const zz of [0.33, 0.67]) cap.holes.push(rectPath(new THREE6.Path(), sw - 0.016, 9e-3, 45e-4, 0.05 + sw * (i + 0.5), -slotZ(zz), true));
    s.add(p.ss, plate(s, cap, 16e-4, 0, 5).rotateX(-Math.PI / 2), [0, yS, 0]);
    s.add(p.enamel, box(w - 6e-3, 1e-3, capD - 6e-3), [w / 2, yS - 0.03, capZ]);
  } else {
    s.add(p.ss, box(w, 16e-4, capD), [w / 2, yS + 8e-4, capZ]);
    if (s.fine(1)) for (let i = 0; i < slots; i++) for (const zz of [0.33, 0.67]) s.add(p.enamel, box(sw - 0.016, 4e-4, 9e-3), [0.05 + sw * (i + 0.5), yS + 18e-4, slotZ(zz)]);
  }
  const hb = yS - o.splashBase;
  const hf = 0.034;
  const zFront = o.zTop0 - 0.01;
  const L2 = zFront - o.zTop1;
  const sh = new THREE6.Shape();
  sh.moveTo(0, 0);
  sh.lineTo(L2, 0);
  sh.lineTo(L2, hb);
  sh.lineTo(0.02, hf);
  sh.quadraticCurveTo(0, hf, 0, hf - 0.02);
  sh.lineTo(0, 0);
  for (const [sx, inner] of [[o.splashX, o.splashX + 16e-4], [w - o.splashX - 16e-4, w - o.splashX - 16e-4]]) {
    const g = plate(s, sh, 16e-4, 0, 6);
    g.rotateY(Math.PI / 2);
    s.add(p.ss, g, [sx, o.splashBase, zFront]);
    if (s.fine(2)) {
      const x = sx + 8e-4;
      s.add(p.ss, pipe(s, [[x, o.splashBase + hf - 4e-3, zFront - 6e-3], [x, o.splashBase + hf, zFront - 0.02], [x, yS, o.zTop1]], 19e-4, 0.01, 8));
      const xi = inner + (sx < w / 2 ? 4e-4 : -4e-4);
      bead(s, p.ss, [xi, o.splashBase + 3e-4, zFront], [xi, o.splashBase + 3e-4, o.zTop1 + 6e-4]);
    }
  }
  bead(s, p.ss, [o.splashX + 16e-4, o.splashBase + 3e-4, o.zTop1 + 4e-4], [w - o.splashX - 16e-4, o.splashBase + 3e-4, o.zTop1 + 4e-4]);
  const zt0 = o.zTop0 + 6e-4;
  const zt1 = NOSE[1] - NOSE[2] - 12e-4;
  const ty = o.troughY;
  const [x0, x1] = [16e-4, w - 16e-4];
  if (s.fine(1)) {
    const rc = 8e-3;
    const cove2 = s.seg(8, 3);
    const backWall = [[zt0 + rc, ty], ...arc2([zt0 + rc, ty + rc], rc, -Math.PI / 2, -Math.PI, cove2).slice(1), [zt0, o.troughTop]];
    const frontWall = [[zt1 + 4e-3, NOSE[0] + 6e-3], [zt1, NOSE[0] + 2e-3], [zt1, ty + rc], ...arc2([zt1 - rc, ty + rc], rc, 0, -Math.PI / 2, cove2).slice(1)];
    s.add(p.ss, sweepX(backWall, x0, x1));
    s.add(p.ss, sweepX(frontWall, x0, x1));
    const [fz0, fz1] = [zt0 + rc, zt1 - rc];
    const zc = (fz0 + fz1) / 2;
    const fl = roundRect(x1 - x0, fz1 - fz0, 0, w / 2, -zc);
    fl.holes.push(circleHole(o.drainX, -zc, 0.011));
    s.add(p.ss, xzPlate(s, fl, 12e-4), [0, ty - 12e-4, 0]);
    s.add(p.ssHeat, lathe(s, [[0.011, 0], [0.011, -0.09]], 18), [o.drainX, ty - 12e-4, zc]);
    if (s.fine(2)) s.add(p.ss, torus(s, 0.0118, 11e-4, "y", Math.PI * 2, 24, 6), [o.drainX, ty + 1e-4, zc]);
    bead(s, p.ssHeat, [x0, o.troughTop - 4e-4, zt0 + 2e-4], [x1, o.troughTop - 4e-4, zt0 + 2e-4], 9e-4);
  } else {
    s.add(p.ss, box(x1 - x0, 12e-4, zt1 - zt0), [w / 2, ty - 6e-4, (zt0 + zt1) / 2]);
    s.add(p.ss, box(x1 - x0, o.troughTop - ty, 12e-4), [w / 2, (o.troughTop + ty) / 2, zt0 + 6e-4]);
    s.add(p.ss, box(x1 - x0, NOSE[0] - ty, 12e-4), [w / 2, (NOSE[0] + ty) / 2, zt1 - 6e-4]);
  }
  s.add(p.ss, cyl(s, NOSE[2], w - 4e-3, "x", 28), [w / 2, NOSE[0], NOSE[1]]);
  if (s.fine(2)) for (const [x, sx] of [[2e-3, -1], [w - 2e-3, 1]]) s.add(p.ss, ball(s, NOSE[2], 24, Math.PI / 2), [x, NOSE[0], NOSE[1]], [0, 0, -sx * Math.PI / 2], [1, 0.15, 1]);
  const py1 = NOSE[0] - 8e-3;
  if (s.fine(1) && o.holes.length) {
    const sp = new THREE6.Shape();
    rectPath(sp, w - 32e-4, py1 - legH, 0, w / 2, (py1 + legH) / 2);
    sp.holes.push(...o.holes);
    s.add(p.ss, plate(s, sp, 12e-4, 0, 16), [0, 0, zf - 12e-4]);
  } else s.add(p.ss, box(w - 32e-4, py1 - legH, 12e-4), [w / 2, (py1 + legH) / 2, zf - 6e-4]);
  if (s.fine(2)) for (const sx of [0.018, w - 0.018]) for (const sy of [legH + 0.018, py1 - 0.016]) screw(s, p.ssBright, [sx, sy, zf], 26e-4);
}
function griddle() {
  return (s, e) => {
    const p = palette();
    const { w } = e;
    const legH = 0.102;
    const top = e.platenHeightM ?? 0.305;
    const bot = top - 0.0254;
    const zf = -0.032;
    const zp0 = -0.084;
    const zp1 = -0.7;
    const n = Math.max(1, Math.round(w / 0.3048));
    const sec = w / n;
    const R = sec * 0.22;
    const by = 0.226;
    const tr = 0.0125;
    const ky = 0.228;
    const dw = Math.min(0.3, w * 0.4);
    const dx0 = 0.028;
    const dy0 = 0.114;
    const dh = 0.05;
    const holes = [];
    holes.push(rectPath(new THREE6.Path(), dw - 0.01, dh - 8e-3, 2e-3, dx0 + dw / 2, dy0 + dh / 2, true));
    const sight = (i) => sec * (i + 0.5) + R;
    for (let i = 0; i < n; i++) holes.push(circleHole(sight(i), ky, 75e-4));
    const drainX = dx0 + 0.04;
    counterShell(s, e, { legH, zf, sideTop: top - 8e-4, splashBase: top, splashX: 22e-4, zTop0: zp0, zTop1: zp1, yS: 0.3775, troughY: 0.2585, troughTop: bot + 3e-3, drainX, holes });
    const pw = w - 36e-4;
    const pd = zp0 - zp1;
    const pg = s.fine(1) ? rbox(s, pw, top - bot, pd, 16e-4) : box(pw, top - bot, pd);
    mapUV(pg, (x, _y, z, _nx, ny) => ny > 0.7 ? [x / pw + 0.5, Math.max(0.012, 0.5 - z / pd)] : [x / pw + 0.5 - z * 0.2, 2e-3]);
    s.add(seasonedPlate(n), pg, [w / 2, (top + bot) / 2, (zp0 + zp1) / 2]);
    const knobs = [];
    for (let i = 0; i < n; i++) {
      const kx = sec * (i + 0.5) - R;
      knobs.push(valveKnob(s, `knob_${i}`, [kx, ky, zf]));
      dialPlate(s, "griddle", [kx, ky, zf], 0.035);
      if (s.fine(1)) s.add(p.ssBright, torus(s, 88e-4, 15e-4, "z", Math.PI * 2, 20, 6), [sight(i), ky, zf + 6e-4]);
    }
    ratingPlate(s, "gas", [w - 0.075, dy0 + 0.026, zf], 0.08, 0.05);
    const ports = [];
    const zA = -0.118;
    const zB = -0.6;
    for (let i = 0; i < n; i++) {
      const cx = sec * (i + 0.5);
      if (s.fine(1)) {
        s.add(p.ssHeat, cyl(s, tr, zA - zB, "z", 14), [cx - R, by, (zA + zB) / 2]);
        s.add(p.ssHeat, cyl(s, tr, zA + 0.02 - zB, "z", 14), [cx + R, by, (zA + 0.02 + zB) / 2]);
        s.add(p.ssHeat, torus(s, R, tr, "y", Math.PI, 24, 10), [cx - 0, by, zB]);
        s.add(p.ssHeat, cyl(s, tr, 0.04, "z", 14, 0.019), [cx - R, by, zA + 0.02]);
        s.add(p.ssDull, cyl(s, 0.021, 15e-4, "z", 16), [cx - R, by, zA + 0.041]);
        s.add(p.brass, rbox(s, 0.026, 0.028, 0.026, 2e-3), [cx - R, ky, zf - 0.016]);
        s.add(p.brass, cyl(s, 4e-3, 0.022, "z", 8), [cx - R, by, zA + 0.05]);
        if (s.fine(2)) {
          s.add(p.ssBright, pipe(s, [[cx - R + 0.012, 0.16, zf - 0.03], [cx + R, 0.16, zf - 0.03], [cx + R, by - 4e-3, zf - 0.03]], 18e-4, 8e-3, 6));
          s.add(p.ssBright, cyl(s, 35e-4, 0.012, "y", 10), [cx + R, by, zf - 0.03]);
        }
      }
      ports.push(...zLinePorts(i, by + tr, cx - R, zA + 0.01, zB, portCount(s, 14), 0.25), ...zLinePorts(i, by + tr, cx + R, zA + 0.03, zB, portCount(s, 13), 0.25));
      const nb = portCount(s, 6);
      for (let k = 1; k < nb; k++) {
        const a = k / nb * Math.PI;
        ports.push({ at: [cx + R * Math.cos(a), by + tr, zB - R * Math.sin(a)], dir: [0, 1, 0], burner: i });
      }
    }
    for (let i = 0; i < n; i++)
      for (const dx of [-2e-3, 2e-3]) ports.push({ at: [sight(i) + dx, by + 6e-3, zf - 0.03], dir: [dx * 40, 0.5, -1], burner: n });
    if (s.fine(2)) s.add(p.enamel, cyl(s, 0.0105, w - 0.1, "x", 12), [w / 2, 0.165, zf - 0.03]);
    if (s.fine(1)) s.add(p.ssHeat, box(w - 0.01, 12e-4, zA - zp1 + 0.03), [w / 2, 0.186, (zA + zp1) / 2 - 0.015]);
    const dr = s.joint("grease_drawer", [dx0, dy0, zf]);
    dr.add(p.ss, sheet(dr, dw, dh + 2e-3, 16e-4, 8e-4), [dw / 2, dh / 2, 8e-4]);
    pullHandle0(dr, [dw / 2, dh / 2, 16e-4], Math.min(0.1, dw * 0.5));
    const dd = 0.3;
    if (s.fine(2)) {
      dr.add(p.ssDull, drawnPan(dr, dw - 0.016, dd, dh - 8e-3, 8e-3, 8e-3, 1e-3, 25e-4), [dw / 2, dh - 5e-3, -dd / 2 - 3e-3]);
      dr.add(p.griddle, rbox(dr, dw * 0.45, 2e-3, dd * 0.35, 9e-4), [dw * 0.4, 42e-4, -dd * 0.7]);
    } else if (s.fine(1)) {
      dr.add(p.ssDull, box(dw - 0.016, 1e-3, dd), [dw / 2, 2e-3, -dd / 2]);
      for (const sx of [8e-3, dw - 8e-3]) dr.add(p.ssDull, box(1e-3, dh - 0.01, dd), [sx, dh / 2 - 3e-3, -dd / 2]);
      dr.add(p.ssDull, box(dw - 0.016, dh - 0.01, 1e-3), [dw / 2, dh / 2 - 3e-3, -dd]);
      dr.add(p.griddle, box(dw - 0.02, 4e-3, dd - 0.01), [dw / 2, 45e-4, -dd / 2]);
    }
    return (b) => {
      const g = gasHooks(b, ports, n, 0.02, knobs);
      const rest = [dx0, dy0, zf];
      g.open = (f) => slideJoint(b.joints.get("grease_drawer"), "z", f * 0.24, rest);
      return g;
    };
  };
}
function pullHandle0(s, at, len) {
  const p = palette();
  const h = len / 2;
  s.at(at, [0, 0, 0], () => {
    s.add(p.ssBright, pipe(s, [[-h, 0, 0], [-h, 0, 0.016], [h, 0, 0.016], [h, 0, 0]], 55e-4, 8e-3, 10));
    if (s.fine(2)) for (const x of [-h, h]) s.add(p.ssBright, cyl(s, 8e-3, 3e-3, "z", 14), [x, 0, 15e-4]);
  });
}
function barSection(s, bw, bh) {
  const hw = bw / 2;
  const half = s.fine(2) ? [[0, 0], [hw * 0.2, -bh * 0.015], [hw * 0.36, -bh * 0.06], [hw * 0.5, -bh * 0.12], [hw * 0.7, -bh * 0.2], [hw * 0.9, -bh * 0.27], [hw, -bh * 0.34], [hw * 0.94, -bh * 0.44], [hw * 0.66, -bh * 0.68], [hw * 0.4, -bh * 0.9], [hw * 0.18, -bh * 0.98], [0, -bh]] : [[0, 0], [hw * 0.42, -bh * 0.08], [hw, -bh * 0.34], [hw * 0.45, -bh * 0.9], [0, -bh]];
  const left = half.slice(1).map(([x, y]) => [-x, y]);
  const right = half.slice(1, -1).reverse();
  return [half[0], ...left, ...right];
}
function barAlongZ(sec, len) {
  const rows = [0, -len].map((z) => sec.map(([x, y]) => new THREE6.Vector3(x, y, z)));
  const side = gridMesh(rows, false, true);
  const n = sec.length;
  let cy = 0;
  for (const [, y] of sec) cy += y / n;
  const cap = (z, front) => {
    const pos = new Float32Array((n + 1) * 3);
    sec.forEach(([x, y], i) => pos.set([x, y, z], i * 3));
    pos.set([0, cy, z], n * 3);
    const idx = [];
    for (let i = 0; i < n; i++) front ? idx.push(n, i, (i + 1) % n) : idx.push(n, (i + 1) % n, i);
    const g = new THREE6.BufferGeometry();
    g.setAttribute("position", new THREE6.BufferAttribute(pos, 3));
    g.setAttribute("uv", new THREE6.BufferAttribute(new Float32Array((n + 1) * 2), 2));
    g.setIndex(idx);
    g.computeVertexNormals();
    return g;
  };
  return mergeGeometries2([side, cap(0, true), cap(-len, false)], false);
}
var charbroiler = (s, e) => {
  const p = palette();
  const { w } = e;
  const legH = 0.102;
  const zf = -0.032;
  const zg0 = -0.072;
  const zg1 = -0.698;
  const yf = 0.318;
  const yb = 0.336;
  const n = Math.max(1, Math.round(w / 0.152));
  const sec = (w - 4e-3) / n;
  const by = 0.254;
  const br = 0.013;
  const ky = 0.236;
  const panY0 = 0.114;
  const panH = 0.04;
  const pw = Math.min(w - 0.12, w * 0.86);
  const px0 = (w - pw) / 2;
  const holes = [rectPath(new THREE6.Path(), pw - 0.01, panH - 6e-3, 2e-3, w / 2, panY0 + panH / 2, true)];
  counterShell(s, e, { legH, zf, sideTop: 0.305, splashBase: 0.305, splashX: 22e-4, zTop0: -0.078, zTop1: zg1 - 2e-3, yS: 0.3775, troughY: 0.262, troughTop: 0.303, drainX: 0.06, holes });
  const [radMap, radTint] = radiantMaps();
  const glow = heatMaterial(16777215, radMap, radTint, 0.55, 0.55);
  const iron = castGrate2();
  const L2 = zg0 - zg1;
  const slope = Math.atan2(yb - yf, L2);
  for (const [zz, yy, fwd] of [[zg0 - 0.02, yf - 0.03, 1], [zg1 + 0.012, yb - 0.03, -1]]) {
    s.add(p.ssHeat, sheet(s, w - 32e-4, 3e-3, 0.025), [w / 2, yy - 15e-4, zz]);
    s.add(p.ssHeat, sheet(s, w - 32e-4, 0.025, 3e-3), [w / 2, yy - 0.014, zz + fwd * 0.011]);
  }
  const knobs = [];
  const ports = [];
  const nb = 5;
  const bw = 0.019;
  const bh = 0.021;
  const bar2 = s.fine(1) ? barSection(s, bw, bh) : null;
  for (let i = 0; i < n; i++) {
    const cx = 2e-3 + sec * (i + 0.5);
    const gw = sec - 4e-3;
    s.at([cx, yf, zg0], [slope, 0, 0], () => {
      const pitch = (gw - bw) / (nb - 1);
      for (let k = 0; k < nb; k++) {
        const x = -gw / 2 + bw / 2 + k * pitch;
        if (bar2) s.add(iron, barAlongZ(bar2, L2), [x, 0, 0]);
        else s.add(iron, box(bw, 0.02, L2), [x, -0.01, -L2 / 2]);
      }
      for (const zz of [6e-3, L2 / 2, L2 - 6e-3]) s.add(iron, sheet(s, gw, 0.011, zz === L2 / 2 ? 0.016 : 0.012, 3e-3), [0, zz === L2 / 2 ? -0.024 : -0.0105, -zz]);
      if (s.fine(2)) {
        s.add(iron, rbox(s, 0.03, 8e-3, 0.02, 2e-3), [0, -4e-3, -L2 - 4e-3], [0.5, 0, 0]);
        for (const sx of [-1, 1]) s.add(iron, rbox(s, 4e-3, 0.012, 0.016, 15e-4), [sx * (gw / 2 - 2e-3), -0.026, -L2 / 2]);
      }
    });
    const ry = 0.284;
    const hw = 0.058;
    const gap = 45e-4;
    const rl = L2 - 0.03;
    const rz = (zg0 + zg1) / 2;
    if (s.fine(1)) {
      s.at([cx, ry, rz], [0, Math.PI / 2, 0], () => {
        const legL = [[-hw - 8e-3, -0.0262], [-hw, -0.026], [-hw, -0.026], [-gap - 12e-4, -8e-4], [-gap, 0]];
        const legR = legL.map(([x, y]) => [-x, y]);
        s.add(glow, sweepX(legL, -rl / 2, rl / 2, true));
        s.add(glow, sweepX(legR, -rl / 2, rl / 2));
        if (s.fine(2)) {
          const under = (q) => q.map(([x, y]) => [x * 0.985, y - 12e-4]);
          s.add(glow, sweepX(under(legL), -rl / 2, rl / 2));
          s.add(glow, sweepX(under(legR), -rl / 2, rl / 2, true));
        }
      });
      if (s.fine(2)) for (let k = 0; k < 9; k++) s.add(glow, mapUV(box(gap * 2 + 2e-3, 14e-4, 8e-3), () => [0.5, 0.98]), [cx, ry - 8e-4, rz - rl / 2 + (k + 0.5) * rl / 9]);
    } else for (const sx of [-1, 1]) s.add(glow, box(Math.hypot(hw - gap, 0.026), 14e-4, rl), [cx + sx * (gap + (hw - gap) / 2), ry - 0.013, rz], [0, 0, -sx * Math.atan2(0.026, hw - gap)]);
    if (s.fine(1)) for (const zz of [rz + rl / 2, rz - rl / 2]) s.add(p.ssHeat, box(hw * 2 + 0.01, 4e-3, 3e-3), [cx, ry - 0.028, zz]);
    if (s.fine(1)) {
      s.add(iron, cyl(s, br, 0.57, "z", 14), [cx, by, -0.385]);
      s.add(iron, cyl(s, br, 0.03, "z", 14, 0.018), [cx, by, -0.085]);
      s.add(p.ssDull, cyl(s, 0.02, 15e-4, "z", 16), [cx, by, -0.069]);
      s.add(p.brass, rbox(s, 0.026, 0.03, 0.026, 2e-3), [cx, ky, zf - 0.016]);
      s.add(p.brass, pipe(s, [[cx, ky, zf - 0.028], [cx, ky, -0.064], [cx, by, -0.072]], 4e-3, 6e-3, 8));
    }
    ports.push(...zLinePorts(i, by + br - 2e-3, cx, -0.1, -0.66, portCount(s, 18), 0.05));
    knobs.push(valveKnob(s, `knob_${i}`, [cx, ky, zf]));
    dialPlate(s, "gas", [cx, ky, zf], 0.034);
  }
  if (s.fine(1)) s.add(p.enamel, cyl(s, 0.0105, w - 0.06, "x", 12), [w / 2, 0.178, zf - 0.03]);
  ratingPlate(s, "gas", [w, 0.2, -0.36], 0.08, 0.05, [0, Math.PI / 2, 0]);
  const dd = 0.56;
  const pan = s.joint("grease_pan", [px0, panY0, zf]);
  pan.add(p.ss, sheet(pan, pw, panH + 2e-3, 16e-4, 8e-4), [pw / 2, panH / 2, 8e-4]);
  pullHandle0(pan, [pw / 2, panH / 2, 16e-4], 0.12);
  if (s.fine(2)) {
    pan.add(p.ssDull, drawnPan(pan, pw - 0.012, dd, panH - 6e-3, 0.012, 0.01, 1e-3, 3e-3), [pw / 2, panH - 4e-3, -dd / 2 - 3e-3]);
    pan.add(p.water, new THREE6.PlaneGeometry(pw - 0.034, dd - 0.024).rotateX(-Math.PI / 2), [pw / 2, 0.018, -dd / 2 - 3e-3]);
  } else if (s.fine(1)) {
    pan.add(p.ssDull, box(pw - 0.016, 1e-3, dd), [pw / 2, 2e-3, -dd / 2]);
    for (const sx of [8e-3, pw - 8e-3]) pan.add(p.ssDull, box(1e-3, panH - 0.01, dd), [sx, panH / 2 - 3e-3, -dd / 2]);
    pan.add(p.ssDull, box(pw - 0.016, panH - 0.01, 1e-3), [pw / 2, panH / 2 - 3e-3, -dd]);
    pan.add(p.water, box(pw - 0.02, 0.012, dd - 0.01), [pw / 2, 9e-3, -dd / 2]);
  }
  return (b) => {
    const g = gasHooks(b, ports, n, 0.045, knobs);
    const rest = [px0, panY0, zf];
    g.glows = [glow];
    g.open = (f) => slideJoint(b.joints.get("grease_pan"), "z", clamp01(f) * 0.6 * dd, rest);
    g.set = (name, v) => {
      if (name === "heat") setRedHeat(glow, v, 1.7);
    };
    return g;
  };
};
function fryBasket(s, bw, bd, bh, ledge) {
  const p = palette();
  const m = p.chrome;
  const [hx, r] = [bw / 2, 28e-4];
  const rim = (y, rr) => s.add(m, pipe(s, [[-hx, y, 0], [hx, y, 0], [hx, y, -bd], [-hx, y, -bd], [-hx, y, 0], [hx * 0.2, y, 0]], rr, 0.012, 8));
  rim(0, r);
  rim(-bh, r * 0.9);
  for (const [x, z] of [[-hx, 0], [hx, 0], [-hx, -bd], [hx, -bd]]) s.add(m, cyl(s, r * 0.85, bh, "y", 8), [x, -bh / 2, z]);
  if (s.fine(1)) {
    const pitch = s.fine(2) ? 9e-3 : 0.02;
    const wr = s.fine(2) ? 9e-4 : 12e-4;
    wireGrid(s, m, bw, bh, pitch, wr, [0, -bh / 2, 0]);
    wireGrid(s, m, bw, bh, pitch, wr, [0, -bh / 2, -bd]);
    for (const sx of [-1, 1]) wireGrid(s, m, bd, bh, pitch, wr, [sx * hx, -bh / 2, -bd / 2], [0, Math.PI / 2, 0]);
    wireGrid(s, m, bw, bd, pitch, wr, [0, -bh, -bd / 2], [-Math.PI / 2, 0, 0]);
    for (const sx of [-0.5, 0.5]) s.add(m, cyl(s, r * 0.8, bd, "z", 8), [sx * hx, -bh - r, -bd / 2]);
  }
  const gy = ledge + 0.04;
  for (const sx of [-1, 1]) s.add(m, pipe(s, [[sx * 0.024, -0.02, 1e-3], [sx * 0.024, 0, 2e-3], [sx * 0.014, ledge + 0.012, 2e-3], [sx * 7e-3, gy, 0.045], [sx * 7e-3, gy, 0.07]], 32e-4, 0.02, 10));
  s.add(p.ssBright, cyl(s, 0.0135, 9e-3, "z", 16), [0, gy, 0.066]);
  s.add(p.bakelite, lathe(s, [
    [0, 0],
    [0.0125, 0],
    [0.0135, 0.02],
    [0.0128, 0.05],
    [0.0118, 0.058],
    [6e-3, 0.062],
    [0, 0.062]
  ], 24).rotateX(Math.PI / 2), [0, gy, 0.07]);
  if (s.fine(2)) for (let k = 0; k < 5; k++) s.add(p.bakelite, torus(s, 0.0136, 12e-4, "z", Math.PI * 2, 16, 4), [0, gy, 0.078 + k * 7e-3]);
  for (const sx of [-1, 1]) s.add(m, pipe(s, [[sx * hx * 0.62, -0.03, 1e-3], [sx * hx * 0.62, ledge + 25e-4, 2e-3], [sx * hx * 0.62, ledge + 25e-4, 0.03]], 24e-4, 6e-3, 8));
  for (const sx of [-1, 1]) s.add(m, pipe(s, [[sx * hx * 0.55, -0.025, -bd], [sx * hx * 0.55, 0.02, -bd], [sx * hx * 0.55, 0.022, -bd - 0.016], [sx * hx * 0.55, 4e-3, -bd - 0.02]], 25e-4, 6e-3, 8));
}
var fryer = (s, e) => {
  const p = palette();
  const { w, d, h } = e;
  const legH = 0.152;
  const deck = 0.9;
  const zf = -0.03;
  const back = -d;
  const [px0, px1, pz0, pz1, pyB] = [0.037, w - 0.037, -0.125, -0.515, 0.575];
  const oilY = 0.78;
  const tubeY = 0.605;
  const doorY0 = 0.17;
  const doorY1 = 0.7;
  for (const lx of [0.045, w - 0.045])
    for (const lz of [zf - 0.05, back + 0.05]) {
      bulletLeg(s, lx, lz, legH + 2e-3, 0.02);
      s.add(p.ssDull, sheet(s, 0.055, 5e-3, 0.055, 1e-3), [lx, legH - 25e-4, lz]);
    }
  const bodyD = zf - back;
  const sk = 16e-4;
  for (const sx of [sk / 2, w - sk / 2]) s.add(p.ss, sheet(s, sk, deck - sk - legH, bodyD, 6e-4), [sx, (deck - sk + legH) / 2, (zf + back) / 2]);
  s.add(p.ssDull, box(w - 2 * sk, deck - legH - 2 * sk, sk), [w / 2, (deck + legH) / 2, back + sk / 2]);
  s.add(p.ssDull, box(w - 2 * sk, sk, bodyD - 2 * sk), [w / 2, legH + sk / 2, (zf + back) / 2]);
  for (const sx of [sk + 6e-3, w - sk - 6e-3]) s.add(p.ss, sheet(s, 0.012, doorY1 - doorY0, sk, 5e-4), [sx, (doorY1 + doorY0) / 2, zf - sk / 2]);
  s.add(p.ss, box(w - 2 * sk, doorY0 - legH, sk), [w / 2, (doorY0 + legH) / 2, zf - sk / 2]);
  const panY1 = deck - 0.014;
  s.add(p.ss, box(w - 2 * sk, panY1 - doorY1, sk), [w / 2, (panY1 + doorY1) / 2, zf - sk / 2]);
  s.add(p.ss, cyl(s, 0.012, w, "x", 24), [w / 2, deck - 0.012, zf - 6e-3]);
  s.add(p.ss, sheet(s, w, 16e-4, pz0 - zf + 6e-3), [w / 2, deck - 8e-4, (pz0 + zf - 6e-3) / 2]);
  s.add(p.ss, sheet(s, w, 16e-4, pz1 - back), [w / 2, deck - 8e-4, (pz1 + back) / 2]);
  for (const [x0, x1] of [[0, px0], [px1, w]]) s.add(p.ss, sheet(s, x1 - x0, 16e-4, pz0 - pz1), [(x0 + x1) / 2, deck - 8e-4, (pz0 + pz1) / 2]);
  if (s.fine(1)) {
    for (const z of [pz0, pz1]) s.add(p.ss, cyl(s, 3e-3, px1 - px0, "x", 8), [w / 2, deck - 3e-3, z]);
    for (const x of [px0, px1]) s.add(p.ss, cyl(s, 3e-3, pz0 - pz1, "z", 8), [x, deck - 3e-3, (pz0 + pz1) / 2]);
  }
  const potTop = deck - 16e-4;
  for (const x of [px0 - 1e-3, px1 + 1e-3]) s.add(p.ss, box(2e-3, potTop - pyB, pz0 - pz1), [x, (potTop + pyB) / 2, (pz0 + pz1) / 2]);
  for (const z of [pz0 + 1e-3, pz1 - 1e-3]) s.add(p.ss, box(px1 - px0 + 4e-3, potTop - pyB + 0.02, 2e-3), [w / 2, (potTop + pyB - 0.02) / 2, z]);
  const vw = (px1 - px0) / 2;
  const va = Math.atan2(0.02, vw);
  for (const sx of [-1, 1]) s.add(p.ss, box(Math.hypot(vw, 0.02), 2e-3, pz0 - pz1), [w / 2 + sx * vw / 2, pyB - 0.01, (pz0 + pz1) / 2], [0, 0, sx * va]);
  {
    const loop = loopRR(px0, px1, pz1, pz0, 4e-3, s.fine(2) ? 3 : 1);
    if (s.fine(1)) {
      const men = s.fine(2) ? [[0, 26e-4], [6e-4, 16e-4], [18e-4, 8e-4], [36e-4, 3e-4], [65e-4, 0]] : [[0, 22e-4], [3e-3, 4e-4], [65e-4, 0]];
      s.add(fryOil(), sweepLoop(loop, men.map(([i, y]) => [i, oilY + y]), true));
      s.add(fryOil(), loopCap(loop, oilY, 65e-4));
    } else s.add(fryOil(), loopCap(loop, oilY, 0));
  }
  const tubes = 4;
  const tx = (k) => px0 + (px1 - px0) * (k + 0.5) / tubes;
  for (let k = 0; k < tubes; k++) {
    const tl = pz0 - pz1 + 0.045;
    const tube2 = lathe(s, [[0.026, 0], [0.03, 0], [0.03, tl], [0.026, tl], [0.026, 0]], 20).rotateX(Math.PI / 2);
    s.add(p.ssHeat, tube2, [tx(k), tubeY, pz1 - 0.015], void 0, [0.82, 1, 1]);
    if (s.fine(1)) s.add(p.ssHeat, torus(s, 0.03, 4e-3, "z", Math.PI * 2, 20, 6), [tx(k), tubeY, pz0 + 0.03], void 0, [0.82, 1, 1]);
  }
  if (s.fine(1)) {
    wireGrid(s, p.ssDull, px1 - px0 - 4e-3, pz0 - pz1 - 0.01, 0.03, 18e-4, [w / 2, 0.641, (pz0 + pz1) / 2], [-Math.PI / 2, 0, 0]);
    for (const z of [pz0 - 0.01, pz1 + 0.01]) s.add(p.ssDull, box(px1 - px0 - 4e-3, 0.012, 3e-3), [w / 2, 0.636, z]);
  }
  const [fx0, fx1, fz0, fz1] = [0.06, w - 0.06, -0.635, back + 0.012];
  const fTop = 1.105;
  s.add(p.ss, sheet(s, fx1 - fx0, fTop - deck, 16e-4), [(fx0 + fx1) / 2, (fTop + deck) / 2, fz0]);
  s.add(p.ss, sheet(s, fx1 - fx0, fTop - deck, 16e-4), [(fx0 + fx1) / 2, (fTop + deck) / 2, fz1]);
  for (const x of [fx0, fx1]) s.add(p.ss, sheet(s, 16e-4, fTop - deck, fz0 - fz1 - 16e-4), [x, (fTop + deck) / 2, (fz0 + fz1) / 2]);
  s.add(p.enamel, box(fx1 - fx0 - 4e-3, 2e-3, fz0 - fz1 - 4e-3), [(fx0 + fx1) / 2, fTop - 0.012, (fz0 + fz1) / 2]);
  if (s.fine(1)) for (let i = 0; i < 6; i++) s.add(p.ss, sheet(s, 6e-3, 3e-3, fz0 - fz1), [fx0 + (fx1 - fx0) * (i + 0.5) / 6, fTop - 15e-4, (fz0 + fz1) / 2]);
  s.add(p.ss, sheet(s, fx1 - fx0 + 0.02, 16e-4, 0.07), [(fx0 + fx1) / 2, h - 0.026, (fz0 + fz1) / 2 - 6e-3], [-0.62, 0, 0]);
  for (const x of [fx0 - 8e-3, fx1 + 8e-3]) s.add(p.ss, sheet(s, 16e-4, 0.05, 0.05), [x, fTop + 6e-3, (fz0 + fz1) / 2 + 6e-3]);
  const [rodY, rodZ] = [0.98, -0.5];
  s.add(p.ssBright, pipe(s, [[0.02, rodY + 0.02, rodZ], [0.02, rodY, rodZ], [w - 0.02, rodY, rodZ], [w - 0.02, rodY + 0.02, rodZ]], 55e-4, 8e-3, 10));
  for (const x of [0.1, w - 0.1]) s.add(p.ss, sheet(s, 4e-3, 0.022, fz0 - rodZ + 0.012, 1e-3), [x, rodY + 4e-3, (fz0 + rodZ) / 2 - 4e-3], [-0.12, 0, 0]);
  const ky = (doorY1 + panY1) / 2;
  knob(s, p.bakelite, p.ssBright, [w / 2, ky, zf], 0.022);
  dialPlate(s, "fryer", [w / 2, ky, zf], 0.036);
  if (s.fine(2)) for (const sx of [0.02, w - 0.02]) screw(s, p.ssBright, [sx, ky, zf], 26e-4);
  if (s.fine(2)) {
    s.add(p.ssBright, cyl(s, 9e-3, 3e-3, "z", 18), [0.06, ky, zf + 15e-4]);
    s.add(redCap(), lathe(s, [[0, 0], [72e-4, 0], [72e-4, 6e-3], [6e-3, 95e-4], [0, 0.0105]], 18).rotateX(Math.PI / 2), [0.06, ky, zf + 3e-3]);
    s.add(p.ssBright, cyl(s, 65e-4, 3e-3, "z", 16), [w - 0.06, ky, zf + 15e-4]);
    s.add(p.bakelite, cyl(s, 42e-4, 5e-3, "z", 14), [w - 0.06, ky, zf + 4e-3]);
  }
  const ports = [];
  for (let k = 0; k < tubes; k++) {
    if (s.fine(1)) {
      s.add(p.castIron, cyl(s, 95e-4, 0.026, "z", 14), [tx(k), tubeY, pz0 + 0.046]);
      s.add(p.castIron, pipe(s, [[tx(k), tubeY - 0.065, pz0 + 0.05], [tx(k), tubeY, pz0 + 0.05], [tx(k), tubeY, pz0 + 0.056]], 6e-3, 0.012, 8));
    }
    const np = portCount(s, 6);
    for (let i = 0; i < np; i++) {
      const a = i / np * Math.PI * 2;
      ports.push({ at: [tx(k) + Math.cos(a) * 65e-4, tubeY + Math.sin(a) * 65e-4, pz0 + 0.032], dir: [Math.cos(a) * 0.3, Math.sin(a) * 0.3, -1], burner: 0 });
    }
  }
  ports.push({ at: [tx(0) - 0.022, tubeY - 0.012, pz0 + 0.04], dir: [0.4, 0.3, -1], burner: 1 });
  let gasKnob = "gas_valve_knob";
  if (s.fine(1)) {
    s.add(p.enamel, cyl(s, 0.011, px1 - px0, "x", 12), [w / 2, tubeY - 0.065, pz0 + 0.05]);
    const [gx, gy, gz] = [0.1, 0.46, -0.16];
    s.add(p.alu, rbox(s, 0.08, 0.05, 0.05, 4e-3), [gx, gy, gz]);
    s.add(p.alu, rbox(s, 0.03, 0.03, 0.03, 3e-3), [gx, gy + 0.035, gz]);
    s.add(p.enamel, pipe(s, [[gx - 0.04, gy, gz], [0.03, gy, gz], [0.03, gy, back + 0.05], [0.03, 0.2, back + 0.05]], 0.011, 0.03, 12));
    s.add(p.enamel, pipe(s, [[gx + 0.04, gy, gz], [gx + 0.07, gy, gz], [gx + 0.07, tubeY - 0.065, gz], [gx + 0.07, tubeY - 0.065, pz0 + 0.05]], 9e-3, 0.025, 12));
    if (s.fine(2)) s.add(p.copper, pipe(s, [[gx, gy + 0.025, gz + 0.025], [gx, gy + 0.08, gz + 0.06], [tx(0) - 0.022, tubeY - 0.03, pz0 + 0.06], [tx(0) - 0.022, tubeY - 0.014, pz0 + 0.045]], 22e-4, 0.02, 6));
    const gk = s.joint("gas_valve_knob", [gx, gy + 0.05, gz], [-Math.PI / 2, 0, 0]);
    gk.add(p.bakelite, cyl(gk, 0.018, 0.016, "z", 20), [0, 0, 8e-3]);
    gk.add(p.bakelite, rbox(gk, 8e-3, 0.034, 0.014, 2e-3), [0, 0, 0.022]);
    ratingPlate(s, "gas", [w - 16e-4, 0.42, -0.25], 0.08, 0.05, [0, -Math.PI / 2, 0]);
    s.add(p.ss, pipe(s, [[w / 2, pyB - 0.012, pz0 - 0.02], [w / 2, pyB - 0.04, pz0 - 0.02], [w / 2, pyB - 0.04, -0.07], [w / 2, 0.42, -0.07]], 0.016, 0.03, 14));
    s.add(p.brass, rbox(s, 0.05, 0.045, 0.05, 6e-3), [w / 2, 0.4, -0.07]);
    s.add(p.ssBright, cyl(s, 0.016, 0.03, "y", 14), [w / 2, 0.365, -0.07]);
    s.add(p.bakelite, rbox(s, 0.016, 0.01, 0.13, 4e-3), [w / 2 + 0.03, 0.405, -0.07 + 0.01], [0, -0.9, 0]);
  } else gasKnob = "";
  const dw = w - 8e-3;
  const dh = doorY1 - doorY0 - 4e-3;
  const door = s.joint("front_door", [4e-3, doorY0 + 2e-3, zf]);
  door.add(p.ss, rbox(door, dw, dh, 0.018, 3e-3), [dw / 2, dh / 2, 9e-3]);
  if (s.fine(1)) {
    door.add(p.ss, sheet(door, dw - 0.05, dh - 0.06, 12e-4, 3e-3), [dw / 2, dh / 2, 0.0184]);
    door.add(p.ssDull, sheet(door, dw - 0.03, dh - 0.03, 2e-3), [dw / 2, dh / 2, -8e-4]);
    for (const y of [0.04, dh - 0.04]) door.add(p.ssBright, cyl(door, 5e-3, 0.05, "y", 12), [-1e-3, y, 4e-3]);
  }
  door.add(p.ssBright, pipe(door, [[dw - 0.028, dh * 0.3, 0.018], [dw - 0.028, dh * 0.3, 0.0265], [dw - 0.028, dh * 0.62, 0.0265], [dw - 0.028, dh * 0.62, 0.018]], 55e-4, 6e-3, 10));
  const bw = (px1 - px0 - 0.012) / 2;
  const [bd, bh] = [0.33, 0.135];
  const downY = 0.79;
  const downZ = pz0 - 0.01;
  const bx2 = [px0 + 4e-3 + bw / 2, px1 - 4e-3 - bw / 2];
  const names = ["basket_left_lift", "basket_right_lift"];
  for (let i = 0; i < 2; i++) fryBasket(s.joint(names[i], [bx2[i], downY, downZ]), bw, bd, bh, deck - downY);
  const hookZ = bd + 0.0105;
  const hung = [rodY + 55e-4 + 25e-4 - 0.021, rodZ + hookZ];
  return (b) => {
    const lift = [0, 0];
    const flames = new FlameSet(ports, 0.03);
    b.group.add(flames.mesh);
    flames.setAll(0);
    flames.setFlow(1, 0.12);
    if (gasKnob) {
      const set = flames.setFlow.bind(flames);
      flames.setFlow = (i, f) => {
        set(i, f);
        if (i === 0) turnJoint(b.joints.get(gasKnob), "z", valveAngle(f));
      };
    }
    const pose = (i) => {
      const j = b.joints.get(names[i]);
      if (!j) return;
      const t = lift[i];
      const a = smooth2(0, 0.65, t);
      const c = smooth2(0.85, 1, t);
      const y = downY + (rodY + 0.03 - downY) * a - (rodY + 0.03 - hung[0]) * c;
      const z = downZ + (hung[1] - downZ) * smooth2(0.65, 0.85, t);
      j.position.set(bx2[i], y, z);
      turnJoint(j, "x", -0.12 * Math.sin(Math.PI * smooth2(0.05, 0.75, t)));
    };
    const bub = bx2.map((x) => new Bubbles(oilFoam(), s.fine(2) ? 70 : 30, [x, oilY + 5e-4, downZ - bd / 2], bw - 0.012, bd - 0.02, 45e-4));
    for (const q of bub) b.group.add(q.mesh);
    return {
      flames,
      burners: 1,
      open: (f) => turnJoint(b.joints.get("front_door"), "y", -f * 1.9),
      set: (name, v) => {
        const k = name === "lift_l" ? 0 : name === "lift_r" ? 1 : -1;
        if (k < 0) return;
        lift[k] = Math.min(1, Math.max(0, v));
        pose(k);
      },
      tick: (t, _dt, load) => {
        flames.tick(t);
        for (let i = 0; i < 2; i++) bub[i].tick(t, (1 - smooth2(0.05, 0.3, lift[i])) * (0.35 + 0.65 * load));
      }
    };
  };
};
var spillTex = null;
function spillTexture() {
  if (spillTex) return spillTex;
  const [c, x] = canvas2d(128, 256);
  const gv = x.createLinearGradient(0, 0, 0, 126);
  gv.addColorStop(0, "rgba(255,255,255,1)");
  gv.addColorStop(0.3, "rgba(255,255,255,0.5)");
  gv.addColorStop(1, "rgba(255,255,255,0)");
  x.fillStyle = gv;
  x.fillRect(0, 0, 128, 126);
  x.globalCompositeOperation = "destination-in";
  const gh = x.createLinearGradient(0, 0, 128, 0);
  gh.addColorStop(0, "rgba(0,0,0,0)");
  gh.addColorStop(0.18, "rgba(0,0,0,1)");
  gh.addColorStop(0.82, "rgba(0,0,0,1)");
  gh.addColorStop(1, "rgba(0,0,0,0)");
  x.fillStyle = gh;
  x.fillRect(0, 0, 128, 126);
  x.globalCompositeOperation = "source-over";
  const gr = x.createRadialGradient(64, 192, 0, 64, 192, 62);
  gr.addColorStop(0, "rgba(255,255,255,1)");
  gr.addColorStop(0.45, "rgba(255,255,255,0.55)");
  gr.addColorStop(1, "rgba(255,255,255,0)");
  x.fillStyle = gr;
  x.fillRect(0, 130, 128, 126);
  return spillTex = canvasTex(c, true);
}
function spillMaterial() {
  const m = new THREE6.MeshBasicMaterial({ color: 0, map: spillTexture(), transparent: true, depthWrite: false, blending: THREE6.AdditiveBlending });
  m.userData.uv = "own";
  return m;
}
function setSpill(m, heat, peak = 0.5) {
  const k = smooth2(0.12, 1, clamp01(heat));
  const a = peak * Math.pow(k, 1.3);
  m.color.setRGB(a, a * (0.2 + 0.14 * k), a * 0.035);
}
function spillPlane(w, h, wall) {
  const g = new THREE6.PlaneGeometry(w, h);
  const uv = g.attributes.uv;
  for (let i = 0; i < uv.count; i++) uv.setY(i, wall ? 0.5 + uv.getY(i) * 0.5 : uv.getY(i) * 0.5);
  return g;
}
var salamander = (s, e) => {
  const p = palette();
  const { w, d, h } = e;
  const zf = -0.03;
  const back = -d;
  const top = 0.4;
  const t = 12e-4;
  const rT = 8e-3;
  const [cx0, cx1, cy0, cy1, cz1] = [0.032, w - 0.124, 0.035, 0.36, back + 0.03];
  const colX = cx1 + 0.074;
  const slotX = cx1 + 0.018;
  const yLow = 0.08;
  const travel = 0.2;
  const [cerMap, cerGlow] = ceramicMaps();
  const glow = heatMaterial(12892582, cerGlow, cerMap, 0.9, 0);
  const spill = s.fine(1) ? spillMaterial() : null;
  const panel = new THREE6.Shape();
  panel.moveTo(0, 0);
  panel.lineTo(w, 0);
  panel.lineTo(w, top - rT);
  panel.quadraticCurveTo(w, top, w - rT, top);
  panel.lineTo(rT, top);
  panel.quadraticCurveTo(0, top, 0, top - rT);
  panel.lineTo(0, 0);
  const sy0 = yLow - 0.012 - 7e-3;
  const sy1 = yLow + travel - 0.012 + 7e-3;
  if (s.fine(1)) {
    const u = new THREE6.Shape();
    u.moveTo(0, 0);
    u.lineTo(t, 0);
    u.lineTo(t, top - rT);
    u.quadraticCurveTo(t, top - t, rT, top - t);
    u.lineTo(w - rT, top - t);
    u.quadraticCurveTo(w - t, top - t, w - t, top - rT);
    u.lineTo(w - t, 0);
    u.lineTo(w, 0);
    u.lineTo(w, top - rT);
    u.quadraticCurveTo(w, top, w - rT, top);
    u.lineTo(rT, top);
    u.quadraticCurveTo(0, top, 0, top - rT);
    u.lineTo(0, 0);
    s.add(p.ss, toCreasedNormals(plate(s, u, zf - t - back, 0, 6), 0.5), [0, 0, back]);
    panel.holes.push(rectPath(new THREE6.Path(), cx1 - cx0, cy1 - cy0, 4e-3, (cx0 + cx1) / 2, (cy0 + cy1) / 2, true));
    const sl = [new THREE6.Vector2(slotX - 55e-4, sy0), new THREE6.Vector2(slotX + 55e-4, sy0)];
    for (let k = 0; k < 4; k++) {
      const ny = yLow - 0.012 + k * travel / 3;
      sl.push(new THREE6.Vector2(slotX + 55e-4, ny - 55e-4), new THREE6.Vector2(slotX + 0.017, ny - 55e-4), new THREE6.Vector2(slotX + 0.017, ny + 55e-4), new THREE6.Vector2(slotX + 55e-4, ny + 55e-4));
    }
    sl.push(new THREE6.Vector2(slotX + 55e-4, sy1), new THREE6.Vector2(slotX - 55e-4, sy1));
    panel.holes.push(new THREE6.Path(sl));
    s.add(p.ss, toCreasedNormals(plate(s, panel, t, 0, 6), 0.5), [0, 0, zf - t]);
    s.add(p.enamel, box(0.04, sy1 - sy0 + 0.02, 1e-3), [slotX + 6e-3, (sy0 + sy1) / 2, zf - 0.03]);
  } else {
    for (const x of [t / 2, w - t / 2]) s.add(p.ss, box(t, top, zf - t - back), [x, top / 2, (zf - t + back) / 2]);
    s.add(p.ss, box(w - 2 * t, t, zf - t - back), [w / 2, top - t / 2, (zf - t + back) / 2]);
    s.add(p.ss, box(w, top - cy1, t), [w / 2, (top + cy1) / 2, zf - t / 2]);
    s.add(p.ss, box(cx0, cy1, t), [cx0 / 2, cy1 / 2, zf - t / 2]);
    s.add(p.ss, box(w - cx1, cy1, t), [(w + cx1) / 2, cy1 / 2, zf - t / 2]);
    s.add(p.ss, box(cx1 - cx0, cy0, t), [(cx0 + cx1) / 2, cy0 / 2, zf - t / 2]);
    s.add(p.enamel, box(0.011, sy1 - sy0, 6e-4), [slotX, (sy0 + sy1) / 2, zf + 3e-4]);
  }
  s.add(p.ss, box(w - 2 * t, t, zf - t - back), [w / 2, t / 2, (zf - t + back) / 2]);
  s.add(p.ssDull, box(w - 2 * t, top - 2 * t, t), [w / 2, top / 2, back + 41e-4 + t / 2]);
  s.add(p.ss, cyl(s, 5e-3, cx1 - cx0 - 2e-3, "x", 16), [(cx0 + cx1) / 2, cy1 + 1e-3, zf + 35e-4]);
  if (s.fine(2)) for (const x of [cx0 + 1e-3, cx1 - 1e-3]) s.add(p.ss, ball(s, 5e-3, 12), [x, cy1 + 1e-3, zf + 35e-4], void 0, [0.2, 1, 1]);
  const cd = zf - t - cz1;
  const czm = (zf - t + cz1) / 2;
  s.add(p.ssHeat, box(t, cy1 - cy0, cd), [cx0 - t / 2, (cy0 + cy1) / 2, czm]);
  s.add(p.ssHeat, box(t, cy1 - cy0, cd), [cx1 + t / 2, (cy0 + cy1) / 2, czm]);
  s.add(p.ssHeat, box(cx1 - cx0, t, cd), [(cx0 + cx1) / 2, cy0 - t / 2, czm]);
  s.add(p.ssHeat, box(cx1 - cx0, cy1 - cy0, t), [(cx0 + cx1) / 2, (cy0 + cy1) / 2, cz1 - t / 2]);
  if (s.fine(1)) {
    s.add(p.ssHeat, box(cx1 - cx0, t, cd), [(cx0 + cx1) / 2, cy1 + t / 2, czm]);
    s.add(p.enamel, box(6e-4, sy1 - sy0, 0.011), [cx1 - 3e-4, (sy0 + sy1) / 2, -0.12]);
    for (const x of [cx0, cx1])
      for (const z of [zf - 0.03, cz1 + 0.03]) s.add(p.ssHeat, s.fine(2) ? rbox(s, 8e-3, cy1 - cy0 - 0.03, 0.014, 1e-3) : box(8e-3, cy1 - cy0 - 0.03, 0.014), [x + (x === cx0 ? 4e-3 : -4e-3), (cy0 + cy1) / 2, z]);
  }
  const pz0 = zf - t - 6e-3;
  const pz1 = cz1 + 4e-3;
  const pw = cx1 - cx0 - 0.012;
  const ph = 0.021;
  const panY = cy0 + 15e-4;
  if (s.fine(2)) s.add(p.ssDull, drawnPan(s, pw, pz0 - pz1, ph, 0.01, 6e-3, 12e-4, 25e-4), [(cx0 + cx1) / 2, panY + ph, (pz0 + pz1) / 2]);
  else {
    s.add(p.ssDull, box(pw, ph, 12e-4), [(cx0 + cx1) / 2, panY + ph / 2, pz0 - 6e-4]);
    s.add(p.ssDull, box(pw, 12e-4, pz0 - pz1), [(cx0 + cx1) / 2, panY + 6e-4, (pz0 + pz1) / 2]);
  }
  pullHandle0(s, [(cx0 + cx1) / 2, panY + ph * 0.55, pz0], 0.12);
  const bwid = (cx1 - cx0 - 0.03) / 2;
  const bdep = 0.28;
  const bz = (zf + cz1) / 2 - 0.02;
  const pitch = -0.1;
  for (let i = 0; i < 2; i++) {
    const bx2 = cx0 + 0.01 + bwid / 2 + i * (bwid + 0.01);
    s.at([bx2, cy1 - 0.028, bz], [pitch, 0, 0], () => {
      s.add(p.ssHeat, box(bwid, 0.026, bdep), [0, 0.013, 0]);
      if (s.fine(1)) {
        const fr = roundRect(bwid + 8e-3, bdep + 8e-3, 2e-3);
        fr.holes.push(rectPath(new THREE6.Path(), bwid - 0.012, bdep - 0.012, 15e-4, 0, 0, true));
        s.add(p.ss, plate(s, fr, 8e-3, 0, 3).rotateX(Math.PI / 2), [0, 3e-3, 0]);
      }
      s.add(glow, box(bwid - 0.012, 4e-3, bdep - 0.012), [0, -5e-4, 0]);
    });
  }
  if (spill) {
    const ch = cy1 - cy0 - 4e-3;
    s.add(spill, spillPlane(cx1 - cx0 - 4e-3, ch, true), [(cx0 + cx1) / 2, cy0 + 2e-3 + ch / 2, cz1 + 2e-3]);
    for (const [x, ry] of [[cx0 + 2e-3, Math.PI / 2], [cx1 - 2e-3, -Math.PI / 2]]) s.add(spill, spillPlane(cd - 0.01, ch, true), [x, cy0 + 2e-3 + ch / 2, czm - 3e-3], [0, ry, 0]);
    s.add(spill, spillPlane(pw - 0.03, pz0 - pz1 - 0.03, false), [(cx0 + cx1) / 2, panY + 32e-4, (pz0 + pz1) / 2], [-Math.PI / 2, 0, 0]);
  }
  const ky = [0.335, 0.27];
  const knobs = ky.map((y, i) => valveKnob(s, `knob_${i}`, [colX, y, zf]));
  for (const y of ky) dialPlate(s, "gas", [colX, y, zf], 0.03);
  if (s.fine(2)) for (const y of [0.018, 0.382]) for (const x of [0.016, w - 0.016]) screw(s, p.ssBright, [x, y, zf], 26e-4);
  ratingPlate(s, "caution", [cx0 + 0.06, 0.3835, zf], 0.05, 0.025);
  s.add(p.ss, sheet(s, w - 0.2, h - top, 0.11, 1e-3), [w / 2, (top + h) / 2 - 8e-4, back + 0.07]);
  louvres(s, [w / 2, (top + h) / 2, back + 0.125], w - 0.26, h - top - 0.012, 3);
  for (const [x, ry] of [[0, -Math.PI / 2], [w, Math.PI / 2]]) louvres(s, [x, 0.2, back + 0.15], 0.14, 0.12, 6, void 0, [0, ry, 0]);
  ratingPlate(s, "gas", [w, 0.31, back + 0.15], 0.07, 0.044, [0, Math.PI / 2, 0]);
  for (const x of [0.16, w - 0.16]) {
    s.add(p.ssDull, s.fine(2) ? rbox(s, 0.05, 0.3, 35e-4, 8e-4) : box(0.05, 0.3, 35e-4), [x, 0.2, back + 6e-4 + 175e-5]);
    if (s.fine(1)) s.add(p.enamel, box(0.012, 0.05, 6e-4), [x, 0.31, back + 3e-4]);
  }
  const car = s.joint("broiler_rack_lift", [0, yLow, 0]);
  const rz0 = zf - 0.012;
  const rl = rz0 - (cz1 + 0.01);
  for (const x of [cx0 + 0.012, cx1 - 0.012]) {
    car.add(p.ssDull, sheet(car, 0.014, 3e-3, rl, 1e-3), [x, -0.0135, rz0 - rl / 2]);
    car.add(p.ssDull, sheet(car, 25e-4, 0.03, rl, 1e-3), [x + (x < w / 2 ? -75e-4 : 75e-4), -0.025, rz0 - rl / 2]);
  }
  car.add(p.ssDull, sheet(car, cx1 - cx0 - 0.03, 0.02, 3e-3, 1e-3), [(cx0 + cx1) / 2, -0.022, cz1 + 0.012]);
  car.add(p.ssBright, pipe(car, [[cx1 - 0.01, -0.02, -0.12], [slotX, -0.02, -0.12], [slotX, -0.012, zf - 0.02], [slotX, -0.012, zf + 4e-3]], 4e-3, 0.012, 10));
  car.add(p.bakelite, ball(car, 0.012, 18), [slotX, -0.012, zf + 0.014], void 0, [1, 1, 0.8]);
  const grid = car.joint("broiler_grid", [0, 0, 0]);
  const [gx0, gx1, gz0, gz1] = [cx0 + 0.02, cx1 - 0.02, zf - 0.016, cz1 + 0.02];
  grid.add(p.chrome, pipe(grid, [[gx0, -6e-3, gz0], [gx1, -6e-3, gz0], [gx1, -6e-3, gz1], [gx0, -6e-3, gz1], [gx0, -6e-3, gz0], [w / 2, -6e-3, gz0]], 4e-3, 0.01, 8));
  const rods = s.fine(1) ? Math.round((gx1 - gx0) / 0.02) : 8;
  for (let i = 1; i < rods; i++) grid.add(p.chrome, cyl(grid, 25e-4, gz0 - gz1, "z", 8), [gx0 + (gx1 - gx0) * i / rods, -25e-4, (gz0 + gz1) / 2]);
  for (const f of [0.25, 0.5, 0.75]) grid.add(p.chrome, cyl(grid, 35e-4, gx1 - gx0, "x", 8), [w / 2, -85e-4, gz0 + (gz1 - gz0) * f]);
  grid.add(p.chrome, pipe(grid, [[w / 2 - 0.07, -6e-3, gz0], [w / 2 - 0.07, -4e-3, gz0 + 0.022], [w / 2 + 0.07, -4e-3, gz0 + 0.022], [w / 2 + 0.07, -6e-3, gz0]], 45e-4, 0.01, 10));
  const draw = 0.175;
  return (b) => {
    let rack = 0.5;
    let out = 0;
    const pose = () => {
      const j = b.joints.get("broiler_rack_lift");
      if (j) j.position.set(0, yLow + rack * travel, 0);
      const g = b.joints.get("broiler_grid");
      if (g) g.position.set(0, 0, out * draw);
    };
    pose();
    return {
      glows: [glow],
      open: (f) => {
        out = clamp01(f);
        pose();
      },
      set: (name, v) => {
        if (name === "heat") {
          setCeramicHeat(glow, v);
          if (spill) setSpill(spill, v, 0.42);
          for (const k of knobs) turnJoint(b.joints.get(k), "z", valveAngle(v));
        } else if (name === "rack") {
          rack = Math.round(clamp01(v) * 3) / 3;
          pose();
        }
      }
    };
  };
};
function zoneRings(s, x, y, z, r) {
  const p = palette();
  const n = s.seg(96, 24);
  const flat = (r0, r1) => new THREE6.RingGeometry(r0, r1, n).rotateX(-Math.PI / 2);
  s.add(p.gasket, flat(r - 22e-4, r), [x, y + 6e-4, z]);
  if (!s.fine(2)) return;
  s.add(p.gasket, flat(r * 0.52 - 12e-4, r * 0.52), [x, y + 6e-4, z]);
  for (let k = 0; k < 4; k++) {
    const a = k / 4 * Math.PI * 2 + Math.PI / 4;
    s.add(p.gasket, box(16e-4, 2e-4, 0.012), [x + Math.cos(a) * (r + 0.012), y + 6e-4, z + Math.sin(a) * (r + 0.012)], [0, -a + Math.PI / 2, 0]);
  }
}
function zoneControl(s, i, at, ledsAbove = 0.036) {
  const p = palette();
  const [x, y, z] = at;
  const knobName = valveKnob(s, `knob_${i}`, at, 0.019);
  dialPlate(s, "power", at, 0.032);
  const n = 8;
  const pitch = 7e-3;
  const ly = y + ledsAbove;
  const leds = new THREE6.InstancedMesh(new THREE6.BoxGeometry(45e-4, 28e-4, 12e-4), p.ledRed, n);
  const m = new THREE6.Matrix4();
  for (let k = 0; k < n; k++) {
    const lx = x - (n - 1) * pitch / 2 + k * pitch;
    m.makeTranslation(lx, ly, z + 9e-4);
    leds.setMatrixAt(k, m);
    if (s.fine(2)) s.add(p.charcoal, box(45e-4, 28e-4, 6e-4), [lx, ly, z + 3e-4]);
  }
  leds.count = 0;
  leds.castShadow = false;
  s.add(p.screen, box(n * pitch + 8e-3, 9e-3, 4e-4), [x, ly, z + 1e-4]);
  const lamp = lampMaterial(16726554);
  s.add(lamp, cyl(s, 35e-4, 2e-3, "z", 12), [x + n * pitch / 2 + 0.01, ly, z + 1e-3]);
  if (s.fine(2)) s.add(p.ssBright, torus(s, 42e-4, 8e-4, "z", Math.PI * 2, 12, 4), [x + n * pitch / 2 + 0.01, ly, z + 8e-4]);
  return { lamp, leds, knob: knobName };
}
function setZone(c, b, v) {
  const k = Math.min(1, Math.max(0, v));
  c.leds.count = Math.ceil(k * 8 - 1e-6);
  c.lamp.emissiveIntensity = k > 1e-3 ? 2.2 : 0;
  turnJoint(b.joints.get(c.knob), "z", k <= 1e-3 ? 0 : -(0.25 + k * 1.1 * Math.PI));
}
function glassTop(s, x, z, w, d, y, t = 6e-3) {
  const p = palette();
  s.add(p.bakelite, rbox(s, w, t, d, 25e-4), [x, y - t / 2, z]);
  const b = 4e-3;
  for (const sz of [-1, 1]) s.add(p.ss, sheet(s, w + 2 * b, t - 15e-4, b, 8e-4), [x, y - t / 2 - 75e-5, z + sz * (d / 2 + b / 2)]);
  for (const sx of [-1, 1]) s.add(p.ss, sheet(s, b, t - 15e-4, d, 8e-4), [x + sx * (w / 2 + b / 2), y - t / 2 - 75e-5, z]);
}
var inductionHob = (s, e) => {
  const p = palette();
  const { w, d, h } = e;
  const zf = -0.03;
  const back = -d;
  const footH = 0.016;
  const caseTop = h - 6e-3;
  for (const x of [0.04, w - 0.04])
    for (const z of [zf - 0.04, back + 0.04]) {
      s.add(p.rubber, cyl(s, 0.014, footH - 2e-3, "y", 16, 0.012), [x, (footH - 2e-3) / 2, z]);
      s.add(p.ssDull, cyl(s, 9e-3, 3e-3, "y", 12), [x, footH - 15e-4, z]);
    }
  s.add(p.ss, rbox(s, w, caseTop - footH, d + zf, 4e-3), [w / 2, (caseTop + footH) / 2, (zf + back) / 2]);
  s.add(p.charcoal, box(w - 0.01, 3e-3, d + zf - 0.01), [w / 2, footH - 5e-4, (zf + back) / 2]);
  glassTop(s, w / 2, (zf + back) / 2, w - 0.012, d + zf - 0.012, h);
  const zones = [[w / 2, -0.2], [w / 2, -0.51]];
  for (const [x, z] of zones) zoneRings(s, x, h, z, 0.135);
  for (const [x, ry] of [[0, -Math.PI / 2], [w, Math.PI / 2]]) louvres(s, [x, (caseTop + footH) / 2, -0.25], 0.26, 0.06, 6, void 0, [0, ry, 0]);
  louvres(s, [w / 2, (caseTop + footH) / 2, back], w - 0.08, 0.07, 7, void 0, [0, Math.PI, 0]);
  ratingPlate(s, "elec", [w * 0.25, (caseTop + footH) / 2, back], 0.06, 0.03, [0, Math.PI, 0]);
  const ky = 0.058;
  const ctl = [zoneControl(s, 0, [0.1, ky, zf], 0.04), zoneControl(s, 1, [w - 0.1, ky, zf], 0.04)];
  s.add(p.plastic, rbox(s, 0.022, 0.03, 6e-3, 2e-3), [w / 2, ky, zf + 3e-3]);
  s.add(p.ledGreen, rbox(s, 0.016, 0.012, 0.01, 2e-3), [w / 2, ky + 6e-3, zf + 4e-3], [-0.15, 0, 0]);
  if (s.fine(2)) {
    for (const [i, x] of [[0, 0.1], [1, w - 0.1]])
      for (const [k, dy] of [[0, -6e-3], [1, 6e-3]]) {
        const cx = x + 0.045;
        s.add(p.enamel, k === i ? new THREE6.CircleGeometry(4e-3, 16) : new THREE6.RingGeometry(32e-4, 42e-4, 16), [cx, ky + dy, zf + 3e-4]);
      }
  }
  return (b) => {
    for (const c of ctl) b.group.add(c.leds);
    return {
      set: (name, v) => {
        const m = /^zone(\d)$/.exec(name);
        const c = m ? ctl[Number(m[1])] : void 0;
        if (c) setZone(c, b, v);
      }
    };
  };
};
var inductionSuite = (s, e) => {
  const p = palette();
  const { w, d, h } = e;
  const legH = 0.152;
  const zf = -0.03;
  const back = -d;
  const topY = h;
  const deckY = h - 8e-3;
  const panY0 = 0.77;
  const doorY0 = legH + 0.07;
  const doorY1 = panY0 - 6e-3;
  for (const lx of [0.05, w - 0.05])
    for (const lz of [zf - 0.05, back + 0.05]) {
      flangedLeg(s, lx, lz, legH + 2e-3, 0.02);
      s.add(p.ssDull, sheet(s, 0.055, 5e-3, 0.055, 1e-3), [lx, legH - 25e-4, lz]);
    }
  const bodyD = zf - back;
  const sk = 16e-4;
  const sideTop = deckY - sk;
  for (const sx of [sk / 2, w - sk / 2]) s.add(p.ss, sheet(s, sk, sideTop - legH, bodyD, 6e-4), [sx, (sideTop + legH) / 2, (zf + back) / 2]);
  s.add(p.ssDull, box(w - 2 * sk, sideTop - legH - sk, sk), [w / 2, (sideTop + legH + sk) / 2, back + sk / 2]);
  s.add(p.ssDull, box(w - 2 * sk, sk, bodyD), [w / 2, legH + sk / 2, (zf + back) / 2]);
  s.add(p.ss, sheet(s, w, sk, bodyD + 2e-3, 6e-4), [w / 2, deckY - sk / 2, (zf + back) / 2 + 1e-3]);
  s.add(p.ss, rbox(s, w - 2 * sk, sideTop - panY0, 0.012, 3e-3), [w / 2, (sideTop + panY0) / 2, zf - 6e-3]);
  s.add(p.ss, box(w - 2 * sk, doorY0 - legH - sk, sk), [w / 2, (doorY0 + legH + sk) / 2, zf - 8e-3]);
  louvres(s, [w / 2, (doorY0 + legH) / 2, zf - 72e-4], w - 0.2, 0.04, 4);
  for (const sx of [sk + 8e-3, w - sk - 8e-3]) s.add(p.ss, sheet(s, 0.016, doorY1 - doorY0 + 6e-3, sk, 6e-4), [sx, (doorY1 + doorY0) / 2, zf - sk / 2]);
  s.add(p.ss, sheet(s, 0.016, doorY1 - doorY0 + 6e-3, 16e-4), [w / 2, (doorY1 + doorY0) / 2, zf - 28e-4]);
  const gz1 = back + 0.05;
  glassTop(s, w / 2, (zf - 0.012 + gz1) / 2, w - 0.03, zf - 0.012 - gz1, topY);
  const zones = [[0.24, -0.24], [0.674, -0.24], [0.24, -0.573], [0.674, -0.573]];
  for (const [x, z] of zones) zoneRings(s, x, topY, z, 0.14);
  s.add(p.enamel, box(w - 0.1, 1e-3, 0.026), [w / 2, deckY + 5e-4, back + 0.027]);
  if (s.fine(1)) for (let i = 0; i < 24; i++) s.add(p.ss, sheet(s, 3e-3, 4e-3, 0.026, 8e-4), [0.05 + (w - 0.1) * (i + 0.5) / 24, deckY + 2e-3, back + 0.027]);
  const ky = 0.805;
  const kx = [0.33, 0.584, 0.12, 0.794];
  const ctl = [0, 1, 2, 3].map((i) => zoneControl(s, i, [kx[i], ky, zf], 0.044));
  if (s.fine(2))
    for (let i = 0; i < 4; i++)
      for (let k = 0; k < 4; k++) {
        const [cx, cy] = [kx[i] + 0.04 + k % 2 * 9e-3, ky + (k < 2 ? -5e-3 : 5e-3)];
        s.add(p.enamel, k === i ? new THREE6.CircleGeometry(36e-4, 14) : new THREE6.RingGeometry(28e-4, 37e-4, 14), [cx, cy, zf + 3e-4]);
      }
  s.add(p.plastic, rbox(s, 0.024, 0.034, 6e-3, 2e-3), [w / 2, ky + 0.01, zf + 3e-3]);
  s.add(p.ledGreen, rbox(s, 0.018, 0.014, 0.01, 2e-3), [w / 2, ky + 0.016, zf + 4e-3], [-0.15, 0, 0]);
  ratingPlate(s, "elec", [w, 0.6, -0.3], 0.08, 0.04, [0, Math.PI / 2, 0]);
  if (s.fine(1)) {
    s.add(p.ssDull, sheet(s, w - 0.01, 16e-4, bodyD - 0.04), [w / 2, 0.38, (zf + back) / 2 - 0.01]);
    for (const x of [0.25, w - 0.25]) {
      s.add(p.charcoal, rbox(s, 0.34, 0.09, 0.6, 4e-3), [x, deckY - 0.06, -0.42]);
      s.add(p.enamel, cyl(s, 0.045, 4e-3, "z", 24), [x, deckY - 0.06, -0.118]);
      if (s.fine(2)) for (let k = 0; k < 5; k++) s.add(p.charcoal, torus(s, 0.012 + k * 8e-3, 12e-4, "z", Math.PI * 2, 24, 4), [x, deckY - 0.06, -0.115]);
    }
  }
  const dw = w / 2 - 0.012;
  const dh = doorY1 - doorY0;
  for (const [name, hx, sx] of [["door_left", 8e-3, 1], ["door_right", w - 8e-3, -1]]) {
    const j = s.joint(name, [hx, doorY0, zf]);
    if (s.fine(1)) {
      j.add(p.ss, drawnPan(j, dw, dh, 0.018, 3e-3, 25e-4, 1e-3, 0).rotateX(-Math.PI / 2), [sx * dw / 2, dh / 2, 0]);
      if (s.fine(2)) {
        const hem = roundRect(dw, dh, 3e-3, 0, 0);
        hem.holes.push(rectPath(new THREE6.Path(), dw - 0.024, dh - 0.024, 3e-3, 0, 0, true));
        j.add(p.ss, plate(j, hem, 1e-3, 0, 4), [sx * dw / 2, dh / 2, -4e-4]);
        j.add(p.ssDull, drawnPan(j, dw - 0.03, dh - 0.03, 8e-3, 4e-3, 3e-3, 1e-3, 0).rotateX(Math.PI / 2), [sx * dw / 2, dh / 2, -4e-4]);
      } else j.add(p.ssDull, box(dw - 6e-3, dh - 6e-3, 6e-3), [sx * dw / 2, dh / 2, -26e-4]);
      for (const y of [0.05, dh - 0.05]) j.add(p.ssBright, cyl(j, 5e-3, 0.05, "y", 12), [0, y, 4e-3]);
    } else j.add(p.ss, box(dw, dh, 0.018), [sx * dw / 2, dh / 2, 9e-3]);
    const px = sx * (dw - 0.03);
    j.add(p.ssBright, pipe(j, [[px, dh * 0.62, 0.018], [px, dh * 0.62, 0.027], [px, dh * 0.86, 0.027], [px, dh * 0.86, 0.018]], 55e-4, 6e-3, 10));
  }
  return (b) => {
    for (const c of ctl) b.group.add(c.leds);
    return {
      open: (f) => {
        turnJoint(b.joints.get("door_left"), "y", -f * 1.75);
        turnJoint(b.joints.get("door_right"), "y", f * 1.75);
      },
      set: (name, v) => {
        const m = /^zone(\d)$/.exec(name);
        const c = m ? ctl[Number(m[1])] : void 0;
        if (c) setZone(c, b, v);
      }
    };
  };
};
function inFixtureFrame(j, pivot, f) {
  j.push([-pivot[0], -pivot[1], -pivot[2]]);
  try {
    f();
  } finally {
    j.pop();
  }
}
function flangeFoot(s, x, z, r) {
  const p = palette();
  s.add(p.ss, cyl(s, r * 2.3, 6e-3, "y", 24), [x, 3e-3, z]);
  if (s.fine(1)) s.add(p.ss, lathe(s, [[0, 6e-3], [r * 1.5, 6e-3], [r * 1.05, 0.04], [0, 0.04]], 20), [x, 0, z]);
  if (s.fine(2)) for (const sx of [-1, 1]) s.add(p.enamel, cyl(s, 45e-4, 8e-4, "y", 10), [x + sx * r * 1.8, 62e-4, z]);
}
var tiltSkillet = (s, e) => {
  const p = palette();
  const { w, d } = e;
  const back = -d;
  const piv = [0.6095, 0.76, -0.24];
  const [ix0, ix1, iz1, bed, rim] = [0.09, 1.02, -0.76, 0.68, 0.905];
  const [ox0, ox1, oz1, oBot] = [0.065, 1.045, -0.785, 0.62];
  const frameY = 0.56;
  const [cx0, cx1, cz0, cz1, cy0, cy1] = [1.07, w - 8e-3, -0.06, back + 0.09, 0.1, 1];
  const lamp = lampMaterial(16752688);
  const tr = 0.024;
  for (const x of [0.05, 1.04])
    for (const z of [-0.12, back + 0.08]) {
      s.add(p.ss, cyl(s, tr, frameY - 0.04, "y", 18), [x, (frameY + 0.04) / 2, z]);
      flangeFoot(s, x, z, tr);
    }
  const sq = 0.04;
  s.add(p.ss, rbox(s, 1.04 - 0.05 + sq, sq, sq, 4e-3), [(0.05 + 1.04) / 2, frameY, -0.12]);
  s.add(p.ss, rbox(s, 1.04 - 0.05 + sq, sq, sq, 4e-3), [(0.05 + 1.04) / 2, frameY, back + 0.08]);
  for (const x of [0.05, 1.04]) s.add(p.ss, rbox(s, sq, sq, -0.12 - back - 0.08 - sq, 4e-3), [x, frameY, (-0.12 + back + 0.08) / 2]);
  s.add(p.ss, cyl(s, 0.016, -0.12 - back - 0.08, "z", 14), [0.05, 0.2, (-0.12 + back + 0.08) / 2]);
  s.add(p.ss, rbox(s, sq, piv[1] - frameY - 0.04, sq, 4e-3), [0.035, (piv[1] + frameY) / 2 - 0.02, piv[2]]);
  s.add(p.castIron, rbox(s, 0.04, 0.05, 0.11, 8e-3), [0.035, piv[1] - 0.012, piv[2]]);
  s.add(p.castIron, cyl(s, 0.042, 0.04, "x", 24), [0.035, piv[1], piv[2]]);
  if (s.fine(2)) s.add(p.brass, cyl(s, 4e-3, 0.012, "y", 8), [0.035, piv[1] + 0.046, piv[2]]);
  if (s.fine(2)) for (const sz of [-1, 1]) s.add(p.ssBright, new THREE6.CylinderGeometry(8e-3, 8e-3, 8e-3, 6), [0.035, piv[1] - 0.0405, piv[2] + sz * 0.042]);
  const cw = cx1 - cx0;
  for (const z of [cz0 - 0.06, cz1 + 0.06]) {
    s.add(p.ss, cyl(s, tr, cy0 - 0.04, "y", 18), [(cx0 + cx1) / 2, (cy0 + 0.04) / 2, z]);
    flangeFoot(s, (cx0 + cx1) / 2, z, tr);
  }
  s.add(p.ss, rbox(s, cw, cy1 - cy0, cz0 - cz1, 6e-3), [(cx0 + cx1) / 2, (cy0 + cy1) / 2, (cz0 + cz1) / 2]);
  louvres(s, [(cx0 + cx1) / 2, 0.24, cz0], cw - 0.05, 0.12, 8);
  s.add(p.charcoal, rbox(s, 0.03, 0.15, 0.16, 0.012), [cx0 - 0.012, piv[1], piv[2]]);
  s.add(p.charcoal, lathe(s, [[0, 0], [0.05, 0], [0.05, 8e-3], [0.04, 0.016], [0, 0.016]], 28).rotateZ(Math.PI / 2), [cx0 - 0.027, piv[1], piv[2]]);
  if (s.fine(2)) for (let k = 0; k < 6; k++) {
    const a = k / 6 * Math.PI * 2;
    s.add(p.ssBright, new THREE6.CylinderGeometry(4e-3, 4e-3, 6e-3, 6).rotateZ(Math.PI / 2), [cx0 - 0.03, piv[1] + Math.sin(a) * 0.04, piv[2] + Math.cos(a) * 0.04]);
  }
  const fx = (cx0 + cx1) / 2;
  const tk = valveKnob(s, "knob_temp", [fx, 0.925, cz0]);
  dialPlate(s, "temp450", [fx, 0.925, cz0], 0.034);
  s.add(lamp, cyl(s, 6e-3, 6e-3, "z", 14), [fx - 0.035, 0.86, cz0 + 3e-3]);
  s.add(p.ssBright, torus(s, 7e-3, 14e-4, "z", Math.PI * 2, 14, 5), [fx - 0.035, 0.86, cz0 + 1e-3]);
  s.add(p.ssBright, cyl(s, 0.011, 6e-3, "z", 16), [fx + 0.03, 0.86, cz0 + 3e-3]);
  s.add(p.bakelite, cyl(s, 3e-3, 0.02, "z", 8), [fx + 0.03, 0.865, cz0 + 0.014], [0.45, 0, 0]);
  ratingPlate(s, "elec", [cx1, 0.5, (cz0 + cz1) / 2], 0.08, 0.04, [0, Math.PI / 2, 0]);
  const wheelAt = [fx, 0.72, cz0];
  const wheel = s.joint("tilt_wheel", wheelAt);
  const WR = Math.min(0.068, cw / 2 - 6e-3);
  wheel.add(p.ssBright, cyl(wheel, 8e-3, 0.03, "z", 12), [0, 0, 0.015]);
  wheel.add(p.ssBright, cyl(wheel, 0.017, 0.016, "z", 18), [0, 0, 0.03]);
  wheel.add(p.ssBright, torus(wheel, WR, 65e-4, "z", Math.PI * 2, 48, 10), [0, 0, 0.03]);
  for (let k = 0; k < 3; k++) {
    const a = k / 3 * Math.PI * 2 + Math.PI / 2;
    wheel.add(p.ssBright, pipe(wheel, [[Math.cos(a) * 0.015, Math.sin(a) * 0.015, 0.03], [Math.cos(a) * WR, Math.sin(a) * WR, 0.03]], 45e-4, 5e-3, 8));
  }
  wheel.add(p.bakelite, lathe(wheel, [[0, 0], [9e-3, 0], [0.011, 0.012], [95e-4, 0.024], [0, 0.026]], 16).rotateX(Math.PI / 2), [0, -WR, 0.034]);
  const pan = s.joint("tilt_pan", piv);
  inFixtureFrame(pan, piv, () => {
    const g = 0.025;
    const rcp = 0.04;
    const rb = 0.025;
    const rake = 0.035;
    const zFb = -0.14;
    const xm = (ix0 + ix1) / 2;
    const zMid = (iz1 + zFb) / 2;
    const [hw, lipOut, lipH, lipHo, dip] = [0.15, 0.055, 0.1, 0.035, 0.012];
    const cn = pan.seg(6, 1);
    const nf = pan.fine(2) ? 26 : pan.fine(1) ? 9 : 5;
    const frontZ = (y) => zFb + (y - bed) / (rim - bed) * rake;
    const shape = (x) => 1 - smooth2(0.25, 1, Math.abs(x - xm) / hw);
    const level = (x0, x1, z0, z1, r, out) => {
      const rr = Math.max(1e-4, Math.min(r, (x1 - x0) / 2 - 1e-4, (z1 - z0) / 2 - 1e-4));
      const front = [];
      for (let i = 1; i < nf; i++) {
        const x = x0 + rr + (x1 - x0 - 2 * rr) * i / nf;
        front.push([x, z1 + out * shape(x)]);
      }
      return [...front, ...loopRR(x0, x1, z0, z1, r, cn)];
    };
    const dipAt = (x, z, dy) => z > zMid ? dip * shape(x) * Math.max(0, 1 - dy / lipH) : 0;
    const loft2 = (levels, flip) => {
      const n = levels[0].loop.length;
      const rows = [];
      for (let i = 0; i <= n; i++) rows.push(levels.map((l) => {
        const [x, z] = l.loop[i % n];
        return new THREE6.Vector3(x, l.y - dipAt(x, z, l.dy), z);
      }));
      const geo = gridMesh(rows, false, false, flip);
      const uv = geo.attributes.uv;
      const run = levels.map(() => 0);
      const sc = p.ss.userData.uvScale ?? 1;
      for (let i = 0; i <= n; i++)
        for (let j = 0; j < levels.length; j++) {
          if (i > 0) run[j] += rows[i][j].distanceTo(rows[i - 1][j]);
          uv.setXY(i * levels.length + j, run[j] * sc, rows[i][j].y * sc);
        }
      return geo;
    };
    const wallYs = pan.fine(2) ? [0, 0.012, 0.025, 0.04, 0.055, 0.07, 0.085, 0.1, 0.13] : pan.fine(1) ? [0, 0.04, 0.1] : [0, 0.1];
    const inner = wallYs.map((dy) => {
      const y = rim - dy;
      return { y, dy, loop: level(ix0, ix1, iz1, frontZ(y), rcp, lipOut * smooth2(rim - lipH, rim, y)) };
    });
    const cs = pan.seg(6, 1);
    for (let k = 0; k <= cs; k++) {
      const a = k / cs * (Math.PI / 2);
      const y = bed + rb - rb * Math.sin(a);
      const ins = rb * (1 - Math.cos(a));
      inner.push({ y, dy: rim - y, loop: level(ix0 + ins, ix1 - ins, iz1 + ins, frontZ(y) - ins, rcp - ins, 0) });
    }
    const ssOwn = ownGrain(p.ss);
    pan.add(ssOwn, loft2(inner, false));
    pan.add(p.ss, loopCap(inner[inner.length - 1].loop, bed));
    const ob = 0.02;
    const outer = [...wallYs.filter((dy) => dy < 0.06), 0.06, rim - oBot - ob].map((dy) => {
      const y = rim - dy;
      return { y, dy, loop: level(ix0 - g, ix1 + g, iz1 - g, frontZ(y) + g, rcp + g, lipOut * smooth2(rim - lipHo, rim, y)) };
    });
    for (let k = 1; k <= cs; k++) {
      const a = k / cs * (Math.PI / 2);
      const y = oBot + ob - ob * Math.sin(a);
      const ins = ob * (1 - Math.cos(a));
      outer.push({ y, dy: rim - y, loop: level(ix0 - g + ins, ix1 + g - ins, iz1 - g + ins, frontZ(y) + g - ins, rcp + g - ins, 0) });
    }
    pan.add(ssOwn, loft2(outer, true));
    pan.add(p.ssDull, loopCap(outer[outer.length - 1].loop, oBot, 0, true));
    const rimLoop = inner[0].loop;
    const ra = pan.seg(5, 1);
    const cap = [[-g - 1e-3, -6e-3], ...arc2([-g + 4e-3, 3e-3], 5e-3, Math.PI, Math.PI / 2, ra), ...arc2([-32e-4, 4e-3], 4e-3, Math.PI / 2, 0, ra), [8e-4, -6e-3]];
    const nrm = loopNormals(rimLoop);
    const capRows = rimLoop.map(([x, z], i) => cap.map(([ins, y]) => new THREE6.Vector3(x + nrm[i][0] * ins, rim + y - dipAt(x, z, 0), z + nrm[i][1] * ins)));
    pan.add(p.ss, gridMesh(capRows, true, false, false));
    if (pan.fine(2)) for (let k = 1; k <= 4; k++) pan.add(p.charcoal, box(k % 2 ? 0.05 : 0.08, 12e-4, 4e-4), [ix0 + rcp + 0.05, bed + k * 0.045, iz1 + 3e-4]);
    pan.add(p.ss, rbox(pan, 0.012, 0.1, 0.1, 5e-3), [ox0 - 6e-3, piv[1], piv[2]]);
    pan.add(p.ss, rbox(pan, 0.012, 0.1, 0.1, 5e-3), [ox1 + 6e-3, piv[1], piv[2]]);
    pan.add(p.ssBright, cyl(pan, 0.026, ox0 - 0.012 - 0.022, "x", 20), [(ox0 - 0.012 + 0.022) / 2, piv[1], piv[2]]);
    pan.add(p.ssBright, cyl(pan, 0.026, cx0 - 0.03 - ox1 - 0.012, "x", 20), [(ox1 + 0.012 + cx0 - 0.03) / 2, piv[1], piv[2]]);
    for (const x of [0.2, 0.91]) pan.add(p.ss, rbox(pan, 0.012, 0.05, 0.03, 3e-3), [x, rim + 0.02, oz1 - 0.012]);
  });
  const hinge = [0.555, rim + 0.031, oz1 - 0.022];
  let lid = pan;
  inFixtureFrame(pan, piv, () => lid = pan.joint("lid_hinge", hinge));
  inFixtureFrame(lid, hinge, () => {
    const [lz0, lz1] = [-0.07, oz1 - 6e-3];
    const lw = ox1 - ox0 + 0.01;
    const ld = lz0 - lz1;
    const ly = rim + 85e-4;
    const lh = 0.026;
    const top = ly + lh;
    const lx = (ox0 + ox1) / 2;
    const lzm = (lz0 + lz1) / 2;
    if (lid.fine(1)) {
      lid.add(p.ss, drawnPan(lid, lw, ld, lh, 0.03, 0.01, 12e-4, 4e-3).rotateX(Math.PI), [lx, ly, lzm]);
      if (lid.fine(2)) lid.add(p.ss, drawnPan(lid, lw - 0.16, ld - 0.16, 6e-3, 0.03, 6e-3, 1e-3, 0).rotateX(Math.PI), [lx, top + 4e-4, lzm]);
    } else lid.add(p.ss, box(lw, lh, ld), [lx, ly + lh / 2, lzm]);
    const hy = 0.958;
    const hz = -0.086;
    lid.add(p.ssBright, pipe(lid, [[0.25, top, -0.104], [0.25, hy, hz], [0.86, hy, hz], [0.86, top, -0.104]], 0.011, 0.022, 14));
    for (const x of [0.25, 0.86]) lid.add(p.ssBright, cyl(lid, 0.017, 4e-3, "y", 16), [x, top + 2e-3, -0.104]);
    lid.add(p.ss, lathe(lid, [[0.04, 0], [0.038, 0.012], [0.03, 0.022], [0, 0.026]], 28), [0.555, top, -0.66]);
    if (lid.fine(2))
      for (let k = 0; k < 8; k++) {
        const a = k / 8 * Math.PI * 2;
        lid.add(p.enamel, box(0.012, 2e-3, 3e-3), [0.555 + Math.cos(a) * 0.03, top + 0.016, -0.66 + Math.sin(a) * 0.03], [0, -a, -0.5]);
      }
    for (const x of [0.2, 0.91]) {
      lid.add(p.ssBright, cyl(lid, 0.011, 0.04, "x", 16), [x - 0.026, hinge[1], hinge[2]]);
      lid.add(p.ss, rbox(lid, 0.01, 0.03, 0.15, 3e-3), [x + 0.02, hinge[1], hinge[2] - 0.05]);
    }
    lid.add(p.ssBright, cyl(lid, 4e-3, 0.75, "x", 8), [0.555, hinge[1], hinge[2]]);
    lid.add(p.ss, cyl(lid, 0.028, 0.75, "x", 24), [0.555, hinge[1], hinge[2] - 0.12]);
    if (lid.fine(1)) for (const [x, sx] of [[0.555 - 0.375, -1], [0.555 + 0.375, 1]]) lid.add(p.ss, ball(lid, 0.028, 18), [x, hinge[1], hinge[2] - 0.12], void 0, [sx * 0.25, 1, 1]);
  });
  const fz = cz1 + 0.12;
  s.add(p.ssBright, rbox(s, 0.05, 8e-3, 0.2, 3e-3), [fx, cy1 + 4e-3, fz]);
  for (const dz of [-0.07, 0.07]) {
    s.add(p.ssBright, cyl(s, 0.014, 0.03, "y", 16), [fx, cy1 + 0.023, fz + dz]);
    s.add(p.ssBright, pipe(s, [[fx, cy1 + 0.038, fz + dz], [fx, cy1 + 0.044, fz + dz], [fx + 8e-3, cy1 + 0.046, fz + dz + Math.sign(dz) * 0.05]], 4e-3, 8e-3, 8));
  }
  s.add(p.ssBright, cyl(s, 0.016, 0.04, "y", 18), [fx, cy1 + 0.028, fz]);
  const sp = s.joint("faucet_spout", [fx, cy1 + 0.048, fz]);
  sp.add(p.ssBright, pipe(sp, [[0, 0, 0], [0, 0.012, 0], [0, 0.012, 0.16], [0, -8e-3, 0.18]], 75e-4, 0.02, 12));
  if (s.fine(1)) {
    s.add(p.ssDull, rbox(s, 0.1, 0.1, 0.06, 4e-3), [fx, 0.4, cz1 - 0.03]);
  }
  return (b) => {
    const tilt = (v) => {
      const k = Math.min(1, Math.max(0, v));
      turnJoint(b.joints.get("tilt_pan"), "x", k * 1.4835);
      turnJoint(b.joints.get("tilt_wheel"), "z", -k * 12 * Math.PI);
    };
    const lidTo = (v) => turnJoint(b.joints.get("lid_hinge"), "x", -Math.min(1, Math.max(0, v)) * 1.4835);
    return {
      glows: [lamp],
      open: lidTo,
      set: (name, v) => {
        if (name === "tilt") tilt(v);
        else if (name === "lid") lidTo(v);
        else if (name === "heat") {
          lamp.emissiveIntensity = v > 0.05 ? 2 : 0;
          turnJoint(b.joints.get(tk), "z", -v * 1.5 * Math.PI);
        }
      }
    };
  };
};
function gauge(s, at, rot, r, needle = 0.3) {
  const p = palette();
  s.at(at, rot, () => {
    s.add(p.ssBright, cyl(s, r, 0.022, "z", 28), [0, 0, 0.011]);
    s.add(p.hdpe, cyl(s, r * 0.88, 2e-3, "z", 28), [0, 0, 0.0215]);
    if (!s.fine(1)) return;
    s.add(p.ssBright, torus(s, r * 0.93, r * 0.07, "z", Math.PI * 2, 28, 6), [0, 0, 0.022]);
    if (s.fine(2)) {
      for (let k = 0; k <= 10; k++) {
        const a2 = Math.PI * 1.25 - k / 10 * Math.PI * 1.5;
        s.add(p.enamel, box(9e-4, k % 5 ? r * 0.1 : r * 0.18, 4e-4), [Math.cos(a2) * r * 0.72, Math.sin(a2) * r * 0.72, 0.0228], [0, 0, a2 - Math.PI / 2]);
      }
      s.add(p.enamel, new THREE6.RingGeometry(r * 0.5, r * 0.56, 16, 1, Math.PI * 0.55, Math.PI * 0.3), [0, 0, 0.0227]);
      const a = Math.PI * 1.25 - needle * Math.PI * 1.5;
      s.add(p.enamel, box(14e-4, r * 0.7, 6e-4), [Math.cos(a) * r * 0.3, Math.sin(a) * r * 0.3, 0.0232], [0, 0, a - Math.PI / 2]);
      s.add(p.enamel, cyl(s, r * 0.08, 2e-3, "z", 12), [0, 0, 0.0235]);
    }
    s.add(p.glass, cyl(s, r * 0.9, 1e-3, "z", 28), [0, 0, 0.0255]);
  });
}
var kettle = (s, e) => {
  const p = palette();
  const { w } = e;
  const [cx, cz] = [w / 2, -0.482];
  const R = 0.33;
  const yc = 0.72;
  const rimY = 0.935;
  const Ro = 0.37;
  const jTop = 0.77;
  const lamp = lampMaterial(16752688);
  const n = s.fine(1) ? 64 : 36;
  const arc3 = (r, a0, a1, k2, down) => {
    const pts = [];
    for (let i = 0; i <= k2; i++) {
      const a = a0 + (a1 - a0) * i / k2;
      pts.push([r * Math.sin(a), yc - r * Math.cos(a)]);
    }
    return down ? pts.reverse() : pts;
  };
  const k = s.fine(1) ? s.seg(18, 6) : 4;
  const ssOwn = ownGrain(p.ss);
  const uvScale = p.ss.userData.uvScale ?? 1;
  const nr = s.fine(2) ? 96 : s.fine(1) ? 32 : 12;
  const warp = s.fine(2) ? 1.35 : s.fine(1) ? 1.45 : 1;
  const phis = Array.from({ length: nr }, (_, i) => {
    const u = -1 + 2 * i / nr;
    return Math.PI * Math.sign(u) * Math.pow(Math.abs(u), warp);
  });
  const [lipOut, lipH, lipW, dip] = [0.06, 0.09, 0.36, 0.01];
  const lipShape = (phi, wide = 1) => {
    const u = Math.min(1, Math.hypot(phi / (lipW * wide), 0.07) - 0.07);
    return Math.pow(1 - u, 1.6) * (1 - smooth2(0.7, 1, u));
  };
  const wallTop = rimY - 6e-3;
  const ring = (r, y, lip) => phis.map((phi) => {
    const up = lip ? smooth2(rimY - lipH, rimY, y) : 0;
    const rr = r + lipOut * up * lipShape(phi);
    const yy = y - (lip ? dip * lipShape(phi, 1.6) * smooth2(rimY - lipH, rimY, y) : 0);
    return new THREE6.Vector3(cx + Math.sin(phi) * rr, yy, cz + Math.cos(phi) * rr);
  });
  const shell = (rings, flip) => {
    const rows = phis.map((_, i) => rings.map((rg) => rg[i]));
    rows.push(rings.map((rg) => rg[0].clone()));
    const g = gridMesh(rows, false, false, flip);
    const uv = g.attributes.uv;
    const nv = rings.length;
    const down = rows.map(() => 0);
    for (let i = 0; i < rows.length; i++)
      for (let j = 0; j < nv; j++) {
        if (j > 0) down[i] += rows[i][j].distanceTo(rows[i][j - 1]);
        const around = i / nr * Math.PI * 2 * R;
        uv.setXY(i * nv + j, around * uvScale, -down[i] * uvScale);
      }
    return g;
  };
  const wallYs = s.fine(2) ? [0, 0.012, 0.025, 0.04, 0.055, 0.07, 0.09, 0.12] : s.fine(1) ? [0, 0.03, 0.06, 0.09] : [0, 0.09];
  const inner = [...wallYs.map((dy2) => ring(R, wallTop - dy2, true)), ...arc3(R, Math.PI / 2, 0, k, false).slice(1).map(([r, y]) => ring(Math.max(r, 1e-4), y, false))];
  s.add(ssOwn, shell(inner, false));
  const outerYs = wallYs.map((dy2) => wallTop - dy2).filter((y) => y > jTop + 6e-3);
  s.add(ssOwn, shell([...outerYs, jTop + 4e-3].map((y) => ring(R + 25e-4, y, true)), true));
  const jp = [...arc3(Ro, 0, Math.PI / 2, k, false), [Ro, jTop - 0.012], [R + 0.03, jTop], [R + 3e-3, jTop + 4e-3]];
  const jg = lathe(s, jp, n);
  {
    const uv = jg.attributes.uv;
    const run = [0];
    for (let i = 1; i < jp.length; i++) run.push(run[i - 1] + Math.hypot(jp[i][0] - jp[i - 1][0], jp[i][1] - jp[i - 1][1]));
    for (let i = 0; i < uv.count; i++) {
      uv.setXY(i, uv.getX(i) * Math.PI * 2 * Ro * uvScale, run[i % jp.length] * uvScale);
    }
  }
  s.add(ssOwn, jg, [cx, 0, cz]);
  if (s.fine(1)) {
    const sec = ring2(-9e-3, -55e-4, 95e-4, s.seg(10, 6), 0);
    const top = ring(R, rimY, true);
    const rows = top.map((pt, i) => {
      const phi = phis[i];
      const [nx, nz] = [-Math.sin(phi), -Math.cos(phi)];
      return sec.map(([ins, y]) => new THREE6.Vector3(pt.x + nx * ins, pt.y + y, pt.z + nz * ins));
    });
    rows.push(rows[0].map((v) => v.clone()));
    const bg = gridMesh(rows, false, true, true);
    const buv = bg.attributes.uv;
    for (let i = 0; i < buv.count; i++) buv.setXY(i, buv.getX(i) * Math.PI * 2 * (R + 9e-3) * uvScale, buv.getY(i) * Math.PI * 2 * 95e-4 * uvScale);
    s.add(ssOwn, bg);
    s.add(p.ssBright, torus(s, Ro - 4e-3, 4e-3, "y", Math.PI * 2, n, 6), [cx, jTop - 0.012, cz]);
  }
  const legR = 0.025;
  const legs = [[cx - 0.31, cz + 0.18], [cx + 0.31, cz + 0.18], [cx, cz - 0.36]];
  for (const [lx, lz] of legs) {
    const rr = Math.hypot(lx - cx, lz - cz);
    const top = yc - Math.sqrt(Math.max(0, Ro * Ro - rr * rr)) + 3e-3;
    s.add(p.ss, cyl(s, legR, top - 0.04, "y", 20), [lx, (top + 0.04) / 2, lz]);
    flangeFoot(s, lx, lz, legR);
    if (s.fine(1)) s.add(p.ss, lathe(s, [[0, 0], [legR * 1.05, 0], [legR * 1.35, 0.045], [0, 0.045]], 20), [lx, top - 0.045, lz]);
  }
  const dy = 0.31;
  const vz = -0.1;
  s.add(p.ss, pipe(s, [[cx, yc - Ro + 0.01, cz], [cx, dy, cz], [cx, dy, vz - 0.04]], 0.03, 0.05, 16));
  if (s.fine(1)) s.add(p.ss, cyl(s, 0.036, 0.012, "z", 20), [cx, dy, vz - 0.042]);
  s.add(p.ssBright, rbox(s, 0.075, 0.085, 0.075, 0.012), [cx, dy, vz]);
  s.add(p.ssBright, cyl(s, 0.026, 0.06, "y", 20), [cx, dy - 0.07, vz]);
  if (s.fine(1)) s.add(p.ssBright, lathe(s, [[0.026, 0], [0.031, 0], [0.031, 8e-3], [0.026, 8e-3]], 20), [cx, dy - 0.106, vz]);
  s.add(p.ssBright, cyl(s, 0.012, 0.03, "y", 14), [cx, dy + 0.055, vz]);
  s.add(p.ssBright, pipe(s, [[cx, dy + 0.07, vz], [cx, dy + 0.075, vz + 0.03], [cx, dy + 0.06, vz + 0.075]], 8e-3, 0.02, 10));
  s.add(p.bakelite, cyl(s, 0.012, 0.11, "x", 16), [cx, dy + 0.06, vz + 0.078]);
  const ga = -Math.PI * 0.72;
  const gr = Ro + 0.02;
  s.add(p.ss, cyl(s, 8e-3, 0.05, "z", 10), [cx + Math.sin(ga) * (Ro + 5e-3), 0.66, cz + Math.cos(ga) * (Ro + 5e-3)], [0, ga, 0]);
  gauge(s, [cx + Math.sin(ga) * gr, 0.66, cz + Math.cos(ga) * gr], [0, ga, 0], 0.045, 0.42);
  const sa = Math.PI * 0.8;
  const [sx, sz] = [cx + Math.sin(sa) * (Ro - 0.012), cz + Math.cos(sa) * (Ro - 0.012)];
  s.add(p.brass, cyl(s, 0.014, 0.05, "y", 16), [sx, jTop + 0, sz]);
  s.add(p.brass, lathe(s, [[0, 0], [0.022, 0], [0.022, 0.03], [0.012, 0.05], [0, 0.052]], 18), [sx, jTop + 0.02, sz]);
  if (s.fine(1)) {
    s.add(p.brass, torus(s, 0.012, 22e-4, "x", Math.PI * 2, 14, 5), [sx, jTop + 0.085, sz]);
    s.add(p.brass, cyl(s, 25e-4, 0.02, "y", 6), [sx, jTop + 0.066, sz]);
  }
  const va = -Math.PI * 0.82;
  s.add(p.ssBright, cyl(s, 0.01, 0.045, "y", 12), [cx + Math.sin(va) * (Ro - 0.02), jTop + 0.02, cz + Math.cos(va) * (Ro - 0.02)]);
  if (s.fine(1)) s.add(p.ssDull, rbox(s, 0.2, 0.08, 0.14, 5e-3), [cx, yc - Ro - 0.02, cz - 0.16]);
  const [k0, k1, kz0, kz1, ky0, ky1] = [0.745, w - 0.01, -0.045, -0.2, 0.46, 0.86];
  const kxm = (k0 + k1) / 2;
  s.add(p.ss, rbox(s, k1 - k0, ky1 - ky0, kz0 - kz1, 5e-3), [kxm, (ky0 + ky1) / 2, (kz0 + kz1) / 2]);
  for (const y of [ky0 + 0.06, ky1 - 0.06]) s.add(p.ss, rbox(s, 0.03, 0.025, legs[1][1] - kz1 + 0.02, 3e-3), [legs[1][0] + 0.01, y, (legs[1][1] + kz1) / 2]);
  const tk = valveKnob(s, "knob_temp", [kxm, ky1 - 0.08, kz0]);
  dialPlate(s, "steps", [kxm, ky1 - 0.08, kz0], 0.034);
  for (const [i, lx] of [[0, kxm - 0.04], [1, kxm + 0.04]]) {
    s.add(i ? p.ledGreen : lamp, cyl(s, 6e-3, 6e-3, "z", 14), [lx, ky1 - 0.165, kz0 + 3e-3]);
    if (s.fine(1)) s.add(p.ssBright, torus(s, 7e-3, 14e-4, "z", Math.PI * 2, 14, 5), [lx, ky1 - 0.165, kz0 + 1e-3]);
  }
  s.add(p.ssBright, cyl(s, 0.012, 6e-3, "z", 16), [kxm, ky1 - 0.23, kz0 + 3e-3]);
  s.add(p.bakelite, cyl(s, 3e-3, 0.02, "z", 8), [kxm, ky1 - 0.225, kz0 + 0.014], [0.45, 0, 0]);
  ratingPlate(s, "elec", [kxm, ky0 + 0.07, kz0], 0.08, 0.04);
  if (s.fine(1)) {
    s.add(p.ssDull, cyl(s, 0.012, ky0, "y", 10), [kxm, ky0 / 2, (kz0 + kz1) / 2]);
    s.add(p.ssDull, cyl(s, 0.024, 6e-3, "y", 14), [kxm, 3e-3, (kz0 + kz1) / 2]);
  }
  const contents = s.joint("contents", [cx, 0.6, cz]);
  contents.add(stock(), new THREE6.CircleGeometry(0.985, s.seg(64, 16)).rotateX(-Math.PI / 2));
  if (s.fine(1)) contents.add(stock(), lathe(contents, [[1, 3e-3], [0.996, 16e-4], [0.99, 6e-4], [0.985, 0]], s.seg(64, 16)));
  const hinge = [cx, rimY + 0.012, cz - R - 0.06];
  const lid = s.joint("kettle_lid", hinge);
  inFixtureFrame(lid, hinge, () => {
    const lr = R + 0.022;
    const ly = rimY + 7e-3;
    lid.add(p.ss, lathe(lid, [[lr - 4e-3, 4e-3], [lr * 0.75, 0.024], [lr * 0.4, 0.035], [0, 0.038]], n), [cx, ly, cz]);
    lid.add(p.ss, torus(lid, lr - 4e-3, 4e-3, "y", Math.PI * 2, n, 8), [cx, ly + 1e-3, cz]);
    if (lid.fine(1)) lid.add(p.ss, lathe(lid, [[0, 0.034], [lr * 0.4, 0.031], [lr * 0.75, 0.02], [lr - 6e-3, 5e-4]], n), [cx, ly, cz]);
    lid.add(p.ssBright, pipe(lid, [[cx - 0.07, ly + 0.012, cz + lr - 0.03], [cx - 0.07, ly + 0.04, cz + lr + 0.01], [cx + 0.07, ly + 0.04, cz + lr + 0.01], [cx + 0.07, ly + 0.012, cz + lr - 0.03]], 8e-3, 0.02, 12));
    for (const sxx of [-1, 1]) lid.add(p.ss, rbox(lid, 0.014, 0.012, 0.09, 3e-3), [cx + sxx * 0.06, ly + 0.012, cz - lr + 0.02], [0.2, 0, 0]);
    lid.add(p.ssBright, cyl(lid, 0.01, 0.15, "x", 14), [cx, hinge[1], hinge[2]]);
  });
  s.add(p.ss, rbox(s, 0.2, 0.05, 0.05, 5e-3), [cx, rimY - 0.012, cz - R - 0.035]);
  if (s.fine(1)) s.add(p.ssBright, cyl(s, 0.018, 0.19, "x", 18), [cx, rimY + 0.012, cz - R - 0.06]);
  if (s.fine(2)) for (let i = 0; i < 9; i++) s.add(p.ssDull, torus(s, 0.0205, 25e-4, "x", Math.PI * 2, 14, 5), [cx - 0.09 + i * 0.0225, rimY + 0.012, cz - R - 0.06]);
  return (b) => {
    const bub = new Bubbles(stockFoam(), s.fine(2) ? 50 : 20, [cx, 0.6, cz], 0.5, 0.5, 5e-3, true);
    b.group.add(bub.mesh);
    let level = 0.6;
    let surf = 0.7;
    let rad = R;
    const setLevel = (v) => {
      level = Math.min(1, Math.max(0, v));
      const bottom = yc - R;
      surf = bottom + 4e-3 + level * (0.895 - bottom);
      rad = surf < yc ? Math.sqrt(Math.max(0, R * R - (yc - surf) * (yc - surf))) : R;
      const j = b.joints.get("contents");
      if (j) {
        j.visible = level > 5e-3;
        j.position.set(cx, surf, cz);
        j.scale.set(rad, 1, rad);
      }
      bub.at = [cx, surf + 5e-4, cz];
      bub.w = bub.d = rad * 1.6;
    };
    setLevel(level);
    return {
      glows: [lamp],
      open: (f) => turnJoint(b.joints.get("kettle_lid"), "x", -Math.min(1, Math.max(0, f)) * 1.396),
      set: (name, v) => {
        if (name === "level") setLevel(v);
        else if (name === "lid") turnJoint(b.joints.get("kettle_lid"), "x", -Math.min(1, Math.max(0, v)) * 1.396);
        else if (name === "heat") {
          lamp.emissiveIntensity = v > 0.05 ? 2 : 0;
          turnJoint(b.joints.get(tk), "z", -v * 1.5 * Math.PI);
        }
      },
      tick: (t, _dt, load) => bub.tick(t, level > 0.02 ? 0.25 + 0.5 * load : 0)
    };
  };
};
var elementTex = null;
function elementGlowMap() {
  if (elementTex) return elementTex;
  const [c, x] = canvas2d(8, 512);
  const g = x.createLinearGradient(0, 0, 0, 512);
  g.addColorStop(0, "#000000");
  g.addColorStop(0.012, "#000000");
  g.addColorStop(0.04, "#ffffff");
  g.addColorStop(0.96, "#ffffff");
  g.addColorStop(0.988, "#000000");
  g.addColorStop(1, "#000000");
  x.fillStyle = g;
  x.fillRect(0, 0, 8, 512);
  return elementTex = canvasTex(c, true);
}
var stripWarmer = (s, e) => {
  const p = palette();
  const { w, d, h } = e;
  const bodyH = 0.05;
  const cap = 0.018;
  const xc0 = 0.014;
  const [x0, x1] = [xc0 + cap, w - xc0 - cap];
  const glow = heatMaterial(3420205, elementGlowMap(), null, 0.5, 0.65);
  const spill = s.fine(1) ? spillMaterial() : null;
  const pilot = s.fine(2) ? lampMaterial(16753178) : null;
  const refl = s.fine(1) ? reflectorMat() : p.ssBright;
  const ee = 15e-4;
  const yb = 12e-4;
  const [zF, zB] = [-ee, -d + ee];
  const [rc, rr, lipW, tl] = [6e-3, 3e-3, 0.02, 25e-4];
  const ca = s.seg(6, 2);
  const sec = [
    [zF - lipW, yb + tl],
    [zF - lipW, yb],
    [zF - lipW, yb],
    ...arc2([zF - rr, yb + rr], rr, -Math.PI / 2, 0, ca),
    ...arc2([zF - rc, bodyH - rc], rc, 0, Math.PI / 2, ca)
  ];
  if (s.fine(2)) {
    const n = 7;
    for (let k = 0; k < n; k++) {
      const zc2 = zF - rc - 0.012 - (d - 2 * ee - 2 * rc - 0.024) * k / (n - 1);
      sec.push([zc2 + 34e-4, bodyH], [zc2 + 22e-4, bodyH + 16e-4], [zc2, bodyH + 22e-4], [zc2 - 22e-4, bodyH + 16e-4], [zc2 - 34e-4, bodyH]);
    }
  }
  sec.push(...arc2([zB + rc, bodyH - rc], rc, Math.PI / 2, Math.PI, ca), ...arc2([zB + rr, yb + rr], rr, Math.PI, Math.PI * 1.5, ca), [zB + lipW, yb], [zB + lipW, yb], [zB + lipW, yb + tl]);
  s.add(p.alu, sweepX(sec, x0, x1));
  const zc = -d / 2;
  const yv = bodyH - 4e-3;
  const ye = yb + tl + 4e-4;
  const a = d / 2 - ee - lipW;
  const f = a * a / (4 * (yv - ye));
  const [ey, ez] = [yv - f, zc];
  const pn = s.seg(28, 8);
  const para = [];
  for (let i = 0; i <= pn; i++) {
    const z = zc - a + 2 * a * i / pn;
    para.push([z, yv - (z - zc) * (z - zc) / (4 * f)]);
  }
  s.add(refl, sweepX([[zc - a - 4e-3, ye], [zc - a, ye], ...para, [zc + a, ye], [zc + a + 4e-3, ye]], x0, x1));
  if (spill) {
    const g = sweepX(para.map(([z, y]) => [z, y - 5e-4]), x0, x1);
    const uv = g.attributes.uv;
    for (let i = 0; i < uv.count; i++) uv.setXY(i, 0.14 + 0.72 * uv.getX(i), 1 - Math.min(0.5, Math.abs(2 * uv.getY(i) - 1) * 0.8));
    s.add(spill, g);
  }
  s.add(glow, cyl(s, 42e-4, x1 - x0 - 4e-3, "x", 14), [w / 2, ey, ez]);
  for (const x of [x0 + 7e-3, x1 - 7e-3]) {
    s.add(p.ceramic, s.fine(1) ? lathe(s, [[46e-4, 0], [85e-4, 0], [95e-4, 2e-3], [95e-4, 0.012], [85e-4, 0.014], [46e-4, 0.014]], 16).rotateZ(x < w / 2 ? -Math.PI / 2 : Math.PI / 2) : cyl(s, 95e-4, 0.014, "x", 8), [x < w / 2 ? x - 7e-3 : x + 7e-3, ey, ez]);
  }
  if (s.fine(1))
    for (const fx of [0.33, 0.67]) {
      const x = x0 + (x1 - x0) * fx;
      s.add(p.ssBright, pipe(s, [[x, yv - 5e-4, ez], [x, ey + 58e-4, ez]], 11e-4, 11e-4, 6));
      s.add(p.ssBright, torus(s, 52e-4, 11e-4, "x", Math.PI * 2, 18, 6), [x, ey, ez]);
    }
  for (const [cx, sx] of [[xc0, -1], [w - xc0 - cap, 1]]) {
    const ch = bodyH + 28e-4;
    if (s.fine(1)) {
      const g = plate(s, roundRect(d - 24e-4, ch - 24e-4, 65e-4, d / 2, ch / 2), cap, 12e-4, 6).rotateY(Math.PI / 2);
      s.add(p.ss, g, [cx, 0, 0]);
    } else s.add(p.ss, box(cap, ch, d), [cx + cap / 2, ch / 2, -d / 2]);
    if (s.fine(2))
      for (const [zz, yy] of [[-0.022, 0.012], [-d + 0.022, 0.012], [-0.022, ch - 0.012], [-d + 0.022, ch - 0.012]])
        screw(s, p.ssBright, [sx < 0 ? cx : cx + cap, yy, zz], 26e-4, [0, sx * Math.PI / 2, 0]);
  }
  const xo = w - xc0;
  const [tz, lz, my] = [-d / 2 + 0.016, -d / 2 - 0.018, bodyH / 2];
  s.add(p.ss, rbox(s, 25e-4, 0.032, 0.07, 12e-4), [xo + 125e-5, my, -d / 2]);
  s.add(p.ssBright, cyl(s, 42e-4, 4e-3, "x", 14), [xo + 45e-4, my, tz]);
  if (s.fine(1)) s.add(p.ssBright, new THREE6.CylinderGeometry(68e-4, 68e-4, 22e-4, 6).rotateZ(Math.PI / 2), [xo + 36e-4, my, tz]);
  const sw = s.joint("toggle", [xo + 65e-4, my, tz]);
  sw.add(p.ssBright, cyl(sw, 17e-4, 62e-4, "x", 8, 12e-4).translate(31e-4, 0, 0), [0, 0, 0], [0, 0, 0.35]);
  if (s.fine(2)) sw.add(p.ssBright, ball(sw, 17e-4, 10).translate(62e-4, 0, 0), [0, 0, 0], [0, 0, 0.35]);
  if (pilot) {
    s.add(p.ssBright, torus(s, 58e-4, 12e-4, "x", Math.PI * 2, 20, 6), [xo + 28e-4, my, lz]);
    s.add(pilot, lathe(s, [[52e-4, 0], [52e-4, 8e-4], [42e-4, 28e-4], [26e-4, 42e-4], [0, 45e-4]], 18).rotateZ(-Math.PI / 2), [xo + 25e-4, my, lz]);
  }
  const cz = -d * 0.72;
  s.add(p.rubber, lathe(s, [[0, 0], [72e-4, 0], [68e-4, 25e-4], [52e-4, 6e-3], [42e-4, 85e-4], [0, 85e-4]], 14).rotateZ(Math.PI / 2), [xc0, my, cz]);
  s.add(p.rubber, pipe(s, [[xc0 - 4e-3, my, cz], [41e-4, my, cz], [41e-4, h, cz]], 33e-4, 45e-4, 10));
  ratingPlate(s, "elec120", [w * 0.7, my, zB], 0.06, 0.03, [0, Math.PI, 0]);
  for (const x of [0.22, w - 0.22]) {
    if (s.fine(2)) {
      const crown = roundRect(0.05, d - 0.02, 2e-3, 0, 0);
      for (const z of [0.045, d - 0.045]) crown.holes.push(rectPath(new THREE6.Path(), 85e-4, 0.022, 42e-4, 0, z - d / 2, true));
      s.add(p.ss, xzPlate(s, crown, 2e-3), [x, h - 2e-3, -d / 2]);
    } else s.add(p.ss, sheet(s, 0.05, 2e-3, d - 0.02, 6e-4), [x, h - 1e-3, -d / 2]);
    for (const z of [-0.016, -d + 0.016]) s.add(p.ss, sheet(s, 0.05, h - bodyH - 2e-3, 2e-3, 6e-4), [x, (h - 2e-3 + bodyH) / 2, z]);
  }
  return (b) => ({
    glows: [glow],
    set: (name, v) => {
      if (name === "heat") {
        setRedHeat(glow, v, 1.05);
        if (spill) setSpill(spill, v, 0.22);
        if (pilot) pilot.emissiveIntensity = v > 0.05 ? 1.3 : 0;
        turnJoint(b.joints.get("toggle"), "y", 0);
        turnJoint(b.joints.get("toggle"), "z", v > 0.05 ? -0.7 : 0);
      }
    }
  });
};
register({
  "NSF-HEATLAMP-STRIP-48": stripWarmer,
  "NSF-KETTLE-40GAL": kettle,
  "NSF-TILT-SKILLET-40GAL": tiltSkillet,
  "NSF-INDUCTION-HOB-2Z": inductionHob,
  "NSF-INDUCTION-SUITE-4Z": inductionSuite,
  "NSF-SALAMANDER-36": salamander,
  "NSF-FRYER-TWIN-50LB": fryer,
  "NSF-CHARBROILER-36": charbroiler,
  "NSF-GRIDDLE-24": griddle(),
  "NSF-GRIDDLE-36": griddle(),
  "NSF-GRIDDLE-48": griddle()
});

// frankensim:ovens
import * as THREE7 from "three";
function canvas2d2(w, h) {
  const c = document.createElement("canvas");
  c.width = w;
  c.height = h;
  return [c, c.getContext("2d")];
}
function ctex(c, srgb = true) {
  const t = new THREE7.CanvasTexture(c);
  t.colorSpace = srgb ? THREE7.SRGBColorSpace : THREE7.NoColorSpace;
  t.anisotropy = 8;
  t.needsUpdate = true;
  return t;
}
function rng2(seed) {
  let s = seed >>> 0;
  return () => {
    s = s * 1664525 + 1013904223 >>> 0;
    return s / 4294967296;
  };
}
function rrect(x, x0, y0, w, h, r) {
  x.beginPath();
  x.moveTo(x0 + r, y0);
  x.arcTo(x0 + w, y0, x0 + w, y0 + h, r);
  x.arcTo(x0 + w, y0 + h, x0, y0 + h, r);
  x.arcTo(x0, y0 + h, x0, y0, r);
  x.arcTo(x0, y0, x0 + w, y0, r);
  x.closePath();
}
function combiUi() {
  const [c, x] = canvas2d2(512, 640);
  x.scale(2, 2);
  const g = x.createLinearGradient(0, 0, 0, 320);
  g.addColorStop(0, "#0d1822");
  g.addColorStop(1, "#05090d");
  x.fillStyle = g;
  x.fillRect(0, 0, 256, 320);
  x.fillStyle = "#1b2a36";
  x.fillRect(12, 14, 232, 2);
  for (let i = 0; i < 4; i++) {
    x.fillStyle = i === 1 ? "#f2a23a" : "#3a4c5a";
    rrect(x, 14 + i * 60, 24, 48, 8, 4);
    x.fill();
  }
  x.lineCap = "round";
  x.lineWidth = 12;
  x.strokeStyle = "#23323e";
  x.beginPath();
  x.arc(128, 132, 72, Math.PI * 0.75, Math.PI * 2.25);
  x.stroke();
  x.strokeStyle = "#f2a23a";
  x.beginPath();
  x.arc(128, 132, 72, Math.PI * 0.75, Math.PI * 1.82);
  x.stroke();
  x.lineWidth = 6;
  x.strokeStyle = "#3aa6f2";
  x.beginPath();
  x.arc(128, 132, 56, Math.PI * 0.75, Math.PI * 1.35);
  x.stroke();
  x.fillStyle = "#f4f7fa";
  x.font = "bold 44px sans-serif";
  x.textAlign = "center";
  x.fillText("185\xB0", 128, 142);
  x.font = "16px sans-serif";
  x.fillStyle = "#8fa3b3";
  x.fillText("72\xB0", 128, 172);
  const modes = [
    ["#3aa6f2", 52],
    ["#f2633a", 128],
    ["#b05cf2", 204]
  ];
  for (const [col, cx] of modes) {
    x.fillStyle = "#142230";
    x.beginPath();
    x.arc(cx, 238, 26, 0, Math.PI * 2);
    x.fill();
    x.strokeStyle = col;
    x.lineWidth = cx === 204 ? 4 : 2;
    x.stroke();
    x.fillStyle = col;
    if (cx === 52) for (const [dx, dy, r] of [[-7, 3, 7], [3, -3, 9], [11, 4, 6]]) {
      x.beginPath();
      x.arc(cx + dx, 238 + dy, r, 0, Math.PI * 2);
      x.fill();
    }
    else
      for (let k = 0; k < 4; k++) {
        x.save();
        x.translate(cx, 238);
        x.rotate(k * Math.PI / 2 + (cx === 204 ? 0.4 : 0));
        x.beginPath();
        x.ellipse(8, 0, 9, 4, 0.3, 0, Math.PI * 2);
        x.fill();
        x.restore();
      }
  }
  x.fillStyle = "#23323e";
  rrect(x, 20, 288, 216, 8, 4);
  x.fill();
  x.fillStyle = "#4ade80";
  rrect(x, 20, 288, 132, 8, 4);
  x.fill();
  x.fillStyle = "#c9d6e0";
  x.font = "14px sans-serif";
  x.textAlign = "left";
  x.fillText("12:40", 20, 282);
  x.textAlign = "right";
  x.fillText("20:00", 236, 282);
  return c;
}
function keypadArt() {
  const [c, x] = canvas2d2(192, 384);
  x.fillStyle = "#1c1f23";
  x.fillRect(0, 0, 192, 384);
  const keys = ["1", "2", "3", "4", "5", "6", "7", "8", "9", "\xD72", "0", "+30"];
  x.textAlign = "center";
  x.textBaseline = "middle";
  for (let i = 0; i < 12; i++) {
    const cx = 18 + i % 3 * 58;
    const cy = 16 + Math.floor(i / 3) * 62;
    x.fillStyle = "#2f343a";
    rrect(x, cx, cy, 48, 50, 7);
    x.fill();
    x.strokeStyle = "#6b737c";
    x.lineWidth = 1.5;
    x.stroke();
    x.fillStyle = "#eef1f4";
    x.font = i === 9 || i === 11 ? "bold 17px sans-serif" : "bold 24px sans-serif";
    x.fillText(keys[i], cx + 24, cy + 26);
  }
  for (const [col, cx, sym] of [
    ["#b8322c", 18, "stop"],
    ["#2f9a52", 104, "start"]
  ]) {
    x.fillStyle = col;
    rrect(x, cx, 268, 70, 96, 9);
    x.fill();
    x.fillStyle = "#ffffff";
    if (sym === "stop") x.fillRect(cx + 23, 304, 24, 24);
    else {
      x.beginPath();
      x.moveTo(cx + 25, 300);
      x.lineTo(cx + 50, 316);
      x.lineTo(cx + 25, 332);
      x.closePath();
      x.fill();
    }
  }
  return c;
}
function readout(text, col, w = 256, h = 96, sub) {
  const [c, x] = canvas2d2(w, h);
  x.fillStyle = "#06090b";
  x.fillRect(0, 0, w, h);
  x.fillStyle = col;
  x.shadowColor = col;
  x.shadowBlur = 8;
  x.font = `bold ${Math.round(h * 0.62)}px monospace`;
  x.textAlign = "center";
  x.textBaseline = "middle";
  x.fillText(text, w / 2, h * (sub ? 0.42 : 0.52));
  if (sub) {
    x.shadowBlur = 3;
    x.font = `${Math.round(h * 0.2)}px sans-serif`;
    x.fillText(sub, w / 2, h * 0.84);
  }
  return c;
}
function dialFace(max, major, red, unit) {
  const S = 256;
  const [c, x] = canvas2d2(S, S);
  x.fillStyle = "#f4f2ec";
  x.fillRect(0, 0, S, S);
  const cx = S / 2;
  const a0 = Math.PI * 0.75;
  const span = Math.PI * 1.5;
  const ang = (v) => a0 + v / max * span;
  x.strokeStyle = "#c8302a";
  x.lineWidth = 10;
  x.beginPath();
  x.arc(cx, cx, 100, ang(red), ang(max));
  x.stroke();
  x.strokeStyle = "#16181b";
  const minor = major / 5;
  for (let v = 0; v <= max + 1e-6; v += minor) {
    const a = ang(v);
    const big = Math.abs(v / major - Math.round(v / major)) < 1e-6;
    x.lineWidth = big ? 3 : 1.4;
    x.beginPath();
    x.moveTo(cx + Math.cos(a) * (big ? 86 : 94), cx + Math.sin(a) * (big ? 86 : 94));
    x.lineTo(cx + Math.cos(a) * 106, cx + Math.sin(a) * 106);
    x.stroke();
    if (big) {
      x.fillStyle = "#16181b";
      x.font = "bold 19px sans-serif";
      x.textAlign = "center";
      x.textBaseline = "middle";
      x.fillText(String(Math.round(v)), cx + Math.cos(a) * 68, cx + Math.sin(a) * 68);
    }
  }
  x.font = "bold 18px sans-serif";
  x.fillText(unit, cx, cx + 52);
  x.strokeStyle = "#16181b";
  x.lineWidth = 4;
  x.beginPath();
  x.arc(cx, cx, 124, 0, Math.PI * 2);
  x.stroke();
  return c;
}
function noiseField(seed) {
  const r = rng2(seed);
  const lat = new Float32Array(64 * 64);
  for (let i = 0; i < lat.length; i++) lat[i] = r();
  return (u, v) => {
    const i = Math.floor(u);
    const j = Math.floor(v);
    const fu = u - i;
    const fv = v - j;
    const su = fu * fu * (3 - 2 * fu);
    const sv = fv * fv * (3 - 2 * fv);
    const at = (a2, b2) => lat[(a2 & 63) + (b2 & 63) * 64];
    const [a, b, c, d] = [at(i, j), at(i + 1, j), at(i, j + 1), at(i + 1, j + 1)];
    return a + (b - a) * su + (c - a) * sv + (a - b - c + d) * su * sv;
  };
}
function fbm(n, u, v, oct = 5) {
  let a = 0;
  let amp = 0.5;
  let f = 1;
  let norm = 0;
  for (let k = 0; k < oct; k++) {
    a += amp * n(u * f + k * 17.3, v * f + k * 9.1);
    norm += amp;
    f *= 2.03;
    amp *= 0.5;
  }
  return a / norm;
}
function sstep(a, b, t) {
  const k = Math.max(0, Math.min(1, (t - a) / (b - a)));
  return k * k * (3 - 2 * k);
}
function wisp(seed) {
  const W = 96;
  const H = 192;
  const [c, x] = canvas2d2(W, H);
  const img = x.createImageData(W, H);
  const n = noiseField(seed);
  for (let py = 0; py < H; py++) {
    const v = py / (H - 1);
    const up = 1 - v;
    const cx = 0.5 + 0.34 * (fbm(n, 1.3, v * 1.8, 3) - 0.5) * up;
    const half = 0.09 + 0.24 * up;
    for (let px = 0; px < W; px++) {
      const u = px / (W - 1);
      const dx = (u - cx) / half;
      const env = Math.exp(-dx * dx * 1.8) * sstep(0, 0.3, v) * sstep(0, 0.22, up);
      const warp = fbm(n, u * 2.6 + 4.1, v * 1.4 + 2.7, 3);
      const f = fbm(n, u * 3.8 + warp * 2.4, v * 2.1 - warp * 1.3, 5);
      const strands = sstep(0.42, 0.8, f);
      const fine = 0.55 + 0.45 * sstep(0.35, 0.85, fbm(n, u * 9 + 31, v * 5 + 7, 3));
      const a = Math.min(1, env * strands * fine * 1.25);
      const o = (py * W + px) * 4;
      img.data[o] = 255;
      img.data[o + 1] = 255;
      img.data[o + 2] = 255;
      img.data[o + 3] = Math.round(255 * a);
    }
  }
  x.putImageData(img, 0, 0);
  return c;
}
var wispTexs = null;
function wisps() {
  if (!wispTexs) wispTexs = [301, 302, 303, 304].map((sd) => ctex(wisp(sd)));
  return wispTexs;
}
function fritGeom(s, W, H, cx, cy, win, r) {
  const sh = roundRect(W, H, 3e-3, cx, cy);
  rectPath(sh, win.x1 - win.x0, win.y1 - win.y0, r, (win.x0 + win.x1) / 2, (win.y0 + win.y1) / 2, true);
  return new THREE7.ShapeGeometry(sh, s.seg(10, 3));
}
function pane(s, face, edge, w, h, t, at) {
  s.add(face, new THREE7.PlaneGeometry(w, h), [at[0], at[1], at[2] + t / 2]);
  s.add(face, new THREE7.PlaneGeometry(w, h).rotateY(Math.PI), [at[0], at[1], at[2] - t / 2]);
  if (!s.fine(1)) return;
  for (const sg of [-1, 1]) {
    s.add(edge, new THREE7.PlaneGeometry(t, h).rotateY(sg * Math.PI / 2), [at[0] + sg * w / 2, at[1], at[2]]);
    s.add(edge, new THREE7.PlaneGeometry(w, t).rotateX(-sg * Math.PI / 2), [at[0], at[1] + sg * h / 2, at[2]]);
  }
}
function layerGlass(root) {
  const fm = mats();
  root.traverse((o) => {
    const m = o;
    if (!m.isMesh) return;
    if (m.material === fm.paneClear) m.renderOrder = 3;
    else if (m.material === fm.paneEdge) m.renderOrder = 4;
    else if (m.material === fm.paneSmoke) m.renderOrder = 5;
  });
}
function covePts(cx, cy, r, a0, a1, n) {
  const out = [];
  for (let i = 0; i <= n; i++) {
    const a = a0 + (a1 - a0) * i / n;
    out.push([cx + r * Math.cos(a), cy + r * Math.sin(a), -Math.cos(a), -Math.sin(a)]);
  }
  return out;
}
function sweepZ(pts, z0, z1, t) {
  const pos = [];
  const nrm = [];
  const idx = [];
  const quad3 = (a, b, c, d, nx, ny, nz) => {
    const P2 = (i) => new THREE7.Vector3(pos[i * 3], pos[i * 3 + 1], pos[i * 3 + 2]);
    const fn = new THREE7.Vector3().subVectors(P2(b), P2(a)).cross(new THREE7.Vector3().subVectors(P2(c), P2(a)));
    if (fn.x * nx + fn.y * ny + fn.z * nz >= 0) idx.push(a, b, c, a, c, d);
    else idx.push(a, c, b, a, d, c);
  };
  for (const [off, flip] of [
    [0, 1],
    [t, -1]
  ]) {
    const o = pos.length / 3;
    for (const [x, y, nx, ny] of pts)
      for (const z of [z0, z1]) {
        pos.push(x - nx * off, y - ny * off, z);
        nrm.push(nx * flip, ny * flip, 0);
      }
    for (let i = 0; i < pts.length - 1; i++) {
      const a = o + i * 2;
      const [nx, ny] = [pts[i][2] + pts[i + 1][2], pts[i][3] + pts[i + 1][3]];
      quad3(a, a + 2, a + 3, a + 1, nx * flip, ny * flip, 0);
    }
  }
  for (const [i, j] of [
    [0, 1],
    [pts.length - 1, pts.length - 2]
  ]) {
    const [x, y, nx, ny] = pts[i];
    const tx = x - pts[j][0];
    const ty = y - pts[j][1];
    const tl = Math.hypot(tx, ty) || 1;
    const o = pos.length / 3;
    for (const [px, py] of [
      [x, y],
      [x - nx * t, y - ny * t]
    ])
      for (const z of [z0, z1]) {
        pos.push(px, py, z);
        nrm.push(tx / tl, ty / tl, 0);
      }
    quad3(o, o + 2, o + 3, o + 1, tx, ty, 0);
  }
  const g = new THREE7.BufferGeometry();
  g.setAttribute("position", new THREE7.Float32BufferAttribute(pos, 3));
  g.setAttribute("normal", new THREE7.Float32BufferAttribute(nrm, 3));
  g.setIndex(idx);
  return g;
}
function planarUV(g, bounds) {
  g.computeBoundingBox();
  const b = bounds ?? new THREE7.Box2(new THREE7.Vector2(g.boundingBox.min.x, g.boundingBox.min.y), new THREE7.Vector2(g.boundingBox.max.x, g.boundingBox.max.y));
  const p = g.attributes.position;
  const uv = new Float32Array(p.count * 2);
  const [sx, sy] = [b.max.x - b.min.x || 1, b.max.y - b.min.y || 1];
  for (let i = 0; i < p.count; i++) {
    uv[i * 2] = (p.getX(i) - b.min.x) / sx;
    uv[i * 2 + 1] = (p.getY(i) - b.min.y) / sy;
  }
  g.setAttribute("uv", new THREE7.BufferAttribute(uv, 2));
  return g;
}
function tracePath(x, pts, b, S) {
  const sx = S / (b.max.x - b.min.x);
  const sy = S / (b.max.y - b.min.y);
  x.beginPath();
  for (const [i, q] of pts.entries()) {
    const [cx, cy] = [(q.x - b.min.x) * sx, S - (q.y - b.min.y) * sy];
    if (i) x.lineTo(cx, cy);
    else x.moveTo(cx, cy);
  }
  x.closePath();
}
function breadShape() {
  const s = new THREE7.Shape();
  s.moveTo(-0.036, -0.052);
  s.lineTo(0.036, -0.052);
  s.quadraticCurveTo(0.047, -0.052, 0.047, -0.041);
  s.lineTo(0.049, 0.014);
  s.bezierCurveTo(0.05, 0.021, 0.056, 0.023, 0.0555, 0.032);
  s.bezierCurveTo(0.054, 0.051, 0.031, 0.06, 0, 0.06);
  s.bezierCurveTo(-0.031, 0.06, -0.054, 0.051, -0.0555, 0.032);
  s.bezierCurveTo(-0.056, 0.023, -0.05, 0.021, -0.049, 0.014);
  s.lineTo(-0.047, -0.041);
  s.quadraticCurveTo(-0.047, -0.052, -0.036, -0.052);
  return s;
}
function breadArt(toasted) {
  const S = 512;
  const shape = breadShape();
  const pts = shape.getPoints(30);
  const b = new THREE7.Box2().setFromPoints(pts);
  const [c, x] = canvas2d2(S, S);
  const [cb, xb] = canvas2d2(S, S);
  const crust = toasted ? "#6a3816" : "#b87a3e";
  x.fillStyle = crust;
  x.fillRect(0, 0, S, S);
  xb.fillStyle = "#6e6e6e";
  xb.fillRect(0, 0, S, S);
  for (const ctx of [x, xb]) {
    ctx.save();
    tracePath(ctx, pts, b, S);
    ctx.clip();
  }
  x.fillStyle = toasted ? "#d9a35c" : "#efe3c9";
  x.fillRect(0, 0, S, S);
  xb.fillStyle = "#9a9a9a";
  xb.fillRect(0, 0, S, S);
  const r = rng2(toasted ? 61 : 62);
  for (let i = 0; i < 3200; i++) {
    const px = r() * S;
    const py = r() * S;
    const big = r() < 0.04;
    const rx = big ? 3 + r() * 5 : 0.8 + r() * 2.2;
    const ry = rx * (1.1 + r() * 0.9);
    const rot = (r() - 0.5) * 0.8;
    const shade = r();
    x.fillStyle = toasted ? `rgba(${110 + shade * 40 | 0},${58 + shade * 30 | 0},${22 + shade * 14 | 0},${0.35 + r() * 0.35})` : `rgba(${176 + shade * 30 | 0},${150 + shade * 26 | 0},${112 + shade * 20 | 0},${0.3 + r() * 0.35})`;
    x.beginPath();
    x.ellipse(px, py, rx, ry, rot, 0, Math.PI * 2);
    x.fill();
    xb.fillStyle = `rgba(30,30,30,${0.5 + r() * 0.4})`;
    xb.beginPath();
    xb.ellipse(px, py, rx, ry, rot, 0, Math.PI * 2);
    xb.fill();
    x.fillStyle = toasted ? "rgba(238,190,120,0.35)" : "rgba(255,250,236,0.45)";
    x.beginPath();
    x.ellipse(px - rx * 0.35, py - ry * 0.5, rx * 0.7, ry * 0.35, rot, 0, Math.PI * 2);
    x.fill();
  }
  if (toasted) {
    for (let i = 0; i < 90; i++) {
      const px = r() * S;
      const py = r() * S;
      const rad = 18 + r() * 60;
      const g2 = x.createRadialGradient(px, py, 0, px, py, rad);
      g2.addColorStop(0, `rgba(122,62,20,${0.18 + r() * 0.22})`);
      g2.addColorStop(1, "rgba(122,62,20,0)");
      x.fillStyle = g2;
      x.fillRect(px - rad, py - rad, rad * 2, rad * 2);
    }
    x.globalCompositeOperation = "multiply";
    const g = x.createRadialGradient(S / 2, S * 0.52, S * 0.12, S / 2, S * 0.52, S * 0.62);
    g.addColorStop(0, "rgb(255,246,226)");
    g.addColorStop(1, "rgb(150,96,56)");
    x.fillStyle = g;
    x.fillRect(0, 0, S, S);
    x.globalCompositeOperation = "source-over";
  }
  x.strokeStyle = toasted ? "rgba(92,48,18,0.35)" : "rgba(196,144,84,0.4)";
  x.lineWidth = 34;
  tracePath(x, pts, b, S);
  x.stroke();
  x.strokeStyle = crust;
  x.lineWidth = 18;
  tracePath(x, pts, b, S);
  x.stroke();
  xb.strokeStyle = "#5a5a5a";
  xb.lineWidth = 18;
  tracePath(xb, pts, b, S);
  xb.stroke();
  x.restore();
  xb.restore();
  return { map: ctex(c), bump: ctex(cb, false) };
}
function fryArt() {
  const [c, x] = canvas2d2(128, 32);
  x.fillStyle = "#e8b45e";
  x.fillRect(0, 0, 128, 32);
  const g = x.createLinearGradient(0, 0, 128, 0);
  g.addColorStop(0, "rgba(160,96,40,0.6)");
  g.addColorStop(0.1, "rgba(196,126,52,0.3)");
  g.addColorStop(0.3, "rgba(196,126,52,0)");
  g.addColorStop(0.72, "rgba(196,126,52,0)");
  g.addColorStop(0.9, "rgba(196,126,52,0.3)");
  g.addColorStop(1, "rgba(160,96,40,0.6)");
  x.fillStyle = g;
  x.fillRect(0, 0, 128, 32);
  for (const v of [6, 14, 22, 30]) {
    const g2 = x.createLinearGradient(0, v - 3, 0, v + 3);
    g2.addColorStop(0, "rgba(184,110,40,0)");
    g2.addColorStop(0.5, "rgba(184,110,40,0.32)");
    g2.addColorStop(1, "rgba(184,110,40,0)");
    x.fillStyle = g2;
    x.fillRect(0, v - 3, 128, 6);
  }
  const r = rng2(93);
  for (let i = 0; i < 160; i++) {
    x.fillStyle = r() < 0.7 ? `rgba(170,96,34,${0.15 + r() * 0.3})` : `rgba(255,236,180,${0.2 + r() * 0.3})`;
    x.beginPath();
    x.ellipse(r() * 128, r() * 32, 1 + r() * 3, 0.6 + r() * 1.2, 0, 0, Math.PI * 2);
    x.fill();
  }
  return c;
}
function fryGeom(L2, a, bow, roll) {
  const nL = 5;
  const sec = [];
  const c = a * 0.13;
  for (let k = 0; k < 4; k++) {
    const f = k * Math.PI / 2 + roll;
    const [ny, nz] = [Math.cos(f), Math.sin(f)];
    const [ty, tz] = [-nz, ny];
    for (const sg of [-1, 1]) {
      const m = Math.hypot(1, 0.22);
      sec.push([ny * a / 2 + sg * ty * (a / 2 - c), nz * a / 2 + sg * tz * (a / 2 - c), (ny + sg * 0.22 * ty) / m, (nz + sg * 0.22 * tz) / m]);
    }
  }
  sec.push(sec[0]);
  const pos = [];
  const nrm = [];
  const uv = [];
  const idx = [];
  const ring = sec.length;
  for (let i = 0; i <= nL; i++) {
    const u = i / nL;
    const e = 2 * u - 1;
    const sc = 1 - 0.16 * e ** 4;
    const x = e * (L2 / 2);
    const y = bow * (1 - e * e);
    for (const [j, [py, pz, qy, qz]] of sec.entries()) {
      pos.push(x, y + py * sc, pz * sc);
      nrm.push(0, qy, qz);
      uv.push(0.04 + u * 0.92, j / (ring - 1));
    }
  }
  for (let i = 0; i < nL; i++)
    for (let j = 0; j < ring - 1; j++) {
      const a0 = i * ring + j;
      const b0 = a0 + ring;
      idx.push(a0, a0 + 1, b0, a0 + 1, b0 + 1, b0);
    }
  for (const sg of [-1, 1]) {
    const sc = 1 - 0.16;
    const base = pos.length / 3;
    pos.push(sg * (L2 / 2) + sg * a * 0.12, 0, 0);
    nrm.push(sg, 0, 0);
    uv.push(sg < 0 ? 0.16 : 0.84, 0.45);
    for (const [py, pz] of sec) {
      pos.push(sg * (L2 / 2), py * sc, pz * sc);
      nrm.push(sg * 0.8, py / a, pz / a);
      uv.push(sg < 0 ? 0.1 : 0.9, 0.45);
    }
    for (let j = 0; j < ring - 1; j++) sg > 0 ? idx.push(base, base + 1 + j, base + 2 + j) : idx.push(base, base + 2 + j, base + 1 + j);
  }
  const g = new THREE7.BufferGeometry();
  g.setAttribute("position", new THREE7.Float32BufferAttribute(pos, 3));
  g.setAttribute("normal", new THREE7.Float32BufferAttribute(nrm, 3));
  g.setAttribute("uv", new THREE7.Float32BufferAttribute(uv, 2));
  g.setIndex(idx);
  return g;
}
function friesHeapArt() {
  const S = 256;
  const [c, x] = canvas2d2(S, S);
  x.fillStyle = "#8a5a26";
  x.fillRect(0, 0, S, S);
  const r = rng2(94);
  for (let layer = 0; layer < 3; layer++)
    for (let i = 0; i < 150; i++) {
      const len = 26 + r() * 26;
      const wid = 5 + r() * 2;
      x.save();
      x.translate(r() * S, r() * S);
      x.rotate(r() * Math.PI);
      x.shadowColor = "rgba(40,20,5,0.55)";
      x.shadowBlur = 3;
      const k = 0.55 + layer * 0.2 + r() * 0.12;
      const g = x.createLinearGradient(-len / 2, 0, len / 2, 0);
      const base = [246 * k, 205 * k, 128 * k].map((v) => Math.min(255, v | 0)).join(",");
      const tip = [190 * k, 112 * k, 44 * k].map((v) => Math.min(255, v | 0)).join(",");
      g.addColorStop(0, `rgb(${tip})`);
      g.addColorStop(0.2, `rgb(${base})`);
      g.addColorStop(0.8, `rgb(${base})`);
      g.addColorStop(1, `rgb(${tip})`);
      x.fillStyle = g;
      rrect(x, -len / 2, -wid / 2, len, wid, 2);
      x.fill();
      x.restore();
    }
  return c;
}
function flatFood(s, shape, t, bev) {
  const b = new THREE7.Box2().setFromPoints(shape.getPoints(30));
  const fine = s.fine(1);
  const bv = fine ? Math.min(bev, t * 0.45) : 0;
  const g = new THREE7.ExtrudeGeometry(shape, {
    depth: Math.max(1e-4, t - 2 * bv),
    bevelEnabled: bv > 0,
    bevelThickness: bv,
    bevelSize: bv * 0.85,
    bevelSegments: s.fine(2) ? 3 : 1,
    curveSegments: s.fine(2) ? 8 : fine ? 3 : 2
  });
  planarUV(g, b);
  g.translate(0, 0, -(t - 2 * bv) / 2);
  g.rotateX(-Math.PI / 2);
  return g;
}
function offsetOutline(pts, o) {
  const q = pts.length > 2 && pts[0].distanceTo(pts[pts.length - 1]) < 1e-7 ? pts.slice(0, -1) : pts;
  const sg = THREE7.ShapeUtils.isClockWise(q) ? -1 : 1;
  const n = q.length;
  return q.map((p, i) => {
    const a = q[(i + n - 1) % n];
    const b = q[(i + 1) % n];
    const e0 = new THREE7.Vector2(p.x - a.x, p.y - a.y).normalize();
    const e1 = new THREE7.Vector2(b.x - p.x, b.y - p.y).normalize();
    const nn = new THREE7.Vector2(e0.y + e1.y, -(e0.x + e1.x)).normalize().multiplyScalar(sg);
    return new THREE7.Vector2(p.x + nn.x * o, p.y + nn.y * o);
  });
}
function polyDistance(q, x, y) {
  let d2 = Infinity;
  let inside = false;
  for (let i = 0, j = q.length - 1; i < q.length; j = i++) {
    const [a, b] = [q[j], q[i]];
    const [ex, ey] = [b.x - a.x, b.y - a.y];
    const k = Math.max(0, Math.min(1, ((x - a.x) * ex + (y - a.y) * ey) / (ex * ex + ey * ey || 1)));
    const [dx, dy] = [x - a.x - ex * k, y - a.y - ey * k];
    d2 = Math.min(d2, dx * dx + dy * dy);
    if (a.y > y !== b.y > y && x < a.x + (y - a.y) * ex / ey) inside = !inside;
  }
  return inside ? -Math.sqrt(d2) : Math.sqrt(d2);
}
function vacBag(s, mat, shape, t, bev, spec, seed) {
  const { x0, x1, z0, z1, seal, bend } = spec;
  const bendAt = (z) => bend ? bend(z) : 0;
  const inSeal = (x, z) => {
    const u = seal.axis === "x" ? x : z;
    return sstep(seal.a - 4e-3, seal.a, u) * (1 - sstep(seal.b, seal.b + 4e-3, u));
  };
  const sealBox = () => {
    const [w, l] = seal.axis === "x" ? [seal.b - seal.a, z1 - z0] : [x1 - x0, seal.b - seal.a];
    const [ax, az] = seal.axis === "x" ? [(seal.a + seal.b) / 2, (z0 + z1) / 2] : [(x0 + x1) / 2, (seal.a + seal.b) / 2];
    s.add(mat, new THREE7.PlaneGeometry(w, l).rotateX(-Math.PI / 2), [ax, bendAt(az) + 6e-4, az]);
  };
  if (!s.fine(2)) {
    const pts = shape.getPoints(3);
    const bvF2 = Math.min(bev, t * 0.45) * 0.85;
    s.add(mat, flatFood(s, new THREE7.Shape(offsetOutline(pts, bvF2 + 12e-4)), t + 18e-4, Math.min(6e-3, t * 0.4)));
    const nz2 = bend ? 8 : 1;
    const g = new THREE7.PlaneGeometry(x1 - x0, z1 - z0, 1, nz2).rotateX(-Math.PI / 2);
    const pa = g.attributes.position;
    for (let i = 0; i < pa.count; i++) pa.setY(i, bendAt(pa.getZ(i) + (z0 + z1) / 2));
    s.add(mat, g, [(x0 + x1) / 2, 0, (z0 + z1) / 2]);
    sealBox();
    return;
  }
  const q = shape.getPoints(30);
  const qb = new THREE7.Box2().setFromPoints(q);
  const [ocx, ocy] = [(qb.min.x + qb.max.x) / 2, (qb.min.y + qb.max.y) / 2];
  const nf = noiseField(seed);
  const H = t / 2 + 9e-4;
  const bvF = Math.min(bev, t * 0.45) * 0.85;
  const r = bvF + Math.max(45e-4, 0.5 * H);
  const sep = 2e-4;
  const cell = 4e-3;
  const nx = Math.max(2, Math.round((x1 - x0) / cell));
  const nz = Math.max(2, Math.round((z1 - z0) / cell));
  const top = [];
  const bot = [];
  const uv = [];
  for (let j = 0; j <= nz; j++)
    for (let i = 0; i <= nx; i++) {
      const x = x0 + (x1 - x0) * i / nx;
      const z = z0 + (z1 - z0) * j / nz;
      const d = polyDistance(q, x, -z);
      let h = 0;
      if (d <= 0) h = H + 3e-4 * fbm(nf, x * 90, z * 90, 2);
      else if (d < r) h = H * Math.pow(1 - Math.pow(d / r, 2.4), 1 / 2.4);
      let wv = 0;
      if (d > 0) {
        const a = Math.atan2(-z - ocy, x - ocx);
        const ridge = 1 - Math.abs(2 * fbm(nf, Math.cos(a) * 7 + d * 9, Math.sin(a) * 7 + d * 6, 3) - 1);
        const near = sstep(r * 0.5, r + 4e-3, d) * Math.exp(-Math.max(0, d - r) / 0.03);
        wv = 17e-4 * ridge ** 4 * near + 6e-4 * (fbm(nf, x * 26 + 3, z * 26 + 7, 3) - 0.5) * sstep(r, r + 0.012, d);
        wv *= 1 - inSeal(x, z);
      }
      const b = bendAt(z);
      top.push(x, b + wv + h + sep, z);
      bot.push(x, b + wv - h - sep, z);
      uv.push(x / 0.04, z / 0.04);
    }
  const idx = [];
  const idxR = [];
  for (let j = 0; j < nz; j++)
    for (let i = 0; i < nx; i++) {
      const a = j * (nx + 1) + i;
      const [b, c, e] = [a + 1, a + nx + 1, a + nx + 2];
      idx.push(a, c, b, b, c, e);
      idxR.push(a, b, c, b, e, c);
    }
  const film = (pos, ix) => {
    const g = new THREE7.BufferGeometry();
    g.setAttribute("position", new THREE7.Float32BufferAttribute(pos, 3));
    g.setAttribute("uv", new THREE7.Float32BufferAttribute(uv, 2));
    g.setIndex(ix);
    g.computeVertexNormals();
    return g;
  };
  s.add(mat, film(top, idx));
  if (spec.flat) s.add(mat, new THREE7.PlaneGeometry(x1 - x0, z1 - z0).rotateX(Math.PI / 2), [(x0 + x1) / 2, -H - sep, (z0 + z1) / 2]);
  else s.add(mat, film(bot, idxR));
  sealBox();
}
function steakShape() {
  const s = new THREE7.Shape();
  s.moveTo(-0.072, -0.03);
  s.bezierCurveTo(-0.05, -0.058, 0.02, -0.06, 0.058, -0.04);
  s.bezierCurveTo(0.084, -0.024, 0.088, 0.012, 0.072, 0.034);
  s.bezierCurveTo(0.054, 0.058, 0.012, 0.062, -0.022, 0.054);
  s.bezierCurveTo(-0.05, 0.048, -0.074, 0.034, -0.084, 0.012);
  s.bezierCurveTo(-0.09, -4e-3, -0.084, -0.02, -0.072, -0.03);
  return s;
}
function steakArt() {
  const S = 512;
  const pts = steakShape().getPoints(30);
  const b = new THREE7.Box2().setFromPoints(pts);
  const [c, x] = canvas2d2(S, S);
  const r = rng2(71);
  x.fillStyle = "#a2544c";
  x.fillRect(0, 0, S, S);
  x.strokeStyle = "#eadcc6";
  x.lineCap = "round";
  x.lineWidth = 40;
  x.beginPath();
  x.moveTo(S * 0.88, S * 0.18);
  x.bezierCurveTo(S * 0.62, -S * 0.02, S * 0.22, S * 0, S * 0.03, S * 0.36);
  x.stroke();
  x.save();
  tracePath(x, pts, b, S);
  x.clip();
  for (let i = 0; i < 260; i++) {
    const px = r() * S;
    const py = r() * S;
    const rad = 10 + r() * 40;
    const g2 = x.createRadialGradient(px, py, 0, px, py, rad);
    const k = r();
    g2.addColorStop(0, k < 0.5 ? "rgba(178,92,84,0.35)" : "rgba(128,52,50,0.3)");
    g2.addColorStop(1, "rgba(150,70,64,0)");
    x.fillStyle = g2;
    x.fillRect(px - rad, py - rad, rad * 2, rad * 2);
  }
  x.strokeStyle = "rgba(238,224,204,0.7)";
  x.shadowColor = "rgba(238,224,204,0.8)";
  x.shadowBlur = 6;
  x.lineWidth = 9;
  x.beginPath();
  x.moveTo(S * 0.06, S * 0.52);
  x.bezierCurveTo(S * 0.2, S * 0.3, S * 0.6, S * 0.22, S * 0.95, S * 0.42);
  x.stroke();
  x.strokeStyle = "#eadcc6";
  x.lineWidth = 30;
  x.beginPath();
  x.moveTo(S * 0.98, S * 0.12);
  x.bezierCurveTo(S * 0.62, -S * 0.05, S * 0.2, -S * 0.03, -S * 0.02, S * 0.36);
  x.stroke();
  x.shadowColor = "rgba(238,224,204,0.7)";
  x.shadowBlur = 4;
  for (let i = 0; i < 1700; i++) {
    const px = S * (0.08 + r() * 0.88);
    const py = S * (0.3 + Math.sqrt(r()) * 0.68);
    x.fillStyle = `rgba(240,227,208,${0.14 + r() * 0.32})`;
    x.beginPath();
    x.ellipse(px, py, 0.8 + r() * 2.4, 0.5 + r() * 1.1, r() * Math.PI, 0, Math.PI * 2);
    x.fill();
  }
  for (let i = 0; i < 170; i++) {
    let px = S * (0.1 + r() * 0.84);
    let py = S * (0.32 + Math.sqrt(r()) * 0.64);
    let a = r() * Math.PI * 2;
    const n = 2 + Math.floor(r() * 5);
    x.strokeStyle = `rgba(240,226,206,${0.18 + r() * 0.3})`;
    x.lineWidth = 0.9 + r() * 1.8;
    x.beginPath();
    x.moveTo(px, py);
    for (let k = 0; k < n; k++) {
      a += (r() - 0.5) * 1.1;
      px += Math.cos(a) * (3 + r() * 7);
      py += Math.sin(a) * (3 + r() * 7);
      x.lineTo(px, py);
    }
    x.stroke();
  }
  x.shadowBlur = 0;
  const g = x.createRadialGradient(S * 0.02, S * 0.55, 0, S * 0.02, S * 0.55, S * 0.16);
  g.addColorStop(0, "rgba(236,224,204,1)");
  g.addColorStop(0.75, "rgba(236,224,204,0.85)");
  g.addColorStop(1, "rgba(236,224,204,0)");
  x.fillStyle = g;
  x.fillRect(0, 0, S, S);
  x.restore();
  return c;
}
function salmonShape() {
  const s = new THREE7.Shape();
  s.moveTo(-0.08, -0.03);
  s.bezierCurveTo(-0.03, -0.04, 0.05, -0.036, 0.078, -0.022);
  s.bezierCurveTo(0.09, -0.012, 0.09, 0.016, 0.076, 0.026);
  s.bezierCurveTo(0.04, 0.042, -0.04, 0.04, -0.078, 0.03);
  s.bezierCurveTo(-0.088, 0.018, -0.088, -0.022, -0.08, -0.03);
  return s;
}
function salmonArt() {
  const W = 512;
  const H = 256;
  const [c, x] = canvas2d2(W, H);
  const g = x.createLinearGradient(0, 0, 0, H);
  g.addColorStop(0, "#e2734c");
  g.addColorStop(0.55, "#ec8a60");
  g.addColorStop(1, "#f2a27e");
  x.fillStyle = g;
  x.fillRect(0, 0, W, H);
  x.strokeStyle = "rgba(168,84,58,0.6)";
  x.lineWidth = 7;
  x.beginPath();
  x.moveTo(0, H * 0.42);
  x.bezierCurveTo(W * 0.3, H * 0.46, W * 0.7, H * 0.4, W, H * 0.44);
  x.stroke();
  const r = rng2(72);
  for (let i = 0; i < 15; i++) {
    const x0 = -W * 0.04 + i * W * 0.075 + (r() - 0.5) * 6;
    x.strokeStyle = `rgba(250,232,218,${0.7 + r() * 0.25})`;
    x.lineWidth = 2.5 + r() * 2.5;
    x.beginPath();
    x.moveTo(x0 + 22, -4);
    x.quadraticCurveTo(x0 - 6, H * 0.2, x0 + 14, H * 0.42);
    x.quadraticCurveTo(x0 + 34, H * 0.66, x0 + 6, H + 4);
    x.stroke();
  }
  return c;
}
function bagEmboss() {
  const [c, x] = canvas2d2(64, 64);
  x.fillStyle = "#808080";
  x.fillRect(0, 0, 64, 64);
  x.strokeStyle = "#b8b8b8";
  x.lineWidth = 3;
  for (const k of [-64, 0, 64]) {
    x.beginPath();
    x.moveTo(k, 0);
    x.lineTo(k + 64, 64);
    x.moveTo(k + 64, 0);
    x.lineTo(k, 64);
    x.stroke();
  }
  const t = ctex(c, false);
  t.wrapS = t.wrapT = THREE7.RepeatWrapping;
  t.repeat.set(14, 14);
  return t;
}
function wrapped(S, x, y, reach, f) {
  for (const ox of [-S, 0, S])
    for (const oy of [-S, 0, S]) {
      const [px, py] = [x + ox, y + oy];
      if (px > -reach && px < S + reach && py > -reach && py < S + reach) f(px, py);
    }
}
var grey = (v) => {
  const k = Math.max(0, Math.min(255, Math.round(v)));
  return `rgb(${k},${k},${k})`;
};
var tint = (rgb, k) => `rgb(${rgb.map((v) => Math.max(0, Math.min(255, Math.round(v * k)))).join(",")})`;
var mixRgb = (a, b, t) => a.map((v, i) => v + (b[i] - v) * t);
function riceArt() {
  const S = 512;
  const [c, x] = canvas2d2(S, S);
  const [b, y] = canvas2d2(S, S);
  x.fillStyle = "#958b77";
  x.fillRect(0, 0, S, S);
  y.fillStyle = "#000";
  y.fillRect(0, 0, S, S);
  y.globalCompositeOperation = "lighten";
  const r = rng2(73);
  for (let layer = 0; layer < 3; layer++)
    for (let i = 0; i < 560; i++) {
      const [gx, gy, a] = [r() * S, r() * S, r() * Math.PI];
      const len = 45 + r() * 13;
      const wid = 14 + r() * 3;
      const k = 0.84 + layer * 0.07 + r() * 0.04;
      const hgt = 80 + layer * 60 + r() * 30;
      wrapped(S, gx, gy, len, (px, py) => {
        for (const ctx of [x, y]) {
          ctx.save();
          ctx.translate(px, py);
          ctx.rotate(a);
          ctx.scale(1, wid / len);
          const g = ctx.createRadialGradient(-len * 0.06, -len * 0.1, 0, 0, 0, len / 2);
          if (ctx === y) {
            g.addColorStop(0, grey(hgt));
            g.addColorStop(1, grey(hgt * 0.45));
          } else {
            g.addColorStop(0, tint([255, 254, 249], k));
            g.addColorStop(0.6, tint([243, 239, 228], k));
            g.addColorStop(1, tint([200, 192, 172], k));
          }
          ctx.fillStyle = g;
          ctx.beginPath();
          ctx.arc(0, 0, len / 2, 0, Math.PI * 2);
          ctx.fill();
          ctx.restore();
        }
      });
    }
  return [c, b];
}
function crumb(ctx, px, py, rad, rs, a0) {
  ctx.beginPath();
  for (const [k, q] of rs.entries()) {
    const a = a0 + k / rs.length * Math.PI * 2;
    if (k) ctx.lineTo(px + Math.cos(a) * rad * q, py + Math.sin(a) * rad * q);
    else ctx.moveTo(px + Math.cos(a) * rad * q, py + Math.sin(a) * rad * q);
  }
  ctx.closePath();
  ctx.fill();
}
function chiliArt() {
  const S = 512;
  const [c, x] = canvas2d2(S, S);
  const [b, y] = canvas2d2(S, S);
  x.fillStyle = "#47190b";
  x.fillRect(0, 0, S, S);
  y.fillStyle = grey(40);
  y.fillRect(0, 0, S, S);
  const r = rng2(37);
  const pool = (n, alpha) => {
    for (let i = 0; i < n; i++) {
      const [px0, py0, rad] = [r() * S, r() * S, 30 + r() * 70];
      const col = r() < 0.5 ? "116,40,14" : "50,17,7";
      wrapped(S, px0, py0, rad, (px, py) => {
        const g = x.createRadialGradient(px, py, 0, px, py, rad);
        g.addColorStop(0, `rgba(${col},${alpha})`);
        g.addColorStop(1, `rgba(${col},0)`);
        x.fillStyle = g;
        x.fillRect(px - rad, py - rad, rad * 2, rad * 2);
      });
    }
  };
  pool(40, 0.45);
  y.globalCompositeOperation = "lighten";
  const cols = [
    [86, 36, 16],
    [104, 46, 22],
    [70, 27, 12],
    [120, 56, 28]
  ];
  for (let i = 0; i < 1700; i++) {
    const [px0, py0, a0] = [r() * S, r() * S, r() * 6.28];
    const rad = 5 + r() * 8;
    const rs = Array.from({ length: 7 }, () => 0.6 + r() * 0.5);
    const col = cols[Math.floor(r() * cols.length)];
    const hgt = 110 + r() * 110;
    wrapped(S, px0, py0, rad * 1.2, (px, py) => {
      const g = x.createRadialGradient(px - rad * 0.3, py - rad * 0.3, 0, px, py, rad * 1.1);
      g.addColorStop(0, tint(col, 1.2));
      g.addColorStop(0.7, tint(col, 0.9));
      g.addColorStop(1, tint(col, 0.5));
      x.fillStyle = g;
      crumb(x, px, py, rad, rs, a0);
      const gh = y.createRadialGradient(px, py, 0, px, py, rad * 1.1);
      gh.addColorStop(0, grey(hgt));
      gh.addColorStop(1, grey(hgt * 0.5));
      y.fillStyle = gh;
      crumb(y, px, py, rad, rs, a0);
    });
  }
  pool(45, 0.4);
  for (const [n, col, r0, r1] of [
    [70, "rgba(200,150,100,0.3)", 4, 8],
    [140, "rgba(150,30,12,0.55)", 3, 7],
    [260, "rgba(40,10,4,0.7)", 1, 2.2]
  ])
    for (let i = 0; i < n; i++) {
      const [px0, py0, a0] = [r() * S, r() * S, r() * 6.28];
      const rad = r0 + r() * (r1 - r0);
      const rs = Array.from({ length: 5 }, () => 0.7 + r() * 0.35);
      wrapped(S, px0, py0, rad * 1.2, (px, py) => {
        x.fillStyle = col;
        crumb(x, px, py, rad, rs, a0);
      });
    }
  return [c, b];
}
function macArt() {
  const S = 512;
  const [c, x] = canvas2d2(S, S);
  const [b, y] = canvas2d2(S, S);
  x.fillStyle = "#a8641a";
  x.fillRect(0, 0, S, S);
  y.fillStyle = grey(30);
  y.fillRect(0, 0, S, S);
  const r = rng2(53);
  const patches = Array.from({ length: 24 }, () => [r() * S, r() * S, 30 + r() * 70]);
  const brown = (px, py) => {
    let v = 0;
    for (const [bx2, by, br] of patches) {
      let dx = Math.abs(px - bx2) % S;
      let dy = Math.abs(py - by) % S;
      dx = Math.min(dx, S - dx);
      dy = Math.min(dy, S - dy);
      v = Math.max(v, 1 - Math.hypot(dx, dy) / br);
    }
    return sstep(0, 0.8, v);
  };
  const sauce = (n, alpha) => {
    for (let i = 0; i < n; i++) {
      const [px0, py0, rad] = [r() * S, r() * S, 14 + r() * 30];
      const col = tint(mixRgb([222, 146, 40], [160, 86, 28], brown(px0, py0)), 1);
      wrapped(S, px0, py0, rad, (px, py) => {
        const g = x.createRadialGradient(px, py, 0, px, py, rad);
        g.addColorStop(0, col.replace("rgb", "rgba").replace(")", `,${alpha})`));
        g.addColorStop(1, col.replace("rgb", "rgba").replace(")", ",0)"));
        x.fillStyle = g;
        x.fillRect(px - rad, py - rad, rad * 2, rad * 2);
      });
    }
  };
  x.lineCap = "round";
  y.lineCap = "round";
  for (let layer = 0; layer < 3; layer++) {
    for (let i = 0; i < 170; i++) {
      const [ex, ey, a0] = [r() * S, r() * S, r() * 6.28];
      const R = 26 + r() * 8;
      const lw = 20 + r() * 4;
      const sweep3 = 1.7 + r() * 0.9;
      const k = 0.78 + layer * 0.11 + r() * 0.05;
      const col = mixRgb([238, 180, 72], [176, 100, 36], brown(ex, ey) * (0.5 + layer * 0.25));
      const hgt = 90 + layer * 55;
      const hole = r() < 0.2;
      wrapped(S, ex, ey, R + lw, (px, py) => {
        const arc3 = (ctx, rr, w, style) => {
          ctx.strokeStyle = style;
          ctx.lineWidth = w;
          ctx.beginPath();
          ctx.arc(px, py, rr, a0, a0 + sweep3);
          ctx.stroke();
        };
        arc3(x, R, lw + 5, "rgba(104,56,18,0.55)");
        arc3(x, R, lw, tint(col, k));
        arc3(x, R - lw * 0.18, lw * 0.26, "rgba(255,226,150,0.3)");
        if (hole) {
          x.fillStyle = "rgba(122,66,20,0.45)";
          x.beginPath();
          x.ellipse(px + Math.cos(a0) * R, py + Math.sin(a0) * R, lw * 0.22, lw * 0.13, a0, 0, Math.PI * 2);
          x.fill();
        }
        arc3(y, R, lw, grey(hgt));
        arc3(y, R, lw * 0.45, grey(hgt + 60));
      });
    }
    sauce(layer < 2 ? 70 : 30, layer < 2 ? 0.5 : 0.3);
  }
  for (const [bx2, by, br] of patches)
    wrapped(S, bx2, by, br, (px, py) => {
      const g = x.createRadialGradient(px, py, 0, px, py, br * 0.6);
      g.addColorStop(0, "rgba(110,52,14,0.45)");
      g.addColorStop(1, "rgba(110,52,14,0)");
      x.fillStyle = g;
      x.fillRect(px - br, py - br, br * 2, br * 2);
    });
  return [c, b];
}
function greenBeanArt() {
  const S = 512;
  const [c, x] = canvas2d2(S, S);
  const [b, y] = canvas2d2(S, S);
  x.fillStyle = "#18230a";
  x.fillRect(0, 0, S, S);
  y.fillStyle = "#000";
  y.fillRect(0, 0, S, S);
  x.lineCap = "round";
  y.lineCap = "round";
  const r = rng2(61);
  for (let layer = 0; layer < 3; layer++)
    for (let i = 0; i < 64; i++) {
      const [px0, py0, a] = [r() * S, r() * S, r() * Math.PI];
      const L2 = 150 + r() * 110;
      const wd = 17 + r() * 4;
      const bow = (r() - 0.5) * 34;
      const k = 0.5 + layer * 0.24 + r() * 0.08;
      const [ca, sa] = [Math.cos(a), Math.sin(a)];
      wrapped(S, px0, py0, L2 / 2 + wd, (px, py) => {
        const path = (ctx, off) => {
          ctx.beginPath();
          ctx.moveTo(px - ca * L2 / 2 - sa * off, py - sa * L2 / 2 + ca * off);
          ctx.quadraticCurveTo(px - sa * (bow + off), py + ca * (bow + off), px + ca * L2 / 2 - sa * off, py + sa * L2 / 2 + ca * off);
        };
        for (const [ctx, w, style] of [
          [x, wd + 4, "rgba(14,26,6,0.75)"],
          [x, wd, tint([86, 132, 46], k)],
          [y, wd, grey(70 + layer * 60)],
          [y, wd * 0.5, grey(110 + layer * 60)]
        ]) {
          ctx.strokeStyle = style;
          ctx.lineWidth = w;
          path(ctx, 0);
          ctx.stroke();
        }
        x.strokeStyle = "rgba(176,210,120,0.32)";
        x.lineWidth = 4;
        path(x, -wd * 0.22);
        x.stroke();
        x.fillStyle = "rgba(120,112,52,0.8)";
        x.beginPath();
        x.arc(px - ca * L2 / 2, py - sa * L2 / 2, wd * 0.28, 0, Math.PI * 2);
        x.fill();
      });
    }
  return [c, b];
}
function cornArt() {
  const S = 512;
  const [c, x] = canvas2d2(S, S);
  const [b, y] = canvas2d2(S, S);
  x.fillStyle = "#6a3f04";
  x.fillRect(0, 0, S, S);
  y.fillStyle = "#000";
  y.fillRect(0, 0, S, S);
  y.globalCompositeOperation = "lighten";
  const r = rng2(29);
  for (let layer = 0; layer < 3; layer++)
    for (let i = 0; i < 150; i++) {
      const [px0, py0, a] = [r() * S, r() * S, r() * 6.28];
      const [kw, kh] = [40 + r() * 8, 46 + r() * 8];
      const k = 0.8 + layer * 0.1 + r() * 0.05;
      wrapped(S, px0, py0, kh, (px, py) => {
        for (const ctx of [x, y]) {
          ctx.save();
          ctx.translate(px, py);
          ctx.rotate(a);
          const g = ctx.createRadialGradient(-kw * 0.12, -kh * 0.12, 0, 0, 0, kh * 0.62);
          if (ctx === y) {
            g.addColorStop(0, grey(110 + layer * 55));
            g.addColorStop(1, grey(30 + layer * 40));
          } else {
            g.addColorStop(0, tint([255, 212, 62], k));
            g.addColorStop(0.55, tint([240, 178, 22], k));
            g.addColorStop(1, tint([192, 124, 8], k));
          }
          ctx.fillStyle = g;
          rrect(ctx, -kw / 2, -kh / 2, kw, kh, kw * 0.38);
          ctx.fill();
          if (ctx === x) {
            x.strokeStyle = "rgba(120,72,4,0.5)";
            x.lineWidth = 2;
            x.stroke();
            x.fillStyle = "rgba(250,230,160,0.35)";
            x.fillRect(-kw * 0.3, kh / 2 - 7, kw * 0.6, 5);
            x.fillStyle = "rgba(255,250,220,0.4)";
            x.beginPath();
            x.ellipse(-kw * 0.14, -kh * 0.18, 4, 2.5, 0.5, 0, Math.PI * 2);
            x.fill();
          }
          ctx.restore();
        }
      });
    }
  return [c, b];
}
function boardArt() {
  const S = 512;
  const [c, x] = canvas2d2(S, S);
  const [rc, rx] = canvas2d2(S, S);
  const [bc, bx2] = canvas2d2(S, S);
  const r = rng2(97);
  x.fillStyle = "#ddd7c8";
  x.fillRect(0, 0, S, S);
  for (let i = 0; i < 6; i++) {
    const [px0, py0, rad] = [r() * S, r() * S, 60 + r() * 120];
    wrapped(S, px0, py0, rad, (px, py) => {
      const g = x.createRadialGradient(px, py, 0, px, py, rad);
      g.addColorStop(0, "rgba(196,186,166,0.12)");
      g.addColorStop(1, "rgba(196,186,166,0)");
      x.fillStyle = g;
      x.fillRect(px - rad, py - rad, rad * 2, rad * 2);
    });
  }
  rx.fillStyle = grey(160);
  rx.fillRect(0, 0, S, S);
  bx2.fillStyle = grey(128);
  bx2.fillRect(0, 0, S, S);
  for (let i = 0; i < 900; i++) {
    const a = (r() < 0.6 ? 0 : Math.PI / 2) + (r() - 0.5) * 0.7;
    const len = 10 + r() * 70;
    const [px0, py0] = [r() * S, r() * S];
    const alpha = 0.08 + r() * 0.16;
    wrapped(S, px0, py0, len, (px, py) => {
      for (const [ctx, col, lw] of [
        [x, `rgba(112,104,90,${alpha})`, 0.8],
        [rx, "rgba(240,240,240,0.5)", 1.2],
        [bx2, "rgba(40,40,40,0.45)", 0.9]
      ]) {
        ctx.strokeStyle = col;
        ctx.lineWidth = lw;
        ctx.beginPath();
        ctx.moveTo(px, py);
        ctx.lineTo(px + Math.cos(a) * len, py + Math.sin(a) * len);
        ctx.stroke();
      }
    });
  }
  return [c, rc, bc];
}
function std(p, uv = "box", uvScale) {
  const m = new THREE7.MeshStandardMaterial(p);
  m.userData.uv = uv;
  if (uvScale) m.userData.uvScale = uvScale;
  return m;
}
function speck(base, dots, n, seed) {
  const [c, x] = canvas2d2(256, 256);
  const r = rng2(seed);
  x.fillStyle = base;
  x.fillRect(0, 0, 256, 256);
  for (let i = 0; i < n; i++) {
    x.fillStyle = dots[Math.floor(r() * dots.length)];
    x.beginPath();
    x.ellipse(r() * 256, r() * 256, 1 + r() * 3.5, 1 + r() * 2.5, r() * 3, 0, Math.PI * 2);
    x.fill();
  }
  const t = ctex(c);
  t.wrapS = t.wrapT = THREE7.RepeatWrapping;
  return t;
}
var foodMade = null;
function foodMats() {
  if (foodMade) return foodMade;
  const tiled = (cv, srgb, tile) => {
    const t = ctex(cv, srgb);
    t.wrapS = t.wrapT = THREE7.RepeatWrapping;
    t.repeat.set(1 / tile, 1 / tile);
    return t;
  };
  const art = ([c, b], tile) => ({ map: tiled(c, true, tile), bumpMap: tiled(b, false, tile) });
  const mashMap = speck("#e4d5ad", ["#efe3c2", "#d8c79c", "#ece0bc"], 1800, 21);
  mashMap.repeat.set(1 / 0.06, 1 / 0.06);
  const mashBump = tiled(mashMap.image, false, 0.06);
  const chili = std({ ...art(chiliArt(), 0.12), bumpScale: 4, roughness: 0.32, metalness: 0 }, "own");
  const [bm, br, bb] = boardArt();
  return foodMade = {
    mac: std({ ...art(macArt(), 0.1), bumpScale: 1.6, roughness: 0.5, metalness: 0 }, "own"),
    // Open tubes: both faces drawn, so an end that stands clear of the sauce shows the pasta's inside.
    elbow: std({ color: 15315020, roughness: 0.42, metalness: 0, side: THREE7.DoubleSide }),
    elbowBrown: std({ color: 12746550, roughness: 0.5, metalness: 0, side: THREE7.DoubleSide }),
    chili,
    bean: std({ color: 4986384, roughness: 0.3, metalness: 0 }),
    greensHeap: std({ ...art(greenBeanArt(), 0.2), bumpScale: 2, roughness: 0.48, metalness: 0 }, "own"),
    greens: std({ color: 5933614, roughness: 0.42, metalness: 0 }),
    greensDark: std({ color: 4285983, roughness: 0.46, metalness: 0 }),
    rice: std({ ...art(riceArt(), 0.08), bumpScale: 2.4, roughness: 0.55, metalness: 0 }, "own"),
    mash: std({ map: mashMap, bumpMap: mashBump, bumpScale: 0.8, roughness: 0.62, metalness: 0 }, "own"),
    corn: std({ ...art(cornArt(), 0.08), bumpScale: 2.2, roughness: 0.34, metalness: 0 }, "own"),
    board: std({ map: tiled(bm, true, 0.3), roughnessMap: tiled(br, false, 0.3), bumpMap: tiled(bb, false, 0.3), bumpScale: 0.5, roughness: 0.85, metalness: 0 }, "own")
  };
}
var breadMade = null;
function breadMats() {
  if (breadMade) return breadMade;
  const bread = (toasted) => {
    const a = breadArt(toasted);
    const m = new THREE7.MeshStandardMaterial({ map: a.map, bumpMap: a.bump, bumpScale: 2.2, roughness: 0.92, metalness: 0 });
    m.userData.uv = "own";
    return m;
  };
  return breadMade = { breadRaw: bread(false), breadToast: bread(true) };
}
var fam = null;
function mats() {
  if (fam) return fam;
  const basic = (c) => {
    const m = new THREE7.MeshBasicMaterial({ map: ctex(c) });
    m.userData.uv = "own";
    return m;
  };
  const perfTex = perforation(16, 0.62);
  perfTex.repeat.set(1, 1);
  const meshTex = perforation(32, 0.6);
  const poly = new THREE7.MeshPhysicalMaterial({ color: 15134450, metalness: 0, roughness: 0.08, transparent: true, opacity: 0.13, clearcoat: 1, envMapIntensity: 1.4, depthWrite: false });
  poly.userData.uv = "own";
  const bag = new THREE7.MeshPhysicalMaterial({
    color: 16054264,
    metalness: 0,
    roughness: 0.16,
    transparent: true,
    opacity: 0.11,
    clearcoat: 1,
    clearcoatRoughness: 0.06,
    envMapIntensity: 1.8,
    bumpMap: bagEmboss(),
    bumpScale: 0.6,
    depthWrite: false,
    side: THREE7.DoubleSide
  });
  bag.userData.uv = "own";
  const ui = basic(combiUi());
  ui.name = "combi-ui";
  const own = (m) => {
    m.userData.uv = "own";
    return m;
  };
  const fryTex = ctex(fryArt());
  const grilleTex = perforation(15, 0.62);
  grilleTex.repeat.set(1, 2 / 3);
  fam = {
    perf: std({ color: 12172738, metalness: 0.85, roughness: 0.42, alphaMap: perfTex, alphaTest: 0.5, side: THREE7.DoubleSide }, "box", 125 / 16),
    screenMesh: std({ color: 1052947, metalness: 0.5, roughness: 0.5, alphaMap: meshTex, alphaTest: 0.5, side: THREE7.DoubleSide }, "box", 400 / 32),
    combiUi: ui,
    keypad: std({ map: ctex(keypadArt()), roughness: 0.45, metalness: 0 }, "own"),
    mwDisplay: basic(readout("1:30", "#62e0ff", 256, 96)),
    fryDisplay: basic(readout("2:45", "#ff9f3a", 256, 96, "FRY \xB7 200\xB0")),
    holdDisplay: basic(readout("71\xB0 65%", "#ff6a3a", 320, 96)),
    sousDisplay: basic(readout("57.5\xB0", "#ffffff", 256, 96)),
    dialTemp: std({ map: ctex(dialFace(120, 20, 82, "\xB0C")), roughness: 0.5 }, "own"),
    dialPress: std({ map: ctex(dialFace(10, 2, 8.6, "bar")), roughness: 0.5 }, "own"),
    poly,
    bag,
    bath: new THREE7.MeshPhysicalMaterial({ color: 11062484, metalness: 0, roughness: 0.03, transparent: true, opacity: 0.15, clearcoat: 1, clearcoatRoughness: 0.02, envMapIntensity: 1.3, depthWrite: false }),
    red: std({ color: 13119530, metalness: 0.1, roughness: 0.45 }),
    greyBox: std({ color: 9146518, metalness: 0.2, roughness: 0.55 }),
    mica: std({ color: 13482382, metalness: 0, roughness: 0.5, side: THREE7.DoubleSide }, "box"),
    wool: std({ color: 16777215, metalness: 0, roughness: 1, map: speck("#cdc29e", ["#c2b68e", "#d8cfae", "#bfb38a"], 2400, 15) }, "box", 5),
    lamp: (() => {
      const m = new THREE7.MeshBasicMaterial({ color: 16769192 });
      m.userData.uv = "own";
      return m;
    })(),
    fries: own(new THREE7.MeshStandardMaterial({ map: ctex(friesHeapArt()), roughness: 0.62 })),
    fry: [16775404, 16309422, 15249530].map((col) => own(new THREE7.MeshStandardMaterial({ map: fryTex, color: col, roughness: 0.62 }))),
    dough: std({ color: 15390900, roughness: 0.88 }),
    beef: own(new THREE7.MeshStandardMaterial({ map: ctex(steakArt()), roughness: 0.42 })),
    salmon: own(new THREE7.MeshStandardMaterial({ map: ctex(salmonArt()), roughness: 0.4 })),
    gravy: std({ color: 6963748, roughness: 0.22 }),
    paneSmoke: own(new THREE7.MeshPhysicalMaterial({ color: 2763562, metalness: 0, roughness: 0.02, transparent: true, opacity: 0.4, envMapIntensity: 1.7, clearcoat: 1, clearcoatRoughness: 0.02, depthWrite: false })),
    paneClear: own(new THREE7.MeshPhysicalMaterial({ color: 14214882, metalness: 0, roughness: 0.02, transparent: true, opacity: 0.1, envMapIntensity: 1.5, depthWrite: false })),
    paneEdge: own(new THREE7.MeshStandardMaterial({ color: 5209196, metalness: 0, roughness: 0.08, transparent: true, opacity: 0.72, depthWrite: false })),
    blackGlass: own(new THREE7.MeshPhysicalMaterial({ color: 395016, metalness: 0, roughness: 0.08, clearcoat: 1, clearcoatRoughness: 0.03, envMapIntensity: 1.2 })),
    frit: new THREE7.MeshStandardMaterial({ color: 723981, roughness: 0.35, metalness: 0 }),
    grille: own(new THREE7.MeshStandardMaterial({ color: 11120050, metalness: 0.85, roughness: 0.45, alphaMap: grilleTex, alphaTest: 0.5, side: THREE7.DoubleSide }))
  };
  return fam;
}
function slab2(s, m, x0, x1, y0, y1, z0, z1, r = 0) {
  const [w, h, d] = [Math.abs(x1 - x0), Math.abs(y1 - y0), Math.abs(z1 - z0)];
  s.add(m, r > 0 ? rbox(s, w, h, d, r) : box(w, h, d), [(x0 + x1) / 2, (y0 + y1) / 2, (z0 + z1) / 2]);
}
function bit(s, m, x0, x1, y0, y1, z0, z1, r = 1e-3) {
  slab2(s, m, x0, x1, y0, y1, z0, z1, s.fine(2) ? r : 0);
}
function rrRing(w, d, r, k) {
  const rr = Math.max(0, Math.min(r, w / 2, d / 2));
  const [cx, cz] = [w / 2 - rr, d / 2 - rr];
  const out = [];
  for (const [x, z, a0] of [
    [cx, cz, 0],
    [-cx, cz, Math.PI / 2],
    [-cx, -cz, Math.PI],
    [cx, -cz, Math.PI * 1.5]
  ])
    for (let i = 0; i <= k; i++) {
      const a = a0 + i / k * (Math.PI / 2);
      out.push([x + rr * Math.cos(a), z + rr * Math.sin(a)]);
    }
  return out;
}
function vessel(s, w, d, r, profile, caps = [true, true]) {
  const k = s.fine(2) ? 5 : s.fine(1) ? 2 : 1;
  const rings = profile.map(([i, y]) => rrRing(w - 2 * i, d - 2 * i, r - i, k).map(([x, z]) => [x, y, z]));
  const N = rings[0].length;
  const pos = [];
  const idx = [];
  for (const ring of rings) for (const q of ring) pos.push(q[0], q[1], q[2]);
  for (let j = 0; j < rings.length - 1; j++)
    for (let i = 0; i < N; i++) {
      const a = j * N + i;
      const b = j * N + (i + 1) % N;
      const c = (j + 1) * N + (i + 1) % N;
      const dd = (j + 1) * N + i;
      idx.push(a, c, b, a, dd, c);
    }
  const cap = (ring, up) => {
    const o = pos.length / 3;
    pos.push(0, ring[0][1], 0);
    for (const q of ring) pos.push(q[0], q[1], q[2]);
    for (let i = 0; i < N; i++) {
      const [p0, p1] = [o + 1 + i, o + 1 + (i + 1) % N];
      if (up) idx.push(o, p1, p0);
      else idx.push(o, p0, p1);
    }
  };
  if (caps[0]) cap(rings[0], false);
  if (caps[1]) cap(rings[rings.length - 1], true);
  const g = new THREE7.BufferGeometry();
  g.setAttribute("position", new THREE7.Float32BufferAttribute(pos, 3));
  g.setIndex(idx);
  g.computeVertexNormals();
  return g;
}
function foodTop(s, w, d, r, amp, lambda, seed) {
  const n = s.fine(2) ? 1 : s.fine(1) ? 0.5 : 0.2;
  const nx = Math.max(3, Math.round(w / lambda * 3 * n));
  const nz = Math.max(3, Math.round(d / lambda * 3 * n));
  const g = new THREE7.PlaneGeometry(w, d, nx, nz);
  g.rotateX(-Math.PI / 2);
  const p = g.attributes.position;
  const rr = Math.min(r, w / 2, d / 2);
  const [cx, cz] = [w / 2 - rr, d / 2 - rr];
  const k = Math.PI * 2 / lambda;
  for (let i = 0; i < p.count; i++) {
    let [x, z] = [p.getX(i), p.getZ(i)];
    const [ax, az] = [Math.abs(x) - cx, Math.abs(z) - cz];
    if (ax > 0 && az > 0) {
      const l = Math.hypot(ax, az);
      if (l > rr) {
        x = Math.sign(x) * (cx + ax / l * rr);
        z = Math.sign(z) * (cz + az / l * rr);
      }
    }
    const edge = Math.min(w / 2 - Math.abs(x), d / 2 - Math.abs(z));
    const lump = Math.sin(x * k + seed) * Math.cos(z * k * 0.8 + seed * 1.7) + 0.55 * Math.sin((x * 0.6 - z) * k * 1.9 + seed * 3.1) + 0.3 * Math.cos((x + z * 0.7) * k * 3.3 + seed * 0.7);
    const y = amp * (0.5 + 0.32 * lump) - amp * 0.6 * Math.exp(-edge / (lambda * 0.25));
    p.setXYZ(i, x, y, z);
  }
  g.computeVertexNormals();
  return g;
}
var UP = new THREE7.Vector3(0, 1, 0);
function tube(s, m, pts, r, bend, sides = 12, caps = true) {
  const P2 = pts.map((q) => new THREE7.Vector3(q[0], q[1], q[2]));
  const n = s.seg(sides, 5);
  let from = P2[0].clone();
  for (let i = 1; i < P2.length; i++) {
    const q = P2[i];
    let to = q.clone();
    let next = null;
    if (i < P2.length - 1) {
      const a = q.clone().sub(P2[i - 1]).normalize();
      const b = P2[i + 1].clone().sub(q).normalize();
      const c = THREE7.MathUtils.clamp(a.dot(b), -1, 1);
      const th = Math.acos(c);
      if (th > 1e-3) {
        const t = Math.min(bend * Math.tan(th / 2), q.distanceTo(P2[i - 1]) * 0.49, P2[i + 1].distanceTo(q) * 0.49);
        const R = t / Math.tan(th / 2);
        const A = q.clone().addScaledVector(a, -t);
        const nrm = b.clone().addScaledVector(a, -c).normalize();
        const C = A.clone().addScaledVector(nrm, R);
        const ex = nrm.clone().negate();
        const ez = new THREE7.Vector3().crossVectors(ex, a);
        const g = new THREE7.TorusGeometry(R, r, n, Math.max(2, Math.ceil(th / (Math.PI / 2) * s.seg(8, 3))), th);
        g.applyMatrix4(new THREE7.Matrix4().makeBasis(ex, a, ez).setPosition(C));
        to = A;
        next = q.clone().addScaledVector(b, t);
        s.add(m, g);
      }
    }
    const len = from.distanceTo(to);
    if (len > 1e-5) {
      const g = new THREE7.CylinderGeometry(r, r, len, n, 1, true);
      g.applyQuaternion(new THREE7.Quaternion().setFromUnitVectors(UP, to.clone().sub(from).normalize()));
      g.translate((from.x + to.x) / 2, (from.y + to.y) / 2, (from.z + to.z) / 2);
      s.add(m, g);
    }
    from = next ?? to;
  }
  if (caps)
    for (const [e, o] of [
      [P2[0], P2[1]],
      [P2[P2.length - 1], P2[P2.length - 2]]
    ]) {
      const g = new THREE7.CircleGeometry(r, n);
      g.applyQuaternion(new THREE7.Quaternion().setFromUnitVectors(new THREE7.Vector3(0, 0, 1), e.clone().sub(o).normalize()));
      g.translate(e.x, e.y, e.z);
      s.add(m, g);
    }
}
function wheelSet(s, wheel, metal, at, r) {
  if (s.fine(2)) return caster(s, wheel, metal, at, r);
  const [x, y, z] = at;
  s.add(metal, box(0.05, 5e-3, 0.05), [x, y - 25e-4, z]);
  s.add(metal, box(0.04, y - r, r * 1.1), [x, (y + r) / 2, z - r * 0.3]);
  s.add(wheel, cyl(s, r, 0.028, "x", 12), [x, r, z - r * 0.4]);
}
function rod(r, len, axis, sides = 6) {
  const g = new THREE7.CylinderGeometry(r, r, len, sides, 1, true);
  if (axis === "x") g.rotateZ(-Math.PI / 2);
  else if (axis === "z") g.rotateX(Math.PI / 2);
  return g;
}
function rectLoop(s, m, x0, x1, y0, y1, z, r, bend, sides = 10) {
  const [cx0, cx1, cy0, cy1] = [x0 + bend, x1 - bend, y0 + bend, y1 - bend];
  s.add(m, rod(r, cx1 - cx0, "x", sides), [(cx0 + cx1) / 2, y0, z]);
  s.add(m, rod(r, cx1 - cx0, "x", sides), [(cx0 + cx1) / 2, y1, z]);
  s.add(m, rod(r, cy1 - cy0, "y", sides), [x0, (cy0 + cy1) / 2, z]);
  s.add(m, rod(r, cy1 - cy0, "y", sides), [x1, (cy0 + cy1) / 2, z]);
  const k = s.seg(10, 3);
  for (const [cx, cy, a] of [
    [cx1, cy1, 0],
    [cx0, cy1, Math.PI / 2],
    [cx0, cy0, Math.PI],
    [cx1, cy0, Math.PI * 1.5]
  ])
    s.add(m, new THREE7.TorusGeometry(bend, r, sides, k, Math.PI / 2), [cx, cy, z], [0, 0, a]);
}
function boltCircle(s, m, at, R, n, r = 3e-3, phase = 0, rot) {
  if (!s.fine(2)) return;
  for (let i = 0; i < n; i++) {
    const a = phase + i / n * Math.PI * 2;
    screw(s, m, [at[0] + Math.cos(a) * R, at[1] + Math.sin(a) * R, at[2]], r, rot);
  }
}
function louvres2(s, at, rot, n, w, pitch) {
  const p = palette();
  s.at(at, rot, () => {
    for (let i = 0; i < n; i++) {
      const y = (i - (n - 1) / 2) * pitch;
      s.add(p.enamel, box(w, pitch * 0.42, 12e-4), [0, y - pitch * 0.06, 9e-4]);
      s.add(p.ss, s.fine(2) ? rbox(s, w + 4e-3, pitch * 0.5, 12e-4, 5e-4) : box(w + 4e-3, pitch * 0.5, 12e-4), [0, y + pitch * 0.02, 34e-4], [-0.55, 0, 0]);
      if (s.fine(2)) for (const sx of [-1, 1]) s.add(p.ss, box(12e-4, pitch * 0.42, 4e-3), [sx * (w / 2 + 14e-4), y, 24e-4]);
    }
  });
}
function dataPlate(s, at, rot = [0, 0, 0], w = 0.09, h = 0.055) {
  if (!s.fine(1)) return;
  const p = palette();
  s.at(at, rot, () => {
    s.add(p.ssBright, rbox(s, w, h, 8e-4, 3e-4), [0, 0, 4e-4]);
    if (!s.fine(2)) return;
    for (const [sx, sy] of [
      [-1, -1],
      [1, -1],
      [-1, 1],
      [1, 1]
    ])
      s.add(p.ss, lathe(s, [[0, 0], [22e-4, 0], [2e-3, 8e-4], [0, 11e-4]], 10), [sx * (w / 2 - 5e-3), sy * (h / 2 - 5e-3), 8e-4], [Math.PI / 2, 0, 0]);
    const lines = [0.8, 0.55, 0.62, 0.48, 0.7, 0.4];
    for (const [i, f] of lines.entries()) s.add(p.enamel, box(w * 0.75 * f, h * 0.045, 4e-4), [-w * 0.36 + w * 0.75 * f / 2, h * 0.3 - i * h * 0.12, 1e-3]);
    s.add(p.enamel, box(w * 0.2, h * 0.24, 4e-4), [w * 0.3, -h * 0.2, 1e-3]);
  });
}
function adjFoot(s, x, z, y1, r = 0.019) {
  const p = palette();
  const sl = y1 * 0.5;
  s.add(p.ss, cyl(s, r, sl, "y", 20), [x, y1 - sl / 2, z]);
  s.add(p.ssBright, cyl(s, r * 0.42, y1 - sl - 8e-3, "y", 12), [x, (y1 - sl + 8e-3) / 2, z]);
  s.add(p.ssBright, lathe(s, [[0, 0], [r * 1.25, 0], [r * 1.3, 3e-3], [r * 1.1, 8e-3], [r * 0.5, 0.011], [0, 0.011]], 20), [x, 0, z]);
  if (s.fine(2)) s.add(p.ssBright, cyl(s, r * 0.75, 5e-3, "y", 6), [x, y1 - sl - 4e-3, z]);
}
var Haze = class {
  constructor(bx2, n, size, seed, rise = 0, tint2 = 16777215, peak = 0.5) {
    this.bx = bx2;
    this.rise = rise;
    this.peak = peak;
    const r = rng2(seed);
    const tex2 = wisps();
    for (let i = 0; i < n; i++) {
      const rot = rise > 0 ? (r() - 0.5) * 0.5 : r() * Math.PI * 2;
      const m = new THREE7.SpriteMaterial({ map: tex2[i % tex2.length], color: tint2, transparent: true, depthWrite: false, opacity: 0, rotation: rot });
      m.userData.uv = "own";
      const sp = new THREE7.Sprite(m);
      sp.renderOrder = 1;
      const w = size * (0.45 + r() * 0.4);
      const h = w * (1.7 + r() * 0.7);
      sp.scale.set(w, h, 1);
      this.group.add(sp);
      this.items.push({ s: sp, m, x: r(), y: r(), z: r(), ph: r() * 6.28, sp: 0.6 + r() * 0.8, w, h, rot, spin: (r() - 0.5) * 0.5 });
    }
    this.group.visible = false;
  }
  bx;
  rise;
  peak;
  group = new THREE7.Group();
  items = [];
  level = 0;
  get tris() {
    return this.items.length * 2;
  }
  set(v) {
    this.level = Math.max(0, Math.min(1, v));
    for (const it of this.items) it.m.opacity = this.peak * this.level;
    this.group.visible = this.level > 0.01;
  }
  tick(t) {
    if (!this.group.visible) return;
    const b = this.bx;
    for (const it of this.items) {
      if (this.rise > 0) {
        const u = (it.y + t * this.rise * it.sp) % 1;
        const y = b.y0 + u * (b.y1 - b.y0);
        const k = Math.sin(Math.PI * Math.min(1, u * 1.25)) * (1 - u * 0.35);
        const g = 0.55 + 0.9 * u;
        it.s.scale.set(it.w * g, it.h * g, 1);
        it.m.opacity = this.peak * this.level * Math.max(0, k);
        it.m.rotation = it.rot + 0.25 * Math.sin(t * 0.7 + it.ph) * u;
        it.s.position.set(b.x0 + (b.x1 - b.x0) * (it.x + 0.06 * Math.sin(t * 0.9 + it.ph) * u), y + it.h * g * 0.3, b.z0 + (b.z1 - b.z0) * it.z);
      } else {
        const a = t * 0.35 * it.sp + it.ph;
        const fx = 0.5 + (it.x - 0.5) * 0.7 + 0.14 * Math.cos(a);
        const fy = 0.5 + (it.y - 0.5) * 0.7 + 0.14 * Math.sin(a);
        it.m.rotation = it.rot + t * it.spin;
        const br = 0.75 + 0.25 * Math.sin(t * 0.6 * it.sp + it.ph * 2);
        it.m.opacity = this.peak * this.level * br;
        it.s.position.set(b.x0 + (b.x1 - b.x0) * fx, b.y0 + (b.y1 - b.y0) * fy, b.z0 + (b.z1 - b.z0) * (0.2 + 0.6 * it.z));
      }
    }
  }
};
function combiLayout(pans, e) {
  const { w, d, h } = e;
  const big = pans === 20;
  const stand = pans === 10 ? Math.max(0.3, h - 1.062) : 0;
  const base = pans === 10 ? stand + 0.05 : big ? 8e-3 : 0.06;
  const top = h - 0.046;
  const zDoorFront = -0.038;
  const zDoorBack = zDoorFront - (big ? 0.055 : 0.05);
  const zFrame = zDoorBack - 6e-3;
  const zBack = -d + 0.024;
  const doorX1 = w - (big ? 0.215 : 0.209);
  const door = { x0: 6e-3, x1: doorX1, y0: big ? base + 4e-3 : base + 0.032, y1: top - 0.014 };
  const cx = (door.x0 + door.x1) / 2;
  const cw = big ? 0.49 : 0.46;
  const wall = zBack + (big ? 0.032 : 0.03);
  const z0 = wall + (big ? 0.07 : 0.058);
  const y0 = big ? 0.035 : base + 0.085;
  const y1 = top - 0.1;
  const cav = { x0: cx - cw / 2, x1: cx + cw / 2, y0, y1, z0, z1: zFrame - 15e-4, wall };
  let rails;
  if (big) rails = Array.from({ length: 20 }, (_, i) => y0 + 0.19 + i * 0.068);
  else {
    const n = pans;
    const topRail = y1 - 0.078;
    rails = Array.from({ length: n }, (_, i) => topRail - (n - 1 - i) * 0.068);
  }
  const H = y1 - y0;
  const fans = pans === 6 ? [(y0 + y1) / 2] : pans === 10 ? [y0 + 0.25 * H, y0 + 0.75 * H] : [y0 + 0.28 * H, y0 + 0.72 * H];
  const fanR = pans === 6 ? 0.15 : pans === 10 ? 0.145 : 0.18;
  return {
    pans,
    w,
    d,
    h,
    base,
    top,
    zDoorFront,
    zDoorBack,
    zFrame,
    zBack,
    door,
    panel: { x0: doorX1 + 6e-3, x1: w - 5e-3, z: zDoorFront - 4e-3 },
    cav,
    cx,
    rails,
    fans,
    fanR,
    fanZ: wall + 0.024,
    stand
  };
}
var RUNNER = 0.155;
var FRAME = 0.205;
var HINGE_IN = 4e-3;
function fanBlade(s, r0, r1, sweep3, t, depth) {
  const n = s.fine(2) ? 8 : 3;
  const a = [];
  const b = [];
  for (let i = 0; i <= n; i++) {
    const u = i / n;
    const r = r0 + (r1 - r0) * u;
    const th = sweep3 * Math.sqrt(u);
    a.push(new THREE7.Vector2(r * Math.cos(th), r * Math.sin(th)));
    const th2 = th + t / r;
    b.push(new THREE7.Vector2(r * Math.cos(th2), r * Math.sin(th2)));
  }
  const shape = new THREE7.Shape([...a, ...b.reverse()]);
  return new THREE7.ExtrudeGeometry(shape, { depth, bevelEnabled: false, curveSegments: 1 });
}
function combi(pans) {
  return (s, e) => {
    const p = palette();
    const fm = mats();
    const L2 = combiLayout(pans, e);
    const { w, base, top, zFrame, zBack, cav, cx } = L2;
    const big = pans === 20;
    const glow = glowMaterial(2828068);
    const fine1 = s.fine(1);
    const fine2 = s.fine(2);
    const rc = big ? 0.03 : 0.025;
    const footX = [0.05, w - 0.05];
    const footZ = [zFrame - 0.05, zBack + 0.05];
    if (pans === 10) {
      const st = L2.stand;
      const sx = [0.012, w - 0.012];
      const sz = [zFrame - 0.012, zBack + 0.012];
      const leg2 = 0.04;
      for (const x of sx)
        for (const z of sz) {
          const lx = x + (x < w / 2 ? leg2 / 2 : -leg2 / 2);
          const lz = z + (z < -0.3 ? leg2 / 2 : -leg2 / 2);
          bit(s, p.ss, lx - leg2 / 2, lx + leg2 / 2, 0.075, st - 1e-3, lz - leg2 / 2, lz + leg2 / 2, 6e-3);
          s.add(p.ssBright, lathe(s, [[0, 0], [0.024, 0], [0.025, 6e-3], [0.02, 0.03], [0.015, 0.075], [0, 0.075]], 20), [lx, 0, lz]);
          if (fine2) s.add(p.enamel, box(leg2 - 8e-3, 2e-3, leg2 - 8e-3), [lx, st + 5e-4, lz]);
        }
      bit(s, p.ss, sx[0], sx[1], st - 0.03, st, sz[0] - 0.03, sz[0], 4e-3);
      bit(s, p.ss, sx[0], sx[1], st - 0.03, st, sz[1], sz[1] + 0.03, 4e-3);
      for (const x of sx) bit(s, p.ss, x < w / 2 ? x : x - 0.03, x < w / 2 ? x + 0.03 : x, st - 0.03, st, sz[1] + 0.03, sz[0] - 0.03, 4e-3);
      bit(s, p.ss, sx[0] + 0.04, sx[1] - 0.04, 0.16, 0.1615, sz[1] + 0.04, sz[0] - 0.04, 6e-4);
      for (const z of [sz[0] - 0.04, sz[1] + 0.04]) bit(s, p.ss, sx[0] + 0.04, sx[1] - 0.04, 0.13, 0.1615, z - 8e-4, z + 8e-4, 5e-4);
      for (const x of [sx[0] + 0.04, sx[1] - 0.04]) bit(s, p.ss, x - 8e-4, x + 8e-4, 0.13, 0.1615, sz[1] + 0.04, sz[0] - 0.04, 5e-4);
      const mid = w / 2;
      const levels = [];
      for (let y = st - 0.075; y > 0.24; y -= 0.065) levels.push(y);
      for (const sg of [-1, 1]) {
        const xf = mid + sg * (RUNNER + 0.022);
        for (const z of [sz[0] - 0.05, sz[1] + 0.05]) bit(s, p.ss, xf - 15e-4, xf + 15e-4, 0.1615, st - 0.03, z - 0.015, z + 0.015, 6e-4);
        for (const y of levels) {
          slab2(s, p.ss, Math.min(xf, xf - sg * 0.024), Math.max(xf, xf - sg * 0.024), y - 15e-4, y, sz[1] + 0.035, sz[0] - 0.035, fine2 ? 5e-4 : 0);
          if (fine1) slab2(s, p.ss, xf - 15e-4 + sg * 15e-4, xf + 15e-4 + sg * 15e-4, y - 0.016, y, sz[1] + 0.035, sz[0] - 0.035, fine2 ? 5e-4 : 0);
        }
      }
      if (fine1)
        for (const [k, y] of [levels[1], levels[4]].entries()) {
          if (y === void 0) continue;
          const pd = k ? 0.065 : 0.1;
          s.add(p.ss, gnPan(s, 0.325, 0.53, pd), [mid, y + 5e-4, (sz[0] + sz[1]) / 2]);
        }
    }
    if (pans === 10) {
      const fx = [0.027, w - 0.027];
      const fz = [zFrame - 0.027, zBack + 0.027];
      s.at([0, L2.stand, 0], [0, 0, 0], () => {
        for (const x of fx) for (const z of fz) adjFoot(s, x, z, base - L2.stand, 0.017);
      });
    } else if (big)
      for (const x of footX) for (const z of footZ) s.add(p.ssBright, cyl(s, 0.03, base, "y", 20), [x, base / 2, z]);
    else for (const x of footX) for (const z of footZ) adjFoot(s, x, z, base, 0.019);
    const sk = 12e-4;
    const xR = L2.panel.x1;
    slab2(s, p.ss, 0, sk, base, top - sk, zBack, zFrame - 15e-4, 5e-4);
    slab2(s, p.ss, 0, xR, top - sk, top, zBack, L2.zDoorFront, 5e-4);
    slab2(s, p.ss, 0.033, xR, top - 0.012, top - sk, L2.zDoorFront - sk, L2.zDoorFront, 5e-4);
    slab2(s, p.ssDull, 1e-3, xR - 1e-3, base, base + sk, zBack, zFrame - 15e-4);
    slab2(s, p.ssDull, 0, xR, base, top - sk, zBack - sk, zBack);
    if (fine2)
      for (const x of [0, w])
        for (let y = base + 0.06; y < top - 0.03; y += (top - base - 0.1) / 4) screw(s, p.ssBright, [x < w / 2 ? 0 : xR, y, zBack + 0.012], 26e-4, [0, x < w / 2 ? -Math.PI / 2 : Math.PI / 2, 0]);
    {
      const fw = L2.panel.x0;
      const fh = top - sk - base;
      const sh = roundRect(fw, fh, 2e-3, fw / 2, base + fh / 2);
      rectPath(sh, cav.x1 - cav.x0, cav.y1 - cav.y0, rc, cx, (cav.y0 + cav.y1) / 2, true);
      s.add(p.ss, plate(s, sh, 15e-4), [0, 0, zFrame - 15e-4]);
    }
    {
      const g = 0.014;
      const [gx0, gx1, gy0, gy1] = [cav.x0 - g, cav.x1 + g, cav.y0 - g, cav.y1 + g];
      const z = zFrame + 35e-4;
      if (fine1) rectLoop(s, p.gasket, gx0, gx1, gy0, gy1, z, 42e-4, 0.02, fine2 ? 10 : 6);
    }
    if (big) {
      if (fine1) {
        const z0g = cav.z1 - 0.035;
        const z1g = cav.z1 - 8e-3;
        slab2(s, p.enamel, cav.x0, cav.x1, cav.y0 - 0.012, cav.y0 + 3e-4, z0g, z1g);
        const n = fine2 ? 40 : 0;
        for (let i = 0; i < n; i++) {
          const x = cav.x0 + 0.01 + (cav.x1 - cav.x0 - 0.02) * i / (n - 1);
          s.add(p.ss, box(4e-3, 4e-3, z1g - z0g), [x, cav.y0 - 18e-4, (z0g + z1g) / 2]);
        }
        if (!fine2) s.add(fm.perf, new THREE7.PlaneGeometry(cav.x1 - cav.x0, z1g - z0g).rotateX(-Math.PI / 2), [cx, cav.y0 - 15e-4, (z0g + z1g) / 2]);
        slab2(s, p.ss, cav.x0, cav.x1, cav.y0 - 6e-3, cav.y0 - 45e-4, z0g, z1g);
      }
    } else {
      const y1 = L2.door.y0 - 4e-3;
      const dep = Math.min(0.02, y1 - base - 6e-3);
      const [x0, x1] = [L2.door.x0 + 0.03, L2.door.x1];
      const zf = L2.zDoorFront + 6e-3;
      const tw = x1 - x0;
      const td = zf - zFrame;
      const trough = fine2 ? vessel(s, tw, td, 8e-3, [
        [6e-3, -dep],
        [15e-4, -dep + 4e-3],
        [0, -4e-3],
        [-12e-4, -12e-4],
        [0, 0],
        [16e-4, -8e-4],
        [26e-4, -4e-3],
        [74e-4, -dep + 12e-4]
      ]) : vessel(s, tw, td, 6e-3, [
        [6e-3, -dep],
        [0, -2e-3],
        [0, 0],
        [22e-4, -2e-3],
        [74e-4, -dep + 12e-4]
      ]);
      s.add(p.ss, trough, [(x0 + x1) / 2, y1, (zFrame + zf) / 2]);
      if (fine2) {
        const zc = (zFrame + zf) / 2;
        s.add(p.enamel, cyl(s, 55e-4, 8e-4, "y", 16), [x1 - 0.022, y1 - dep + 16e-4, zc]);
        s.add(p.ss, torus(s, 62e-4, 11e-4, "y", Math.PI * 2, 18, 6), [x1 - 0.022, y1 - dep + 16e-4, zc]);
        s.add(p.ss, cyl(s, 6e-3, y1 - dep - base - 1e-3, "y", 14, 6e-3, true), [x1 - 0.022, (y1 - dep + base + 1e-3) / 2, zc]);
      }
    }
    const kr = 75e-4;
    const pivot = [L2.door.x0 + HINGE_IN, 0, L2.zDoorFront];
    {
      const [px, pz] = [pivot[0], pivot[2]];
      const ns = s.seg(20, 10);
      const yLo = Math.max(15e-4, L2.door.y0 - 0.0105);
      for (const [b0, b1] of [[L2.door.y1 + 15e-4, top - sk - 3e-4], [yLo, L2.door.y0 - 15e-4]]) {
        bit(s, p.ss, 6e-4, 0.031, b0 + 4e-4, b1 - 4e-4, zFrame, pz - 25e-4, 12e-4);
        s.add(p.ssBright, cyl(s, kr, b1 - b0, "y", ns), [px, (b0 + b1) / 2, pz]);
        if (fine2) {
          screw(s, p.ssBright, [0.024, (b0 + b1) / 2, pz - 25e-4], 19e-4);
          const yw = b0 > L2.door.y1 ? L2.door.y1 + 75e-5 : L2.door.y0 - 75e-5;
          s.add(p.brass, cyl(s, kr * 0.92, 11e-4, "y", ns), [px, yw, pz]);
        }
      }
      if (fine1 && yLo > 4e-3) s.add(p.ssBright, lathe(s, [[0, 0], [kr * 0.5, 0], [kr * 0.62, 8e-4], [kr * 0.68, 18e-4], [kr * 0.68, 3e-3], [0, 3e-3]], s.seg(16, 8)), [px, yLo - 25e-4, pz]);
    }
    const ct = 15e-4;
    const nArc = s.seg(8, 3);
    const linerL = [
      ...covePts(cav.x0 + rc, cav.y0 + rc, rc, -Math.PI / 2, -Math.PI, nArc),
      ...covePts(cav.x0 + rc, cav.y1 - rc, rc, Math.PI, Math.PI / 2, nArc),
      [cav.x1 - rc, cav.y1, 0, -1]
    ];
    const linerR = [...covePts(cav.x1 - rc, cav.y1 - rc, rc, Math.PI / 2, 0, nArc), ...covePts(cav.x1 - rc, cav.y0 + rc, rc, 0, -Math.PI / 2, nArc)];
    if (fine1) {
      s.add(p.ss, sweepZ(linerL, cav.wall, cav.z1, ct));
      {
        const bw = roundRect(cav.x1 - cav.x0, cav.y1 - cav.y0, rc, cx, (cav.y0 + cav.y1) / 2);
        s.add(p.ssHeat, plate(s, bw, ct, 0, 8), [0, 0, cav.wall - ct]);
      }
      const dz = cav.z0 + 0.04;
      const fz1 = big ? cav.z1 - 0.035 : cav.z1;
      const fl = roundRect(cav.x1 - cav.x0 - 2 * rc, fz1 - cav.wall, 0, cx, (fz1 + cav.wall) / 2);
      fl.holes.push(circleHole(cx, dz, 0.024));
      const flg = plate(s, fl, ct);
      flg.rotateX(Math.PI / 2);
      s.add(p.ss, flg, [0, cav.y0, 0]);
      if (big) slab2(s, p.ss, cav.x0 + rc, cav.x1 - rc, cav.y0 - ct, cav.y0, cav.z1 - 8e-3, cav.z1);
      s.add(p.enamel, lathe(s, [[0.024, 0], [0.023, -0.012], [0.016, -0.03], [0, -0.032]], 20), [cx, cav.y0 - ct, dz]);
      if (fine2) {
        const sh = new THREE7.Shape().absarc(0, 0, 0.028, 0, Math.PI * 2, false);
        for (let i = 0; i < 6; i++) {
          const a = i / 6 * Math.PI * 2;
          const hole = new THREE7.Path();
          const [c, sn] = [Math.cos(a), Math.sin(a)];
          const pts = [
            [6e-3, -18e-4],
            [0.021, -18e-4],
            [0.021, 18e-4],
            [6e-3, 18e-4]
          ].map(([u, v]) => new THREE7.Vector2(u * c - v * sn, u * sn + v * c));
          hole.setFromPoints(pts.reverse());
          sh.holes.push(hole);
        }
        const g = plate(s, sh, 2e-3, 5e-4);
        g.rotateX(-Math.PI / 2);
        s.add(p.ssBright, g, [cx, cav.y0 + 6e-4, dz]);
      } else s.add(p.ssBright, cyl(s, 0.028, 2e-3, "y", 16), [cx, cav.y0 + 16e-4, dz]);
      if (big)
        for (const sg of [-1, 1]) {
          const x = cx + sg * (FRAME + 0.028);
          slab2(s, p.ss, x - 15e-4, x + 15e-4, cav.y0, cav.y0 + 0.03, cav.z0 + 0.02, cav.z1 - 0.01, 5e-4);
          slab2(s, p.ss, Math.min(x, x + sg * 0.025), Math.max(x, x + sg * 0.025), cav.y0, cav.y0 + 25e-4, cav.z0 + 0.02, cav.z1 - 0.01, 5e-4);
        }
    }
    if (!fine1) slab2(s, p.ssHeat, cav.x0, cav.x1, cav.y0, cav.y1, cav.wall, cav.z1 - 2e-3);
    if (fine1) {
      const g = 4e-3;
      slab2(s, fm.wool, sk + g, cav.x0 - ct - g, base + sk + g, top - sk - g, cav.wall - ct, zFrame - 15e-4 - g);
      slab2(s, fm.wool, cav.x0 - ct - g, cav.x1 + 0.03, cav.y1 + ct + g, top - sk - g, cav.wall - ct, zFrame - 15e-4 - g);
      if (!big) slab2(s, fm.wool, cav.x0 - ct - g, cav.x1 + 0.03, base + sk + g, cav.y0 - 0.034, cav.wall - ct, zFrame - 15e-4 - g);
    }
    if (fine1) {
      const H = cav.y1 - cav.y0;
      const nl = H > 1.2 ? 3 : H > 0.65 ? 2 : 1;
      for (let i = 0; i < nl; i++) {
        const y = nl > 1 ? cav.y1 - 0.075 - i * (cav.y1 - cav.y0 - 0.15) / (nl - 1) : cav.y1 - 0.075;
        const z = cav.z1 - 0.13;
        const x = cav.x0;
        slab2(s, p.ss, x, x + 5e-3, y - 0.032, y + 0.032, z - 0.05, z + 0.05, 2e-3);
        slab2(s, fm.lamp, x + 53e-4, x + 58e-4, y - 0.02, y + 0.02, z - 0.035, z + 0.035);
        slab2(s, p.glass, x + 62e-4, x + 74e-4, y - 0.026, y + 0.026, z - 0.043, z + 0.043, 6e-4);
        if (fine2) {
          for (const sy of [-1, 1]) slab2(s, p.ssBright, x + 5e-3, x + 85e-4, y + sy * 0.029 - 3e-3, y + sy * 0.029 + 3e-3, z - 0.05, z + 0.05, 1e-3);
          for (const sz of [-1, 1]) slab2(s, p.ssBright, x + 5e-3, x + 85e-4, y - 0.026, y + 0.026, z + sz * 0.047 - 3e-3, z + sz * 0.047 + 3e-3, 1e-3);
          for (const sg of [-1, 1]) screw(s, p.ssBright, [x + 85e-4, y + sg * 0.029, z + sg * 0.047], 22e-4, [0, Math.PI / 2, 0]);
        }
      }
    }
    const rodR = 3e-3;
    const runnerSet = (sh, xc, zf, zb, ys, y0, y1, sides) => {
      for (const sg of sides) {
        const xf = xc + sg * FRAME;
        const xr = xc + sg * RUNNER;
        for (const z of [zf, zb]) {
          if (fine2) sh.add(p.ss, rod(4e-3, y1 - y0, "y", 10), [xf, (y0 + y1) / 2, z]);
          else sh.add(p.ss, box(7e-3, y1 - y0, 7e-3), [xf, (y0 + y1) / 2, z]);
        }
        for (const y of ys) {
          const yc = y - rodR;
          if (fine2) {
            sh.add(p.ss, rod(rodR, zf - zb, "z", 7), [xr, yc, (zf + zb) / 2]);
            for (const z of [zf, zb]) sh.add(p.ss, rod(rodR, Math.abs(xf - xr) + rodR, "x", 6), [(xf + xr) / 2, yc, z]);
            sh.add(p.ss, rod(rodR, 0.018, "y", 6), [xr, yc + 9e-3, zb]);
          } else {
            sh.add(p.ss, box(rodR * 2, rodR * 2, zf - zb), [xr, yc, (zf + zb) / 2]);
            if (fine1) sh.add(p.ss, box(Math.abs(xf - xr), rodR * 2, rodR * 2), [(xf + xr) / 2, yc, zf]);
          }
        }
        for (const y of [y0 + 4e-3, y1 - 4e-3]) sh.add(p.ss, fine2 ? rod(4e-3, zf - zb, "z", 10) : box(7e-3, 7e-3, zf - zb), [xf, y, (zf + zb) / 2]);
      }
    };
    if (fine1 && !big) {
      const y0 = cav.y0 + 0.02;
      const y1 = cav.y1 - 0.03;
      runnerSet(s, cx, cav.z1 - 0.03, cav.z0 + 0.022, L2.rails, y0, y1, [-1, 1]);
      if (fine2)
        for (const sg of [-1, 1])
          for (const z of [cav.z1 - 0.03, cav.z0 + 0.022]) {
            const xf = cx + sg * FRAME;
            const xw = sg < 0 ? cav.x0 : cav.x1;
            tube(s, p.ss, [[xf, y1, z], [xf, y1 + 0.014, z], [xw - sg * 8e-3, y1 + 0.014, z], [xw - sg * 8e-3, y1 - 4e-3, z]], 35e-4, 5e-3, 6);
            s.add(p.ssBright, cyl(s, 5e-3, 0.012, "x", 10), [xw - sg * 6e-3, y1 + 6e-3, z]);
          }
    }
    if (fine1) {
      const bx0 = cav.x0 + 0.03;
      const bx1 = cav.x1 - 0.03;
      const by0 = cav.y0 + 0.028;
      const by1 = cav.y1 - 0.028;
      const sh = roundRect(bx1 - bx0, by1 - by0, 6e-3, (bx0 + bx1) / 2, (by0 + by1) / 2);
      const eye = L2.fanR * 0.62;
      for (const fy of L2.fans) sh.holes.push(circleHole(cx, fy, eye));
      if (fine2) {
        const ns = Math.floor((by1 - by0 - 0.06) / 0.055);
        for (const x of [bx0 + 0.016, bx1 - 0.016])
          for (let i = 0; i < ns; i++) {
            const y = by0 + 0.04 + i * 0.055;
            const hole = new THREE7.Path();
            rectPath(hole, 8e-3, 0.036, 0, x, y + 0.018, true);
            sh.holes.push(hole);
          }
      }
      s.add(p.ss, plate(s, sh, 15e-4, 0, 24), [0, 0, cav.z0 - 15e-4]);
      for (const fy of L2.fans) {
        s.add(fm.perf, new THREE7.CircleGeometry(eye + 3e-3, s.seg(40, 12)), [cx, fy, cav.z0 - 8e-4]);
        if (fine2) s.add(p.ss, torus(s, eye + 2e-3, 18e-4, "z", Math.PI * 2, 40, 4), [cx, fy, cav.z0 - 5e-4]);
      }
      if (fine2) {
        for (const y of [by0 + 0.05, by1 - 0.05]) s.add(p.ssBright, cyl(s, 4e-3, 0.03, "y", 10), [bx0 - 4e-3, y, cav.z0 - 4e-3]);
        for (const y of [by0 + 0.04, by1 - 0.04]) {
          s.add(p.ssBright, cyl(s, 7e-3, 3e-3, "z", 14), [bx1 - 0.012, y, cav.z0 + 15e-4]);
          s.add(p.ss, box(9e-3, 16e-4, 16e-4), [bx1 - 0.012, y, cav.z0 + 32e-4]);
        }
      }
      if (fine2) for (const y of [by0 + 0.02, by1 - 0.02]) for (const x of [bx0 + 0.01, bx1 - 0.01]) slab2(s, p.ss, x - 6e-3, x + 6e-3, y - 6e-3, y + 6e-3, cav.wall, cav.z0 - 15e-4);
    }
    const fanJoints = [];
    if (fine1)
      for (const [fi, fy] of L2.fans.entries()) {
        const R = L2.fanR;
        const name = fi ? `fan_${fi + 1}` : "fan";
        fanJoints.push(name);
        const f = s.joint(name, [cx, fy, L2.fanZ]);
        const dep = 0.036;
        f.add(p.ssDull, cyl(f, R, 2e-3, "z", 48), [0, 0, -dep / 2 - 1e-3]);
        const nb = fine2 ? 14 : 10;
        for (let i = 0; i < nb; i++) f.add(p.ssDull, fanBlade(f, R * 0.42, R * 0.98, 0.55, 16e-4, dep), [0, 0, -dep / 2], [0, 0, i / nb * Math.PI * 2]);
        f.add(p.ssDull, lathe(f, [[R * 0.6, 0], [R, 0], [R, 2e-3], [R * 0.6, 4e-3]], 48), [0, 0, dep / 2], [Math.PI / 2, 0, 0]);
        f.add(p.ssBright, lathe(f, [[0, -4e-3], [0.034, -4e-3], [0.034, -2e-3], [0.026, 4e-3], [0.012, 0.014], [0, 0.016]], 24), [0, 0, -dep / 2], [Math.PI / 2, 0, 0]);
        if (fine2) f.add(p.ssBright, cyl(f, 9e-3, 8e-3, "z", 6), [0, 0, -dep / 2 + 0.02]);
        const gap = 0.36;
        for (const [k, Re] of [R + 0.022, R + 0.036].entries()) {
          s.add(glow, torus(s, Re, 42e-4, "z", Math.PI * 2 - gap, 56, 6), [cx, fy, L2.fanZ + (k ? 6e-3 : -4e-3)], [0, 0, Math.PI / 2 + gap / 2]);
          for (const sg of [-1, 1]) {
            const a = Math.PI / 2 + sg * (gap / 2);
            const [ex, ey] = [cx + Math.cos(a) * Re, fy + Math.sin(a) * Re];
            tube(s, glow, [[ex, ey, L2.fanZ + (k ? 6e-3 : -4e-3)], [ex, ey, L2.fanZ - 0.012], [ex, ey + 4e-3, cav.wall]], 42e-4, 6e-3, 8, false);
            if (fine2) s.add(p.ceramic, cyl(s, 7e-3, 0.012, "z", 12), [ex, ey + 4e-3, cav.wall + 6e-3]);
          }
        }
        if (fine2)
          for (let i = 0; i < 3; i++) {
            const a = -Math.PI / 2 + (i - 1) * Math.PI / 2.2;
            const rr = R + 0.029;
            s.add(p.ss, box(8e-3, 0.024, 2e-3), [cx + Math.cos(a) * rr, fy + Math.sin(a) * rr, L2.fanZ - 2e-3], [0, 0, a + Math.PI / 2]);
            s.add(p.ss, box(8e-3, 2e-3, L2.fanZ - cav.wall), [cx + Math.cos(a) * rr, fy + Math.sin(a) * rr, (L2.fanZ + cav.wall) / 2]);
          }
        s.add(p.ssBright, cyl(s, 9e-3, L2.fanZ - dep / 2 - cav.wall, "z", 14), [cx, fy, (cav.wall + L2.fanZ - dep / 2) / 2]);
        s.add(p.ssBright, cyl(s, 0.03, 4e-3, "z", 24), [cx, fy, cav.wall + 2e-3]);
        boltCircle(s, p.ssBright, [cx, fy, cav.wall + 4e-3], 0.024, 4, 24e-4, Math.PI / 4);
        {
          const zn = L2.fanZ + dep / 2 + 7e-3;
          const a = 0.6;
          const [ex, ey] = [cx + (R + 0.052) * Math.cos(a), fy + (R + 0.052) * Math.sin(a)];
          tube(s, p.ssBright, [[ex, ey, cav.wall], [ex, ey, zn], [cx + 0.02, fy + 0.014, zn]], 3e-3, 0.012, 8);
          s.add(p.brass, cyl(s, 45e-4, 0.012, "x", 10, 3e-3), [cx + 0.016, fy + 0.012, zn], [0, 0, 0.6]);
          if (fine2) s.add(p.brass, cyl(s, 7e-3, 6e-3, "z", 6), [ex, ey, cav.wall + 3e-3]);
        }
      }
    for (const fy of L2.fans) {
      s.add(p.ssDull, cyl(s, 0.07, 0.02, "z", 32), [cx, fy, zBack - 0.01]);
      if (fine1) s.add(p.ssDull, torus(s, 0.068, 3e-3, "z", Math.PI * 2, 32, 6), [cx, fy, zBack - 0.019]);
      boltCircle(s, p.ssBright, [cx, fy, zBack - 0.02], 0.058, 4, 26e-4, Math.PI / 4, [0, Math.PI, 0]);
    }
    const trolleyRest = [0, 0, 0];
    if (big && fine1) {
      const t = s.joint("rack_trolley", trolleyRest);
      const zf = cav.z1 - 0.02;
      const zb = cav.z0 + 0.02;
      const xl = cx - FRAME - 0.012;
      const xr = cx + FRAME + 0.012;
      const yb = cav.y0 + 0.1;
      const yt = L2.rails[L2.rails.length - 1] + 0.05;
      const post = 0.022;
      for (const x of [xl, xr])
        for (const z of [zf - post / 2, zb + post / 2]) {
          slab2(t, p.ss, x - post / 2, x + post / 2, yb, yt, z - post / 2, z + post / 2, fine2 ? 3e-3 : 0);
          t.at([0, cav.y0, 0], [0, 0, 0], () => wheelSet(t, p.poly, p.ss, [x, yb - cav.y0, z + 0.012], 0.038));
        }
      for (const y of [yb, yt - 0.012])
        for (const z of [zf - post / 2, zb + post / 2]) slab2(t, p.ss, xl, xr, y, y + 0.012, z - 0.01, z + 0.01, fine2 ? 2e-3 : 0);
      for (const y of [yb, yt - 0.012]) for (const x of [xl, xr]) slab2(t, p.ss, x - 0.01, x + 0.01, y, y + 0.012, zb + post, zf - post, fine2 ? 2e-3 : 0);
      if (fine1) slab2(t, p.ss, xl + 0.012, xr - 0.012, yb + 0.012, yb + 0.0135, zb + post, zf - post, 5e-4);
      runnerSet(t, cx, zf - post / 2, zb + post / 2, L2.rails, yb, yt, [-1, 1]);
      tube(t, p.ssBright, [[xl + 0.03, yt - 0.06, zf], [xl + 0.03, yt - 0.06, zf + 0.012], [xr - 0.03, yt - 0.06, zf + 0.012], [xr - 0.03, yt - 0.06, zf]], 9e-3, 8e-3, 12);
    }
    const door = s.joint("cavity_door", pivot);
    door.push([-HINGE_IN, 0, L2.zDoorBack - L2.zDoorFront]);
    {
      const W = L2.door.x1 - L2.door.x0;
      const T2 = L2.zDoorFront - L2.zDoorBack;
      const [y0, y1] = [L2.door.y0, L2.door.y1];
      const H = y1 - y0;
      const ym = (y0 + y1) / 2;
      const dx = L2.door.x0;
      const win = { x0: cav.x0 - dx - 0.024, x1: cav.x1 - dx + 0.024, y0: Math.max(cav.y0 - 0.03, y0 + 0.03), y1: cav.y1 + 0.024 };
      const [wcx, wcy, ww, wh] = [(win.x0 + win.x1) / 2, (win.y0 + win.y1) / 2, win.x1 - win.x0, win.y1 - win.y0];
      pane(door, fm.paneSmoke, fm.paneEdge, W, H, 6e-3, [W / 2, ym, T2 - 3e-3]);
      door.add(fm.frit, fritGeom(door, W, H, W / 2, ym, win, 0.022), [0, 0, T2 - 66e-4]);
      const fz0 = 68e-4;
      const fz1 = T2 - 82e-4;
      {
        const sh = roundRect(W - 2e-3, H - 2e-3, 4e-3, W / 2, ym);
        rectPath(sh, ww + 0.012, wh + 0.012, 0.025, wcx, wcy, true);
        door.add(p.ss, plate(door, sh, fz1 - fz0, fine1 ? 12e-4 : 0), [0, 0, fz0]);
      }
      if (fine1) {
        const zm = fz0 + (fz1 - fz0) * 0.58;
        pane(door, fm.paneClear, fm.paneEdge, ww + 0.03, wh + 0.03, 4e-3, [wcx, wcy, zm]);
        const sp = roundRect(ww + 0.016, wh + 0.016, 0.027, wcx, wcy);
        rectPath(sp, ww + 3e-3, wh + 3e-3, 0.0215, wcx, wcy, true);
        door.add(p.enamel, plate(door, sp, 0.012, fine2 ? 8e-4 : 0), [0, 0, zm - 6e-3]);
      }
      const ix0 = cav.x0 - 0.034 - dx;
      const ix1 = cav.x1 + 0.034 - dx;
      const iy0 = Math.max(cav.y0 - 0.034, y0 + 0.012);
      const iy1 = cav.y1 + 0.034;
      const [icx, icy] = [(ix0 + ix1) / 2, (iy0 + iy1) / 2];
      pane(door, fm.paneClear, fm.paneEdge, ix1 - ix0, iy1 - iy0, 5e-3, [icx, icy, 25e-4]);
      if (fine1) {
        const cr = roundRect(ix1 - ix0 - 2e-3, iy1 - iy0 - 2e-3, 6e-3, icx, icy);
        rectPath(cr, cav.x1 - cav.x0 + 0.016, Math.min(cav.y1 - cav.y0 + 0.016, iy1 - iy0 - 0.03), 0.02, cx - dx, (cav.y0 + cav.y1) / 2, true);
        door.add(p.ss, plate(door, cr, 6e-3, fine2 ? 1e-3 : 0), [0, 0, 69e-4]);
      }
      {
        const bs = roundRect(W - 2e-3, H - 2e-3, 3e-3, W / 2, ym);
        rectPath(bs, ix1 - ix0 - 0.03, iy1 - iy0 - 0.03, 6e-3, icx, icy, true);
        door.add(p.ssDull, plate(door, bs, 12e-4), [0, 0, 55e-4]);
      }
      if (fine2) {
        for (const yy of [iy0 + 0.1, iy1 - 0.1]) {
          door.add(p.ssBright, cyl(door, 4e-3, 0.034, "y", 12), [ix0 + 6e-3, yy, 5e-4 - 4e-3]);
          slab2(door, p.ssBright, ix0 + 4e-3, ix0 + 0.03, yy - 0.012, yy + 0.012, -12e-4, 55e-4, 1e-3);
        }
        for (const yy of [iy0 + 0.08, iy1 - 0.08]) {
          slab2(door, p.ssBright, ix1 - 0.012, ix1 + 8e-3, yy - 0.012, yy + 0.012, -12e-4, 55e-4, 1e-3);
          door.add(p.ssBright, cyl(door, 65e-4, 4e-3, "z", 16), [ix1 - 4e-3, yy, -32e-4]);
          door.add(p.enamel, box(9e-3, 15e-4, 12e-4), [ix1 - 4e-3, yy, -58e-4], [0, 0, 0.5]);
        }
        slab2(door, p.ss, ix0 + 0.02, ix1 - 0.02, iy0 - 6e-3, iy0 + 2e-3, -4e-3, 55e-4, 1e-3);
        slab2(door, p.ssBright, W - 0.03, W - 0.012, ym - 0.03, ym + 0.03, -5e-3, 68e-4, 2e-3);
        door.add(p.rubber, cyl(door, 6e-3, 0.014, "x", 14), [W - 0.021, ym, -75e-4]);
      }
      for (const [k0, k1] of [[y1 - 0.034, y1 + 1e-4], [y0 - 1e-4, y0 + 0.034]]) {
        door.add(p.ssBright, cyl(door, 75e-4, k1 - k0, "y", s.seg(20, 10)), [HINGE_IN, (k0 + k1) / 2, T2]);
        if (fine1) bit(door, p.ssBright, -3e-3, 15e-4, k0 + 2e-3, k1 - 2e-3, 8e-3, T2 - 2e-3, 8e-4);
        if (fine2) for (const z of [0.016, T2 * 0.55]) screw(door, p.ssBright, [-3e-3, (k0 + k1) / 2, z], 18e-4, [0, -Math.PI / 2, 0]);
      }
      const hl = big ? 0.5 : pans === 10 ? 0.36 : 0.26;
      const hx = W - 0.03;
      const hz = T2;
      const hy = big ? Math.min(ym, 1) : ym;
      for (const sg of [-1, 1]) {
        door.add(p.ssBright, lathe(door, [[0, 0], [0.019, 0], [0.019, 4e-3], [0.015, 0.012], [0.013, 0.026], [0, 0.026]], 24), [hx, hy + sg * (hl / 2), hz], [Math.PI / 2, 0, 0]);
        if (fine2) screw(door, p.ssBright, [hx, hy + sg * (hl / 2 - 0.012), hz + 5e-4], 2e-3);
      }
      tube(door, p.bakelite, [[hx, hy + hl / 2, hz + 0.018], [hx, hy + hl / 2 - 0.035, hz + 0.026], [hx, hy - hl / 2 + 0.035, hz + 0.026], [hx, hy - hl / 2, hz + 0.018]], 0.0115, 0.03, 16);
    }
    door.pop();
    const cut = s.joint("cutaway", [0, 0, 0]);
    {
      slab2(cut, p.ss, xR - sk, xR, base, top - sk, zBack, zFrame, 5e-4);
      if (fine1) cut.add(p.ss, sweepZ(linerR, cav.wall, cav.z1, ct));
      if (fine1) louvres2(cut, [xR + 1e-4, base + 0.12, zBack + 0.12], [0, Math.PI / 2, 0], 6, 0.11, 0.016);
      dataPlate(cut, [xR, base + 0.09, zFrame - 0.12], [0, Math.PI / 2, 0]);
      const P2 = L2.panel;
      const [py0, py1] = [L2.door.y0, L2.door.y1];
      slab2(cut, p.ss, P2.x0, P2.x1, py0, py1, zFrame, P2.z - 2e-3, 4e-3);
      const fx0 = P2.x0 + 8e-3;
      const fx1 = P2.x1 - 8e-3;
      const fw = fx1 - fx0;
      const sw = fw - 0.024;
      const shh = sw * 1.25;
      const sTop = big ? Math.min(py1 - 0.06, 1.72) : pans === 10 ? Math.min(py1 - 0.05, 1.68) : py1 - 0.03;
      const fy1 = Math.min(py1 - 8e-3, sTop + 0.028);
      const dialY = e.dialHeightM ?? sTop - shh - 0.075;
      const fy0 = pans === 6 ? py0 + 8e-3 : dialY - 0.14;
      slab2(cut, fm.blackGlass, fx0, fx1, fy0, fy1, P2.z - 3e-3, P2.z, 3e-3);
      const pcx = (fx0 + fx1) / 2;
      slab2(cut, p.screen, pcx - sw / 2, pcx + sw / 2, sTop - shh, sTop, P2.z - 1e-3, P2.z + 8e-4, 15e-4);
      if (fine1) cut.add(fm.combiUi, new THREE7.PlaneGeometry(sw - 6e-3, shh - 7e-3), [pcx, sTop - shh / 2, P2.z + 14e-4]);
      const dial2 = cut.joint("dial", [pcx, dialY, P2.z]);
      dial2.add(p.ssBright, lathe(dial2, [[0, 0], [0.034, 0], [0.035, 4e-3], [0.034, 0.02], [0.031, 0.023], [0, 0.023]], 48), [0, 0, 0], [Math.PI / 2, 0, 0]);
      dial2.add(p.bakelite, lathe(dial2, [[0, 0.0235], [0.027, 0.0235], [0.028, 0.025], [0.02, 0.027], [0, 0.0255]], 40), [0, 0, 0], [Math.PI / 2, 0, 0]);
      if (fine2) {
        for (let i = 0; i < 36; i++) {
          const a = i / 36 * Math.PI * 2;
          dial2.add(p.ssBright, box(2e-3, 26e-4, 0.014), [Math.cos(a) * 0.0348, Math.sin(a) * 0.0348, 0.012], [0, 0, a]);
        }
        dial2.add(p.ssBright, cyl(dial2, 22e-4, 1e-3, "z", 10), [0, 0.019, 0.0262]);
      }
      if (fine1) cut.add(p.ledAmber, torus(cut, 0.04, 12e-4, "z", Math.PI * 2, 48, 4), [pcx, dialY, P2.z + 4e-4]);
      if (fine2) {
        slab2(cut, p.rubber, pcx - 0.012, pcx + 0.012, dialY - 0.07, dialY - 0.058, P2.z, P2.z + 3e-3, 15e-4);
        slab2(cut, p.ledGreen, pcx - 0.018, pcx + 0.018, dialY - 0.085, dialY - 0.0835, P2.z, P2.z + 7e-4);
      }
      if (fine1 && pans !== 6) louvres2(cut, [pcx, py0 + 0.12, P2.z - 2e-3], [0, 0, 0], 8, fw - 0.06, 0.016);
      if (fine2 && pans !== 6) for (const sy of [py0 + 0.03, fy0 - 0.03]) for (const sx of [P2.x0 + 0.02, P2.x1 - 0.02]) screw(cut, p.ssBright, [sx, sy, P2.z - 2e-3], 24e-4);
      if (fine2) {
        const hy = pans === 6 ? py0 + 0.13 : py0 + 0.25;
        const hz = P2.z - 2e-3;
        cut.add(p.plastic, rbox(cut, 0.046, 0.074, 6e-3, 25e-4), [pcx, hy - 4e-3, hz + 3e-3]);
        cut.add(p.plastic, rbox(cut, 0.036, 0.012, 0.024, 4e-3), [pcx, hy - 0.036, hz + 0.014]);
        const gz = hz + 0.024;
        cut.add(p.bakelite, rbox(cut, 0.026, 0.07, 0.03, 0.011), [pcx, hy - 6e-3, gz]);
        cut.at([pcx, hy + 0.026, gz + 2e-3], [0.38, 0, 0], () => {
          cut.add(p.bakelite, lathe(cut, [[0, 0], [0.0135, 0], [0.0135, 8e-3], [0.0115, 0.018], [92e-4, 0.026], [0, 0.026]], 24));
          cut.add(p.ssBright, lathe(cut, [[0, 0.025], [92e-4, 0.025], [96e-4, 0.03], [88e-4, 0.038], [82e-4, 0.039], [0, 0.039]], 24));
          cut.add(p.enamel, cyl(cut, 62e-4, 6e-4, "y", 16), [0, 0.0392, 0]);
        });
        tube(cut, p.charcoal, [[pcx, hy + 0.018, gz + 0.016], [pcx, hy + 0.012, gz + 0.025], [pcx, hy - 0.02, gz + 0.023], [pcx, hy - 0.03, gz + 0.016]], 35e-4, 8e-3, 8);
        cut.add(p.ssBright, cyl(cut, 72e-4, 0.012, "y", 16), [pcx, hy - 0.046, gz]);
        const gx = pcx + 0.048;
        const gy = hy - 0.055;
        cut.add(p.ssBright, torus(cut, 95e-4, 24e-4, "z", Math.PI * 2, 24, 8), [gx, gy, hz + 16e-4]);
        cut.add(p.rubber, cyl(cut, 72e-4, 25e-4, "z", 16), [gx, gy, hz + 125e-5]);
        tube(cut, p.rubber, [[pcx, hy - 0.052, gz], [pcx + 3e-3, hy - 0.088, gz + 6e-3], [pcx + 0.026, hy - 0.104, gz + 4e-3], [gx, hy - 0.09, hz + 0.016], [gx, gy, hz + 8e-3], [gx, gy, hz - 4e-3]], 58e-4, 0.014, 12);
      }
      if (fine2) {
        const px = cav.x1 - 0.011;
        const pz = cav.z1 - 0.013;
        const yh = cav.y0 + (cav.y1 - cav.y0) * 0.42;
        const sy = cav.y1 - 0.07;
        const sz = cav.z1 - 0.05;
        slab2(cut, p.ss, cav.x1 - 3e-3, cav.x1, yh - 0.034, yh + 2e-3, pz - 9e-3, pz + 9e-3, 1e-3);
        slab2(cut, p.ss, px + 3e-3, cav.x1 - 3e-3, yh - 0.028, yh - 4e-3, pz - 12e-4, pz + 12e-4, 4e-4);
        cut.add(p.ss, cyl(cut, 42e-4, 0.03, "y", 16, 42e-4, true), [px, yh - 0.015, pz]);
        cut.add(p.ssBright, torus(cut, 42e-4, 8e-4, "y", Math.PI * 2, 16, 4), [px, yh, pz]);
        cut.add(p.ssBright, cyl(cut, 16e-4, 0.124, "y", 10), [px, yh + 8e-3 - 0.062, pz]);
        cut.add(p.ssBright, cyl(cut, 2e-4, 8e-3, "y", 10, 16e-4), [px, yh - 0.12, pz]);
        cut.add(p.gasket, lathe(cut, [[0, 0], [42e-4, 0], [62e-4, 6e-3], [66e-4, 0.034], [58e-4, 0.046], [4e-3, 0.054], [26e-4, 0.068], [0, 0.07]], 20), [px, yh + 6e-3, pz]);
        for (let i = 0; i < 5; i++) cut.add(p.gasket, torus(cut, 66e-4, 7e-4, "y", Math.PI * 2, 18, 4), [px, yh + 0.016 + i * 5e-3, pz]);
        tube(
          cut,
          p.gasket,
          [
            [px, yh + 0.074, pz],
            [px, yh + 0.098, pz - 6e-3],
            [px - 1e-3, yh + 0.082, pz - 0.024],
            [cav.x1 - 0.013, cav.y0 + 0.09, pz - 0.032],
            [cav.x1 - 0.014, cav.y0 + 0.062, sz + 4e-3],
            [cav.x1 - 0.015, cav.y0 + 0.1, sz],
            [cav.x1 - 0.016, sy - 0.03, sz],
            [cav.x1 - 0.018, sy, sz]
          ],
          21e-4,
          0.018,
          8,
          false
        );
        cut.add(p.ssBright, cyl(cut, 0.012, 4e-3, "x", 24), [cav.x1 - 2e-3, sy, sz]);
        cut.add(p.plastic, cyl(cut, 68e-4, 0.014, "x", 16, 85e-4), [cav.x1 - 0.011, sy, sz]);
        for (let i = 0; i < 6; i++) {
          const a = i / 6 * Math.PI * 2;
          cut.add(p.plastic, box(0.01, 16e-4, 16e-4), [cav.x1 - 0.011, sy + Math.cos(a) * 82e-4, sz + Math.sin(a) * 82e-4], [a, 0, 0]);
        }
      }
      if (fine2) slab2(cut, p.ssBright, L2.door.x1 - 0.034, L2.door.x1 - 8e-3, (py0 + py1) / 2 - 0.04, (py0 + py1) / 2 + 0.04, zFrame, zFrame + 4e-3, 15e-4);
    }
    {
      const vx = cav.x0 + 0.07;
      const vz = cav.wall + 0.05;
      const vh = L2.h - 4e-3 - top;
      s.add(p.ss, lathe(s, [[0.026, 0], [0.03, 0], [0.03, vh - 6e-3], [0.033, vh - 3e-3], [0.03, vh], [0.026, vh - 2e-3], [0.026, 0.01]], 32), [vx, top, vz]);
      s.add(p.enamel, cyl(s, 0.026, 2e-3, "y", 24), [vx, top + 0.012, vz]);
      s.add(p.ss, lathe(s, [[0.014, 0], [0.017, 0], [0.017, vh * 0.6], [0.014, vh * 0.6], [0.014, 6e-3]], 24), [vx + 0.085, top, vz]);
      s.add(p.enamel, cyl(s, 0.014, 2e-3, "y", 16), [vx + 0.085, top + 8e-3, vz]);
      if (fine1) louvres2(s, [w - 0.12, top + 1e-4, zBack + 0.11], [-Math.PI / 2, 0, 0], 7, 0.13, 0.017);
      if (fine2)
        for (const x of [0.03, w - 0.03])
          for (const z of [zBack + 0.02, L2.zDoorFront - 0.02]) screw(s, p.ssBright, [x, top, z], 26e-4, [-Math.PI / 2, 0, 0]);
    }
    if (fine1) {
      const zb = zBack - sk;
      for (const [i, x] of [w - 0.1, w - 0.16].entries()) {
        s.add(p.brass, cyl(s, 0.011, 0.018, "z", 6), [x, base + 0.08, zb - 9e-3]);
        s.add(p.brass, cyl(s, 8e-3, 8e-3, "z", 16), [x, base + 0.08, zb - 0.022]);
        if (fine2) s.add(i ? p.ledGreen : fm.red, cyl(s, 0.0115, 2e-3, "z", 16), [x, base + 0.08, zb - 1e-3]);
      }
      if (base > 0.03) {
        s.add(p.poly, cyl(s, 0.025, base - 0.014, "y", 20), [cx, (base + 0.014) / 2, zBack + 0.06]);
        s.add(p.ssBright, torus(s, 0.026, 3e-3, "y", Math.PI * 2, 24, 6), [cx, base - 0.02, zBack + 0.06]);
      } else {
        tube(s, p.poly, [[cx, 0.06, zBack + 4e-3], [cx, 0.06, -L2.d + 0.012], [cx, 1e-3, -L2.d + 0.012]], 0.011, 0.014, 16);
        s.add(p.ssBright, torus(s, 0.012, 2e-3, "z", Math.PI * 2, 24, 6), [cx, 0.06, zb - 2e-3]);
      }
      s.add(p.bakelite, cyl(s, 0.014, 0.016, "z", 6), [w - 0.08, top - 0.1, zb - 8e-3]);
      tube(s, p.rubber, [[w - 0.08, top - 0.1, zb - 0.016], [w - 0.08, top - 0.12, zb - 0.014], [w - 0.06, base + 0.02, zb - 0.014], [w - 0.06, 6e-3, zb - 0.014]], 9e-3, 0.03, 10);
      if (fine2) s.add(p.brass, cyl(s, 4e-3, 0.02, "z", 8), [0.06, base + 0.06, zb - 0.01]);
      dataPlate(s, [w - 0.2, top - 0.08, zb], [0, Math.PI, 0]);
    }
    const haze = new Haze({ x0: cav.x0 + 0.1, x1: cav.x1 - 0.1, y0: cav.y0 + 0.1, y1: cav.y1 - 0.1, z0: cav.z0 + 0.06, z1: cav.z1 - 0.08 }, pans === 6 ? 22 : pans === 10 ? 34 : 50, 0.36, pans, 0, 16054008, 0.42);
    if (fine1) {
      s.extra(haze.group);
      s.tris += haze.tris;
    }
    return (b) => {
      layerGlass(b.group);
      const fans = fanJoints.map((n) => b.joints.get(n));
      const doorJ = b.joints.get("cavity_door");
      const cutJ = b.joints.get("cutaway");
      const trolley = b.joints.get("rack_trolley");
      let speed = 0;
      let angle = 0;
      setGlow(glow, 0);
      const wf = cav.z1 - 0.02 - 0.011 + 0.012 - 0.038 * 0.4;
      const wr = cav.z0 + 0.02 + 0.011 + 0.012 - 0.038 * 0.4;
      const floorAt = (z) => cav.y0 * (1 - THREE7.MathUtils.smoothstep(z, cav.z1 - 5e-3, cav.z1 + 0.04));
      const X = new THREE7.Vector3(1, 0, 0);
      const pivotRest = new THREE7.Vector3(cx, cav.y0, wr);
      const rollTrolley = (j, dz) => {
        const [hf, hr] = [floorAt(wf + dz), floorAt(wr + dz)];
        const th = Math.asin(THREE7.MathUtils.clamp((hr - hf) / (wf - wr), -0.2, 0.2));
        j.quaternion.setFromAxisAngle(X, th);
        const pv = pivotRest.clone().add(new THREE7.Vector3(0, hr - cav.y0, dz));
        j.position.copy(pv.sub(pivotRest.clone().applyQuaternion(j.quaternion)));
      };
      const hooks = {
        glows: [glow],
        open: (f) => turnJoint(doorJ, "y", -Math.max(0, Math.min(1, f)) * 2.356),
        set: (name, v) => {
          if (name === "fan") speed = Math.max(0, Math.min(1, v));
          else if (name === "heat") setGlow(glow, v);
          else if (name === "steam") haze.set(v);
          else if (name === "cutaway" && cutJ) cutJ.visible = v < 0.5;
          else if (name === "dial") turnJoint(b.joints.get("dial"), "z", -v * Math.PI * 1.5);
          else if (name === "trolley" && trolley) rollTrolley(trolley, Math.max(0, Math.min(1, v)) * 0.62);
        },
        tick: (t, dt) => {
          angle += Math.max(0, Math.min(0.1, dt)) * speed * 14;
          for (const [i, f] of fans.entries()) turnJoint(f, "z", i % 2 ? -angle : angle);
          haze.tick(t);
        }
      };
      return hooks;
    };
  };
}
function gnPan(s, w, d, depth) {
  const t = 8e-4;
  const lip = 8e-3;
  const dr = depth * 0.08;
  if (!s.fine(2))
    return vessel(s, w, d, 0.028, [
      [lip + dr + 8e-3, -depth],
      [lip, -6e-3],
      [0, -2e-3],
      [15e-4, 0],
      [lip + t, -2e-3],
      [lip + dr + t + 8e-3, -depth + t]
    ]);
  return vessel(s, w, d, 0.028, [
    [lip + dr + 0.012, -depth],
    [lip + dr + 3e-3, -depth + 4e-3],
    [lip, -6e-3],
    [lip - 2e-3, -35e-4],
    [15e-4, -3e-3],
    [0, -15e-4],
    [15e-4, 0],
    [lip - 2e-3, 0],
    [lip + t, -2e-3],
    [lip + dr + t + 3e-3, -depth + 4e-3 + t],
    [lip + dr + t + 0.012, -depth + t]
  ]);
}
function sheetPan(s, w, d) {
  if (!s.fine(2))
    return vessel(s, w, d, 0.012, [
      [6e-3, -0.025],
      [12e-4, -5e-3],
      [-26e-4, -18e-4],
      [12e-4, 4e-4],
      [36e-4, -0.0236],
      [66e-4, -0.0246]
    ]);
  return vessel(s, w, d, 0.012, [
    [6e-3, -0.025],
    [3e-3, -0.0235],
    [12e-4, -5e-3],
    [-12e-4, -38e-4],
    [-26e-4, -18e-4],
    [-16e-4, 4e-4],
    [12e-4, 4e-4],
    [26e-4, -2e-3],
    [36e-4, -0.0236],
    [66e-4, -0.0246]
  ]);
}
function rolls(s, m, w, d, nx, nz, r, seed) {
  const rr = rng2(seed);
  const px = w / nx;
  const pz = d / nz;
  if (s.fine(2)) {
    for (let i = 0; i < nx; i++)
      for (let j = 0; j < nz; j++) {
        const k = 0.9 + rr() * 0.2;
        const g2 = lathe(s, [[r * k * 0.9, 0], [r * k * 1.02, r * 0.3], [r * k * 0.82, r * 0.8], [r * k * 0.4, r * 1.08], [0, r * 1.12]], 10);
        s.add(m, g2, [-w / 2 + px * (i + 0.5) + (rr() - 0.5) * 6e-3, 0, -d / 2 + pz * (j + 0.5) + (rr() - 0.5) * 6e-3], [0, rr() * 3, 0], [1, k, 1 + (rr() - 0.5) * 0.08]);
      }
    return;
  }
  const g = new THREE7.PlaneGeometry(w, d, nx * 2, nz * 2);
  g.rotateX(-Math.PI / 2);
  const p = g.attributes.position;
  for (let i = 0; i < p.count; i++) {
    const [x, z] = [p.getX(i) + w / 2, p.getZ(i) + d / 2];
    const bump = Math.max(0, Math.sin(x / px * Math.PI)) * Math.max(0, Math.sin(z / pz * Math.PI));
    p.setY(i, r * 1.1 * Math.sqrt(bump));
  }
  g.computeVertexNormals();
  s.add(m, g);
}
function dial(s, body, bezel, at, r = 0.022) {
  s.at(at, [0, 0, 0], () => {
    if (s.detail === 0) {
      s.add(body, new THREE7.CylinderGeometry(r * 0.7, r, 0.027, 8).rotateX(Math.PI / 2), [0, 0, 0.0155]);
      return;
    }
    s.add(bezel, cyl(s, r * 1.18, 2e-3, "z", 32), [0, 0, 1e-3]);
    const g = lathe(s, [[0, 2e-3], [r, 2e-3], [r, 6e-3], [r * 0.82, 9e-3], [r * 0.72, 0.012], [r * 0.7, 0.024], [r * 0.6, 0.028], [0, 0.029]], s.fine(2) ? 36 : 12);
    g.rotateX(Math.PI / 2);
    s.add(body, g);
    s.add(body, s.fine(2) ? rbox(s, r * 0.28, r * 1.3, 0.012, 2e-3) : box(r * 0.28, r * 1.3, 0.012), [0, r * 0.2, 0.022]);
    if (s.fine(2))
      for (let i = 0; i < 12; i++) {
        const a = i / 12 * Math.PI * 2;
        s.add(body, box(r * 0.16, r * 0.16, 0.011), [Math.cos(a) * r * 0.7, Math.sin(a) * r * 0.7, 0.018], [0, 0, a]);
      }
  });
}
function leg(s, m, x, z, y0, y1, r = 0.0205) {
  if (s.detail === 0) s.add(m, cyl(s, r, y1 - y0, "y", 8), [x, (y0 + y1) / 2, z]);
  else roundLeg(s, m, x, z, y0, y1, r);
}
function liveLamp(on) {
  const m = new THREE7.MeshBasicMaterial({ color: on });
  m.userData.uv = "own";
  m.userData.on = on;
  return m;
}
function setLamp(m, v) {
  const c = new THREE7.Color(m.userData.on);
  const off = new THREE7.Color(2762532);
  m.color.copy(off.lerp(c, Math.max(0, Math.min(1, v))));
}
var holdingCabinet = (s, e) => {
  const p = palette();
  const fm = mats();
  const { w, d, h } = e;
  const fine1 = s.fine(1);
  const fine2 = s.fine(2);
  const [bx0, bx1] = [0.02, w - 0.02];
  const zf = -0.068;
  const zb = -d + 0.048;
  const yb = 0.17;
  const yMod = h - 0.178;
  const doorY = [yb + 0.045, yMod - 6e-3];
  const zDoorBack = zf + 6e-3;
  const zDoorFront = -0.016;
  const cav = { x0: 0.07, x1: w - 0.07, y0: yb + 0.065, y1: yMod - 0.03, z0: zb + 0.035, z1: zf - 2e-3 };
  const cx = w / 2;
  for (const x of [bx0 + 0.07, bx1 - 0.07])
    for (const [i, z] of [zf - 0.07, zb + 0.07].entries()) {
      wheelSet(s, p.poly, p.ss, [x, yb, z], 0.0635);
      if (fine2 && i === 0) s.add(fm.red, box(0.03, 5e-3, 0.022), [x, 0.14, z + 0.045], [-0.3, 0, 0]);
    }
  slab2(s, p.ss, bx0, bx1, yb, yb + 0.05, zb, zf, fine2 ? 3e-3 : 0);
  s.at([0, yb + 0.025, 0], [Math.PI / 2, 0, 0], () => rectLoop(s, p.rubber, 0.02, w - 0.02, zb, zf, 0, 0.02, 0.03, fine2 ? 12 : 6));
  slab2(s, p.ss, bx0, bx0 + 12e-4, yb + 0.05, yMod, zb, zf, fine2 ? 5e-4 : 0);
  slab2(s, p.ss, bx1 - 12e-4, bx1, yb + 0.05, yMod, zb, zf, fine2 ? 5e-4 : 0);
  slab2(s, p.ssDull, bx0, bx1, yb + 0.05, yMod, zb - 12e-4, zb);
  {
    const sh = roundRect(bx1 - bx0, yMod - yb - 0.05, 2e-3, cx, (yMod + yb + 0.05) / 2);
    rectPath(sh, cav.x1 - cav.x0, cav.y1 - cav.y0, 0.01, cx, (cav.y0 + cav.y1) / 2, true);
    s.add(p.ss, plate(s, sh, 2e-3), [0, 0, zf - 2e-3]);
  }
  if (fine1) {
    slab2(s, p.ssDull, cav.x0 - 12e-4, cav.x0, cav.y0, cav.y1, cav.z0, cav.z1);
    slab2(s, p.ssDull, cav.x1, cav.x1 + 12e-4, cav.y0, cav.y1, cav.z0, cav.z1);
    slab2(s, p.ssDull, cav.x0, cav.x1, cav.y1, cav.y1 + 12e-4, cav.z0, cav.z1);
    slab2(s, p.ssDull, cav.x0, cav.x1, cav.y0 - 12e-4, cav.y0, cav.z0, cav.z1);
    slab2(s, p.ssHeat, cav.x0, cav.x1, cav.y0, cav.y1, cav.z0 - 12e-4, cav.z0);
    const [dy0, dy1] = [cav.y0 + 0.08, cav.y1 - 0.04];
    s.add(fm.perf, new THREE7.PlaneGeometry(cav.x1 - cav.x0 - 0.1, dy1 - dy0), [cx, (dy0 + dy1) / 2, cav.z0 + 0.03]);
    for (const x of [cav.x0 + 0.045, cav.x1 - 0.045]) slab2(s, p.ssDull, x - 6e-3, x + 6e-3, dy0, dy1, cav.z0, cav.z0 + 0.031);
    for (const y of [dy0, dy1]) slab2(s, p.ssDull, cav.x0 + 0.04, cav.x1 - 0.04, y - 6e-3, y + 6e-3, cav.z0, cav.z0 + 0.031);
  }
  const rails = [];
  for (let y = cav.y0 + 0.1; y < cav.y1 - 0.06; y += 0.0762) rails.push(y);
  if (fine1)
    for (const sg of [-1, 1]) {
      const xu = cx + sg * 0.248;
      const xi = cx + sg * 0.22;
      for (const z of [cav.z1 - 0.04, cav.z0 + 0.07]) slab2(s, p.ss, xu - 8e-3, xu + 8e-3, cav.y0 + 0.03, cav.y1 - 0.02, z - 0.0125, z + 0.0125, fine2 ? 1e-3 : 0);
      for (const y of rails) {
        slab2(s, p.ss, Math.min(xu, xi), Math.max(xu, xi), y - 16e-4, y, cav.z0 + 0.05, cav.z1 - 0.025);
        if (fine2) slab2(s, p.ss, xu - 8e-4 + sg * 8e-3, xu + 8e-4 + sg * 8e-3, y - 0.018, y, cav.z0 + 0.05, cav.z1 - 0.025);
      }
    }
  if (fine1 && s.name !== "NSF-HOLDING-CABINET-EMPTY") {
    const pz2 = (cav.z0 + 0.05 + cav.z1 - 0.025) / 2;
    const loads = fine2 ? [5, 9, 12] : [5, 9];
    for (const [k, li] of loads.entries()) {
      const y = rails[li];
      if (y === void 0) continue;
      s.add(p.alu, sheetPan(s, 0.46, 0.66), [cx, y + 38e-4, pz2]);
      if (k < 2) s.at([cx, y + 38e-4 - 0.0246 + 6e-4, pz2], [0, 0, 0], () => rolls(s, fm.dough, 0.42, 0.62, 4, 7, 0.03, 40 + k));
    }
  }
  if (fine1) {
    const wz = (cav.z0 + cav.z1) / 2;
    s.add(p.ss, gnPan(s, 0.3, 0.46, 0.065), [cx, cav.y0 + 0.066, wz]);
    s.add(p.water, box(0.27, 16e-4, 0.43), [cx, cav.y0 + 0.035, wz]);
    if (fine2) tube(s, p.ssHeat, [[cx - 0.08, cav.y0 + 0.07, wz - 0.24], [cx - 0.08, cav.y0 + 0.012, wz - 0.18], [cx - 0.08, cav.y0 + 0.012, wz + 0.15], [cx + 0.08, cav.y0 + 0.012, wz + 0.15], [cx + 0.08, cav.y0 + 0.012, wz - 0.18], [cx + 0.08, cav.y0 + 0.07, wz - 0.24]], 4e-3, 0.03, 8);
  }
  const vapour = new Haze({ x0: cx - 0.12, x1: cx + 0.12, y0: cav.y0 + 0.06, y1: cav.y0 + 0.45, z0: (cav.z0 + cav.z1) / 2 - 0.18, z1: (cav.z0 + cav.z1) / 2 + 0.18 }, 8, 0.16, 81, 0.25, 16777215, 0.3);
  if (fine1) {
    s.extra(vapour.group);
    s.tris += vapour.tris;
  }
  slab2(s, p.ss, bx0, bx1, yMod, h - 2e-3, zb, zf, 4e-3);
  slab2(s, p.ss, bx0 + 4e-3, bx1 - 4e-3, yMod + 4e-3, h - 6e-3, zf, zDoorFront - 3e-3, 4e-3);
  const pz = zDoorFront - 3e-3;
  const pY = (yMod + h) / 2;
  slab2(s, p.bakelite, bx0 + 0.03, bx1 - 0.03, yMod + 0.025, h - 0.028, pz - 2e-3, pz + 1e-3, 3e-3);
  s.add(fm.holdDisplay, new THREE7.PlaneGeometry(0.15, 0.045), [cx, pY + 0.012, pz + 18e-4]);
  slab2(s, p.screen, cx - 0.08, cx + 0.08, pY - 0.016, pY + 0.04, pz, pz + 12e-4, 2e-3);
  const heatLamp = liveLamp(16752704);
  const humLamp = liveLamp(4906624);
  const knobs = [];
  for (const [i, x] of [bx0 + 0.11, bx1 - 0.11].entries()) {
    const name = i ? "humidity_knob" : "temp_knob";
    const j = s.joint(name, [x, pY, pz + 1e-3]);
    dial(j, p.bakelite, p.ssBright, [0, 0, 0], 0.022);
    knobs.push(name);
    if (fine1) s.add(i ? humLamp : heatLamp, cyl(s, 35e-4, 3e-3, "z", 12), [x + (i ? -0.05 : 0.05), pY + 0.03, pz + 2e-3]);
    if (fine2) s.add(p.enamel, cyl(s, 0.032, 6e-4, "z", 32), [x, pY, pz + 17e-4]);
  }
  if (fine1) slab2(s, p.plastic, cx + 0.12, cx + 0.145, pY - 0.035, pY - 5e-3, pz, pz + 6e-3, fine2 ? 2e-3 : 0);
  if (fine1) for (const sg of [-1, 1]) louvres2(s, [sg < 0 ? bx0 : bx1, (yMod + h) / 2, (zb + zf) / 2], [0, sg * Math.PI / 2, 0], 5, 0.25, 0.022);
  for (const x of [bx0 + 0.07, bx1 - 0.07]) {
    tube(s, p.ss, [[x, 0.85, zb], [x, 0.85, -d + 0.016], [x, 1.45, -d + 0.016], [x, 1.45, zb]], 0.0135, 0.03, 14);
    if (fine1) for (const y of [0.85, 1.45]) s.add(p.ss, cyl(s, 0.022, 4e-3, "z", 20), [x, y, zb - 2e-3]);
  }
  dataPlate(s, [bx1, yb + 0.15, zf - 0.12], [0, Math.PI / 2, 0]);
  if (fine1) tube(s, p.rubber, [[bx1 - 0.1, h - 0.1, zb], [bx1 - 0.1, h - 0.1, zb - 0.02], [bx1 - 0.1, yb + 0.06, zb - 0.02]], 5e-3, 0.03, 8);
  const door = s.joint("cabinet_door", [bx0, 0, zDoorBack]);
  {
    const W = bx1 - bx0;
    const T2 = zDoorFront - zDoorBack;
    const [y0, y1] = doorY;
    const H = y1 - y0;
    const [wy0, wy1] = [y0 + 0.2, y1 - 0.13];
    const [wx0, wx1] = [0.075, W - 0.075];
    const skin = roundRect(W, H, 6e-3, W / 2, (y0 + y1) / 2);
    rectPath(skin, wx1 - wx0, wy1 - wy0, 0.012, (wx0 + wx1) / 2, (wy0 + wy1) / 2, true);
    door.add(p.ss, plate(door, skin, T2 - 4e-3, fine1 ? 2e-3 : 0), [0, 0, 4e-3]);
    door.add(p.ssDull, plate(door, skin, 4e-3), [0, 0, 0]);
    const [wcx, wcy, ww, wh] = [(wx0 + wx1) / 2, (wy0 + wy1) / 2, wx1 - wx0, wy1 - wy0];
    pane(door, fm.paneClear, fm.paneEdge, ww + 0.012, wh + 0.012, 4e-3, [wcx, wcy, T2 - 6e-3]);
    if (fine1) {
      pane(door, fm.paneClear, fm.paneEdge, ww + 0.012, wh + 0.012, 4e-3, [wcx, wcy, 8e-3]);
      const sp = roundRect(ww + 4e-3, wh + 4e-3, 0.013, wcx, wcy);
      rectPath(sp, ww - 0.018, wh - 0.018, 6e-3, wcx, wcy, true);
      door.add(p.charcoal, plate(door, sp, T2 - 0.0186, fine2 ? 6e-4 : 0), [0, 0, 0.0103]);
    }
    if (fine1) {
      const tr = roundRect(wx1 - wx0 + 0.024, wy1 - wy0 + 0.024, 0.016, (wx0 + wx1) / 2, (wy0 + wy1) / 2);
      rectPath(tr, wx1 - wx0 - 4e-3, wy1 - wy0 - 4e-3, 0.01, (wx0 + wx1) / 2, (wy0 + wy1) / 2, true);
      door.add(p.ssBright, plate(door, tr, 16e-4, fine2 ? 5e-4 : 0), [0, 0, T2]);
    }
    if (fine1) rectLoop(door, p.gasket, 0.02, W - 0.02, y0 + 0.02, y1 - 0.02, -25e-4, 45e-4, 0.02, fine2 ? 8 : 5);
    const hx = W - 0.04;
    const hy = 0.98;
    for (const sg of [-1, 1]) door.add(p.ssBright, cyl(door, 0.012, 0.022, "z", 16), [hx, hy + sg * 0.16, T2 + 0.011]);
    tube(door, p.ssBright, [[hx, hy + 0.16, T2 + 0.016], [hx, hy - 0.16, T2 + 0.016]], 0.012, 0.01, 16);
    if (fine2) slab2(door, p.ssBright, W - 0.03, W - 0.012, hy - 0.025, hy + 0.025, -6e-3, 2e-3, 2e-3);
    for (const y of [y0 + 0.12, (y0 + y1) / 2, y1 - 0.12]) {
      door.add(p.ssBright, cyl(door, 75e-4, 0.09, "y", 16), [0, y, 0]);
      if (fine1) slab2(door, p.ssBright, 4e-3, 0.034, y - 0.04, y + 0.04, T2, T2 + 2e-3, fine2 ? 1e-3 : 0);
      if (fine2) for (const sy of [-1, 1]) screw(door, p.ssBright, [0.022, y + sy * 0.025, T2 + 2e-3], 24e-4);
    }
  }
  return (b) => {
    layerGlass(b.group);
    setLamp(heatLamp, 0);
    setLamp(humLamp, 0);
    const doorJ = b.joints.get("cabinet_door");
    return {
      open: (f) => turnJoint(doorJ, "y", -Math.max(0, Math.min(1, f)) * 3.05),
      set: (name, v) => {
        if (name === "heat") {
          setLamp(heatLamp, v > 0.05 ? 1 : 0);
          turnJoint(b.joints.get(knobs[0]), "z", -v * Math.PI * 1.5);
        } else if (name === "humidity") {
          setLamp(humLamp, v > 0.05 ? 1 : 0);
          turnJoint(b.joints.get(knobs[1]), "z", -v * Math.PI * 1.5);
          vapour.set(v);
        }
      },
      tick: (t) => vapour.tick(t)
    };
  };
};
var microwave = (s, e) => {
  const p = palette();
  const fm = mats();
  const { w, d, h } = e;
  const fine1 = s.fine(1);
  const fine2 = s.fine(2);
  const yb = 0.014;
  const zf = -0.04;
  const zb = -d + 6e-3;
  const doorX = [6e-3, 0.312];
  const doorY = [yb + 8e-3, h - 0.01];
  const cav = { x0: 0.034, x1: 0.284, y0: 0.05, y1: h - 0.055, z0: -0.43, z1: zf - 2e-3 };
  const lamp = liveLamp(16767392);
  for (const x of [0.03, w - 0.03]) for (const z of [zf - 0.03, zb + 0.03]) s.add(p.rubber, cyl(s, 0.014, yb, "y", 16, 0.011), [x, yb / 2, z]);
  const rb = 6e-3;
  slab2(s, p.ss, rb, w - rb, h - 12e-4, h, zb, zf);
  slab2(s, p.ss, 0, 12e-4, yb, h - rb, zb, zf);
  slab2(s, p.ss, w - 12e-4, w, yb, h - rb, zb, zf);
  for (const [x, a0] of [
    [rb, Math.PI],
    [w - rb, Math.PI / 2]
  ]) {
    s.add(p.ss, new THREE7.CylinderGeometry(rb, rb, zf - zb, s.seg(12, 3), 1, true, a0, Math.PI / 2).rotateX(Math.PI / 2), [x, h - rb, (zf + zb) / 2]);
  }
  slab2(s, p.ssDull, 12e-4, w - 12e-4, yb, yb + 12e-4, zb, zf - 2e-3);
  slab2(s, p.ssDull, 12e-4, w - 12e-4, yb, h - 12e-4, zb, zb + 12e-4);
  if (fine1) {
    for (const sg of [-1, 1]) louvres2(s, [sg < 0 ? 0 : w, h * 0.55, zb + 0.1], [0, sg * Math.PI / 2, 0], 8, 0.12, 0.016);
    louvres2(s, [w * 0.6, h * 0.5, zb], [0, Math.PI, 0], 9, 0.2, 0.016);
  }
  {
    const sh = roundRect(w - 1e-3, h - yb - 1e-3, 58e-4, w / 2, (h + yb) / 2);
    rectPath(sh, cav.x1 - cav.x0, cav.y1 - cav.y0, 8e-3, (cav.x0 + cav.x1) / 2, (cav.y0 + cav.y1) / 2, true);
    s.add(p.ss, plate(s, sh, 2e-3), [0, 0, zf - 2e-3]);
    if (fine1) for (const y of [cav.y0 + 0.04, cav.y1 - 0.04]) slab2(s, p.enamel, cav.x1 + 0.012, cav.x1 + 0.018, y - 0.012, y + 0.012, zf, zf + 5e-4);
  }
  const kx0 = doorX[1] + 6e-3;
  const kx1 = w - 6e-3;
  const kz = -0.014;
  slab2(s, p.ss, kx0, kx1, doorY[0], doorY[1], zf, kz - 1e-3, 3e-3);
  slab2(s, p.charcoal, kx0 + 6e-3, kx1 - 6e-3, doorY[0] + 0.012, doorY[1] - 0.012, kz - 15e-4, kz, 2e-3);
  const kcx = (kx0 + kx1) / 2;
  slab2(s, p.screen, kcx - 0.038, kcx + 0.038, h - 0.07, h - 0.035, kz - 5e-4, kz + 8e-4, 1e-3);
  s.add(fm.mwDisplay, new THREE7.PlaneGeometry(0.07, 0.028), [kcx, h - 0.0525, kz + 12e-4]);
  s.add(fm.keypad, new THREE7.PlaneGeometry(0.076, 0.152), [kcx, h - 0.17, kz + 6e-4]);
  if (fine2) slab2(s, p.ssBright, kcx - 0.04, kcx + 0.04, doorY[0] + 0.03, doorY[0] + 0.034, kz - 1e-3, kz + 1e-3, 1e-3);
  dataPlate(s, [w * 0.5, h * 0.35, zb], [0, Math.PI, 0], 0.08, 0.045);
  if (fine1) tube(s, p.rubber, [[w - 0.06, 0.07, zb], [w - 0.06, 0.07, -d + 5e-4], [w - 0.06, yb + 4e-3, -d + 5e-4]], 4e-3, 0.02, 8);
  if (fine1) {
    const t = 12e-4;
    const lampAt = { y: cav.y1 - 0.045, z: cav.z1 - 0.11, w: 0.06, h: 0.04 };
    const inletAt = { y: cav.y1 - 0.06, z: cav.z0 + 0.1, w: 0.08, h: 0.0533 };
    const sideWall = (x, hole) => {
      const sh = roundRect(cav.z1 - cav.z0, cav.y1 - cav.y0, 0, -(cav.z0 + cav.z1) / 2, (cav.y0 + cav.y1) / 2);
      sh.holes.push(rectPath(new THREE7.Path(), hole.w, hole.h, fine2 ? 4e-3 : 0, -hole.z, hole.y, true));
      const g = plate(s, sh, t);
      g.rotateY(Math.PI / 2);
      s.add(p.ssDull, g, [x, 0, 0]);
    };
    sideWall(cav.x0 - t, lampAt);
    sideWall(cav.x1, inletAt);
    slab2(s, p.ssDull, cav.x0, cav.x1, cav.y1, cav.y1 + t, cav.z0, cav.z1);
    slab2(s, p.ssDull, cav.x0, cav.x1, cav.y0, cav.y1, cav.z0 - t, cav.z0);
    s.add(fm.grille, new THREE7.PlaneGeometry(lampAt.w, lampAt.h).rotateY(Math.PI / 2), [cav.x0 - t / 2, lampAt.y, lampAt.z]);
    s.add(lamp, new THREE7.PlaneGeometry(lampAt.w, lampAt.h).rotateY(Math.PI / 2), [cav.x0 - 7e-3, lampAt.y, lampAt.z]);
    {
      const [ly0, ly1, lz0, lz1] = [lampAt.y - lampAt.h / 2, lampAt.y + lampAt.h / 2, lampAt.z - lampAt.w / 2, lampAt.z + lampAt.w / 2];
      slab2(s, p.ssBright, cav.x0 - 75e-4, cav.x0 - t, ly0 - 1e-3, ly1 + 1e-3, lz0 - 1e-3, lz0);
      slab2(s, p.ssBright, cav.x0 - 75e-4, cav.x0 - t, ly0 - 1e-3, ly1 + 1e-3, lz1, lz1 + 1e-3);
      slab2(s, p.ssBright, cav.x0 - 75e-4, cav.x0 - t, ly0 - 1e-3, ly0, lz0, lz1);
      slab2(s, p.ssBright, cav.x0 - 75e-4, cav.x0 - t, ly1, ly1 + 1e-3, lz0, lz1);
    }
    s.add(fm.grille, new THREE7.PlaneGeometry(inletAt.w, inletAt.h).rotateY(-Math.PI / 2), [cav.x1 + t / 2, inletAt.y, inletAt.z]);
    s.add(p.enamel, new THREE7.PlaneGeometry(inletAt.w, inletAt.h).rotateY(-Math.PI / 2), [cav.x1 + 8e-3, inletAt.y, inletAt.z]);
    for (const x of [cav.x0, cav.x1])
      for (const y of [cav.y0 + 0.075, cav.y0 + 0.145]) s.add(p.ssDull, fine2 ? rbox(s, 6e-3, 0.011, cav.z1 - cav.z0 - 0.07, 29e-4) : box(4e-3, 9e-3, cav.z1 - cav.z0 - 0.07), [x, y, (cav.z0 + cav.z1) / 2 - 0.01]);
    if (fine2) s.add(p.ssDull, rbox(s, cav.x1 - cav.x0 - 0.06, cav.y1 - cav.y0 - 0.07, 6e-3, 28e-4), [(cav.x0 + cav.x1) / 2, (cav.y0 + cav.y1) / 2, cav.z0 - 15e-4]);
    slab2(s, p.ceramic, cav.x0, cav.x1, cav.y0 - 6e-3, cav.y0, cav.z0, cav.z1, fine2 ? 1e-3 : 0);
    if (fine2) for (const x of [cav.x0 + 15e-4, cav.x1 - 15e-4]) s.add(p.gasket, cyl(s, 18e-4, cav.z1 - cav.z0, "z", 8), [x, cav.y0, (cav.z0 + cav.z1) / 2]);
    const wg = [cav.x1 - 8e-4, cav.y1 - 0.042, (cav.z0 + cav.z1) / 2 + 0.02];
    s.add(fm.mica, new THREE7.PlaneGeometry(0.12, 0.072).rotateY(-Math.PI / 2), wg);
    s.add(fm.mica, new THREE7.PlaneGeometry(0.16, 0.2).rotateX(Math.PI / 2), [(cav.x0 + cav.x1) / 2, cav.y1 - 8e-4, (cav.z0 + cav.z1) / 2]);
    if (fine2) {
      for (const sz of [-1, 1]) s.add(p.hdpe, lathe(s, [[0, 0], [4e-3, 0], [36e-4, 12e-4], [0, 16e-4]], 12), [wg[0], wg[1], wg[2] + sz * 0.052], [0, 0, Math.PI / 2]);
      for (const sx of [-1, 1]) for (const sz of [-1, 1]) s.add(p.hdpe, lathe(s, [[0, 0], [4e-3, 0], [36e-4, 12e-4], [0, 16e-4]], 12), [(cav.x0 + cav.x1) / 2 + sx * 0.07, cav.y1 - 8e-4, (cav.z0 + cav.z1) / 2 + sz * 0.09], [Math.PI, 0, 0]);
    }
  } else slab2(s, p.charcoal, cav.x0, cav.x1, cav.y0, cav.y1, cav.z0, cav.z1 - 3e-3);
  const door = s.joint("door", [doorX[0], 0, zf]);
  {
    const W = doorX[1] - doorX[0];
    const T2 = 0.026;
    const [y0, y1] = doorY;
    const [wx0, wx1, wy0, wy1] = [0.032, W - 0.048, y0 + 0.042, y1 - 0.042];
    const fr = roundRect(W, y1 - y0, 4e-3, W / 2, (y0 + y1) / 2);
    rectPath(fr, wx1 - wx0, wy1 - wy0, 6e-3, (wx0 + wx1) / 2, (wy0 + wy1) / 2, true);
    door.add(p.ss, plate(door, fr, T2 - 6e-3, fine1 ? 15e-4 : 0), [0, 0, 6e-3]);
    door.add(p.glass, box(wx1 - wx0 + 8e-3, wy1 - wy0 + 8e-3, 3e-3), [(wx0 + wx1) / 2, (wy0 + wy1) / 2, T2 - 4e-3]);
    door.add(fm.screenMesh, new THREE7.PlaneGeometry(wx1 - wx0 + 4e-3, wy1 - wy0 + 4e-3), [(wx0 + wx1) / 2, (wy0 + wy1) / 2, T2 - 85e-4]);
    if (fine1) door.add(p.glass, box(wx1 - wx0 + 8e-3, wy1 - wy0 + 8e-3, 2e-3), [(wx0 + wx1) / 2, (wy0 + wy1) / 2, 9e-3]);
    door.add(p.charcoal, plate(door, fr, 6e-3), [0, 0, 0]);
    if (fine2) for (const y of [cav.y0 + 0.04, cav.y1 - 0.04]) slab2(door, p.ssBright, W - 0.022 + 6e-3, W - 0.016 + 6e-3, y - 0.01, y + 0.01, -0.014, 0, 1e-3);
    const hx = W - 0.022;
    for (const y of [y0 + 0.06, y1 - 0.06]) door.add(p.ssBright, cyl(door, 9e-3, 0.016, "z", 14), [hx, y, T2 + 8e-3]);
    tube(door, p.ssBright, [[hx, y1 - 0.06, T2 + 0.01], [hx, y1 - 0.08, T2 + 0.02], [hx, y0 + 0.08, T2 + 0.02], [hx, y0 + 0.06, T2 + 0.01]], 85e-4, 0.02, 14);
  }
  return (b) => {
    setLamp(lamp, 0);
    const doorJ = b.joints.get("door");
    return {
      open: (f) => turnJoint(doorJ, "y", -Math.max(0, Math.min(1, f)) * 1.745),
      set: (name, v) => {
        if (name === "power") setLamp(lamp, v > 0.02 ? 1 : 0);
      }
    };
  };
};
var Chain = class {
  constructor(cx, zF, zR, yC, R, pitch, width, mat) {
    this.cx = cx;
    this.zF = zF;
    this.zR = zR;
    this.yC = yC;
    this.R = R;
    this.pitch = pitch;
    const run = zF - zR;
    this.L = 2 * run + 2 * Math.PI * R;
    const n = Math.floor(this.L / pitch);
    this.pitch = this.L / n;
    const parts = [new THREE7.CylinderGeometry(11e-4, 11e-4, width, 5, 1, true).rotateZ(Math.PI / 2)];
    for (const sx of [-1, 1]) parts.push(new THREE7.BoxGeometry(16e-4, 42e-4, this.pitch * 1.15).translate(sx * (width / 2 + 8e-4), 0, -this.pitch * 0.5));
    const g = mergeGeoms(parts);
    this.mesh = new THREE7.InstancedMesh(g, mat, n);
    this.mesh.castShadow = true;
    this.mesh.receiveShadow = true;
    this.place();
  }
  cx;
  zF;
  zR;
  yC;
  R;
  pitch;
  mesh;
  L;
  off = 0;
  m = new THREE7.Matrix4();
  get tris() {
    return (this.mesh.geometry.index?.count ?? 0) / 3 * this.mesh.count;
  }
  at(u, m) {
    const { zF, zR, yC, R } = this;
    const run = zF - zR;
    let y;
    let z;
    let a;
    if (u < run) [z, y, a] = [zF - u, yC + R, 0];
    else if (u < run + Math.PI * R) {
      const f = (u - run) / R;
      [z, y, a] = [zR - R * Math.sin(f), yC + R * Math.cos(f), f];
    } else if (u < 2 * run + Math.PI * R) [z, y, a] = [zR + (u - run - Math.PI * R), yC - R, Math.PI];
    else {
      const f = (u - 2 * run - Math.PI * R) / R;
      [z, y, a] = [zF + R * Math.sin(f), yC - R * Math.cos(f), Math.PI + f];
    }
    m.makeRotationX(a).setPosition(this.cx, y, z);
  }
  place() {
    const { m } = this;
    for (let i = 0; i < this.mesh.count; i++) {
      this.at(((i * this.pitch + this.off) % this.L + this.L) % this.L, m);
      this.mesh.setMatrixAt(i, m);
    }
    this.mesh.instanceMatrix.needsUpdate = true;
    if (!this.mesh.boundingSphere) this.mesh.computeBoundingSphere();
  }
  advance(dist) {
    this.off = (this.off + dist) % this.L;
    this.place();
  }
  get travel() {
    return this.off;
  }
};
function mergeGeoms(parts) {
  const pos = [];
  const nrm = [];
  const idx = [];
  for (const g0 of parts) {
    const g = g0;
    const o = pos.length / 3;
    const pa = g.attributes.position;
    const na = g.attributes.normal;
    for (let i = 0; i < pa.count; i++) {
      pos.push(pa.getX(i), pa.getY(i), pa.getZ(i));
      nrm.push(na.getX(i), na.getY(i), na.getZ(i));
    }
    const ia = g.index;
    for (let i = 0; i < ia.count; i++) idx.push(ia.getX(i) + o);
  }
  const out = new THREE7.BufferGeometry();
  out.setAttribute("position", new THREE7.Float32BufferAttribute(pos, 3));
  out.setAttribute("normal", new THREE7.Float32BufferAttribute(nrm, 3));
  out.setIndex(idx);
  return out;
}
var conveyorToaster = (s, e) => {
  const p = palette();
  const bread = breadMats();
  const { w, d, h } = e;
  const fine1 = s.fine(1);
  const fine2 = s.fine(2);
  const glow = glowMaterial(3153946);
  const yb = 0.026;
  const zf = -0.07;
  const zb = -d + 4e-3;
  const [x0, x1] = [4e-3, w - 4e-3];
  const belt = { x0: 0.054, x1: w - 0.054, yC: 0.181, R: 0.014, zF: -0.016, zR: -0.425 };
  const yTop = belt.yC + belt.R;
  const cx = w / 2;
  for (const x of [x0 + 0.03, x1 - 0.03]) for (const z of [zf - 0.03, zb + 0.03]) s.add(p.ssBright, lathe(s, [[0, 0], [0.012, 0], [0.013, 4e-3], [9e-3, 0.01], [8e-3, yb], [0, yb]], 14), [x, 0, z]);
  slab2(s, p.ss, x0, x1, h - 12e-4, h, zb, zf, 6e-4);
  for (const x of [x0, x1 - 12e-4]) slab2(s, p.ss, x, x + 12e-4, yb, h, zb, zf, 6e-4);
  slab2(s, p.ssDull, x0 + 12e-4, x1 - 12e-4, yb, yb + 12e-4, zb, zf - 15e-4);
  slab2(s, p.ssDull, x0 + 12e-4, x1 - 12e-4, yb, h - 12e-4, zb, zb + 12e-4);
  if (fine1) {
    for (const sg of [-1, 1]) louvres2(s, [sg < 0 ? x0 : x1, h - 0.07, zb + 0.12], [0, sg * Math.PI / 2, 0], 4, 0.14, 0.018);
    louvres2(s, [cx, h - 1e-4 + 1e-4, zb + 0.1], [-Math.PI / 2, 0, 0], 5, 0.22, 0.02);
  }
  const feed = { y0: yTop - 6e-3, y1: yTop + 0.07 };
  const dis = { y0: 0.048, y1: 0.125 };
  {
    const sh = roundRect(x1 - x0, h - yb, 6e-3, cx, (h + yb) / 2);
    rectPath(sh, belt.x1 - belt.x0 + 0.02, feed.y1 - feed.y0, 6e-3, cx, (feed.y0 + feed.y1) / 2, true);
    rectPath(sh, belt.x1 - belt.x0 + 0.02, dis.y1 - dis.y0, 6e-3, cx, (dis.y0 + dis.y1) / 2, true);
    rectPath(sh, belt.x1 - belt.x0 + 4e-3, 0.016, 2e-3, cx, yb + 0.011, true);
    s.add(p.ss, plate(s, sh, 15e-4, fine1 ? 6e-4 : 0), [0, 0, zf - 15e-4]);
    s.add(p.ss, box(belt.x1 - belt.x0 + 0.04, 12e-4, 0.022), [cx, feed.y1 + 4e-3, zf + 8e-3], [-0.25, 0, 0]);
  }
  const kY = (feed.y1 + h) / 2 + 5e-3;
  const heatKnob = s.joint("heat_knob", [cx - 0.09, kY, zf]);
  dial(heatKnob, p.bakelite, p.ssBright, [0, 0, 0], 0.018);
  const speedKnob = s.joint("speed_knob", [cx + 0.03, kY, zf]);
  dial(speedKnob, p.bakelite, p.ssBright, [0, 0, 0], 0.018);
  if (fine2) for (const x of [cx - 0.09, cx + 0.03]) s.add(p.enamel, cyl(s, 0.027, 6e-4, "z", 32), [x, kY, zf + 7e-4]);
  slab2(s, p.plastic, cx + 0.1, cx + 0.125, kY - 0.016, kY + 0.016, zf, zf + 8e-3, 2e-3);
  const pilot = liveLamp(16752704);
  s.add(pilot, cyl(s, 4e-3, 4e-3, "z", 12), [cx + 0.1125, kY + 0.028, zf + 2e-3]);
  if (fine1) {
    slab2(s, p.ssHeat, belt.x0 - 8e-3, belt.x1 + 8e-3, yTop + 0.085, yTop + 0.087, belt.zR - 0.02, zf - 2e-3);
    for (const x of [belt.x0 - 9e-3, belt.x1 + 9e-3]) slab2(s, p.ssHeat, x - 1e-3, x + 1e-3, 0.13, yTop + 0.087, belt.zR - 0.02, zf - 2e-3);
    s.add(p.ssBright, box(belt.x1 - belt.x0, 1e-3, belt.zF - belt.zR - 0.08), [cx, yTop + 0.075, (belt.zR + zf) / 2 - 0.01]);
  } else slab2(s, p.charcoal, belt.x0, belt.x1, feed.y0, feed.y1, belt.zR, zf - 3e-3);
  const quartz = (y, z) => {
    const L2 = belt.x1 - belt.x0 + 0.012;
    s.add(glow, cyl(s, 22e-4, L2, "x", 8), [cx, y, z]);
    if (fine1) s.add(p.glass, cyl(s, 55e-4, L2, "x", 14), [cx, y, z]);
    if (fine1) for (const sg of [-1, 1]) s.add(p.ceramic, cyl(s, 65e-4, 8e-3, "x", 12), [cx + sg * (L2 / 2 + 2e-3), y, z]);
  };
  for (const z of [-0.12, -0.2, -0.28, -0.36]) quartz(yTop + 0.05, z);
  for (const z of [-0.16, -0.3]) quartz(belt.yC, z);
  const sprockets = [];
  for (const [i, z] of [belt.zF, belt.zR].entries()) {
    const name = i ? "sprocket_rear" : "sprocket_front";
    sprockets.push(name);
    const j = s.joint(name, [cx, belt.yC, z]);
    j.add(p.ssBright, cyl(j, 4e-3, belt.x1 - belt.x0 + 0.03, "x", 10), [0, 0, 0]);
    for (const sx of [belt.x0 + 4e-3, belt.x1 - 4e-3]) {
      j.add(p.ssDull, cyl(j, belt.R - 15e-4, 3e-3, "x", 16), [sx - cx, 0, 0]);
      if (fine2)
        for (let k = 0; k < 10; k++) {
          const a = k / 10 * Math.PI * 2;
          j.add(p.ssDull, box(3e-3, 3e-3, 4e-3), [sx - cx, Math.cos(a) * (belt.R - 5e-4), Math.sin(a) * (belt.R - 5e-4)], [a, 0, 0]);
        }
    }
  }
  {
    const t = 15e-4;
    const [py0, py1] = [belt.yC - 0.02, yTop + 0.012];
    const [pz0, pz1] = [zf - 2e-3, -8e-4];
    for (const [sg, xo] of [
      [-1, belt.x0 - 7e-3],
      [1, belt.x1 + 7e-3 + t]
    ]) {
      if (!fine1) {
        slab2(s, p.ss, xo - t, xo, py0, py1, pz0, pz1);
        continue;
      }
      const g = plate(s, roundRect(pz1 - pz0, py1 - py0, 0.011, (pz0 + pz1) / 2, (py0 + py1) / 2), t, fine2 ? 4e-4 : 0);
      g.rotateY(-Math.PI / 2);
      s.add(p.ss, g, [xo, 0, 0]);
      const xb = xo - (sg < 0 ? t : 0) + sg * 3e-3;
      s.add(p.ssBright, cyl(s, 75e-4, 6e-3, "x", 18), [xb, belt.yC, belt.zF]);
      if (fine2) {
        s.add(p.ssBright, cyl(s, 42e-4, 8e-3, "x", 6), [xb + sg * 4e-3, belt.yC, belt.zF]);
        for (const y of [py0 + 0.01, py1 - 0.01]) screw(s, p.ssBright, [xo - (sg < 0 ? t : 0), y, zf + 0.012], 22e-4, [0, sg * Math.PI / 2, 0]);
      }
    }
    slab2(s, p.ss, belt.x0 - 7e-3, belt.x1 + 7e-3, py0 + 1e-3, py0 + 2e-3, zf, -4e-3, 3e-4);
  }
  let chain = null;
  if (fine1) {
    chain = new Chain(cx, belt.zF, belt.zR, belt.yC, belt.R + 12e-4, fine2 ? 0.0127 : 0.0254, belt.x1 - belt.x0, p.chrome);
    s.extra(chain.mesh);
    s.tris += chain.tris;
  } else s.add(p.chrome, box(belt.x1 - belt.x0, 2e-3, belt.zF - belt.zR), [cx, yTop, (belt.zF + belt.zR) / 2]);
  const slice = (at, rot, done) => {
    const g = flatFood(s, breadShape(), 0.0125, fine2 ? 22e-4 : 16e-4);
    if (done) {
      const pa = g.attributes.position;
      for (let i = 0; i < pa.count; i++) pa.setY(i, pa.getY(i) + 16e-4 * ((pa.getX(i) / 0.055) ** 2 + (pa.getZ(i) / 0.06) ** 2));
    }
    s.add(done ? bread.breadToast : bread.breadRaw, g, at, rot);
  };
  const ty = yTop + 12e-4 + 625e-5;
  if (fine1) {
    slice([cx - 0.0655, ty, -0.072], [0, 0.03, 0], false);
    slice([cx + 0.0655, ty, -0.088], [0, -0.025, 0], false);
    slice([cx + 0.05, ty, -0.27], [0, 0.04, 0], true);
  }
  if (fine1) {
    const g = box(belt.x1 - belt.x0 + 0.01, 12e-4, Math.hypot(belt.zR - zf, 0.1));
    s.add(p.ss, g, [cx, (0.152 + dis.y0 + 8e-3) / 2, (belt.zR + zf) / 2], [Math.atan2(0.152 - dis.y0 - 8e-3, zf - belt.zR), 0, 0]);
  }
  {
    const tw = belt.x1 - belt.x0 + 0.012;
    const td = 0.13;
    const dep = 0.018;
    const tz = zf - 0.08 + td / 2;
    const prof = fine2 ? [
      [9e-3, -dep],
      [3e-3, -dep + 4e-3],
      [8e-4, -4e-3],
      [-16e-4, -14e-4],
      [0, 0],
      [16e-4, -9e-4],
      [22e-4, -4e-3],
      [42e-4, -dep + 42e-4],
      [0.0102, -dep + 12e-4]
    ] : [
      [8e-3, -dep],
      [0, -2e-3],
      [0, 0],
      [22e-4, -2e-3],
      [92e-4, -dep + 12e-4]
    ];
    s.at([cx, dis.y0 + dep + 2e-3, tz], [0.07, 0, 0], () => {
      if (fine1) {
        s.add(p.ss, vessel(s, tw, td, 0.01, prof));
        slice([-0.03, -dep + 12e-4 + 65e-4, -2e-3], [0, 0.04, 0], true);
      } else s.add(p.ss, box(tw, dep, td), [0, -dep / 2, 0]);
    });
  }
  const trayRest = [0, 0, 0];
  const tray = s.joint("crumb_tray", trayRest);
  {
    const tw = belt.x1 - belt.x0;
    const z0 = zb + 0.02;
    const z1 = zf - 5e-4;
    if (fine1)
      tray.add(p.ssDull, vessel(tray, tw, z1 - z0, 6e-3, [[4e-3, -0.0135], [0, -5e-4], [0, 0], [1e-3, 0], [5e-3, -0.0125]]), [cx, yb + 0.0165, (z0 + z1) / 2]);
    tray.add(p.ss, rbox(tray, tw + 0.012, 0.021, 15e-4, 6e-4), [cx, yb + 0.011, zf + 75e-5]);
    tray.add(p.ssBright, rbox(tray, 0.06, 9e-3, 7e-3, 2e-3), [cx, yb + 0.011, zf + 15e-4 + 35e-4]);
    if (fine2) tray.add(p.enamel, rbox(tray, 0.044, 3e-3, 12e-4, 5e-4), [cx, yb + 0.011, zf + 15e-4 + 72e-4]);
  }
  dataPlate(s, [x1, 0.1, zf - 0.08], [0, Math.PI / 2, 0], 0.07, 0.04);
  if (fine1) tube(s, p.rubber, [[cx + 0.1, 0.08, zb], [cx + 0.1, 0.08, -d + 5e-4], [cx + 0.1, yb + 4e-3, -d + 5e-4]], 4e-3, 0.02, 8);
  return (b) => {
    let speed = 0.5;
    setGlow(glow, 0);
    const sj = sprockets.map((n) => b.joints.get(n));
    turnJoint(b.joints.get("speed_knob"), "z", -speed * Math.PI * 1.5);
    setLamp(pilot, 0);
    const trayJ = b.joints.get("crumb_tray");
    return {
      glows: [glow],
      // The only thing on a conveyor toaster that opens is its crumb tray.
      open: (f) => slideJoint(trayJ, "z", Math.max(0, Math.min(1, f)) * 0.14, trayRest),
      set: (name, v) => {
        if (name === "heat") {
          setGlow(glow, v);
          setLamp(pilot, v > 0.05 ? 1 : 0);
          turnJoint(b.joints.get("heat_knob"), "z", -v * Math.PI * 1.5);
        } else if (name === "speed") {
          speed = Math.max(0, Math.min(1, v));
          turnJoint(b.joints.get("speed_knob"), "z", -speed * Math.PI * 1.5);
        }
      },
      tick: (_t, dt) => {
        if (!chain) return;
        chain.advance(Math.max(0, Math.min(0.1, dt)) * (4e-3 + 0.03 * speed));
        for (const j of sj) turnJoint(j, "x", chain.travel / (belt.R + 12e-4));
      }
    };
  };
};
var airFryer = (s, e) => {
  const p = palette();
  const fm = mats();
  const { w, d, h } = e;
  const fine1 = s.fine(1);
  const fine2 = s.fine(2);
  const glow = glowMaterial(2761760);
  const yb = 0.016;
  const zf = -0.06;
  const zb = -d + 4e-3;
  const cx = w / 2;
  const cav = { x0: 0.045, x1: w - 0.045, y0: 0.05, y1: 0.33, z0: -0.52, z1: zf };
  const op = { x0: 0.045, x1: w - 0.045, y0: 0.05, y1: 0.29 };
  for (const x of [0.04, w - 0.04]) for (const z of [zf - 0.04, zb + 0.05]) s.add(p.rubber, cyl(s, 0.013, yb, "y", 16, 0.011), [x, yb / 2, z]);
  slab2(s, p.ss, 0, w, h - 12e-4, h, zb, zf, 6e-4);
  for (const x of [0, w - 12e-4]) slab2(s, p.ss, x, x + 12e-4, yb, h, zb, zf, 6e-4);
  slab2(s, p.ssDull, 12e-4, w - 12e-4, yb, yb + 12e-4, zb, zf - 2e-3);
  slab2(s, p.ssDull, 12e-4, w - 12e-4, yb, h - 12e-4, zb, zb + 12e-4);
  {
    const sh = roundRect(w - 2e-3, h - yb - 2e-3, 8e-3, w / 2, (h + yb) / 2);
    rectPath(sh, op.x1 - op.x0, op.y1 - op.y0, 0.01, cx, (op.y0 + op.y1) / 2, true);
    s.add(p.ss, plate(s, sh, 2e-3, fine1 ? 8e-4 : 0), [0, 0, zf - 2e-3]);
  }
  if (fine1) {
    louvres2(s, [cx, h, zb + 0.12], [-Math.PI / 2, 0, 0], 6, 0.3, 0.02);
    for (const sg of [-1, 1]) louvres2(s, [sg < 0 ? 0 : w, 0.12, zb + 0.12], [0, sg * Math.PI / 2, 0], 4, 0.14, 0.018);
  }
  const pz = -0.036;
  const py = (op.y1 + h) / 2 + 4e-3;
  slab2(s, p.ss, 0.03, w - 0.03, op.y1 + 0.012, h - 0.012, zf, pz - 15e-4, 4e-3);
  slab2(s, p.bakelite, 0.036, w - 0.036, op.y1 + 0.018, h - 0.018, pz - 2e-3, pz, 3e-3);
  slab2(s, p.screen, cx - 0.06, cx + 0.06, py - 0.022, py + 0.022, pz - 1e-3, pz + 8e-4, 2e-3);
  s.add(fm.fryDisplay, new THREE7.PlaneGeometry(0.112, 0.04), [cx, py, pz + 14e-4]);
  for (const [i, x] of [0.075, 0.12, w - 0.12, w - 0.075].entries()) {
    s.add(i === 3 ? p.ledGreen : p.ledWhite, torus(s, 0.011, 11e-4, "z", Math.PI * 2, 32, 4), [x, py, pz + 4e-4]);
    if (fine2) s.add(i === 3 ? p.ledGreen : p.ledWhite, box(8e-3, 16e-4, 1e-3), [x, py, pz + 4e-4], [0, 0, i * 0.6]);
  }
  dataPlate(s, [w * 0.35, h * 0.5, zb], [0, Math.PI, 0], 0.08, 0.045);
  if (fine1) tube(s, p.rubber, [[w * 0.7, 0.07, zb], [w * 0.7, 0.07, -d + 5e-4], [w * 0.7, yb + 4e-3, -d + 5e-4]], 4e-3, 0.02, 8);
  if (fine1) {
    slab2(s, p.ssHeat, cav.x0 - 12e-4, cav.x0, cav.y0, cav.y1, cav.z0, cav.z1 - 2e-3);
    slab2(s, p.ssHeat, cav.x1, cav.x1 + 12e-4, cav.y0, cav.y1, cav.z0, cav.z1 - 2e-3);
    slab2(s, p.ssHeat, cav.x0, cav.x1, cav.y1, cav.y1 + 12e-4, cav.z0, cav.z1 - 2e-3);
    slab2(s, p.ssHeat, cav.x0, cav.x1, cav.y0 - 12e-4, cav.y0, cav.z0, cav.z1 - 2e-3);
    slab2(s, p.ssHeat, cav.x0, cav.x1, cav.y0, cav.y1, cav.z0 - 12e-4, cav.z0);
    for (const x of [cav.x0 + 3e-3, cav.x1 - 3e-3]) slab2(s, p.ssBright, x - 3e-3, x + 3e-3, 0.17, 0.2, cav.z0 + 0.02, cav.z1 - 0.01, fine2 ? 1e-3 : 0);
  } else slab2(s, p.charcoal, op.x0, op.x1, op.y0, op.y1, cav.z0, zf - 3e-3);
  const ez = (cav.z0 + cav.z1) / 2 - 0.02;
  if (fine1) {
    for (const R of [0.05, 0.085, 0.12]) s.add(glow, torus(s, R, 4e-3, "y", Math.PI * 1.85, 48, 6), [cx, 0.3, ez], [0, R * 9, 0]);
    s.add(glow, box(4e-3, 6e-3, 0.08), [cx + 0.07, 0.3, ez - 0.02], [0, 0.4, 0]);
    for (let i = -3; i <= 3; i++) s.add(p.ssDull, rod(16e-4, 0.3, "x", 5), [cx, 0.312, ez + i * 0.04]);
  }
  const fan = s.joint("fan", [cx, 0.322, ez]);
  if (fine1) {
    fan.add(p.ssDull, cyl(fan, 0.13, 2e-3, "y", 40), [0, 6e-3, 0]);
    for (let i = 0; i < 12; i++) fan.add(p.ssDull, fanBlade(fan, 0.05, 0.128, 0.5, 14e-4, 0.012).rotateX(Math.PI / 2), [0, 6e-3, 0], [0, i / 12 * Math.PI * 2, 0]);
    fan.add(p.ssBright, cyl(fan, 0.018, 0.012, "y", 16), [0, 0, 0]);
  }
  const rest = [0, 0, 0];
  const dr = s.joint("basket_slide", rest);
  {
    const fz0 = zf + 1e-3;
    const fz1 = -0.034;
    slab2(dr, p.ss, op.x0 - 5e-3, op.x1 + 5e-3, op.y0 - 5e-3, op.y1 + 5e-3, fz0, fz1, 6e-3);
    if (fine1) slab2(dr, p.gasket, op.x0 + 4e-3, op.x1 - 4e-3, op.y0 + 4e-3, op.y1 - 4e-3, zf - 4e-3, fz0, 2e-3);
    const hy = 0.15;
    for (const x of [cx - 0.11, cx + 0.11]) dr.add(p.ssBright, cyl(dr, 0.011, 0.024, "z", 16), [x, hy, fz1 + 0.012]);
    tube(dr, p.bakelite, [[cx - 0.11, hy, fz1 + 0.018], [cx - 0.09, hy, fz1 + 0.026], [cx + 0.09, hy, fz1 + 0.026], [cx + 0.11, hy, fz1 + 0.018]], 95e-4, 0.02, 14);
    const pw = op.x1 - op.x0 - 0.018;
    const pd = 0.42;
    const pzc = zf - 4e-3 - pd / 2;
    if (fine1) {
      dr.add(p.ssDull, vessel(dr, pw, pd, 0.02, [[6e-3, 0.058], [2e-3, 0.062], [0, 0.28], [12e-4, 0.2812], [24e-4, 0.28], [24e-4, 0.064], [7e-3, 0.0598]]), [cx, 0, pzc]);
      for (const sg of [-1, 1]) slab2(dr, p.ssBright, cx + sg * (pw / 2) - 2e-3, cx + sg * (pw / 2) + 2e-3, 0.175, 0.195, pzc - pd / 2 + 0.02, pzc + pd / 2 - 0.01, fine2 ? 8e-4 : 0);
      const bw = pw - 0.03;
      const bd = pd - 0.05;
      const by0 = 0.085;
      const by1 = 0.26;
      dr.add(fm.perf, new THREE7.PlaneGeometry(bw, bd).rotateX(-Math.PI / 2), [cx, by0, pzc]);
      for (const sg of [-1, 1]) {
        dr.add(fm.perf, new THREE7.PlaneGeometry(bd, by1 - by0).rotateY(Math.PI / 2), [cx + sg * (bw / 2), (by0 + by1) / 2, pzc]);
        dr.add(fm.perf, new THREE7.PlaneGeometry(bw, by1 - by0), [cx, (by0 + by1) / 2, pzc + sg * (bd / 2)]);
      }
      for (const y of [by0, by1])
        dr.at([cx, y, pzc], [Math.PI / 2, 0, 0], () => rectLoop(dr, p.ss, -bw / 2, bw / 2, -bd / 2, bd / 2, 0, 25e-4, 0.012, 6));
      const fr = rng2(91);
      const hy0 = by0 + 0.072;
      dr.add(fm.fries, foodTop(dr, bw - 0.01, bd - 0.01, 0.01, 0.016, 0.07, 4), [cx, hy0, pzc]);
      if (fine2) {
        const k = Math.PI * 2 / 0.07;
        const [hw, hd] = [(bw - 0.01) / 2, (bd - 0.01) / 2];
        const heapAt = (x, z) => {
          const edge = Math.min(hw - Math.abs(x), hd - Math.abs(z));
          const lump = Math.sin(x * k + 4) * Math.cos(z * k * 0.8 + 6.8) + 0.55 * Math.sin((x * 0.6 - z) * k * 1.9 + 12.4) + 0.3 * Math.cos((x + z * 0.7) * k * 3.3 + 2.8);
          return hy0 + 0.016 * (0.5 + 0.32 * lump) - 0.016 * 0.6 * Math.exp(-Math.max(0, edge) / (0.07 * 0.25));
        };
        const hc = 0.01;
        const [gx, gz] = [Math.ceil(2 * hw / hc), Math.ceil(2 * hd / hc)];
        const hm = new Float32Array((gx + 1) * (gz + 1));
        for (let j = 0; j <= gz; j++) for (let i = 0; i <= gx; i++) hm[j * (gx + 1) + i] = heapAt(-hw + i * hc, -hd + j * hc);
        const cellOf = (x, z) => {
          const i = Math.max(0, Math.min(gx, Math.round((x + hw) / hc)));
          const j = Math.max(0, Math.min(gz, Math.round((z + hd) / hc)));
          return j * (gx + 1) + i;
        };
        for (let n = 0; n < 104; n++) {
          const L2 = 0.042 + fr() * 0.05;
          const a = 72e-4 + fr() * 26e-4;
          const yaw = fr() * Math.PI;
          const [ca, sa] = [Math.cos(yaw), Math.sin(yaw)];
          const ex = Math.abs(ca) * (L2 / 2) + a;
          const ez2 = Math.abs(sa) * (L2 / 2) + a;
          const px = (fr() * 2 - 1) * Math.max(0, bw / 2 - 6e-3 - ex);
          const pz2 = (fr() * 2 - 1) * Math.max(0, bd / 2 - 6e-3 - ez2);
          const along = (t) => [px + ca * t, pz2 - sa * t];
          const ts = [-0.5, -0.25, 0, 0.25, 0.5].map((f) => f * L2);
          const hs = ts.map((t) => hm[cellOf(...along(t))]);
          let slope = Math.max(-0.35, Math.min(0.35, (hs[4] - hs[0]) / L2));
          if (fr() < 0.3) slope *= 0.3;
          let yc = -Infinity;
          for (const [q, t] of ts.entries()) yc = Math.max(yc, hs[q] - slope * t + a * 0.42);
          const tint2 = fr();
          dr.add(fm.fry[tint2 < 0.42 ? 0 : tint2 < 0.84 ? 1 : 2], fryGeom(L2, a, (fr() - 0.5) * 7e-3, (fr() - 0.5) * 0.5), [cx + px, yc, pzc + pz2], [0, yaw, Math.atan(slope)]);
          for (const t of ts) {
            const c0 = cellOf(...along(t));
            hm[c0] = Math.max(hm[c0], yc + slope * t + a * 0.6);
          }
        }
      }
    }
  }
  dr.add(p.ss, box(1e-3, 1e-3, 1e-3), [cx, 0.1, zf - 0.01]);
  return (b) => {
    let speed = 0;
    let angle = 0;
    setGlow(glow, 0);
    const drawer = b.joints.get("basket_slide");
    const fanJ = b.joints.get("fan");
    return {
      glows: [glow],
      open: (f) => slideJoint(drawer, "z", Math.max(0, Math.min(1, f)) * 0.32, rest),
      set: (name, v) => {
        if (name === "heat") setGlow(glow, v);
        else if (name === "fan") speed = Math.max(0, Math.min(1, v));
      },
      tick: (_t, dt) => {
        angle += Math.max(0, Math.min(0.1, dt)) * speed * 18;
        turnJoint(fanJ, "y", angle);
      }
    };
  };
};
var sousVide = (s, e) => {
  const p = palette();
  const fm = mats();
  const { w, d, h } = e;
  const fine1 = s.fine(1);
  const fine2 = s.fine(2);
  const tw = w - 0.024;
  const td = d - 0.022;
  const tzc = -td / 2;
  const cx = w / 2;
  const rim = 0.206;
  const yw = 0.165;
  const prof = [
    [0.032, 0],
    [0.026, 4e-3],
    [0.012, 0.188],
    [0.012, 0.192],
    [0, 0.197],
    [0, 0.203],
    [3e-3, rim],
    [0.012, rim],
    [0.015, 0.2],
    [0.029, 7e-3],
    [0.035, 3e-3]
  ];
  s.add(fm.poly, vessel(s, tw, td, 0.03, prof), [cx, 0, tzc]);
  for (const sg of [-1, 1]) {
    const hs = roundRect(0.012, 0.12, 4e-3, 0, 0);
    hs.holes.push(rectPath(new THREE7.Path(), 4e-3, 0.08, 2e-3, -sg * 1e-3, 0, true));
    const g = plate(s, hs, 5e-3);
    g.rotateX(-Math.PI / 2);
    s.add(fm.poly, g, [cx + sg * (tw / 2 + 6e-3), rim - 5e-3, tzc]);
  }
  const insetAt = (y) => 0.029 - (y - 7e-3) * (0.029 - 0.015) / (0.2 - 7e-3);
  {
    const i0 = insetAt(4e-3) + 1e-3;
    const i1 = insetAt(yw) + 1e-3;
    s.add(fm.bath, vessel(s, tw, td, 0.03, [[i0 + 6e-3, 35e-4], [i0, 6e-3], [i1, yw]], [true, false]), [cx, 0, tzc]);
    if (fine1) s.add(fm.bath, vessel(s, tw, td, 0.03, [[i1 + 12e-4, yw - 35e-4], [i1 + 6e-4, yw + 1e-3], [i1 - 4e-4, yw + 22e-4]], [false, false]), [cx, 0, tzc]);
  }
  const sw = tw - 2 * (insetAt(yw) + 1e-3);
  const sd = td - 2 * (insetAt(yw) + 1e-3);
  const nx = fine2 ? 28 : 12;
  const nz = fine2 ? 44 : 18;
  const surfG = new THREE7.PlaneGeometry(sw, sd, nx, nz).rotateX(-Math.PI / 2);
  {
    const pa = surfG.attributes.position;
    const rr = 0.03 - insetAt(yw);
    const [ccx, ccz2] = [sw / 2 - rr, sd / 2 - rr];
    for (let i = 0; i < pa.count; i++) {
      let [x, z] = [pa.getX(i), pa.getZ(i)];
      const [ax, az] = [Math.abs(x) - ccx, Math.abs(z) - ccz2];
      if (ax > 0 && az > 0) {
        const l = Math.hypot(ax, az);
        if (l > rr) [x, z] = [Math.sign(x) * (ccx + ax / l * rr), Math.sign(z) * (ccz2 + az / l * rr)];
      }
      pa.setXYZ(i, x, 0, z);
    }
  }
  const surf = new THREE7.Mesh(surfG, fm.bath);
  surf.renderOrder = 2;
  const base = Float32Array.from(surfG.attributes.position.array);
  s.extra(surf, [cx, yw, tzc]);
  s.tris += surfG.index.count / 3 | 0;
  const ccz = -td + 0.062;
  const heatLamp = liveLamp(16742954);
  {
    s.add(p.ss, cyl(s, 0.029, 0.172, "y", 28, 0.029, true), [cx, 0.03 + 0.086, ccz]);
    s.add(p.ssDull, cyl(s, 0.0275, 4e-3, "y", 24), [cx, 0.032, ccz]);
    if (fine2)
      for (let i = 0; i < 12; i++) {
        const a = i / 12 * Math.PI * 2;
        s.add(p.enamel, box(5e-3, 0.06, 12e-4), [cx + Math.cos(a) * 0.0293, 0.09, ccz + Math.sin(a) * 0.0293], [0, -a + Math.PI / 2, 0]);
      }
    s.add(p.ssBright, cyl(s, 6e-3, 0.02, "z", 12), [cx, 0.045, ccz + 0.035]);
    const ht = h - 0.014;
    s.add(p.plastic, lathe(s, [[0, 0.2], [0.033, 0.2], [0.035, 0.21], [0.035, ht - 0.014], [0.031, ht - 2e-3], [0, ht]], 32), [cx, 0, ccz]);
    s.add(p.ssBright, cyl(s, 0.0355, 0.018, "y", 32), [cx, 0.232, ccz]);
    s.add(p.charcoal, rbox(s, 0.05, 0.07, 0.018, 6e-3), [cx, 0.3, ccz + 0.03]);
    slab2(s, p.screen, cx - 0.02, cx + 0.02, 0.297, 0.325, ccz + 0.039, ccz + 0.0405, 1e-3);
    s.add(fm.sousDisplay, new THREE7.PlaneGeometry(0.036, 0.016), [cx, 0.312, ccz + 0.0412]);
    s.add(heatLamp, torus(s, 6e-3, 9e-4, "z", Math.PI * 2, 20, 4), [cx, 0.282, ccz + 0.0393]);
    const wheel = s.joint("set_wheel", [cx, ht, ccz]);
    wheel.add(p.ssBright, cyl(wheel, 0.026, 8e-3, "y", 32), [0, 4e-3, 0]);
    if (fine2) for (let i = 0; i < 30; i++) wheel.add(p.ssBright, box(2e-3, 7e-3, 2e-3), [Math.cos(i / 30 * 6.283) * 0.026, 4e-3, Math.sin(i / 30 * 6.283) * 0.026], [0, -(i / 30) * 6.283, 0]);
    const zw = -td + 0.012;
    slab2(s, p.plastic, cx - 0.022, cx + 0.022, 0.2, 0.236, ccz - 0.036, ccz - 0.028, 3e-3);
    slab2(s, p.plastic, cx - 0.022, cx + 0.022, rim + 1e-3, rim + 0.012, -d + 8e-3, ccz - 0.028, 3e-3);
    slab2(s, p.plastic, cx - 0.022, cx + 0.022, 0.14, rim + 0.012, -d + 8e-3, -d + 0.016, 3e-3);
    s.add(p.ssBright, cyl(s, 4e-3, zw - (-d + 0.016) + 2e-3, "z", 10), [cx, 0.165, (zw - 6e-3 + (-d + 0.016)) / 2]);
    s.add(p.plastic, cyl(s, 0.012, 7e-3, "z", 16), [cx, 0.165, -d + 45e-4]);
    s.add(p.rubber, cyl(s, 9e-3, 3e-3, "z", 14), [cx, 0.165, zw - 4e-3]);
    if (fine1) tube(s, p.rubber, [[cx, ht - 0.01, ccz - 0.02], [cx, ht - 4e-3, ccz - 0.045], [cx + 0.06, 0.34, -d + 6e-3], [cx + 0.09, 6e-3, -d + 6e-3]], 35e-4, 0.03, 8);
  }
  if (fine1) {
    const ls = roundRect(tw, td, 0.03, cx, tzc);
    ls.holes.push(circleHole(cx, ccz, 0.04));
    const g = plate(s, ls, 4e-3);
    g.rotateX(Math.PI / 2);
    s.add(fm.poly, g, [0, rim + 45e-4, 0]);
    s.add(fm.poly, rbox(s, 0.08, 0.012, 0.02, 4e-3), [cx, rim + 0.011, tzc + td / 2 - 0.04]);
  }
  if (fine1) {
    const steakT = 0.026;
    const steakBev = fine2 ? 45e-4 : 3e-3;
    s.at([0.058, 0.1, -0.2], [Math.PI / 2, 0, -Math.PI / 2], () => {
      s.add(fm.beef, flatFood(s, steakShape(), steakT, steakBev));
      vacBag(
        s,
        fm.bag,
        steakShape(),
        steakT,
        steakBev,
        {
          x0: -0.106,
          x1: 0.104,
          z0: -0.113,
          z1: 0.082,
          seal: { axis: "z", a: -0.104, b: -0.092 },
          bend: (z) => -0.022 * sstep(-0.066, -0.082, z)
        },
        71
      );
    });
    slab2(s, p.enamel, 4e-3, 0.022, rim - 0.035, rim + 7e-3, -0.212, -0.188, 2e-3);
    slab2(s, p.enamel, 4e-3, 0.05, rim + 1e-3, rim + 7e-3, -0.212, -0.188, 2e-3);
    slab2(s, p.enamel, 0.044, 0.05, rim - 0.03, rim + 7e-3, -0.212, -0.188, 2e-3);
    const salT = 0.024;
    const salBev = fine2 ? 6e-3 : 4e-3;
    s.at([0.18, 65e-4 + salT / 2 + 11e-4, -0.25], [0, 0.1, 0], () => {
      s.add(fm.salmon, flatFood(s, salmonShape(), salT, salBev));
      vacBag(s, fm.bag, salmonShape(), salT, salBev, { x0: -0.1, x1: 0.1, z0: -0.058, z1: 0.06, seal: { axis: "x", a: 0.08, b: 0.092 }, flat: true }, 83);
    });
  }
  return () => {
    let flow = 0.6;
    setLamp(heatLamp, 0);
    const pa = surfG.attributes.position;
    return {
      set: (name, v) => {
        if (name === "heat") setLamp(heatLamp, v > 0.05 ? 1 : 0);
        else if (name === "flow") flow = Math.max(0, Math.min(1, v));
      },
      tick: (t) => {
        const A = 22e-4 * flow;
        for (let i = 0; i < pa.count; i++) {
          const [x, z] = [base[i * 3], base[i * 3 + 2]];
          const r = Math.hypot(x - 0, z - (ccz - tzc + 0.04));
          const y = A * (Math.sin(r * 90 - t * 7) * Math.exp(-r * 6) + 0.35 * Math.sin(x * 40 + t * 2.1) * Math.cos(z * 31 - t * 1.7));
          pa.setY(i, y);
        }
        pa.needsUpdate = true;
        surfG.computeVertexNormals();
      }
    };
  };
};
function panWallIn(s, depth, y) {
  const lip = 8e-3;
  const t = 8e-4;
  const dr = depth * 0.08;
  const [i1, y1] = s.fine(2) ? [lip + dr + t + 3e-3, -depth + 4e-3 + t] : [lip + dr + t + 8e-3, -depth + t];
  const f = Math.max(0, Math.min(1, (y + 2e-3) / (y1 + 2e-3)));
  return lip + t + f * (i1 - lip - t);
}
function rrSdf(x, z, w, d, r) {
  const qx = Math.abs(x) - (w / 2 - r);
  const qz = Math.abs(z) - (d / 2 - r);
  return Math.hypot(Math.max(qx, 0), Math.max(qz, 0)) + Math.min(Math.max(qx, qz), 0) - r;
}
function lieHeight(s, w, d, r, L2) {
  const n = noiseField(L2.seed);
  const q = rng2(L2.seed * 7 + 3);
  const [px, pz] = [(q() - 0.5) * w * 0.3, (q() - 0.5) * d * 0.3];
  const [ax, az] = [w / 2 + Math.abs(px), d / 2 + Math.abs(pz)];
  const [ox, oz] = [q() * 30, q() * 30];
  const minLam = s.fine(2) ? 0.015 : s.fine(1) ? 0.04 : 1;
  const lumps = L2.lumps.filter(([, lam]) => lam >= minLam);
  return (x, z) => {
    const dIn = Math.max(0, -rrSdf(x, z, w, d, r));
    const crown = (1 - Math.min(1, ((x - px) / ax) ** 2 + ((z - pz) / az) ** 2)) ** 1.3;
    let body = L2.heap * crown;
    for (const [k, [a, lam]] of lumps.entries()) body += a * n((x + ox + k * 7.7) / lam, (z + oz + k * 3.1) / lam);
    if (L2.swirl && s.fine(2)) {
      const ang = Math.atan2(z - pz, x - px);
      body += L2.swirl * crown * (0.5 + 0.5 * Math.sin(Math.hypot(x - px, z - pz) * 157 - ang * 2));
    }
    return L2.edge + L2.climb * Math.exp(-dIn / L2.climbIn) + sstep(0, L2.rise, dIn) * body;
  };
}
function foodMesh(s, w, d, r, h, step = 1) {
  const fine2 = s.fine(2);
  const fine1 = s.fine(1);
  const sp = (fine2 ? 0.013 : fine1 ? 0.04 : 1) * step;
  const kc = fine2 ? 5 : fine1 ? 2 : 1;
  const [hx, hz] = [w / 2, d / 2];
  const dMax = Math.min(hx, hz);
  const near = fine2 ? [0, 15e-4, 4e-3] : [0];
  const last = near[near.length - 1];
  const k = Math.max(1, Math.ceil((dMax - last) / sp));
  const rings = [...near, ...Array.from({ length: k }, (_, i) => last + (i + 1) / k * (dMax - last))];
  const nx = Math.max(0, Math.round(2 * (hx - r) / sp) - 1);
  const nz = Math.max(0, Math.round(2 * (hz - r) / sp) - 1);
  const pos = [];
  const uv = [];
  const idx = [];
  let N = 0;
  for (const dl of rings) {
    const [ex, ez] = [hx - dl, hz - dl];
    const rj = Math.max(0, Math.min(ex, ez, Math.max(r - dl, Math.min(ex, ez) * 0.35 * (dl / dMax))));
    const [cx, cz] = [ex - rj, ez - rj];
    const corners = [
      [cx, cz, 0, nx],
      [-cx, cz, Math.PI / 2, nz],
      [-cx, -cz, Math.PI, nx],
      [cx, -cz, Math.PI * 1.5, nz]
    ];
    const ring = [];
    for (const [c, [ox, oz, a0, ns]] of corners.entries()) {
      for (let i = 0; i <= kc; i++) {
        const a = a0 + i / kc * (Math.PI / 2);
        ring.push([ox + rj * Math.cos(a), oz + rj * Math.sin(a)]);
      }
      const [qx, qz] = ring[ring.length - 1];
      const [nx2, nz2, na] = corners[(c + 1) % 4];
      const [tx, tz] = [nx2 + rj * Math.cos(na), nz2 + rj * Math.sin(na)];
      for (let i = 1; i <= ns; i++) ring.push([qx + (tx - qx) * i / (ns + 1), qz + (tz - qz) * i / (ns + 1)]);
    }
    N = ring.length;
    for (const [x, z] of ring) {
      pos.push(x, h(x, z), z);
      uv.push(x, z);
    }
  }
  const M = rings.length;
  const weld = /* @__PURE__ */ new Map();
  const at = (k2) => {
    if (k2 < (M - 1) * N) return k2;
    const key = Math.round(pos[k2 * 3] * 1e6) + "," + Math.round(pos[k2 * 3 + 2] * 1e6);
    const w0 = weld.get(key);
    if (w0 !== void 0) return w0;
    weld.set(key, k2);
    return k2;
  };
  for (let j = 0; j < M - 1; j++)
    for (let i = 0; i < N; i++) {
      const a = j * N + i;
      const b = j * N + (i + 1) % N;
      const c = at(a + N);
      const e = at(b + N);
      idx.push(a, c, b);
      if (c !== e) idx.push(b, c, e);
    }
  const g = new THREE7.BufferGeometry();
  g.setAttribute("position", new THREE7.Float32BufferAttribute(pos, 3));
  g.setAttribute("uv", new THREE7.Float32BufferAttribute(uv, 2));
  g.setIndex(idx);
  g.computeVertexNormals();
  return g;
}
function podGeom(L2, r, bow, n = 6, m = 8) {
  const pos = [];
  const idx = [];
  for (let i = 0; i <= m; i++) {
    const e = 2 * i / m - 1;
    const rr = r * Math.sqrt(Math.max(0, 1 - Math.abs(e) ** 5)) * (1 + 0.05 * Math.sin(e * Math.PI * 4));
    for (let j = 0; j < n; j++) {
      const a = j / n * Math.PI * 2;
      pos.push(e * L2 / 2, bow * (1 - e * e) + rr * Math.cos(a), rr * Math.sin(a) * 0.86);
    }
  }
  for (let i = 0; i < m; i++)
    for (let j = 0; j < n; j++) {
      const a = i * n + j;
      const b = i * n + (j + 1) % n;
      idx.push(a, b, a + n, b, b + n, a + n);
    }
  const g = new THREE7.BufferGeometry();
  g.setAttribute("position", new THREE7.Float32BufferAttribute(pos, 3));
  g.setIndex(idx);
  g.computeVertexNormals();
  return g;
}
function kidneyBean() {
  const g = new THREE7.SphereGeometry(1, 9, 6);
  const p = g.attributes.position;
  for (let i = 0; i < p.count; i++) {
    const [x, y, z] = [p.getX(i), p.getY(i), p.getZ(i)];
    p.setXYZ(i, x * 85e-4, y * 36e-4, z * 5e-3 * (z > 0 ? 1 - 0.4 * (1 - x * x) : 1) + 22e-4 * x * x);
  }
  g.computeVertexNormals();
  return g;
}
var steamTable = (s, e) => {
  const p = palette();
  const fm = mats();
  const food = foodMats();
  const { w, d, h } = e;
  const fine1 = s.fine(1);
  const fine2 = s.fine(2);
  const top = 0.895;
  const zf = -0.192;
  const zb = -d;
  const yb = 0.62;
  const zc = (zf + zb) / 2;
  const wells = [0, 1, 2, 3].map((i) => 0.19 + i * ((w - 0.38) / 3));
  const lamp = liveLamp(16752704);
  const legX = [0.045, w - 0.045];
  const legZ = [zf - 0.04, zb + 0.04];
  const r2 = (r) => fine2 ? r : 0;
  for (const x of legX) for (const z of legZ) leg(s, p.ss, x, z, 0, yb);
  slab2(s, p.ssDull, legX[0], legX[1], 0.2, 0.2015, legZ[1], legZ[0], r2(6e-4));
  if (fine1) for (const z of legZ) slab2(s, p.ssDull, legX[0], legX[1], 0.17, 0.2015, z - 8e-4, z + 8e-4, r2(5e-4));
  for (const x of legX) slab2(s, p.ss, x - 0.012, x + 0.012, 0.18, 0.2, legZ[1], legZ[0], fine2 ? 2e-3 : 0);
  slab2(s, p.ss, 0, w, yb, top, zf - 12e-4, zf, r2(6e-4));
  slab2(s, p.ss, 0, w, yb, top, zb, zb + 12e-4, r2(6e-4));
  for (const x of [0, w - 12e-4]) slab2(s, p.ss, x, x + 12e-4, yb, top, zb, zf, r2(6e-4));
  slab2(s, p.ssDull, 12e-4, w - 12e-4, yb, yb + 12e-4, zb + 12e-4, zf - 12e-4);
  {
    const sh = roundRect(w, zf - zb, 4e-3, w / 2, zc);
    for (const x of wells) rectPath(sh, 0.31, 0.51, 0.01, x, zc, true);
    const g = plate(s, sh, 19e-4, r2(7e-4));
    g.rotateX(Math.PI / 2);
    s.add(p.ss, g, [0, top, 0]);
    slab2(s, p.ss, 0, w, top, h - 4e-3, zb, zb + 15e-4, r2(6e-4));
    s.add(p.ss, cyl(s, 4e-3, w, "x", 12), [w / 2, h - 4e-3, zb + 3e-3]);
    if (fine1) s.add(p.ss, cyl(s, 0.012, w, "x", 20, 0.012, true), [w / 2, top - 0.012, zf + 5e-4]);
  }
  if (fine1)
    for (const x of wells) {
      s.add(p.ssDull, vessel(s, 0.31, 0.51, 0.01, [[0.03, -0.205], [0.012, -0.2], [0, -4e-3], [0, -18e-4]], [true, false]), [x, top, zc]);
      s.add(p.water, box(0.27, 2e-3, 0.47), [x, top - 0.17, zc]);
    }
  const py = top + 3e-3;
  const depth = 0.1;
  const fill = (x, z, pw, pd, m, L2) => {
    if (fine1) s.add(p.ss, gnPan(s, pw, pd, depth), [x, py, z]);
    const iw = fine1 ? panWallIn(s, depth, L2.edge + L2.climb) - 2e-4 : 4e-3;
    const [fw, fd, fr] = [pw - 2 * iw, pd - 2 * iw, Math.max(2e-3, 0.028 - iw)];
    const h2 = lieHeight(s, fw, fd, fr, L2);
    s.add(m, foodMesh(s, fw, fd, fr, h2, L2.step), [x, py, z]);
    return { x, z, h: h2, fw, fd };
  };
  const mac = fill(wells[0], zc, 0.325, 0.53, food.mac, { edge: -0.033, climb: 15e-4, climbIn: 3e-3, heap: 0.01, rise: 0.03, lumps: [[5e-3, 0.045], [2e-3, 0.022]], seed: 1 });
  const greens = fill(wells[1], zc - 0.133, 0.325, 0.265, food.greensHeap, { edge: -0.045, climb: 0, climbIn: 3e-3, heap: 0.016, rise: 0.04, lumps: [[7e-3, 0.05], [3e-3, 0.025]], seed: 2 });
  fill(wells[1], zc + 0.133, 0.325, 0.265, food.rice, { edge: -0.036, climb: 2e-3, climbIn: 4e-3, heap: 0.022, rise: 0.045, lumps: [[4e-3, 0.04], [18e-4, 0.02]], seed: 3 });
  const chili = fill(wells[2], zc, 0.325, 0.53, food.chili, { edge: -0.031, climb: 3e-3, climbIn: 25e-4, heap: 6e-3, rise: 0.02, lumps: [[35e-4, 0.05], [15e-4, 0.028]], seed: 4 });
  const thirds = [
    [food.mash, { edge: -0.032, climb: 1e-3, climbIn: 3e-3, heap: 0.016, rise: 0.035, lumps: [[4e-3, 0.04]], swirl: 8e-3, step: 0.7, seed: 5 }],
    [food.corn, { edge: -0.033, climb: 12e-4, climbIn: 3e-3, heap: 0.01, rise: 0.03, lumps: [[3e-3, 0.03], [15e-4, 0.016]], seed: 6 }],
    [fm.gravy, { edge: -0.036, climb: 2e-3, climbIn: 2e-3, heap: 0, rise: 0.01, lumps: [[4e-4, 0.06]], seed: 7 }]
  ];
  for (const [k, [m, L2]] of thirds.entries()) fill(wells[3], zc + (k - 1) * 0.177, 0.325, 0.176, m, L2);
  for (const z of [zc]) slab2(s, p.ss, wells[1] - 0.16, wells[1] + 0.16, top, top + 3e-3, z - 15e-4, z + 15e-4, r2(5e-4));
  for (const z of [zc - 0.0885, zc + 0.0885]) slab2(s, p.ss, wells[3] - 0.16, wells[3] + 0.16, top, top + 3e-3, z - 15e-4, z + 15e-4, r2(5e-4));
  if (fine2) {
    const r = rng2(5);
    const eu = new THREE7.Euler();
    const v = new THREE7.Vector3();
    const [R, tr] = [58e-4, 23e-4];
    for (let tries = 0, placed = 0; tries < 400 && placed < 70; tries++) {
      const arc3 = 2.1 + r() * 0.6;
      const t0 = (Math.PI - arc3) / 2;
      const [ex, ez] = [(r() - 0.5) * (mac.fw - 0.03), (r() - 0.5) * (mac.fd - 0.03)];
      const rot = [(r() - 0.5) * 1, r() * Math.PI * 2, (r() - 0.5) * 1];
      eu.set(rot[0], rot[1], rot[2]);
      const at = (a) => v.set(R * Math.cos(a), R * Math.sin(a), 0).applyEuler(eu);
      let cy = Infinity;
      for (const a of [t0, Math.PI - t0]) {
        at(a);
        cy = Math.min(cy, mac.h(ex + v.x, ez + v.z) - v.y - tr * 0.5);
      }
      at(Math.PI / 2);
      if (cy + v.y + tr < mac.h(ex + v.x, ez + v.z) + 3e-3) continue;
      const g = new THREE7.TorusGeometry(R, tr, 5, 8, arc3);
      g.rotateZ(t0);
      s.add(r() < 0.4 ? food.elbowBrown : food.elbow, g, [mac.x + ex, py + cy, mac.z + ez], rot);
      placed++;
    }
    for (let i = 0; i < 80; i++) {
      const [bx2, bz] = [(r() - 0.5) * (chili.fw - 0.03), (r() - 0.5) * (chili.fd - 0.03)];
      s.add(food.bean, kidneyBean(), [chili.x + bx2, py + chili.h(bx2, bz) - 12e-4 - r() * 12e-4, chili.z + bz], [(r() - 0.5) * 0.3, r() * Math.PI * 2, (r() - 0.5) * 0.3]);
    }
    {
      const [hw, hd] = [greens.fw / 2 - 6e-3, greens.fd / 2 - 6e-3];
      const hc = 0.01;
      const [gx, gz] = [Math.ceil(2 * hw / hc), Math.ceil(2 * hd / hc)];
      const hm = new Float32Array((gx + 1) * (gz + 1));
      for (let j = 0; j <= gz; j++) for (let i = 0; i <= gx; i++) hm[j * (gx + 1) + i] = greens.h(-hw + i * hc, -hd + j * hc);
      const cell = (x, z) => Math.max(0, Math.min(gz, Math.round((z + hd) / hc))) * (gx + 1) + Math.max(0, Math.min(gx, Math.round((x + hw) / hc)));
      for (let n = 0; n < 64; n++) {
        const L2 = 0.06 + r() * 0.04;
        const rad = 36e-4 + r() * 6e-4;
        const yaw = r() * Math.PI;
        const [ca, sa] = [Math.cos(yaw), Math.sin(yaw)];
        const bx2 = (r() * 2 - 1) * Math.max(0, hw - Math.abs(ca) * (L2 / 2) - rad);
        const bz = (r() * 2 - 1) * Math.max(0, hd - Math.abs(sa) * (L2 / 2) - rad);
        const along = (t) => cell(bx2 + ca * t, bz - sa * t);
        const ts = [-0.5, -0.25, 0, 0.25, 0.5].map((f) => f * L2);
        const hs = ts.map((t) => hm[along(t)]);
        const slope = Math.max(-0.3, Math.min(0.3, (hs[4] - hs[0]) / L2));
        let yc = -Infinity;
        for (const [k, t] of ts.entries()) yc = Math.max(yc, hs[k] - slope * t + rad * 0.55);
        if (yc > -0.012) continue;
        const tone = r() < 0.45 ? food.greensDark : food.greens;
        s.add(tone, podGeom(L2, rad, (r() - 0.35) * 8e-3), [greens.x + bx2, py + yc, greens.z + bz], [0, yaw, Math.atan(slope)]);
        for (const t of ts) hm[along(t)] = Math.max(hm[along(t)], yc + slope * t + rad * 0.8);
      }
    }
    const bowl = [];
    for (let i = 0; i <= 8; i++) bowl.push([Math.sin(i / 8 * Math.PI / 2) * 0.042, -Math.cos(i / 8 * Math.PI / 2) * 0.034]);
    bowl.push([0.0435, 12e-4]);
    for (let i = 8; i >= 0; i--) bowl.push([Math.sin(i / 8 * Math.PI / 2) * 0.0405, -Math.cos(i / 8 * Math.PI / 2) * 0.0325]);
    const sx = wells[0] + 0.02;
    const sz = zc + 0.1;
    const sy = py + mac.h(sx - mac.x, sz - mac.z);
    s.add(p.ssBright, lathe(s, bowl, 24), [sx, sy - 2e-3, sz], [-0.12, 0, 0], [0.75, 0.45, 1.05]);
    tube(s, p.ssBright, [[sx, sy, sz + 0.042], [sx + 6e-3, py - 5e-3, sz + 0.1], [sx + 0.012, py + 0.016, zc + 0.262], [sx + 0.013, py + 8e-3, zc + 0.3]], 42e-4, 0.02, 8);
    const lx = wells[2] - 0.06;
    const lz = zc - 0.1;
    const ly = py + chili.h(lx - chili.x, lz - chili.z) + 6e-3;
    s.add(p.ssBright, lathe(s, bowl, 24), [lx, ly, lz], [0.18, 0, -0.12]);
    tube(s, p.ssBright, [[lx + 0.042, ly + 6e-3, lz], [wells[2] + 0.12, py + 0.026, lz - 0.03], [wells[2] + 0.163, py + 0.03, lz - 0.035], [wells[2] + 0.168, py + 4e-3, lz - 0.035]], 45e-4, 8e-3, 8);
  }
  const kY = 0.73;
  const knobs = [];
  for (const [i, x] of wells.entries()) {
    const name = `knob_${i}`;
    const j = s.joint(name, [x, kY, zf]);
    dial(j, p.bakelite, p.ssBright, [0, 0, 0], 0.02);
    knobs.push(name);
    if (fine1) s.add(lamp, cyl(s, 5e-3, 5e-3, "z", 14), [x + 0.06, kY + 0.02, zf + 25e-4]);
    if (fine2) s.add(p.ssBright, torus(s, 6e-3, 12e-4, "z", Math.PI * 2, 16, 4), [x + 0.06, kY + 0.02, zf + 1e-3]);
    if (fine2) s.add(p.enamel, cyl(s, 0.029, 6e-4, "z", 32), [x, kY, zf + 7e-4]);
  }
  dataPlate(s, [w - 0.1, 0.68, zf], [0, 0, 0], 0.08, 0.045);
  {
    const [bw, bd, bt] = [w - 0.01, -4e-3 - (zf + 2e-3), 0.0127];
    let g;
    if (fine1) {
      const ch = 2e-3;
      g = new THREE7.ExtrudeGeometry(roundRect(bw - 2 * ch, bd - 2 * ch, 6e-3), { depth: bt - 2 * ch, bevelEnabled: true, bevelThickness: ch, bevelSize: ch, bevelSegments: 1, curveSegments: fine2 ? 4 : 2 });
      g.translate(0, 0, ch);
      g.rotateX(-Math.PI / 2);
    } else {
      g = box(bw, bt, bd).translate(0, bt / 2, 0);
      boxUVs(g, 1);
    }
    s.add(food.board, g, [w / 2, 0.8, (zf + 2e-3 - 4e-3) / 2]);
  }
  if (fine1) for (const x of [0.15, w / 2, w - 0.15]) {
    const tri = new THREE7.Shape([new THREE7.Vector2(0, 0), new THREE7.Vector2(0.16, 0), new THREE7.Vector2(0, -0.08)]);
    const g = plate(s, tri, 3e-3);
    g.rotateY(-Math.PI / 2);
    s.add(p.ss, g, [x - 15e-4, 0.8, zf]);
    s.add(p.ss, box(0.03, 2e-3, 0.17), [x, 0.799, zf + 0.085]);
  }
  if (fine1) {
    const my = yb - 0.03;
    const mz = zc + 0.05;
    if (fine2) for (const x of wells) tube(s, p.copper, [[x, yb, zc + 0.15], [x, my, zc + 0.15], [x, my, mz]], 8e-3, 0.02, 10, false);
    else for (const x of wells) s.add(p.copper, rod(8e-3, yb - my, "y", 5), [x, (yb + my) / 2, mz]);
    tube(s, p.copper, [[wells[0] - 0.02, my, mz], [w - 0.12, my, mz], [w - 0.12, my, zf - 0.08]], 0.011, 0.03, 12);
    s.add(p.brass, cyl(s, 0.018, 0.05, "z", 14), [w - 0.12, my, zf - 0.08]);
    s.add(fm.red, box(0.012, 6e-3, 0.09), [w - 0.12, my + 0.024, zf - 0.07], [0, 0.4, 0]);
    s.add(fm.greyBox, rbox(s, 0.12, 0.08, 0.05, 4e-3), [0.3, yb - 0.04, zb + 0.06]);
    tube(s, fm.greyBox, [[0.3, yb - 0.08, zb + 0.06], [0.3, 0.25, zb + 0.06], [0.3, 0.205, zb + 0.08]], 9e-3, 0.04, 8);
  }
  const steam = new Haze({ x0: 0.08, x1: w - 0.08, y0: top + 0, y1: top + 0.3, z0: zb + 0.12, z1: zf - 0.1 }, 18, 0.16, 61, 0.12, 16777215, 0.35);
  if (fine1) {
    s.extra(steam.group);
    s.tris += steam.tris;
  }
  return (b) => {
    setLamp(lamp, 0);
    return {
      set: (name, v) => {
        if (name === "steam") steam.set(v);
        else if (name === "heat") {
          setLamp(lamp, v > 0.05 ? 1 : 0);
          for (const k of knobs) turnJoint(b.joints.get(k), "z", -Math.max(0, Math.min(1, v)) * Math.PI * 1.6);
        }
      },
      tick: (t) => steam.tick(t)
    };
  };
};
function gauge2(s, face, at, r, needle) {
  const p = palette();
  s.at(at, [0, 0, 0], () => {
    if (s.detail === 0) s.add(p.chrome, cyl(s, r * 1.08, 0.023, "z", 12), [0, 0, 0.0115]);
    else s.add(p.chrome, lathe(s, [[0, 0], [r * 1.02, 0], [r * 1.06, 4e-3], [r * 1.06, 0.018], [r * 1.12, 0.021], [r * 1.08, 0.025], [r * 0.98, 0.023], [0, 0.023]], 40), [0, 0, 0], [Math.PI / 2, 0, 0]);
    s.add(face, new THREE7.CircleGeometry(r, s.seg(40, 12)), [0, 0, 0.0235]);
    const n = s.joint(needle, [0, 0, 0.0245]);
    n.add(p.enamel, taperBar(r * 0.9, 26e-4, 8e-4, 8e-4), [-r * 0.12, 0, 0]);
    n.add(p.enamel, cyl(n, 3e-3, 2e-3, "z", 12), [0, 0, 8e-4]);
    s.add(p.glass, cyl(s, r * 1, 15e-4, "z", 32), [0, 0, 0.0262]);
  });
}
function taperBar(len, w0, w1, t) {
  const sh = new THREE7.Shape([new THREE7.Vector2(0, -w0 / 2), new THREE7.Vector2(len, -w1 / 2), new THREE7.Vector2(len, w1 / 2), new THREE7.Vector2(0, w0 / 2)]);
  return new THREE7.ExtrudeGeometry(sh, { depth: t, bevelEnabled: false });
}
function needleAngle(f) {
  return -(Math.PI * 0.75 + Math.max(0, Math.min(1, f)) * Math.PI * 1.5);
}
var boosterHeater = (s, e) => {
  const p = palette();
  const fm = mats();
  const { w, d, h } = e;
  const fine1 = s.fine(1);
  const fine2 = s.fine(2);
  const yb = 0.1;
  const yt = 0.39;
  const zf = -0.09;
  const zb = -d + 0.01;
  const [x0, x1] = [0.025, w - 0.025];
  const pz = -0.045;
  const pr = 0.011;
  const lamp = liveLamp(16752704);
  for (const x of [x0 + 0.035, x1 - 0.035]) for (const z of [zf - 0.035, zb + 0.035]) leg(s, p.ss, x, z, 0, yb, 0.016);
  slab2(s, p.ss, x0, x1, yb, yt, zb, zf - 15e-4, 6e-3);
  slab2(s, p.ss, x0 + 0.01, x1 - 0.01, yb + 0.01, yt - 0.01, zf - 2e-3, zf, 2e-3);
  if (fine2) for (const x of [x0 + 0.02, x1 - 0.02]) for (const y of [yb + 0.02, yt - 0.02]) screw(s, p.ssBright, [x, y, zf], 25e-4);
  if (fine1) louvres2(s, [w / 2, yt, zb + 0.08], [-Math.PI / 2, 0, 0], 4, 0.18, 0.018);
  slab2(s, p.charcoal, w / 2 - 0.07, w / 2 + 0.07, yt - 0.09, yt - 0.03, zf, zf + 15e-4, 3e-3);
  slab2(s, p.plastic, w / 2 - 0.05, w / 2 - 0.025, yt - 0.075, yt - 0.045, zf + 15e-4, zf + 9e-3, 2e-3);
  s.add(lamp, cyl(s, 6e-3, 6e-3, "z", 14), [w / 2 + 5e-3, yt - 0.06, zf + 3e-3]);
  s.add(fm.red, cyl(s, 7e-3, 8e-3, "z", 14), [w / 2 + 0.04, yt - 0.06, zf + 4e-3]);
  dataPlate(s, [w / 2 - 0.06, yb + 0.09, zf + 15e-4], [0, 0, 0], 0.09, 0.055);
  const ix = x0 + 0.06;
  const iy = yb + 0.06;
  tube(s, p.copper, [[ix, 2e-3, pz], [ix, iy, pz], [ix, iy, zf - 0.02]], pr, 0.02, 14);
  if (fine1) s.add(p.brass, cyl(s, 0.018, 0.012, "z", 6), [ix, iy, zf + 6e-3]);
  s.add(p.brass, cyl(s, 0.017, 0.05, "y", 6), [ix, 0.045, pz]);
  if (fine1) s.add(p.brass, ball(s, 0.02, 16), [ix, 0.045, pz]);
  s.add(fm.red, box(0.07, 6e-3, 0.014), [ix + 0.035, 0.045, pz + 0.022], [0, 0, 0]);
  if (fine1) s.add(p.brass, cyl(s, 6e-3, 0.02, "z", 10), [ix, 0.045, pz + 0.015]);
  s.add(p.brass, cyl(s, 0.015, 0.03, "y", 6), [ix, 0.1, pz]);
  if (fine1) s.add(p.brass, cyl(s, 6e-3, 0.02, "z", 10), [ix, 0.1, pz + 0.018]);
  gauge2(s, fm.dialPress, [ix, 0.1, pz + 0.026], 0.026, "pressure_needle");
  const ox = x1 - 0.07;
  const oy = yt - 0.05;
  const ry = h - 0.05;
  const lx = x0 + 0.03;
  tube(s, p.copper, [[ox, oy, zf - 0.01], [ox, oy, pz], [ox, ry - 0.016, pz]], pr, 0.022, 14, false);
  tube(s, p.copper, [[ox - 0.02, ry, pz], [lx, ry, pz], [lx, ry, -d + 0.05]], pr, 0.03, 14, false);
  if (fine1) s.add(p.brass, cyl(s, 0.018, 0.012, "z", 6), [ox, oy, zf + 6e-3]);
  s.add(p.brass, cyl(s, 0.015, 0.032, "y", 6), [ox, oy, pz]);
  if (fine1) s.add(p.brass, cyl(s, 6e-3, 0.02, "z", 10), [ox, oy, pz + 0.018]);
  gauge2(s, fm.dialTemp, [ox, oy, pz + 0.026], 0.026, "temp_needle");
  s.add(p.brass, cyl(s, 0.0145, 0.044, "x", 16), [ox, ry, pz]);
  s.add(p.brass, cyl(s, 0.0145, 0.02, "y", 16), [ox, ry - 0.012, pz]);
  if (fine1) for (const sx of [-1, 1]) s.add(p.brass, cyl(s, 0.016, 6e-3, "x", 6), [ox + sx * 0.022, ry, pz]);
  s.add(p.brass, cyl(s, 0.017, 0.022, "z", 6), [lx, ry, -d + 0.06]);
  const vx = w - 0.042;
  tube(s, p.brass, [[ox + 0.022, ry, pz], [vx - 0.012, ry, pz]], 9e-3, 0.01, 12, false);
  s.at([vx, ry, pz], [0, 0, 0], () => {
    s.add(p.brass, cyl(s, 0.0145, 0.014, "x", 6), [-0.012, 0, 0]);
    s.add(p.brass, lathe(s, [[0.012, -0.026], [0.016, -0.02], [0.017, 6e-3], [0.013, 0.012], [0.011, 0.034], [8e-3, 0.038], [0, 0.039]], 20), [0, 0, 0]);
    s.add(p.brass, cyl(s, 0.0125, 0.012, "y", 6), [0, -0.026, 0]);
    if (fine1) s.add(p.brass, cyl(s, 22e-4, 0.012, "z", 8), [6e-3, 0.042, 0]);
    s.add(p.brass, rbox(s, 0.042, 4e-3, 9e-3, 15e-4), [-0.012, 0.043, 0], [0, 0, -0.08]);
    if (fine2) s.add(p.brass, cyl(s, 18e-4, 0.01, "y", 8), [0, 0.04, 0]);
  });
  tube(s, p.copper, [[vx, ry - 0.03, pz], [vx, 0.035, pz]], 9e-3, 0.01, 12);
  if (fine1) s.add(p.brass, cyl(s, 0.0105, 0.012, "y", 16), [vx, 0.035, pz]);
  {
    const jx = w / 2 + 0.08;
    slab2(s, fm.greyBox, jx - 0.045, jx + 0.045, yb + 0.03, yb + 0.12, zf, zf + 0.036, 3e-3);
    slab2(s, fm.greyBox, jx - 0.043, jx + 0.043, yb + 0.032, yb + 0.118, zf + 0.036, zf + 0.039, 2e-3);
    if (fine2) for (const sx of [-1, 1]) for (const sy of [-1, 1]) screw(s, p.ssBright, [jx + sx * 0.036, yb + 0.075 + sy * 0.036, zf + 0.039], 22e-4);
    s.add(p.ssBright, cyl(s, 0.012, 0.014, "y", 6), [jx, yb + 0.023, zf + 0.018]);
    if (fine1) {
      const n = fine2 ? 18 : 0;
      tube(s, fm.greyBox, [[jx, yb + 0.016, zf + 0.018], [jx, 2e-3, zf + 0.018]], 0.01, 0.02, 10);
      for (let i = 0; i < n; i++) s.add(fm.greyBox, torus(s, 0.0102, 12e-4, "y", Math.PI * 2, 14, 4), [jx, 6e-3 + i * (yb + 0.01) / n, zf + 0.018]);
    }
  }
  return (b) => {
    setLamp(lamp, 0);
    turnJoint(b.joints.get("temp_needle"), "z", needleAngle(0.68));
    turnJoint(b.joints.get("pressure_needle"), "z", needleAngle(0.35));
    return {
      set: (name, v) => {
        if (name === "temp") turnJoint(b.joints.get("temp_needle"), "z", needleAngle(v));
        else if (name === "pressure") turnJoint(b.joints.get("pressure_needle"), "z", needleAngle(v));
        else if (name === "heat") setLamp(lamp, v > 0.05 ? 1 : 0);
      }
    };
  };
};
register({
  "NSF-COMBI-6PAN": combi(6),
  "NSF-COMBI-10PAN": combi(10),
  "NSF-COMBI-20PAN-ROLLIN": combi(20),
  "NSF-HOLDING-CABINET": holdingCabinet,
  "NSF-HOLDING-CABINET-EMPTY": holdingCabinet,
  "NSF-MICROWAVE-COMM": microwave,
  "NSF-TOASTER-CONVEYOR": conveyorToaster,
  "NSF-AIRFRYER-COMM": airFryer,
  "NSF-SOUSVIDE-BATH": sousVide,
  "NSF-STEAMTABLE-HOT-60": steamTable,
  "NSF-BOOSTER-HEATER-36KW": boosterHeater
});

// frankensim:cold
import * as THREE8 from "three";
function rng3(seed) {
  let s = seed >>> 0;
  return () => {
    s = s * 1664525 + 1013904223 >>> 0;
    return s / 4294967296;
  };
}
var T = {
  tomato: 0,
  lettuce: 1,
  onion: 2,
  cheese: 3,
  pepper: 4,
  olive: 5,
  jalapeno: 6,
  redOnion: 7,
  cucumber: 8,
  ham: 9,
  chicken: 10,
  mushroom: 11,
  corn: 12,
  pickle: 13,
  banana: 14,
  spinach: 15,
  chili: 16,
  rice: 17,
  braise: 18,
  mac: 19,
  roastVeg: 20,
  mash: 21,
  sauce: 22,
  soup: 23,
  kraft: 24,
  kraftLabel: 25,
  canRed: 26,
  canGreen: 27,
  lidRed: 28,
  lidBlue: 29,
  lidGreen: 30,
  white: 31,
  crust: 32,
  cookie: 33,
  skin: 34,
  dough: 35,
  frosting: 36,
  parchment: 37,
  flourDust: 38,
  glaze: 39,
  panRolls: 40,
  panCookies: 41,
  panChicken: 42,
  panDough: 43,
  panCake: 44,
  tubWhite: 45,
  canLid: 46,
  spare: 47
};
var AT_COLS = 8;
var AT_ROWS = 6;
var TILE = 128;
function drawTile(x, t, base, pieces, seed) {
  const r = rng3(seed);
  const ox = t % AT_COLS * TILE;
  const oy = Math.floor(t / AT_COLS) * TILE;
  x.save();
  x.beginPath();
  x.rect(ox, oy, TILE, TILE);
  x.clip();
  x.fillStyle = base;
  x.fillRect(ox, oy, TILE, TILE);
  for (const p of pieces)
    for (let i = 0; i < p.n; i++) {
      const cx = ox + r() * TILE;
      const cy = oy + r() * TILE;
      const w = p.w[0] + r() * (p.w[1] - p.w[0]);
      const h = p.h[0] + r() * (p.h[1] - p.h[0]);
      x.fillStyle = p.c[Math.floor(r() * p.c.length)];
      x.save();
      x.translate(cx, cy);
      x.rotate(r() * Math.PI * 2);
      x.beginPath();
      if (p.shape === "rect" || p.shape === "strip") x.rect(-w / 2, -h / 2, w, h);
      else x.ellipse(0, 0, w / 2, h / 2, 0, 0, Math.PI * 2);
      x.shadowColor = "rgba(0,0,0,0.42)";
      x.shadowBlur = 2.5;
      x.shadowOffsetX = 0.8;
      x.shadowOffsetY = 1.3;
      x.fill();
      x.shadowColor = "rgba(0,0,0,0)";
      if (p.shape === "ring") {
        x.fillStyle = "rgba(0,0,0,0.55)";
        x.beginPath();
        x.ellipse(0, 0, w * 0.22, h * 0.22, 0, 0, Math.PI * 2);
        x.fill();
      }
      if (p.shape === "disc" || p.shape === "ring") {
        x.strokeStyle = "rgba(0,0,0,0.22)";
        x.lineWidth = 1;
        x.beginPath();
        x.ellipse(0, 0, w / 2, h / 2, 0, 0, Math.PI * 2);
        x.stroke();
      }
      x.restore();
    }
  x.restore();
}
function tileAt(t) {
  return [t % AT_COLS * TILE, Math.floor(t / AT_COLS) * TILE];
}
function blob(x, cx, cy, rx, ry, stops) {
  x.save();
  x.translate(cx, cy);
  x.scale(1, ry / rx);
  const g = x.createRadialGradient(0, 0, 0, 0, 0, rx);
  for (const [o, c] of stops) g.addColorStop(o, c);
  x.fillStyle = g;
  x.beginPath();
  x.arc(0, 0, rx, 0, Math.PI * 2);
  x.fill();
  x.restore();
}
function drawBakery(x) {
  const r = rng3(77);
  const speck2 = (ox, oy, n, cols, s0, s1, rad = TILE / 2) => {
    for (let i = 0; i < n; i++) {
      const a = r() * Math.PI * 2;
      const d = Math.sqrt(r()) * rad;
      x.fillStyle = cols[Math.floor(r() * cols.length)];
      const sz = s0 + r() * (s1 - s0);
      x.beginPath();
      x.ellipse(ox + TILE / 2 + Math.cos(a) * d, oy + TILE / 2 + Math.sin(a) * d, sz, sz * (0.5 + r() * 0.5), r() * 3, 0, Math.PI * 2);
      x.fill();
    }
  };
  const fill = (t, col) => {
    const [ox, oy] = tileAt(t);
    x.fillStyle = col;
    x.fillRect(ox, oy, TILE, TILE);
    return [ox, oy];
  };
  {
    const [ox, oy] = fill(T.crust, "#e9cf9a");
    blob(x, ox + 64, oy + 64, 64, 64, [[0, "#7c3c12"], [0.3, "#94521c"], [0.55, "#b4702c"], [0.75, "#cf9547"], [0.9, "#e0b36e"], [1, "#ebcc96"]]);
    speck2(ox, oy, 60, ["rgba(255,230,180,0.18)", "rgba(60,25,5,0.16)"], 1, 3, 40);
  }
  {
    const [ox, oy] = fill(T.cookie, "#b87a35");
    blob(x, ox + 64, oy + 64, 64, 64, [[0, "#e0b66e"], [0.55, "#d5a256"], [0.85, "#b97c36"], [1, "#8f5822"]]);
    x.strokeStyle = "rgba(120,70,25,0.45)";
    x.lineWidth = 1.2;
    for (let i = 0; i < 9; i++) {
      x.beginPath();
      let px = ox + 64 + (r() - 0.5) * 60;
      let py = oy + 64 + (r() - 0.5) * 60;
      x.moveTo(px, py);
      for (let k = 0; k < 3; k++) {
        px += (r() - 0.5) * 22;
        py += (r() - 0.5) * 22;
        x.lineTo(px, py);
      }
      x.stroke();
    }
    speck2(ox, oy, 16, ["#3a1e10", "#2a140a", "#4a2814"], 3.5, 6, 46);
  }
  {
    const [ox, oy] = fill(T.skin, "#b8732e");
    for (let i = 0; i < 70; i++) blob(x, ox + r() * TILE, oy + r() * TILE, 8 + r() * 18, 6 + r() * 14, [[0, r() < 0.5 ? "rgba(122,58,18,0.55)" : "rgba(230,170,90,0.5)"], [1, "rgba(0,0,0,0)"]]);
    speck2(ox, oy, 40, ["#2a1a0c", "#3a2412", "#1c120a"], 0.7, 1.4, 64);
  }
  {
    const [ox, oy] = fill(T.dough, "#e6d2aa");
    blob(x, ox + 64, oy + 64, 64, 64, [[0, "#efdfbf"], [0.7, "#e8d4ae"], [1, "#dcc49a"]]);
    speck2(ox, oy, 90, ["rgba(255,255,255,0.5)"], 0.6, 1.4, 60);
  }
  {
    const [ox, oy] = fill(T.frosting, "#4a2716");
    x.save();
    x.beginPath();
    x.rect(ox, oy, TILE, TILE);
    x.clip();
    for (let i = 0; i < 46; i++) {
      const cx = ox + r() * TILE;
      const cy = oy + r() * TILE;
      const rad = 8 + r() * 18;
      const a0 = r() * Math.PI * 2;
      x.lineWidth = 2 + r() * 3;
      x.strokeStyle = r() < 0.5 ? "rgba(122,70,40,0.5)" : "rgba(34,15,6,0.45)";
      x.beginPath();
      x.arc(cx, cy, rad, a0, a0 + 1.2 + r() * 2);
      x.stroke();
    }
    x.restore();
  }
  {
    const [ox, oy] = fill(T.parchment, "#ece4d0");
    x.strokeStyle = "rgba(150,130,100,0.18)";
    for (let i = 0; i < 7; i++) {
      x.beginPath();
      x.moveTo(ox + r() * TILE, oy);
      x.lineTo(ox + r() * TILE, oy + TILE);
      x.stroke();
    }
  }
  {
    const [ox, oy] = fill(T.flourDust, "#f3ead8");
    speck2(ox, oy, 160, ["rgba(255,255,255,0.7)", "rgba(220,200,160,0.3)"], 0.6, 1.6, 64);
  }
  {
    const [ox, oy] = fill(T.glaze, "#c88a3a");
    blob(x, ox + 64, oy + 64, 64, 64, [[0, "#f1d49a"], [0.7, "#d9a45a"], [1, "#b8782e"]]);
  }
  const pan = (t, piece, nu = 4, nv = 6) => {
    const [ox, oy] = fill(t, "#e8dfc9");
    x.fillStyle = "#9da3a8";
    x.fillRect(ox, oy, TILE, 3);
    x.fillRect(ox, oy + TILE - 3, TILE, 3);
    x.fillRect(ox, oy, 3, TILE);
    x.fillRect(ox + TILE - 3, oy, 3, TILE);
    for (let i = 0; i < nu; i++) for (let j = 0; j < nv; j++) piece(ox + (i + 0.5) / nu * TILE, oy + (j + 0.5) / nv * TILE, TILE / nu * 0.42, TILE / nv * 0.42);
  };
  pan(T.panRolls, (cx, cy, rx, ry) => blob(x, cx, cy, rx, ry, [[0, "#7a3f16"], [0.5, "#a8662a"], [0.85, "#d9a75e"], [1, "rgba(230,200,150,0.6)"]]));
  pan(T.panCookies, (cx, cy, rx, ry) => {
    blob(x, cx, cy, rx, ry, [[0, "#e0b66e"], [0.8, "#c58c44"], [1, "#94602a"]]);
    x.fillStyle = "#3a1e10";
    for (let k = 0; k < 3; k++) x.fillRect(cx + (r() - 0.5) * rx, cy + (r() - 0.5) * ry, 2, 2);
  });
  pan(T.panChicken, (cx, cy, rx, ry) => blob(x, cx + (r() - 0.5) * 3, cy, rx * 1.05, ry * 0.95, [[0, "#9a5220"], [0.6, "#b8732e"], [1, "#d9a060"]]), 3, 5);
  pan(T.panDough, (cx, cy, rx, ry) => blob(x, cx, cy, rx, ry, [[0, "#f7efdc"], [0.8, "#ecdcbc"], [1, "#d8c49c"]]));
  {
    const [ox, oy] = tileAt(T.panCake);
    x.drawImage(x.canvas, ...tileAt(T.frosting), TILE, TILE, ox, oy, TILE, TILE);
  }
  {
    const [ox, oy] = fill(T.tubWhite, "#eeede7");
    x.fillStyle = "rgba(0,0,0,0.06)";
    for (let i = 0; i < 8; i++) x.fillRect(ox + 10, oy + 16 + i * 12, 14, 1.5);
    x.fillStyle = "rgba(0,0,0,0.035)";
    x.fillRect(ox + 60, oy, 1, TILE);
  }
  {
    const [ox, oy] = fill(T.canLid, "#b9bcbf");
    for (let i = 0; i < 6; i++) {
      x.strokeStyle = i % 2 ? "rgba(255,255,255,0.35)" : "rgba(0,0,0,0.22)";
      x.lineWidth = 2;
      x.beginPath();
      x.arc(ox + 64, oy + 64, 60 - i * 7, 0, Math.PI * 2);
      x.stroke();
    }
  }
  fill(T.spare, "#808080");
}
var goodsCache = null;
function goodsMaterial() {
  if (goodsCache) return goodsCache;
  const c = document.createElement("canvas");
  c.width = AT_COLS * TILE;
  c.height = AT_ROWS * TILE;
  const x = c.getContext("2d");
  const dice = (c0, n = 260, s = [5, 9]) => ({ c: c0, n, w: s, h: s, shape: "rect" });
  const shred = (c0, n = 420, l = [10, 26], t = [1.5, 3]) => ({ c: c0, n, w: l, h: t, shape: "strip" });
  drawTile(x, T.tomato, "#7a130c", [dice(["#c8261a", "#b01d12", "#e0402a", "#9c160d"], 300, [6, 10]), dice(["#f3c3a0", "#e8b18a"], 40, [2, 3])], 11);
  drawTile(x, T.lettuce, "#3f6a1f", [shred(["#8fc54a", "#a9d66a", "#6ea534", "#c8e88f", "#5d8f2a"], 520, [12, 30], [2, 4])], 12);
  drawTile(x, T.onion, "#cfc8b6", [dice(["#f3efe2", "#e9e3cf", "#fbf8ef", "#ddd5bd"], 320, [5, 8])], 13);
  drawTile(x, T.cheese, "#c98a12", [shred(["#f2b630", "#f7c84a", "#e8a21c", "#fbd76a"], 520, [10, 22], [2, 3.5])], 14);
  drawTile(x, T.pepper, "#24501a", [shred(["#3f8a2a", "#2f7320", "#5aa33a", "#7cbf55"], 240, [16, 30], [4, 6])], 15);
  drawTile(x, T.olive, "#121212", [{ c: ["#1d1b1a", "#2a2624", "#151413"], n: 150, w: [9, 12], h: [9, 12], shape: "ring" }], 16);
  drawTile(x, T.jalapeno, "#2c5c1d", [{ c: ["#4e9a2e", "#3d8524", "#62ad3c"], n: 120, w: [11, 15], h: [11, 15], shape: "ring" }, dice(["#e9e2b8"], 80, [1.5, 2.5])], 17);
  drawTile(x, T.redOnion, "#6d2a4a", [shred(["#a8487a", "#c56b98", "#e8d2de", "#8c3a66"], 300, [14, 26], [2, 3.5])], 18);
  drawTile(x, T.cucumber, "#2e5a24", [{ c: ["#cfe3a8", "#bcd690", "#d8eab8"], n: 90, w: [14, 18], h: [14, 18], shape: "disc" }], 19);
  drawTile(x, T.ham, "#c2707a", [dice(["#e9a3a8", "#f0b6b8", "#d98a92", "#f7d0cf"], 260, [6, 10])], 20);
  drawTile(x, T.chicken, "#b28a5a", [dice(["#e6d2b0", "#dcc29a", "#f0e2c6", "#c9a777"], 260, [6, 11])], 21);
  drawTile(x, T.mushroom, "#6b5a46", [{ c: ["#cdbba0", "#bba684", "#e0d2bb"], n: 110, w: [12, 18], h: [8, 12], shape: "disc" }], 22);
  drawTile(x, T.corn, "#b68a10", [{ c: ["#f6cf3a", "#f2c22a", "#fadb63"], n: 380, w: [4, 6], h: [4, 6], shape: "ellipse" }], 23);
  drawTile(x, T.pickle, "#4a5a18", [{ c: ["#8ea43c", "#a1b64e", "#7a9030"], n: 100, w: [13, 17], h: [13, 17], shape: "disc" }], 24);
  drawTile(x, T.banana, "#a8901c", [{ c: ["#e8d04a", "#f1dc6a", "#d8bc32"], n: 120, w: [11, 15], h: [11, 15], shape: "ring" }], 25);
  drawTile(x, T.spinach, "#1f3d14", [{ c: ["#2f5e1e", "#3d7228", "#28521a", "#4b8233"], n: 160, w: [16, 26], h: [10, 16], shape: "ellipse" }], 26);
  drawTile(x, T.chili, "#4a160c", [dice(["#7a2a14", "#8c3418", "#5e1e0e", "#a1461f"], 300, [4, 8]), { c: ["#6a3a1c", "#3a1a0c"], n: 80, w: [5, 7], h: [3, 5], shape: "ellipse" }], 27);
  drawTile(x, T.rice, "#e7e1d2", [{ c: ["#fbf9f2", "#f1ecdf", "#ffffff", "#e2dbc8"], n: 900, w: [5, 8], h: [2, 3], shape: "ellipse" }], 28);
  drawTile(x, T.braise, "#3a1c10", [dice(["#5c2e18", "#6e3a1e", "#4a2412", "#7e4a2a"], 120, [12, 20]), { c: ["#e08a2a", "#c76f1c"], n: 30, w: [6, 9], h: [6, 9], shape: "disc" }], 29);
  drawTile(x, T.mac, "#d29a22", [{ c: ["#f2c048", "#e8ad2e", "#f7d26a"], n: 260, w: [8, 12], h: [4, 6], shape: "ellipse" }, dice(["#9c5a14"], 40, [3, 6])], 30);
  drawTile(x, T.roastVeg, "#5a3a1a", [dice(["#d9822a", "#8a3a18", "#e2b24a", "#5e7a2a", "#b0402a"], 160, [10, 16])], 31);
  drawTile(x, T.mash, "#e6dcc0", [{ c: ["#f1ead4", "#ddd1b0", "#f7f1e0"], n: 140, w: [16, 30], h: [10, 18], shape: "ellipse" }], 32);
  drawTile(x, T.sauce, "#8c1c10", [{ c: ["#a32616", "#b8341e", "#7a160c"], n: 90, w: [14, 30], h: [10, 20], shape: "ellipse" }], 33);
  drawTile(x, T.soup, "#a8661e", [{ c: ["#e08a2a", "#3f7a28", "#f2d26a", "#c24a1e"], n: 90, w: [5, 9], h: [5, 9], shape: "rect" }], 34);
  const fibre = { c: ["rgba(90,60,30,0.10)", "rgba(255,236,200,0.10)"], n: 500, w: [2, 5], h: [1, 2], shape: "ellipse" };
  drawTile(x, T.kraft, "#ad8659", [fibre], 35);
  drawTile(x, T.kraftLabel, "#ad8659", [fibre], 36);
  {
    const ox = T.kraftLabel % AT_COLS * TILE;
    const oy = Math.floor(T.kraftLabel / AT_COLS) * TILE;
    x.fillStyle = "#efeae0";
    x.fillRect(ox + 22, oy + 30, 84, 56);
    x.fillStyle = "#2a2a2a";
    for (let i = 0; i < 6; i++) x.fillRect(ox + 28, oy + 36 + i * 8, i === 0 ? 60 : 34 + i * 17 % 36, i === 0 ? 5 : 3);
    x.fillStyle = "#1a5c9c";
    x.fillRect(ox + 22, oy + 92, 84, 6);
  }
  const can = (t, col) => {
    const ox = t % AT_COLS * TILE;
    const oy = Math.floor(t / AT_COLS) * TILE;
    x.fillStyle = col;
    x.fillRect(ox, oy, TILE, TILE);
    x.fillStyle = "#f4efe2";
    x.fillRect(ox, oy + 44, TILE, 40);
    x.fillStyle = "#222";
    for (let i = 0; i < 3; i++) x.fillRect(ox + 12, oy + 52 + i * 9, 50 + i * 12, 4);
  };
  can(T.canRed, "#a51e1a");
  can(T.canGreen, "#2c6a2a");
  for (const [t, col] of [[T.lidRed, "#b8261c"], [T.lidBlue, "#1e4f9c"], [T.lidGreen, "#2c7a3a"], [T.white, "#f2f1ec"]]) {
    x.fillStyle = col;
    x.fillRect(t % AT_COLS * TILE, Math.floor(t / AT_COLS) * TILE, TILE, TILE);
  }
  drawBakery(x);
  const map = new THREE8.CanvasTexture(c);
  map.colorSpace = THREE8.SRGBColorSpace;
  map.anisotropy = 8;
  const m = new THREE8.MeshStandardMaterial({ map, bumpMap: map, bumpScale: 0.6, metalness: 0, roughness: 0.62 });
  m.userData.uv = "own";
  goodsCache = m;
  return m;
}
function tileUV(t, cols = AT_COLS, rows = AT_ROWS, px = TILE) {
  const e = 2 / (cols * px);
  const u0 = t % cols / cols + e;
  const u1 = (t % cols + 1) / cols - e;
  const v1 = 1 - Math.floor(t / cols) / rows - e * (cols / rows);
  const v0 = 1 - (Math.floor(t / cols) + 1) / rows + e * (cols / rows);
  return [u0, v0, u1, v1];
}
function intoTile(g, r, su = 1, sv = 1) {
  const uv = g.attributes.uv;
  for (let i = 0; i < uv.count; i++) {
    const u = uv.getX(i) * su % 1.0001;
    const v = uv.getY(i) * sv % 1.0001;
    uv.setXY(i, r[0] + (r[2] - r[0]) * Math.min(1, u), r[1] + (r[3] - r[1]) * Math.min(1, v));
  }
  return g;
}
var plateCache2 = null;
var P = { data: 0, panel: 1, ice: 2, chill: 3 };
var L = { cool: 0, frz: 1, probe: 2, ice: 3, cool2: 4, chill: 5, set: 6, blank: 7 };
function plateMaterials() {
  if (plateCache2) return plateCache2;
  const c = document.createElement("canvas");
  c.width = 1024;
  c.height = 256;
  const x = c.getContext("2d");
  x.fillStyle = "#c9ccd0";
  x.fillRect(0, 0, 256, 256);
  x.strokeStyle = "#222";
  x.lineWidth = 3;
  x.strokeRect(8, 8, 240, 240);
  x.fillStyle = "#1c1c1c";
  x.font = "bold 20px monospace";
  x.fillText("COMMERCIAL REFRIGERATION", 18, 38);
  x.font = "15px monospace";
  const lines = ["MODEL  CR-2D-49S", "SERIAL 26-114870", "115 V  60 Hz  1 PH", "FULL LOAD  6.8 A", "REFRIGERANT  R-290", "CHARGE  150 g", "DESIGN P  HI 2.6 MPa", "          LO 1.0 MPa", "FOR USE BY TRAINED", "PERSONNEL ONLY"];
  lines.forEach((l, i) => x.fillText(l, 20, 66 + i * 18));
  x.fillStyle = "#1a1c20";
  x.fillRect(256, 0, 256, 256);
  x.strokeStyle = "#8a9099";
  x.lineWidth = 2;
  for (let i = 0; i < 4; i++) x.strokeRect(276 + i * 58, 170, 44, 44);
  x.strokeRect(270, 24, 228, 120);
  {
    x.save();
    const kc = (i) => 298 + i * 58;
    x.fillStyle = x.strokeStyle = "#cfd4da";
    for (const [i, dir] of [[0, -1], [1, 1]]) {
      x.beginPath();
      x.moveTo(kc(i) - 10, 192 - dir * 8.5);
      x.lineTo(kc(i) + 10, 192 - dir * 8.5);
      x.lineTo(kc(i), 192 + dir * 8.5);
      x.closePath();
      x.fill();
    }
    x.font = "bold 22px sans-serif";
    x.textAlign = "center";
    x.fillText("SET", kc(2), 200, 38);
    x.lineWidth = 2.4;
    x.lineCap = "round";
    x.beginPath();
    x.arc(kc(3), 193, 7.5, -Math.PI / 2 + 0.7, -Math.PI / 2 - 0.7 + 2 * Math.PI);
    x.moveTo(kc(3), 183);
    x.lineTo(kc(3), 192);
    x.stroke();
    x.restore();
  }
  x.fillStyle = "#e7e9ec";
  x.fillRect(512, 0, 256, 256);
  x.fillStyle = "#3a3e44";
  x.font = "bold 18px sans-serif";
  x.fillText("ICE  \xB7  WASH  \xB7  OFF", 536, 120);
  x.fillRect(536, 140, 200, 3);
  x.fillStyle = "#1a1c20";
  x.fillRect(768, 0, 256, 256);
  x.fillStyle = "#cfd4da";
  x.font = "bold 17px sans-serif";
  ["SOFT CHILL", "HARD CHILL", "FREEZE", "PROBE", "HOLD"].forEach((l, i) => x.fillText(l, 790, 40 + i * 40));
  const map = new THREE8.CanvasTexture(c);
  map.colorSpace = THREE8.SRGBColorSpace;
  map.anisotropy = 8;
  const pm = new THREE8.MeshStandardMaterial({ map, metalness: 0.55, roughness: 0.4 });
  pm.userData.uv = "own";
  const d = document.createElement("canvas");
  d.width = 1024;
  d.height = 128;
  const y = d.getContext("2d");
  y.fillStyle = "#04070a";
  y.fillRect(0, 0, 1024, 128);
  const texts = [["38\xB0F", "#ff3b2e"], ["-4\xB0F", "#ff3b2e"], ["68\xB0C", "#3cff7a"], ["ICE", "#3cff7a"], ["36", "#3cff7a"], ["-18\xB0", "#5cc8ff"], ["SET 3", "#ffb347"], ["", "#000"]];
  texts.forEach(([t, col], i) => {
    y.fillStyle = col;
    y.font = "bold 74px monospace";
    y.textAlign = "center";
    y.textBaseline = "middle";
    y.fillText(t, i * 128 + 64, 66, 118);
  });
  const lm = new THREE8.CanvasTexture(d);
  lm.colorSpace = THREE8.SRGBColorSpace;
  const led = new THREE8.MeshBasicMaterial({ map: lm });
  led.userData.uv = "own";
  plateCache2 = { plate: pm, led };
  return plateCache2;
}
function decal(w, h, tile, cols) {
  const g = new THREE8.PlaneGeometry(w, h);
  const r = tileUV(tile, cols, 1, cols === 4 ? 256 : 128);
  return intoTile(g, r);
}
var boardCache = null;
function boardMaterial() {
  if (boardCache) return boardCache;
  const N = 512;
  const c = document.createElement("canvas");
  c.width = c.height = N;
  const x = c.getContext("2d");
  const r = rng3(91);
  x.fillStyle = "#d6d2c6";
  x.fillRect(0, 0, N, N);
  for (let i = 0; i < 6; i++) {
    const g = x.createRadialGradient(r() * N, r() * N, 0, r() * N, r() * N, 60 + r() * 120);
    g.addColorStop(0, "rgba(196,188,170,0.10)");
    g.addColorStop(1, "rgba(196,188,170,0)");
    x.fillStyle = g;
    x.fillRect(0, 0, N, N);
  }
  const rough = document.createElement("canvas");
  rough.width = rough.height = N;
  const y = rough.getContext("2d");
  y.fillStyle = "#8a8a8a";
  y.fillRect(0, 0, N, N);
  for (let i = 0; i < 900; i++) {
    const a = (r() < 0.6 ? 0 : Math.PI / 2) + (r() - 0.5) * 0.7;
    const len = 10 + r() * 70;
    const px = r() * N;
    const py = r() * N;
    for (const [ctx, col, lw] of [[x, `rgba(112,106,94,${0.08 + r() * 0.16})`, 0.8], [y, "rgba(235,235,235,0.5)", 1.2]]) {
      ctx.strokeStyle = col;
      ctx.lineWidth = lw;
      ctx.beginPath();
      ctx.moveTo(px, py);
      ctx.lineTo(px + Math.cos(a) * len, py + Math.sin(a) * len);
      ctx.stroke();
    }
  }
  const map = new THREE8.CanvasTexture(c);
  map.colorSpace = THREE8.SRGBColorSpace;
  const rmap = new THREE8.CanvasTexture(rough);
  for (const t of [map, rmap]) {
    t.wrapS = t.wrapT = THREE8.RepeatWrapping;
    t.repeat.set(1 / 0.3, 1 / 0.3);
    t.anisotropy = 8;
  }
  const m = new THREE8.MeshStandardMaterial({ map, roughnessMap: rmap, roughness: 0.72, metalness: 0, color: 16777215 });
  m.userData.uv = "own";
  return boardCache = m;
}
var glowCache = null;
function glowMaterial2() {
  return glowCache ??= new THREE8.MeshStandardMaterial({ color: 13954237, emissive: 6134342, emissiveIntensity: 0.3, roughness: 0.42 });
}
var pvcCache = null;
function pvcMaterial() {
  if (pvcCache) return pvcCache;
  const m = new THREE8.MeshPhysicalMaterial({ color: 12113116, metalness: 0, roughness: 0.18, transparent: true, opacity: 0.38, side: THREE8.DoubleSide, depthWrite: false, clearcoat: 0.6 });
  m.userData.uv = "own";
  pvcCache = m;
  return m;
}
var wireCache = null;
function wireMatMaterial() {
  if (wireCache) return wireCache;
  const c = document.createElement("canvas");
  c.width = c.height = 128;
  const x = c.getContext("2d");
  x.fillStyle = "#000";
  x.fillRect(0, 0, 128, 128);
  x.fillStyle = "#fff";
  for (let i = 0; i < 8; i++) x.fillRect(i * 16 + 6, 0, 4, 128);
  x.fillRect(0, 60, 128, 5);
  const a = new THREE8.CanvasTexture(c);
  a.wrapS = a.wrapT = THREE8.RepeatWrapping;
  const p = palette().chrome;
  const m = new THREE8.MeshStandardMaterial({ color: p.color, metalness: p.metalness, roughness: 0.2, alphaMap: a, alphaTest: 0.5, side: THREE8.DoubleSide });
  m.userData.uv = "own";
  wireCache = m;
  return m;
}
function frostMaterial() {
  const m = new THREE8.MeshStandardMaterial({ color: 12107202, metalness: 0.7, roughness: 0.38, side: THREE8.DoubleSide });
  m.userData.uv = "box";
  return m;
}
function setFrost(m, f) {
  const k = Math.max(0, Math.min(1, f));
  m.color.setRGB(0.72 + 0.24 * k, 0.74 + 0.23 * k, 0.76 + 0.22 * k);
  m.metalness = 0.7 * (1 - k) * (1 - k);
  m.roughness = 0.38 + 0.55 * k;
}
function finCoil(s, fin, len, hgt, dep, fpi = 6, bends = true) {
  const p = palette();
  if (s.detail === 0) {
    s.add(fin, new THREE8.BoxGeometry(len, hgt, dep), [len / 2, hgt / 2, -dep / 2]);
    return;
  }
  const pitch = 0.0254 / fpi * (s.fine(2) ? 1 : 5);
  const n = Math.max(2, Math.floor((len - 4e-3) / pitch));
  const t = s.fine(2) ? 3e-4 : 8e-4;
  {
    const pos = [];
    const idx = [];
    const quad3 = (a, b, c, d) => {
      const k = pos.length / 3;
      pos.push(...a, ...b, ...c, ...d);
      idx.push(k, k + 1, k + 2, k, k + 2, k + 3);
    };
    for (let i = 0; i <= n; i++) {
      const x = 2e-3 + i * (len - 4e-3) / n;
      const [x0, x1] = [x - t / 2, x + t / 2];
      quad3([x1, 0, 0], [x1, 0, -dep], [x1, hgt, -dep], [x1, hgt, 0]);
      quad3([x0, 0, -dep], [x0, 0, 0], [x0, hgt, 0], [x0, hgt, -dep]);
      quad3([x0, 0, 0], [x1, 0, 0], [x1, hgt, 0], [x0, hgt, 0]);
      quad3([x1, 0, -dep], [x0, 0, -dep], [x0, hgt, -dep], [x1, hgt, -dep]);
    }
    const g = new THREE8.BufferGeometry();
    g.setAttribute("position", new THREE8.Float32BufferAttribute(pos, 3));
    g.setIndex(idx);
    g.computeVertexNormals();
    s.add(fin, g);
  }
  const rows = Math.max(1, Math.floor(hgt / 0.0254));
  const ranks = Math.max(1, Math.floor(dep / 0.022));
  const tr = 48e-4;
  const tubeAt = (i, k) => [(i + 0.5 + (k % 2 ? 0.25 : -0.25)) * (hgt / rows), -(k + 0.5) * (dep / ranks)];
  for (let k = 0; k < ranks; k++) {
    if (k > 0 && k < ranks - 1) continue;
    for (let i = 0; i < rows; i++) {
      const [y, z] = tubeAt(i, k);
      s.add(p.copper, new THREE8.CylinderGeometry(tr, tr, len + 0.024, s.fine(2) ? 7 : 5, 1, true).rotateZ(Math.PI / 2), [len / 2, y, z]);
    }
  }
  for (const x of [-6e-3, len + 6e-3]) s.add(p.ssDull, bx(s, 16e-4, hgt + 3e-3, dep + 3e-3, 6e-4), [x, hgt / 2, -dep / 2]);
  if (bends && s.fine(1))
    for (const [x, side] of [[-0.012, -1], [len + 0.012, 1]])
      for (let k = 0; k < ranks; k++) {
        if (!s.fine(2) && k > 0) continue;
        for (let i = side < 0 ? 0 : 1; i + 1 < rows; i += 2) {
          const [y0, z] = tubeAt(i, k);
          const [y1] = tubeAt(i + 1, k);
          const R = (y1 - y0) / 2;
          const g = torus(s, R, tr, "z", Math.PI, 12, 6);
          g.rotateZ(-Math.PI / 2);
          s.add(p.copper, g, [x, (y0 + y1) / 2, z], [0, 0, 0], [side, 1, 1]);
        }
      }
}
function axialFan(s, blade, hub, r, blades = 4, rh = r * 0.28) {
  const nb = s.fine(2) ? r < 0.07 ? 9 : 16 : 4;
  const sweep3 = 0.55;
  const P2 = r * 0.7;
  for (let b = 0; b < blades; b++) {
    const a0 = b / blades * Math.PI * 2;
    const pts = [];
    const lead = (k) => a0 + sweep3 * k * k;
    const span = (k) => 0.9 + 0.55 * k;
    for (let i = 0; i <= nb; i++) {
      const k = i / nb;
      const rr = rh + (r - rh) * k;
      pts.push(new THREE8.Vector2(rr * Math.cos(lead(k)), rr * Math.sin(lead(k))));
    }
    for (let i = nb; i >= 0; i--) {
      const k = i / nb;
      const rr = rh + (r - rh) * k;
      const a = lead(k) - span(k) * (0.4 + 0.05 * Math.sin(k * Math.PI));
      pts.push(new THREE8.Vector2(rr * Math.cos(a), rr * Math.sin(a)));
    }
    const g = plate(s, new THREE8.Shape(pts), 14e-4);
    const pos = g.attributes.position;
    const mid = a0 - 0.35;
    for (let i = 0; i < pos.count; i++) {
      let a = Math.atan2(pos.getY(i), pos.getX(i)) - mid;
      a = Math.atan2(Math.sin(a), Math.cos(a));
      pos.setZ(i, pos.getZ(i) - a * (P2 / (Math.PI * 2)));
    }
    g.deleteAttribute("normal");
    g.computeVertexNormals();
    s.add(blade, g);
  }
  const hg = lathe(s, [
    [0, -0.01],
    [rh * 0.9, -0.01],
    [rh, -6e-3],
    [rh * 0.95, 8e-3],
    [rh * 0.5, 0.017],
    [0, 0.018]
  ], s.fine(2) ? r < 0.07 ? 18 : 28 : 10);
  hg.rotateX(Math.PI / 2);
  s.add(hub, hg);
  if (s.fine(2))
    for (let b = 0; b < blades; b++) {
      const a = b / blades * Math.PI * 2 - 0.1;
      screwLite(s, hub, [Math.cos(a) * rh * 0.8, Math.sin(a) * rh * 0.8, 6e-3], 25e-4);
    }
}
function fanGuard(s, mat, r, dish = 0.02, wr = 13e-4) {
  if (s.detail === 0) return;
  const rings = s.fine(2) ? Math.max(3, Math.round(r / 0.027)) : r > 0.12 ? 2 : 1;
  const dz = (rho) => dish * (1 - rho / r * (rho / r));
  for (let i = 1; i <= rings; i++) {
    const rho = r * i / rings;
    s.add(mat, torus(s, rho, i === rings ? wr * 1.8 : wr, "z", Math.PI * 2, s.fine(2) ? Math.max(12, Math.round(32 * rho / Math.max(r, 0.1))) : 12, 4), [0, 0, dz(rho)]);
  }
  const spokes = s.fine(2) ? r < 0.07 ? 8 : 12 : 4;
  for (let i = 0; i < spokes; i++) {
    const a = i / spokes * Math.PI * 2;
    let prev = null;
    for (let k = 0; k <= 3; k++) {
      const rho = r * (0.12 + 0.88 * (k / 3));
      const pt = [Math.cos(a) * rho, Math.sin(a) * rho, dz(rho) + wr * 1.6];
      if (prev) wire2(s, mat, prev, pt, wr * 1.1, 5);
      prev = pt;
    }
  }
  s.add(mat, cyl(s, r * 0.14, 3e-3, "z", 20), [0, 0, dish + wr]);
  for (let i = 0; i < 4; i++) {
    const a = i / 4 * Math.PI * 2 + Math.PI / 4;
    s.add(mat, new THREE8.BoxGeometry(0.016, 0.03, 15e-4), [Math.cos(a) * (r + 8e-3), Math.sin(a) * (r + 8e-3), 8e-4], [0, 0, a + Math.PI / 2]);
  }
}
function louvres3(s, mat, w, h, n, depth = 0.012, back = null) {
  const p = palette();
  if (back) s.add(back, new THREE8.PlaneGeometry(w - 4e-3, h - 4e-3), [0, 0, -depth - 4e-3]);
  const pitch = h / n;
  for (let i = 0; i < n; i++) {
    const y = -h / 2 + pitch * (i + 0.5);
    s.add(mat, bx(s, w - 6e-3, pitch * 1.15, 12e-4, 5e-4), [0, y, -depth / 2], [-0.75, 0, 0]);
  }
  for (const sx of [-1, 1]) s.add(mat, bx(s, 8e-3, h, depth + 4e-3, 1e-3), [sx * (w - 8e-3) / 2, 0, -depth / 2]);
  for (const sy of [-1, 1]) s.add(mat, bx(s, w, 8e-3, depth + 4e-3, 1e-3), [0, sy * (h - 8e-3) / 2, -depth / 2]);
  void p;
}
function compressor(s, r = 0.08, h = 0.24, n = 32) {
  const p = palette();
  s.add(p.enamel, lathe(s, [
    [0, 0.03],
    [r * 0.9, 0.03],
    [r, 0.05],
    [r, h * 0.55],
    [r * 1.02, h * 0.57],
    [r, h * 0.6],
    [r * 0.95, h * 0.8],
    [r * 0.7, h * 0.95],
    [0, h]
  ], n));
  for (let i = 0; i < 3; i++) {
    const a = i / 3 * Math.PI * 2 + 0.5;
    s.add(p.enamel, bx(s, r * 0.7, 6e-3, 0.04, 2e-3), [Math.cos(a) * r * 0.75, 0.033, Math.sin(a) * r * 0.75], [0, -a, 0]);
    s.add(p.rubber, cyl(s, 0.013, 0.022, "y", 14), [Math.cos(a) * r * 1.1, 0.02, Math.sin(a) * r * 1.1]);
    if (s.fine(2)) s.add(p.ssBright, cyl(s, 6e-3, 6e-3, "y", 8), [Math.cos(a) * r * 1.1, 0.034, Math.sin(a) * r * 1.1]);
  }
  s.add(p.plastic, bx(s, r * 0.7, r * 0.6, r * 0.35, 6e-3), [0, h * 0.5, r * 0.95]);
  if (s.fine(2)) s.add(p.plastic, cyl(s, 6e-3, 0.05, "y", 8), [r * 0.18, h * 0.5 + r * 0.45, r * 0.95]);
  pipe2(s, p.copper, [[-r * 0.6, h * 0.45, r * 0.6], [-r * 1.1, h * 0.45, r * 1], [-r * 1.1, h * 0.95, r * 1]], 79e-4, 0.02, 10);
  pipe2(s, p.copper, [[r * 0.3, h * 0.9, -r * 0.3], [r * 0.3, h * 1.12, -r * 0.3], [r * 0.9, h * 1.12, -r * 0.3]], 48e-4, 0.015, 8);
}
function dataPlate2(s, w = 0.09, h = 0.09) {
  const p = palette();
  if (!s.fine(1)) return;
  s.add(plateMaterials().plate, decal(w, h, P.data, 4), [0, 0, 11e-4]);
  s.add(p.ssDull, new THREE8.BoxGeometry(w + 4e-3, h + 4e-3, 6e-4), [0, 0, 3e-4]);
  if (s.fine(2)) for (const [sx, sy] of [[-1, -1], [1, -1], [-1, 1], [1, 1]]) screwLite(s, p.ssBright, [sx * (w - 6e-3) / 2, sy * (h - 6e-3) / 2, 12e-4], 18e-4);
}
function thermometer(s, tile, w = 0.07, h = 0.04, live = null) {
  const p = palette();
  s.add(p.plastic, bx(s, w, h, 0.012, 3e-3), [0, 0, 6e-3]);
  if (live) s.add(live, decalFull(w * 0.72, h * 0.5), [0, h * 0.1, 0.0125]);
  else if (s.fine(1)) s.add(plateMaterials().led, decal(w * 0.72, h * 0.5, tile, 8), [0, h * 0.1, 0.0125]);
  else s.add(p.screen, new THREE8.BoxGeometry(w * 0.7, h * 0.5, 1e-3), [0, h * 0.1, 0.0125]);
  if (s.fine(2)) for (const sx of [-1, 1]) s.add(p.charcoal, bx(s, 8e-3, 5e-3, 2e-3, 1e-3), [sx * 0.012, -h * 0.32, 0.0125]);
}
function bx(s, w, h, d, r = 15e-4) {
  return s.fine(2) ? rbox(s, w, h, d, r) : new THREE8.BoxGeometry(w, h, d);
}
function openBox(w, h, d, drop) {
  const g = new THREE8.BoxGeometry(w, h, d);
  const order = ["px", "nx", "py", "ny", "pz", "nz"];
  const src = g.index.array;
  const keep = [];
  order.forEach((f, i) => {
    if (drop.includes(f)) return;
    for (let k = i * 6; k < i * 6 + 6; k++) keep.push(src[k]);
  });
  g.setIndex(keep);
  g.clearGroups();
  return g;
}
function roundedPoly(pts) {
  const sh = new THREE8.Shape();
  const n = pts.length;
  const along = (i, j, d) => {
    const a = pts[i];
    const b = pts[j];
    const L2 = Math.hypot(b[0] - a[0], b[1] - a[1]) || 1;
    return [a[0] + (b[0] - a[0]) * d / L2, a[1] + (b[1] - a[1]) * d / L2];
  };
  for (let i = 0; i < n; i++) {
    const [x, y, r] = pts[i];
    const prev = (i + n - 1) % n;
    const next = (i + 1) % n;
    if (r > 0) {
      const a = along(i, prev, r);
      const b = along(i, next, r);
      if (i === 0) sh.moveTo(a[0], a[1]);
      else sh.lineTo(a[0], a[1]);
      sh.quadraticCurveTo(x, y, b[0], b[1]);
    } else if (i === 0) sh.moveTo(x, y);
    else sh.lineTo(x, y);
  }
  sh.closePath();
  return sh;
}
function bevelPlate(s, shape, t, bev, curve = 8) {
  const b = s.detail > 0 ? Math.min(bev, t / 2 - 1e-5) : 0;
  const g = new THREE8.ExtrudeGeometry(shape, {
    depth: Math.max(1e-5, t - 2 * b),
    bevelEnabled: b > 0,
    bevelThickness: b,
    bevelSize: b,
    bevelOffset: -b,
    bevelSegments: s.fine(2) ? 2 : 1,
    curveSegments: s.seg(curve, 2)
  });
  if (b > 0) g.translate(0, 0, b);
  return g;
}
function angleBar(s, legA, legB, len, t = 12e-4, R = 5e-3, gap = 6e-4) {
  const sh = new THREE8.Shape();
  const cx = -gap - t + R;
  const cy = gap + t - R;
  sh.moveTo(legA, gap);
  sh.lineTo(legA, gap + t);
  sh.lineTo(cx, gap + t);
  sh.absarc(cx, cy, R, Math.PI / 2, Math.PI, false);
  sh.lineTo(-gap - t, -legB);
  sh.lineTo(-gap, -legB);
  sh.lineTo(-gap, cy);
  sh.absarc(cx, cy, R - t, Math.PI, Math.PI / 2, true);
  sh.lineTo(legA, gap);
  return new THREE8.ExtrudeGeometry(sh, { depth: len, bevelEnabled: false, curveSegments: s.seg(6, 2) });
}
function roundPath(pts, r, k) {
  const out = [[pts[0][0], pts[0][1]]];
  for (let i = 1; i + 1 < pts.length; i++) {
    const [ax, ay] = pts[i - 1];
    const [px, py] = pts[i];
    const [bx2, by2] = pts[i + 1];
    const la = Math.hypot(px - ax, py - ay);
    const lb = Math.hypot(bx2 - px, by2 - py);
    const rr = Math.min(r, la * 0.45, lb * 0.45);
    const a = [px + (ax - px) * rr / la, py + (ay - py) * rr / la];
    const b = [px + (bx2 - px) * rr / lb, py + (by2 - py) * rr / lb];
    for (let j = 0; j <= k; j++) {
      const t = j / k;
      const u = 1 - t;
      out.push([u * u * a[0] + 2 * u * t * px + t * t * b[0], u * u * a[1] + 2 * u * t * py + t * t * b[1]]);
    }
  }
  const last = pts[pts.length - 1];
  out.push([last[0], last[1]]);
  return out;
}
function sweepPath(path, prof, z0, out) {
  const n = path.length;
  const m = prof.length;
  const pos = [];
  const unit = (x, y) => {
    const L2 = Math.hypot(x, y) || 1;
    return [x / L2, y / L2];
  };
  for (let i = 0; i < n; i++) {
    const P2 = path[i];
    const t0 = i > 0 ? unit(P2[0] - path[i - 1][0], P2[1] - path[i - 1][1]) : null;
    const t1 = i + 1 < n ? unit(path[i + 1][0] - P2[0], path[i + 1][1] - P2[1]) : null;
    const [tx, ty] = unit((t0?.[0] ?? 0) + (t1?.[0] ?? 0), (t0?.[1] ?? 0) + (t1?.[1] ?? 0));
    const nx = -ty;
    const ny = tx;
    const sg = t1 ?? t0;
    const c = Math.max(0.35, nx * -sg[1] + ny * sg[0]);
    for (const [u, v] of prof) pos.push(P2[0] + nx * u / c, P2[1] + ny * u / c, z0 + out * v);
  }
  const idx = [];
  for (let i = 0; i + 1 < n; i++)
    for (let k = 0; k < m; k++) {
      const k2 = (k + 1) % m;
      const a = i * m + k;
      const b = i * m + k2;
      const c = (i + 1) * m + k;
      const d = (i + 1) * m + k2;
      idx.push(a, c, b, b, c, d);
    }
  const V = (q) => new THREE8.Vector3(pos[q * 3], pos[q * 3 + 1], pos[q * 3 + 2]);
  const cu = prof.reduce((a, q) => a + q[0], 0) / m;
  const cv = prof.reduce((a, q) => a + q[1], 0) / m;
  void cu;
  const A = V(0);
  const C = V(m);
  const B = V(1);
  const nrm = new THREE8.Vector3().subVectors(C, A).cross(new THREE8.Vector3().subVectors(B, A));
  const mid = A.clone().add(B).multiplyScalar(0.5);
  const ctr = new THREE8.Vector3(path[0][0], path[0][1], z0 + out * cv);
  if (nrm.dot(mid.sub(ctr)) < 0)
    for (let i = 0; i < idx.length; i += 3) {
      const tmp = idx[i + 1];
      idx[i + 1] = idx[i + 2];
      idx[i + 2] = tmp;
    }
  const g = new THREE8.BufferGeometry();
  g.setAttribute("position", new THREE8.Float32BufferAttribute(pos, 3));
  g.setIndex(idx);
  g.computeVertexNormals();
  return g;
}
function screwLite(s, mat, at, r = 3e-3, rot) {
  if (!s.fine(2)) return;
  const g = new THREE8.LatheGeometry([new THREE8.Vector2(0, 0), new THREE8.Vector2(r, 0), new THREE8.Vector2(r * 0.8, r * 0.45), new THREE8.Vector2(0, r * 0.55)], 8);
  g.rotateX(Math.PI / 2);
  s.add(mat, g, at, rot);
}
function pipe2(s, mat, pts, r, bend = r * 4, radial = 12) {
  const v = pts.map((q) => new THREE8.Vector3(q[0], q[1], q[2]));
  const rad = s.seg(radial, 5);
  let from = v[0].clone();
  const straight = (a, b) => {
    const dd = b.clone().sub(a);
    const len = dd.length();
    if (len < 1e-4) return;
    const g = new THREE8.CylinderGeometry(r, r, len, rad, 1, true);
    g.applyQuaternion(new THREE8.Quaternion().setFromUnitVectors(new THREE8.Vector3(0, 1, 0), dd.normalize()));
    g.translate((a.x + b.x) / 2, (a.y + b.y) / 2, (a.z + b.z) / 2);
    s.add(mat, g);
  };
  for (let i = 1; i < v.length; i++) {
    const p1 = v[i];
    if (i === v.length - 1) {
      straight(from, p1);
      break;
    }
    const u = p1.clone().sub(v[i - 1]).normalize();
    const w = v[i + 1].clone().sub(p1).normalize();
    const phi = Math.acos(Math.max(-1, Math.min(1, u.dot(w))));
    if (phi < 1e-3) continue;
    const cut0 = Math.min(bend * Math.tan(phi / 2), p1.distanceTo(v[i - 1]) * 0.49, p1.distanceTo(v[i + 1]) * 0.49);
    const R = cut0 / Math.tan(phi / 2);
    const a = p1.clone().addScaledVector(u, -cut0);
    const b = p1.clone().addScaledVector(w, cut0);
    straight(from, a);
    const m = w.clone().addScaledVector(u, -w.dot(u)).normalize();
    const C = a.clone().addScaledVector(m, R);
    const xA = m.clone().negate();
    const zA = new THREE8.Vector3().crossVectors(xA, u);
    const g = new THREE8.TorusGeometry(R, r, rad, Math.max(3, Math.round(phi / (Math.PI / 2) * s.seg(8, 3))), phi);
    g.applyMatrix4(new THREE8.Matrix4().makeBasis(xA, u, zA).setPosition(C));
    s.add(mat, g);
    from = b;
  }
}
function wire2(s, mat, a, b, r, radial) {
  const d = new THREE8.Vector3(b[0] - a[0], b[1] - a[1], b[2] - a[2]);
  const len = d.length();
  if (len < 1e-5) return;
  const g = new THREE8.CylinderGeometry(r, r, len, radial ?? (s.fine(2) ? 6 : 4), 1, true);
  const q = new THREE8.Quaternion().setFromUnitVectors(new THREE8.Vector3(0, 1, 0), d.normalize());
  const e = new THREE8.Euler().setFromQuaternion(q, "XYZ");
  s.add(mat, g, [(a[0] + b[0]) / 2, (a[1] + b[1]) / 2, (a[2] + b[2]) / 2], [e.x, e.y, e.z]);
}
function outline(w, d, r, k) {
  const rr = Math.max(0, Math.min(r, w / 2 - 1e-5, d / 2 - 1e-5));
  const out = [];
  const corners = [
    [w / 2 - rr, -d / 2 + rr, 0],
    [-w / 2 + rr, -d / 2 + rr, -Math.PI / 2],
    [-w / 2 + rr, d / 2 - rr, -Math.PI],
    [w / 2 - rr, d / 2 - rr, Math.PI / 2]
  ];
  for (const [cx, cz, a0] of corners)
    for (let i = 0; i <= k; i++) {
      const a = a0 - i / k * (Math.PI / 2);
      out.push([cx + rr * Math.cos(a), cz + rr * Math.sin(a)]);
    }
  return out;
}
function loft(s, rings, capFirst, capLast, k) {
  const kk = k ?? s.seg(6, 2);
  const loops = rings.map((g2) => outline(g2.w, g2.d, g2.r, kk));
  const n = loops[0].length;
  const pos = [];
  const idx = [];
  loops.forEach((l, j) => l.forEach(([x, z]) => pos.push(x, rings[j].y, z)));
  for (let j = 0; j + 1 < loops.length; j++)
    for (let i = 0; i < n; i++) {
      const a = j * n + i;
      const b = j * n + (i + 1) % n;
      const c = (j + 1) * n + i;
      const d = (j + 1) * n + (i + 1) % n;
      idx.push(a, b, c, b, d, c);
    }
  const cap = (j, up) => {
    const base = pos.length / 3;
    pos.push(0, rings[j].y, 0);
    const l = loops[j];
    l.forEach(([x, z]) => pos.push(x, rings[j].y, z));
    for (let i = 0; i < n; i++) {
      const a = base + 1 + i;
      const b = base + 1 + (i + 1) % n;
      if (up > 0) idx.push(base, a, b);
      else idx.push(base, b, a);
    }
  };
  if (capFirst) cap(0, capFirst);
  if (capLast) cap(rings.length - 1, capLast);
  const g = new THREE8.BufferGeometry();
  g.setAttribute("position", new THREE8.Float32BufferAttribute(pos, 3));
  g.setIndex(idx);
  g.computeVertexNormals();
  return g;
}
function vnoise(x, z, seed) {
  const h = (i2, j2) => {
    let n = i2 * 374761393 + j2 * 668265263 + seed * 982451653 | 0;
    n = Math.imul(n ^ n >>> 13, 1274126177);
    return ((n ^ n >>> 16) >>> 0) / 2147483648 - 1;
  };
  const i = Math.floor(x);
  const j = Math.floor(z);
  const fx = x - i;
  const fz = z - j;
  const u = fx * fx * (3 - 2 * fx);
  const v = fz * fz * (3 - 2 * fz);
  const a = h(i, j) + (h(i + 1, j) - h(i, j)) * u;
  const b = h(i, j + 1) + (h(i + 1, j + 1) - h(i, j + 1)) * u;
  return a + (b - a) * v;
}
function foodRelief(tile) {
  switch (tile) {
    case T.soup:
    case T.sauce:
      return [8e-4, 0.06];
    case T.mash:
      return [55e-4, 0.055];
    case T.rice:
    case T.corn:
      return [3e-3, 0.035];
    case T.lettuce:
    case T.spinach:
    case T.redOnion:
      return [7e-3, 0.04];
    case T.cheese:
    case T.pepper:
      return [5e-3, 0.034];
    case T.roastVeg:
    case T.braise:
      return [65e-4, 0.034];
    case T.chili:
    case T.mac:
      return [4e-3, 0.03];
    case T.frosting:
      return [15e-4, 0.05];
    default:
      return [42e-4, 0.03];
  }
}
function foodSurface(s, w, d, r, heap, tile, seed) {
  const [amp, lam] = foodRelief(tile);
  const step = Math.max(0.011, Math.min(0.02, lam * 0.4));
  const nx = s.fine(2) ? Math.max(6, Math.min(44, Math.round(w / step))) : s.fine(1) ? 4 : 1;
  const nz = s.fine(2) ? Math.max(6, Math.min(56, Math.round(d / step))) : s.fine(1) ? 3 : 1;
  const g = new THREE8.PlaneGeometry(w, d, nx, nz);
  g.rotateX(-Math.PI / 2);
  const pos = g.attributes.position;
  const rnd = rng3(seed);
  const ox = rnd() * 50;
  const oz = rnd() * 50;
  const px = (rnd() - 0.5) * w * 0.3;
  const pz = (rnd() - 0.5) * d * 0.3;
  for (let i = 0; i < pos.count; i++) {
    let x = pos.getX(i);
    let z = pos.getZ(i);
    const cx = Math.max(-(w / 2 - r), Math.min(w / 2 - r, x));
    const cz = Math.max(-(d / 2 - r), Math.min(d / 2 - r, z));
    const dl = Math.hypot(x - cx, z - cz);
    if (dl > r) {
      x = cx + (x - cx) * r / dl;
      z = cz + (z - cz) * r / dl;
    }
    const edge = Math.abs(Math.abs(x) - w / 2) < 1e-4 || Math.abs(Math.abs(z) - d / 2) < 1e-4 || dl > r * 0.98;
    const inX = w / 2 - Math.abs(x);
    const inZ = d / 2 - Math.abs(z);
    const wall = Math.min(1, Math.min(inX, inZ) / 0.025);
    const qx = (x - px) / (w / 2 + Math.abs(px));
    const qz = (z - pz) / (d / 2 + Math.abs(pz));
    const crown = Math.max(0, 1 - (qx * qx + qz * qz) * 0.85);
    let y = 0;
    if (!edge && s.fine(1)) {
      const n1 = vnoise((x + ox) / lam, (z + oz) / lam, seed);
      const n2 = vnoise((x + ox) / (lam * 0.45), (z + oz) / (lam * 0.45), seed + 7);
      const lumps = s.fine(2) ? amp * (0.65 * n1 + 0.35 * n2) : 0;
      y = heap * crown * (0.85 + 0.3 * rnd()) * wall + lumps * wall + 15e-4 * (1 - wall);
    }
    pos.setXYZ(i, x, y, z);
  }
  g.computeVertexNormals();
  const reps = Math.max(1, Math.round(Math.max(w, d) / 0.16));
  const uv = g.attributes.uv;
  const [u0, v0, u1, v1] = tileUV(tile);
  for (let i = 0; i < uv.count; i++) {
    const fu = uv.getX(i) * reps * (w / Math.max(w, d)) % 2;
    const fv = uv.getY(i) * reps * (d / Math.max(w, d)) % 2;
    const mu = fu > 1 ? 2 - fu : fu;
    const mv = fv > 1 ? 2 - fv : fv;
    uv.setXY(i, u0 + (u1 - u0) * mu, v0 + (v1 - v0) * mv);
  }
  return g;
}
function hotelPan(s, w, d, h, tile, fill = 0.85, lid = false, seed = 1) {
  const p = palette();
  const t = 8e-4;
  const tap = h * 0.07;
  const r1 = Math.min(0.03, Math.min(w, d) * 0.12);
  const r0 = r1 * 0.75;
  const f = 0.011;
  if (s.detail === 0) {
    s.add(p.ss, new THREE8.BoxGeometry(w, h, d), [0, h / 2, 0]);
    return;
  }
  const far = !s.fine(2);
  const rings = far ? [
    { w: w - 2 * tap, d: d - 2 * tap, r: r0, y: 0 },
    { w: w + 2 * f, d: d + 2 * f, r: r1 + f, y: h },
    { w: w - 2 * t, d: d - 2 * t, r: r1 - t, y: h },
    { w: w - 2 * tap - 2 * t, d: d - 2 * tap - 2 * t, r: r0 - t, y: t }
  ] : [
    { w: w - 2 * tap, d: d - 2 * tap, r: r0, y: 0 },
    { w: w - 2 * tap, d: d - 2 * tap, r: r0, y: 0 },
    { w, d, r: r1, y: h - 4e-3 },
    { w: w + 2 * f, d: d + 2 * f, r: r1 + f, y: h - 1e-3 },
    { w: w + 2 * f + 2e-3, d: d + 2 * f + 2e-3, r: r1 + f, y: h - 6e-3 },
    { w: w + 2 * f - 1e-3, d: d + 2 * f - 1e-3, r: r1 + f, y: h - 68e-4 },
    { w: w + 2 * f - 2e-3, d: d + 2 * f - 2e-3, r: r1 + f, y: h + 8e-4 },
    { w: w - 2 * t, d: d - 2 * t, r: r1 - t, y: h - 3e-3 },
    { w: w - 2 * tap - 2 * t, d: d - 2 * tap - 2 * t, r: r0 - t, y: t }
  ];
  s.add(p.ss, loft(s, rings, -1, 1, s.fine(2) ? 4 : 1));
  if (lid) {
    const lw = w + 2 * f;
    const ld = d + 2 * f;
    s.add(p.ss, loft(s, far ? [
      { w: lw, d: ld, r: r1 + f, y: h + 12e-4 },
      { w: lw - 0.04, d: ld - 0.04, r: r1, y: h + 0.011 }
    ] : [
      { w: lw, d: ld, r: r1 + f, y: h + 12e-4 },
      { w: lw, d: ld, r: r1 + f, y: h + 4e-3 },
      { w: lw - 0.03, d: ld - 0.03, r: r1, y: h + 6e-3 },
      { w: lw - 0.04, d: ld - 0.04, r: r1, y: h + 0.011 }
    ], -1, 1, far ? 1 : 3));
    if (!far) s.add(p.ssBright, bar(s, [[-0.05, h + 0.011, 0], [-0.04, h + 0.03, 0], [0.04, h + 0.03, 0], [0.05, h + 0.011, 0]], 3e-3, 8e-3, 8));
  } else if (tile >= 0 && fill > 0 && s.detail > 0) {
    const fy = t + (h - 4e-3 - t) * fill;
    const k = fy / h;
    const fw = w - 2 * tap * (1 - k) - 2 * t - 15e-4;
    const fd = d - 2 * tap * (1 - k) - 2 * t - 15e-4;
    s.add(goodsMaterial(), foodSurface(s, fw, fd, Math.max(4e-3, r1 * 0.9 - t), Math.min(0.016, h * 0.18), tile, seed), [0, fy, 0]);
  }
}
function wireShelving(s, L2, D, H, o = {}) {
  const p = palette();
  const pr = 0.0127;
  const c = 0.017;
  const top = H - 0.13;
  const tiers = o.tiers ?? [0.2, 0.2 + (top - 0.2) / 3, 0.2 + (top - 0.2) * 2 / 3, top];
  const posts = [[c, -c], [L2 - c, -c], [c, -D + c], [L2 - c, -D + c]];
  const lite = o.lite ?? false;
  const grooves = (o.grooves ?? true) && s.fine(2);
  const cs = lite ? 10 : 18;
  for (const [x, z] of posts) {
    if (grooves) {
      const prof = [[0, 0.028], [pr, 0.028]];
      for (let gy = 0.05; gy < H - 0.03; gy += 0.0254) prof.push([pr, gy - 11e-4], [pr - 8e-4, gy], [pr, gy + 11e-4]);
      prof.push([pr, H - 6e-3], [0, H - 6e-3]);
      s.add(p.chrome, lathe(s, prof, 8), [x, 0, z]);
    } else if (s.detail === 0) {
      s.add(p.chrome, new THREE8.BoxGeometry(pr * 1.8, H, pr * 1.8), [x, H / 2, z]);
      continue;
    } else s.add(p.chrome, new THREE8.CylinderGeometry(pr, pr, H - 0.034, s.fine(2) ? 12 : 6, 1, true), [x, 0.028 + (H - 0.034) / 2, z]);
    if (s.fine(2) && !lite) {
      s.add(p.plastic, lathe(s, [[0, 0], [0.016, 0], [0.017, 4e-3], [0.014, 0.012], [0, 0.012]], 16), [x, 0, z]);
      s.add(p.chrome, cyl(s, 6e-3, 0.02, "y", 8), [x, 0.02, z]);
      s.add(p.plastic, lathe(s, [[0, 0], [pr + 6e-4, 0], [pr + 6e-4, 8e-3], [pr * 0.7, 0.012], [0, 0.013]], 16), [x, H - 0.013, z]);
    } else {
      s.add(p.plastic, new THREE8.CylinderGeometry(0.014, 0.016, 0.028, 6), [x, 0.014, z]);
      s.add(p.plastic, new THREE8.CylinderGeometry(pr * 0.8, pr + 6e-4, 0.012, 6), [x, H - 6e-3, z]);
    }
  }
  const wr = 22e-4;
  for (const y of tiers) {
    if (s.detail === 0) {
      s.add(p.chrome, new THREE8.BoxGeometry(L2 - 0.01, 0.01, D - 0.01), [L2 / 2, y - 5e-3, -D / 2]);
      continue;
    }
    for (const [x, z] of posts) {
      if (!s.fine(2) || lite) {
        s.add(p.chrome, new THREE8.CylinderGeometry(0.0205, 0.0186, 0.045, lite && s.fine(2) ? 10 : 6, 1, true), [x, y - 0.0235, z]);
        continue;
      }
      s.add(p.chrome, lathe(s, [[0.0142, y - 0.046], [0.0186, y - 0.046], [0.0208, y - 4e-3], [0.0198, y - 1e-3], [0.0142, y - 1e-3]], cs), [x, 0, z]);
      s.add(p.poly, lathe(s, [[0.0128, y - 0.054], [0.0139, y - 0.054], [0.0151, y - 0.045], [0.0128, y - 0.045]], cs - 4), [x, 0, z]);
      if (s.fine(2) && !lite) s.add(p.enamel, new THREE8.BoxGeometry(6e-4, 7e-3, 12e-4), [x + 0.0142, y - 0.0496, z]);
    }
    const xa = c + 0.019;
    const xb = L2 - c - 0.019;
    const za = -c - 0.019;
    const zb = -D + c + 0.019;
    for (const z of [-6e-3, -D + 6e-3]) {
      wire2(s, p.chrome, [xa, y - 28e-4, z], [xb, y - 28e-4, z], 28e-4);
      wire2(s, p.chrome, [xa, y - 0.03, z], [xb, y - 0.03, z], 24e-4);
      const n = Math.max(2, Math.round((xb - xa) / (s.fine(2) ? lite ? 0.08 : 0.05 : 0.3)));
      for (let i = 0; i < n; i++) {
        const x0 = xa + (xb - xa) * i / n;
        const x1 = xa + (xb - xa) * (i + 1) / n;
        wire2(s, p.chrome, i % 2 ? [x0, y - 0.03, z] : [x0, y - 3e-3, z], i % 2 ? [x1, y - 3e-3, z] : [x1, y - 0.03, z], 19e-4);
      }
    }
    for (const x of [6e-3, L2 - 6e-3]) {
      wire2(s, p.chrome, [x, y - 28e-4, za], [x, y - 28e-4, zb], 28e-4);
      wire2(s, p.chrome, [x, y - 0.022, za], [x, y - 0.022, zb], 22e-4);
      if (s.fine(2)) for (const f of [0.25, 0.5, 0.75]) wire2(s, p.chrome, [x, y - 0.022, za + (zb - za) * f], [x, y - 3e-3, za + (zb - za) * f], 19e-4);
    }
    if (s.fine(2)) for (const f of [0.2, 0.5, 0.8]) wire2(s, p.chrome, [8e-3, y - 68e-4, -D * f], [L2 - 8e-3, y - 68e-4, -D * f], 25e-4);
    if (s.fine(2)) {
      for (let x = 0.022; x < L2 - 0.02; x += 0.0254) wire2(s, p.chrome, [x, y - wr, -7e-3], [x, y - wr, -D + 7e-3], wr, lite ? 3 : 5);
    } else {
      const g = new THREE8.PlaneGeometry(L2 - 0.012, D - 0.012);
      g.rotateX(-Math.PI / 2);
      const uv = g.attributes.uv;
      for (let i = 0; i < uv.count; i++) uv.setXY(i, uv.getX(i) * ((L2 - 0.012) / (8 * 0.0254)), uv.getY(i) * ((D - 0.012) / 0.3));
      s.add(wireMatMaterial(), g, [L2 / 2, y - wr, -D / 2]);
    }
  }
  if (o.stock?.length && s.detail > 0) shelfStock(o.stock, L2, D, tiers, o.fill ?? 0.7, o.seed ?? 7, o.cartons ?? true);
}
function shelfStock(shops, L2, D, tiers, fill, seed, cartons) {
  const p = palette();
  const gm = goodsMaterial();
  const r = rng3(seed);
  let item = 0;
  let s = shops[0];
  const cs = s.fine(2) ? 28 : s.fine(1) ? 8 : 6;
  const wallUV = (g, t) => intoTile(g, tileUV(t));
  const caseBox = (w, h, d, at) => {
    const g = new THREE8.BoxGeometry(w, h, d);
    const uv = g.attributes.uv;
    for (let f = 0; f < 6; f++) {
      const t = tileUV(f === 4 ? T.kraftLabel : T.kraft);
      for (let i = f * 4; i < f * 4 + 4; i++) uv.setXY(i, t[0] + (t[2] - t[0]) * uv.getX(i), t[1] + (t[3] - t[1]) * uv.getY(i));
    }
    s.add(gm, g, at);
    if (s.fine(2)) s.add(gm, intoTile(new THREE8.BoxGeometry(0.05, 8e-4, d + 1e-3), tileUV(T.white)), [at[0], at[1] + h / 2 + 4e-4, at[2]]);
  };
  for (let ti = 0; ti < tiers.length; ti++) {
    const y = tiers[ti];
    const clear = ti + 1 < tiers.length ? tiers[ti + 1] - y - 0.06 : 0.36;
    let x = 0.045;
    while (x < L2 - 0.08) {
      s = shops[item++ % shops.length];
      const kind = cartons ? r() : 0.45 + r() * 0.55;
      if (r() > fill) {
        x += 0.12;
        continue;
      }
      if (kind < 0.45) {
        const w = 0.25 + r() * 0.15;
        const h = Math.min(clear, 0.18 + r() * 0.16);
        const d = Math.min(D - 0.06, 0.3 + r() * 0.15);
        if (x + w > L2 - 0.04) break;
        caseBox(w, h, d, [x + w / 2, y + h / 2 + 5e-4, -0.03 - d / 2]);
        if (r() < 0.4 && h * 2 < clear) caseBox(w * 0.96, h, d * 0.96, [x + w / 2, y + h * 1.5 + 1e-3, -0.03 - d / 2]);
        x += w + 0.02;
      } else if (kind < 0.7) {
        const rr = 0.09 + r() * 0.03;
        const h = Math.min(clear, 0.16 + r() * 0.1);
        if (x + 2 * rr > L2 - 0.04) break;
        const lid = [T.lidRed, T.lidBlue, T.lidGreen][Math.floor(r() * 3)];
        for (const z of [-0.03 - rr, -0.03 - 3 * rr - 0.01]) {
          if (-z + rr > D - 0.02) continue;
          if (!s.fine(2)) {
            s.add(p.hdpe, new THREE8.CylinderGeometry(rr, rr * 0.92, h, cs, 1, true), [x + rr, y + h / 2 + 5e-4, z]);
            s.add(gm, intoTile(new THREE8.CylinderGeometry(rr + 4e-3, rr + 4e-3, 0.012, cs), tileUV(lid)), [x + rr, y + h + 6e-3, z]);
            continue;
          }
          const b0 = rr * 0.9;
          s.add(p.hdpe, lathe(s, [[0, 5e-4], [b0 - 6e-3, 5e-4], [b0, 4e-3], [b0 + 12e-4, 0.016], [b0 + 28e-4, 0.019], [b0 + 3e-3, 0.024], [rr - 2e-3, h - 0.016], [rr + 2e-3, h - 0.012], [rr + 3e-3, h - 8e-3]], cs), [x + rr, y, z]);
          s.add(gm, wallUV(lathe(s, [[rr + 45e-4, h - 0.0115], [rr + 5e-3, h - 4e-3], [rr + 4e-3, h + 2e-3], [rr - 4e-3, h + 28e-4], [rr - 8e-3, h + 12e-4], [rr - 0.014, h + 12e-4], [rr - 0.018, h + 3e-3], [0, h + 3e-3]], cs), lid), [x + rr, y, z]);
        }
        x += 2 * rr + 0.02;
      } else if (kind < 0.88) {
        const rr = 0.078;
        const h = 0.178;
        if (h > clear || x + 2 * rr > L2 - 0.04) {
          x += 0.1;
          continue;
        }
        const label = r() < 0.5 ? T.canRed : T.canGreen;
        for (let k = 0; k < 2; k++) {
          const z = -0.03 - rr - k * (2 * rr + 6e-3);
          if (-z + rr > D - 0.02) continue;
          if (!s.fine(2)) {
            s.add(gm, intoTile(new THREE8.CylinderGeometry(rr, rr, h, cs, 1, true), tileUV(label)), [x + rr, y + h / 2, z]);
            s.add(p.alu, new THREE8.CircleGeometry(rr, cs).rotateX(-Math.PI / 2), [x + rr, y + h, z]);
            continue;
          }
          s.add(gm, intoTile(new THREE8.CylinderGeometry(rr, rr, h - 0.03, cs, 1, true), tileUV(label)), [x + rr, y + h / 2, z]);
          const seam = [[rr - 35e-4, 5e-4], [rr + 12e-4, 5e-4], [rr + 16e-4, 2e-3], [rr + 16e-4, 45e-4], [rr + 6e-4, 6e-3], [rr, 85e-4], [rr - 3e-4, 0.011], [rr, 0.0135], [rr - 3e-4, 0.015]];
          s.add(p.alu, lathe(s, seam, cs), [x + rr, y, z]);
          s.add(p.alu, lathe(s, seam.map(([a, b]) => [a, h - b]).reverse(), cs), [x + rr, y, z]);
          s.add(p.alu, lathe(s, [[rr - 35e-4, h - 5e-4], [rr - 55e-4, h - 3e-3], [0, h - 26e-4]], cs), [x + rr, y, z]);
        }
        x += 2 * rr + 0.012;
      } else {
        const pw = 0.325;
        if (x + pw > L2 - 0.04 || clear < 0.12 || D < 0.58) {
          x += 0.1;
          continue;
        }
        s.at([x + pw / 2, y + 5e-4, -0.03 - 0.265], [0, Math.PI / 2, 0], () => hotelPan(s, 0.53, 0.325, 0.1, T.chili, 0.8, true, seed + ti));
        x += pw + 0.04;
      }
    }
  }
}
function swivelCaster(s, yPlate, r = 0.0635, brake = false, trail = 0.036) {
  const p = palette();
  const ww = 0.032;
  if (s.detail === 0) {
    s.add(p.ssDull, new THREE8.BoxGeometry(0.05, yPlate - r, 0.04), [0, (yPlate + r) / 2, -trail / 2]);
    s.add(p.rubber, new THREE8.CylinderGeometry(r, r, ww, 6).rotateZ(Math.PI / 2), [0, r, -trail]);
    return;
  }
  if (!s.fine(2)) {
    const ybr = yPlate - 0.02;
    s.add(p.ssDull, new THREE8.BoxGeometry(0.1, 6e-3, 0.085), [0, yPlate - 3e-3, 0]);
    s.add(p.ssDull, new THREE8.BoxGeometry(ww + 0.02, 0.014, 0.07), [0, ybr + 4e-3, -trail * 0.35]);
    for (const sx of [-1, 1]) s.add(p.ssDull, new THREE8.BoxGeometry(4e-3, ybr - r, 0.03), [sx * (ww / 2 + 6e-3), (ybr + r) / 2, -trail]);
    s.add(p.rubber, new THREE8.CylinderGeometry(r, r, ww, 10).rotateZ(Math.PI / 2), [0, r, -trail]);
    return;
  }
  s.add(p.ssDull, bx(s, 0.1, 6e-3, 0.085, 2e-3), [0, yPlate - 3e-3, 0]);
  if (s.fine(2))
    for (const [sx, sz] of [[-1, -1], [1, -1], [-1, 1], [1, 1]]) {
      s.add(p.ssBright, cyl(s, 55e-4, 4e-3, "y", 6), [sx * 0.038, yPlate - 8e-3, sz * 0.03]);
    }
  s.add(p.ssDull, lathe(s, [[0, -8e-3], [0.037, -8e-3], [0.04, -4e-3], [0.036, 0], [0, 0]], s.fine(2) ? 16 : 8), [0, yPlate - 6e-3, 0]);
  s.add(p.ssBright, cyl(s, 9e-3, 0.01, "y", 6), [0, yPlate - 0.017, 0]);
  const ya = r;
  const yb = yPlate - 0.02;
  s.add(p.ssDull, new THREE8.BoxGeometry(ww + 0.02, 5e-3, 0.07), [0, yb, -trail * 0.35]);
  const leg2 = roundedPoly([
    [0.022, yb + 25e-4, 3e-3],
    [-0.046, yb + 25e-4, 3e-3],
    [-trail - 0.016, ya + 6e-3, 0.014],
    [-trail - 4e-3, ya - 0.016, 0.012],
    [-trail + 0.016, ya - 2e-3, 0.012],
    [0.012, yb - 0.026, 0.012]
  ]);
  const lg = new THREE8.ExtrudeGeometry(leg2, { depth: 4e-3, bevelEnabled: false, curveSegments: 4 });
  lg.rotateY(-Math.PI / 2);
  for (const sx of [-1, 1]) s.add(p.ssDull, lg.clone(), [sx * (ww / 2 + 6e-3) + 2e-3, 0, 0]);
  lg.dispose();
  const tread = lathe(s, [
    [r * 0.62, -ww / 2],
    [r * 0.93, -ww / 2],
    [r, -ww * 0.3],
    [r, ww * 0.3],
    [r * 0.93, ww / 2],
    [r * 0.62, ww / 2]
  ], s.fine(2) ? 24 : 10);
  tread.rotateZ(Math.PI / 2);
  s.add(p.rubber, tread, [0, ya, -trail]);
  s.add(p.poly, cyl(s, r * 0.64, ww * 0.9, "x", s.fine(2) ? 20 : 8), [0, ya, -trail]);
  s.add(p.ssBright, cyl(s, 5e-3, ww + 0.022, "x", 8), [0, ya, -trail]);
  if (s.fine(2)) for (const sx of [-1, 1]) s.add(p.ssBright, cyl(s, 8e-3, 5e-3, "x", 6), [sx * (ww / 2 + 0.011), ya, -trail]);
  if (brake && s.fine(1)) {
    s.add(p.plastic, bx(s, 0.03, 6e-3, 0.04, 2e-3), [0, ya + r * 0.55, -trail - r * 0.95], [0.5, 0, 0]);
    s.add(p.ssDull, bx(s, ww + 4e-3, 4e-3, 0.03, 15e-4), [0, ya + r + 4e-3, -trail - r * 0.5], [0.25, 0, 0]);
  }
}
function speedRackSlides(h = 1.753, tiers = 20) {
  const pitch = 0.076;
  const top = h - 0.09;
  return Array.from({ length: tiers }, (_, i) => top - (tiers - 1 - i) * pitch);
}
var BEAD_DROP = 45e-4;
var speedRack = (s, e) => {
  const p = palette();
  const { w, d, h } = e;
  const yb = 0.147;
  const tx = 0.0222;
  const tz = 0.0318;
  const th = 24e-4;
  const yBase = yb + 6e-3;
  const rail = 0.0254;
  const y0 = yBase + rail;
  const y1 = h - rail;
  const upright = (left, back) => {
    const R = s.fine(2) ? 3e-3 : 0;
    const ri = s.fine(2) ? 8e-4 : 0;
    const zz0 = back ? d - tz : 0;
    const X = (x) => left ? x : w - x;
    const sh = roundedPoly([
      [X(0), zz0, 0],
      [X(tx), zz0, R],
      [X(tx), zz0 + tz, R],
      [X(0), zz0 + tz, 0],
      [X(0), zz0 + tz - th, 0],
      [X(tx - th), zz0 + tz - th, ri],
      [X(tx - th), zz0 + th, ri],
      [X(0), zz0 + th, 0]
    ]);
    if (s.detail === 0) {
      s.add(p.alu, new THREE8.BoxGeometry(tx, y1 - y0, tz), [X(tx / 2), (y0 + y1) / 2, -zz0 - tz / 2]);
      return;
    }
    const g = new THREE8.ExtrudeGeometry(sh, { depth: y1 - y0, bevelEnabled: false, curveSegments: s.seg(3, 1) });
    g.rotateX(-Math.PI / 2);
    s.add(p.alu, g, [0, y0, 0]);
  };
  for (const left of [true, false]) for (const back of [false, true]) upright(left, back);
  for (const [y, hh] of [[h - rail / 2, rail], [yBase + rail / 2, rail]]) {
    for (const x of [tx / 2, w - tx / 2]) s.add(p.alu, bx(s, tx, hh, d, 2e-3), [x, y, -d / 2]);
    for (const z of [-0.0115, -d + 0.0115]) s.add(p.alu, bx(s, w - 2 * tx - 8e-4, 0.019, 0.019, 18e-4), [w / 2, y, z]);
  }
  for (const x of [0.065, w - 0.065])
    for (const z of [-0.075, -d + 0.075]) s.add(p.alu, bx(s, 0.13, 6e-3, 0.15, 15e-4), [x, yb + 3e-3, z]);
  const ys = speedRackSlides(h);
  {
    const tw = 96e-4;
    const st = 16e-4;
    const lip = 5e-3;
    const web = 0.019;
    const len = d - 1e-3;
    const prof = (sx) => {
      const b = s.fine(2) ? 1 : 0;
      return roundedPoly([
        [sx * 0, 0, 16e-4 * b],
        [sx * tw, 0, 12e-4 * b],
        [sx * tw, -lip, 0],
        [sx * (tw - st), -lip, 0],
        [sx * (tw - st), -st, 4e-4 * b],
        [sx * st, -st, 4e-4 * b],
        [sx * st, -web, 0],
        [sx * 0, -web, 0]
      ]);
    };
    const runner = [1, -1].map((sx) => {
      if (s.detail === 0) return null;
      const g = new THREE8.ExtrudeGeometry(prof(sx), { depth: len, bevelEnabled: false, curveSegments: s.seg(3, 1) });
      g.translate(0, 0, -len - 5e-4);
      return g;
    });
    for (const y of ys)
      for (const [k, sx] of [[0, 1], [1, -1]]) {
        const x0 = sx > 0 ? tx : w - tx;
        const yt = y - BEAD_DROP;
        const g = runner[k];
        if (g) s.add(p.alu, g.clone(), [x0, yt, 0]);
        else s.add(p.alu, new THREE8.BoxGeometry(tw, 16e-4, d - 2e-3), [x0 + sx * tw / 2, yt - 8e-4, -d / 2]);
        if (s.fine(2)) for (const z of [-tz - 12e-4, -d + tz + 12e-4]) s.add(p.alu, new THREE8.BoxGeometry(26e-4, web - 2e-3, 24e-4), [x0 + sx * 24e-4, yt - web / 2, z]);
      }
    runner.forEach((g) => g?.dispose());
  }
  const casters = [[0.065, -0.075], [w - 0.065, -0.075], [0.065, -d + 0.075], [w - 0.065, -d + 0.075]];
  casters.forEach(([x, z], i) => {
    const j = s.joint(`caster_swivel_${i}`, [x, 0, z]);
    swivelCaster(j, yb, 0.0635, i < 2);
  });
  ys.forEach((y, i) => {
    const j = s.joint(`pan_${i}`, [w / 2, y, -d / 2]);
    sheetPan2(j, 0.457, 0.66);
    bakeLoad(j, i % 5, 0.457, 0.66, 41 + i);
  });
  return (b) => {
    const show = (n) => ys.forEach((_, i) => {
      const g = b.joints.get(`pan_${i}`);
      if (g) g.visible = i < n;
    });
    show(0);
    return {
      set: (name, v) => {
        if (name === "pans") show(Math.round(Math.max(0, Math.min(20, v))));
        else if (name === "swivel") for (let i = 0; i < 4; i++) turnJoint(b.joints.get(`caster_swivel_${i}`), "y", v);
      }
    };
  };
};
var SHEET_PROFILE = [
  [6e-3, -0.025],
  [3e-3, -0.0236],
  [12e-4, -5e-3],
  [-2e-4, -46e-4],
  [-14e-4, -37e-4],
  [-24e-4, -23e-4],
  [-26e-4, -12e-4],
  [-19e-4, 1e-4],
  [-6e-4, 4e-4],
  [8e-4, -2e-4],
  [16e-4, -12e-4],
  [26e-4, -22e-4],
  [36e-4, -0.0236],
  [66e-4, -0.0246]
];
var SHEET_FAR = [
  [6e-3, -0.025],
  [12e-4, -5e-3],
  [-26e-4, -18e-4],
  [12e-4, 4e-4],
  [36e-4, -0.0236],
  [66e-4, -0.0246]
];
var SHEET_FLOOR = -0.0246;
function sheetPan2(s, w, d) {
  const p = palette();
  if (s.detail === 0) {
    s.add(p.alu, new THREE8.BoxGeometry(w - 4e-3, 0.022, d - 4e-3), [0, -0.0136, 0]);
    return;
  }
  const prof = s.fine(2) ? SHEET_PROFILE : SHEET_FAR;
  const R = 0.012;
  s.add(p.alu, loft(s, prof.map(([i, y]) => ({ w: w - 2 * i, d: d - 2 * i, r: R - i, y })), -1, 1, s.fine(2) ? 4 : 1));
}
function bakeLoad(s, kind, w, d, seed) {
  if (s.detail === 0) return;
  const gm = goodsMaterial();
  const fy = SHEET_FLOOR + 8e-4;
  const iw = w - 0.016;
  const id = d - 0.016;
  if (!s.fine(2)) {
    const t = [T.panRolls, T.panCookies, T.panChicken, T.panDough, T.panCake][kind];
    const hgt = [0.021, 0.011, 0.021, 0.021, 0.02][kind];
    const g = new THREE8.PlaneGeometry(iw, id).rotateX(-Math.PI / 2);
    s.add(gm, intoTile(g, tileUV(t)), [0, fy + hgt, 0]);
    return;
  }
  const rnd = rng3(seed);
  if (kind !== 4) s.add(gm, intoTile(new THREE8.PlaneGeometry(iw, id).rotateX(-Math.PI / 2), tileUV(T.parchment)), [0, fy, 0]);
  const piece = (tile, r, hgt, at, sx, sz, lump, prof) => {
    const g = lathe(s, prof.map(([a, b]) => [a * r, b * hgt]), 12);
    const pos = g.attributes.position;
    const k = rnd() * 9;
    for (let i = 0; i < pos.count; i++) {
      const x = pos.getX(i);
      const y = pos.getY(i);
      const z = pos.getZ(i);
      const a = Math.atan2(z, x);
      const f = 1 + lump * (Math.sin(a * 3 + k) * 0.6 + Math.sin(a * 5 + k * 2) * 0.4);
      pos.setXYZ(i, x * sx * f, y * (1 + lump * 0.5 * Math.sin(a * 2 + k)), z * sz * f);
    }
    g.computeVertexNormals();
    const uv = g.attributes.uv;
    for (let i = 0; i < uv.count; i++) uv.setXY(i, 0.5 + pos.getX(i) / (2 * r * sx * 1.1), 0.5 - pos.getZ(i) / (2 * r * sz * 1.1));
    s.add(gm, intoTile(g, tileUV(tile)), [at[0], fy, at[1]], [0, rnd() * Math.PI * 2, 0]);
  };
  const grid = (nu, nv, fn) => {
    for (let i = 0; i < nu; i++) for (let j = 0; j < nv; j++) fn(-iw / 2 + (i + 0.5) * iw / nu, -id / 2 + (j + 0.5) * id / nv);
  };
  const dome = [[0, 0], [0.93, 0], [1, 0.14], [0.96, 0.42], [0.82, 0.68], [0.58, 0.89], [0.28, 0.99], [0, 1]];
  const disc = [[0, 0], [0.97, 0], [1, 0.35], [0.9, 0.8], [0.55, 0.97], [0, 1]];
  switch (kind) {
    case 0:
      grid(4, 6, (x, z) => piece(T.crust, 0.04, 0.042, [x + (rnd() - 0.5) * 6e-3, z + (rnd() - 0.5) * 6e-3], 1, 1.04, 0.035, dome));
      break;
    case 1:
      grid(4, 6, (x, z) => piece(T.cookie, 0.036, 0.011, [x + (rnd() - 0.5) * 0.01, z + (rnd() - 0.5) * 0.01], 1, 1, 0.06, disc));
      break;
    case 2:
      grid(3, 5, (x, z) => piece(T.skin, 0.052, 0.034, [x + (rnd() - 0.5) * 0.012, z + (rnd() - 0.5) * 0.012], 1.18, 0.86, 0.12, dome));
      break;
    case 3:
      grid(4, 6, (x, z) => piece(T.dough, 0.034, 0.036, [x, z], 1, 1, 0.02, dome));
      break;
    default: {
      const g = foodSurface(s, w - 0.012, d - 0.012, 9e-3, 2e-3, T.frosting, seed);
      s.add(gm, g, [0, SHEET_FLOOR + 0.028, 0]);
      break;
    }
  }
}
var shelving = (s, e) => {
  const stock2 = [0, 1, 2].map((i) => s.joint(`stock_${i}`, [0, 0, 0]));
  wireShelving(s, e.w, e.d, e.h, { stock: e.shelfTiersM ? void 0 : stock2, tiers: e.shelfTiersM, fill: 0.8, seed: 11 });
  return (b) => ({
    set: (name, v) => {
      if (name === "stock") for (let i = 0; i < 3; i++) {
        const g = b.joints.get(`stock_${i}`);
        if (g) g.visible = v > i / 3 + 0.01;
      }
    }
  });
};
var cooler8x10 = walkIn({ freezer: false, door0: 0.76, doorW: 0.914, units: 1, fans: 2 });
var freezer8x8 = walkIn({ freezer: true, door0: 0.76, doorW: 0.914, units: 1, fans: 2 });
register({
  "NSF-WALKIN-COOLER": cooler8x10,
  "NSF-WALKIN-COOLER-8X10": cooler8x10,
  "NSF-WALKIN-COOLER-14X16": walkIn({ freezer: false, door0: 1.6, doorW: 1.067, units: 2, fans: 2 }),
  "NSF-WALKIN-FREEZER": freezer8x8,
  "NSF-WALKIN-FREEZER-8X8": freezer8x8,
  "NSF-WALKIN-FREEZER-8X10": walkIn({ freezer: true, door0: 0.76, doorW: 0.914, units: 1, fans: 2 }),
  "NSF-WALKIN-FREEZER-10X14": walkIn({ freezer: true, door0: 0.99, doorW: 1.067, units: 1, fans: 3 }),
  // The same 8 x 10 boxes with empty shelving along the back, for meat and fish placed case by case.
  "NSF-WALKIN-COOLER-8X10-BACK": walkIn({ freezer: false, door0: 0.76, doorW: 0.914, units: 1, fans: 2, back: true }),
  "NSF-WALKIN-FREEZER-8X10-BACK": walkIn({ freezer: true, door0: 0.76, doorW: 0.914, units: 1, fans: 2, back: true }),
  "NSF-WIRE-SHELVING-48": shelving,
  "NSF-WIRE-SHELVING-48IN": shelving,
  "NSF-SPEEDRACK-20PAN": speedRack
});
var PANEL = 0.1016;
var MODULE = 1.168;
var WALL_FRONT = -0.087;
var BACK_SHELF = { L: 1.067, D: 0.457, H: 1.27, tiers: [0.2, 0.67, 1.14], x0: [PANEL + 0.012, PANEL + 0.012 + 1.067 + 0.01], gap: 0.012 };
var GROOVE = 4e-3;
function panelWall(s, x0, x1, y0, y1, outer, inner, seams, plugs, o = {}) {
  const p = palette();
  const t = PANEL;
  const sk = 8e-4;
  const h = y1 - y0;
  const [endL, endR] = o.ends ?? [true, true];
  const drop = ["pz", "nz"];
  if (!endL) drop.push("nx");
  if (!endR) drop.push("px");
  const f0 = x0 + (endL ? 0 : 1e-3);
  const f1 = x1 - (endR ? 0 : 1e-3);
  s.add(p.ceramic, openBox(f1 - f0, h, t - 3e-3, drop), [(f0 + f1) / 2, y0 + h / 2, -t / 2]);
  const joints = s.fine(1) ? seams.filter((x) => x > x0 + 0.02 && x < x1 - 0.02) : [];
  const g = GROOVE / 2;
  const cuts = [x0 - (o.extL ?? 0), ...joints, x1 + (o.extR ?? 0)];
  for (let i = 0; i + 1 < cuts.length; i++) {
    const a = cuts[i] + (i > 0 ? g : 0);
    const b = cuts[i + 1] - (i + 2 < cuts.length ? g : 0);
    s.add(outer, new THREE8.BoxGeometry(b - a, h, sk), [(a + b) / 2, y0 + h / 2, -sk / 2]);
    const ai = Math.max(a, x0);
    const bi = Math.min(b, x1);
    if (bi > ai) s.add(inner, new THREE8.BoxGeometry(bi - ai, h, sk), [(ai + bi) / 2, y0 + h / 2, -t + sk / 2]);
  }
  for (const x of joints) {
    if (s.fine(2))
      for (const sx of [-1, 1]) {
        s.add(outer, new THREE8.BoxGeometry(sk, h - 2e-3, 22e-4), [x + sx * (g + sk / 2), y0 + h / 2, -sk - 11e-4]);
        s.add(inner, new THREE8.BoxGeometry(sk, h - 2e-3, 22e-4), [x + sx * (g + sk / 2), y0 + h / 2, -t + sk + 11e-4]);
      }
    const dz = s.fine(2) ? 3e-3 : 16e-4;
    s.add(p.rubber, new THREE8.PlaneGeometry(GROOVE + 12e-4, h - 2e-3), [x, y0 + h / 2, -dz]);
    s.add(p.rubber, new THREE8.PlaneGeometry(GROOVE + 12e-4, h - 2e-3), [x, y0 + h / 2, -t + dz], [0, Math.PI, 0]);
  }
  if (s.fine(2)) {
    for (const x of joints)
      for (const y of plugs) if (y > y0 + 0.05 && y < y1 - 0.05) camPlug(s, [x - 0.045, y, -t]);
  }
}
function camPlug(s, at, rot = [0, 0, 0]) {
  const g = lathe(s, [[0, 4e-4], [0.0115, 4e-4], [0.0105, 16e-4], [7e-3, 32e-4], [0, 36e-4]], 10);
  g.rotateX(-Math.PI / 2);
  s.at(at, rot, () => s.add(palette().hdpe, g, [0, 0, 0]));
}
function camBarrel(s, mat, r, y, len, lower, lift = 0.012) {
  const n = s.fine(2) ? 14 : 8;
  const L2 = lift;
  const f = (phi) => y + L2 - 2 * L2 / Math.PI * phi;
  const pos = [];
  const idx = [];
  const yEnd = lower ? y - len / 2 : y + len / 2;
  const ch = 8e-4;
  for (let half = 0; half < 2; half++)
    for (let i = 0; i <= n; i++) {
      const phi = i / n * Math.PI * 0.999;
      const a = phi + half * Math.PI;
      const ys = f(phi);
      const c = Math.cos(a);
      const sn = -Math.sin(a);
      const yc = lower ? ys - 12e-4 : ys + 12e-4;
      pos.push(c * r, yEnd, sn * r, c * r, yc, sn * r, c * (r - ch), ys, sn * (r - ch));
    }
  const cols = 2 * (n + 1);
  for (let k = 0; k < cols; k++) {
    const k2 = (k + 1) % cols;
    for (let row = 0; row < 2; row++) {
      const a = k * 3 + row;
      const b = k2 * 3 + row;
      if (lower) idx.push(a, b, a + 1, b, b + 1, a + 1);
      else idx.push(a, a + 1, b, b, a + 1, b + 1);
    }
  }
  const base = pos.length / 3;
  pos.push(0, yEnd, 0);
  for (let k = 0; k < cols; k++) {
    const k2 = (k + 1) % cols;
    if (lower) idx.push(base, k2 * 3, k * 3);
    else idx.push(base, k * 3, k2 * 3);
  }
  const g = new THREE8.BufferGeometry();
  g.setAttribute("position", new THREE8.Float32BufferAttribute(pos, 3));
  g.setIndex(idx);
  g.computeVertexNormals();
  s.add(mat, g);
  if (!lower) s.add(mat, lathe(s, [[0, 0], [r, 0], [r * 0.95, 2e-3], [r * 0.6, 6e-3], [0, 7e-3]], 18), [0, yEnd, 0]);
}
function diamondPlate(s, w, h) {
  const p = palette();
  s.add(p.alu, bx(s, w, h, 16e-4, 6e-4), [0, 0, -8e-4]);
  if (!s.fine(2)) return;
  const pitch = 0.034;
  const loz = new THREE8.OctahedronGeometry(1, 0);
  for (let j = 0; j * pitch < h - 0.012; j++)
    for (let i = 0; i * pitch < w - 0.012; i++) {
      const x = -w / 2 + 0.012 + i * pitch + (j % 2 ? pitch / 2 : 0);
      const y = -h / 2 + 0.012 + j * pitch;
      if (x > w / 2 - 0.01) continue;
      const g = loz.clone();
      s.add(p.alu, g, [x, y, 8e-4], [0, 0, (i + j) % 2 ? Math.PI / 4 : -Math.PI / 4], [24e-4, 95e-4, 12e-4]);
    }
}
function liveReadout(col = "#ff3b2e") {
  const c = document.createElement("canvas");
  c.width = 256;
  c.height = 96;
  const x = c.getContext("2d");
  const tex2 = new THREE8.CanvasTexture(c);
  tex2.colorSpace = THREE8.SRGBColorSpace;
  const mat = new THREE8.MeshBasicMaterial({ map: tex2 });
  mat.userData.uv = "own";
  let last = NaN;
  const set = (deg) => {
    const f = Math.round((deg * 1.8 + 32) * 10) / 10;
    if (f === last) return;
    last = f;
    x.fillStyle = "#06090b";
    x.fillRect(0, 0, 256, 96);
    x.globalAlpha = 0.08;
    x.fillStyle = col;
    x.font = "bold 70px monospace";
    x.textAlign = "right";
    x.textBaseline = "middle";
    x.fillText("88.8", 196, 52);
    x.globalAlpha = 1;
    x.fillText(f.toFixed(1), 196, 52);
    x.font = "bold 34px monospace";
    x.fillText("\xB0F", 250, 34);
    tex2.needsUpdate = true;
  };
  return { mat, set };
}
function walkinDoor(s, k, floorY, doorH, skinOut, skinIn) {
  const p = palette();
  const zf = WALL_FRONT;
  const zi = zf - PANEL;
  const lap = 0.045;
  const x0 = k.door0;
  const x1 = k.door0 + k.doorW;
  const dTop = floorY + doorH;
  const sl = x0 - lap;
  const sr = x1 + lap;
  const sy0 = floorY + 0.02;
  const sy1 = dTop + lap;
  const st = 0.0272;
  const zs = zf + 0.035;
  const zB = zs - st;
  const hx = sl - 4e-3;
  const hz = zs + 0.013;
  const lift = 0.012;
  const band = 0.058;
  const cz = 3e-3;
  const casing = (b, r) => roundedPoly([
    [x0 - b, floorY, 0],
    [x0, floorY, 0],
    [x0, dTop, r * 0.4],
    [x1, dTop, r * 0.4],
    [x1, floorY, 0],
    [x1 + b, floorY, 0],
    [x1 + b, dTop + b, r],
    [x0 - b, dTop + b, r]
  ]);
  s.add(p.ss, bevelPlate(s, casing(band, 0.01), cz, 12e-4), [0, 0, zf + 3e-4]);
  if (s.detail > 0) s.add(p.ss, bevelPlate(s, casing(0.04, 6e-3), 25e-4, 8e-4), [0, 0, zi - 28e-4]);
  for (const x of [x0 + 6e-4, x1 - 6e-4]) s.add(p.ss, new THREE8.BoxGeometry(12e-4, doorH, PANEL), [x, floorY + doorH / 2, zf - PANEL / 2]);
  s.add(p.ss, new THREE8.BoxGeometry(k.doorW, 12e-4, PANEL), [x0 + k.doorW / 2, dTop - 6e-4, zf - PANEL / 2]);
  const thTop = floorY + (k.freezer ? 6e-3 : 5e-3);
  {
    const za = zi - 0.012;
    const zb = zf + 0.03;
    const y0 = floorY + 4e-4;
    const prof = [[za, y0], [za + 0.014, thTop], [zb - 0.014, thTop], [zb, y0]];
    const len = k.doorW + 0.03;
    s.add(p.ss, sweepX2(prof, len), [x0 + k.doorW / 2, 0, 0]);
    if (s.fine(1)) {
      s.add(p.ss, capX(prof, -1), [x0 + k.doorW / 2 - len / 2, 0, 0]);
      s.add(p.ss, capX(prof, 1), [x0 + k.doorW / 2 + len / 2, 0, 0]);
    }
    if (s.fine(2)) for (const f of [0.08, 0.5, 0.92]) screwLite(s, p.ssBright, [x0 - 0.015 + len * f, thTop, (za + zb) / 2], 28e-4, [-Math.PI / 2, 0, 0]);
  }
  const ly = floorY + 1.08;
  {
    const zb = zf + cz + 3e-4;
    const dz = zs + 0.024 - zb;
    s.add(p.ssBright, bx(s, 0.03, 0.12, dz, 4e-3), [sr + 0.021, ly, zb + dz / 2]);
    if (s.detail > 0) s.add(p.chrome, cyl(s, 8e-3, 0.05, "y", 16), [sr + 9e-3, ly, zs + 0.012]);
    if (s.fine(2)) for (const y of [-0.045, 0.045]) screwLite(s, p.ssBright, [sr + 0.021, ly + y, zb + dz], 25e-4);
  }
  s.add(p.ssDull, bx(s, 0.1, 0.1, 0.045, 3e-3), [sl + 0.16, sy1 + 0.13, zf + 0.0225]);
  s.add(p.ledAmber, cyl(s, 6e-3, 4e-3, "z", 12), [sl + 0.16, sy1 + 0.13, zf + 0.0468]);
  s.add(p.ssBright, cyl(s, 95e-4, 3e-3, "z", 16), [sl + 0.16, sy1 + 0.13, zf + 0.0459]);
  if (s.fine(1)) s.at([sl + 0.33, sy1 + 0.13, zf + 2e-4], [0, 0, 0], () => dataPlate2(s, 0.1, 0.07));
  const hys = [sy0 + 0.36, (sy0 + sy1) / 2 + 0.05, sy1 - 0.24];
  for (const y of hys) {
    s.add(p.chrome, bx(s, 0.05, 0.17, zs + 4e-3 - zf, 5e-3), [hx - 0.03, y, (zf + zs + 4e-3) / 2]);
    if (s.detail === 0) s.add(p.chrome, new THREE8.CylinderGeometry(0.016, 0.016, 0.17, 6), [hx, y, hz]);
    else s.at([hx, 0, hz], [0, 0, 0], () => camBarrel(s, p.chrome, 0.016, y, 0.17, true, lift));
    if (s.fine(2)) for (const dy of [-0.06, -0.02, 0.02, 0.06]) screwLite(s, p.ssBright, [hx - 0.036, y + dy, zs + 4e-3], 3e-3);
  }
  const j = s.joint("cam_lift_door", [hx, 0, hz]);
  const X = (x) => x - hx;
  const Z = (z) => z - hz;
  const sw = sr - sl;
  const cx = X(sl + sw / 2);
  const kick = 0.31;
  j.add(skinOut, bx(j, sw, sy1 - sy0, st, 6e-3), [cx, (sy0 + sy1) / 2, Z(zs - st / 2)]);
  const px0 = x0 + 7e-3;
  const px1 = x1 - 7e-3;
  const py1 = dTop - 7e-3;
  const zP = zi + 0.012;
  const pcx = X((px0 + px1) / 2);
  const pw = px1 - px0;
  j.add(skinIn, bx(j, pw, py1 - sy0, zB + 2e-3 - zP, 4e-3), [pcx, (sy0 + py1) / 2, Z((zB + 2e-3 + zP) / 2)]);
  if (j.detail > 0) {
    const bw = 9e-3;
    const bz2 = Z(zB - 6e-4);
    j.add(p.plastic, bx(j, bw, py1 - sy0, 22e-4, 8e-4), [X(px0 - bw / 2), (sy0 + py1) / 2, bz2]);
    j.add(p.plastic, bx(j, bw, py1 - sy0, 22e-4, 8e-4), [X(px1 + bw / 2), (sy0 + py1) / 2, bz2]);
    j.add(p.plastic, bx(j, pw + 2 * bw, bw, 22e-4, 8e-4), [pcx, py1 + bw / 2, bz2]);
    const gi = 0.022;
    const path = roundPath([[X(sl + gi), sy0 + 4e-3], [X(sl + gi), sy1 - gi], [X(sr - gi), sy1 - gi], [X(sr - gi), sy0 + 4e-3]], 0.014, j.fine(2) ? 4 : 1);
    const prof = j.fine(2) ? [[-6e-3, 0], [6e-3, 0], [75e-4, 12e-4], [58e-4, 21e-4], [82e-4, 3e-3], [68e-4, 4e-3], [-68e-4, 4e-3], [-82e-4, 3e-3], [-58e-4, 21e-4], [-75e-4, 12e-4]] : [[-7e-3, 0], [7e-3, 0], [75e-4, 4e-3], [-75e-4, 4e-3]];
    j.add(p.gasket, sweepPath(path, prof, Z(zB) + 3e-4, -1));
    j.add(p.ssDull, bx(j, pw - 0.012, 0.05, 5e-3, 15e-4), [pcx, sy0 + 0.019, Z(zP - 24e-4)]);
    j.add(p.rubber, bx(j, pw - 0.016, sy0 - 3e-3 - (thTop + 8e-4), 26e-4, 8e-4), [pcx, (sy0 - 3e-3 + thTop + 8e-4) / 2, Z(zP - 24e-4)]);
    if (j.fine(2)) for (let i = 0; i < 6; i++) screwLite(j, p.ssBright, [pcx - pw / 2 + 0.04 + i * (pw - 0.08) / 5, sy0 + 0.03, Z(zP - 49e-4)], 22e-4, [0, Math.PI, 0]);
    j.at([pcx, sy0 + 0.05 + 0.125, Z(zP - 19e-4)], [0, Math.PI, 0], () => diamondPlate(j, pw - 0.03, 0.25));
  }
  j.at([cx, sy0 + 8e-3 + kick / 2, Z(zs + 19e-4)], [0, 0, 0], () => diamondPlate(j, sw - 0.016, kick));
  if (j.fine(2)) for (const x of [-1, 1]) for (const y of [-0.13, 0.13]) screwLite(j, p.ssBright, [cx + x * (sw / 2 - 0.022), sy0 + 8e-3 + kick / 2 + y, Z(zs + 19e-4)], 25e-4);
  for (const y of hys) {
    j.add(p.chrome, bx(j, 0.15, 0.09, 9e-3, 4e-3), [X(sl + 0.07), y + 0.02, Z(zs + 47e-4)]);
    j.add(p.chrome, bx(j, 0.03, 0.09, 0.02, 6e-3), [0.012, y + 0.02, -2e-3]);
    if (j.detail > 0) camBarrel(j, p.chrome, 0.016, y, 0.17, false, lift);
    if (j.fine(2)) for (const x of [0.04, 0.08, 0.12]) screwLite(j, p.ssBright, [X(sl + x), y + 0.02, Z(zs + 92e-4)], 3e-3);
  }
  const lx = sr - 0.06;
  const gx = lx - 0.075;
  const gz = zs + 0.047;
  j.add(p.chrome, bevelPlate(j, roundRect(0.058, 0.25, 0.022), 0.024, j.fine(2) ? 6e-3 : 3e-3, 10), [X(lx), ly, Z(zs + 2e-4)]);
  j.add(p.chrome, cyl(j, 0.012, 0.012, "z", 20), [X(lx), ly + 0.085, Z(zs + 0.029)]);
  if (j.fine(2)) {
    j.add(p.enamel, bx(j, 22e-4, 0.012, 2e-3, 6e-4), [X(lx), ly + 0.085, Z(zs + 0.0352)]);
    j.add(p.chrome, torus(j, 9e-3, 26e-4, "x", Math.PI * 2, 18, 8), [X(lx), ly - 0.112, Z(zs + 0.018)]);
  }
  j.add(p.chrome, bar(j, [[X(lx - 0.016), ly + 0.07, Z(zs + 0.02)], [X(gx), ly + 0.07, Z(gz)], [X(gx), ly - 0.07, Z(gz)], [X(lx - 0.016), ly - 0.07, Z(zs + 0.02)]], 0.011, 0.022, 14));
  j.add(p.ssBright, bx(j, 0.05, 0.03, 0.012, 3e-3), [X(sr + 4e-3), ly, Z(zs - 0.012)]);
  j.add(p.ssBright, cyl(j, 0.03, 6e-3, "z", 24), [X(lx), ly, Z(zP - 28e-4)]);
  j.add(glowMaterial2(), lathe(j, [[0, 0], [0.011, 0], [0.011, 0.014], [0.022, 0.017], [0.026, 0.024], [0.024, 0.031], [0.016, 0.037], [0, 0.039]], j.fine(2) ? 28 : 12), [X(lx), ly, Z(zP - 58e-4)], [-Math.PI / 2, 0, 0]);
  if (j.fine(2)) for (const dy of [-0.09, 0.09]) screwLite(j, p.ssBright, [X(lx), ly + dy, Z(zs + 0.0242)], 26e-4);
  const yc = sy1 + 0.035;
  const zc = zf + 0.03;
  const ax = hx + 0.48;
  const cbx = 0.13;
  const bz = zc - hz;
  s.add(p.ssDull, bx(s, 0.05, 0.07, zc - zf + 0.01, 3e-3), [ax + 0.02, yc, (zf + zc) / 2]);
  j.add(p.ssDull, bx(j, 0.035, 0.08, 45e-4, 2e-3), [cbx, yc - 0.03, Z(zs + 225e-5)]);
  j.add(p.ssDull, bx(j, 0.035, 0.02, zc - zs + 0.01, 2e-3), [cbx, yc, (bz + Z(zs)) / 2]);
  const body = s.joint("closer_body", [ax, yc, zc]);
  body.add(p.charcoal, cyl(body, 0.019, 0.23, "x", 24), [-0.125, 0, 0]);
  body.add(p.ssBright, cyl(body, 0.021, 0.012, "x", 24), [-0.236, 0, 0]);
  body.add(p.ssBright, cyl(body, 8e-3, 0.03, "y", 12), [0, 0, 0]);
  const rod0 = ax - hx - cbx;
  const rod3 = body.joint("closer_rod", [0, 0, 0]);
  rod3.add(p.chrome, cyl(rod3, 55e-4, 0.3, "x", 12), [-rod0 + 0.15, 0, 0]);
  rod3.add(p.ssBright, bx(rod3, 0.022, 0.022, 0.022, 5e-3), [-rod0, 0, 0]);
  return { hx, hz, ax, az: zc, bx: cbx, bz, rod0 };
}
function unitCooler(s, u, fans, freezer, fin) {
  const p = palette();
  const fr = fans > 2 ? 0.18 : 0.165;
  const pitch = fr * 2 + 0.1;
  const L2 = fans * pitch + 0.24;
  const yP = 0.075;
  const H = 2 * (fr + 0.036) + yP;
  const D = 0.5;
  s.add(p.alu, bx(s, L2, 16e-4, D, 6e-4), [L2 / 2, H - 8e-4, -D / 2]);
  s.add(p.alu, bx(s, L2, 0.03, 16e-4, 6e-4), [L2 / 2, H - 0.015, -D + 8e-4]);
  for (const x of [8e-4, L2 - 8e-4]) s.add(p.alu, bx(s, 16e-4, H - yP, D, 6e-4), [x, yP + (H - yP) / 2, -D / 2]);
  if (s.detail > 0) {
    const shape = roundRect(L2 - 4e-3, H - yP - 4e-3, 3e-3);
    for (let i = 0; i < fans; i++) shape.holes.push(circleHoleCW(0.12 + pitch * (i + 0.5) - L2 / 2, 0, fr + 0.012));
    const g = plate(s, shape, 16e-4);
    s.add(p.alu, g, [L2 / 2, yP + (H - yP) / 2, -16e-4]);
  } else s.add(p.alu, new THREE8.BoxGeometry(L2, H - yP, 2e-3), [L2 / 2, yP + (H - yP) / 2, -1e-3]);
  const cl = L2 - 0.24;
  const ch = H - yP - 0.05;
  const cd = 0.13;
  s.at([0.12, yP + 0.02, -D + cd + 4e-3], [0, 0, 0], () => finCoil(s, fin, cl, ch, cd, freezer ? 4 : 6, false));
  const ff = s.joint(`part_frost_${u}`, [0, 0, -D + 4e-3]);
  ff.add(fin, bx(ff, cl + 0.01, ch + 0.01, 0.01, 3e-3), [0.12 + cl / 2, yP + 0.02 + ch / 2, -5e-3]);
  s.add(p.alu, bx(s, L2 - 4e-3, 16e-4, D - 4e-3, 6e-4), [L2 / 2, yP - 0.045, -D / 2], [0, 0, -0.012]);
  for (const z of [-2e-3, -D + 2e-3]) s.add(p.alu, bx(s, L2 - 4e-3, 0.05, 16e-4, 6e-4), [L2 / 2, yP - 0.022, z]);
  for (const x of [2e-3, L2 - 2e-3]) s.add(p.alu, bx(s, 16e-4, 0.05, D - 4e-3, 6e-4), [x, yP - 0.022, -D / 2]);
  s.add(p.ssDull, cyl(s, 0.017, 0.035, "y", 16), [L2 - 0.06, yP - 0.065, -D / 2]);
  for (let i = 0; i < fans; i++) {
    const cx = 0.12 + pitch * (i + 0.5);
    const cy = yP + (H - yP) / 2;
    if (s.detail === 0) {
      s.add(p.charcoal, new THREE8.CircleGeometry(fr, 8), [cx, cy, 1e-3]);
      continue;
    }
    s.add(p.alu, new THREE8.LatheGeometry([[fr + 0.013, -0.05], [fr + 8e-3, -0.03], [fr + 0.012, -4e-3], [fr + 0.03, 0], [fr + 0.032, 2e-3], [fr + 0.011, 2e-3], [fr + 4e-3, -0.03], [fr + 9e-3, -0.05]].map(([a, b]) => new THREE8.Vector2(a, b)), s.fine(2) ? 32 : 12), [cx, cy, 0], [Math.PI / 2, 0, 0]);
    if (s.fine(2)) {
      s.add(p.charcoal, cyl(s, 0.055, 0.09, "z", 24), [cx, cy, -0.13]);
      for (let k = 0; k < 3; k++) {
        const a = k / 3 * Math.PI * 2 + Math.PI / 2;
        wire2(s, p.ssDull, [cx + Math.cos(a) * 0.05, cy + Math.sin(a) * 0.05, -0.12], [cx + Math.cos(a) * (fr + 0.01), cy + Math.sin(a) * (fr + 0.01), -0.035], 4e-3, 6);
      }
    }
    const fj = s.joint(`evap_fan_${u}_${i}`, [cx, cy, -0.03]);
    axialFan(fj, p.alu, p.ssDull, fr - 8e-3, 5);
    s.at([cx, cy, 3e-3], [0, 0, 0], () => fanGuard(s, p.chrome, fr + 0.02, 0.015));
  }
  if (s.fine(2)) for (const x of [0, L2]) for (const y of [yP + 0.04, H - 0.04]) for (const z of [-0.06, -D + 0.06]) screwLite(s, p.ssBright, [x + (x > 0 ? 16e-4 : -16e-4), y, z], 25e-4, [0, x > 0 ? Math.PI / 2 : -Math.PI / 2, 0]);
  s.at([L2 + 16e-4, H * 0.6, -D * 0.7], [0, Math.PI / 2, 0], () => dataPlate2(s, 0.07, 0.05));
  s.add(p.ssDull, bx(s, 0.05, 0.1, 0.1, 3e-3), [L2 + 0.025, H * 0.55, -0.12]);
  return { L: L2, H, D };
}
function circleHoleCW(cx, cy, r) {
  return new THREE8.Path().absarc(cx, cy, r, 0, Math.PI * 2, true);
}
function condensingUnit(s, fin) {
  const p = palette();
  const W = 0.95;
  const D = 0.55;
  const H = 0.52;
  for (const z of [-0.04, -D + 0.04]) s.add(p.ssDull, bx(s, W, 0.05, 0.05, 2e-3), [W / 2, 0.025, z]);
  s.add(p.ssDull, bx(s, W, 2e-3, D, 1e-3), [W / 2, 0.051, -D / 2]);
  const cx0 = 0.42;
  const cw = W - cx0;
  s.add(p.charcoal, bx(s, cw, 16e-4, D, 6e-4), [cx0 + cw / 2, H, -D / 2]);
  s.add(p.charcoal, bx(s, 16e-4, H - 0.052, D, 6e-4), [cx0, (H + 0.052) / 2, -D / 2]);
  if (s.detail > 0) {
    const shape = roundRect(cw - 4e-3, H - 0.056, 4e-3);
    shape.holes.push(circleHoleCW(0, 0, 0.2));
    s.add(p.charcoal, plate(s, shape, 16e-4), [cx0 + cw / 2, (H + 0.052) / 2, -16e-4]);
  }
  s.at([cx0 + 0.02, 0.07, -D + 0.05], [0, 0, 0], () => finCoil(s, fin, cw - 0.04, H - 0.09, 0.044, 12, false));
  const fj = s.joint("cond_fan", [cx0 + cw / 2, (H + 0.052) / 2, -0.04]);
  if (s.detail === 0) {
    s.add(p.charcoal, bx(s, cw, H - 0.052, 4e-3), [cx0 + cw / 2, (H + 0.052) / 2, -2e-3]);
    s.add(p.enamel, new THREE8.CylinderGeometry(0.085, 0.085, 0.26, 8), [0.17, 0.18, -0.3]);
    return;
  }
  axialFan(fj, p.enamel, p.enamel, 0.185, 4);
  s.add(p.charcoal, cyl(s, 0.06, 0.1, "z", 24), [cx0 + cw / 2, (H + 0.052) / 2, -0.12]);
  s.at([cx0 + cw / 2, (H + 0.052) / 2, 2e-3], [0, 0, 0], () => fanGuard(s, p.enamel, 0.21, 0.012, 15e-4));
  s.at([0.17, 0.052, -0.3], [0, 0, 0], () => compressor(s, 0.085, 0.26));
  s.add(p.enamel, lathe(s, [[0, 0], [0.04, 4e-3], [0.05, 0.03], [0.05, 0.27], [0.04, 0.296], [0, 0.3]], 24), [0.34, 0.11, -0.46], [0, 0, Math.PI / 2]);
  pipe2(s, p.copper, [[0.34, 0.11, -0.46], [0.38, 0.13, -0.46], [0.38, 0.13, -0.2], [0.33, 0.2, -0.1]], 48e-4, 0.025, 8);
  s.add(p.copper, cyl(s, 0.02, 0.12, "y", 18), [0.33, 0.26, -0.1]);
  s.add(p.glass, cyl(s, 0.011, 4e-3, "z", 16), [0.33, 0.35, -0.083]);
  s.add(p.brass, cyl(s, 0.014, 0.03, "z", 16), [0.33, 0.35, -0.1]);
  pipe2(s, p.copper, [[0.33, 0.32, -0.1], [0.33, 0.42, -0.1], [0.22, 0.42, -0.1], [0.22, 0.42, -0.02]], 48e-4, 0.02, 8);
  pipe2(s, p.copper, [[0.087, 0.3, -0.22], [0.087, 0.42, -0.22], [0.1, 0.42, -0.08], [0.1, 0.42, -0.02]], 79e-4, 0.025, 10);
  for (const x of [0.1, 0.22]) s.add(p.brass, bx(s, 0.03, 0.035, 0.03, 4e-3), [x, 0.42, -0.015]);
  pipe2(s, p.copper, [[0.24, 0.3, -0.33], [0.3, 0.42, -0.33], [cx0 - 0.01, 0.42, -0.33]], 64e-4, 0.02, 8);
  s.add(p.charcoal, bx(s, 0.16, 0.2, 0.08, 4e-3), [cx0 - 0.09, 0.4, -D + 0.05]);
  s.at([cx0 - 8e-4, 0.3, -0.13], [0, -Math.PI / 2, 0], () => dataPlate2(s, 0.08, 0.06));
}
function wallBase(s, x0, x1, y) {
  if (x1 - x0 < 0.02) return;
  const p = palette();
  const r = 0.025;
  s.add(p.gasket, new THREE8.BoxGeometry(x1 - x0, 0.1, 2e-3), [(x0 + x1) / 2, y + 0.05, -PANEL - 1e-3]);
  if (!s.fine(1)) return;
  const sh = new THREE8.Shape();
  sh.moveTo(0, 0);
  sh.lineTo(r, 0);
  sh.absarc(r, r, r, -Math.PI / 2, Math.PI, true);
  sh.lineTo(0, 0);
  const g = plate(s, sh, x1 - x0, 0, 6);
  g.rotateY(Math.PI / 2);
  s.add(p.gasket, g, [x0, y, -PANEL - 18e-4]);
}
function walkIn(k) {
  return (s, e) => {
    const p = palette();
    const { w, d, h } = e;
    const T2 = PANEL;
    const zf = WALL_FRONT;
    const floorY = k.freezer ? T2 : 0;
    const doorH = 1.981;
    const top = h - T2;
    const zb = -d + T2;
    const zi = zf - T2;
    const fin = frostMaterial();
    const plugs = [floorY + 0.35, floorY + 1.2, top - 0.3];
    const seamsFrom = (a, b) => {
      const out = [];
      for (let x = a + MODULE; x < b - 0.3; x += MODULE) out.push(x);
      return out;
    };
    const roof = s.joint("part_roof", [0, 0, 0]);
    const wallR = s.joint("part_wall_right", [0, 0, 0]);
    const frontR = s.joint("part_front_right", [0, 0, 0]);
    const sideLen = d + zf;
    const sk = 8e-4;
    s.at([0, 0, -d], [0, -Math.PI / 2, 0], () => {
      panelWall(s, 0, sideLen, 0, top, p.panel, p.panel, seamsFrom(0, sideLen), plugs, { extL: -sk, extR: -sk, ends: [false, false] });
      wallBase(s, T2, sideLen - T2, floorY);
    });
    wallR.at([w, 0, zf], [0, Math.PI / 2, 0], () => {
      panelWall(wallR, 0, sideLen, 0, top, p.panel, p.panel, seamsFrom(0, sideLen), plugs, { extL: -sk, extR: -sk, ends: [false, false] });
      wallBase(wallR, T2, sideLen - T2, floorY);
    });
    s.at([w, 0, -d], [0, Math.PI, 0], () => {
      panelWall(s, T2, w - T2, 0, top, p.panel, p.panel, seamsFrom(T2, w - T2), plugs, { extR: T2 });
      wallBase(s, T2, w - T2, floorY);
    });
    wallR.at([w, 0, -d], [0, Math.PI, 0], () => wallR.add(p.panel, new THREE8.BoxGeometry(T2, top, sk), [T2 / 2, top / 2, -sk / 2]));
    const xr = k.door0 + k.doorW + 0.34;
    const dTop = floorY + doorH;
    const frontSeams = [k.door0 - 0.16, xr];
    s.at([0, 0, zf], [0, 0, 0], () => {
      panelWall(s, T2, k.door0, 0, top, p.ss, p.panel, frontSeams, plugs, { extL: T2 });
      panelWall(s, k.door0, k.door0 + k.doorW, dTop, top, p.ss, p.panel, [], plugs);
      if (floorY > 0) panelWall(s, k.door0, k.door0 + k.doorW, 0, floorY, p.ss, p.panel, [], []);
      panelWall(s, k.door0 + k.doorW, xr, 0, top, p.ss, p.panel, [], plugs);
      wallBase(s, T2, k.door0 - 0.045, floorY);
      wallBase(s, k.door0 + k.doorW + 0.045, xr, floorY);
    });
    frontR.at([0, 0, zf], [0, 0, 0], () => {
      panelWall(frontR, xr, w - T2, 0, top, p.ss, p.panel, seamsFrom(xr, w - T2), plugs, { extR: T2 });
      wallBase(frontR, xr, w - T2, floorY);
    });
    {
      const trim = (sh, x, z, rot, mat) => sh.at([x, 0, z], [0, rot, 0], () => {
        const g = angleBar(sh, 0.05, 0.05, top - 5e-3, 12e-4, 5e-3, 6e-4);
        g.rotateX(Math.PI / 2);
        g.translate(0, top - 2e-3, 0);
        sh.add(mat, g);
        if (sh.fine(2)) for (const y of [0.15, top / 2, top - 0.15]) for (const [a, b] of [[0.032, 18e-4], [-18e-4, -0.032]]) screwLite(sh, p.ssBright, a > 0 ? [a, y, b] : [a, y, b], 24e-4, a > 0 ? [0, 0, 0] : [0, -Math.PI / 2, 0]);
      });
      trim(s, 0, zf, 0, p.ss);
      trim(s, 0, -d, -Math.PI / 2, p.panel);
      trim(wallR, w, -d, Math.PI, p.panel);
      trim(wallR, w, zf, Math.PI / 2, p.ss);
    }
    {
      const cz = (zf - d) / 2;
      const cd = zf + d;
      roof.add(p.ceramic, openBox(w, T2 - 3e-3, cd, ["py", "ny"]), [w / 2, top + T2 / 2, cz]);
      const seams = roof.fine(1) ? seamsFrom(0, cd).map((v) => zf - v) : [];
      const cuts = [zf, ...seams, -d];
      const g = GROOVE / 2;
      for (let i = 0; i + 1 < cuts.length; i++) {
        const a = cuts[i] - (i > 0 ? g : 0);
        const b = cuts[i + 1] + (i + 2 < cuts.length ? g : 0);
        roof.add(p.panel, new THREE8.BoxGeometry(w, sk, a - b), [w / 2, h - sk / 2, (a + b) / 2]);
        roof.add(p.panel, new THREE8.BoxGeometry(w, sk, a - b), [w / 2, top + sk / 2, (a + b) / 2]);
      }
      for (const z of seams) {
        if (roof.fine(2))
          for (const sz of [-1, 1]) {
            roof.add(p.panel, new THREE8.BoxGeometry(w - 2e-3, 22e-4, sk), [w / 2, h - sk - 11e-4, z + sz * (g + sk / 2)]);
            roof.add(p.panel, new THREE8.BoxGeometry(w - 2e-3, 22e-4, sk), [w / 2, top + sk + 11e-4, z + sz * (g + sk / 2)]);
          }
        const dy = roof.fine(2) ? 3e-3 : 16e-4;
        roof.add(p.rubber, new THREE8.PlaneGeometry(w - 2e-3, GROOVE + 12e-4).rotateX(-Math.PI / 2), [w / 2, h - dy, z]);
        roof.add(p.rubber, new THREE8.PlaneGeometry(w - 2e-3, GROOVE + 12e-4).rotateX(Math.PI / 2), [w / 2, top + dy, z]);
        if (roof.fine(2)) for (let x = T2 + 0.3; x < w - T2 - 0.1; x += 0.6) camPlug(roof, [x, top, z + 0.045], [-Math.PI / 2, 0, 0]);
      }
      const leg2 = T2 + 0.03;
      const ft = 12e-4;
      const gF = 24e-4;
      const gS = 4e-3;
      const eF = gF + ft;
      const eS = eF + 1e-3;
      roof.at([-eS, h, zf], [0, Math.PI / 2, 0], () => roof.add(p.ss, angleBar(roof, 0.05, leg2, w + 2 * eS, ft, 4e-3, gS)));
      roof.at([w + eS, h, -d], [0, -Math.PI / 2, 0], () => roof.add(p.panel, angleBar(roof, 0.05, leg2, w + 2 * eS, ft, 4e-3, gS)));
      roof.at([0, h, -d - eF], [0, 0, 0], () => roof.add(p.panel, angleBar(roof, 0.05, leg2, cd + 2 * eF, ft, 4e-3, gF)));
      roof.at([w, h, zf + eF], [0, Math.PI, 0], () => roof.add(p.panel, angleBar(roof, 0.05, leg2, cd + 2 * eF, ft, 4e-3, gF)));
    }
    if (k.freezer) {
      s.add(p.ceramic, openBox(w - 2 * T2, T2 - 3e-3, zi - zb, ["py", "ny"]), [w / 2, T2 / 2, (zi + zb) / 2]);
      s.add(p.alu, new THREE8.BoxGeometry(w - 2 * T2, 12e-4, zi - zb), [w / 2, T2 - 6e-4, (zi + zb) / 2]);
    }
    const rig = walkinDoor(s, k, floorY, doorH, p.ss, p.panel);
    const sideX = k.door0 + k.doorW + 0.2;
    const readout2 = s.fine(1) ? liveReadout() : null;
    s.at([sideX, floorY + 1.55, zf], [0, 0, 0], () => {
      s.add(p.plastic, bx(s, 0.11, 0.07, 0.022, 5e-3), [0, 0, 0.011]);
      if (readout2) s.add(readout2.mat, decalFull(0.084, 0.034), [0, 6e-3, 0.0225]);
      else s.add(p.screen, new THREE8.BoxGeometry(0.08, 0.034, 2e-3), [0, 6e-3, 0.022]);
      if (s.fine(2)) for (const x of [-0.03, 0, 0.03]) s.add(p.charcoal, bx(s, 0.016, 8e-3, 3e-3, 1e-3), [x, -0.024, 0.0225]);
    });
    s.at([sideX, floorY + 1.25, zf], [0, 0, 0], () => {
      s.add(p.ssDull, bx(s, 0.07, 0.115, 0.04, 4e-3), [0, 0, 0.02]);
      s.add(p.ss, bx(s, 0.076, 0.12, 4e-3, 2e-3), [0, 0, 0.042]);
      s.add(p.bakelite, bx(s, 0.012, 0.03, 0.014, 3e-3), [0, 8e-3, 0.05], [0.35, 0, 0]);
      s.add(p.ledRed, cyl(s, 6e-3, 4e-3, "z", 12), [0, -0.038, 0.045]);
      if (s.fine(2)) for (const y of [-0.05, 0.05]) screwLite(s, p.ssBright, [0, y, 0.044], 22e-4);
    });
    const vent = (zz, out) => s.at([sideX, floorY + 1.92, zz], [0, out ? 0 : Math.PI, 0], () => {
      s.add(p.hdpe, lathe(s, [[0, 5e-4], [0.06, 5e-4], [0.058, 0.012], [0.05, 0.028], [0, 0.03]], 32), [0, 0, 0], [Math.PI / 2, 0, 0]);
      if (s.fine(1)) for (let i = -2; i <= 2; i++) s.add(p.charcoal, bx(s, 0.07 - Math.abs(i) * 0.012, 5e-3, 4e-3, 15e-4), [0, i * 0.011, 0.029]);
      if (k.freezer && out) s.add(p.ledAmber, cyl(s, 4e-3, 3e-3, "z", 10), [0.04, -0.035, 0.016]);
    });
    vent(zf, true);
    vent(zi, false);
    const strips = [];
    {
      const rail = k.doorW + 0.08;
      const ry = dTop + 0.07;
      const rz = zi - 0.022;
      s.add(p.ssDull, bx(s, rail, 0.04, 0.012, 2e-3), [k.door0 + k.doorW / 2, ry, zi - 64e-4]);
      s.add(p.ssBright, bx(s, rail - 0.012, 0.012, 0.03, 3e-3), [k.door0 + k.doorW / 2, ry - 0.012, rz + 4e-3]);
      if (s.fine(2)) for (const f of [0.08, 0.5, 0.92]) screwLite(s, p.ssBright, [k.door0 - 0.04 + rail * f, ry + 8e-3, zi - 0.012], 3e-3, [Math.PI, 0, 0]);
      const sw = 0.203;
      const n = Math.max(5, Math.round((k.doorW + 0.06) / 0.16));
      const pitch = (k.doorW + 0.06 - sw) / (n - 1);
      const len = ry - 0.02 - floorY - 6e-3;
      const pvc = pvcMaterial();
      for (let i = 0; i < n; i++) {
        const x = k.door0 - 0.03 + sw / 2 + i * pitch;
        const z = rz - i % 2 * 4e-3;
        const name = `pvc_strip_${i}`;
        const j = s.joint(name, [x, ry - 0.02, z]);
        j.add(pvc, bx(j, sw, len, 2e-3, 8e-4), [0, -len / 2, 0]);
        j.add(p.ssBright, bx(j, sw - 0.01, 0.03, 5e-3, 15e-4), [0, -8e-3, i % 2 ? -42e-4 : 42e-4]);
        if (j.fine(2)) for (const sx of [-0.06, 0.06]) j.add(p.ssBright, cyl(j, 4e-3, 95e-4, "z", 8), [sx, -8e-3, i % 2 ? -225e-5 : 225e-5]);
        strips.push(name);
      }
    }
    const units = [];
    for (let u = 0; u < k.units; u++) {
      const cx = w * (u + 1) / (k.units + 1);
      const fans = k.fans;
      const pr = fans > 2 ? 0.18 : 0.165;
      const L2 = fans * (pr * 2 + 0.1) + 0.24;
      const H = 2 * (pr + 0.036) + 0.075;
      const D = 0.5;
      const ox = cx - L2 / 2;
      const oy = top - 0.07 - H;
      const oz = zb + 0.3 + D;
      s.at([ox, oy, oz], [0, 0, 0], () => {
        unitCooler(s, u, fans, k.freezer, fin);
        for (const z of [-0.08, -D + 0.08]) s.add(p.ssDull, new THREE8.BoxGeometry(L2 + 0.02, 0.03, 0.04), [L2 / 2, H + 0.015, z]);
        for (const x of [0.06, L2 - 0.06])
          for (const z of [-0.08, -D + 0.08]) {
            s.add(p.ssDull, new THREE8.CylinderGeometry(48e-4, 48e-4, 0.07, 6, 1, true), [x, H + 0.035, z]);
            s.add(p.ssBright, new THREE8.CylinderGeometry(9e-3, 9e-3, 0.01, 6), [x, H + 0.035, z]);
            s.add(p.ssDull, new THREE8.BoxGeometry(0.06, 5e-3, 0.06), [x, H + 0.0675, z]);
          }
        const ex = L2 + 0.05;
        pipe2(s, p.rubber, [[L2 - 5e-3, H * 0.5, -0.3], [ex, H * 0.5, -0.3], [ex, H + 0.07, -0.3]], 0.019, 0.04, 14);
        pipe2(s, p.copper, [[L2 - 5e-3, H * 0.38, -0.36], [ex + 0.01, H * 0.38, -0.36], [ex + 0.01, H + 0.07, -0.36]], 48e-4, 0.02, 8);
        pipe2(s, p.ssDull, [[L2 + 0.05, H * 0.55, -0.12], [L2 + 0.07, H * 0.55, -0.12], [L2 + 0.07, H + 0.07, -0.12]], 9e-3, 0.03, 8);
        const dm = k.freezer ? p.copper : p.hdpe;
        pipe2(s, dm, [[L2 - 0.06, 0, -D / 2], [L2 - 0.06, -0.06, -D / 2], [L2 - 0.06, -0.06, -D - 0.27], [L2 - 0.06, -0.5, -D - 0.27], [L2 - 0.06, -0.5, -D - 0.3]], 0.0127, 0.04, 12);
        if (k.freezer && s.fine(2)) {
          const pts = [];
          for (let i = 0; i <= 60; i++) {
            const a = i * 0.9;
            pts.push([L2 - 0.06 + Math.cos(a) * 0.0135, -0.08 - i * 68e-4, -D - 0.27 + Math.sin(a) * 0.0135]);
          }
          s.add(p.charcoal, bar(s, pts, 18e-4, 4e-3, 5));
        }
        s.add(p.ssBright, cyl(s, 0.025, 6e-3, "z", 16), [L2 - 0.06, -0.5, -D - 0.297]);
      });
      units.push({ x: ox, L: L2, H, D });
      roof.add(p.rubber, cyl(roof, 0.045, 0.05, "y", 20, 0.03), [ox + L2 + 0.06, h + 0.025, zb + 0.3 + D - 0.3]);
    }
    const cu = { x: Math.min(w - 1.05, w / 2 + 0.15), z: -d + 0.72 };
    roof.at([cu.x, h, cu.z], [0, 0, 0], () => condensingUnit(roof, fin === null ? p.alu : p.alu));
    for (const un of units) {
      const bx0 = un.x + un.L + 0.06;
      const bz0 = zb + 0.3 + un.D - 0.3;
      const yr = h + 0.07;
      pipe2(roof, p.rubber, [[bx0, h + 0.03, bz0], [bx0, yr, bz0], [cu.x + 0.1, yr, bz0], [cu.x + 0.1, yr, cu.z + 0.03], [cu.x + 0.1, h + 0.4, cu.z + 0.03]], 0.019, 0.05, 14);
      pipe2(roof, p.copper, [[bx0 + 0.01, h + 0.03, bz0 - 0.06], [bx0 + 0.01, yr - 0.02, bz0 - 0.06], [cu.x + 0.22, yr - 0.02, bz0 - 0.06], [cu.x + 0.22, yr - 0.02, cu.z + 0.03], [cu.x + 0.22, h + 0.4, cu.z + 0.03]], 48e-4, 0.03, 8);
    }
    {
      const lz = (zi + zb) / 2 + 0.25;
      const ll = Math.min(1.22, (zi - zb) * 0.45);
      roof.add(p.poly, bx(roof, 0.1, 0.05, ll, 8e-3), [w / 2, top - 0.025, lz]);
      if (roof.detail > 0) {
        const lens2 = new THREE8.CylinderGeometry(0.045, 0.045, ll - 0.04, roof.seg(20, 6), 1, false, Math.PI / 2, Math.PI);
        lens2.rotateX(Math.PI / 2);
        roof.add(p.ledWhite, lens2, [w / 2, top - 0.05, lz]);
        if (roof.fine(2)) for (let i = 0; i < 6; i++) roof.add(p.ssBright, bx(roof, 0.1, 0.012, 0.016, 2e-3), [w / 2, top - 0.052, lz - ll / 2 + 0.07 + i * (ll - 0.14) / 5], [0, 0, 0]);
        for (const sz of [-1, 1]) roof.add(p.poly, bx(roof, 0.096, 0.09, 0.02, 6e-3), [w / 2, top - 0.05, lz + sz * (ll - 0.02) / 2]);
      }
    }
    const Ds = w < 2.7 ? 0.457 : 0.61;
    const run = zi - 0.06 - (k.back ? zb + BACK_SHELF.gap + BACK_SHELF.D + 0.52 : zb + 0.03);
    if (k.back) for (const x of BACK_SHELF.x0) s.at([x, floorY, zb + BACK_SHELF.gap + BACK_SHELF.D], [0, 0, 0], () => wireShelving(s, BACK_SHELF.L, BACK_SHELF.D, BACK_SHELF.H, { grooves: false, lite: true, tiers: [...BACK_SHELF.tiers] }));
    const lens = [];
    {
      let left = run;
      for (const L2 of [1.219, 1.219, 1.219, 0.914, 0.762, 0.61]) if (L2 <= left + 1e-3 && lens.length < (w > 2.7 ? 2 : 3)) {
        lens.push(L2);
        left -= L2 + 0.01;
      }
    }
    let z0 = zi - 0.06;
    lens.forEach((L2, i) => {
      s.at([T2 + 0.012 + Ds, floorY, z0], [0, Math.PI / 2, 0], () => wireShelving(s, L2, Ds, 1.88, { grooves: false, lite: true, stock: null, fill: w > 2.7 ? 0.4 : 0.55, seed: 101 + i, cartons: !k.back }));
      wallR.at([w - T2 - 0.012 - Ds, floorY, z0 - L2], [0, -Math.PI / 2, 0], () => wireShelving(wallR, L2, Ds, 1.88, { grooves: false, lite: true, stock: null, fill: w > 2.7 ? 0.35 : 0.5, seed: 201 + i, cartons: !k.back }));
      z0 -= L2 + 0.01;
    });
    return (b) => {
      const J = (n) => b.joints.get(n);
      const door = J("cam_lift_door");
      const door0 = door ? door.position.clone() : new THREE8.Vector3();
      const body = J("closer_body");
      const rod3 = J("closer_rod");
      const evapFans = [];
      for (let u = 0; u < k.units; u++) for (let i = 0; i < k.fans; i++) {
        const f = J(`evap_fan_${u}_${i}`);
        if (f) evapFans.push(f);
      }
      const condFan = J("cond_fan");
      const stripJ = strips.map((n) => J(n)).filter((x) => !!x);
      const frostJ = Array.from({ length: k.units }, (_, u) => J(`part_frost_${u}`));
      let open = 0;
      let sway = 0;
      let spin = 0;
      let cut = false;
      let roofOff = false;
      const eu = new THREE8.Euler();
      const q = new THREE8.Quaternion();
      const setDoor = (f) => {
        open = Math.max(0, Math.min(1, f));
        const th = open * 1.92;
        turnJoint(door, "y", -th);
        if (door) door.position.set(door0.x, door0.y + 0.024 * (th / Math.PI), door0.z);
        const Bx = rig.hx + rig.bx * Math.cos(th) - rig.bz * Math.sin(th);
        const Bz = rig.hz + rig.bx * Math.sin(th) + rig.bz * Math.cos(th);
        const dx = Bx - rig.ax;
        const dz = Bz - rig.az;
        turnJoint(body, "y", Math.atan2(dz, -dx));
        slideJoint(rod3, "x", -(Math.hypot(dx, dz) - rig.rod0), [0, 0, 0]);
      };
      const setStrips = (t) => {
        stripJ.forEach((j, i) => {
          const a = -sway * (0.07 + 0.035 * Math.sin(1.9 * t + i * 1.7) + 0.02 * Math.sin(3.3 * t + i * 0.6));
          const part = sway * 0.035 * Math.sin(1.1 * t + i * 2.3) * (i % 2 ? 1 : -1);
          const twist = sway * 0.12 * Math.sin(1.4 * t + i);
          q.setFromEuler(eu.set(a, twist, part));
          const rest = j.userData.rest;
          if (rest) j.quaternion.copy(rest).multiply(q);
          else j.quaternion.copy(q);
        });
      };
      const vis = () => {
        const r = J("part_roof");
        if (r) r.visible = !(cut || roofOff);
        for (const n of ["part_wall_right", "part_front_right"]) {
          const g = J(n);
          if (g) g.visible = !cut;
        }
      };
      const setFrostAll = (f) => {
        setFrost(fin, f);
        const crust = Math.max(0, (f - 0.5) / 0.5);
        for (const g of frostJ) if (g) {
          g.visible = crust > 0.01;
          g.scale.set(1, 1, Math.max(0.01, crust));
        }
      };
      setFrostAll(0);
      readout2?.set(k.freezer ? -20 : 3);
      const hooks = {
        open: setDoor,
        set: (name, v) => {
          if (name === "door") setDoor(v);
          else if (name === "frost") setFrostAll(v);
          else if (name === "cutaway") {
            cut = v > 0.5;
            vis();
          } else if (name === "roof") {
            roofOff = v > 0.5;
            vis();
          } else if (name === "temp") readout2?.set(v);
        },
        tick: (t, dt, load) => {
          spin += dt * Math.PI * 2 * 5 * Math.max(0, Math.min(1, load));
          for (const f of evapFans) turnJoint(f, "z", -spin);
          turnJoint(condFan, "z", -spin * 0.8);
          sway += (open - sway) * (1 - Math.exp(-dt / 0.5));
          setStrips(t);
        }
      };
      return hooks;
    };
  };
}
var PLUG = 0.034;
var SEAL = 0.0125;
function doorGasket(s, w, h, r = 0.01, gw = 0.019) {
  if (s.detail === 0) return;
  const dp = SEAL;
  const prof = s.fine(2) ? [[3e-3, 0], [gw - 6e-3, 0], [gw - 3e-3, 4e-3], [gw + 1e-3, dp - 4e-3], [gw - 1e-3, dp], [1e-3, dp], [-1e-3, dp - 4e-3], [2e-3, 5e-3], [3e-3, 0]] : [[2e-3, 0], [gw - 4e-3, 0], [gw, dp], [0, dp], [2e-3, 0]];
  const rings = prof.map(([o, y]) => ({ w: w + 2 * o, d: h + 2 * o, r: r + o, y }));
  s.add(palette().gasket, loft(s, rings, 0, 0, s.fine(2) ? 3 : 1), [0, 0, 8e-4], [-Math.PI / 2, 0, 0]);
}
function cabDoor(j, o) {
  const p = palette();
  const { w, h, t, side } = o;
  const X = (x) => side * x;
  const cx = X(w / 2 - o.inset);
  const hx = X(w - o.inset - (o.hx ?? 0.035));
  const hy = o.hy ?? 0;
  j.add(p.ss, bx(j, w, h, t, 5e-3), [cx, 0, 0]);
  if (j.detail === 0) {
    if (o.handle === "bar") j.add(p.ssBright, new THREE8.BoxGeometry(0.02, o.hl, 0.026), [hx, hy, t / 2 + 0.013]);
    return;
  }
  const pd = 0.022;
  j.add(p.ssDull, bx(j, w - 2 * PLUG, h - 2 * PLUG, pd + 4e-3, 6e-3), [cx, 0, -t / 2 - pd / 2 + 2e-3]);
  j.at([cx, 0, -t / 2], [0, 0, 0], () => doorGasket(j, w - 2 * PLUG + 4e-3, h - 2 * PLUG + 4e-3));
  if (o.handle === "bar") {
    const off = 0.028;
    const r = 95e-4;
    const [y0, y1] = [hy - o.hl / 2, hy + o.hl / 2];
    pipe2(j, p.ssBright, [[hx, y0, t / 2], [hx, y0, t / 2 + off], [hx, y1, t / 2 + off], [hx, y1, t / 2]], r, 0.016, 14);
    for (const y of [y0, y1]) j.add(p.ssBright, cyl(j, r * 1.6, 5e-3, "z", 20), [hx, y, t / 2 + 25e-4]);
    if (o.lock && j.fine(2)) {
      const ly = y0 - 0.055;
      j.add(p.ssBright, cyl(j, 0.0105, 6e-3, "z", 20), [hx, ly, t / 2 + 3e-3]);
      j.add(p.charcoal, new THREE8.BoxGeometry(18e-4, 9e-3, 8e-4), [hx, ly, t / 2 + 64e-4]);
    }
  } else {
    const sh = new THREE8.Shape([[0, -0.042], [4e-3, -0.042], [4e-3, -5e-3], [0.02, -5e-3], [0.02, -0.018], [0.024, -0.018], [0.024, 0], [0, 0]].map(([a, b]) => new THREE8.Vector2(a, b)));
    j.add(p.ssBright, plate(j, sh, o.hl), [cx + o.hl / 2, h / 2 - 4e-3, t / 2], [0, -Math.PI / 2, 0]);
  }
  for (const sy of [-1, 1]) {
    j.add(p.ssBright, bx(j, 0.05, 4e-3, 0.03, 12e-4), [X(0.015), sy * (h / 2 + 2e-3), 0]);
    j.add(p.ssBright, cyl(j, 55e-4, 0.012, "y", 12), [0, sy * (h / 2 + 6e-3), 0]);
  }
}
function hingeBrackets(s, px, side, y0, y1, pz, zf, roof) {
  const p = palette();
  const L2 = pz - zf + 0.014;
  const x = px + side * 8e-3;
  for (const [y, sy] of [[y1, 1], [y0, -1]]) {
    if (sy > 0 && roof !== void 0) {
      const hb = roof - (y + 8e-3);
      s.add(p.ssBright, bx(s, 0.046, hb, L2, 15e-4), [x, y + 8e-3 + hb / 2, zf + L2 / 2]);
      continue;
    }
    s.add(p.ssBright, bx(s, 0.046, 7e-3, L2, 15e-4), [x, y + sy * 0.0115, zf + L2 / 2]);
    s.add(p.ssBright, bx(s, 0.046, 0.016, 3e-3, 1e-3), [x, y + sy * 0.016, zf + 15e-4]);
    if (s.fine(2)) for (const dx of [-0.013, 0.013]) screwLite(s, p.ss, [x + dx, y + sy * 0.016, zf + 3e-3], 22e-4);
  }
}
function planDoors(w, names, pinX, inset, gap = 6e-3) {
  if (names.length === 1) return [{ name: names[0], side: 1, px: pinX, xa: pinX - inset, w: w - 2 * (pinX - inset) }];
  const dw = w / 2 - gap / 2 - (pinX - inset);
  return [
    { name: names[0], side: 1, px: pinX, xa: pinX - inset, w: dw },
    { name: names[1], side: -1, px: w - pinX, xa: w - pinX + inset - dw, w: dw }
  ];
}
function openingOf(o, y0, y1) {
  const k = PLUG - 3e-3;
  return [o.xa + k, o.xa + o.w - k, y0 + k, y1 - k];
}
function cabBody(s, o) {
  const p = palette();
  const { w, d, y0, y1, zf } = o;
  const t = 12e-4;
  const H = y1 - y0;
  const zs = zf - 15e-4;
  const sd = d + zs;
  const zc = -d + sd / 2;
  for (const x of [t / 2, w - t / 2]) s.add(p.ss, bx(s, t, H, sd, 5e-4), [x, y0 + H / 2, zc]);
  if (o.top ?? true) s.add(p.ss, bx(s, w - 2 * t, t, sd, 5e-4), [w / 2, y1 - t / 2, zc]);
  s.add(p.ssDull, new THREE8.BoxGeometry(w - 2 * t, t, sd), [w / 2, y0 + t / 2, zc]);
  s.add(p.alu, new THREE8.BoxGeometry(w - 2 * t, H - 2 * t, t), [w / 2, y0 + H / 2, -d + t / 2]);
  const ff = roundRect(w, H, 15e-4, w / 2, y0 + H / 2);
  for (const [a, b, c, e] of o.openings) ff.holes.push(rectPath(new THREE8.Path(), b - a, e - c, 2e-3, (a + b) / 2, (c + e) / 2, true));
  s.add(p.ss, plate(s, ff, 15e-4), [0, 0, zs]);
  const bd = 0.045;
  const zl = zs - bd;
  const zm = zs - bd / 2;
  for (const [a, b, c, e] of o.openings) {
    for (const y of [c + 1e-3, e - 1e-3]) s.add(p.plastic, new THREE8.BoxGeometry(b - a, 2e-3, bd), [(a + b) / 2, y, zm]);
    for (const x of [a + 1e-3, b - 1e-3]) s.add(p.plastic, new THREE8.BoxGeometry(2e-3, e - c - 4e-3, bd), [x, (c + e) / 2, zm]);
  }
  const cav = {
    x0: Math.min(...o.openings.map((q) => q[0])),
    x1: Math.max(...o.openings.map((q) => q[1])),
    y0: Math.min(...o.openings.map((q) => q[2])),
    y1: Math.max(...o.openings.map((q) => q[3])),
    zb: -d + 0.055,
    zl
  };
  const ld = cav.zl - cav.zb;
  const lz = (cav.zl + cav.zb) / 2;
  const lw = cav.x1 - cav.x0;
  const lh = cav.y1 - cav.y0;
  for (const x of [cav.x0 - t / 2, cav.x1 + t / 2]) s.add(p.ssDull, new THREE8.BoxGeometry(t, lh + 2 * t, ld), [x, cav.y0 + lh / 2, lz]);
  for (const y of [cav.y0 - t / 2, cav.y1 + t / 2]) s.add(p.ssDull, new THREE8.BoxGeometry(lw, t, ld), [cav.x0 + lw / 2, y, lz]);
  s.add(p.ssDull, new THREE8.BoxGeometry(lw + 2 * t, lh + 2 * t, t), [cav.x0 + lw / 2, cav.y0 + lh / 2, cav.zb - t / 2]);
  const ops = [...o.openings].sort((a, b) => a[0] - b[0]);
  for (let i = 0; i + 1 < ops.length; i++) {
    const a = ops[i][1];
    const b = ops[i + 1][0];
    if (b - a > 0.01) s.add(p.ssDull, new THREE8.BoxGeometry(b - a, lh, t), [(a + b) / 2, cav.y0 + lh / 2, zl - t / 2]);
  }
  return cav;
}
function pilaster(s, y0, h) {
  const p = palette();
  s.add(p.ss, new THREE8.BoxGeometry(0.022, h, 5e-3), [0, y0 + h / 2, 25e-4]);
  if (!s.fine(2)) return;
  for (let y = y0 + 0.02; y < y0 + h - 0.02; y += 0.0254) s.add(p.charcoal, new THREE8.PlaneGeometry(45e-4, 0.013), [0, y, 56e-4]);
}
function epoxyShelf(s, w, d) {
  const p = palette();
  const m = p.poly;
  if (s.detail === 0) {
    s.add(m, new THREE8.BoxGeometry(w, 6e-3, d), [0, -3e-3, 0]);
    return;
  }
  const fine = s.fine(2);
  const fr = 3e-3;
  const wr = 21e-4;
  const rad = fine ? 8 : 4;
  for (const z of [d / 2 - fr, -d / 2 + fr]) wire2(s, m, [-w / 2, -fr, z], [w / 2, -fr, z], fr, rad);
  for (const x of [w / 2 - fr, -w / 2 + fr]) wire2(s, m, [x, -fr, -d / 2 + 2 * fr], [x, -fr, d / 2 - 2 * fr], fr, rad);
  const n = Math.max(3, Math.round((w - 0.02) / (fine ? 0.0254 : 0.076)));
  for (let i = 1; i < n; i++) {
    const x = -w / 2 + i * w / n;
    wire2(s, m, [x, -wr, -d / 2 + fr], [x, -wr, d / 2 - fr], wr, fine ? 6 : 3);
  }
  for (const z of [-d / 4, d / 4]) wire2(s, m, [-w / 2 + fr, -2 * wr - 25e-4, z], [w / 2 - fr, -2 * wr - 25e-4, z], 25e-4, fine ? 6 : 3);
}
function cabShelves(s, c, sections, tiers, top) {
  const zf = c.zl - 0.035;
  const zb = c.zb + 0.03;
  const ph = top - c.y0 - 0.01;
  for (const z of [zf, zb]) {
    s.at([c.x0, 0, z], [0, Math.PI / 2, 0], () => pilaster(s, c.y0 + 5e-3, ph));
    s.at([c.x1, 0, z], [0, -Math.PI / 2, 0], () => pilaster(s, c.y0 + 5e-3, ph));
    for (let i = 0; i + 1 < sections.length; i++) {
      const xm = (sections[i][1] + sections[i + 1][0]) / 2;
      s.add(palette().ss, new THREE8.BoxGeometry(0.012, ph, 0.024), [xm, c.y0 + 5e-3 + ph / 2, z]);
    }
  }
  for (const [a, b] of sections)
    for (const y of tiers) {
      s.at([(a + b) / 2, y, (zf + zb) / 2], [0, 0, 0], () => epoxyShelf(s, b - a - 0.014, zf - zb + 0.03));
      if (s.fine(2))
        for (const x of [a + 8e-3, b - 8e-3]) for (const z of [zf, zb]) s.add(palette().ssBright, new THREE8.BoxGeometry(8e-3, 0.016, 0.02), [x, y - 0.012, z + (z === zf ? -0.012 : 0.012)]);
    }
}
function cabEvaporator(s, L2, H, D, fans, name) {
  const p = palette();
  const fr = Math.min(0.085, H / 2 - 0.018);
  const fx = (i) => L2 * (i + 0.5) / fans;
  if (s.detail > 0) {
    const sh = roundRect(L2, H, 3e-3);
    for (let i = 0; i < fans; i++) sh.holes.push(circleHoleCW(fx(i) - L2 / 2, 0, fr + 5e-3));
    s.add(p.ss, plate(s, sh, 12e-4), [L2 / 2, -H / 2, -12e-4]);
  } else s.add(p.ss, new THREE8.BoxGeometry(L2, H, 2e-3), [L2 / 2, -H / 2, -1e-3]);
  s.add(p.ss, new THREE8.BoxGeometry(L2, 12e-4, D), [L2 / 2, -H + 6e-4, -D / 2]);
  for (const x of [6e-4, L2 - 6e-4]) s.add(p.ss, new THREE8.BoxGeometry(12e-4, H - 12e-4, D), [x, -H / 2 + 6e-4, -D / 2]);
  if (s.detail === 0) return;
  if (s.fine(2)) {
    for (let i = 0; i < fans; i++) s.at([fx(i) - fr - 0.03, -H + 6e-3, -D + 0.07], [0, 0, 0], () => finCoil(s, p.alu, 2 * fr + 0.06, H - 0.02, 0.05, 6, false));
    for (let x = 0.03; x < L2 - 0.04; x += 0.03) s.add(p.charcoal, new THREE8.PlaneGeometry(0.016, 0.05).rotateX(Math.PI / 2), [x + 8e-3, -H - 6e-4, -D + 0.045]);
  }
  for (let i = 0; i < fans; i++) {
    const x = fx(i);
    const fj = s.joint(name(i), [x, -H / 2, -0.022]);
    if (s.fine(2)) {
      s.add(p.charcoal, cyl(s, 0.03, 0.05, "z", 20), [x, -H / 2, -0.07]);
      axialFan(fj, p.alu, p.ssDull, fr - 6e-3, 4);
    } else s.add(p.charcoal, new THREE8.CircleGeometry(fr, 10), [x, -H / 2, -0.03]);
    s.at([x, -H / 2, 2e-3], [0, 0, 0], () => fanGuard(s, p.chrome, fr + 4e-3, 8e-3, 11e-4));
  }
}
function grilleCondenser(s, gx, x1, y0, y1, zg, fanName, cwMax) {
  const p = palette();
  const gw = x1 - gx;
  const H = y1 - y0;
  s.at([gx + gw / 2, y0 + H / 2, zg], [0, 0, 0], () => louvres3(s, p.ss, gw, H, s.fine(1) ? Math.max(3, Math.round(H / 0.018)) : 3, 0.014));
  const cw = Math.min(cwMax, gw - 0.06);
  const ch = H - 0.024;
  const cx0 = x1 - 0.03 - cw;
  const zc0 = zg - 0.024;
  if (s.detail === 0) {
    s.add(p.charcoal, new THREE8.BoxGeometry(gw - 0.01, H - 0.01, 2e-3), [gx + gw / 2, y0 + H / 2, zg - 0.03]);
    return { cx0, zc0 };
  }
  s.at([cx0, y0 + 0.012, zc0], [0, 0, 0], () => finCoil(s, p.alu, cw, ch, 0.032, 12, true));
  const zs = zc0 - 0.032;
  const zp = zs - 0.026;
  const fr = Math.min(0.08, ch / 2 - 6e-3);
  for (const y of [y0 + 0.012, y0 + 0.012 + ch]) s.add(p.charcoal, new THREE8.BoxGeometry(cw, 1e-3, zs - zp), [cx0 + cw / 2, y, (zs + zp) / 2]);
  for (const x of [cx0, cx0 + cw]) s.add(p.charcoal, new THREE8.BoxGeometry(1e-3, ch, zs - zp), [x, y0 + 0.012 + ch / 2, (zs + zp) / 2]);
  const fx = cx0 + cw / 2;
  const fy = y0 + 0.012 + ch / 2;
  const sh = roundRect(cw, ch, 2e-3);
  sh.holes.push(circleHoleCW(0, 0, fr + 5e-3));
  s.add(p.charcoal, plate(s, sh, 12e-4), [fx, fy, zp - 12e-4]);
  const fj = s.joint(fanName, [fx, fy, zp - 0.014], [0, Math.PI, 0]);
  axialFan(fj, p.enamel, p.enamel, fr - 4e-3, 4);
  if (s.fine(2)) {
    s.add(p.charcoal, cyl(s, 0.028, 0.045, "z", 20), [fx, fy, zp - 0.05]);
    s.at([fx, fy, zp - 0.076], [0, Math.PI, 0], () => fanGuard(s, p.enamel, fr + 4e-3, 5e-3, 12e-4));
  }
  return { cx0, zc0 };
}
function topCondenser(s, w, d, y0, y1, zg, zf, gx, fanName, bezel) {
  const p = palette();
  const H = y1 - y0;
  const t = 12e-4;
  const L2 = d + zg;
  const zc = -d + L2 / 2;
  s.add(p.ss, bx(s, w, t, L2, 5e-4), [w / 2, y1 - t / 2, zc]);
  for (const x of [t / 2, w - t / 2]) s.add(p.ss, bx(s, t, H - t, L2, 5e-4), [x, y0 + (H - t) / 2, zc]);
  s.add(p.ss, new THREE8.BoxGeometry(w - 2 * t, t, zg - zf), [w / 2, y0 + t / 2, (zg + zf) / 2]);
  s.add(p.ss, bx(s, gx - t, H - t, 12e-4, 5e-4), [t + (gx - t) / 2, y0 + (H - t) / 2, zg - 6e-4]);
  s.at([gx / 2, y0 + H / 2, zg], [0, 0, 0], bezel);
  const { cx0, zc0 } = grilleCondenser(s, gx, w - t, y0 + t, y1 - t, zg, fanName, 0.42);
  if (s.detail === 0) return;
  const cr = 0.058;
  const ch = (H - 0.016) / 1.12;
  const cpx = Math.max(gx * 0.5, (t + cx0) / 2);
  const cpz = -d * 0.55;
  s.at([cpx, y0, cpz], [0, 0, 0], () => compressor(s, cr, ch));
  const dy = y0 + ch * 1.12;
  pipe2(s, p.copper, [[cpx + cr * 0.9, dy, cpz - cr * 0.3], [cx0 - 0.03, dy, cpz - cr * 0.3], [cx0 - 0.03, dy, zc0 - 0.016], [cx0 - 0.012, dy, zc0 - 0.016]], 48e-4, 0.02, 8);
  const lx = cx0 - 0.055;
  const ly = y0 + 0.028;
  pipe2(s, p.copper, [[cx0 - 0.012, ly, zc0 - 0.016], [lx, ly, zc0 - 0.016], [lx, ly, zc0 - 0.07]], 32e-4, 0.015, 8);
  s.add(p.copper, cyl(s, 0.0135, 0.1, "z", 16), [lx, ly, zc0 - 0.12]);
  pipe2(s, p.copper, [[lx, ly, zc0 - 0.17], [lx, ly, -d * 0.85], [lx, y0 - 0.02, -d * 0.85]], 32e-4, 0.015, 8);
  const sx = cpx - cr * 1.1;
  const sy = y0 + ch * 0.95;
  const sz = cpz + cr;
  pipe2(s, p.copper, [[sx, sy, sz], [sx, sy, sz + 0.06]], 64e-4, 0.02, 10);
  pipe2(s, p.rubber, [[sx, sy, sz + 0.03], [sx, sy, sz + 0.09], [sx, y0 - 0.02, sz + 0.09]], 0.0115, 0.025, 12);
  s.add(p.charcoal, bx(s, 0.09, 0.08, 0.06, 3e-3), [t + 0.046, y0 + 0.05, -d + 0.1]);
  if (s.fine(2)) pipe2(s, p.plastic, [[t + 0.09, y0 + 0.05, -d + 0.1], [cpx - 0.01, y0 + 0.05, -d + 0.1], [cpx, y0 + ch * 0.5, cpz + cr * 0.95 + 0.02]], 4e-3, 0.03, 6);
}
function kickCondenser(s, w, d, y0, y1, zg, gx, cx, fanName, bezel) {
  const p = palette();
  const H = y1 - y0;
  const t = 12e-4;
  const L2 = d + zg;
  const zc = -d + L2 / 2;
  for (const x of [t / 2, w - t / 2]) s.add(p.ss, bx(s, t, H, L2, 5e-4), [x, y0 + H / 2, zc]);
  s.add(p.ssDull, new THREE8.BoxGeometry(w - 2 * t, t, L2 - 14e-4), [w / 2, y0 + t / 2, zc - 7e-4]);
  s.add(p.alu, new THREE8.BoxGeometry(w - 2 * t, H - t, t), [w / 2, y0 + (H + t) / 2, -d + t / 2]);
  s.add(p.ss, bx(s, gx - t, H, 12e-4, 5e-4), [t + (gx - t) / 2, y0 + H / 2, zg - 6e-4]);
  s.at([gx / 2, y0 + H / 2, zg], [0, 0, 0], bezel);
  const { cx0, zc0 } = grilleCondenser(s, gx, w - t, y0 + t, y1, zg, fanName, 0.42);
  if (!s.fine(2)) return;
  const cr = 0.055;
  const cz = -d + 0.16;
  s.at([cx, y0 + t, cz], [0, 0, 0], () => compressor(s, cr, 0.15, 18));
  pipe2(s, p.copper, [[cx + cr * 0.9, y0 + 0.168, cz - cr * 0.3], [cx + cr * 0.9, y0 + 0.168, cz + 0.1], [cx0 + 0.3, y0 + 0.07, zc0 - 0.05], [cx0 + 0.02, y0 + 0.07, zc0 - 0.016], [cx0 - 0.012, y0 + 0.07, zc0 - 0.016]], 48e-4, 0.02, 8);
}
function leg6(s, x, z, yb) {
  const p = palette();
  if (s.detail === 0) {
    s.add(p.ss, new THREE8.CylinderGeometry(0.02, 0.02, yb, 6), [x, yb / 2, z]);
    return;
  }
  if (s.fine(2)) roundLeg(s, p.ss, x, z, 0, yb, 0.0195);
  else {
    s.add(p.ss, new THREE8.CylinderGeometry(0.0195, 0.0195, yb - 0.06, 8, 1, true), [x, (yb + 0.06) / 2, z]);
    s.add(p.ss, new THREE8.CylinderGeometry(0.015, 0.02, 0.06, 8), [x, 0.03, z]);
  }
  s.add(p.ssDull, bx(s, 0.07, 6e-3, 0.07, 2e-3), [x, yb - 35e-4, z]);
}
function rocker(s, at) {
  const p = palette();
  s.add(p.plastic, bx(s, 0.024, 0.034, 6e-3, 2e-3), [at[0], at[1], at[2] + 3e-3]);
  s.add(p.bakelite, bx(s, 0.016, 0.026, 8e-3, 3e-3), [at[0], at[1], at[2] + 6e-3], [0.18, 0, 0]);
  if (s.fine(1)) s.add(p.ledGreen, new THREE8.PlaneGeometry(8e-3, 4e-3), [at[0], at[1] + 8e-3, at[2] + 0.0111]);
}
function cabHooks(b, doors, max, fans, readout2, temp) {
  const dj = doors.map((o) => ({ j: b.joints.get(o.name), side: o.side, name: o.name }));
  const fj = fans.map(([n, k]) => [b.joints.get(n), k]);
  let spin = 0;
  const setDoor = (i, f) => {
    const o = dj[i];
    if (o) turnJoint(o.j, "y", -o.side * Math.max(0, Math.min(1, f)) * max);
  };
  readout2?.set(temp);
  return {
    setDoor,
    open: (f) => dj.forEach((_, i) => setDoor(i, f)),
    set: (name, v) => {
      if (name === "door") dj.forEach((_, i) => setDoor(i, v));
      else if (name === "temp") readout2?.set(v);
      else {
        const i = dj.findIndex((o) => o.name === name);
        if (i >= 0) setDoor(i, v);
      }
    },
    tick: (_t, dt, load) => {
      spin += dt * Math.PI * 2 * 5 * Math.max(0, Math.min(1, load));
      for (const [f, k] of fj) turnJoint(f, "z", -spin * k);
    }
  };
}
function sweepX2(pts, len) {
  const pos = [];
  const idx = [];
  for (const [z, y] of pts) pos.push(-len / 2, y, z, len / 2, y, z);
  for (let i = 0; i + 1 < pts.length; i++) {
    const a = 2 * i;
    idx.push(a, a + 2, a + 1, a + 1, a + 2, a + 3);
  }
  const g = new THREE8.BufferGeometry();
  g.setAttribute("position", new THREE8.Float32BufferAttribute(pos, 3));
  g.setIndex(idx);
  g.computeVertexNormals();
  return g;
}
function quad2(a, c, b, n) {
  const out = [];
  for (let i = 0; i <= n; i++) {
    const t = i / n;
    const u = 1 - t;
    out.push([u * u * a[0] + 2 * u * t * c[0] + t * t * b[0], u * u * a[1] + 2 * u * t * c[1] + t * t * b[1]]);
  }
  return out;
}
function capX(pts, face) {
  const g = new THREE8.ShapeGeometry(new THREE8.Shape(pts.map(([z, y]) => new THREE8.Vector2(z, y))));
  g.rotateY(-Math.PI / 2);
  if (face > 0) {
    const ix = g.index.array;
    for (let i = 0; i < ix.length; i += 3) {
      const tmp = ix[i + 1];
      ix[i + 1] = ix[i + 2];
      ix[i + 2] = tmp;
    }
    const n = g.attributes.normal;
    for (let i = 0; i < n.count; i++) n.setX(i, -n.getX(i));
  }
  return g;
}
function reachIn(doorsN, freezer) {
  return (s, e) => {
    const p = palette();
    const { w, d, h } = e;
    const yb = 0.152;
    const yt = h - 0.195;
    const dy0 = 0.192;
    const dy1 = yt - 0.025;
    const pinZ = -0.065;
    const t = 0.052;
    const zf = pinZ - t / 2 - SEAL;
    const inset = 0.012;
    const doors = planDoors(w, doorsN === 1 ? ["front_door"] : ["door_left", "door_right"], 0.035, inset);
    const cav = cabBody(s, { w, d, y0: yb, y1: yt, zf, openings: doors.map((o) => openingOf(o, dy0, dy1)) });
    for (const x of [0.065, w - 0.065])
      for (const [z, brake] of [[zf - 0.065, true], [-d + 0.065, false]]) s.at([x, 0, z], [0, 0, 0], () => swivelCaster(s, yb, 0.0635, brake, 0.036));
    for (const o of doors) {
      const j = s.joint(o.name, [o.px, (dy0 + dy1) / 2, pinZ]);
      cabDoor(j, { w: o.w, h: dy1 - dy0, t, side: o.side, inset, handle: "bar", hl: 0.34, hx: 0.032, lock: true });
      hingeBrackets(s, o.px, o.side, dy0, dy1, pinZ, zf);
    }
    const mid = w / 2;
    const sections = doorsN === 1 ? [[cav.x0, cav.x1]] : [[cav.x0, mid - 0.012], [mid + 0.012, cav.x1]];
    const eh = 0.19;
    const ed = 0.3;
    const top = cav.y1 - eh - 0.03;
    const tiers = [0.27, 0.53, 0.79].map((k) => cav.y0 + (top - cav.y0) * k);
    if (s.detail > 0) cabShelves(s, cav, sections, tiers, top);
    else for (const [a, b] of sections) for (const y of tiers.slice(0, 2)) s.add(p.poly, new THREE8.BoxGeometry(b - a - 0.02, 6e-3, cav.zl - cav.zb - 0.06), [(a + b) / 2, y, (cav.zl + cav.zb) / 2]);
    s.at([cav.x0 + 0.025, cav.y1, cav.zb + ed], [0, 0, 0], () => cabEvaporator(s, cav.x1 - cav.x0 - 0.05, eh, ed, doorsN, (i) => `evap_fan_${i}`));
    for (const [a, b] of sections) {
      const x = (a + b) / 2;
      s.add(p.ss, bx(s, 0.3, 0.018, 0.034, 3e-3), [x, cav.y1 - 9e-3, cav.zl - 0.07]);
      if (s.fine(1)) s.add(p.ledWhite, new THREE8.PlaneGeometry(0.28, 0.018).rotateX(Math.PI / 2), [x, cav.y1 - 0.0186, cav.zl - 0.07]);
    }
    s.at([cav.x0 + 6e-4, cav.y1 - 0.32, cav.zl - 0.12], [0, Math.PI / 2, 0], () => dataPlate2(s, 0.08, 0.08));
    const readout2 = s.fine(1) ? liveReadout("#3cff7a") : null;
    topCondenser(s, w, d, yt, h, pinZ + t / 2 - 1e-3, zf, 0.15, "cond_fan", () => {
      s.at([0, 0.025, 0], [0, 0, 0], () => thermometer(s, freezer ? L.frz : L.cool, 0.084, 0.046, readout2?.mat ?? null));
      rocker(s, [0, -0.05, 0]);
    });
    const fans = doors.map((_, i) => [`evap_fan_${i}`, 1]);
    fans.push(["cond_fan", 0.8]);
    return (b) => cabHooks(b, doors, 2.094, fans, readout2, freezer ? -18 : 3);
  };
}
function cove(s, mat, len, r) {
  const sh = new THREE8.Shape();
  sh.moveTo(0, 0);
  sh.lineTo(r, 0);
  sh.absarc(r, r, r, -Math.PI / 2, Math.PI, true);
  sh.lineTo(0, 0);
  s.add(mat, plate(s, sh, len, 0, 6), [0, 0, 0], [0, -Math.PI / 2, 0]);
}
var undercounter = (s, e) => {
  const p = palette();
  const { w, d, h } = e;
  const yc = 0.13;
  const yk = 0.232;
  const yw = h - 0.068;
  const pinZ = -0.065;
  const t = 0.046;
  const zf = pinZ - t / 2 - SEAL;
  const inset = 0.012;
  const dy0 = yk + 3e-3;
  const dy1 = yw - 0.014;
  const doors = planDoors(w, ["door_left", "door_right"], 0.03, inset);
  const cav = cabBody(s, { w, d, y0: yk, y1: yw, zf, openings: doors.map((o) => openingOf(o, dy0, dy1)) });
  for (const o of doors) {
    const j = s.joint(o.name, [o.px, (dy0 + dy1) / 2, pinZ]);
    cabDoor(j, { w: o.w, h: dy1 - dy0, t, side: o.side, inset, handle: "bar", hl: 0.24, hx: 0.037, hy: 0.507 - (dy0 + dy1) / 2 });
    hingeBrackets(s, o.px, o.side, dy0, dy1, pinZ, zf, yw);
  }
  s.add(p.ss, bx(s, w, 0.038, d - 3e-3, 6e-3), [w / 2, yw + 0.019, -d / 2 - 15e-4]);
  s.add(p.ss, bx(s, w, h - yw - 0.036, 0.012, 4e-3), [w / 2, (yw + 0.036 + h) / 2, -d + 6e-3]);
  if (s.fine(1)) s.at([w, yw + 0.038, -d + 0.012], [0, 0, 0], () => cove(s, p.ss, w, 8e-3));
  for (const x of [0.07, w - 0.07])
    for (const [z, brake] of [[zf - 0.06, true], [-d + 0.07, false]]) s.at([x, 0, z], [0, 0, 0], () => swivelCaster(s, yc, 0.05, brake, 0.03));
  const readout2 = s.fine(1) ? liveReadout("#3cff7a") : null;
  const cx = w - 0.22;
  kickCondenser(s, w, d, yc, yk, zf, 0.15, cx, "cond_fan", () => {
    s.at([-0.02, 0, 0], [0, 0, 0], () => thermometer(s, L.cool, 0.07, 0.04, readout2?.mat ?? null));
    rocker(s, [0.05, 0, 0]);
  });
  const dw = cav.x1 - (cx - 0.13);
  s.add(p.ssDull, openBox(dw, 0.075, 0.24, ["ny", "nz", "px"]), [cav.x1 - dw / 2, cav.y0 + 0.0375, cav.zb + 0.12]);
  const mid = w / 2;
  const sections = [[cav.x0, mid - 0.012], [mid + 0.012, cav.x1]];
  const eh = 0.12;
  const ed = 0.2;
  const top = cav.y1 - eh - 0.02;
  if (s.detail > 0) cabShelves(s, cav, sections, [cav.y0 + (top - cav.y0) * 0.52], top);
  s.at([cav.x0 + 0.025, cav.y1, cav.zb + ed], [0, 0, 0], () => cabEvaporator(s, cav.x1 - cav.x0 - 0.05, eh, ed, 1, (i) => `evap_fan_${i}`));
  s.at([cav.x0 + 6e-4, cav.y1 - 0.12, cav.zl - 0.1], [0, Math.PI / 2, 0], () => dataPlate2(s, 0.07, 0.07));
  return (b) => cabHooks(b, doors, 2.007, [["evap_fan_0", 1], ["cond_fan", 0.8]], readout2, 3);
};
var makeline = (s, e) => {
  const p = palette();
  const { w, d } = e;
  const t1 = 12e-4;
  const yc = 0.15;
  const yk = 0.232;
  const yt = 0.911;
  const yr = 0.934;
  const yw = 0.828;
  const yd = 0.975;
  const yn = 0.876;
  const pinZ = -0.06;
  const t = 0.046;
  const zf = pinZ - t / 2 - SEAL;
  const inset = 0.012;
  const dy0 = yk + 3e-3;
  const dy1 = yw - 3e-3 + (PLUG - 3e-3);
  const doors = planDoors(w, ["door_left", "door_right"], 0.03, inset);
  const cav = cabBody(s, { w, d, y0: yk, y1: yt, zf, openings: doors.map((o) => openingOf(o, dy0, dy1)), top: false });
  for (const o of doors) {
    const j = s.joint(o.name, [o.px, (dy0 + dy1) / 2, pinZ]);
    cabDoor(j, { w: o.w, h: dy1 - dy0, t, side: o.side, inset, handle: "lip", hl: 0.5 });
    hingeBrackets(s, o.px, o.side, dy0, dy1, pinZ, zf, yn);
  }
  for (const x of [0.08, w - 0.08])
    for (const [z, brake] of [[zf - 0.07, true], [-d + 0.08, false]]) s.at([x, 0, z], [0, 0, 0], () => swivelCaster(s, yc, 0.0635, brake, 0.036));
  const zr = -0.33;
  s.add(p.ss, new THREE8.BoxGeometry(w, t1, -0.012 - zr), [w / 2, yt - t1 / 2, (zr - 0.012) / 2]);
  s.add(p.ss, bx(s, w, yt - yn, t1, 5e-4), [w / 2, (yt + yn) / 2, -0.0126]);
  s.add(p.ss, new THREE8.BoxGeometry(w, t1, -0.012 - zf), [w / 2, yn + t1 / 2, (zf - 0.012) / 2]);
  for (const x of [t1 / 2, w - t1 / 2]) s.add(p.ss, new THREE8.BoxGeometry(t1, yt - yn, -0.012 - zf), [x, (yt + yn) / 2, (zf - 0.012) / 2]);
  {
    const bw = w - 0.024;
    const bd = 0.3;
    const ch = s.detail > 0 ? 3e-3 : 0;
    const g = new THREE8.ExtrudeGeometry(roundRect(bw - 2 * ch, bd - 2 * ch, 6e-3), {
      depth: 0.019 - 2 * ch,
      bevelEnabled: ch > 0,
      bevelThickness: ch,
      bevelSize: ch,
      bevelSegments: 1,
      curveSegments: s.seg(3, 1)
    });
    g.translate(0, 0, ch);
    g.rotateX(-Math.PI / 2);
    s.add(boardMaterial(), g, [w / 2, yt + 5e-4, -0.016 - bd / 2]);
  }
  const n = 9;
  const pw = 0.176;
  const xw0 = (w - n * pw) / 2 - 3e-3;
  const xw1 = w - xw0;
  const zw0 = -0.3372;
  const zw1 = -0.829;
  const zR = -0.8305;
  s.add(p.ss, bx(s, w, yd - yt, 6e-3, 25e-4), [w / 2, (yt + yd) / 2, zr - 3e-3]);
  s.add(p.ss, bx(s, w, yd - yt, d + zR, 4e-3), [w / 2, (yt + yd) / 2, (zR - d) / 2]);
  for (const x of [t1 / 2, w - t1 / 2]) s.add(p.ss, new THREE8.BoxGeometry(t1, yd - yt, zr - 6e-3 - zR), [x, (yt + yd) / 2, (zr - 6e-3 + zR) / 2]);
  for (const [a, b] of [[t1, xw0], [xw1, w - t1]]) s.add(p.ss, new THREE8.BoxGeometry(b - a, 15e-4, zr - 6e-3 - zR), [(a + b) / 2, yr - 75e-5, (zr - 6e-3 + zR) / 2]);
  const wh = yr - 8e-4 - yw;
  const wd = zw0 - zw1;
  for (const z of [zw0 + t1 / 2, zw1 - t1 / 2]) s.add(p.ssDull, new THREE8.BoxGeometry(xw1 - xw0 + 2 * t1, wh, t1), [w / 2, yw + wh / 2, z]);
  for (const x of [xw0 - t1 / 2, xw1 + t1 / 2]) s.add(p.ssDull, new THREE8.BoxGeometry(t1, wh, wd), [x, yw + wh / 2, (zw0 + zw1) / 2]);
  s.add(p.ssDull, new THREE8.BoxGeometry(xw1 - xw0, t1, wd), [w / 2, yw + t1 / 2, (zw0 + zw1) / 2]);
  const thirds = [T.tomato, T.lettuce, T.onion, T.cheese, T.pepper, T.olive, T.jalapeno, T.cucumber, T.ham];
  const sixths = [T.chicken, T.mushroom, T.corn, T.pickle, T.banana, T.spinach, T.redOnion, T.olive, T.jalapeno];
  const ph = 0.1;
  if (s.detail === 0) s.add(p.ss, new THREE8.BoxGeometry(xw1 - xw0, ph, wd), [w / 2, yr - ph / 2, (zw0 + zw1) / 2]);
  else for (let i = 0; i < n; i++) {
    const x = xw0 + 3e-3 + pw / 2 + i * pw;
    s.at([x, yr - ph + 15e-4, -0.34 - 0.162], [0, 0, 0], () => hotelPan(s, pw - 0.022, 0.324 - 0.022, ph, thirds[i], 0.93, false, 31 + i));
    s.at([x, yr - ph + 15e-4, -0.664 - 0.081], [0, 0, 0], () => hotelPan(s, pw - 0.022, 0.162 - 0.022, ph, sixths[i], 0.9, false, 51 + i));
  }
  const lid = s.joint("flip_lid", [w / 2, 0.974, -0.824]);
  {
    const lw = w - 0.024;
    const k = lid.fine(2) ? 16 : lid.fine(1) ? 6 : 2;
    const outer = quad2([-6e-3, 0.03], [0.24, 0.257], [0.492, 0.032], k);
    const inner = quad2([0.468, 2e-3], [0.24, 0.222], [0.014, 2e-3], k);
    lid.add(p.ss, sweepX2(outer, lw));
    lid.add(p.ssDull, sweepX2(inner, lw));
    lid.add(p.ss, sweepX2([[0.492, 0.032], [0.492, 2e-3], [0.468, 2e-3]], lw));
    lid.add(p.ss, sweepX2([[0.014, 2e-3], [-6e-3, 2e-3], [-6e-3, 0.03]], lw));
    const end = [[-6e-3, 2e-3], ...outer, [0.492, 2e-3]];
    lid.add(p.ss, capX(end, -1), [-lw / 2, 0, 0]);
    lid.add(p.ss, capX(end, 1), [lw / 2, 0, 0]);
    lid.add(p.ssDull, capX(end, 1), [-lw / 2 + 15e-4, 0, 0]);
    lid.add(p.ssDull, capX(end, -1), [lw / 2 - 15e-4, 0, 0]);
    lid.add(p.ssBright, bx(lid, lw * 0.45, 0.012, 0.018, 4e-3), [0, 0.027, 0.5]);
    for (const x of [-0.6, 0, 0.6]) {
      lid.add(p.ssBright, cyl(lid, 6e-3, 0.09, "x", 14), [x, 0, 0]);
      lid.add(p.ssBright, new THREE8.BoxGeometry(0.09, 25e-4, 0.03), [x, 45e-4, 0.012]);
    }
  }
  for (const x of [-0.65, -0.55, 0.55, 0.65, -0.05, 0.05]) s.add(p.ssBright, bx(s, 0.01, 6e-3, 0.02, 1e-3), [w / 2 + x, yd - 4e-3, -0.824 - 4e-3]);
  const readout2 = s.fine(1) ? liveReadout("#3cff7a") : null;
  const cx = w - 0.25;
  kickCondenser(s, w, d, yc, yk, zf, 0.15, cx, "cond_fan", () => {
    s.at([-0.02, -4e-3, 0], [0, 0, 0], () => thermometer(s, L.cool, 0.066, 0.038, readout2?.mat ?? null));
    rocker(s, [0.05, -4e-3, 0]);
  });
  const dw = cav.x1 - (cx - 0.13);
  s.add(p.ssDull, openBox(dw, 0.07, 0.24, ["ny", "nz", "px"]), [cav.x1 - dw / 2, cav.y0 + 0.035, cav.zb + 0.12]);
  const mid = w / 2;
  const sections = [[cav.x0, mid - 0.012], [mid + 0.012, cav.x1]];
  const eh = 0.12;
  const ed = 0.2;
  const ceil = cav.y1;
  const top = ceil - eh - 0.02;
  if (s.detail > 0) cabShelves(s, cav, sections, [cav.y0 + (top - cav.y0) * 0.52], top);
  s.at([cav.x0 + 0.025, ceil, cav.zb + ed], [0, 0, 0], () => cabEvaporator(s, cav.x1 - cav.x0 - 0.05, eh, ed, 1, (i) => `evap_fan_${i}`));
  s.at([cav.x0 + 6e-4, ceil - 0.12, cav.zl - 0.1], [0, Math.PI / 2, 0], () => dataPlate2(s, 0.07, 0.07));
  return (b) => {
    const hk = cabHooks(b, doors, 1.92, [["evap_fan_0", 1], ["cond_fan", 0.8]], readout2, 2);
    const lj = b.joints.get("flip_lid");
    const setLid = (f) => turnJoint(lj, "x", -Math.max(0, Math.min(1, f)) * 1.833);
    return {
      tick: hk.tick,
      open: (f) => {
        setLid(f);
        hk.open?.(f);
      },
      set: (name, v) => name === "lid" || name === "flip_lid" ? setLid(v) : hk.set?.(name, v)
    };
  };
};
function blastChiller(levels) {
  return (s, e) => {
    const p = palette();
    const { w, d, h } = e;
    const yb = 0.152;
    const yt = h - 0.195;
    const dy0 = 0.192;
    const dy1 = yt - 0.025;
    const pinZ = -0.065;
    const t = 0.06;
    const zf = pinZ - t / 2 - SEAL;
    const inset = 0.012;
    const doors = planDoors(w, ["front_door"], 0.04, inset);
    const cav = cabBody(s, { w, d, y0: yb, y1: yt, zf, openings: doors.map((o2) => openingOf(o2, dy0, dy1)) });
    for (const x of [0.05, w - 0.05]) for (const z of [zf - 0.05, -d + 0.05]) leg6(s, x, z, yb);
    const o = doors[0];
    const j = s.joint(o.name, [o.px, (dy0 + dy1) / 2, pinZ]);
    cabDoor(j, { w: o.w, h: dy1 - dy0, t, side: 1, inset, handle: "bar", hl: 0.5, hx: 0.03, lock: true });
    hingeBrackets(s, o.px, 1, dy0, dy1, pinZ, zf);
    const ze = cav.zb + 0.17;
    const ew = cav.x1 - cav.x0;
    const eh = cav.y1 - cav.y0;
    const fr = 0.15;
    const fx = (cav.x0 + cav.x1) / 2;
    const fy = cav.y0 + eh * 0.55;
    if (s.detail > 0) {
      const sh = roundRect(ew, eh, 2e-3, fx, cav.y0 + eh / 2);
      sh.holes.push(circleHoleCW(fx, fy, fr + 6e-3));
      s.add(p.ss, plate(s, sh, 12e-4), [0, 0, ze - 12e-4]);
    } else s.add(p.ss, new THREE8.BoxGeometry(ew, eh, 2e-3), [fx, cav.y0 + eh / 2, ze - 1e-3]);
    if (s.fine(2)) {
      s.at([fx - 0.2, fy - 0.2, ze - 0.105], [0, 0, 0], () => finCoil(s, p.alu, 0.4, 0.4, 0.06, 4, false));
      s.add(p.charcoal, cyl(s, 0.05, 0.06, "z", 24), [fx, fy, ze - 0.065]);
      s.add(p.ssBright, cyl(s, 8e-3, 8e-3, "z", 12), [fx, fy, ze - 0.031]);
      for (let k = 0; k < 3; k++) {
        const a = Math.PI / 2 + k * Math.PI * 2 / 3;
        const [c, sn] = [Math.cos(a), Math.sin(a)];
        s.add(p.ssDull, bar(s, [[fx + c * 0.049, fy + sn * 0.049, ze - 0.065], [fx + c * (fr + 0.03), fy + sn * (fr + 0.03), ze - 0.065], [fx + c * (fr + 0.03), fy + sn * (fr + 0.03), ze - 16e-4]], 4e-3, 0.012, 8));
      }
    } else if (s.fine(1)) s.add(p.alu, new THREE8.BoxGeometry(0.4, 0.4, 0.06), [fx, fy, ze - 0.135]);
    const ej = s.joint("evap_fan", [fx, fy, ze - 0.02]);
    axialFan(ej, p.alu, p.ssDull, fr - 8e-3, 5);
    s.at([fx, fy, ze + 2e-3], [0, 0, 0], () => fanGuard(s, p.chrome, fr + 6e-3, 0.014, 13e-4));
    const pitch = Math.min(0.09, (eh - 0.12) / (levels - 1 + 0.6));
    const ys = Array.from({ length: levels }, (_, i) => cav.y0 + 0.07 + i * pitch);
    const zr0 = cav.zl - 0.03;
    const zr1 = ze + 0.03;
    const rx = 0.258;
    if (s.detail > 0)
      for (const sx of [-1, 1]) {
        const x = fx + sx * rx;
        for (const z of [zr0, zr1]) wire2(s, p.ss, [x + sx * 8e-3, cav.y0, z], [x + sx * 8e-3, ys[ys.length - 1] + 0.04, z], 5e-3, s.fine(2) ? 10 : 5);
        for (const y of ys) {
          wire2(s, p.ss, [x, y - 4e-3, zr0 + 5e-3], [x, y - 4e-3, zr1 - 5e-3], 4e-3, s.fine(2) ? 8 : 4);
          wire2(s, p.ss, [x, y - 4e-3, zr0], [x + sx * 8e-3, y - 4e-3, zr0], 35e-4, 5);
          if (s.fine(2)) wire2(s, p.ss, [x, y - 4e-3, zr1], [x + sx * 8e-3, y - 4e-3, zr1], 35e-4, 5);
        }
      }
    else for (const sx of [-1, 1]) s.add(p.ss, new THREE8.BoxGeometry(0.01, eh - 0.1, zr0 - zr1), [fx + sx * rx, cav.y0 + eh / 2, (zr0 + zr1) / 2]);
    const loaded = [[1, T.braise, false], [4, T.mac, false], [7, T.roastVeg, true], [10, T.rice, false]];
    const ph = 0.065;
    for (const [lv, tile, lidded] of loaded) {
      const y = ys[Math.min(lv, ys.length - 1)];
      s.at([fx, y - ph + 1e-3, (zr0 + zr1) / 2], [0, 0, 0], () => hotelPan(s, 0.53 - 0.022, 0.325 - 0.022, ph, tile, 0.75, lidded, 70 + lv));
    }
    const readout2 = s.fine(1) ? liveReadout("#3cff7a") : null;
    const pm = plateMaterials();
    topCondenser(s, w, d, yt, h, pinZ + t / 2 - 1e-3, zf, 0.36, "cond_fan", () => {
      s.add(p.bakelite, bx(s, 0.32, 0.105, 4e-3, 3e-3), [0, 0.035, 2e-3]);
      if (readout2) s.add(readout2.mat, decalFull(0.11, 0.041), [-0.085, 0.058, 47e-4]);
      else s.add(p.screen, new THREE8.BoxGeometry(0.11, 0.041, 1e-3), [-0.085, 0.058, 45e-4]);
      if (s.fine(1)) {
        s.add(pm.plate, decal(0.08, 0.08, P.chill, 4), [0.055, 0.035, 47e-4]);
        s.add(pm.led, decal(0.05, 0.02, L.chill, 8), [-0.085, 0.012, 47e-4]);
      }
      for (const [kx, ky] of [[0.115, 0.06], [0.145, 0.06], [0.115, 0.02], [0.145, 0.02]]) s.add(p.charcoal, cyl(s, 9e-3, 4e-3, "z", 16), [kx, ky, 6e-3]);
      if (s.fine(2)) for (let i = 0; i < 5; i++) s.add(p.ledAmber, new THREE8.CircleGeometry(16e-4, 8), [0.017, 0.0644 - i * 0.0125, 53e-4]);
      const py = -0.06;
      const pz = 0.012;
      for (const cxp of [0.035, 0.135]) s.add(p.plastic, bx(s, 0.012, 0.022, 0.012, 3e-3), [cxp, py, 6e-3]);
      s.add(p.plastic, cyl(s, 75e-4, 0.055, "x", 16, 65e-4), [0.0425, py, pz]);
      s.add(p.ssBright, cyl(s, 19e-4, 0.1, "x", 10, 7e-4), [0.12, py, pz]);
      s.add(p.plastic, cyl(s, 9e-3, 0.014, "z", 16), [-0.14, py, 7e-3]);
      const x0 = -0.14;
      const x1 = 0.015;
      if (s.fine(2)) {
        const turns = 24;
        const per = 8;
        const pts = [];
        for (let i = 0; i <= turns * per; i++) {
          const u = i / (turns * per);
          const a = i / per * Math.PI * 2;
          const cxh = x0 + 0.012 + (x1 - x0 - 0.016) * u;
          const cyh = py - 0.012 * Math.sin(Math.PI * u);
          pts.push(new THREE8.Vector3(cxh, cyh + 55e-4 * Math.cos(a), pz + 55e-4 * Math.sin(a)));
        }
        s.add(p.plastic, new THREE8.TubeGeometry(new THREE8.CatmullRomCurve3(pts), turns * per, 14e-4, 4, false));
        pipe2(s, p.plastic, [[x0, py, 0.014], [x0 + 0.012, py, pz]], 18e-4, 5e-3, 6);
      } else if (s.fine(1)) pipe2(s, p.plastic, [[x0, py, pz], [(x0 + x1) / 2, py - 0.01, pz], [x1, py, pz]], 5e-3, 0.03, 6);
    });
    return (b) => cabHooks(b, doors, 2.094, [["evap_fan", 1], ["cond_fan", 0.8]], readout2, -18);
  };
}
var iceMachine = (s, e) => {
  const p = palette();
  const { w, d, h } = e;
  const t = 12e-4;
  const yb = 0.152;
  const yh = 1.17;
  const zb = -2e-3;
  for (const x of [0.045, w - 0.045]) for (const z of [-0.045, -d + 0.045]) leg6(s, x, z, yb);
  const yL = 0.78;
  const zL = -0.03;
  const yU = 1.11;
  const zU = -0.085;
  const alpha = Math.atan2(zL - zU, yU - yL);
  const Ls = Math.hypot(yU - yL, zU - zL);
  const zAt = (y) => zL + (zU - zL) * (y - yL) / (yU - yL);
  for (const x of [t / 2, w - t / 2]) s.add(p.ss, bx(s, t, yh - yb, d + zb, 5e-4), [x, (yb + yh) / 2, (zb - d) / 2]);
  s.add(p.alu, new THREE8.BoxGeometry(w - 2 * t, yh - yb - 2 * t, t), [w / 2, (yb + yh) / 2, -d + t / 2]);
  s.add(p.ssDull, new THREE8.BoxGeometry(w - 2 * t, t, d + zb - t), [w / 2, yb + t / 2, (zb - d - t) / 2]);
  s.add(p.ss, bx(s, w - 2 * t, yL - yb, t, 5e-4), [w / 2, (yb + yL) / 2, zb - t / 2]);
  s.add(p.ss, new THREE8.BoxGeometry(w - 2 * t, t, zb - zL), [w / 2, yL - t / 2, (zb + zL) / 2]);
  s.add(p.ss, bx(s, w - 2 * t, yh - yU, t, 5e-4), [w / 2, (yU + yh) / 2, zb - t / 2]);
  s.add(p.ss, new THREE8.BoxGeometry(w - 2 * t, t, zb - zU), [w / 2, yU + t / 2, (zb + zU) / 2]);
  const ow = 0.56;
  const o0 = 0.03;
  const o1 = Ls - 0.045;
  s.at([0, yL, zL], [-alpha, 0, 0], () => {
    if (s.detail > 0) {
      const sh = roundRect(w - 2 * t, Ls, 1e-3, w / 2, Ls / 2);
      sh.holes.push(rectPath(new THREE8.Path(), ow, o1 - o0, 0.012, w / 2, (o0 + o1) / 2, true));
      s.add(p.ss, plate(s, sh, t), [0, 0, -t]);
    } else s.add(p.ss, new THREE8.BoxGeometry(w - 2 * t, Ls, t), [w / 2, Ls / 2, -t / 2]);
  });
  s.at([w / 2 - 0.12, (yU + yh) / 2, zb], [0, 0, 0], () => dataPlate2(s, 0.07, 0.04));
  const lx0 = 0.045;
  const lx1 = w - 0.045;
  const ly0 = 0.24;
  const ly1 = 1.13;
  const lz0 = -d + 0.045;
  const lz1 = -0.1;
  const yo0 = yL + o0 * Math.cos(alpha);
  const yo1 = yL + o1 * Math.cos(alpha);
  const lw = lx1 - lx0;
  const lh = ly1 - ly0;
  const ld = lz1 - lz0;
  for (const x of [lx0 - t / 2, lx1 + t / 2]) s.add(p.hdpe, new THREE8.BoxGeometry(t, lh, ld), [x, ly0 + lh / 2, lz0 + ld / 2]);
  for (const y of [ly0 - t / 2, ly1 + t / 2]) s.add(p.hdpe, new THREE8.BoxGeometry(lw, t, ld), [w / 2, y, lz0 + ld / 2]);
  s.add(p.hdpe, new THREE8.BoxGeometry(lw, lh, t), [w / 2, ly0 + lh / 2, lz0 - t / 2]);
  if (s.detail > 0) {
    const sh = roundRect(lw, lh, 1e-3, w / 2, ly0 + lh / 2);
    sh.holes.push(rectPath(new THREE8.Path(), ow, yo1 - yo0, 0.01, w / 2, (yo0 + yo1) / 2, true));
    s.add(p.hdpe, plate(s, sh, t), [0, 0, lz1]);
    s.add(p.hdpe, new THREE8.BoxGeometry(ow, t, zAt(yo0) - lz1), [w / 2, yo0 - t / 2, (zAt(yo0) + lz1) / 2]);
    s.add(p.hdpe, new THREE8.BoxGeometry(ow, t, zAt(yo1) - lz1), [w / 2, yo1 + t / 2, (zAt(yo1) + lz1) / 2]);
    const side = new THREE8.Shape([new THREE8.Vector2(lz1, yo0), new THREE8.Vector2(zAt(yo0) - 1e-3, yo0), new THREE8.Vector2(zAt(yo1) - 1e-3, yo1), new THREE8.Vector2(lz1, yo1)]);
    for (const x of [w / 2 - ow / 2 + t, w / 2 + ow / 2]) s.add(p.hdpe, plate(s, side, t), [x, 0, 0], [0, -Math.PI / 2, 0]);
  } else s.add(p.hdpe, new THREE8.BoxGeometry(lw, lh, t), [w / 2, ly0 + lh / 2, lz1 + t / 2]);
  const tops = [0.6, 0.84, 1.05];
  tops.forEach((top, k) => {
    const ij = s.joint(`part_ice_${k}`, [0, 0, 0]);
    const heap = (x, z) => Math.max(ly0 + 0.012, Math.min(ly1 - 0.08, top - 0.55 * Math.hypot((x - w / 2) * 1.25, z + d * 0.58)));
    const nx = ij.fine(2) ? 14 : ij.fine(1) ? 6 : 1;
    const g = new THREE8.PlaneGeometry(lw - 4e-3, ld - 4e-3, nx, nx);
    g.rotateX(-Math.PI / 2);
    const pa = g.attributes.position;
    for (let i = 0; i < pa.count; i++) {
      const x = pa.getX(i) + w / 2;
      const z = pa.getZ(i) + lz0 + ld / 2;
      pa.setXYZ(i, x, heap(x, z), z);
    }
    g.computeVertexNormals();
    ij.add(p.frp, g);
    if (!ij.fine(1)) return;
    const rnd = rng3(90 + k);
    const cube = new THREE8.BoxGeometry(0.022, 0.012, 0.022);
    const count = ij.fine(2) ? 90 : 28;
    for (let c = 0; c < count; c++) {
      const x = lx0 + 0.02 + rnd() * (lw - 0.04);
      const z = lz0 + 0.02 + rnd() * (ld - 0.04);
      ij.add(p.glass, cube.clone(), [x, heap(x, z) + 4e-3, z], [rnd() * 0.8 - 0.4, rnd() * Math.PI, rnd() * 0.8 - 0.4]);
    }
  });
  const pinY = 1.08;
  const zH = 0.0225;
  const pv = [w / 2, pinY + zH * Math.sin(alpha), zAt(pinY) + zH * Math.cos(alpha)];
  const dj = s.joint("bin_flip_door", pv, [-alpha, 0, 0]);
  {
    const Ld = (pinY - (yL + 0.012)) / Math.cos(alpha);
    const dw = ow + 0.04;
    const Z = (z) => z - zH;
    const yTop = -7e-3;
    const zf = 0.0242;
    const zc = 58e-4;
    const sk = 12e-4;
    const pkW = 0.3;
    const pkH = 0.032;
    const yP = (0.82 - pv[1] - Z(zf) * Math.sin(alpha)) / Math.cos(alpha);
    const bot = -Ld;
    if (dj.detail === 0) dj.add(p.ss, new THREE8.BoxGeometry(dw, yTop - bot, zf - zc), [0, (yTop + bot) / 2, Z((zf + zc) / 2)]);
    else {
      const face = roundRect(dw, yTop - bot, 4e-3, 0, (yTop + bot) / 2);
      face.holes.push(rectPath(new THREE8.Path(), pkW, pkH, 0.012, 0, yP, true));
      dj.add(p.ss, bevelPlate(dj, face, sk, 5e-4), [0, 0, Z(zf - sk)]);
      const cz = zf - sk - zc;
      const czm = Z(zc + cz / 2);
      const sideW = (dw - pkW) / 2 - 1e-3;
      for (const sx of [-1, 1]) dj.add(p.ss, new THREE8.BoxGeometry(sideW, yTop - bot, cz), [sx * (dw / 2 - sideW / 2), (yTop + bot) / 2, czm]);
      const iw = dw - 2 * sideW;
      const pTop = yP + pkH / 2 + 1e-3;
      const pBot = yP - pkH / 2 - 1e-3;
      dj.add(p.ss, new THREE8.BoxGeometry(iw, yTop - pTop, cz), [0, (yTop + pTop) / 2, czm]);
      if (pBot - bot > 5e-4) dj.add(p.ss, new THREE8.BoxGeometry(iw, pBot - bot, cz), [0, (pBot + bot) / 2, czm]);
      const pd = 0.0135;
      dj.add(p.ss, new THREE8.BoxGeometry(iw, pTop - pBot, zf - sk - pd - 4e-4 - zc), [0, yP, Z((zc + zf - sk - pd - 4e-4) / 2)]);
      const cup = loft(dj, [
        { w: pkW + 2e-3, d: pkH + 2e-3, r: 0.013, y: zf - sk * 0.5 },
        { w: pkW - 4e-3, d: pkH - 4e-3, r: 0.011, y: zf - sk - 3e-3 },
        { w: pkW - 0.012, d: pkH - 0.01, r: 8e-3, y: zf - sk - pd }
      ], 0, 1, dj.fine(2) ? 3 : 1);
      cup.rotateX(Math.PI / 2);
      dj.add(p.plastic, cup, [0, yP, -zH]);
    }
    if (dj.detail > 0) dj.add(p.hdpe, bx(dj, dw - 0.06, Ld - 0.05, 4e-3, 15e-4), [0, -Ld / 2, Z(36e-4)]);
    const kr = 45e-4;
    const nk = dj.fine(2) ? 15 : 3;
    const kl = (dw - 0.02) / nk;
    const leafT = 1e-3;
    const zl = Z(zf);
    const bin = (fn) => s.at(pv, [-alpha, 0, 0], fn);
    for (let i = 0; i < nk; i++) {
      const x = -dw / 2 + 0.01 + (i + 0.5) * kl;
      if (i % 2 === 0) dj.add(p.ss, cyl(dj, kr, kl - 8e-4, "x", dj.fine(2) ? 14 : 8), [x, 0, 0]);
      else bin(() => s.add(p.ss, cyl(s, kr, kl - 8e-4, "x", s.fine(2) ? 14 : 8), [x, 0, 0]));
    }
    dj.add(p.ss, new THREE8.BoxGeometry(dw - 0.02, 0.018, leafT), [0, -4e-3 - 9e-3, zl + leafT / 2]);
    bin(() => {
      s.add(p.ss, new THREE8.BoxGeometry(dw - 0.02, 0.018, leafT), [0, 4e-3 + 9e-3, zl + leafT / 2]);
      s.add(p.ss, bx(s, dw + 0.02, 0.02, zl + zH - 4e-4, 2e-3), [0, 5e-3 + 0.01, (zl - zH) / 2 + 2e-4]);
      if (s.fine(2)) for (let i = 0; i < 6; i++) screwLite(s, p.ssBright, [-dw / 2 + 0.04 + i * (dw - 0.08) / 5, 0.014, zl + leafT], 22e-4);
    });
    if (dj.fine(2)) for (let i = 0; i < 6; i++) screwLite(dj, p.ssBright, [-dw / 2 + 0.04 + i * (dw - 0.08) / 5, -0.014, zl + leafT], 22e-4);
  }
  const H = h - yh;
  s.add(p.gasket, new THREE8.BoxGeometry(w - 4e-3, 18e-4, d - 8e-3), [w / 2, yh + 1e-3, -d / 2]);
  s.add(p.ssDull, new THREE8.BoxGeometry(w - 2 * t, t, d - t), [w / 2, yh + 2e-3 + t / 2, -(d + t) / 2]);
  for (const x of [t / 2, w - t / 2]) s.add(p.ss, bx(s, t, H - 2e-3 - t, d, 5e-4), [x, yh + 2e-3 + (H - 2e-3 - t) / 2, -d / 2]);
  s.add(p.ss, bx(s, w, t, d, 5e-4), [w / 2, h - t / 2, -d / 2]);
  const gy0 = yh + 0.018;
  const gy1 = yh + 0.29;
  for (const [a, b] of [[t, 0.02], [w - 0.02, w - t]]) s.add(p.ss, bx(s, b - a, gy1 - yh - 2e-3, t, 5e-4), [(a + b) / 2, (yh + 2e-3 + gy1) / 2, -t / 2]);
  s.add(p.ss, bx(s, w - 0.04, gy0 - yh - 2e-3, t, 5e-4), [w / 2, (yh + 2e-3 + gy0) / 2, -t / 2]);
  grilleCondenser(s, 0.02, w - 0.02, gy0, gy1, 0, "cond_fan", 0.56);
  s.add(p.ss, bx(s, w - 2 * t, h - t - gy1, t, 5e-4), [w / 2, (gy1 + h - t) / 2, -t / 2]);
  const cy = h - 0.12;
  s.add(p.bakelite, bx(s, 0.3, 0.07, 5e-3, 3e-3), [w / 2, cy, -19e-4]);
  const pm = plateMaterials();
  if (s.fine(1)) {
    s.add(pm.led, decal(0.07, 0.03, L.ice, 8), [w / 2 - 0.09, cy + 8e-3, 12e-4]);
    const [u0, v0, u1, v1] = tileUV(P.ice, 4, 1, 256);
    s.add(pm.plate, intoTile(new THREE8.PlaneGeometry(0.12, 0.028), [u0 + (u1 - u0) * 0.07, v0 + (v1 - v0) * 0.42, u0 + (u1 - u0) * 0.83, v0 + (v1 - v0) * 0.62]), [w / 2 + 0.05, cy + 0.012, 12e-4]);
    s.add(p.ledGreen, new THREE8.CircleGeometry(3e-3, 10), [w / 2 + 0.13, cy + 0.02, 12e-4]);
  }
  for (const k of [-0.03, 0, 0.03]) s.add(p.charcoal, cyl(s, 7e-3, 4e-3, "z", 14), [w / 2 + 0.05 + k, cy - 0.022, 18e-4]);
  if (s.detail > 0) {
    s.at([0.2, yh + 32e-4, -0.5], [0, 0, 0], () => compressor(s, 0.07, 0.2));
    s.at([w / 2, (gy0 + gy1) / 2, -d + t], [0, Math.PI, 0], () => louvres3(s, p.ss, w - 0.08, gy1 - gy0, s.fine(2) ? 14 : 5, 0.014));
    const sh = roundRect(w - 2 * t, H - 4e-3 - t, 1e-3, w / 2, yh + 2e-3 + (H - t) / 2);
    sh.holes.push(rectPath(new THREE8.Path(), w - 0.08, gy1 - gy0, 2e-3, w / 2, (gy0 + gy1) / 2, true));
    s.add(p.alu, plate(s, sh, t), [0, 0, -d]);
  } else s.add(p.alu, new THREE8.BoxGeometry(w - 2 * t, H - t, t), [w / 2, yh + H / 2, -d + t / 2]);
  return (b) => {
    const door = b.joints.get("bin_flip_door");
    const heaps = tops.map((_, k) => b.joints.get(`part_ice_${k}`));
    const fan = b.joints.get("cond_fan");
    let spin = 0;
    const setDoor = (f) => turnJoint(door, "x", -Math.max(0, Math.min(1, f)) * 1.222);
    const setIce = (v) => {
      const k = v < 0.15 ? -1 : v < 0.5 ? 0 : v < 0.83 ? 1 : 2;
      heaps.forEach((g, i) => {
        if (g) g.visible = i === k;
      });
    };
    setIce(0.7);
    return {
      open: setDoor,
      set: (name, v) => {
        if (name === "door" || name === "bin_flip_door") setDoor(v);
        else if (name === "ice") setIce(v);
      },
      tick: (_t, dt, load) => {
        spin += dt * Math.PI * 2 * 5 * Math.max(0, Math.min(1, load));
        turnJoint(fan, "z", -spin);
      }
    };
  };
};
function decalFull(w, h) {
  return new THREE8.PlaneGeometry(w, h);
}
var reachIn1 = reachIn(1, false);
var reachIn2 = reachIn(2, false);
var blast15 = blastChiller(15);
register({
  "NSF-REACHIN-1D": reachIn1,
  "NSF-REACHIN-FREEZER-1DOOR": reachIn(1, true),
  "NSF-REACHIN-2D": reachIn2,
  "NSF-REACHIN-COOLER-2DOOR": reachIn2,
  "NSF-UNDERCOUNTER-2D": undercounter,
  "NSF-UNDERCOUNTER-COOLER-48IN": undercounter,
  "NSF-MAKELINE-COLD-72": makeline,
  "NSF-ICEMACHINE-AIRCOOLED": iceMachine,
  "NSF-ICE-MACHINE-CUBER-30IN": iceMachine,
  "NSF-BLAST-CHILLER-15PAN": blast15,
  "NSF-BLAST-CHILLER-10PAN": blastChiller(10)
});

// frankensim:support
import * as THREE9 from "three";
import { RoundedBoxGeometry as RoundedBoxGeometry2 } from "three/examples/jsm/geometries/RoundedBoxGeometry.js";
function blk(s, m, a, b, r = 8e-4) {
  const w = Math.abs(b[0] - a[0]);
  const h = Math.abs(b[1] - a[1]);
  const d = Math.abs(b[2] - a[2]);
  const round = r > 0 && (s.detail === 2 || s.detail === 1 && r >= 4e-3);
  const g = round ? rbox(s, w, h, d, r) : new THREE9.BoxGeometry(w, h, d);
  s.add(m, g, [(a[0] + b[0]) / 2, (a[1] + b[1]) / 2, (a[2] + b[2]) / 2]);
}
function rod2(s, m, r, h, axis, at, n = 6, open = true) {
  s.add(m, alongAxis(new THREE9.CylinderGeometry(r, r, h, n, 1, open), axis), at);
}
function pipe3(s, pts, r, bend = r * 3, radial = 12) {
  const v = pts.map((q2) => new THREE9.Vector3(q2[0], q2[1], q2[2]));
  const line = [v[0].clone()];
  const nb = s.seg(8, 3);
  for (let i = 1; i < v.length - 1; i++) {
    const [a0, c0, b0] = [v[i - 1], v[i], v[i + 1]];
    const cut = Math.min(bend, c0.distanceTo(a0) * 0.49, b0.distanceTo(c0) * 0.49);
    const a = c0.clone().addScaledVector(c0.clone().sub(a0).normalize(), -cut);
    const b = c0.clone().addScaledVector(b0.clone().sub(c0).normalize(), cut);
    const curve = new THREE9.QuadraticBezierCurve3(a, c0.clone(), b);
    for (let k = 0; k <= nb; k++) line.push(curve.getPoint(k / nb));
  }
  line.push(v[v.length - 1].clone());
  const c = line.filter((q2, i) => i === 0 || q2.distanceToSquared(line[i - 1]) > 1e-12);
  const m = c.length;
  const n = s.seg(radial, 5);
  const T2 = c.map((_, i) => c[Math.min(m - 1, i + 1)].clone().sub(c[Math.max(0, i - 1)]).normalize());
  const N = new THREE9.Vector3().crossVectors(T2[0], Math.abs(T2[0].x) < 0.9 ? new THREE9.Vector3(1, 0, 0) : new THREE9.Vector3(0, 1, 0)).normalize();
  const B = new THREE9.Vector3();
  const q = new THREE9.Quaternion();
  const pos = [];
  const nor = [];
  const uv = [];
  const idx = [];
  const rings = [];
  let along = 0;
  for (let i = 0; i < m; i++) {
    if (i > 0) {
      N.applyQuaternion(q.setFromUnitVectors(T2[i - 1], T2[i]));
      along += c[i].distanceTo(c[i - 1]);
    }
    N.addScaledVector(T2[i], -N.dot(T2[i])).normalize();
    B.crossVectors(T2[i], N);
    rings.push([N.clone(), B.clone()]);
    for (let k = 0; k <= n; k++) {
      const a = k / n * Math.PI * 2;
      const [cx, sy] = [Math.cos(a), Math.sin(a)];
      const nx = N.x * cx + B.x * sy;
      const ny = N.y * cx + B.y * sy;
      const nz = N.z * cx + B.z * sy;
      pos.push(c[i].x + r * nx, c[i].y + r * ny, c[i].z + r * nz);
      nor.push(nx, ny, nz);
      uv.push(along, k / n);
    }
  }
  for (let i = 0; i < m - 1; i++)
    for (let k = 0; k < n; k++) {
      const a = i * (n + 1) + k;
      const b = a + n + 1;
      idx.push(a, a + 1, b, b, a + 1, b + 1);
    }
  if (s.detail > 0)
    for (const [i, sign] of [
      [0, -1],
      [m - 1, 1]
    ]) {
      const base = pos.length / 3;
      const [Ni, Bi] = rings[i];
      const t = T2[i];
      pos.push(c[i].x, c[i].y, c[i].z);
      nor.push(t.x * sign, t.y * sign, t.z * sign);
      uv.push(0.5, 0.5);
      for (let k = 0; k <= n; k++) {
        const a = k / n * Math.PI * 2;
        const [cx, sy] = [Math.cos(a), Math.sin(a)];
        pos.push(c[i].x + r * (Ni.x * cx + Bi.x * sy), c[i].y + r * (Ni.y * cx + Bi.y * sy), c[i].z + r * (Ni.z * cx + Bi.z * sy));
        nor.push(t.x * sign, t.y * sign, t.z * sign);
        uv.push(0.5 + cx / 2, 0.5 + sy / 2);
      }
      for (let k = 0; k < n; k++) idx.push(...sign > 0 ? [base, base + 1 + k, base + 2 + k] : [base, base + 2 + k, base + 1 + k]);
    }
  const g = new THREE9.BufferGeometry();
  g.setAttribute("position", new THREE9.Float32BufferAttribute(pos, 3));
  g.setAttribute("normal", new THREE9.Float32BufferAttribute(nor, 3));
  g.setAttribute("uv", new THREE9.Float32BufferAttribute(uv, 2));
  g.setIndex(idx);
  return g;
}
function arc(cx, cy, r, a0, a1, n) {
  const out = [];
  for (let i = 0; i <= n; i++) {
    const a = a0 + (a1 - a0) * i / n;
    out.push([cx + r * Math.cos(a), cy + r * Math.sin(a)]);
  }
  return out;
}
function sheetProfile(pts, t) {
  const n = pts.length;
  const L2 = [];
  const R = [];
  for (let i = 0; i < n; i++) {
    const p = pts[i];
    const a = pts[Math.max(0, i - 1)];
    const b = pts[Math.min(n - 1, i + 1)];
    let tx = b[0] - a[0];
    let ty = b[1] - a[1];
    const l = Math.hypot(tx, ty) || 1;
    tx /= l;
    ty /= l;
    let k = 1;
    if (i > 0 && i < n - 1) {
      const u = [p[0] - a[0], p[1] - a[1]];
      const v = [b[0] - p[0], b[1] - p[1]];
      const lu = Math.hypot(u[0], u[1]) || 1;
      const lv = Math.hypot(v[0], v[1]) || 1;
      const c = (u[0] * v[0] + u[1] * v[1]) / (lu * lv);
      k = 1 / Math.max(0.4, Math.sqrt((1 + c) / 2));
    }
    const [nx, ny] = [-ty * (t / 2) * k, tx * (t / 2) * k];
    L2.push(new THREE9.Vector2(p[0] + nx, p[1] + ny));
    R.push(new THREE9.Vector2(p[0] - nx, p[1] - ny));
  }
  return new THREE9.Shape([...L2, ...R.reverse()]);
}
function creased(g, angle = 0.62) {
  const src = g.index ? g.toNonIndexed() : g;
  const pos = src.attributes.position;
  const n = pos.count;
  const fn = new Float32Array(n * 3);
  const map = /* @__PURE__ */ new Map();
  const a = new THREE9.Vector3();
  const b = new THREE9.Vector3();
  const c = new THREE9.Vector3();
  const key = (i) => `${Math.round(pos.getX(i) * 1e5)},${Math.round(pos.getY(i) * 1e5)},${Math.round(pos.getZ(i) * 1e5)}`;
  for (let i = 0; i < n; i += 3) {
    a.fromBufferAttribute(pos, i);
    b.fromBufferAttribute(pos, i + 1);
    c.fromBufferAttribute(pos, i + 2);
    const nrm = c.sub(b).cross(a.sub(b)).normalize();
    for (let k = 0; k < 3; k++) {
      fn[(i + k) * 3] = nrm.x;
      fn[(i + k) * 3 + 1] = nrm.y;
      fn[(i + k) * 3 + 2] = nrm.z;
      const kk = key(i + k);
      let list = map.get(kk);
      if (!list) map.set(kk, list = []);
      list.push(i + k);
    }
  }
  const out = new Float32Array(n * 3);
  const cos = Math.cos(angle);
  for (let i = 0; i < n; i++) {
    let [x, y, z] = [0, 0, 0];
    for (const j of map.get(key(i))) {
      const d = fn[i * 3] * fn[j * 3] + fn[i * 3 + 1] * fn[j * 3 + 1] + fn[i * 3 + 2] * fn[j * 3 + 2];
      if (d >= cos) {
        x += fn[j * 3];
        y += fn[j * 3 + 1];
        z += fn[j * 3 + 2];
      }
    }
    const l = Math.hypot(x, y, z) || 1;
    out[i * 3] = x / l;
    out[i * 3 + 1] = y / l;
    out[i * 3 + 2] = z / l;
  }
  src.setAttribute("normal", new THREE9.BufferAttribute(out, 3));
  return src;
}
function sweep2(s, pts, t, len, axis = "x") {
  return section(s, sheetProfile(axis === "z" ? pts : pts.map(([u, v]) => axis === "x" ? [-u, v] : [u, -v]), t), len, axis, true);
}
function section(s, shape, len, axis, mapped = false) {
  let sh = shape;
  if (!mapped && axis !== "z") sh = new THREE9.Shape(shape.getPoints().map((q) => axis === "x" ? new THREE9.Vector2(-q.x, q.y) : new THREE9.Vector2(q.x, -q.y)));
  let g = plate(s, sh, len);
  if (s.detail > 0) g = creased(g);
  if (axis === "x") g.rotateY(Math.PI / 2);
  else if (axis === "y") g.rotateX(-Math.PI / 2);
  return g;
}
function sweepX3(s, m, zy, t, x0, x1, y = 0, z = 0) {
  s.add(m, sweep2(s, zy, t, x1 - x0, "x"), [x0, y, z]);
}
function sweepZ2(s, m, xy, t, z0, z1, x = 0, y = 0) {
  s.add(m, sweep2(s, xy, t, z1 - z0, "z"), [x, y, z0]);
}
function hang(s, prof, n = 48) {
  const pr = prof[0][1] > prof[prof.length - 1][1] ? [...prof].reverse() : prof;
  return lathe(s, pr, n);
}
function openTop(g, y) {
  return cutAbove(g, "y", y);
}
function cutAbove(g, axis, v) {
  const src = g.index ? g.toNonIndexed() : g;
  const p = src.attributes.position.array;
  const n = src.attributes.normal.array;
  const k0 = axis === "x" ? 0 : axis === "y" ? 1 : 2;
  const kp = [];
  const kn = [];
  for (let i = 0; i < p.length; i += 9) {
    if ((p[i + k0] + p[i + 3 + k0] + p[i + 6 + k0]) / 3 > v) continue;
    for (let k = 0; k < 9; k++) {
      kp.push(p[i + k]);
      kn.push(n[i + k]);
    }
  }
  const out = new THREE9.BufferGeometry();
  out.setAttribute("position", new THREE9.Float32BufferAttribute(kp, 3));
  out.setAttribute("normal", new THREE9.Float32BufferAttribute(kn, 3));
  return out;
}
function inward(g) {
  for (const name of ["position", "normal"]) {
    const a = g.attributes[name].array;
    for (let i = 0; i < a.length; i += 9)
      for (let k = 0; k < 3; k++) {
        const t = a[i + 3 + k];
        a[i + 3 + k] = a[i + 6 + k];
        a[i + 6 + k] = t;
      }
    if (name === "normal") for (let i = 0; i < a.length; i++) a[i] = -a[i];
  }
  return g;
}
function basin(s, m, cx, cz, w, dz, depth, rimY, r = 0.025, t = 16e-4) {
  const seg = s.detail === 2 ? 3 : 1;
  for (const [ww, dd, hh, rr, flip] of [
    [w, dz, depth, r, true],
    [w + 2 * t, dz + 2 * t, depth + t, r + t, false]
  ]) {
    if (s.detail === 0) {
      const g2 = openTop(new THREE9.BoxGeometry(ww, hh, dd), hh / 2 - 1e-4);
      s.add(m, flip ? inward(g2) : g2, [cx, rimY - hh / 2, cz]);
      continue;
    }
    const H = hh + rr;
    const g = openTop(new RoundedBoxGeometry2(ww, H, dd, seg, rr), H / 2 - rr + 1e-5);
    s.add(m, flip ? inward(g) : g, [cx, rimY - hh + H / 2, cz]);
  }
}
function sheetWithHoles(s, m, x0, x1, z0, z1, y0, y1, holes) {
  const xs = [.../* @__PURE__ */ new Set([x0, x1, ...holes.flatMap((q) => [q[0], q[1]])])].filter((x) => x >= x0 && x <= x1).sort((a, b) => a - b);
  for (let i = 0; i < xs.length - 1; i++) {
    const [a, b] = [xs[i], xs[i + 1]];
    if (b - a < 1e-6) continue;
    const mid = (a + b) / 2;
    const cuts = holes.filter((q) => q[0] < mid && q[1] > mid).sort((p, q) => p[2] - q[2]);
    let z = z0;
    for (const c of cuts) {
      if (c[2] > z + 1e-6) blk(s, m, [a, y0, z], [b, y1, c[2]], 0);
      z = Math.max(z, c[3]);
    }
    if (z1 > z + 1e-6) blk(s, m, [a, y0, z], [b, y1, z1], 0);
  }
}
function stamp(s, parts, at, rot = [0, 0, 0]) {
  s.at(at, rot, () => {
    for (const q of parts) s.add(q.m, q.g.clone(), q.at, q.rot);
  });
}
function hex(r, h, axis = "y") {
  const g = new THREE9.CylinderGeometry(r, r, h, 6);
  if (axis === "x") g.rotateZ(-Math.PI / 2);
  else if (axis === "z") g.rotateX(Math.PI / 2);
  return g;
}
function dataPlate3(s, at, rot, w = 0.09, h = 0.055) {
  if (!s.fine(1)) return;
  const p = palette();
  s.at(at, rot, () => {
    s.add(p.ssBright, rbox(s, w, h, 8e-4, 3e-4), [0, 0, 4e-4]);
    if (!s.fine(2)) return;
    for (let i = 0; i < 5; i++) {
      const lw = (i === 0 ? 0.55 : 0.8 - i % 2 * 0.25) * w;
      s.add(p.enamel, new THREE9.BoxGeometry(lw, h * 0.05, 3e-4), [-w / 2 + 8e-3 + lw / 2, h / 2 - 0.012 - i * h * 0.16, 92e-5]);
    }
    for (const sx of [-1, 1]) for (const sy of [-1, 1]) s.add(p.ssBright, ball(s, 16e-4, 8, Math.PI / 2), [sx * (w / 2 - 4e-3), sy * (h / 2 - 4e-3), 8e-4], [Math.PI / 2, 0, 0]);
  });
}
var perfCache = /* @__PURE__ */ new Map();
function perforatedSheet(pitch, frac = 0.55, stagger = true) {
  const key = `${pitch}|${frac}|${stagger}`;
  const hit = perfCache.get(key);
  if (hit) return hit;
  const holes = 32;
  const m = new THREE9.MeshStandardMaterial({ color: 12896461, metalness: 1, roughness: 0.38, alphaMap: perforation(holes, frac, stagger), alphaTest: 0.5, side: THREE9.DoubleSide });
  m.alphaToCoverage = true;
  m.userData.uv = "box";
  m.userData.uvScale = 1 / (pitch * holes);
  perfCache.set(key, m);
  return m;
}
var LEG_R = 0.0206;
function bulletFoot2(s, x, z, r = LEG_R) {
  const p = palette();
  const top = 0.05;
  if (s.detail === 0) return top;
  const prof = s.fine(2) ? [[0, 0], [r * 0.55, 5e-4], [r * 0.9, 6e-3], [r * 1.02, 0.018], [r * 1.02, 0.034], [r * 0.78, 0.04], [0, 0.04]] : [[0, 0], [r * 0.95, 8e-3], [r * 1.02, 0.034], [0, 0.04]];
  s.add(p.ssBright, lathe(s, prof, s.fine(2) ? 22 : 16), [x, 0, z]);
  s.add(p.ssDull, cyl(s, r * 0.42, top - 0.038, "y", 12, r * 0.42, true), [x, (0.038 + top) / 2, z]);
  return top;
}
function gussetLeg(s, x, z, y1, gusset = true) {
  const p = palette();
  if (s.detail === 0) {
    rod2(s, p.ss, LEG_R, y1, "y", [x, y1 / 2, z]);
    return;
  }
  const foot = bulletFoot2(s, x, z);
  const gh = gusset ? 0.075 : 0;
  const n = s.fine(2) ? 22 : 16;
  s.add(p.ss, cyl(s, LEG_R, y1 - gh - foot + 4e-3, "y", n, LEG_R, true), [x, (foot + y1 - gh) / 2, z]);
  if (!gusset) return;
  const prof = s.fine(2) ? [[LEG_R + 12e-4, 0], [LEG_R + 22e-4, 4e-3], [LEG_R + 3e-3, 0.04], [0.031, 0.066], [0.036, 0.0715], [0.036, gh], [0, gh]] : [[LEG_R + 2e-3, 0], [LEG_R + 3e-3, 0.04], [0.036, 0.07], [0, gh]];
  s.add(p.ss, lathe(s, prof, n), [x, y1 - gh, z]);
  if (s.fine(2)) {
    s.add(p.ssBright, hex(42e-4, 6e-3, "z"), [x, y1 - gh + 0.022, z + LEG_R + 4e-3]);
    s.add(p.ssBright, cyl(s, 2e-3, 4e-3, "z", 8), [x, y1 - gh + 0.022, z + LEG_R + 8e-3]);
  }
}
function crossRail(s, a, b, r = 0.0127) {
  const p = palette();
  const len = Math.hypot(b[0] - a[0], b[2] - a[2]);
  const axis = Math.abs(b[0] - a[0]) > Math.abs(b[2] - a[2]) ? "x" : "z";
  const mid = [(a[0] + b[0]) / 2, a[1], (a[2] + b[2]) / 2];
  if (s.detail === 0) return rod2(s, p.ss, r, len - 2 * LEG_R, axis, mid);
  s.add(p.ss, cyl(s, r, len - 2 * LEG_R, axis, s.fine(2) ? 18 : 12, r, true), mid);
  if (s.fine(2)) for (const q of [a, b]) s.add(p.ss, cyl(s, r * 1.35, 0.012, axis, 18), [q[0] + (axis === "x" ? Math.sign(b[0] - a[0]) * (q === a ? 1 : -1) * (LEG_R + 4e-3) : 0), q[1], q[2] + (axis === "z" ? Math.sign(b[2] - a[2]) * (q === a ? 1 : -1) * (LEG_R + 4e-3) : 0)]);
}
function bullNose(s, back = 0.02) {
  const n = s.fine(2) ? s.seg(8, 3) : 2;
  return [[-back, 0], ...arc(-0.01, -0.01, 0.01, Math.PI / 2, 0, n), ...arc(-0.01, -0.031, 0.01, 0, -Math.PI / 2, n), [-0.03, -0.041], [-0.034, -0.037]];
}
function marineEdge(s, back = 0.03) {
  const n = s.fine(2) ? s.seg(10, 3) : 2;
  return [[-back, 0], [-0.022, 0], ...arc(-0.022, 0.012, 0.012, -Math.PI / 2, -0.25, n).slice(1), ...arc(-6e-3, 6e-3, 6e-3, Math.PI * 0.72, 0, n), [0, -0.034], ...arc(-6e-3, -0.034, 6e-3, 0, -Math.PI / 2, 3), [-0.026, -0.04]];
}
function filletPath(pts, r, n, closed = false) {
  const m = pts.length;
  const out = [];
  for (let i = 0; i < m; i++) {
    const q = pts[i];
    const ri = typeof r === "number" ? r : r[i] ?? 0;
    if (ri <= 0 || n < 1 || !closed && (i === 0 || i === m - 1)) {
      out.push(q);
      continue;
    }
    const a = pts[(i - 1 + m) % m];
    const b = pts[(i + 1) % m];
    const la = Math.hypot(q[0] - a[0], q[1] - a[1]);
    const lb = Math.hypot(b[0] - q[0], b[1] - q[1]);
    const da = [(q[0] - a[0]) / la, (q[1] - a[1]) / la];
    const db = [(b[0] - q[0]) / lb, (b[1] - q[1]) / lb];
    const cos = Math.max(-1, Math.min(1, da[0] * db[0] + da[1] * db[1]));
    const th = Math.acos(cos);
    if (th < 1e-4) {
      out.push(q);
      continue;
    }
    let rr = ri;
    let tl = rr * Math.tan(th / 2);
    const lim = Math.min(la, lb) * 0.49;
    if (tl > lim) {
      tl = lim;
      rr = tl / Math.tan(th / 2);
    }
    const s0 = [q[0] - da[0] * tl, q[1] - da[1] * tl];
    const s1 = [q[0] + db[0] * tl, q[1] + db[1] * tl];
    let [px, pz] = [db[0] - da[0] * cos, db[1] - da[1] * cos];
    const pl = Math.hypot(px, pz) || 1;
    px /= pl;
    pz /= pl;
    const c = [s0[0] + px * rr, s0[1] + pz * rr];
    const a0 = Math.atan2(s0[1] - c[1], s0[0] - c[0]);
    let a1 = Math.atan2(s1[1] - c[1], s1[0] - c[0]);
    while (a1 - a0 > Math.PI) a1 -= 2 * Math.PI;
    while (a1 - a0 < -Math.PI) a1 += 2 * Math.PI;
    for (let k = 0; k <= n; k++) {
      const t = a0 + (a1 - a0) * k / n;
      out.push([c[0] + rr * Math.cos(t), c[1] + rr * Math.sin(t)]);
    }
  }
  return out;
}
function sheetOutline(pts, t) {
  return sheetProfile(pts, t).getPoints().map((q) => [q.x, q.y]);
}
function pathFrames(path, closed) {
  const m = path.length;
  const segN = (i) => {
    const a = path[i];
    const b = path[(i + 1) % m];
    const l = Math.hypot(b[0] - a[0], b[1] - a[1]) || 1;
    return [(b[1] - a[1]) / l, -(b[0] - a[0]) / l];
  };
  const out = [];
  for (let i = 0; i < m; i++) {
    const n1 = closed || i > 0 ? segN((i - 1 + m) % m) : segN(i);
    const n2 = closed || i < m - 1 ? segN(i) : n1;
    let [nx, nz] = [n1[0] + n2[0], n1[1] + n2[1]];
    const l = Math.hypot(nx, nz) || 1;
    nx /= l;
    nz /= l;
    const sc = 1 / Math.max(0.3, nx * n1[0] + nz * n1[1]);
    out.push([path[i][0], path[i][1], nx * sc, nz * sc]);
  }
  return out;
}
function offsetPath(path, u, closed = false) {
  return pathFrames(path, closed).map(([x, z, nx, nz]) => [x + nx * u, z + nz * u]);
}
function pathSweep(outline2, path, y0, closed = false) {
  const m = path.length;
  const k = outline2.length;
  const pos = [];
  for (const [x, z, nx, nz] of pathFrames(path, closed)) for (const [u, v] of outline2) pos.push(x + nx * u, y0 + v, z + nz * u);
  let area = 0;
  for (let j = 0; j < k; j++) {
    const a = outline2[j];
    const b = outline2[(j + 1) % k];
    area += a[0] * b[1] - b[0] * a[1];
  }
  const ccw = area > 0;
  const idx = [];
  const rings = closed ? m : m - 1;
  for (let i = 0; i < rings; i++) {
    const i1 = (i + 1) % m;
    for (let j = 0; j < k; j++) {
      const j1 = (j + 1) % k;
      const [a0, b0, a1, b1] = [i * k + j, i * k + j1, i1 * k + j, i1 * k + j1];
      if (ccw) idx.push(a0, b0, b1, a0, b1, a1);
      else idx.push(a0, b1, b0, a0, a1, b1);
    }
  }
  if (!closed) {
    const tri = THREE9.ShapeUtils.triangulateShape(outline2.map(([u, v]) => new THREE9.Vector2(u, v)), []);
    for (const [ring, facing] of [
      [0, -1],
      [m - 1, 1]
    ])
      for (const [a, b, c] of tri) {
        const [pa, pb, pc] = [outline2[a], outline2[b], outline2[c]];
        const sgn = (pb[0] - pa[0]) * (pc[1] - pa[1]) - (pc[0] - pa[0]) * (pb[1] - pa[1]);
        if (sgn * facing > 0) idx.push(ring * k + a, ring * k + b, ring * k + c);
        else idx.push(ring * k + a, ring * k + c, ring * k + b);
      }
  }
  const g = new THREE9.BufferGeometry();
  g.setAttribute("position", new THREE9.Float32BufferAttribute(pos, 3));
  g.setIndex(idx);
  return creased(g);
}
function planShape(pts) {
  return new THREE9.Shape(pts.map(([x, z]) => new THREE9.Vector2(x, -z)));
}
var SLOPE = 55 * Math.PI / 180;
var FW = 0.394;
var FH = 0.495;
var FT = 0.048;
function baffleFilter(s) {
  const p = palette();
  const parts = [];
  const fw = FW - 3e-3;
  const hw = fw / 2;
  const fr = 0.025;
  const ft = -12e-4;
  if (s.detail === 0) {
    parts.push({ m: p.ss, g: new THREE9.BoxGeometry(fw, FH - 4e-3, FT * 0.6), at: [0, FH / 2, -FT * 0.3] });
    return parts;
  }
  const fine = s.fine(2);
  const rc = fine ? 3e-3 : 0;
  const stile = fine ? [[fr, ft], [rc, ft], [0, ft - rc], [0, -FT + rc], [rc, -FT], [fr, -FT]] : [[fr, ft], [0, ft], [0, -FT], [fr, -FT]];
  for (const sx of [-1, 1]) {
    const g = sweep2(s, stile.map(([x, z]) => [x * sx, z]), 12e-4, FH - 2 * fr, "y");
    parts.push({ m: p.ss, g, at: [-sx * hw, fr, 0] });
  }
  const rail = (y0, dir) => fine ? [[ft, y0 + dir * fr], [ft, y0 + dir * rc], [ft - rc, y0], [-FT + rc, y0], [-FT, y0 + dir * rc], [-FT, y0 + dir * fr]] : [[ft, y0 + dir * fr], [ft, y0], [-FT, y0], [-FT, y0 + dir * fr]];
  for (const [y0, dir] of [
    [0, 1],
    [FH, -1]
  ]) {
    const g = sweep2(s, rail(y0, dir), 12e-4, fw, "x");
    parts.push({ m: p.ss, g, at: [-hw, 0, 0] });
  }
  const inner = fw - 2 * fr;
  const nf = 9;
  const pitch = inner / nf;
  const bl = FH - 2 * fr + 0.01;
  const by = fr - 5e-3;
  if (fine) {
    const rw = pitch * 0.42;
    const front = [[-rw + 35e-4, -0.031], [-rw, -0.0285], [-rw, -0.0135], [-24e-4, -49e-4], [0, -42e-4], [24e-4, -49e-4], [rw, -0.0135], [rw, -0.0285], [rw - 35e-4, -0.031]];
    const back = front.map(([x, z]) => [x, -FT - z]);
    const fg = sweep2(s, front, 8e-4, bl, "y");
    const bg = sweep2(s, back, 8e-4, bl, "y");
    for (let i = 0; i < nf; i++) parts.push({ m: p.ss, g: fg, at: [-inner / 2 + pitch * (i + 0.5), by, 0] });
    for (let i = 0; i <= nf; i++) parts.push({ m: p.ssHeat, g: bg, at: [-inner / 2 + pitch * i, by, 0] });
  } else {
    const fg = new THREE9.BoxGeometry(pitch * 0.78, bl, 0.012);
    const bg = new THREE9.BoxGeometry(pitch * 0.78, bl, 0.012);
    for (let i = 0; i < nf; i++) parts.push({ m: p.ss, g: fg, at: [-inner / 2 + pitch * (i + 0.5), by + bl / 2, -0.012] });
    for (let i = 0; i <= nf; i++) parts.push({ m: p.ssHeat, g: bg, at: [-inner / 2 + pitch * i, by + bl / 2, -0.034] });
  }
  if (fine) {
    const hg = pipe3(s, [[-0.035, 0.013, -1e-3], [-0.035, 0.013, 0.02], [0.035, 0.013, 0.02], [0.035, 0.013, -1e-3]], 3e-3, 8e-3, 8);
    for (const sx of [-1, 1]) {
      parts.push({ m: p.ssBright, g: hg, at: [sx * fw * 0.26, 0, 0] });
      for (const ex of [-0.035, 0.035]) parts.push({ m: p.ssBright, g: new THREE9.CylinderGeometry(55e-4, 55e-4, 2e-3, 12).rotateX(Math.PI / 2), at: [sx * fw * 0.26 + ex, 0.013, -2e-4] });
    }
    const weep = new THREE9.CylinderGeometry(28e-4, 28e-4, 24e-4, 10);
    for (let i = 0; i < 6; i++) parts.push({ m: p.enamel, g: weep, at: [-inner / 2 + inner * ((i + 0.5) / 6), 0, -FT * 0.5] });
    const rivet = ball(s, 22e-4, 8, Math.PI / 2);
    rivet.rotateX(Math.PI / 2);
    for (const sx of [-1, 1]) for (const y of [0.011, FH - 0.011]) parts.push({ m: p.ssBright, g: rivet, at: [sx * (hw - 0.011), y, ft] });
  }
  return parts;
}
var poolTex = null;
function poolTexture() {
  if (poolTex) return poolTex;
  const c = document.createElement("canvas");
  c.width = c.height = 128;
  const x = c.getContext("2d");
  const g = x.createRadialGradient(64, 64, 0, 64, 64, 64);
  for (const [t, a] of [
    [0, 1],
    [0.16, 0.8],
    [0.38, 0.4],
    [0.62, 0.13],
    [0.84, 0.03],
    [1, 0]
  ])
    g.addColorStop(t, `rgba(255,255,255,${a})`);
  x.fillStyle = g;
  x.fillRect(0, 0, 128, 128);
  poolTex = new THREE9.CanvasTexture(c);
  return poolTex;
}
var litLamps = null;
function hoodLamps() {
  return litLamps ??= makeLamps();
}
function lampHooks(b) {
  let own = null;
  return {
    set: (name, v) => {
      if (name !== "lights") return;
      if (!own) {
        if (v >= 0.999) return;
        const shared = hoodLamps();
        const mine = makeLamps();
        const swap = /* @__PURE__ */ new Map([
          [shared.lamp, mine.lamp],
          [shared.globe, mine.globe],
          [shared.pool, mine.pool]
        ]);
        b.group.traverse((o) => {
          const m = o;
          if (!m.isMesh) return;
          const to = swap.get(m.material);
          if (to) m.material = to;
        });
        own = mine;
      }
      own.set(v);
    }
  };
}
function makeLamps() {
  const lamp = new THREE9.MeshStandardMaterial({ color: 16774890, roughness: 0.5, metalness: 0, emissive: 16771268, emissiveIntensity: 3.2 });
  lamp.userData.uv = "own";
  const globe = new THREE9.MeshStandardMaterial({ color: 15131612, roughness: 0.34, metalness: 0, emissive: 16767140, emissiveIntensity: 1.15, transparent: true, opacity: 0.86 });
  globe.userData.uv = "own";
  globe.onBeforeCompile = (sh) => {
    sh.fragmentShader = sh.fragmentShader.replace("#include <emissivemap_fragment>", "#include <emissivemap_fragment>\n	totalEmissiveRadiance *= 0.28 + 0.72 * pow(abs(dot(normal, normalize(vViewPosition))), 1.6);");
  };
  globe.customProgramCacheKey = () => "hood-globe-frost";
  const pool = new THREE9.MeshBasicMaterial({ color: 16765082, map: poolTexture(), transparent: true, opacity: 0.42, blending: THREE9.AdditiveBlending, depthWrite: false, polygonOffset: true, polygonOffsetFactor: -2, polygonOffsetUnits: -4 });
  pool.userData.uv = "own";
  const set = (v) => {
    const k = Math.max(0, Math.min(1, v));
    lamp.emissiveIntensity = 3.2 * k;
    globe.emissiveIntensity = 1.15 * k;
    pool.opacity = 0.42 * k;
    pool.visible = k > 0.01;
  };
  return { lamp, globe, pool, set };
}
function lightPool(s, L2, at, w, h, rot) {
  if (!s.fine(1) || w <= 0.02 || h <= 0.02) return;
  s.add(L2.pool, new THREE9.PlaneGeometry(w, h), at, rot);
}
function hoodLight(s, L2, x, y, z) {
  const p = palette();
  s.add(p.alu, hang(s, [
    [0, 0],
    [0.064, 0],
    [0.064, -5e-3],
    [0.061, -7e-3],
    [0.058, -0.02],
    [0.047, -0.026],
    [0, -0.026]
  ], s.fine(2) ? 40 : 32), [x, y - 5e-4, z]);
  if (s.detail === 0) {
    s.add(L2.lamp, cyl(s, 0.04, 0.09, "y", 16), [x, y - 0.07, z]);
    return;
  }
  if (s.fine(2)) {
    for (let i = 0; i < 4; i++) {
      const a = i * Math.PI / 2 + Math.PI / 4;
      screw(s, p.ssBright, [x + Math.cos(a) * 0.057, y - 55e-4, z + Math.sin(a) * 0.057], 28e-4, [Math.PI / 2, 0, 0]);
    }
    s.add(p.alu, cyl(s, 0.011, 0.02, "x", 16), [x + 0.06, y - 0.014, z]);
  }
  s.add(p.alu, cyl(s, 0.045, 0.012, "y", 32), [x, y - 0.031, z]);
  if (s.fine(2)) for (let i = 0; i < 3; i++) s.add(p.alu, torus(s, 0.0452, 12e-4, "y", Math.PI * 2, 32, 4), [x, y - 0.027 - i * 4e-3, z]);
  s.add(L2.globe, hang(s, [
    [0.04, 0],
    [0.043, -8e-3],
    [0.0455, -0.03],
    [0.046, -0.05],
    [0.0445, -0.075],
    [0.042, -0.092],
    [0.036, -0.103],
    [0.03, -0.108],
    [0.016, -0.1105],
    [0, -0.111]
  ], s.fine(2) ? 40 : 28), [x, y - 0.037, z]);
  s.add(L2.lamp, hang(s, [
    [8e-3, 0],
    [0.011, -0.012],
    [0.018, -0.026],
    [0.022, -0.035],
    [0.024, -0.05],
    [0.021, -0.062],
    [0.012, -0.069],
    [0, -0.07]
  ], s.fine(2) ? 24 : 16), [x, y - 0.04, z]);
  for (let i = 0; i < 4; i++) {
    const a = i * Math.PI / 2 + Math.PI / 4;
    const [c, sn] = [Math.cos(a), Math.sin(a)];
    s.add(p.alu, pipe3(s, [[x + c * 0.047, y - 0.03, z + sn * 0.047], [x + c * 0.052, y - 0.07, z + sn * 0.052], [x + c * 0.048, y - 0.12, z + sn * 0.048], [x + c * 0.012, y - 0.154, z + sn * 0.012]], 28e-4, 0.02, 6));
  }
  s.add(p.alu, torus(s, 0.051, 3e-3, "y", Math.PI * 2, 32, 6), [x, y - 0.085, z]);
  s.add(p.alu, cyl(s, 0.016, 8e-3, "y", 16), [x, y - 0.153, z]);
}
function nozzleDrop(s, x, y, z, drop, aim = [0, 0, 0], tee = true) {
  const p = palette();
  if (tee && s.fine(1)) s.add(p.chrome, cyl(s, 0.0145, 0.03, "x", 16), [x, y, z]);
  s.at([x, y, z], aim, () => {
    s.add(p.chrome, cyl(s, 86e-4, drop, "y", 14), [0, -drop / 2, 0]);
    if (!s.fine(1)) return;
    s.add(p.ssBright, hex(0.0115, 0.014), [0, -drop - 6e-3, 0]);
    s.add(p.ssBright, cyl(s, 75e-4, 0.012, "y", 14, 95e-4), [0, -drop - 0.019, 0]);
    s.add(p.rubber, hang(s, [[0, 0], [88e-4, 0], [88e-4, -7e-3], [6e-3, -95e-4], [0, -98e-4]], 14), [0, -drop - 0.024, 0]);
  });
}
function linkDetector(s, x, y, z) {
  const p = palette();
  const L2 = 0.13;
  blk(s, p.ssBright, [x - L2 / 2, y + 8e-3, z - 0.013], [x + L2 / 2, y + 0.0105, z + 0.013], 4e-4);
  for (const sz of [-1, 1]) blk(s, p.ssBright, [x - L2 / 2 + 13e-4, y - 0.02, z + sz * 0.0118], [x + L2 / 2 - 13e-4, y + 8e-3, z + sz * 0.0131], 4e-4);
  for (const sx of [-1, 1]) {
    blk(s, p.ssBright, [x + sx * (L2 / 2 - 13e-4), y - 0.02, z - 0.013], [x + sx * (L2 / 2 + 2e-4), y + 8e-3, z + 0.013], 4e-4);
    s.add(p.ssDull, cyl(s, 0.0115, 0.014, "x", 16), [x + sx * (L2 / 2 + 7e-3), y, z]);
    if (s.fine(2)) s.add(p.ssDull, hex(0.0125, 6e-3, "x"), [x + sx * (L2 / 2 + 3e-3), y, z]);
  }
  if (!s.fine(1)) return;
  for (const sx of [-1, 1]) s.add(p.ssBright, cyl(s, 8e-4, L2 / 2 - 0.022, "x", 6), [x + sx * (L2 / 4 + 0.011), y - 4e-3, z]);
  s.add(p.brass, rbox(s, 0.022, 9e-3, 7e-4, 2e-4), [x - 6e-3, y - 4e-3, z + 4e-4]);
  s.add(p.copper, rbox(s, 0.022, 9e-3, 7e-4, 2e-4), [x + 6e-3, y - 4e-3, z - 4e-4]);
  if (s.fine(2)) for (const sx of [-1, 1]) s.add(p.ssBright, torus(s, 3e-3, 7e-4, "z", Math.PI * 2, 12, 4), [x + sx * 0.019, y - 4e-3, z]);
}
var rodMat = null;
function allThread() {
  if (rodMat) return rodMat;
  const c = document.createElement("canvas");
  c.width = 8;
  c.height = 128;
  const x = c.getContext("2d");
  for (let i = 0; i < 16; i++) {
    const g = x.createLinearGradient(0, i * 8, 0, i * 8 + 8);
    g.addColorStop(0, "#202020");
    g.addColorStop(0.5, "#f0f0f0");
    g.addColorStop(1, "#202020");
    x.fillStyle = g;
    x.fillRect(0, i * 8, 8, 8);
  }
  const t = new THREE9.CanvasTexture(c);
  t.wrapS = t.wrapT = THREE9.RepeatWrapping;
  rodMat = new THREE9.MeshStandardMaterial({ color: 12172996, metalness: 0.85, roughness: 0.42, bumpMap: t, bumpScale: 1.6, roughnessMap: t });
  rodMat.userData.uv = "own";
  return rodMat;
}
function threadedRod(s, x, z, y0, y1) {
  const len = y1 - y0;
  if (len <= 0) return;
  if (!s.fine(1)) return rod2(s, palette().ssDull, 64e-4, len, "y", [x, (y0 + y1) / 2, z]);
  const g = cyl(s, 64e-4, len, "y", 12, 64e-4, true);
  if (!s.fine(2)) return void s.add(palette().ssDull, g, [x, (y0 + y1) / 2, z]);
  const uv = g.attributes.uv;
  for (let i = 0; i < uv.count; i++) uv.setY(i, uv.getY(i) * len / (16 * 195e-5));
  s.add(allThread(), g, [x, (y0 + y1) / 2, z]);
}
function hangerClip(s, x, y, z, rodTop) {
  const p = palette();
  blk(s, p.ss, [x - 0.04, y, z - 0.028], [x + 0.04, y + 3e-3, z + 0.028], 6e-4);
  const sh = roundRect(0.056, 0.07, 0.012, 0, 0.035);
  if (s.fine(2)) sh.holes.push(new THREE9.Path().absarc(0, 0.045, 9e-3, 0, Math.PI * 2, true));
  const g = plate(s, sh, 3e-3);
  s.add(p.ss, g, [x - 15e-4, y, z], [0, Math.PI / 2, 0]);
  if (s.fine(2)) for (const sz of [-1, 1]) screw(s, p.ssBright, [x + 0.025, y + 3e-3, z + sz * 0.017], 3e-3, [-Math.PI / 2, 0, 0]);
  const ex = x + 68e-4;
  const ye = y + 0.045;
  if (s.fine(2)) {
    s.add(p.ssDull, torus(s, 0.0125, 45e-4, "x", Math.PI * 2, 24, 8), [ex, ye, z]);
    s.add(p.ssDull, cyl(s, 85e-4, 0.024, "y", 16), [ex, ye + 0.028, z]);
    s.add(p.ssDull, cyl(s, 62e-4, 0.026, "x", 12), [x + 4e-3, ye, z]);
    s.add(p.ssDull, hex(0.0105, 6e-3, "x"), [x - 45e-4, ye, z]);
    s.add(p.ssDull, hex(0.0105, 7e-3, "x"), [ex + 8e-3, ye, z]);
    s.add(p.ssDull, hex(0.011, 8e-3), [ex, ye + 0.044, z]);
    s.add(p.ssDull, hex(0.011, 0.04), [ex, rodTop - 0.02, z]);
  }
  threadedRod(s, ex, z, s.fine(2) ? ye + 0.04 : ye + 0.012, s.fine(2) ? rodTop - 0.035 : rodTop);
}
function ductCollar(s, x0, x1, z0, z1, y0, y1) {
  const p = palette();
  const t = 16e-4;
  blk(s, p.ss, [x0, y0, z0], [x1, y1, z0 + t], 5e-4);
  blk(s, p.ss, [x0, y0, z1 - t], [x1, y1, z1], 5e-4);
  blk(s, p.ss, [x0, y0, z0 + t], [x0 + t, y1, z1 - t], 5e-4);
  blk(s, p.ss, [x1 - t, y0, z0 + t], [x1, y1, z1 - t], 5e-4);
  const f = 0.025;
  sheetWithHoles(s, p.ss, x0 - f, x1 + f, z0 - f, z1 + f, y0, y0 + 2e-3, [[x0, x1, z0, z1]]);
  if (s.fine(1)) {
    for (const [a, b] of [
      [z0 - 4e-3, z0],
      [z1, z1 + 4e-3]
    ]) blk(s, p.ss, [x0 - 4e-3, y1 - 6e-3, a], [x1 + 4e-3, y1, b], 5e-4);
    for (const [a, b] of [
      [x0 - 4e-3, x0],
      [x1, x1 + 4e-3]
    ]) blk(s, p.ss, [a, y1 - 6e-3, z0], [b, y1, z1], 5e-4);
  }
  if (s.fine(2)) {
    for (const [a, b] of [
      [z0 - 25e-4, z0],
      [z1, z1 + 25e-4]
    ]) blk(s, p.ssDull, [x0 - 2e-3, y0 + 2e-3, a], [x1 + 2e-3, y0 + 45e-4, b], 1e-3);
    for (const [a, b] of [
      [x0 - 25e-4, x0],
      [x1, x1 + 25e-4]
    ]) blk(s, p.ssDull, [a, y0 + 2e-3, z0], [b, y0 + 45e-4, z1], 1e-3);
    const n = Math.max(2, Math.round((x1 - x0) / 0.15));
    for (let i = 0; i <= n; i++) for (const z of [z0 - f / 2, z1 + f / 2]) screw(s, p.ssBright, [x0 + (x1 - x0) * i / n, y0 + 2e-3, z], 3e-3, [-Math.PI / 2, 0, 0]);
  }
}
function hemSection(s, wl, top) {
  if (s.detail === 0) return [[0, top], [0, 0], [wl, 0], [wl, top]];
  if (s.detail === 1) return [[0, top], [0, 55e-4], [16e-4, 16e-4], [55e-4, 0], [wl, 0], [wl, top]];
  const n = s.seg(6, 2);
  return [[0, top], [0, 0.0205], [-13e-4, 0.019], [-13e-4, 55e-4], ...arc(42e-4, 55e-4, 55e-4, Math.PI, Math.PI * 1.5, n).slice(1), [wl - 3e-3, 0], ...arc(wl - 3e-3, 3e-3, 3e-3, -Math.PI / 2, 0, Math.max(2, n - 2)).slice(1), [wl, top]];
}
function cornerPost(s, r, x, z, w, d, y0, y1) {
  if (r <= 0) return;
  const t0 = Math.atan2(x < w / 2 ? -1 : 1, z > -d / 2 ? 1 : -1) - Math.PI / 4;
  s.add(palette().ss, new THREE9.CylinderGeometry(r, r, y1 - y0, s.seg(8, 4), 1, true, t0, Math.PI / 2), [x, (y0 + y1) / 2, z]);
}
function standingSeam(s) {
  return [[-0.013, 6e-4], [-24e-4, 6e-4], [-24e-4, 0.019], ...arc(0, 0.019, 24e-4, Math.PI, 0, s.seg(6, 3)).slice(1, -1), [24e-4, 0.019], [24e-4, 6e-4], [0.013, 6e-4]];
}
function seamPositions(w, pitch, blocked) {
  const n = Math.round(w / pitch);
  const out = [];
  for (let i = 1; i < n; i++) {
    let x = w * i / n;
    for (let k = 0; k < 40; k++) {
      const hit = blocked.find(([a, b]) => x > a && x < b);
      if (!hit) break;
      const want = w * i / n;
      x = Math.abs(hit[0] - want) < Math.abs(hit[1] - want) ? hit[0] - 5e-3 : hit[1] + 5e-3;
    }
    if (x > 0.15 && x < w - 0.15 && !blocked.some(([a, b]) => x > a && x < b) && !out.some((q) => Math.abs(q - x) < 0.3)) out.push(x);
  }
  return out;
}
function typeOneHood(island) {
  return (s, e) => {
    const p = palette();
    const { w, d, h } = e;
    const hb = h - 0.07;
    const T2 = 12e-4;
    const wall = 0.025;
    const D = island ? d / 2 : d;
    const mua = 0.2;
    const perf = perforatedSheet(65e-4, 0.55);
    const r = s.fine(1) ? 12e-4 : 0;
    const L2 = hoodLamps();
    const yH = 0.035;
    const R = s.detail ? wall : 0;
    const ceil = hb - T2;
    const corners = island ? [[0, 0], [w, 0], [w, -d], [0, -d]] : [[0, -d], [0, 0], [w, 0], [w, -d]];
    s.add(p.ss, pathSweep(hemSection(s, wall, yH), filletPath(corners, R, s.seg(8, 2), island), 0, island));
    const posts = island ? [[R, -R], [w - R, -R], [w - R, -d + R], [R, -d + R]] : [[R, -R], [w - R, -R]];
    for (const [x, z] of posts) cornerPost(s, R, x, z, w, d, yH, ceil);
    for (const [x0, sg] of [
      [0, 1],
      [w, -1]
    ]) {
      blk(s, p.ss, [x0, yH, island ? -d + R : -d + T2], [x0 + sg * T2, ceil, -R], r);
      blk(s, p.ss, [x0 + sg * (wall - T2), yH, island ? -d + mua : -d + T2], [x0 + sg * wall, ceil, -mua], r);
      if (!island) blk(s, p.ss, [x0, yH, -d], [x0 + sg * wall, ceil, -d + T2], 0);
    }
    if (!island) blk(s, p.ss, [wall, 0, -d], [w - wall, ceil, -d + T2], r);
    const nEx = Math.max(1, Math.round(w / 3.6));
    const exW = island ? 0.6 : 0.5;
    const exZ = island ? [-d / 2 - 0.2, -d / 2 + 0.2] : [-d + 0.05, -d + 0.3];
    const exhausts = [];
    for (let i = 0; i < nEx; i++) {
      const xc = w * (i + 0.5) / nEx;
      exhausts.push([xc - exW / 2, xc + exW / 2, exZ[0], exZ[1]]);
    }
    const nMua = Math.max(1, Math.round(w / 2.4));
    const muas = [];
    for (let i = 0; i < nMua; i++) {
      const xc = w * (i + 0.5) / nMua;
      muas.push([xc - 0.25, xc + 0.25, -mua + 0.04, -0.04]);
      if (island) muas.push([xc - 0.25, xc + 0.25, -d + 0.04, -d + mua - 0.04]);
    }
    const Rb = island ? R : 0;
    const top = planShape(filletPath([[0, 0], [w, 0], [w, -d], [0, -d]], [R, R, Rb, Rb], s.seg(8, 2), true));
    for (const [x0, x1, z0, z1] of [...exhausts, ...muas]) top.holes.push(rectPath(new THREE9.Path(), x1 - x0, z1 - z0, 0, (x0 + x1) / 2, -(z0 + z1) / 2, true));
    const tg = plate(s, top, T2, 0, 8);
    tg.rotateX(-Math.PI / 2);
    s.add(p.ss, tg, [0, ceil, 0]);
    for (const [x0, x1, z0, z1] of exhausts) ductCollar(s, x0, x1, z0, z1, hb, h);
    for (const [x0, x1, z0, z1] of muas) {
      ductCollar(s, x0, x1, z0, z1, hb, h - 0.03);
      if (s.fine(2)) {
        s.add(p.ssDull, rbox(s, x1 - x0 - 6e-3, 15e-4, (z1 - z0) * 0.9, 4e-4), [(x0 + x1) / 2, hb + 0.03, (z0 + z1) / 2], [0.5, 0, 0]);
        s.add(p.ssDull, cyl(s, 3e-3, x1 - x0 - 16e-4, "x", 8), [(x0 + x1) / 2, hb + 0.03, (z0 + z1) / 2]);
        s.add(p.brass, rbox(s, 0.02, 8e-3, 8e-4, 2e-4), [(x0 + x1) / 2, hb + 0.045, z0 + 0.012]);
      }
    }
    const nh = Math.max(1, Math.round(w / 2.4));
    const lugX = [];
    for (let i = 0; i <= nh; i++) lugX.push(0.1 + (w - 0.2) * i / nh);
    for (const x of lugX) for (const z of [-0.09, -d + 0.09]) hangerClip(s, x, hb, z, h + 0.14);
    const xj = w > 4.9 ? w / 2 : -1;
    if (xj > 0) {
      blk(s, p.ss, [xj - 0.02, yH, 0], [xj + 0.02, ceil, 22e-4], 8e-4);
      for (const sx of [-1, 1]) blk(s, p.ss, [xj + sx * 15e-4, ceil - 0.03, -d + 2e-3], [xj + sx * 35e-4, ceil, -2e-3], 0);
      if (s.fine(2))
        for (let z = -0.25; z > -d + 0.1; z -= 0.15) {
          s.add(p.ssBright, hex(6e-3, 0.012, "x"), [xj, ceil - 0.015, z]);
        }
    }
    const filter = baffleFilter(s);
    const phi = Math.PI / 2 - SLOPE;
    const cphi = Math.cos(phi);
    const yb = 0.1;
    const zb = island ? -D + 0.062 : -D + 0.08;
    const zpf = zb + 0.302;
    const zl = -mua - 0.17;
    const zf = zpf + 0.1;
    const yf = hb - 0.06;
    const zc = zpf + 0.035;
    const yc = hb - 0.035;
    const nl = Math.max(1, Math.round((w - 2 * wall) / 1.2));
    const lx = [];
    for (let i = 0; i < nl; i++) lx.push(wall + (w - 2 * wall) * (i + 0.5) / nl);
    const usable = w - 2 * wall - 0.01;
    const nfl = Math.max(1, Math.floor(usable / FW));
    const fx0 = (w - nfl * FW) / 2;
    const cupX = w - wall - 0.08;
    const side = () => {
      blk(s, p.ss, [wall, 0, -mua], [w - wall, ceil, -mua + T2], r);
      blk(s, p.ss, [wall, 0, -mua + T2], [w - wall, T2, -wall], 0);
      blk(s, p.ss, [R, 0.305, -T2], [w - R, ceil, 0], r);
      const nSec = Math.max(1, Math.round((w - 2 * wall) / 1.22));
      const secW = (w - 2 * wall - 0.03) / nSec;
      const mull = (a, b) => blk(s, p.ss, [a, yH, -T2], [b, 0.305, 0], r);
      mull(R, wall + 0.03);
      mull(w - wall - 0.03, w - R);
      for (let i = 1; i < nSec; i++) mull(wall + secW * i, wall + 0.03 + secW * i);
      for (let i = 0; i < nSec; i++) {
        const xa2 = wall + 0.03 + secW * i;
        const xb2 = xa2 + secW - 0.03;
        if (s.fine(1)) blk(s, perf, [xa2 - 6e-3, yH - 4e-3, -58e-4], [xb2 + 6e-3, 0.31, -49e-4], 0);
        else blk(s, p.ssDull, [xa2, yH, -3e-3], [xb2, 0.305, -2e-3], 0);
      }
      blk(s, p.charcoal, [wall, 0.028, -0.075], [w - wall, 0.312, -0.074], 0);
      if (s.fine(2)) for (let i = 0; i <= nSec; i++) for (const y of [yH + 0.012, 0.32]) screw(s, p.ssBright, [wall + 0.015 + secW * i, y, 0], 28e-4);
      for (const x of lx) {
        hoodLight(s, L2, x, ceil, zl);
        lightPool(s, L2, [x, ceil - 3e-3, zl], 1.15, 2 * Math.min(-mua - zl, zl - zpf) - 0.02, [Math.PI / 2, 0, 0]);
        lightPool(s, L2, [x, ceil / 2 + 0.03, -mua - 3e-3], 1.05, ceil - 0.1, [0, Math.PI, 0]);
        if (s.fine(1)) {
          blk(s, p.ssDull, [x - 0.05, hb, zl - 0.05], [x + 0.05, hb + 0.045, zl + 0.05], 2e-3);
          if (s.fine(2)) for (const sx of [-1, 1]) for (const sz of [-1, 1]) screw(s, p.ssBright, [x + sx * 0.04, hb + 0.045, zl + sz * 0.04], 22e-4, [-Math.PI / 2, 0, 0]);
        }
      }
      if (s.fine(1)) {
        s.add(p.ssDull, cyl(s, 9e-3, lx[lx.length - 1] - 0.12, "x", 12), [(0.12 + lx[lx.length - 1]) / 2, hb + 0.034, zl]);
        blk(s, p.ssDull, [0.07, hb, zl - 0.055], [0.17, hb + 0.055, zl + 0.055], 2e-3);
      }
      s.at([0, yb, zb], [phi, 0, 0], () => {
        for (let i = 0; i < nfl; i++) stamp(s, filter, [fx0 + FW * (i + 0.5), 0, 0]);
        for (const [a, b] of [
          [wall, fx0],
          [fx0 + nfl * FW, w - wall]
        ]) {
          if (b - a < 5e-3) continue;
          blk(s, p.ss, [a, 4e-3, -FT], [b, FH - 4e-3, -28e-4], 0);
        }
        sweepX3(s, p.ss, [[0.012, FH - 0.024], [0.012, FH + 6e-3], [-FT - 4e-3, FH + 6e-3], [-FT - 4e-3, FH - 0.012]], 12e-4, wall, w - wall);
        for (const x of lx) lightPool(s, L2, [x, FH * 0.5, 0.012], 1.3, FH * 0.96, [0, 0, 0]);
      });
      blk(s, p.ss, [wall, yb + FH * cphi - 0.012, zpf], [w - wall, ceil, zpf + T2], r);
      blk(s, p.ss, [wall, yb - 6e-3, zb - 0.045], [w - wall, yb - 3e-3, zb + 4e-3], 0);
      const xa = 0.16;
      const xb = w - 0.16;
      s.add(p.chrome, pipe3(s, [[xb, yf, zf], [xa, yf, zf], [xa, h - 6e-3, zf]], 0.0107, 0.035, 12));
      if (s.fine(1)) {
        s.add(p.ssBright, hex(0.017, 0.024), [xa, h - 0.034, zf]);
        s.add(p.ssBright, hex(0.02, 0.012), [xa, hb + 6e-3, zf]);
        if (s.fine(2)) s.add(p.ssBright, hex(0.02, 0.01), [xa, ceil - 5e-3, zf]);
        s.add(p.chrome, cyl(s, 0.0118, 0.012, "x", 12), [xb + 6e-3, yf, zf]);
      }
      const nn = Math.max(2, Math.round((w - 0.4) / 0.6));
      for (let i = 0; i < nn; i++) {
        const x = 0.3 + (w - 0.6) * (i + 0.5) / nn;
        nozzleDrop(s, x, yf, zf, 0.065, [i % 2 ? 0.12 : -0.12, 0, 0]);
      }
      if (s.fine(2)) {
        const nh2 = Math.max(2, Math.round(w / 1.1));
        for (let i = 0; i < nh2; i++) {
          const x = 0.25 + (w - 0.5) * (i + 0.5) / nh2;
          s.add(p.ssBright, cyl(s, 3e-3, hb - yf - 0.0128, "y", 8), [x, (hb + yf + 0.0112) / 2, zf]);
          s.add(p.ssBright, torus(s, 0.0125, 22e-4, "x", Math.PI * 2, 16, 5), [x, yf, zf]);
        }
      }
      const nd = Math.max(2, Math.round((w - 0.4) / 1.3));
      const dx = [];
      for (let i = 0; i < nd; i++) dx.push(0.35 + (w - 0.7) * (i + 0.5) / nd);
      let from = 0.12;
      for (const x of dx) {
        s.add(p.ssDull, cyl(s, 89e-4, x - 0.08 - from, "x", 12), [(from + x - 0.08) / 2, yc, zc]);
        linkDetector(s, x, yc, zc);
        from = x + 0.08;
      }
      s.add(p.alu, cyl(s, 0.028, 0.022, "z", 24), [0.1, yc + 0.012, zc]);
      if (s.fine(1)) s.add(p.alu, cyl(s, 0.022, 4e-3, "z", 24), [0.1, yc + 0.012, zc + 0.013]);
      s.add(p.ssDull, cyl(s, 89e-4, h - 4e-3 - yc - 0.03, "y", 12), [0.1, (h - 4e-3 + yc + 0.03) / 2, zc]);
      if (s.fine(1)) s.add(p.ssDull, hex(0.016, 0.014), [0.1, hb + 7e-3, zc]);
    };
    side();
    if (island) s.at([w, 0, -d], [0, Math.PI, 0], side);
    const gut = sheetOutline([[0, 6e-4], [0.018, 6e-4], [0.0194, 2e-3], [0.0194, 0.014], ...arc(0.0172, 0.014, 22e-4, 0, Math.PI, s.seg(5, 2)).slice(1)], 12e-4);
    const gPath = island ? [[wall, -mua], [w - wall, -mua], [w - wall, -d + mua], [wall, -d + mua]] : [[wall, -d + T2], [wall, -mua], [w - wall, -mua], [w - wall, -d + T2]];
    if (s.detail) s.add(p.ss, pathSweep(gut, gPath, 0, island));
    const nArc = s.seg(6, 2);
    let zcup;
    if (island) {
      const zm = -d / 2;
      const b = 0.082;
      sweepX3(s, p.ss, [[zm - b + 7e-3, 0.116], [zm - b, 0.11], [zm - b, 0.075], ...arc(zm - b + 0.015, 0.075, 0.015, Math.PI, Math.PI * 1.5, nArc).slice(1), [zm + b - 0.015, 0.06], ...arc(zm + b - 0.015, 0.075, 0.015, -Math.PI / 2, 0, nArc).slice(1), [zm + b, 0.11], [zm + b - 7e-3, 0.116]], 12e-4, wall, w - wall);
      zcup = zm;
    } else {
      const zt = -D + 4e-3;
      sweepX3(s, p.ss, [[zt, 0.135], [zt, 0.075], ...arc(zt + 0.015, 0.075, 0.015, Math.PI, Math.PI * 1.5, nArc).slice(1), [zt + 0.08, 0.06], ...arc(zt + 0.08, 0.075, 0.015, -Math.PI / 2, 0, nArc).slice(1), [zt + 0.095, 0.11], [zt + 0.088, 0.116]], 12e-4, wall, w - wall);
      zcup = zt + 0.0475;
    }
    if (s.fine(1)) for (const x of [wall + 8e-4, w - wall - 8e-4]) blk(s, p.ss, [x - 6e-4, 0.062, zcup - (island ? 0.08 : 0.045)], [x + 6e-4, 0.108, zcup + (island ? 0.08 : 0.045)], 0);
    s.add(p.ss, cyl(s, 0.011, 0.02, "y", 16), [cupX, 0.052, zcup]);
    s.add(p.ss, lathe(s, [
      [0, 4e-3],
      [0.032, 4e-3],
      [0.036, 65e-4],
      [0.0385, 0.012],
      [0.0395, 0.05],
      [0.0412, 0.0515],
      [0.0412, 0.0535],
      [0.0392, 0.0535],
      [0.0375, 0.05],
      [0.0365, 0.0125],
      [0.0345, 95e-4],
      [0, 95e-4]
    ], 32), [cupX, 0, zcup]);
    if (s.fine(1)) {
      s.add(p.ssBright, torus(s, 0.0425, 2e-3, "y", Math.PI * 2, 32, 5), [cupX, 0.04, zcup]);
      for (const sz of [-1, 1]) s.add(p.ssBright, pipe3(s, [[cupX, 0.04, zcup + sz * 0.0425], [cupX, 0.062, zcup + sz * 0.0425]], 22e-4, 4e-3, 6));
      if (s.fine(2)) {
        s.add(p.ssBright, pipe3(s, [[cupX - 0.04, 0.03, zcup], [cupX - 0.042, 0.06, zcup], [cupX, 0.075, zcup], [cupX + 0.042, 0.06, zcup], [cupX + 0.04, 0.03, zcup]], 14e-4, 0.01, 6));
        s.add(greaseMat(), cyl(s, 0.0368, 2e-3, "y", 28), [cupX, 0.034, zcup]);
      }
    }
    for (const [x0, x1, z0, z1] of exhausts) {
      const xc = (x0 + x1) / 2;
      const zm = (z0 + z1) / 2;
      const xp = x1 + 0.06;
      s.add(p.chrome, pipe3(s, [[xp, h - 6e-3, zm], [xp, hb - 0.05, zm], [xc, hb - 0.05, zm], [xc, hb - 5e-3, zm]], 86e-4, 0.03, 12));
      if (s.fine(1)) {
        s.add(p.ssBright, hex(0.017, 0.012), [xp, hb + 6e-3, zm]);
        s.add(p.ssBright, hex(0.0115, 0.014), [xc, hb + 2e-3, zm]);
        s.add(p.rubber, cyl(s, 88e-4, 0.01, "y", 14), [xc, hb + 0.014, zm]);
      }
    }
    if (s.fine(1)) {
      const blocked = [
        ...muas.map(([x0, x1]) => [x0 - 0.045, x1 + 0.045]),
        ...exhausts.map(([x0, x1]) => [x0 - 0.045, x1 + 0.095]),
        ...lx.map((x) => [x - 0.065, x + 0.065]),
        ...lugX.map((x) => [x - 0.05, x + 0.05]),
        [0.05, 0.19],
        [w - 0.19, w - 0.05]
      ];
      if (xj > 0) blocked.push([xj - 0.3, xj + 0.3]);
      const seams = seamPositions(w, 1.22, blocked);
      if (xj > 0) seams.push(xj);
      for (const x of seams) sweepZ2(s, p.ss, standingSeam(s), 12e-4, -d + 4e-3, -4e-3, x, hb);
    }
    dataPlate3(s, [wall + 2e-4, hb * 0.55, -mua - 0.12], [0, Math.PI / 2, 0], 0.1, 0.06);
    return lampHooks;
  };
}
var greaseM = null;
function greaseMat() {
  if (!greaseM) {
    greaseM = new THREE9.MeshStandardMaterial({ color: 4860940, roughness: 0.18, metalness: 0 });
    greaseM.userData.uv = "own";
  }
  return greaseM;
}
var condensateHood = (s, e) => {
  const p = palette();
  const { w, d, h } = e;
  const hb = h - 0.065;
  const T2 = 12e-4;
  const wall = 0.035;
  const gy = 0.02;
  const yH = 0.035;
  const ceil = hb - T2;
  const r = s.fine(1) ? 12e-4 : 0;
  const R = s.detail ? wall : 0;
  const L2 = hoodLamps();
  s.add(p.ss, pathSweep(hemSection(s, wall, yH), filletPath([[0, 0], [w, 0], [w, -d], [0, -d]], R, s.seg(8, 2), true), 0, true));
  for (const [x, z] of [[R, -R], [w - R, -R], [w - R, -d + R], [R, -d + R]]) cornerPost(s, R, x, z, w, d, yH, ceil);
  blk(s, p.ss, [R, yH, -T2], [w - R, ceil, 0], r);
  blk(s, p.ss, [R, yH, -d], [w - R, ceil, -d + T2], r);
  for (const x of [0, w - T2]) blk(s, p.ss, [x, yH, -d + R], [x + T2, ceil, -R], r);
  blk(s, p.ss, [wall, yH, -wall], [w - wall, ceil, -wall + T2], r);
  blk(s, p.ss, [wall, yH, -d + wall - T2], [w - wall, ceil, -d + wall], r);
  for (const x of [wall - T2, w - wall]) blk(s, p.ss, [x, yH, -d + wall], [x + T2, ceil, -wall], r);
  const cx0 = w / 2 - 0.225;
  const cx1 = w / 2 + 0.225;
  const cz0 = -d + 0.06;
  const cz1 = -d + 0.34;
  const top = planShape(filletPath([[0, 0], [w, 0], [w, -d], [0, -d]], R, s.seg(8, 2), true));
  top.holes.push(rectPath(new THREE9.Path(), cx1 - cx0, cz1 - cz0, 0, (cx0 + cx1) / 2, -(cz0 + cz1) / 2, true));
  const tg = plate(s, top, T2, 0, 8);
  tg.rotateX(-Math.PI / 2);
  s.add(p.ss, tg, [0, ceil, 0]);
  ductCollar(s, cx0, cx1, cz0, cz1, hb, h);
  const n = s.fine(2) ? 6 : 2;
  const gut = [[6e-4, 0.065], [6e-4, gy + 8e-3], ...arc(86e-4, gy + 8e-3, 8e-3, Math.PI, Math.PI * 1.5, n).slice(1), [0.037, gy], ...arc(0.037, gy + 8e-3, 8e-3, -Math.PI / 2, 0, n).slice(1), [0.045, gy + 0.035], ...arc(0.041, gy + 0.035, 4e-3, 0, Math.PI, 3).slice(1)];
  s.add(p.ss, pathSweep(sheetOutline(gut, 12e-4), [[wall, -wall], [w - wall, -wall], [w - wall, -d + wall], [wall, -d + wall]], 0, true));
  const dx = w - wall - 0.022;
  const dz = -wall - 0.022;
  s.add(p.ss, cyl(s, 0.017, 0.012, "y", 20), [dx, gy - 66e-4, dz]);
  s.add(p.ssDull, cyl(s, 0.0167, 8e-3, "y", 20), [dx, 6e-3, dz]);
  if (s.fine(1)) s.add(p.ssDull, hex(0.02, 6e-3), [dx, 35e-4, dz]);
  const [za, ya] = [-d + 0.55, hb - 0.095];
  const [zb, yb] = [-d + 0.058, 0.16];
  const Lb = Math.hypot(za - zb, ya - yb);
  const ang = Math.atan2(ya - yb, za - zb);
  s.at([w / 2, yb, zb], [-ang, 0, 0], () => {
    blk(s, p.ss, [-w / 2 + wall + 0.05, -8e-4, 0], [w / 2 - wall - 0.05, 8e-4, Lb], r);
    s.add(p.ss, cyl(s, 4e-3, w - 2 * wall - 0.1, "x", 12), [0, 3e-3, Lb]);
    blk(s, p.ss, [-w / 2 + wall + 0.05, -0.018, -8e-4], [w / 2 - wall - 0.05, -8e-4, 8e-4], 4e-4);
  });
  for (const x of [wall + 0.08, w - wall - 0.08]) {
    s.add(p.ss, pipe3(s, [[x, ceil, za - 0.03], [x, ya + 4e-3, za - 0.03]], 25e-4, 0.01, 8));
    s.add(p.ss, pipe3(s, [[x, ceil, zb + 0.12], [x, yb + 0.12 * Math.tan(ang) + 4e-3, zb + 0.12]], 25e-4, 0.01, 8));
  }
  hoodLight(s, L2, w / 2, ceil, -0.3);
  lightPool(s, L2, [w / 2, ceil - 3e-3, -0.3], Math.min(1.1, w - 2 * wall - 0.1), 0.5, [Math.PI / 2, 0, 0]);
  lightPool(s, L2, [w / 2, (ceil + 0.07) / 2, -wall - 3e-3], Math.min(1, w - 2 * wall - 0.1), ceil - 0.1, [0, Math.PI, 0]);
  if (s.fine(1)) blk(s, p.ssDull, [w / 2 - 0.05, hb, -0.35], [w / 2 + 0.05, hb + 0.045, -0.25], 2e-3);
  for (const x of [0.1, w - 0.1]) for (const z of [-0.09, -d + 0.09]) hangerClip(s, x, hb, z, h + 0.14);
  dataPlate3(s, [wall + 2e-4, hb * 0.55, -0.25], [0, Math.PI / 2, 0], 0.09, 0.055);
  return lampHooks;
};
register({
  "NSF-HOOD-TYPE2-CONDENSATE": condensateHood,
  "NSF-HOOD-TYPE2-CONDENSATE-60IN": condensateHood,
  "NSF-HOOD-TYPE1-CANOPY": typeOneHood(false),
  "NSF-HOOD-TYPE1-CANOPY-96IN": typeOneHood(false),
  "NSF-HOOD-TYPE1-CANOPY-144IN": typeOneHood(false),
  "NSF-HOOD-TYPE1-CANOPY-168IN": typeOneHood(false),
  "NSF-HOOD-TYPE1-CANOPY-288IN": typeOneHood(false),
  "NSF-HOOD-TYPE1-ISLAND-144IN": typeOneHood(true),
  "NSF-HOOD-TYPE1-ISLAND-120IN": typeOneHood(true)
});
function sinkRim(s) {
  const n = s.fine(2) ? s.seg(10, 3) : 3;
  return [[0.018, -0.012], [0.018, 0.02], ...arc(9e-3, 0.02, 9e-3, 0, Math.PI, n).slice(1), [0, -0.04], ...arc(6e-3, -0.04, 6e-3, Math.PI, Math.PI * 1.5, s.fine(2) ? 3 : 1).slice(1), [0.018, -0.046]];
}
function splashFaucet(s, x, y, z, spout, name) {
  const p = palette();
  const c = 0.1016;
  const zb = z + 0.034;
  if (s.detail === 0) {
    s.add(p.chrome, new THREE9.BoxGeometry(2 * c + 0.04, 0.03, 0.034), [x, y, z + 0.02]);
    if (!spout) return;
    const j2 = s.joint(name, [x, y + 0.03, zb]);
    j2.add(p.chrome, new THREE9.BoxGeometry(0.02, 0.02, spout), [0, 0.03, spout / 2]);
    return;
  }
  for (const sx of [-1, 1]) {
    s.add(p.chrome, cyl(s, 0.011, 0.036, "z", 16, 0.011, true), [x + sx * c, y, z + 0.018]);
    if (s.fine(2)) s.add(p.chrome, cyl(s, 0.019, 4e-3, "z", 20), [x + sx * c, y, z + 2e-3]);
    const bonnet = s.fine(2) ? [[0.016, -0.012], [0.017, 0.012], [0.013, 0.02], [85e-4, 0.024], [85e-4, 0.04], [0, 0.04]] : [[0.017, -0.012], [0.016, 0.018], [85e-4, 0.024], [0, 0.04]];
    s.add(p.chrome, lathe(s, bonnet, s.fine(2) ? 20 : 16), [x + sx * c, y, zb]);
    s.at([x + sx * c, y + 0.042, zb], [0, sx * 0.55, 0], () => {
      s.add(p.chrome, cyl(s, 0.011, 0.012, "y", 16), [0, 0, 0]);
      s.add(p.chrome, taperBlade(s, 0.105, 0.016, 0.022, 4e-3), [0, 4e-3, 0], [0, -Math.PI / 2, 0]);
      if (s.fine(2)) s.add(sx < 0 ? p.ledRed : p.enamel, cyl(s, 65e-4, 12e-4, "y", 14), [0, 66e-4, 0]);
    });
  }
  s.add(p.chrome, cyl(s, 0.0135, 2 * c, "x", 20, 0.0135, true), [x, y, zb]);
  if (!spout) return;
  s.add(p.chrome, cyl(s, 0.015, 0.03, "y", 20), [x, y + 0.016, zb]);
  const j = s.joint(name, [x, y + 0.03, zb]);
  j.add(p.chrome, cyl(j, 0.0125, 0.03, "y", 18), [0, 0.012, 0]);
  j.add(p.chrome, pipe3(j, [[0, 0.024, 0], [0, 0.03, 0.03], [0, 0.03, spout - 0.03], [0, -5e-3, spout]], 95e-4, 0.025, 14));
  j.add(p.chrome, cyl(j, 0.012, 0.02, "y", 16), [0, -0.012, spout]);
  if (j.fine(2)) j.add(p.enamel, cyl(j, 8e-3, 1e-3, "y", 14), [0, -0.0225, spout]);
}
function taperBlade(s, len, w0, w1, t) {
  const sh = new THREE9.Shape();
  sh.moveTo(0, -w0 / 2);
  sh.lineTo(len - w1 / 2, -w1 / 2);
  sh.quadraticCurveTo(len, -w1 / 2, len, 0);
  sh.quadraticCurveTo(len, w1 / 2, len - w1 / 2, w1 / 2);
  sh.lineTo(0, w0 / 2);
  sh.lineTo(0, -w0 / 2);
  const g = plate(s, sh, t, s.fine(2) ? 12e-4 : 0, 8);
  g.rotateX(-Math.PI / 2);
  return g;
}
function preRinse(s, x, y, z, top, reach, wallZ) {
  const p = palette();
  splashFaucet(s, x, y, z, 0, "");
  const zr = z + 0.034;
  const yr = top - reach / 2 - 0.052;
  if (s.detail === 0) {
    rod2(s, p.chrome, 0.011, yr - y, "y", [x, (y + yr) / 2, zr]);
    const R0 = reach / 2;
    const pts2 = [];
    for (let i = 0; i <= 6; i++) {
      const a = Math.PI - Math.PI * i / 6;
      pts2.push(new THREE9.Vector3(x, yr + 0.03 + R0 * Math.sin(a), zr + R0 + R0 * Math.cos(a)));
    }
    s.add(p.ssBright, new THREE9.TubeGeometry(new THREE9.CatmullRomCurve3(pts2), 6, 0.019, 4, false));
    rod2(s, p.rubber, 9e-3, yr + 0.03 - y - 0.1, "y", [x, (yr + 0.03 + y + 0.1) / 2, zr + reach]);
    s.add(p.chrome, new THREE9.BoxGeometry(0.035, 0.12, 0.035), [x, y + 0.06, zr + reach]);
    return;
  }
  s.add(p.chrome, cyl(s, 0.0105, yr - y, "y", 18), [x, (y + yr) / 2, zr]);
  s.add(p.chrome, cyl(s, 0.015, 0.04, "y", 18), [x, y + 0.02, zr]);
  const yt = y + 0.11;
  s.add(p.chrome, cyl(s, 0.0145, 0.04, "y", 18), [x, yt, zr]);
  s.add(p.chrome, pipe3(s, [[x, yt, zr], [x, yt, zr + 0.25], [x, yt - 0.03, zr + 0.27]], 85e-4, 0.02, 12));
  const yw = yr - 0.11;
  s.add(p.chrome, torus(s, 0.014, 35e-4, "y", Math.PI * 2, 24, 6), [x, yw, zr]);
  s.add(p.chrome, cyl(s, 6e-3, zr - wallZ - 0.01, "z", 12), [x, yw, (zr + wallZ) / 2 - 5e-3]);
  s.add(p.chrome, cyl(s, 0.026, 6e-3, "z", 24), [x, yw, wallZ + 3e-3]);
  if (s.fine(2)) for (const sx of [-1, 1]) screw(s, p.ssBright, [x + sx * 0.016, yw, wallZ + 6e-3], 25e-4);
  s.add(p.chrome, cyl(s, 0.014, 0.03, "y", 18), [x, yr + 0.012, zr]);
  const R = reach / 2;
  const cz = zr + R;
  const cy = yr + 0.03;
  const pts = [];
  const nArc = s.seg(40, 12);
  for (let i = 0; i <= nArc; i++) {
    const a = Math.PI - Math.PI * i / nArc;
    pts.push(new THREE9.Vector3(x, cy + R * Math.sin(a), cz + R * Math.cos(a)));
  }
  const arcCurve = new THREE9.CatmullRomCurve3(pts);
  const coilR = 0.019;
  if (!s.fine(2)) s.add(p.ssBright, new THREE9.TubeGeometry(arcCurve, 14, coilR, 6, false));
  else s.add(p.rubber, new THREE9.TubeGeometry(arcCurve, 40, 85e-4, 8, false));
  const pitch = 0.0135;
  const turns = s.fine(2) ? Math.round(arcCurve.getLength() / pitch) : 0;
  const per = 7;
  const hp = [];
  const side = new THREE9.Vector3(1, 0, 0);
  const tv = new THREE9.Vector3();
  const nv = new THREE9.Vector3();
  for (let i = 0; turns && i <= turns * per; i++) {
    const u = i / (turns * per);
    const c = arcCurve.getPointAt(u);
    arcCurve.getTangentAt(u, tv);
    nv.crossVectors(tv, side).normalize();
    const a = i / per * Math.PI * 2;
    hp.push(c.clone().addScaledVector(side, Math.cos(a) * coilR).addScaledVector(nv, Math.sin(a) * coilR));
  }
  if (turns) s.add(p.ssBright, new THREE9.TubeGeometry(new THREE9.CatmullRomCurve3(hp), turns * per, 28e-4, 4, false));
  const zh = cz + R;
  const yh = y + 0.1;
  s.add(p.rubber, cyl(s, 85e-4, cy - yh - 0.13, "y", 12, 85e-4, true), [x, (cy + yh + 0.13) / 2, zh]);
  s.add(p.chrome, cyl(s, 0.011, 0.02, "y", 16, 0.011, true), [x, yh + 0.125, zh]);
  const head = s.fine(2) ? [[0, 0], [0.024, 0], [0.025, 6e-3], [0.019, 0.02], [0.016, 0.05], [0.016, 0.115], [0.012, 0.12], [0, 0.12]] : [[0, 0], [0.025, 4e-3], [0.017, 0.03], [0.016, 0.118], [0, 0.12]];
  s.add(p.chrome, lathe(s, head, s.fine(2) ? 24 : 16), [x, yh, zh]);
  s.add(p.plastic, cyl(s, 0.0175, 0.06, "y", 20, 0.0175, true), [x, yh + 0.07, zh]);
  s.add(p.chrome, pipe3(s, [[x, yh + 0.035, zh - 0.019], [x, yh + 0.06, zh - 0.034], [x, yh + 0.105, zh - 0.03], [x, yh + 0.112, zh - 0.017]], 45e-4, 0.012, s.fine(2) ? 8 : 5));
  if (s.fine(2)) {
    s.add(p.enamel, cyl(s, 0.019, 1e-3, "y", 20), [x, yh - 4e-4, zh]);
    for (let i = 0; i < 8; i++) {
      const a = i / 8 * Math.PI * 2;
      s.add(p.chrome, cyl(s, 18e-4, 16e-4, "y", 6), [x + Math.cos(a) * 0.011, yh - 1e-3, zh + Math.sin(a) * 0.011]);
    }
  }
}
function leverWaste(s, x, y, z, zBack, zFront, name) {
  const p = palette();
  if (s.detail === 0) return;
  const f2 = s.fine(2);
  if (f2) {
    s.add(p.ss, lathe(s, [[0.0508, 1e-4], [0.0503, 8e-4], [0.047, 24e-4], [0.0385, 24e-4], [0.0356, 12e-4], [0.0352, -6e-3], [0.033, -75e-4]], 40), [x, y, z]);
    s.add(perforatedSheet(42e-4, 0.5), new THREE9.CircleGeometry(0.0335, 32).rotateX(-Math.PI / 2), [x, y - 68e-4, z]);
    s.add(p.enamel, new THREE9.CircleGeometry(0.034, 24).rotateX(-Math.PI / 2), [x, y - 0.018, z]);
    s.add(p.ss, lathe(s, [[65e-4, -7e-3], [68e-4, -2e-3], [58e-4, 42e-4], [35e-4, 58e-4], [0, 6e-3]], 16), [x, y, z]);
  } else {
    s.add(p.ss, cyl(s, 0.05, 25e-4, "y", 20), [x, y + 13e-4, z]);
    s.add(p.enamel, cyl(s, 0.036, 1e-3, "y", 16), [x, y + 3e-3, z]);
  }
  const yv = y - 0.045;
  const body = f2 ? [[0, -0.05], [0.026, -0.05], [0.03, -0.04], [0.034, -0.02], [0.036, 0], [0.034, 0.025], [0.028, 0.04], [0.026, 0.0432], [0, 0.0432]] : [[0, -0.05], [0.03, -0.042], [0.036, 0], [0.027, 0.042], [0, 0.0432]];
  s.add(p.chrome, lathe(s, body, f2 ? 24 : 16), [x, yv, z]);
  s.add(p.chrome, cyl(s, 0.0245, yv - 0.05 - 0.4, "y", f2 ? 24 : 16, 0.0245, true), [x, (yv - 0.05 + 0.4) / 2, z]);
  const yo = y + 0.2;
  if (f2) {
    const cover = roundRect(0.058, 0.03, 0.015);
    for (let i = -2; i <= 2; i++) cover.holes.push(rectPath(new THREE9.Path(), 42e-4, i % 2 ? 0.016 : 0.019, 21e-4, i * 85e-4, 0, true));
    s.add(p.enamel, rbox(s, 0.05, 0.024, 12e-4, 6e-4), [x, yo, zBack + 6e-4]);
    s.add(p.ss, plate(s, cover, 14e-4, 6e-4, 6), [x, yo, zBack + 16e-4]);
    for (const sx of [-1, 1]) screw(s, p.ssBright, [x + sx * 0.022, yo, zBack + 36e-4], 22e-4);
    s.add(p.chrome, pipe3(s, [[x, yo, zBack - 0.012], [x, yo, zBack - 0.03], [x, yv + 0.02, zBack - 0.03], [x, yv + 0.02, z - 0.03]], 0.0125, 0.03, 12));
  }
  s.add(p.chrome, cyl(s, 6e-3, zFront - z - 0.03, "z", 12, 6e-3, true), [x, yv, (z + zFront - 0.03) / 2]);
  if (f2) s.add(p.chrome, cyl(s, 0.012, 0.03, "z", 16), [x, yv, zFront - 0.035]);
  const j = s.joint(name, [x, yv, zFront - 0.02]);
  j.add(p.chrome, cyl(j, 0.01, 0.014, "z", 16), [0, 0, 0]);
  j.add(p.chrome, f2 ? rbox(j, 0.012, 0.095, 0.012, 5e-3) : new THREE9.BoxGeometry(0.012, 0.095, 0.012), [0, 0.035, 6e-3]);
  j.add(p.chrome, ball(j, 0.013, f2 ? 16 : 8), [0, 0.08, 6e-3]);
}
function sinkTop(sp) {
  return (s, e) => {
    const p = palette();
    const { d, h } = e;
    const Y = 0.914;
    const t = 16e-4;
    const S = sp(e);
    const zb0 = -0.075;
    const zb1 = zb0 - S.bdz;
    const zs = -d + 0.03;
    const bx0 = S.bowls[0] - S.bw / 2 - 0.025;
    const bx1 = S.bowls[S.bowls.length - 1] + S.bw / 2 + 0.025;
    const r = 0.025;
    const zc = (zb0 + zb1) / 2;
    const x0 = Math.min(bx0, ...S.boards.map((q) => q[0]));
    const x1 = Math.max(bx1, ...S.boards.map((q) => q[1]));
    const sh = h > 1.3 ? 0.254 : Math.min(0.254, h - Y - 2e-3);
    const finish = () => {
      const water = s.joint("water", [0, Y - t - S.depth, 0]);
      for (const x of S.bowls) {
        const g = s.fine(2) ? new RoundedBoxGeometry2(S.bw - 2e-3, S.depth - 0.035, S.bdz - 2e-3, 1, r - 1e-3) : new THREE9.BoxGeometry(S.bw - 2e-3, S.depth - 0.035, S.bdz - 2e-3);
        g.translate(0, (S.depth - 0.035) / 2, 0);
        water.add(p.water, g, [x, 1e-3, zc]);
      }
      return (b) => {
        const wj = b.joints.get("water");
        if (wj) wj.visible = false;
        return {
          set: (name, v) => {
            if (name === "water" && wj) {
              wj.visible = v > 0.01;
              wj.scale.y = Math.max(0.01, Math.min(1, v));
            } else if (name === "drain") S.bowls.forEach((_, i) => turnJoint(b.joints.get(`waste_${i}`), "z", -Math.max(0, Math.min(1, v)) * (Math.PI / 2)));
          }
        };
      };
    };
    if (s.detail === 0) {
      for (const x of S.bowls) basin(s, p.ss, x, zc, S.bw, S.bdz, S.depth, Y - t, r);
      blk(s, p.ss, [bx0, Y - 0.04, zb0], [bx1, Y, 0], 0);
      blk(s, p.ss, [bx0, Y - 0.04, zs], [bx1, Y, zb1], 0);
      const edges = [bx0, ...S.bowls.flatMap((x) => [x - S.bw / 2, x + S.bw / 2]), bx1];
      for (let i = 0; i < edges.length; i += 2) blk(s, p.ss, [edges[i], Y - 0.04, zb1], [edges[i + 1], Y, zb0], 0);
      for (const [a, b] of S.boards) blk(s, p.ss, [a, Y - 0.04, zs], [b, Y + 0.012, 0], 0);
      blk(s, p.ss, [x0, Y, -d], [x1, Y + sh, zs], 0);
      for (const L2 of S.legs) {
        for (const z of [L2.z0, L2.z1]) gussetLeg(s, L2.x, z, L2.top);
        crossRail(s, [L2.x, 0.2, L2.z1], [L2.x, 0.2, L2.z0]);
      }
      S.faucets.forEach((f, i) => splashFaucet(s, f.x, Y + 0.13, zs, f.spout, `spout_${i}`));
      if (S.preRinse !== void 0) preRinse(s, S.preRinse, Y + 0.13, zs, h, Math.max(0.2, zc - zs - 0.034 + 0.06), -d);
      return finish();
    }
    for (const x of S.bowls) basin(s, p.ss, x, (zb0 + zb1) / 2, S.bw, S.bdz, S.depth, Y - t, r);
    const zr = -1e-3;
    const zu = zr - 0.018;
    const R = 0.025;
    s.add(p.ss, pathSweep(sheetOutline(sinkRim(s), t), filletPath([[x0, zs], [x0, zr], [x1, zr], [x1, zs]], R, s.fine(2) ? 7 : 2), Y - t / 2));
    const boardAt = (x) => S.boards.some(([a, b]) => Math.abs(a - x) < 1e-3 || Math.abs(b - x) < 1e-3);
    const dx0 = bx0 + (boardAt(bx0) ? 0 : 8e-3);
    const dx1 = bx1 - (boardAt(bx1) ? 0 : 8e-3);
    const deck = new THREE9.Shape();
    rectPath(deck, dx1 - dx0, zu - (zs + 8e-3), 0, (dx0 + dx1) / 2, -(zu + zs + 8e-3) / 2);
    for (const x of S.bowls) deck.holes.push(rectPath(new THREE9.Path(), S.bw, S.bdz, r, x, -(zb0 + zb1) / 2, true));
    const dg = plate(s, deck, t, 0, s.fine(2) ? 16 : 8);
    dg.rotateX(-Math.PI / 2);
    s.add(p.ss, dg, [0, Y - t, 0]);
    const rise = 0.015;
    const boardTop = (x) => {
      for (const [a, b] of S.boards) {
        if (x < Math.min(a, b) || x > Math.max(a, b)) continue;
        const outer = Math.abs(a - bx0) < Math.abs(b - bx1) && b <= bx0 + 1e-6 ? a : b;
        const inner = outer === a ? b : a;
        return Y + rise * Math.abs(x - inner) / Math.abs(b - a);
      }
      return null;
    };
    for (const [a, b] of S.boards) {
      const outer = Math.abs(a - bx0) < Math.abs(b - bx1) && b <= bx0 + 1e-6 ? a : b;
      const inner = outer === a ? b : a;
      const sx = outer > inner ? 1 : -1;
      const L0 = Math.abs(b - a);
      const xo = outer - sx * 8e-3;
      const len = Math.abs(xo - inner);
      const xm = (xo + inner) / 2;
      const ang = Math.atan2(rise, L0) * sx;
      const cz = (zs + zu) / 2;
      s.at([xm, Y - t / 2 + rise * Math.abs(xm - inner) / L0, cz], [0, 0, ang], () => blk(s, p.ss, [-len / 2, -t / 2, zs - cz], [len / 2, t / 2, zu - cz], 0));
      const xh = outer - sx * 0.06;
      sweepZ2(s, p.ss, [[-0.035, 0], [-0.018, 0], [-0.018, -0.026], [0.018, -0.026], [0.018, 0], [0.035, 0]], 12e-4, zs + 0.01, -0.05, xh, boardTop(xh) - t - 6e-4);
    }
    const n = s.seg(6, 2);
    const splash = [[zs + 8e-3, 0], ...arc(zs + 8e-3, 8e-3, 8e-3, -Math.PI / 2, -Math.PI, n).slice(1), [zs, sh - 0.03], [zs - 0.026, sh], [-d + 8e-4, sh], [-d + 8e-4, sh - 0.03]];
    sweepX3(s, p.ss, splash, t, x0 + t, x1 - t, Y - t / 2);
    for (const x of [x0, x1]) {
      const cap = new THREE9.Shape([new THREE9.Vector2(-zs, 0), new THREE9.Vector2(-zs, sh - 0.03), new THREE9.Vector2(d - 4e-3, sh), new THREE9.Vector2(d, sh), new THREE9.Vector2(d, 0)]);
      const g = plate(s, cap, t);
      g.rotateY(Math.PI / 2);
      s.add(p.ss, g, [x - (x === x0 ? 0 : t), Y, 0]);
    }
    S.bowls.forEach((x, i) => leverWaste(s, x, Y - t - S.depth, zc, zb1, -1e-3, `waste_${i}`));
    const xa = S.bowls[0];
    const xb = S.bowls[S.bowls.length - 1];
    s.add(p.chrome, pipe3(s, [[xa, 0.4, zc], [xa, 0.37, zc], [xb + 0.12, 0.37, zc], [xb + 0.12, 0.37, -d + 3e-3]], 0.0245, 0.06, s.fine(2) ? 20 : 8));
    for (const x of S.bowls.slice(1)) s.add(p.chrome, cyl(s, 0.03, 0.06, "y", 20), [x, 0.37, zc]);
    const yf = Y + 0.13;
    S.faucets.forEach((f, i) => splashFaucet(s, f.x, yf, zs, f.spout, `spout_${i}`));
    if (S.preRinse !== void 0) preRinse(s, S.preRinse, yf, zs, h, Math.max(0.2, zc - zs - 0.034 + 0.06), -d);
    for (const L2 of S.legs) {
      const bt = boardTop(L2.x);
      const top = bt === null ? L2.top : bt - t - 12e-4 - 0.026 - 2e-4;
      for (const z of [L2.z0, L2.z1]) gussetLeg(s, L2.x, z, top);
      crossRail(s, [L2.x, 0.2, L2.z1], [L2.x, 0.2, L2.z0]);
    }
    dataPlate3(s, [x1 - 0.09, Y - 0.021, zr + 8e-4 + 2e-4], [0, 0, 0], 0.06, 0.022);
    return finish();
  };
}
var threeCompartment = sinkTop((e) => {
  const board = 0.26;
  const bw = (e.w - 2 * board - 2 * 0.025 - 2 * 0.03) / 3;
  const bowls = [0, 1, 2].map((i) => board + 0.025 + bw / 2 + i * (bw + 0.03));
  const zc = -0.075 - 0.26;
  return {
    bowls,
    bw,
    bdz: 0.52,
    depth: 0.305,
    boards: [
      [0, board],
      [e.w - board, e.w]
    ],
    faucets: [{ x: (bowls[1] + bowls[2]) / 2, spout: 0.3 }],
    preRinse: bowls[0],
    legs: [
      { x: 0.05, z0: -0.06, z1: -e.d + 0.08, top: 0.914 - 0.03 },
      { x: e.w - 0.05, z0: -0.06, z1: -e.d + 0.08, top: 0.914 - 0.03 },
      { x: board + 0.075, z0: zc + 0.2, z1: zc - 0.2, top: 0.914 - 16e-4 - 0.305 - 16e-4 },
      { x: e.w - board - 0.075, z0: zc + 0.2, z1: zc - 0.2, top: 0.914 - 16e-4 - 0.305 - 16e-4 }
    ]
  };
});
var vegPrepSink = sinkTop((e) => {
  const bw = 0.56;
  const bowls = [0.03 + 0.025 + bw / 2];
  const zc = -0.075 - 0.26;
  return {
    bowls,
    bw,
    bdz: 0.52,
    depth: 0.33,
    boards: [[0.03 + 0.05 + bw, e.w]],
    faucets: [{ x: bowls[0], spout: 0.25 }],
    legs: [
      { x: 0.1, z0: zc + 0.2, z1: zc - 0.2, top: 0.914 - 32e-4 - 0.33 },
      { x: 0.03 + 0.05 + bw - 0.07, z0: zc + 0.2, z1: zc - 0.2, top: 0.914 - 32e-4 - 0.33 },
      { x: e.w - 0.05, z0: -0.06, z1: -e.d + 0.08, top: 0.914 - 0.03 }
    ]
  };
});
function workTable(opts) {
  return (s, e) => {
    const p = palette();
    const { w, d } = e;
    const Y = 0.914;
    const t = 16e-4;
    const zs = -d + 0.025;
    const legX = opts.legs === 6 ? [0.055, w / 2, w - 0.055] : [0.055, w - 0.055];
    const sm = opts.shelf === "galv" ? p.ssDull : p.ss;
    const ys = 0.254;
    const ts = 12e-4;
    const sx0 = 0.024;
    const sx1 = w - 0.024;
    const sz0 = -d + 0.028;
    const sz1 = -0.028;
    if (s.detail === 0) {
      blk(s, p.ss, [0, Y - 0.04, -d], [w, Y, 0], 0);
      if (opts.splash) blk(s, p.ss, [0, Y, -d], [w, Y + opts.splash, -d + 0.025], 0);
      for (const x of legX) for (const z of [-0.06, -d + 0.06]) gussetLeg(s, x, z, Y - 0.04);
      blk(s, sm, [sx0, ys - 0.032, sz0], [sx1, ys, sz1], 0);
      return;
    }
    const fine = s.fine(2);
    const back = opts.edge === "bull" ? 0.02 : 0.03;
    const R = 0.045;
    const fn = fine ? 7 : 2;
    const edge = sheetOutline((opts.edge === "bull" ? bullNose(s, back) : marineEdge(s, back)).map(([z, y]) => [-z, y]), t);
    const plan = opts.splash ? [[0, -d], [0, 0], [w, 0], [w, -d]] : [[0, 0], [w, 0], [w, -d], [0, -d]];
    const edgePath = filletPath(plan, R, fn, !opts.splash);
    s.add(p.ss, pathSweep(edge, edgePath, Y - t / 2, !opts.splash));
    const topLine = opts.splash ? offsetPath(filletPath([[0, zs + 8e-3], [0, 0], [w, 0], [w, zs + 8e-3]], R, fn), back) : offsetPath(edgePath, back, true);
    const tg = plate(s, planShape(topLine), t);
    tg.rotateX(-Math.PI / 2);
    s.add(p.ss, tg, [0, Y - t, 0]);
    if (opts.splash) {
      const sh = opts.splash;
      const n = s.seg(6, 2);
      sweepX3(s, p.ss, [[zs + 8e-3, 0], ...arc(zs + 8e-3, 8e-3, 8e-3, -Math.PI / 2, -Math.PI, n).slice(1), [zs, sh - 0.025], [zs - 0.024, sh - 1e-3], [-d + 8e-4, sh - 1e-3], [-d + 8e-4, sh - 0.025]], t, t, w - t, Y - t / 2);
      for (const x of [0, w - t]) {
        const cap = new THREE9.Shape([[-zs, 0], [-zs, sh - 0.025], [d - 1e-3, sh], [d, sh], [d, 0]].map(([u, v]) => new THREE9.Vector2(u, v)));
        const g = plate(s, cap, t);
        g.rotateY(Math.PI / 2);
        s.add(p.ss, g, [x, Y - t, 0]);
      }
    }
    const hats = [...legX];
    for (let i = 0; i < legX.length - 1; i++) {
      const span = legX[i + 1] - legX[i];
      const k = Math.round(span / 0.6);
      for (let j = 1; j < k; j++) hats.push(legX[i] + span * j / k);
    }
    const hatY = Y - t;
    const hz0 = -d + 0.045;
    for (const x of hats) sweepZ2(s, p.ss, [[-0.04, 0], [-0.02, 0], [-0.02, -0.03], [0.02, -0.03], [0.02, 0], [0.04, 0]], 12e-4, hz0, -0.045, x, hatY - 6e-4);
    const zf = -0.06;
    const zr = -d + 0.06;
    for (const x of legX) for (const z of [zf, zr]) gussetLeg(s, x, z, hatY - 0.031);
    const nb = fine ? 4 : 1;
    const lip = sheetOutline([[0.02, 0], [4e-3, 0], ...arc(4e-3, -4e-3, 4e-3, Math.PI / 2, Math.PI, nb).slice(1), [0, -0.029], ...arc(3e-3, -0.029, 3e-3, Math.PI, Math.PI * 1.5, nb).slice(1), [0.012, -0.032]], ts);
    const shelfPath = [[sx0, sz1], [sx1, sz1], [sx1, sz0], [sx0, sz0]];
    s.add(sm, pathSweep(lip, shelfPath, ys - ts / 2, true));
    const sg = plate(s, planShape(offsetPath(shelfPath, 0.02, true)), ts);
    sg.rotateX(-Math.PI / 2);
    s.add(sm, sg, [0, ys - ts, 0]);
    const gp = fine ? [[LEG_R + 12e-4, 0], [LEG_R + 2e-3, 3e-3], [LEG_R + 25e-4, 0.022], [0.0245, 0.031], [0.0272, 0.0345], [0.028, 0.0365], [0.028, 0.0378], [0, 0.0378]] : [[LEG_R + 15e-4, 0], [LEG_R + 25e-4, 0.022], [0.028, 0.035], [0, 0.0378]];
    for (const x of legX)
      for (const z of [zf, zr]) {
        s.add(sm, lathe(s, gp, fine ? 24 : 14), [x, ys - ts - 0.0378, z]);
        if (fine) {
          const sz = z > -d / 2 ? -1 : 1;
          s.add(p.ssBright, hex(42e-4, 6e-3, "z"), [x, ys - ts - 0.026, z + sz * (LEG_R + 45e-4)]);
          s.add(p.ssBright, cyl(s, 21e-4, 4e-3, "z", 8), [x, ys - ts - 0.026, z + sz * (LEG_R + 9e-3)]);
        }
      }
    if (w > 1.5) sweepX3(s, sm, [[-0.03, 0], [-0.015, 0], [-0.015, -0.022], [0.015, -0.022], [0.015, 0], [0.03, 0]], 12e-4, sx0 + 0.03, sx1 - 0.03, ys - ts - 6e-4, -d / 2);
    const xh = Math.max(...hats);
    dataPlate3(s, [xh + 0.02 + 8e-4, hatY - 0.016, -d / 2], [0, Math.PI / 2, 0], 0.06, 0.022);
  };
}
var paperM = null;
function towelMat() {
  if (paperM) return paperM;
  const c = document.createElement("canvas");
  c.width = c.height = 64;
  const x = c.getContext("2d");
  x.fillStyle = "#808080";
  x.fillRect(0, 0, 64, 64);
  for (let i = 0; i < 64; i += 4) for (let j = i / 4 % 2 ? 2 : 0; j < 64; j += 4) {
    x.fillStyle = "#9a9a9a";
    x.fillRect(j, i, 2, 2);
  }
  const t = new THREE9.CanvasTexture(c);
  t.wrapS = t.wrapT = THREE9.RepeatWrapping;
  t.repeat.set(6, 6);
  paperM = new THREE9.MeshStandardMaterial({ color: 15657696, roughness: 0.96, metalness: 0, bumpMap: t, bumpScale: 0.5, side: THREE9.DoubleSide });
  paperM.userData.uv = "own";
  return paperM;
}
var stackM = null;
function towelStack() {
  if (stackM) return stackM;
  const c = document.createElement("canvas");
  c.width = 16;
  c.height = 64;
  const x = c.getContext("2d");
  let y = 0;
  let k = 7;
  while (y < 64) {
    const hgt = 4 + k * 37 % 4 * 0.5;
    const g = x.createLinearGradient(0, y, 0, y + hgt);
    g.addColorStop(0, "#fbf9f3");
    g.addColorStop(0.55, "#e9e4d8");
    g.addColorStop(1, "#8f877a");
    x.fillStyle = g;
    x.fillRect(0, y, 16, hgt);
    y += hgt;
    k = (k * 13 + 5) % 97;
  }
  const t = new THREE9.CanvasTexture(c);
  t.colorSpace = THREE9.SRGBColorSpace;
  stackM = new THREE9.MeshStandardMaterial({ map: t, roughness: 0.95, metalness: 0 });
  stackM.userData.uv = "own";
  return stackM;
}
var paneM = null;
function windowPane() {
  if (!paneM) {
    paneM = new THREE9.MeshPhysicalMaterial({ color: 4869973, roughness: 0.06, metalness: 0, transparent: true, opacity: 0.32, clearcoat: 1, depthWrite: false });
    paneM.userData.uv = "own";
  }
  return paneM;
}
function towelTail(s, w, len) {
  const ny = s.fine(2) ? 10 : 3;
  const g = new THREE9.PlaneGeometry(w, len, s.fine(2) ? 6 : 1, ny);
  const pos = g.attributes.position;
  for (let i = 0; i < pos.count; i++) {
    const u = (len / 2 - pos.getY(i)) / len;
    const xx = pos.getX(i) / (w / 2);
    const crease = 6e-3 * (1 - Math.abs(xx)) * Math.min(1, u * 3);
    pos.setXYZ(i, pos.getX(i) * (1 - 0.08 * u), -u * len * 0.95, 0.032 * u * u * u + crease + 35e-4 * Math.sin(xx * Math.PI * 2.5 + 0.7) * u);
  }
  g.computeVertexNormals();
  return g;
}
function waterStream(s, m, len) {
  const r0 = 62e-4;
  const v0 = 0.65;
  const neck = (y) => r0 * Math.pow(v0 * v0 / (v0 * v0 + 2 * 9.81 * y), 0.25);
  const n = s.fine(2) ? 64 : 5;
  const intact = len * 0.86;
  const prof = [[0, 5e-4], [r0 * 1.02, 5e-4]];
  for (let i = 1; i <= n; i++) {
    const y = intact * i / n;
    const grow = Math.max(0, (y - len * 0.45) / (intact - len * 0.45));
    const ripple = s.fine(2) ? 1 + 0.34 * grow * grow * Math.sin(y / (9 * neck(y)) * Math.PI * 2) : 1;
    prof.push([neck(y) * ripple, -y]);
  }
  prof.push([neck(intact) * 0.5, -intact - 2e-3], [0, -intact - 35e-4]);
  s.add(m, hang(s, prof, s.fine(2) ? 20 : 10));
  const drops = s.fine(2) ? 4 : 1;
  for (let i = 0; i < drops; i++) {
    const y = intact + 8e-3 + (len - intact - 0.012) * (i + 0.5) / drops;
    const rd = neck(y) * (1.05 - 0.12 * i);
    const g = ball(s, rd, s.fine(2) ? 12 : 6);
    g.scale(1, 1.18, 1);
    s.add(m, g, [4e-4 * (i % 2 ? 1 : -1), -y, 0]);
  }
}
var handSink = (s, e) => {
  const p = palette();
  const { w, d, h } = e;
  const Y = 0.165;
  const t = 12e-4;
  const zs = -d + 0.03;
  const bw = 0.33;
  const bdz = 0.245;
  const zb0 = -0.045;
  const zb1 = zb0 - bdz;
  const bowlDepth = 0.125;
  const r = 0.03;
  const hooks = (b) => {
    const st = b.joints.get("stream");
    if (st) st.visible = false;
    return {
      set: (name, v) => {
        if (name === "flow" && st) {
          st.visible = v > 0.02;
          const k = 0.5 + Math.min(1, v);
          st.scale.set(k, 1, k);
        }
      }
    };
  };
  const xf = w / 2 - 0.02;
  const zc = (zb0 + zb1) / 2;
  const yf = Y - t - bowlDepth;
  const R = 0.07;
  const top = 0.395;
  const yo = top - R - 0.06;
  const zb = zs + 0.03;
  if (s.detail === 0) {
    basin(s, p.ss, w / 2, zc, bw, bdz, bowlDepth, Y - t, r, 12e-4);
    blk(s, p.ss, [0, Y - 0.115, zb0], [w, Y, 0], 0);
    blk(s, p.ss, [0, Y - 0.115, zs], [w, Y, zb1], 0);
    for (const [a, b] of [[0, w / 2 - bw / 2], [w / 2 + bw / 2, w]]) blk(s, p.ss, [a, Y - 0.115, zb1], [b, Y, zb0], 0);
    blk(s, p.ss, [0, 0, -d], [w, h, zs], 0);
    for (const x of [6e-4, w - 18e-4]) blk(s, p.ss, [x, Y, zs], [x + 12e-4, Y + 0.12, -0.03], 0);
    s.add(p.chrome, new THREE9.BoxGeometry(0.13, 0.025, 0.03), [xf, Y + 0.07, zb]);
    const pts = [new THREE9.Vector3(xf, Y + 0.07, zb), new THREE9.Vector3(xf, top - 0.01, zb + 0.03), new THREE9.Vector3(xf, top - 0.03, zb + 2 * R), new THREE9.Vector3(xf, yo, zb + 2 * R)];
    s.add(p.chrome, new THREE9.TubeGeometry(new THREE9.CatmullRomCurve3(pts), 6, 0.01, 4, false));
    const stream2 = s.joint("stream", [xf, yo, zb + 2 * R]);
    const sg = new THREE9.CylinderGeometry(65e-4, 55e-4, yo - yf, 6, 1, true);
    sg.translate(0, -(yo - yf) / 2, 0);
    stream2.add(p.water, sg);
    blk(s, p.ss, [0.035, 0.3, zs + 1e-3], [0.13, 0.448, zs + 0.08], 0);
    blk(s, p.ss, [0.262, 0.3, zs + 1e-3], [0.424, 0.452, zs + 0.09], 0);
    return hooks;
  }
  basin(s, p.ss, w / 2, zc, bw, bdz, bowlDepth, Y - t, r, 12e-4);
  const zr = -1e-3;
  const zg = -0.03;
  const rimPath = filletPath([[0, zg], [0, zr], [w, zr], [w, zg]], 0.02, s.fine(2) ? 7 : 2);
  s.add(p.ss, pathSweep(sheetOutline(sinkRim(s), t), rimPath, Y - t / 2));
  const xg = 22e-4;
  const deck = planShape([[xg, zs + 8e-3], [xg, zg], ...offsetPath(rimPath, 0.018).slice(1, -1), [w - xg, zg], [w - xg, zs + 8e-3]]);
  deck.holes.push(rectPath(new THREE9.Path(), bw, bdz, r, w / 2, -(zb0 + zb1) / 2, true));
  const dg = plate(s, deck, t, 0, s.fine(2) ? 16 : 8);
  dg.rotateX(-Math.PI / 2);
  s.add(p.ss, dg, [0, Y - t, 0]);
  const skirt = 0.115;
  const zk = zr - 2e-3;
  blk(s, p.ss, [1e-3, Y - skirt, zs], [xg, Y, zk], 0);
  blk(s, p.ss, [w - xg, Y - skirt, zs], [w - 1e-3, Y, zk], 0);
  blk(s, p.ss, [xg, Y - skirt, zk - 12e-4], [w - xg, Y - 0.044, zk], 4e-4);
  blk(s, p.ss, [xg, Y - skirt - 4e-3, zk - 0.012], [w - xg, Y - skirt, zk], 4e-4);
  blk(s, p.ss, [1e-3, Y - skirt - 4e-3, zs], [0.012, Y - skirt, zk - 0.012], 4e-4);
  blk(s, p.ss, [w - 0.012, Y - skirt - 4e-3, zs], [w - 1e-3, Y - skirt, zk - 0.012], 4e-4);
  const sh = h - Y;
  const n = s.seg(6, 2);
  sweepX3(s, p.ss, [[zs + 8e-3, 0], ...arc(zs + 8e-3, 8e-3, 8e-3, -Math.PI / 2, -Math.PI, n).slice(1), [zs, sh - 0.022], [zs - 0.02, sh - 1e-3], [-d + 8e-4, sh - 1e-3], [-d + 8e-4, sh - 0.025]], t, xg, w - xg, Y - t / 2);
  blk(s, p.ss, [4e-3, 0, -d], [w - 4e-3, Y - t, -d + 12e-4], 4e-4);
  for (const x of [1e-3, w - xg]) {
    const g = plate(s, new THREE9.Shape([new THREE9.Vector2(-zg, 0), new THREE9.Vector2(-zg, 0.04), new THREE9.Vector2(-zs, 0.21), new THREE9.Vector2(d, 0.21), new THREE9.Vector2(d, 0)]), 12e-4);
    g.rotateY(Math.PI / 2);
    s.add(p.ss, g, [x, Y, 0]);
    s.add(p.ss, pipe3(s, [[x + 6e-4, Y + 0.04, zg], [x + 6e-4, Y + 0.21, zs]], 3e-3, 0.01, 8));
  }
  s.add(p.ssBright, cyl(s, 0.032, 22e-4, "y", 28), [w / 2, yf + 11e-4, zc]);
  s.add(p.enamel, cyl(s, 0.022, 1e-3, "y", 24), [w / 2, yf + 25e-4, zc]);
  if (s.fine(2)) for (let i = 0; i < 6; i++) s.add(p.ssBright, rbox(s, 0.04, 15e-4, 35e-4, 6e-4), [w / 2, yf + 3e-3, zc], [0, i * Math.PI / 6, 0]);
  s.add(p.chrome, cyl(s, 0.019, yf - 4e-3, "y", 20, 0.019, true), [w / 2, yf / 2 + 2e-3, zc]);
  s.add(p.chrome, cyl(s, 0.024, 0.022, "y", 20), [w / 2, yf - 0.018, zc]);
  s.add(p.chrome, hex(0.026, 0.014), [w / 2, 0.016, zc]);
  blk(s, p.ssDull, [0.07, Y - 0.115, -d + 12e-4], [w - 0.07, Y - 0.04, -d + 42e-4], 6e-4);
  blk(s, p.ssDull, [0.07, Y - 0.045, -d + 4e-3], [w - 0.07, Y - 0.04, -d + 0.016], 6e-4);
  if (s.fine(1)) for (const x of [0.1, w / 2, w - 0.1]) s.add(p.ssBright, hex(8e-3, 6e-3, "z"), [x, Y - 0.085, -d + 72e-4]);
  const yv = Y + 0.07;
  for (const sx of [-1, 1]) {
    const x = xf + sx * 0.0508;
    s.add(p.chrome, cyl(s, 9e-3, 0.03, "z", 14, 9e-3, true), [x, yv, zs + 0.015]);
    const bonnet = s.fine(2) ? [[0.014, -0.01], [0.015, 0.01], [0.011, 0.017], [7e-3, 0.02], [7e-3, 0.034], [0, 0.034]] : [[0.015, -0.01], [0.014, 0.015], [7e-3, 0.02], [0, 0.034]];
    s.add(p.chrome, lathe(s, bonnet, 18), [x, yv, zb]);
    s.at([x, yv + 0.036, zb], [0, sx * 0.6, 0], () => {
      s.add(p.chrome, cyl(s, 95e-4, 0.01, "y", 14), [0, 0, 0]);
      s.add(p.chrome, taperBlade(s, 0.085, 0.014, 0.019, 35e-4), [0, 3e-3, 0], [0, -Math.PI / 2, 0]);
      if (s.fine(2)) s.add(sx < 0 ? p.ledRed : p.enamel, cyl(s, 55e-4, 1e-3, "y", 12), [0, 55e-4, 0]);
    });
  }
  s.add(p.chrome, cyl(s, 0.012, 0.1016, "x", 18), [xf, yv, zb]);
  s.add(p.chrome, cyl(s, 0.013, 0.03, "y", 18), [xf, yv + 0.02, zb]);
  const goose = [[xf, yv + 0.03, zb], [xf, top - R, zb]];
  for (let i = 1; i <= 8; i++) {
    const a = Math.PI - Math.PI * i / 8;
    goose.push([xf, top - R + R * Math.sin(a), zb + R + R * Math.cos(a)]);
  }
  goose.push([xf, top - R - 0.045, zb + 2 * R]);
  s.add(p.chrome, pipe3(s, goose, 9e-3, 0.012, s.fine(2) ? 14 : 8));
  s.add(p.chrome, cyl(s, 0.0115, 0.02, "y", 16), [xf, top - R - 0.05, zb + 2 * R]);
  if (s.fine(2)) s.add(p.enamel, cyl(s, 75e-4, 1e-3, "y", 14), [xf, yo - 3e-4, zb + 2 * R]);
  const stream = s.joint("stream", [xf, yo, zb + 2 * R]);
  waterStream(stream, p.water, yo - yf);
  const zd = zs;
  {
    const [x0, x1, y0, y1] = [0.035, 0.13, 0.3, 0.448];
    blk(s, p.ss, [x0, y0, zd + 1e-3], [x1, y1, zd + 0.08], 8e-3);
    blk(s, p.glassSmoke, [x0 + 0.02, y0 + 0.07, zd + 0.079], [x1 - 0.02, y1 - 0.025, zd + 0.0815], 2e-3);
    blk(s, p.plastic, [x0 + 0.01, y0 + 8e-3, zd + 0.06], [x1 - 0.01, y0 + 0.055, zd + 0.088], 6e-3);
    s.add(p.plastic, cyl(s, 45e-4, 0.012, "y", 10), [(x0 + x1) / 2, y0 - 2e-3, zd + 0.05]);
    if (s.fine(2)) s.add(p.ssBright, cyl(s, 4e-3, 3e-3, "z", 12), [(x0 + x1) / 2, y1 - 0.012, zd + 0.081]);
  }
  {
    const [x0, x1, y0, y1] = [0.262, 0.424, 0.3, 0.452];
    blk(s, p.ss, [x0, y0, zd + 1e-3], [x1, y1, zd + 0.09], 0.01);
    blk(s, p.ssDull, [x0 + 0.03, y0 - 5e-4, zd + 0.03], [x1 - 0.03, y0 + 2e-3, zd + 0.06], 1e-3);
    s.add(towelMat(), towelTail(s, x1 - x0 - 0.075, 0.055), [(x0 + x1) / 2, y0 - 5e-4, zd + 0.045]);
    const [wx0, wx1, wy0, wy1] = [x0 + 0.055, x1 - 0.055, y0 + 0.028, y0 + 0.072];
    if (s.fine(2)) {
      s.add(towelStack(), new THREE9.PlaneGeometry(wx1 - wx0, wy1 - wy0), [(wx0 + wx1) / 2, (wy0 + wy1) / 2, zd + 0.0906]);
      const bez = roundRect(wx1 - wx0 + 0.012, wy1 - wy0 + 0.012, 6e-3);
      bez.holes.push(rectPath(new THREE9.Path(), wx1 - wx0, wy1 - wy0, 3e-3, 0, 0, true));
      s.add(p.ss, plate(s, bez, 12e-4, s.fine(2) ? 4e-4 : 0, 4), [(wx0 + wx1) / 2, (wy0 + wy1) / 2, zd + 0.09]);
      s.add(windowPane(), rbox(s, wx1 - wx0 + 2e-3, wy1 - wy0 + 2e-3, 1e-3, 4e-4), [(wx0 + wx1) / 2, (wy0 + wy1) / 2, zd + 0.0914]);
    }
    s.add(p.ssBright, cyl(s, 6e-3, 4e-3, "z", 14), [(x0 + x1) / 2, y1 - 0.02, zd + 0.091]);
    if (s.fine(2)) s.add(p.enamel, rbox(s, 15e-4, 6e-3, 1e-3, 3e-4), [(x0 + x1) / 2, y1 - 0.02, zd + 0.0932]);
  }
  dataPlate3(s, [w - 0.06, Y - 0.075, zk + 2e-4], [0, 0, 0], 0.05, 0.022);
  return hooks;
};
function dialGauge(s, at, r, name) {
  const p = palette();
  s.at(at, [0, 0, 0], () => {
    s.add(p.chrome, lathe(s, [[r * 0.92, 0], [r * 1.12, 0], [r * 1.14, 6e-3], [r * 1.05, 0.011], [r * 0.98, 0.011]], 32).rotateX(Math.PI / 2));
    s.add(p.hdpe, cyl(s, r, 4e-3, "z", 32), [0, 0, 3e-3]);
    if (s.fine(1))
      for (let i = 0; i <= 12; i++) {
        const a = Math.PI * 1.25 - i / 12 * Math.PI * 1.5;
        const len = i % 3 ? r * 0.1 : r * 0.2;
        s.add(p.enamel, new THREE9.BoxGeometry(r * 0.035, len, 6e-4), [Math.cos(a) * (r * 0.82 - len / 2), Math.sin(a) * (r * 0.82 - len / 2), 53e-4], [0, 0, a - Math.PI / 2]);
      }
    if (s.fine(2)) s.add(p.ledRed, rbox(s, r * 0.5, r * 0.06, 5e-4, 2e-4), [0, -r * 0.45, 53e-4]);
    s.add(p.glass, cyl(s, r * 0.99, 15e-4, "z", 32), [0, 0, 95e-4]);
    const j = s.joint(name, [0, 0, 6e-3]);
    j.add(p.enamel, taperBlade(j, r * 0.78, r * 0.08, r * 0.025, 8e-4), [0, 0, 5e-4], [Math.PI / 2, 0, Math.PI / 2]);
    j.add(p.enamel, cyl(j, r * 0.09, 2e-3, "z", 12), [0, 0, 1e-3]);
  });
}
function needleAngle2(v, max) {
  const c = v > 200 ? v - 273.15 : v;
  return Math.PI * 0.75 - Math.max(0, Math.min(1, c / max)) * Math.PI * 1.5;
}
function washArms(j, span, dir) {
  const p = palette();
  j.add(p.ss, cyl(j, 0.028, 0.03, "y", 24), [0, 0, 0]);
  for (const sx of [-1, 1]) {
    j.add(p.ss, rbox(j, span / 2 - 0.02, 0.022, 0.04, 9e-3), [sx * (span / 4 + 0.01), 0, 0]);
    j.add(p.ss, rbox(j, 0.02, 0.022, 0.032, 9e-3), [sx * (span / 2 - 4e-3), 0, 0], [0, sx * 0.5, 0]);
    if (j.fine(1))
      for (let i = 0; i < 6; i++) j.add(p.enamel, new THREE9.BoxGeometry(0.012, 1e-3, 3e-3), [sx * (0.05 + i * ((span / 2 - 0.08) / 5)), dir * 0.0112, (i % 2 ? 1 : -1) * 8e-3], [0, 0.4 * sx, 0]);
    j.add(p.ssBright, cyl(j, 8e-3, span / 2 - 0.05, "z", 12), [0, -dir * 2e-3, sx * (span / 4 + 0.012)]);
    if (j.fine(2)) for (let i = 0; i < 4; i++) j.add(p.ssBright, cyl(j, 3e-3, 6e-3, "y", 8), [0, dir * 9e-3, sx * (0.06 + i * 0.05)]);
  }
}
var china = null;
function chinaMat() {
  if (!china) {
    china = new THREE9.MeshPhysicalMaterial({ color: 15921127, metalness: 0, roughness: 0.32, clearcoat: 1, clearcoatRoughness: 0.05 });
    china.userData.uv = "box";
  }
  return china;
}
function dishRack(s, x, y, z, plates) {
  const p = palette();
  const S = 0.5;
  const H = 0.1;
  const c = 0.018;
  for (const sx of [-1, 1]) for (const sz of [-1, 1]) blk(s, p.poly, [x + sx * (S / 2 - c), y, z + sz * (S / 2 - c)], [x + sx * S / 2, y + H, z + sz * S / 2], 4e-3);
  const rt = 0.012;
  for (const yy of [y, y + H - rt])
    for (const sz of [-1, 1]) {
      blk(s, p.poly, [x - S / 2 + c, yy, z + sz * (S / 2 - rt)], [x + S / 2 - c, yy + rt, z + sz * S / 2], 3e-3);
      blk(s, p.poly, [x + sz * (S / 2 - rt), yy, z - S / 2 + c], [x + sz * S / 2, yy + rt, z + S / 2 - c], 3e-3);
    }
  const nu = s.fine(1) ? 7 : 0;
  for (let i = 1; i <= nu; i++) {
    const q = -S / 2 + c + (S - 2 * c) * i / (nu + 1);
    for (const sz of [-1, 1]) {
      blk(s, p.poly, [x + q - 4e-3, y + rt, z + sz * (S / 2 - 8e-3)], [x + q + 4e-3, y + H - rt, z + sz * S / 2 - sz * 1e-3], 0);
      blk(s, p.poly, [x + sz * (S / 2 - 8e-3), y + rt, z + q - 4e-3], [x + sz * S / 2 - sz * 1e-3, y + H - rt, z + q + 4e-3], 0);
    }
  }
  const nl = s.fine(1) ? 9 : 4;
  for (let i = 1; i < nl; i++) {
    const q = -S / 2 + S * i / nl;
    blk(s, p.poly, [x - S / 2 + rt, y + 1e-3, z + q - 3e-3], [x + S / 2 - rt, y + 9e-3, z + q + 3e-3], 0);
    blk(s, p.poly, [x + q - 2e-3, y + 2e-3, z - S / 2 + rt], [x + q + 2e-3, y + 65e-4, z + S / 2 - rt], 0);
  }
  const pitch = 0.045;
  const n = Math.min(plates, 10);
  if (s.fine(1))
    for (let i = 0; i <= 10; i++)
      for (const px of [-0.09, 0.09]) s.add(p.poly, cyl(s, 35e-4, 0.06, "y", 8, 2e-3), [x + px, y + 0.039, z - S / 2 + 0.03 + i * pitch]);
  const prof = s.fine(2) ? [[0, 35e-4], [0.058, 35e-4], [0.061, 12e-4], [0.064, 0], [0.068, 0], [0.071, 22e-4], [0.085, 68e-4], [0.105, 0.0125], [0.124, 0.0172], [0.1305, 0.0196], [0.1325, 0.0222], [0.1312, 0.0243], [0.1272, 0.0246], [0.112, 0.0198], [0.096, 0.0142], [0.088, 0.0102], [0.08, 82e-4], [0.06, 72e-4], [0, 69e-4]] : [[0, 35e-4], [0.064, 0], [0.071, 22e-4], [0.124, 0.0172], [0.1325, 0.0222], [0.1272, 0.0246], [0.096, 0.0142], [0.08, 82e-4], [0, 69e-4]];
  const plateG = lathe(s, prof, s.fine(2) ? 56 : 24);
  plateG.rotateX(Math.PI / 2);
  for (let i = 0; i < n; i++) s.add(chinaMat(), plateG.clone(), [x, y + 9e-3 + 0.1325, z - S / 2 + 0.03 + (i + 0.5) * pitch], [-0.12, 0, 0]);
}
var doorDishwasher = (s, e) => {
  const p = palette();
  const { w, d, h } = e;
  const t = 15e-4;
  const legH = 0.15;
  const deck = 0.8;
  const rearD = 0.065;
  const r = 15e-4;
  for (const x of [0.05, w - 0.05]) for (const z of [-0.05, -d + 0.05]) gussetLeg(s, x, z, legH + 0.01, false);
  blk(s, p.ss, [t, legH, -d + t], [w - t, legH + t, -t], 0);
  for (const x of [0, w - t]) blk(s, p.ss, [x, legH, -d], [x + t, deck, 0], r);
  blk(s, p.ss, [t, legH, -d], [w - t, deck, -d + t], r);
  blk(s, p.ss, [t, legH, -t], [w - t, 0.6, 0], r);
  const nv = s.fine(1) ? 8 : 0;
  for (let i = 0; i < nv; i++) blk(s, p.enamel, [0.12 + i * 0.05, legH + 0.03, 1e-4], [0.12 + i * 0.05 + 8e-3, legH + 0.1, 6e-4], 0);
  if (s.fine(2)) for (const x of [0.03, w - 0.03]) for (const y of [legH + 0.03, 0.57]) screw(s, p.ssBright, [x, y, 0], 3e-3);
  blk(s, p.ss, [t, 0.602, -0.03], [w - t, deck - 2e-3, -0.028], r);
  blk(s, p.ss, [t, 0.6, -0.03], [w - t, 0.602, 0], 0);
  blk(s, p.ss, [t, deck - 2e-3, -0.03], [w - t, deck, 0], 0);
  dialGauge(s, [0.12, 0.7, -0.028], 0.034, "needle_wash");
  dialGauge(s, [0.225, 0.7, -0.028], 0.034, "needle_rinse");
  blk(s, p.screen, [0.3, 0.68, -0.028], [0.42, 0.73, -0.026], 2e-3);
  if (s.fine(1)) {
    s.add(p.ledGreen, cyl(s, 0.014, 8e-3, "z", 20), [0.46, 0.7, -0.024]);
    s.add(p.rubber, cyl(s, 0.014, 8e-3, "z", 20), [0.505, 0.7, -0.024]);
    s.add(p.ledAmber, cyl(s, 5e-3, 3e-3, "z", 12), [0.55, 0.72, -0.026]);
    s.add(p.bakelite, rbox(s, 0.025, 0.036, 0.012, 3e-3), [0.575, 0.7, -0.022]);
  }
  const perf = perforatedSheet(4e-3, 0.5);
  blk(s, p.ss, [t, deck - t, -d + rearD], [w - t, deck, -d + rearD + 0.04], 0);
  blk(s, p.ss, [t, deck - t, -0.06], [w - t, deck, -0.03], 0);
  blk(s, s.fine(1) ? perf : p.ssDull, [0.06, deck - 0.02, -d + rearD + 0.04], [w - 0.06, deck - 0.019, -0.06], 0);
  blk(s, p.ssHeat, [0.04, deck - 0.12, -d + rearD + 0.02], [w - 0.04, deck - 0.118, -0.04], 0);
  for (const z of [-0.09, -d + rearD + 0.07]) sweepX3(s, p.ss, [[0.014, 0.03], [0, 0.03], [0, 0.06], [0.018, 0.06]].map(([u, v]) => [u * (z > -0.3 ? 1 : -1), v]), 2e-3, 0, w, deck, z);
  const cx = w / 2;
  const cz = (-d + rearD - 0.03) / 2 - 0;
  s.add(p.ss, cyl(s, 0.022, 0.03, "y", 20), [cx, deck + 0, cz]);
  const lower = s.joint("wash_arm_lower", [cx, deck + 0.033, cz]);
  washArms(lower, 0.5, 1);
  dishRack(s, cx, deck + 0.063, cz, s.fine(1) ? 9 : 5);
  const top = h;
  blk(s, p.ss, [0, deck, -d], [w, top - 0.01, -d + rearD], r);
  s.add(p.ss, rbox(s, w, 0.02, rearD + 0.01, 8e-3), [w / 2, top - 0.01, -d + rearD / 2]);
  for (const x of [0.018, w - 0.018]) blk(s, p.ssBright, [x - 0.01, deck, -d + rearD], [x + 0.01, top - 0.04, -d + rearD + 0.012], 2e-3);
  const yu = 1.3;
  s.add(p.ss, pipe3(s, [[cx, yu + 0.04, -d + rearD], [cx, yu + 0.04, cz], [cx, yu + 0.01, cz]], 0.017, 0.03, 16));
  const upper = s.joint("wash_arm_upper", [cx, yu, cz]);
  washArms(upper, 0.5, -1);
  if (s.fine(1)) {
    s.add(p.copper, pipe3(s, [[w - 0.08, deck - 0.1, -d - 0], [w - 0.08, top - 0.05, -d + 0], [w - 0.08, top - 0.05, -d + 0.03]], 8e-3, 0.03, 10).translate(0, 0, 0.012));
    s.add(p.brass, lathe(s, [[0, 0], [0.018, 0], [0.02, 0.02], [0.014, 0.05], [0.01, 0.06], [0, 0.06]], 20), [w - 0.08, top - 0.12, -d + 0.012]);
    dialGauge(s, [w - 0.16, top - 0.08, -d + rearD + 0.012], 0.022, "needle_pressure");
  }
  dataPlate3(s, [w + 2e-4, 0.5, -0.2], [0, Math.PI / 2, 0], 0.08, 0.05);
  const hy0 = deck - 4e-3;
  const hy1 = 1.42;
  const pivot = [w / 2, 0.864, -d / 2];
  const hood = s.joint("hood_lift", pivot);
  const H = (q) => [q[0] - pivot[0], q[1] - pivot[1], q[2] - pivot[2]];
  const hz0 = -d + rearD + 1e-3;
  const wt = 0.025;
  {
    const Rc = wt + 4e-3;
    const nb = s.fine(2) ? 4 : 1;
    const sec = [[wt, hy1 - wt], [wt, hy0 + 4e-3], ...arc(wt - 4e-3, hy0 + 4e-3, 4e-3, 0, -Math.PI / 2, nb).slice(1), [4e-3, hy0], ...arc(4e-3, hy0 + 4e-3, 4e-3, -Math.PI / 2, -Math.PI, nb).slice(1), [0, hy1 - 0.01], ...arc(0.01, hy1 - 0.01, 0.01, Math.PI, Math.PI / 2, s.fine(2) ? 6 : 2).slice(1), [Rc, hy1]];
    const path = filletPath([[4e-3, hz0], [4e-3, 0], [w - 4e-3, 0], [w - 4e-3, hz0]], Rc, s.fine(2) ? 8 : 2);
    hood.add(p.ss, pathSweep(sheetOutline(sec, 12e-4), path, 0), H([0, 0, 0]));
    for (const [u, y] of [
      [Rc, hy1],
      [wt, hy1 - wt]
    ]) {
      const g = plate(hood, planShape(offsetPath(path, u)), 12e-4);
      g.rotateX(-Math.PI / 2);
      hood.add(p.ss, g, H([0, y - 6e-4, 0]));
    }
  }
  const hh = 0.959;
  hood.add(p.ssBright, pipe3(hood, [H([0.12, hh, 0]), H([0.12, hh, 0.05]), H([w - 0.12, hh, 0.05]), H([w - 0.12, hh, 0])], 0.0115, 0.03, 16));
  for (const x of [0.12, w - 0.12]) hood.add(p.ssBright, cyl(hood, 0.018, 6e-3, "z", 20), H([x, hh, 3e-3]));
  for (const x of [0.018, w - 0.018]) for (const y of [hy0 + 0.05, hy1 - 0.05]) blk(hood, p.plastic, H([x - 0.016, y - 0.03, hz0 - 1e-3 + 0.012]), H([x + 0.016, y + 0.03, hz0 + 0.03]), 3e-3);
  if (s.fine(2)) for (const x of [0.06, w - 0.06]) for (const y of [hy0 + 0.03, hy1 - 0.03]) screw(hood, p.ssBright, H([x, y, 0]), 28e-4);
  return (b) => {
    const hj = b.joints.get("hood_lift");
    const rest = hj ? [hj.position.x, hj.position.y, hj.position.z] : pivot;
    let lift = 0;
    let aL = 0;
    let aU = 0;
    const temps = { wash_temp: 66, rinse_temp: 85 };
    const show = () => {
      turnJoint(b.joints.get("needle_wash"), "z", needleAngle2(temps.wash_temp, 120));
      turnJoint(b.joints.get("needle_rinse"), "z", needleAngle2(temps.rinse_temp, 120));
    };
    show();
    turnJoint(b.joints.get("needle_pressure"), "z", needleAngle2(55, 120));
    return {
      open: (f) => {
        lift = Math.max(0, Math.min(1, f));
        slideJoint(hj, "y", lift * 0.44, rest);
      },
      tick: (_t, dt, load) => {
        if (lift > 0.03) return;
        const wv = (2.5 + 5 * Math.max(0, load)) * dt;
        aL += wv;
        aU -= wv * 1.1;
        turnJoint(b.joints.get("wash_arm_lower"), "y", aL);
        turnJoint(b.joints.get("wash_arm_upper"), "y", aU);
      },
      set: (name, v) => {
        if (name === "wash_temp" || name === "rinse_temp") {
          temps[name] = v;
          show();
        }
      }
    };
  };
};
var pvcM = null;
function pvcCurtain() {
  if (!pvcM) {
    pvcM = new THREE9.MeshPhysicalMaterial({ color: 13227738, roughness: 0.22, metalness: 0, transparent: true, opacity: 0.38, clearcoat: 0.6, side: THREE9.DoubleSide, depthWrite: false });
    pvcM.userData.uv = "own";
  }
  return pvcM;
}
function frustum(w0, d0, w1, d1, h) {
  const b = [[-w0 / 2, 0, d0 / 2], [w0 / 2, 0, d0 / 2], [w0 / 2, 0, -d0 / 2], [-w0 / 2, 0, -d0 / 2]];
  const u = [[-w1 / 2, h, d1 / 2], [w1 / 2, h, d1 / 2], [w1 / 2, h, -d1 / 2], [-w1 / 2, h, -d1 / 2]];
  const pos = [];
  for (let i = 0; i < 4; i++) {
    const j = (i + 1) % 4;
    pos.push(...b[i], ...b[j], ...u[j], ...b[i], ...u[j], ...u[i]);
  }
  const g = new THREE9.BufferGeometry();
  g.setAttribute("position", new THREE9.Float32BufferAttribute(pos, 3));
  g.computeVertexNormals();
  return g;
}
var conveyorDishwasher = (s, e) => {
  const p = palette();
  const { w, d, h } = e;
  const t = 15e-4;
  const r = 15e-4;
  const tank0 = 0.36;
  const deck = 0.8;
  const zf = -0.055;
  const zb = -d + 0.03;
  const roof = 1.42;
  for (const x of [0.05, w / 2, w - 0.05]) for (const z of [-0.08, -d + 0.06]) gussetLeg(s, x, z, tank0 + 0.01, false);
  blk(s, p.ss, [t, tank0, zb], [w - t, tank0 + t, zf - 15e-4], 0);
  blk(s, p.ss, [0, tank0, zf - 15e-4], [w, deck, zf], r);
  blk(s, p.ss, [0, tank0, zb - t], [w, deck, zb], r);
  for (const x of [0, w - t]) blk(s, p.ss, [x, tank0, zb], [x + t, deck, zf - 15e-4], r);
  blk(s, p.ss, [0.25, tank0 + 0.08, zf], [0.85, deck - 0.06, zf + 2e-3], 3e-3);
  if (s.fine(2)) for (const x of [0.27, 0.83]) for (const y of [tank0 + 0.1, deck - 0.08]) screw(s, p.ssBright, [x, y, zf + 2e-3], 35e-4);
  const py = 0.25;
  const pz = -0.33;
  s.add(p.ssDull, lathe(s, [[0, -0.04], [0.06, -0.04], [0.075, -0.025], [0.075, 0.025], [0.06, 0.04], [0, 0.04]], 32).rotateZ(Math.PI / 2), [0.48, py, pz]);
  s.add(p.ssDull, cyl(s, 0.028, tank0 - py, "y", 18), [0.48, (tank0 + py) / 2 + 0.03, pz]);
  s.add(p.ssDull, pipe3(s, [[0.48, py + 0.05, pz - 0.07], [0.48, py + 0.05, zb + 0.03], [0.48, deck + 0.1, zb + 0.03]], 0.024, 0.05, 14));
  s.add(p.charcoal, cyl(s, 0.07, 0.2, "x", 32), [0.64, py, pz]);
  if (s.fine(1)) for (let i = 0; i < 9; i++) s.add(p.charcoal, cyl(s, 0.075, 6e-3, "x", 32), [0.565 + i * 0.019, py, pz]);
  s.add(p.charcoal, lathe(s, [[0, 0], [0.072, 0], [0.068, 0.02], [0.03, 0.04], [0, 0.04]], 32).rotateZ(-Math.PI / 2), [0.74, py, pz]);
  blk(s, p.charcoal, [0.6, py + 0.07, pz - 0.04], [0.68, py + 0.12, pz + 0.04], 4e-3);
  s.add(p.ssDull, cyl(s, 9e-3, deck - py - 0.12, "y", 10), [0.64, (deck + py + 0.12) / 2, pz]);
  dataPlate3(s, [0.66, py + 0.03, pz + 0.073], [0, 0, 0], 0.05, 0.03);
  const o = [0.864, 1.31, -d + 0.13, -0.14];
  const [dx0, dx1, dy0, dy1] = [0.28, 0.85, 0.864, 1.364];
  blk(s, p.ss, [0, deck, zf - t], [dx0, roof, zf], r);
  blk(s, p.ss, [dx1, deck, zf - t], [w, roof, zf], r);
  blk(s, p.ss, [dx0, deck, zf - t], [dx1, dy0, zf], r);
  blk(s, p.ss, [dx0, dy1, zf - t], [dx1, roof, zf], r);
  blk(s, p.ss, [0, deck, zb - t], [w, roof, zb], r);
  blk(s, p.ss, [0, roof - t, zb], [w, roof, zf - t], r);
  for (const x of [0, w - t]) {
    blk(s, p.ss, [x, deck, zb], [x + t, o[0], zf - t], 0);
    blk(s, p.ss, [x, o[1], zb], [x + t, roof - t, zf - t], 0);
    blk(s, p.ss, [x, o[0], zb], [x + t, o[1], o[2]], 0);
    blk(s, p.ss, [x, o[0], o[3]], [x + t, o[1], zf - t], 0);
    if (s.fine(1)) {
      s.add(p.ss, cyl(s, 5e-3, o[1] - o[0], "y", 10), [x + 7e-4, (o[0] + o[1]) / 2, o[2]]);
      s.add(p.ss, cyl(s, 5e-3, o[1] - o[0], "y", 10), [x + 7e-4, (o[0] + o[1]) / 2, o[3]]);
      s.add(p.ss, cyl(s, 5e-3, o[3] - o[2], "z", 10), [x + 7e-4, o[1], (o[2] + o[3]) / 2]);
    }
  }
  for (const z of [o[2] + 0.015, o[3] - 0.015]) sweepX3(s, p.ss, [[0.014, 0], [0, 0], [0, 0.03], [0.018, 0.03]].map(([u, v]) => [u * (z < -0.4 ? 1 : -1), v]), 2e-3, 2e-3, w - 2e-3, deck + 0.034, z);
  const zp = (o[2] + o[3]) / 2;
  const pawl = s.joint("conveyor_pawl", [w / 2, deck + 0.05, zp]);
  pawl.add(p.ssBright, rbox(pawl, w - 0.12, 0.012, 0.03, 2e-3), [0, 0, 0]);
  for (let i = 0; i < 8; i++) pawl.add(p.ssBright, taperBlade(pawl, 0.04, 0.018, 0.012, 0.012), [-w / 2 + 0.1 + i * 0.13, 6e-3, 0], [0, 0, 0.5]);
  blk(s, p.ssHeat, [0.01, deck - t, zb], [w - 0.01, deck, zf - 0.01], 0);
  blk(s, s.fine(1) ? perforatedSheet(4e-3, 0.5) : p.ssDull, [0.05, deck + 6e-3, o[2]], [w - 0.05, deck + 7e-3, o[3]], 0);
  for (const x of s.fine(1) ? [0.38, 0.62] : []) {
    s.add(p.ss, cyl(s, 0.016, o[3] - o[2], "z", 16), [x, 1.26, zp]);
    s.add(p.ss, cyl(s, 0.016, o[3] - o[2], "z", 16), [x, deck + 0.02, zp]);
    if (s.fine(2)) for (let i = 0; i < 7; i++) for (const y of [1.245, deck + 0.035]) s.add(p.ssBright, cyl(s, 4e-3, 8e-3, "y", 8), [x, y, o[2] + 0.04 + i * 0.07]);
  }
  const curtains = [0.02, 0.27, 0.86, w - 0.02];
  if (s.fine(1)) curtains.forEach((x, i) => {
    s.add(p.ssBright, cyl(s, 5e-3, o[3] - o[2] + 0.04, "z", 10), [x, o[1] - 4e-3, zp]);
    const c = s.joint(`curtain_${i}`, [x, o[1] - 0.01, zp]);
    const n = 6;
    const sw = (o[3] - o[2]) / n;
    const sl = o[1] - o[0] - 0.06;
    const strip = rbox(c, 2e-3, sl, sw + 0.012, 9e-4);
    for (let k = 0; k < n; k++) {
      const zk = -(o[3] - o[2]) / 2 + sw * (k + 0.5);
      c.add(pvcCurtain(), strip.clone(), [(k % 2 ? 1 : -1) * 16e-4, -sl / 2 - 4e-3, zk]);
      if (c.fine(2)) c.add(p.ssBright, torus(c, 7e-3, 12e-4, "z", Math.PI * 2, 12, 4), [0, 6e-3, zk]);
    }
  });
  for (const xc of [0.16, w - 0.16]) {
    s.add(p.ss, frustum(0.38, 0.22, 0.22, 0.12, 0.09), [xc, roof, -d * 0.45]);
    ductCollar(s, xc - 0.11, xc + 0.11, -d * 0.45 - 0.06, -d * 0.45 + 0.06, roof + 0.09, h);
    s.add(p.ssDull, cyl(s, 4e-3, 0.24, "x", 8), [xc, roof + 0.2, -d * 0.45]);
    s.add(p.bakelite, rbox(s, 0.012, 0.06, 0.012, 4e-3), [xc + 0.13, roof + 0.22, -d * 0.45]);
  }
  const [cx0, cx1, cy0, cy1, cz0, cz1] = [0.38, 0.74, roof, roof + 0.22, -0.32, -0.065];
  blk(s, p.ss, [cx0, cy0, cz0], [cx1, cy1, cz1 - 0.07], 4e-3);
  s.at([0, cy0, cz1 - 0.07], [-0.5, 0, 0], () => {
    blk(s, p.ss, [cx0, 0, -1e-3], [cx1, 0.2, 0.075], 4e-3);
  });
  s.at([(cx0 + cx1) / 2, cy0 + 0.1, cz1 - 0.035], [-0.5, 0, 0], () => {
    s.add(p.screen, rbox(s, 0.12, 0.05, 2e-3, 2e-3), [-0.05, 0.035, 0.0385]);
    dialGauge(s, [0.1, 0.035, 0.0375], 0.026, "needle_wash");
    dialGauge(s, [0.1, -0.035, 0.0375], 0.026, "needle_rinse");
    for (let i = 0; i < 3; i++) s.add(i ? p.rubber : p.ledGreen, cyl(s, 0.011, 6e-3, "z", 16), [-0.09 + i * 0.04, -0.03, 0.04]);
    s.add(p.ledRed, lathe(s, [[0, 0], [0.018, 0], [0.019, 8e-3], [0.014, 0.014], [0, 0.015]], 20).rotateX(Math.PI / 2), [0.03, -0.03, 0.038]);
  });
  if (s.fine(1)) {
    s.add(p.copper, pipe3(s, [[w - 0.06, roof + 3e-3, zb + 0.06], [w - 0.06, roof + 0.12, zb + 0.06], [w - 0.32, roof + 0.12, zb + 0.06]], 95e-4, 0.03, 10));
    s.add(p.brass, rbox(s, 0.05, 0.04, 0.04, 5e-3), [w - 0.2, roof + 0.12, zb + 0.06]);
    s.add(p.charcoal, cyl(s, 0.016, 0.04, "y", 16), [w - 0.2, roof + 0.16, zb + 0.06]);
    s.add(p.brass, lathe(s, [[0, 0], [0.016, 0], [0.018, 0.02], [0.012, 0.045], [0, 0.05]], 18), [w - 0.06, roof + 0.13, zb + 0.06]);
  }
  const hinge = [dx0, 1.124, zf];
  const door = s.joint("inspect_door", hinge);
  const dw = dx1 - dx0;
  blk(door, p.ss, [3e-3, dy0 - hinge[1] + 3e-3, -15e-4], [dw - 3e-3, dy1 - hinge[1] - 3e-3, 1e-3], r);
  blk(door, p.ss, [0.03, dy0 - hinge[1] + 0.03, -0.03], [dw - 0.03, dy1 - hinge[1] - 0.03, -15e-4], r);
  blk(door, p.gasket, [0.02, dy0 - hinge[1] + 0.02, -8e-3], [dw - 0.02, dy1 - hinge[1] - 0.02, -25e-4], 3e-3);
  pullHandle(door, p.ssBright, [0.76 - dx0, 0, 1e-3], 0.2, 0.045, 0.01, "y");
  for (const y of [-0.18, 0.18]) door.add(p.ssBright, cyl(door, 8e-3, 0.06, "y", 14), [-4e-3, y, 4e-3]);
  if (s.fine(2)) for (const x of [0.04, dw - 0.04]) for (const y of [-0.21, 0.21]) screw(door, p.ssBright, [x, y, 1e-3], 3e-3);
  for (const y of [-0.18, 0.18]) s.add(p.ssBright, cyl(s, 85e-4, 0.03, "y", 14), [dx0 - 4e-3, 1.124 + y + 0.045, zf + 4e-3]);
  return (b) => {
    turnJoint(b.joints.get("needle_wash"), "z", needleAngle2(66, 120));
    turnJoint(b.joints.get("needle_rinse"), "z", needleAngle2(85, 120));
    const pj = b.joints.get("conveyor_pawl");
    const rest = pj ? [pj.position.x, pj.position.y, pj.position.z] : [w / 2, deck + 0.05, zp];
    let phase = 0;
    return {
      open: (f) => turnJoint(b.joints.get("inspect_door"), "y", -Math.max(0, Math.min(1, f)) * (Math.PI / 2)),
      tick: (tt, dt, load) => {
        const l = Math.max(0, Math.min(1, load));
        phase += dt * 0.5 * l;
        slideJoint(pj, "x", 0.06 * Math.sin(phase * Math.PI * 2), rest);
        curtains.forEach((_, i) => turnJoint(b.joints.get(`curtain_${i}`), "z", l * 0.05 * Math.sin(tt * 1.7 + i * 1.3)));
      }
    };
  };
};
var peMat = null;
function carrierPE() {
  if (!peMat) {
    const c = document.createElement("canvas");
    c.width = c.height = 128;
    const x = c.getContext("2d");
    x.fillStyle = "#808080";
    x.fillRect(0, 0, 128, 128);
    let k = 12345;
    const rnd = () => (k = k * 1103515245 + 12345 & 2147483647) / 2147483647;
    for (let i = 0; i < 2600; i++) {
      const [px, py, r] = [rnd() * 128, rnd() * 128, 0.8 + rnd() * 1.8];
      const v = Math.round(110 + rnd() * 50);
      x.fillStyle = `rgba(${v},${v},${v},0.55)`;
      for (const [ox, oy] of [[0, 0], [128, 0], [0, 128], [-128, 0], [0, -128]]) {
        x.beginPath();
        x.arc(px + ox, py + oy, r, 0, Math.PI * 2);
        x.fill();
      }
    }
    const t = new THREE9.CanvasTexture(c);
    t.wrapS = t.wrapT = THREE9.RepeatWrapping;
    peMat = new THREE9.MeshStandardMaterial({ color: 2961203, roughness: 0.64, metalness: 0, bumpMap: t, bumpScale: 0.3 });
    peMat.userData.uv = "box";
    peMat.userData.uvScale = 1 / 0.06;
  }
  return peMat;
}
function openFrontBox(s, w, h, d, r) {
  if (s.detail === 0) return cutAbove(new THREE9.BoxGeometry(w, h, d), "z", d / 2 - 1e-4);
  return cutAbove(new RoundedBoxGeometry2(w, h, d, s.detail === 2 ? 3 : 1, r), "z", d / 2 - r + 1e-5);
}
function gnPan2(s) {
  const p = palette();
  const parts = [];
  const [W, L2] = [0.325, 0.53];
  const rim = roundRect(W, L2, 0.022);
  rim.holes.push(rectPath(new THREE9.Path(), W - 0.026, L2 - 0.026, 0.016, 0, 0, true));
  const rg = plate(s, rim, 25e-4, s.fine(2) ? 8e-4 : 0, 12);
  rg.rotateX(-Math.PI / 2);
  parts.push({ m: p.ss, g: rg, at: [0, -25e-4, 0] });
  const tmp = new Shop(s.detail, "pan");
  basin(tmp, p.ss, 0, 0, W - 0.03, L2 - 0.03, 0.063, -25e-4, 0.022, 8e-4);
  for (const g of shopGeoms(tmp)) parts.push({ m: p.ss, g });
  parts.push({ m: p.ss, g: rbox(s, W + 4e-3, 18e-4, L2 + 4e-3, 8e-4), at: [0, 9e-4, 0] });
  if (s.fine(2)) {
    parts.push({ m: p.ss, g: rbox(s, W - 0.05, 4e-3, L2 - 0.06, 3e-3), at: [0, 3e-3, 0] });
    parts.push({ m: p.ssBright, g: pipe3(s, [[0, 5e-3, -0.05], [0, 0.022, -0.035], [0, 0.022, 0.035], [0, 5e-3, 0.05]], 35e-4, 0.01, 8) });
  }
  return parts;
}
function shopGeoms(tmp) {
  const b = tmp.build(false);
  const out = [];
  b.group.traverse((o) => {
    const m = o;
    if (m.isMesh) out.push(m.geometry);
  });
  return out;
}
var insulatedCarrier = (s, e) => {
  const p = palette();
  const pe = carrierPE();
  const { w, d, h } = e;
  const [x0, x1] = [0.016, w - 0.014];
  const [y0, y1] = [0.02, h];
  const zF = -0.058;
  const R = 0.034;
  const bw = x1 - x0;
  const bh = y1 - y0;
  const bd = zF + d;
  const bx2 = (x0 + x1) / 2;
  const by = (y0 + y1) / 2;
  s.add(pe, openFrontBox(s, bw, bh, bd, R), [bx2, by, -d + bd / 2]);
  const [cw, ch] = [0.36, 0.525];
  const [cx, cy] = [bx2, 0.06 + ch / 2];
  const rr = 0.026;
  const bev = s.fine(1) ? 7e-3 : 0;
  const frame = roundRect(bw - 2 * bev, bh - 2 * bev, R - bev, 0, 0);
  frame.holes.push(rectPath(new THREE9.Path(), cw + 2 * bev + 4e-3, ch + 2 * bev + 4e-3, rr + bev + 2e-3, cx - bx2, cy - by, true));
  s.add(pe, plate(s, frame, R, bev, 16), [bx2, by, zF - R]);
  const back = -d + 0.034;
  const Lc = zF - R - back;
  s.add(pe, inward(openFrontBox(s, cw, ch, Lc + R + rr, rr)), [cx, cy, back + (Lc + R + rr) / 2]);
  if (bev) {
    const nb = s.fine(2) ? 5 : 2;
    const sec = [[15e-4, zF - 0.02], [15e-4, zF - 25e-4], ...arc(-25e-4, zF - 25e-4, 4e-3, 0, Math.PI / 2, nb).slice(1), [-(bev + 6e-3), zF + 15e-4], ...arc(-(bev + 6e-3), zF, 15e-4, Math.PI / 2, Math.PI, 2).slice(1), [-(bev + 75e-4), zF - 3e-3], [-5e-4, zF - 3e-3], [-5e-4, zF - 0.02]];
    const [xl, xr, yb, yt] = [cx - cw / 2, cx + cw / 2, cy - ch / 2, cy + ch / 2];
    const g = pathSweep(sec, filletPath([[xl, -yb], [xr, -yb], [xr, -yt], [xl, -yt]], rr, s.fine(2) ? 8 : 2, true), 0, true);
    g.rotateX(Math.PI / 2);
    s.add(pe, g);
  }
  const pitch = 0.085;
  const rims = [];
  for (let i = 0; i < 6; i++) rims.push(0.135 + i * pitch);
  if (s.fine(1))
    for (const y of rims)
      for (const sx of [-1, 1]) s.add(pe, rbox(s, 0.022, 0.012, Lc - 0.03, 5e-3), [cx + sx * (cw / 2 - 9e-3), y - 6e-3, back + (Lc - 0.03) / 2 + 0.02]);
  for (const sx of [-1, 1]) for (const sz of [-1, 1]) s.add(pe, rbox(s, 0.09, 0.03, 0.11, 0.01), [bx2 + sx * (bw / 2 - 0.06), y0 + 5e-3, -d / 2 - 0.03 + sz * (bd / 2 - 0.07)]);
  if (s.fine(1)) {
    for (const sx of [-1, 1]) s.add(pe, rbox(s, 0.04, 0.012, bd - 0.14, 5e-3), [bx2 + sx * 0.12, y1 - 2e-3, -d + bd / 2]);
    for (const sx of [-1, 1]) for (const sz of [-1, 1]) s.add(pe, cyl(s, 0.018, 0.01, "y", 20), [bx2 + sx * (bw / 2 - 0.05), y1 + 0, -d + bd / 2 + sz * (bd / 2 - 0.05)]);
  }
  const hy = 0.495;
  const hz = -d + bd / 2 + 0.02;
  for (const [xs, sx] of [
    [x0, -1],
    [x1, 1]
  ]) {
    const ring = roundRect(0.2, 0.075, 0.03);
    ring.holes.push(rectPath(new THREE9.Path(), 0.16, 0.045, 0.018, 0, 0, true));
    const g = plate(s, ring, 0.012, s.fine(1) ? 4e-3 : 0, 12);
    g.rotateY(Math.PI / 2);
    s.add(pe, g, [xs + sx * 4e-3 - 6e-3, hy, hz]);
    s.add(p.rubber, rbox(s, 3e-3, 0.045, 0.16, 2e-3), [xs + sx * 0, hy, hz]);
    s.add(pe, cyl(s, 0.011, 0.165, "z", 16), [xs + sx * 0, hy + 0.012, hz]);
  }
  const lY = [0.2, 0.46];
  for (const y of lY) s.add(pe, rbox(s, 8e-3, 0.04, 0.02, 3e-3), [x1 + 3e-3, y, zF - 0.022]);
  const ax = [0.01, h / 2, -4e-3];
  const hingeY = [0.09, 0.31, 0.53];
  for (const y of hingeY) {
    s.add(pe, rbox(s, 0.01, 0.04, 0.06, 4e-3), [x0 + 2e-3, y + 0.038, zF - 0.012]);
    s.add(pe, cyl(s, 0.011, 0.04, "y", 16), [ax[0], y + 0.038, ax[2]]);
    s.add(p.ssBright, cyl(s, 35e-4, 0.082, "y", 10), [ax[0], y + 0.0205, ax[2]]);
    if (s.fine(1)) for (const yy of [y - 0.0205, y + 0.0615]) s.add(p.ssBright, cyl(s, 55e-4, 3e-3, "y", 12), [ax[0], yy, ax[2]]);
  }
  dataPlate3(s, [bx2, 0.08, -d + 2e-4], [0, Math.PI, 0], 0.08, 0.05);
  const pan = gnPan2(s);
  rims.forEach((y, i) => stamp(s.joint(`pan_${i}`, [cx, y, back + 4e-3 + 0.265]), pan, [0, 0, 0]));
  const door = s.joint("carrier_door", ax);
  const Dq = (q) => [q[0] - ax[0], q[1] - ax[1], q[2] - ax[2]];
  const [dx0, dx1, dy0, dy1, dz0, dz1] = [0.02, w - 0.016, y0 + 8e-3, y1 - 8e-3, -0.052, -6e-3];
  const dc = Dq([(dx0 + dx1) / 2, (dy0 + dy1) / 2, (dz0 + dz1) / 2]);
  door.add(pe, s.detail ? new RoundedBoxGeometry2(dx1 - dx0, dy1 - dy0, dz1 - dz0, s.detail === 2 ? 3 : 1, 0.02) : new THREE9.BoxGeometry(dx1 - dx0, dy1 - dy0, dz1 - dz0), dc);
  const gk = roundRect(cw + 0.05, ch + 0.05, rr + 0.02);
  gk.holes.push(rectPath(new THREE9.Path(), cw + 0.022, ch + 0.022, rr + 8e-3, 0, 0, true));
  door.add(p.rubber, plate(door, gk, 55e-4, s.fine(1) ? 15e-4 : 0, 12), Dq([cx, cy, dz0 - 55e-4]));
  if (s.fine(1)) {
    const field = roundRect(dx1 - dx0 - 0.05, dy1 - dy0 - 0.05, 0.03);
    field.holes.push(rectPath(new THREE9.Path(), dx1 - dx0 - 0.08, dy1 - dy0 - 0.08, 0.02, 0, 0, true));
    door.add(pe, plate(door, field, 4e-3, 15e-4, 12), Dq([(dx0 + dx1) / 2, (dy0 + dy1) / 2, dz1 - 15e-4]));
    door.add(p.ssBright, rbox(door, 0.13, 0.08, 2e-3, 2e-3), Dq([w / 2, 0.36, dz1 + 8e-4]));
    door.add(p.hdpe, rbox(door, 0.12, 0.068, 15e-4, 8e-4), Dq([w / 2, 0.36, dz1 + 21e-4]));
  }
  const vc = [w / 2, 0.52, dz1];
  door.add(pe, cyl(door, 0.04, 6e-3, "z", 32), Dq([vc[0], vc[1], vc[2] + 2e-3]));
  const sector = (r0, r1, a0, a1) => {
    const sh = new THREE9.Shape();
    sh.absarc(0, 0, r1, a0, a1, false);
    sh.absarc(0, 0, r0, a1, a0, true);
    return sh;
  };
  for (let i = 0; i < 4; i++) {
    const a = i * Math.PI / 2;
    door.add(p.rubber, plate(door, sector(0.012, 0.03, a - 0.32, a + 0.32), 8e-4, 0, 8), Dq([vc[0], vc[1], vc[2] + 52e-4]));
  }
  const cap = door.joint("vent_cap", Dq([vc[0], vc[1], vc[2] + 6e-3]));
  const disc = new THREE9.Shape();
  disc.absarc(0, 0, 0.036, 0, Math.PI * 2, false);
  for (let i = 0; i < 4; i++) {
    const a = i * Math.PI / 2 + Math.PI / 4;
    const hole = new THREE9.Path();
    hole.absarc(0, 0, 0.0305, a + 0.3, a - 0.3, true);
    hole.absarc(0, 0, 0.0115, a - 0.3, a + 0.3, false);
    disc.holes.push(hole);
  }
  cap.add(pe, plate(cap, disc, 6e-3, s.fine(1) ? 15e-4 : 0, 32), [0, 0, 0]);
  cap.add(pe, rbox(cap, 0.012, 0.064, 0.012, 4e-3), [0, 0, 9e-3]);
  cap.add(p.ssBright, rbox(cap, 3e-3, 0.01, 2e-3, 1e-3), [0, 0.04, 3e-3]);
  for (const a of [Math.PI / 2, Math.PI / 4]) door.add(a === Math.PI / 2 ? p.ssDull : p.hdpe, cyl(door, 22e-4, 1e-3, "z", 10), Dq([vc[0] + Math.cos(a) * 0.046, vc[1] + Math.sin(a) * 0.046, vc[2] + 3e-4]));
  lY.forEach((y, i) => {
    const lj = door.joint(`latch_${i}`, Dq([x1 - 0.022, y, dz1 + 4e-3]));
    lj.add(p.plastic, rbox(lj, 0.04, 0.034, 0.012, 4e-3), [0.012, 0, 2e-3]);
    lj.add(p.plastic, rbox(lj, 8e-3, 0.03, 0.03, 3e-3), [0.034, 0, -0.012]);
    lj.add(p.plastic, rbox(lj, 9e-3, 0.026, 0.012, 3e-3), [0.031, 0, -0.03]);
    lj.add(p.ssBright, cyl(lj, 3e-3, 0.04, "y", 8), [-4e-3, 0, 0]);
    door.add(p.plastic, rbox(door, 0.016, 0.044, 8e-3, 3e-3), Dq([x1 - 0.026, y, dz1 + 2e-3]));
  });
  for (const y of hingeY) {
    door.add(pe, cyl(door, 0.011, 0.034, "y", 16), Dq([ax[0], y - 0, ax[2]]));
    door.add(pe, rbox(door, 0.02, 0.034, 0.016, 4e-3), Dq([0.022, y, ax[2] - 4e-3]));
  }
  return (b) => {
    let pans = 3;
    const showPans = () => {
      for (let i = 0; i < 6; i++) {
        const j = b.joints.get(`pan_${i}`);
        if (j) j.visible = i < pans;
      }
    };
    showPans();
    const vent = (v) => turnJoint(b.joints.get("vent_cap"), "z", -Math.max(0, Math.min(1, v)) * (Math.PI / 4));
    vent(0);
    return {
      open: (f) => {
        const k = Math.max(0, Math.min(1, f));
        for (let i = 0; i < 2; i++) turnJoint(b.joints.get(`latch_${i}`), "z", Math.min(1, k * 8) * 1.3);
        turnJoint(b.joints.get("carrier_door"), "y", -Math.max(0, (k - 0.1) / 0.9) * Math.PI);
      },
      set: (name, v) => {
        if (name === "vent") vent(v);
        else if (name === "pans") {
          pans = Math.max(0, Math.min(6, Math.round(v)));
          showPans();
        }
      }
    };
  };
};
var foodProcessor = (s, e) => {
  const p = palette();
  const { w, d } = e;
  const cx = w / 2;
  const cz = -0.155;
  const r = 0.02;
  if (s.detail === 0) {
    blk(s, p.ss, [0.012, 0, -d + 8e-3], [w - 0.012, 0.172, -0.02], 0);
    const bowl = new THREE9.CylinderGeometry(0.098, 0.09, 0.133, 10, 1, true);
    s.add(p.glass, bowl, [cx, 0.2385, cz]);
    s.add(p.glass, new THREE9.CylinderGeometry(0.1, 0.1, 0.02, 10), [cx, 0.315, cz]);
    s.add(p.glass, new THREE9.CylinderGeometry(0.033, 0.033, 0.07, 8, 1, true), [cx - 0.035, 0.358, cz + 0.03]);
    s.joint("s_blade_spin", [cx, 0.2, cz]).add(p.ssBright, new THREE9.BoxGeometry(0.15, 4e-3, 0.02), [0, 0.01, 0]);
    s.joint("pusher", [cx - 0.035, 0.393, cz + 0.03]).add(p.hdpe, new THREE9.CylinderGeometry(0.03, 0.03, 0.08, 8), [0, -0.03, 0]);
    return (b) => {
      const pj = b.joints.get("pusher");
      const rest = pj ? [pj.position.x, pj.position.y, pj.position.z] : [cx - 0.035, 0.393, cz + 0.03];
      let a = 0;
      return {
        tick: (_t, dt, load) => {
          a += dt * 45 * Math.max(0, Math.min(1, load));
          turnJoint(b.joints.get("s_blade_spin"), "y", a);
        },
        // Far off the lid stays put; the pusher draws up its tube, never out of it.
        open: (f) => slideJoint(pj, "y", Math.max(0, Math.min(1, f)) * 0.025, rest)
      };
    };
  }
  for (const sx of [-1, 1]) for (const sz of [-1, 1]) s.add(p.rubber, cyl(s, 0.012, 0.012, "y", 16), [cx + sx * 0.085, 6e-3, -d / 2 + sz * 0.11]);
  blk(s, p.ss, [0.012, 0.012, -d + 8e-3], [w - 0.012, 0.165, -0.02], r);
  blk(s, p.plastic, [0.016, 0.163, -d + 0.012], [w - 0.016, 0.172, -0.024], 6e-3);
  blk(s, p.plastic, [0.04, 0.035, -0.0215], [w - 0.04, 0.14, -0.019], 6e-3);
  s.add(p.bakelite, rbox(s, 0.11, 0.032, 0.012, 5e-3), [cx, 0.11, -0.014]);
  s.add(p.bakelite, rbox(s, 0.11, 0.032, 0.014, 5e-3), [cx, 0.068, -0.013], [0.12, 0, 0]);
  s.add(p.ledGreen, rbox(s, 0.03, 6e-3, 15e-4, 6e-4), [cx, 0.11, -76e-4]);
  s.add(p.ledRed, rbox(s, 0.03, 6e-3, 15e-4, 6e-4), [cx, 0.068, -58e-4]);
  if (s.fine(2)) for (const x of [0.0118, w - 0.0128]) for (let i = 0; i < 6; i++) blk(s, p.enamel, [x, 0.04, -0.24 + i * 0.022], [x + 1e-3, 0.12, -0.232 + i * 0.022], 0);
  dataPlate3(s, [cx, 0.09, -d + 78e-4], [0, Math.PI, 0], 0.07, 0.04);
  const yb = 0.172;
  s.add(p.ssBright, cyl(s, 6e-3, 0.1, "y", 12), [cx, yb + 0.05, cz]);
  s.add(p.plastic, cyl(s, 0.03, 0.01, "y", 24), [cx, yb + 5e-3, cz]);
  s.add(p.ssBright, cyl(s, 4e-3, 0.02, "y", 10), [cx + 0.07, yb + 0.01, cz - 0.07]);
  const yt = 0.305;
  s.add(p.glass, lathe(s, [[0.012, yb + 0.012], [0.086, yb + 0.012], [0.09, yb + 0.02], [0.095, yt - 4e-3], [0.098, yt], [0.092, yt], [0.089, yb + 0.022], [0.084, yb + 0.016], [0.014, yb + 0.016], [0.012, 0.29], [9e-3, 0.29], [9e-3, yb + 0.012]], 48), [cx, 0, cz]);
  s.add(p.glass, pipe3(s, [[cx + 0.067, yt - 0.02, cz + 0.067], [cx + 0.098, yt - 0.03, cz + 0.098], [cx + 0.098, yb + 0.03, cz + 0.098], [cx + 0.067, yb + 0.03, cz + 0.067]], 9e-3, 0.02, 10));
  if (s.fine(2)) for (let i = 0; i < 3; i++) {
    const a = i / 3 * Math.PI * 2 + 0.3;
    s.add(p.glass, rbox(s, 0.02, 8e-3, 0.012, 3e-3), [cx + Math.cos(a) * 0.09, yb + 0.016, cz + Math.sin(a) * 0.09], [0, -a, 0]);
  }
  const blade = s.joint("s_blade_spin", [cx, 0.2, cz]);
  blade.add(p.plastic, lathe(blade, [[95e-4, -0.02], [0.017, -0.02], [0.016, 0.06], [0.012, 0.075], [8e-3, 0.082], [0, 0.083]], 24), [0, 0, 0]);
  const scim = new THREE9.Shape();
  scim.moveTo(0, -0.011);
  scim.quadraticCurveTo(0.05, -0.016, 0.074, -2e-3);
  scim.lineTo(0.074, 4e-3);
  scim.quadraticCurveTo(0.045, 2e-3, 0, 0.011);
  scim.lineTo(0, -0.011);
  for (const [y, a, tilt] of [
    [-4e-3, 0, 0.1],
    [0.022, Math.PI, -0.1]
  ]) {
    const g = plate(blade, scim, 16e-4, 0, 10);
    g.rotateX(-Math.PI / 2);
    blade.add(p.ssBright, g, [0, y, 0], [0, a, tilt]);
  }
  const H = [cx, yt + 4e-3, cz - 0.104];
  const L2 = (q) => [q[0] - H[0], q[1] - H[1], q[2] - H[2]];
  for (const sx of [-1, 1]) {
    s.add(p.plastic, cyl(s, 55e-4, 0.014, "x", 16), [cx + sx * 0.0175, H[1], H[2]]);
    s.add(p.plastic, rbox(s, 0.014, 0.012, 0.01, 3e-3), [cx + sx * 0.0175, yt - 4e-3, cz - 0.098]);
  }
  if (s.fine(2)) s.add(p.ssBright, cyl(s, 18e-4, 0.05, "x", 10), [H[0], H[1], H[2]]);
  const lid = s.joint("lid", H);
  lid.add(p.glass, lathe(lid, [[0, yt + 0.024], [0.07, yt + 0.02], [0.094, yt + 8e-3], [0.1, yt], [0.1, yt - 6e-3], [0.097, yt - 6e-3], [0.097, yt + 2e-3], [0.09, yt + 6e-3], [0.068, yt + 0.016], [0, yt + 0.02]], 48), L2([cx, 0, cz]));
  lid.add(p.glass, cyl(lid, 52e-4, 0.02, "x", 16), [0, 0, 0]);
  lid.add(p.glass, rbox(lid, 0.02, 8e-3, 0.012, 3e-3), [0, -8e-4, 6e-3]);
  const fx = cx - 0.035;
  const fz = cz + 0.03;
  lid.add(p.glass, lathe(lid, [[0.03, yt + 0.01], [0.031, 0.385], [0.036, 0.39], [0.036, 0.393], [0.027, 0.393], [0.026, yt + 0.012]], 32), L2([fx, 0, fz]));
  s.add(p.glass, rbox(s, 0.016, 0.115, 0.012, 4e-3), [cx + 0.07, yt - 0.0575, cz - 0.07], [0, Math.PI / 4, 0]);
  lid.add(p.glass, new THREE9.BoxGeometry(0.016, 0.016, 0.012), L2([cx + 0.07, yt + 7e-3, cz - 0.07]), [0, Math.PI / 4, 0]);
  const pusher = lid.joint("pusher", L2([fx, 0.393, fz]));
  pusher.add(p.hdpe, cyl(pusher, 0.024, 0.075, "y", 24), [0, -0.035, 0]);
  pusher.add(p.hdpe, lathe(pusher, [[0, 0], [0.036, 0], [0.037, 6e-3], [0.03, 0.014], [0, 0.016]], 28), [0, 5e-4, 0]);
  return (b) => {
    let a = 0;
    const pj = b.joints.get("pusher");
    const rest = pj ? [pj.position.x, pj.position.y, pj.position.z] : L2([fx, 0.393, fz]);
    return {
      tick: (_t, dt, load) => {
        a += dt * 45 * Math.max(0, Math.min(1, load));
        turnJoint(b.joints.get("s_blade_spin"), "y", a);
      },
      // Open: the lid swings up on its hinge, front first, the pusher seated in its tube and drawn up a little.
      open: (f) => {
        const k = Math.max(0, Math.min(1, f));
        turnJoint(b.joints.get("lid"), "x", -0.62 * k);
        slideJoint(pj, "y", k * 0.022, rest);
      }
    };
  };
};
var rotarySlicer = (s, e) => {
  const p = palette();
  const { w, d } = e;
  const R = 0.152;
  const tilt = 0.52;
  const [ct, st] = [Math.cos(tilt), Math.sin(tilt)];
  const bc = [0.3, 0.27, -0.33];
  const f2 = s.fine(2);
  const rb = (sh, x, y, z, r) => f2 ? rbox(sh, x, y, z, r) : new THREE9.BoxGeometry(x, y, z);
  const piv = [bc[0] + 0.112 * ct + 0.134 * st, bc[1] + 0.112 * st - 0.134 * ct, -0.24];
  const C = (q) => [q[0] - piv[0], q[1] - piv[1], q[2] - piv[2]];
  const slicerHooks = (b) => {
    let a = 0;
    let pos = 0;
    let thick = 0.3;
    const cj = b.joints.get("carriage_slide");
    const rest = cj ? [cj.position.x, cj.position.y, cj.position.z] : piv;
    const gj = b.joints.get("gauge_plate");
    const grest = gj ? [gj.position.x, gj.position.y, gj.position.z] : [0, 0, 0];
    const place = () => slideJoint(cj, "z", -pos * 0.15, rest);
    const gauge3 = () => {
      slideJoint(gj, "x", -thick * 0.02, grest);
      turnJoint(b.joints.get("index_knob"), "z", -thick * Math.PI * 1.2);
    };
    place();
    gauge3();
    let tt = 0;
    return {
      tick: (_t, dt, load) => {
        const l = Math.max(0, Math.min(1, load));
        a += dt * 30 * l;
        turnJoint(b.joints.get("rotary_blade_spin"), "x", a);
        if (l > 0) {
          tt += dt * l;
          pos = Math.sin(tt * Math.PI * 1.2);
          place();
        }
      },
      set: (name, v) => {
        if (name === "carriage") {
          pos = Math.max(-1, Math.min(1, v));
          place();
        } else if (name === "thickness") {
          thick = Math.max(0, Math.min(1, v));
          gauge3();
        }
      }
    };
  };
  const faceX = (y) => bc[0] + (-0.035 - (y - bc[1]) * st) / ct;
  const housing = new THREE9.Shape();
  housing.moveTo(0.06, 0.1);
  housing.lineTo(faceX(0.1), 0.1);
  housing.lineTo(faceX(0.392), 0.392);
  housing.quadraticCurveTo(faceX(0.392) - 0.022, 0.438, 0.125, 0.437);
  housing.quadraticCurveTo(0.064, 0.436, 0.06, 0.37);
  housing.lineTo(0.06, 0.1);
  const hz0 = -0.565;
  const hz1 = -0.125;
  const hb = f2 ? 0.014 : 0;
  const housingGeo = (sh) => {
    if (!f2) return creased(plate(sh, housing, hz1 - hz0, 0, 10), 0.86);
    const g = new THREE9.ExtrudeGeometry(housing, { depth: hz1 - hz0 - 2 * hb, bevelEnabled: true, bevelThickness: hb, bevelSize: hb, bevelSegments: 6, curveSegments: 28 });
    g.translate(0, 0, hb);
    return creased(g, 0.5);
  };
  const wx = 0.06 - hb;
  if (s.detail === 0) {
    blk(s, p.alu, [0.02, 0, -d + 0.02], [w - 0.02, 0.1, -0.02], 0);
    s.add(p.alu, housingGeo(s), [0, 0, hz0]);
    s.at(bc, [0, 0, tilt], () => {
      s.joint("rotary_blade_spin", [0, 0, 0]).add(p.ssBright, alongAxis(new THREE9.CylinderGeometry(R + 9e-3, R + 9e-3, 8e-3, 14), "x"), [2e-3, 0, 0]);
      s.joint("gauge_plate", [0, 0, 0]).add(p.alu, new THREE9.BoxGeometry(0.012, 0.14, 0.19), [-0.011, -0.07, -0.095]);
    });
    const car2 = s.joint("carriage_slide", piv);
    car2.at([0, 0, 0], [0, 0, tilt], () => car2.add(p.alu, new THREE9.BoxGeometry(0.21, 0.03, 0.26), [0, 0, 0]));
    car2.add(p.alu, new THREE9.BoxGeometry(0.02, 0.2, 0.02), C([0.47, 0.24, -0.08]));
    s.joint("index_knob", [0.12, 0.065, -0.02]).add(p.bakelite, new THREE9.CylinderGeometry(0.03, 0.03, 0.025, 8).rotateX(Math.PI / 2), [0, 0, 0.0125]);
    return slicerHooks;
  }
  for (const x of [0.06, w - 0.06]) for (const z of [-0.06, -d + 0.06]) s.add(p.rubber, lathe(s, f2 ? [[0, 0], [0.026, 0], [0.024, 0.02], [0.018, 0.03], [0, 0.03]] : [[0, 0], [0.026, 2e-3], [0.02, 0.03], [0, 0.03]], 20), [x, 0, z]);
  blk(s, p.alu, [0.02, 0.03, -d + 0.02], [w - 0.02, 0.1, -0.02], 0.03);
  s.add(p.alu, housingGeo(s), [0, 0, hz0]);
  s.add(p.alu, lathe(s, [[0, 0], [0.085, 0], [0.085, 0.012], [0.07, 0.03], [0.03, 0.04], [0, 0.04]], f2 ? 48 : 40).rotateZ(Math.PI / 2), [wx + 5e-4, 0.27, -0.36]);
  if (f2) for (let i = 0; i < 6; i++) s.add(p.enamel, rb(s, 2e-3, 45e-4, 0.07, 15e-4), [wx - 9e-4, 0.125 + i * 9e-3, -0.36]);
  s.add(p.rubber, cyl(s, 9e-3, 0.03, "z", 12), [0.12, 0.13, hz0 - 0.012]);
  {
    const [rx0, rx1, rz0, rz1] = [0.045, 0.3, -0.115, -0.032];
    const path = filletPath([[rx0, rz1], [rx1, rz1], [rx1, rz0], [rx0, rz0]], 0.012, f2 ? 5 : 1, true);
    s.add(p.ssDull, pathSweep(sheetOutline([[8e-3, 0], [3e-3, 0], ...arc(3e-3, 3e-3, 3e-3, -Math.PI / 2, -Math.PI, f2 ? 3 : 1).slice(1), [0, 8e-3], ...arc(15e-4, 8e-3, 15e-4, Math.PI, 0, f2 ? 4 : 1).slice(1)], 1e-3), path, 0.1006, true));
    const tg = plate(s, planShape(offsetPath(path, 8e-3, true)), 1e-3);
    tg.rotateX(-Math.PI / 2);
    s.add(p.ssDull, tg, [0, 0.1001, 0]);
  }
  dataPlate3(s, [0.3, 0.065, -d + 0.0198], [0, Math.PI, 0], 0.07, 0.035);
  s.add(p.ledGreen, cyl(s, 0.011, 8e-3, "z", 18), [0.44, 0.065, -0.016]);
  s.add(p.rubber, cyl(s, 0.011, 8e-3, "z", 18), [0.48, 0.065, -0.016]);
  if (s.fine(1)) for (let i = 0; i < 9; i++) {
    const a = Math.PI * 1.1 - i / 8 * Math.PI * 1.2;
    s.add(p.enamel, new THREE9.BoxGeometry(15e-4, 7e-3, 8e-4), [0.12 + Math.cos(a) * 0.038, 0.065 + Math.sin(a) * 0.038, -0.0196], [0, 0, a - Math.PI / 2]);
  }
  const ik = s.joint("index_knob", [0.12, 0.065, -0.02]);
  if (f2) knob(ik, p.bakelite, p.ssBright, [0, 0, 0], 0.03);
  else ik.add(p.bakelite, knobGeo(ik, 0.03).rotateX(Math.PI / 2), [0, 0, 0]);
  s.at(bc, [0, 0, tilt], () => {
    s.add(p.alu, cyl(s, 0.05, 0.034, "x", f2 ? 40 : 32), [-0.022, 0, 0]);
    const knife = s.joint("rotary_blade_spin", [0, 0, 0]);
    const kp = f2 ? [[0, -3e-3], [0.11, -3e-3], [R - 4e-3, -7e-4], [R, 0], [R - 4e-3, 7e-4], [0.11, 22e-4], [0.05, 4e-3], [0, 4e-3]] : [[0, -3e-3], [R - 4e-3, -1e-3], [R, 0], [R - 4e-3, 12e-4], [0, 4e-3]];
    knife.add(p.ssBright, lathe(knife, kp, f2 ? 96 : 72).rotateZ(-Math.PI / 2), [1e-3, 0, 0]);
    if (knife.fine(1)) for (let i = 0; i < 4; i++) {
      const a = i / 4 * Math.PI * 2;
      knife.add(p.ssDull, cyl(knife, 6e-3, 3e-3, "x", 12), [4e-3, Math.cos(a) * 0.085, Math.sin(a) * 0.085]);
    }
    s.add(p.alu, lathe(s, [[0, 0.016], [0.06, 0.013], [0.1, 6e-3], [0.116, 0], [0, 0]], f2 ? 64 : 48).rotateZ(-Math.PI / 2), [7e-3, 0, 0]);
    s.add(p.bakelite, lathe(s, [[0, 0], [0.022, 0], [0.024, 8e-3], [0.016, 0.022], [0, 0.024]], 24).rotateZ(-Math.PI / 2), [0.022, 0, 0]);
    const a0 = -0.35;
    const a1 = Math.PI + 0.9;
    const ring = torus(s, R + 9e-3, 7e-3, "x", a1 - a0, f2 ? 96 : 64, f2 ? 10 : 8);
    ring.rotateX(-a0);
    s.add(p.alu, ring, [4e-3, 0, 0]);
    s.add(p.alu, rb(s, 0.046, 0.04, 0.05, 0.01), [-0.02, R + 0.016, 0]);
    const gp = s.joint("gauge_plate", [0, 0, 0]);
    const gs = new THREE9.Shape();
    gs.moveTo(0, -0.14);
    gs.lineTo(0.19, -0.14);
    gs.lineTo(0.2, 0.01);
    gs.absarc(0, 0, 0.157, 0.05, -0.9, true);
    gs.lineTo(0, -0.14);
    const gpg = plate(gp, gs, 0.012, f2 ? 2e-3 : 0, 24);
    gpg.rotateY(Math.PI / 2);
    gp.add(p.alu, gpg, [-0.011, 0, 0]);
    gp.add(p.alu, cyl(gp, 0.013, 0.036, "x", 20), [-0.029, -0.085, -0.11]);
    s.at([0.01, R + 0.05, -0.02], [0, 0, 0], () => {
      s.add(p.alu, rb(s, 0.07, 0.04, 0.09, 0.012), [0, 0, 0]);
      for (const z of [-0.025, 0.025]) s.add(p.ceramic, cyl(s, 0.014, 0.012, "x", 16), [0.03, -0.012, z]);
      s.add(p.bakelite, knobGeo(s, 0.016), [0, 0.02, 0]);
    });
  });
  s.add(p.ssBright, cyl(s, 0.012, d - 0.12, "z", f2 ? 20 : 16), [0.45, 0.115, -d / 2]);
  for (const z of [-0.07, -d + 0.07]) s.add(p.alu, rb(s, 0.04, 0.03, 0.03, 6e-3), [0.45, 0.112, z]);
  const car = s.joint("carriage_slide", piv);
  car.add(p.alu, rb(car, 0.05, 0.04, 0.08, 8e-3), C([0.45, 0.13, -0.24]));
  car.add(p.alu, rb(car, 0.032, 0.075, 0.05, 8e-3), C([0.45, 0.18, -0.24]));
  car.at([0, 0, 0], [0, 0, tilt], () => {
    car.add(p.alu, rb(car, 0.09, 0.014, 0.12, 5e-3), [0, -0.011, 0]);
    car.add(p.alu, rb(car, 0.21, 8e-3, 0.26, 3e-3), [0, 0, 0]);
    for (const sz of [-1, 1]) car.add(p.alu, rb(car, 0.21, 0.03, 6e-3, 2e-3), [0, 0.014, sz * 0.128]);
    car.add(p.alu, rb(car, 6e-3, 0.05, 0.26, 2e-3), [0.102, 0.022, 0]);
    if (car.fine(2)) for (let i = 0; i < 7; i++) car.add(p.alu, rb(car, 0.19, 16e-4, 4e-3, 8e-4), [0, 46e-4, -0.09 + i * 0.03]);
    car.add(p.ssBright, cyl(car, 6e-3, 0.2, "x", 12), [0, 0.13, -0.11]);
    car.add(p.alu, rb(car, 0.012, 0.12, 0.012, 4e-3), [0.1, 0.065, -0.11]);
    car.add(p.alu, rb(car, 0.04, 0.025, 0.025, 6e-3), [0.02, 0.13, -0.11]);
    car.add(p.alu, rb(car, 8e-3, 0.08, 0.12, 3e-3), [0, 0.08, -0.05]);
    car.add(p.alu, rb(car, 0.02, 0.012, 0.07, 4e-3), [0.015, 0.125, -0.08]);
    car.add(p.bakelite, knobGeo(car, 0.016), [0.02, 0.15, -0.11]);
    if (car.fine(2)) for (let i = 0; i < 4; i++) for (let k = 0; k < 3; k++) car.add(p.ssBright, cyl(car, 16e-4, 0.01, "x", 6, 3e-4), [-8e-3, 0.055 + k * 0.02, -0.09 + i * 0.026]);
  });
  car.add(p.alu, pipe3(car, [C([0.45, 0.13, -0.2]), C([0.45, 0.13, -0.085]), C([0.47, 0.34, -0.08])], 8e-3, 0.03, 12));
  car.add(p.bakelite, lathe(car, [[0, 0], [0.016, 0], [0.019, 0.02], [0.016, 0.04], [0, 0.043]], 20), C([0.47, 0.335, -0.08]));
  return slicerHooks;
};
function knobGeo(s, r) {
  return lathe(s, [[0, 0], [r * 0.7, 0], [r, r * 0.4], [r * 0.95, r * 0.9], [r * 0.6, r * 1.25], [0, r * 1.35]], 20);
}
function drawReadout(c, v, unit = "kg") {
  const x = c.getContext("2d");
  x.fillStyle = "#050807";
  x.fillRect(0, 0, c.width, c.height);
  const text = Math.max(0, Math.min(99.99, v)).toFixed(2).padStart(5, " ");
  const seg = { "0": "abcdef", "1": "bc", "2": "abged", "3": "abgcd", "4": "fgbc", "5": "afgcd", "6": "afgedc", "7": "abc", "8": "abcdefg", "9": "abcdfg", " ": "" };
  const H = c.height * 0.7;
  const W = H * 0.5;
  const t = H * 0.11;
  const y0 = (c.height - H) / 2;
  let px = c.width - 12 - 5 * (W + 14) + 6;
  const draw = (on, rx, ry, rw, rh) => {
    x.fillStyle = on ? "#5dff8a" : "#0c1a12";
    x.fillRect(rx, ry, rw, rh);
  };
  for (const ch of text) {
    if (ch === ".") {
      x.fillStyle = "#5dff8a";
      x.fillRect(px - 10, y0 + H - t, t, t);
      continue;
    }
    const on = seg[ch] ?? "";
    draw(on.includes("a"), px + t, y0, W - 2 * t, t);
    draw(on.includes("g"), px + t, y0 + H / 2 - t / 2, W - 2 * t, t);
    draw(on.includes("d"), px + t, y0 + H - t, W - 2 * t, t);
    draw(on.includes("f"), px, y0 + t * 0.6, t, H / 2 - t);
    draw(on.includes("b"), px + W - t, y0 + t * 0.6, t, H / 2 - t);
    draw(on.includes("e"), px, y0 + H / 2 + t * 0.4, t, H / 2 - t);
    draw(on.includes("c"), px + W - t, y0 + H / 2 + t * 0.4, t, H / 2 - t);
    px += W + 14;
  }
  x.fillStyle = "#5dff8a";
  x.font = `${Math.round(c.height * 0.22)}px sans-serif`;
  x.fillText(unit, c.width - 34, c.height - 10);
}
var portionScale = (s, e) => {
  const p = palette();
  const { w, d, h } = e;
  const far = s.detail === 0;
  if (!far) for (const x of [0.04, w - 0.04]) for (const z of [-0.06, -d + 0.04]) {
    s.add(p.rubber, cyl(s, 0.012, 6e-3, "y", 16), [x, 3e-3, z]);
    s.add(p.ssBright, cyl(s, 4e-3, 0.01, "y", 10), [x, 0.01, z]);
  }
  blk(s, p.ss, [0.01, 0.012, -d + 8e-3], [w - 0.01, 0.088, -0.045], 8e-3);
  const wedge = new THREE9.Shape([new THREE9.Vector2(0, 0), new THREE9.Vector2(-0.04, 0), new THREE9.Vector2(-0.032, 0.058), new THREE9.Vector2(0, 0.076)]);
  const wg = plate(s, wedge, w - 0.02, s.fine(1) ? 15e-4 : 0, 4);
  if (far) blk(s, p.ss, [0.01, 0, -d + 8e-3], [w - 0.01, 0.012, -5e-3], 0);
  wg.rotateY(Math.PI / 2);
  s.add(p.ss, wg, [0.01, 0.012, -0.045]);
  const slope = Math.atan2(8e-3, 0.058);
  const canvas2 = document.createElement("canvas");
  canvas2.width = 256;
  canvas2.height = 72;
  drawReadout(canvas2, 0);
  const tex2 = new THREE9.CanvasTexture(canvas2);
  tex2.colorSpace = THREE9.SRGBColorSpace;
  const lcd = new THREE9.MeshBasicMaterial({ map: tex2 });
  lcd.userData.uv = "own";
  s.at([w / 2 - 0.04, 0.048, -86e-4], [-slope, 0, 0], () => {
    s.add(p.screen, rbox(s, 0.13, 0.034, 2e-3, 1e-3), [0, 4e-3, 15e-4]);
    s.add(lcd, new THREE9.PlaneGeometry(0.12, 0.028), [0, 4e-3, 28e-4]);
    if (!far) for (let i = 0; i < 3; i++) s.add(p.rubber, rbox(s, 0.016, 0.011, 3e-3, 2e-3), [0.1 + i * 0.022, -2e-3, 12e-4]);
    if (s.fine(1)) s.add(p.ledGreen, cyl(s, 25e-4, 2e-3, "z", 10), [0.1, 0.012, 12e-4]);
  });
  const pz = -0.04 - 0.145;
  const pw = 0.29;
  if (far) {
    blk(s, p.ss, [w / 2 - pw / 2, h - 0.01, pz - pw / 2], [w / 2 + pw / 2, h, pz + pw / 2], 0);
    s.add(p.ssDull, new THREE9.CylinderGeometry(0.03, 0.03, h - 0.01 - 0.088, 6, 1, true), [w / 2, (h - 0.01 + 0.088) / 2, pz]);
    return readoutHooks(canvas2, tex2);
  }
  s.add(p.ssDull, cyl(s, 0.03, 0.013, "y", 24), [w / 2, 0.0945, pz]);
  if (s.fine(1)) s.add(p.rubber, torus(s, 0.031, 2e-3, "y", Math.PI * 2, 24, 6), [w / 2, 0.089, pz]);
  for (const a of [0, Math.PI / 2]) s.add(p.ssDull, rbox(s, 0.2, 6e-3, 0.014, 2e-3), [w / 2, 0.1045, pz], [0, a + Math.PI / 4, 0]);
  for (let i = 0; i < 4; i++) {
    const a = i / 4 * Math.PI * 2;
    s.add(p.rubber, cyl(s, 6e-3, 4e-3, "y", 10), [w / 2 + Math.cos(a) * 0.095, 0.1095, pz + Math.sin(a) * 0.095]);
  }
  {
    const [x0, x1, z0, z1] = [w / 2 - pw / 2, w / 2 + pw / 2, pz - pw / 2, pz + pw / 2];
    const f2 = s.fine(2);
    const path = filletPath([[x0, z1], [x1, z1], [x1, z0], [x0, z0]], 7e-3, f2 ? 5 : 2, true);
    const rr = 25e-4;
    s.add(p.ss, pathSweep(sheetOutline([[rr + 6e-4, 0], ...arc(rr + 6e-4, -rr, rr, Math.PI / 2, Math.PI, f2 ? 5 : 2).slice(1), [6e-4, -0.011]], 12e-4), path, h - 6e-4, true));
    const top = plate(s, planShape(offsetPath(path, rr + 6e-4, true)), 12e-4);
    top.rotateX(-Math.PI / 2);
    s.add(p.ss, top, [0, h - 12e-4, 0]);
  }
  return readoutHooks(canvas2, tex2);
};
function readoutHooks(canvas2, tex2) {
  return () => {
    let unit = "kg";
    let shown = "0.00 kg";
    let value = 0;
    const draw = () => {
      const key = `${Math.max(0, Math.min(99.99, value)).toFixed(2)} ${unit}`;
      if (key === shown) return;
      shown = key;
      drawReadout(canvas2, value, unit);
      tex2.needsUpdate = true;
    };
    return {
      set: (name, v) => {
        if (name === "weight") value = v;
        else if (name === "unit") unit = v ? "lb" : "kg";
        else return;
        draw();
      }
    };
  };
}
var GRATER_TAPER = 0.71;
var graterCache = /* @__PURE__ */ new Map();
function graterFace(kind) {
  const hit = graterCache.get(kind);
  if (hit) return hit;
  const W = 256;
  const H = 512;
  const mk = () => {
    const c = document.createElement("canvas");
    c.width = W;
    c.height = H;
    return [c, c.getContext("2d")];
  };
  const [ca, xa] = mk();
  const [cb, xb] = mk();
  xa.fillStyle = "#fff";
  xa.fillRect(0, 0, W, H);
  xb.fillStyle = "#808080";
  xb.fillRect(0, 0, W, H);
  const hole = (cx, cy, rx, ry) => {
    xa.fillStyle = "#000";
    xa.beginPath();
    xa.ellipse(cx, cy, rx, ry, 0, 0, Math.PI * 2);
    xa.fill();
    const g = xb.createRadialGradient(cx, cy + ry * 0.6, ry * 0.4, cx, cy + ry * 0.6, ry * 1.6);
    g.addColorStop(0, "rgba(200,200,200,0.9)");
    g.addColorStop(1, "rgba(128,128,128,0)");
    xb.fillStyle = g;
    xb.beginPath();
    xb.ellipse(cx, cy + ry * 0.6, rx * 1.4, ry * 1.4, 0, 0, Math.PI);
    xb.fill();
  };
  if (kind === "slicer") {
    const margin = 18;
    const half = (cy) => (GRATER_TAPER + (1 - GRATER_TAPER) * (cy / H)) * W / 2 - margin;
    for (const cy of [H * 0.38, H * 0.62]) {
      const hw = half(cy);
      xa.fillStyle = "#000";
      xa.fillRect(W / 2 - hw + 20, cy - 10, 2 * hw - 40, 20);
      xb.fillStyle = "#f0f0f0";
      xb.fillRect(W / 2 - hw + 16, cy + 10, 2 * hw - 32, 8);
    }
  } else
    for (const [cx, cy, rx, ry] of graterHoles(kind)) {
      hole(cx, cy, rx, ry);
      if (kind === "fine") {
        xb.fillStyle = "#f2f2f2";
        xb.fillRect(cx - 4, cy + 3, 8, 3);
      }
    }
  const ta = new THREE9.CanvasTexture(ca);
  const tb = new THREE9.CanvasTexture(cb);
  for (const t of [ta, tb]) t.anisotropy = 8;
  const m = new THREE9.MeshStandardMaterial({ color: 13883356, metalness: 1, roughness: 0.3, alphaMap: ta, alphaTest: 0.5, bumpMap: tb, bumpScale: 2.2, side: THREE9.DoubleSide });
  m.alphaToCoverage = true;
  m.userData.uv = "own";
  graterCache.set(kind, m);
  return m;
}
function graterHoles(kind) {
  const [W, H, margin] = [256, 512, 18];
  const half = (cy) => (GRATER_TAPER + (1 - GRATER_TAPER) * (cy / H)) * W / 2 - margin;
  const [cols, rows, rx, ry] = kind === "coarse" ? [5, 11, 13, 9] : kind === "medium" ? [8, 18, 7, 5] : [16, 36, 2.6, 2.6];
  const out = [];
  for (let j = 0; j < rows; j++)
    for (let i = 0; i < cols - j % 2; i++) {
      const cx = margin + (i + 0.5 + j % 2 * 0.5) * (W - 2 * margin) / cols;
      const cy = margin + (j + 0.5) * (H - 2 * margin) / rows;
      if (Math.abs(cx - W / 2) + rx * 1.2 > half(cy)) continue;
      out.push([cx, cy, rx, ry]);
    }
  return out;
}
function graterTeeth(kind, a, b, c, d, n) {
  const v3 = (q) => new THREE9.Vector3(q[0], q[1], q[2]);
  const [A, B, Cc, D] = [v3(a), v3(b), v3(c), v3(d)];
  const across = B.clone().sub(A);
  const up = Cc.clone().add(D).multiplyScalar(0.5).sub(A.clone().add(B).multiplyScalar(0.5));
  const ex = across.clone().normalize();
  const ey = up.clone().normalize();
  const nn = ex.clone().cross(ey).normalize();
  const hgt = kind === "coarse" ? 34e-4 : 16e-4;
  const pos = [];
  const idx = [];
  for (const [cx, cy, rx, ry] of graterHoles(kind)) {
    const ctr = A.clone().addScaledVector(across, cx / 256).addScaledVector(up, 1 - cy / 512);
    const [Rx, Ry] = [rx / 256 * across.length(), ry / 512 * up.length()];
    const base = pos.length / 3;
    for (let k = 0; k <= n; k++) {
      const th = Math.PI + Math.PI * k / n;
      const f = -Math.sin(th);
      const p0 = ctr.clone().addScaledVector(ex, Rx * Math.cos(th)).addScaledVector(ey, Ry * Math.sin(th));
      const p1 = p0.clone().addScaledVector(nn, hgt * (0.15 + 0.85 * f)).addScaledVector(ey, hgt * 0.55 * f).addScaledVector(ex, -Rx * 0.08 * Math.cos(th));
      pos.push(p0.x, p0.y, p0.z, p1.x, p1.y, p1.z);
      if (k < n) {
        const q = base + 2 * k;
        idx.push(q, q + 2, q + 1, q + 1, q + 2, q + 3);
      }
    }
  }
  const g = new THREE9.BufferGeometry();
  g.setAttribute("position", new THREE9.Float32BufferAttribute(pos, 3));
  g.setAttribute("uv", new THREE9.Float32BufferAttribute(new Array(pos.length / 3 * 2).fill(0.02), 2));
  g.setIndex(idx);
  g.computeVertexNormals();
  return g;
}
function quad(a, b, c, d) {
  const g = new THREE9.BufferGeometry();
  g.setAttribute("position", new THREE9.Float32BufferAttribute([...a, ...b, ...c, ...d], 3));
  const dist = (p, q) => Math.hypot(p[0] - q[0], p[1] - q[1], p[2] - q[2]);
  const k = dist(c, d) / dist(a, b);
  g.setAttribute("uv", new THREE9.Float32BufferAttribute([0, 0, 1, 0, (1 + k) / 2, 1, (1 - k) / 2, 1], 2));
  g.setIndex([0, 1, 2, 0, 2, 3]);
  g.computeVertexNormals();
  return g;
}
var boxGrater = (s, e) => {
  const p = palette();
  const { w, d } = e;
  const [bw, bd, tw, td] = [w - 6e-3, d - 6e-3, 0.078, 0.062];
  const [y0, y1] = [6e-3, 0.19];
  const cx = w / 2;
  const cz = -d / 2;
  const B = (sx, sz) => [cx + sx * bw / 2, y0, cz + sz * bd / 2];
  const T2 = (sx, sz) => [cx + sx * tw / 2, y1, cz + sz * td / 2];
  const faces = [
    ["coarse", B(-1, 1), B(1, 1), T2(1, 1), T2(-1, 1)],
    ["medium", B(1, 1), B(1, -1), T2(1, -1), T2(1, 1)],
    ["fine", B(1, -1), B(-1, -1), T2(-1, -1), T2(1, -1)],
    ["slicer", B(-1, -1), B(-1, 1), T2(-1, 1), T2(-1, -1)]
  ];
  for (const [k, a, b, c, dd] of faces) {
    s.add(s.fine(1) ? graterFace(k) : p.ss, quad(a, b, c, dd));
    if (s.fine(2) && (k === "coarse" || k === "medium")) s.add(graterFace(k), graterTeeth(k, a, b, c, dd, k === "coarse" ? 10 : 6));
  }
  const hh = e.h - 6e-3;
  if (s.detail === 0) {
    blk(s, p.ss, [cx - tw / 2, y1 - 1e-3, cz - td / 2], [cx + tw / 2, y1 + 1e-3, cz + td / 2], 0);
    s.add(p.ssBright, new THREE9.TubeGeometry(new THREE9.CatmullRomCurve3([new THREE9.Vector3(cx - 0.03, y1, cz), new THREE9.Vector3(cx - 0.028, hh - 0.012, cz), new THREE9.Vector3(cx + 0.028, hh - 0.012, cz), new THREE9.Vector3(cx + 0.03, y1, cz)]), 6, 4e-3, 4, false));
    return;
  }
  for (const [sx, sz] of [
    [-1, 1],
    [1, 1],
    [1, -1],
    [-1, -1]
  ])
    s.add(p.ss, pipe3(s, [B(sx, sz), T2(sx, sz)], 22e-4, 4e-3, 6));
  const ring = (y, ww, dd, r, m) => {
    for (const sz of [-1, 1]) s.add(m, cyl(s, r, ww, "x", 10), [cx, y, cz + sz * dd / 2]);
    for (const sx of [-1, 1]) s.add(m, cyl(s, r, dd, "z", 10), [cx + sx * ww / 2, y, cz]);
  };
  ring(y0, bw, bd, 32e-4, p.ss);
  ring(25e-4, bw - 2e-3, bd - 2e-3, 26e-4, p.rubber);
  ring(y1, tw, td, 28e-4, p.ss);
  blk(s, p.ss, [cx - tw / 2, y1 - 8e-4, cz - td / 2], [cx + tw / 2, y1 + 8e-4, cz + td / 2], 4e-4);
  s.add(p.ssBright, pipe3(s, [[cx - 0.03, y1, cz], [cx - 0.03, hh - 0.012, cz], [cx + 0.03, hh - 0.012, cz], [cx + 0.03, y1, cz]], 35e-4, 0.012, 8));
  s.add(p.plastic, lathe(s, [[0, -0.022], [6e-3, -0.022], [72e-4, -0.016], [72e-4, 0.016], [6e-3, 0.022], [0, 0.022]], 16).rotateZ(Math.PI / 2), [cx, hh - 0.012, cz]);
  for (const sx of [-1, 1]) s.add(p.ssBright, ball(s, 35e-4, 8, Math.PI / 2), [cx + sx * 0.03, y1 + 8e-4, cz]);
};
var boardMat = null;
function scoredHDPE() {
  if (boardMat) return boardMat;
  const S = 512;
  const mk = (bg) => {
    const c = document.createElement("canvas");
    c.width = c.height = S;
    const x = c.getContext("2d");
    x.fillStyle = bg;
    x.fillRect(0, 0, S, S);
    return [c, x];
  };
  const [cb, xb] = mk("#808080");
  const [cc, xc] = mk("#ffffff");
  const [cr, xr] = mk("#c8c8c8");
  let seed = 90127;
  const rnd = () => (seed = seed * 1664525 + 1013904223 >>> 0) / 4294967296;
  for (let i = 0; i < 1100; i++) {
    const a = (rnd() < 0.6 ? 0 : Math.PI / 2) + (rnd() - 0.5) * 0.7;
    const len = 10 + rnd() * 90;
    const px = rnd() * S;
    const py = rnd() * S;
    const k = 0.25 + rnd() * 0.5;
    const lw = 0.7 + rnd() * 0.9;
    for (const [x, col] of [
      [xb, `rgba(20,20,20,${k.toFixed(2)})`],
      [xc, `rgba(170,168,160,${(k * 0.55).toFixed(2)})`],
      [xr, `rgba(255,255,255,${k.toFixed(2)})`]
    ]) {
      x.strokeStyle = col;
      x.lineWidth = lw;
      x.beginPath();
      x.moveTo(px, py);
      x.lineTo(px + Math.cos(a) * len, py + Math.sin(a) * len);
      x.stroke();
    }
  }
  const tex2 = (c, srgb) => {
    const t = new THREE9.CanvasTexture(c);
    t.wrapS = t.wrapT = THREE9.RepeatWrapping;
    t.anisotropy = 8;
    if (srgb) t.colorSpace = THREE9.SRGBColorSpace;
    return t;
  };
  boardMat = new THREE9.MeshStandardMaterial({ color: 15855851, map: tex2(cc, true), roughness: 0.72, roughnessMap: tex2(cr, false), metalness: 0, bumpMap: tex2(cb, false), bumpScale: 2.5 });
  boardMat.userData.uv = "box";
  boardMat.userData.uvScale = 1 / 0.3;
  return boardMat;
}
var cuttingBoard = (s, e) => {
  const m = s.fine(1) ? scoredHDPE() : palette().hdpe;
  const { w, d, h } = e;
  const g0 = 3e-3;
  const flat = (shape, t, bev, y) => {
    const g = plate(s, shape, t, s.fine(1) ? bev : 0, 10);
    g.rotateX(-Math.PI / 2);
    s.add(m, g, [w / 2, y, -d / 2]);
  };
  if (!s.fine(1)) {
    flat(roundRect(w - 3e-3, d - 3e-3, 0.012), h, 15e-4, 0);
    return;
  }
  const rim = roundRect(w - 3e-3, d - 3e-3, 0.012);
  rim.holes.push(rectPath(new THREE9.Path(), w - 0.057, d - 0.057, 0.028, 0, 0, true));
  flat(rim, h, 15e-4, 0);
  flat(roundRect(w - 0.075, d - 0.075, 0.02), h, 12e-4, 0);
  const floor = plate(s, roundRect(w - 0.059, d - 0.059, 0.027), h - g0 - 2e-3);
  floor.rotateX(-Math.PI / 2);
  s.add(m, floor, [w / 2, 2e-3, -d / 2]);
};
register({
  "NSF-PROCESSOR-SBLADE": foodProcessor,
  "NSF-SLICER-ROTARY": rotarySlicer,
  "NSF-PORTION-SCALE-DIGI": portionScale,
  "NSF-GRATER-BOX": boxGrater,
  "NSF-CUTTING-BOARD-HDPE-24X18": cuttingBoard,
  "NSF-CARRIER-INSULATED": insulatedCarrier,
  "NSF-INSULATED-TRANSIT-CARRIER": insulatedCarrier,
  "NSF-DISHWASHER-DOOR": doorDishwasher,
  "NSF-DISHWASHER-CONVEYOR": conveyorDishwasher,
  "NSF-HANDWASH-SINK-WALL-17IN": handSink,
  "NSF-SINK-3COMP": threeCompartment,
  "NSF-3COMP-SINK-72IN": threeCompartment,
  "NSF-VEG-PREP-SINK-48IN": vegPrepSink,
  "NSF-PREPTABLE-48": workTable({ legs: 4, edge: "bull", splash: 0, shelf: "galv" }),
  "NSF-PREPTABLE-72": workTable({ legs: 4, edge: "bull", splash: 0.102, shelf: "ss" }),
  "NSF-PREPTABLE-96": workTable({ legs: 6, edge: "marine", splash: 0, shelf: "galv" })
});
export {
  buildFixture
};
