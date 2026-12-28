#!/usr/bin/env node
/**
 * Deterministic zero-network 3D WebGL 2 driving scene builder for wm.render-set (UWM-12).
 * Renders offline synthetic frames strictly from (pose: x_m, y_m, yaw_rad, actors, factors, camera),
 * never from clip_id, frame_index, or timestamp_ms, preserving exact static pose identity.
 */
// preview.mjs embeds this entire module as a data URL. The Three.js scene
// must link without resolving any Node modules or touching CLI globals.
const inNode = typeof process !== 'undefined' && Boolean(process.versions?.node);
const nodeCrypto = inNode ? await import('node:crypto') : null;

export const SCENE_SHADER_VS = `#version 300 es
precision highp float;
in vec3 a_pos;
in vec3 a_norm;
in vec3 a_color;
uniform mat4 u_viewProj;
uniform mat4 u_model;
out vec3 v_worldPos;
out vec3 v_norm;
out vec3 v_color;
void main() {
  vec4 wp = u_model * vec4(a_pos, 1.0);
  v_worldPos = wp.xyz;
  v_norm = mat3(u_model) * a_norm;
  v_color = a_color;
  gl_Position = u_viewProj * wp;
}`;

export const SCENE_SHADER_FS = `#version 300 es
precision highp float;
in vec3 v_worldPos;
in vec3 v_norm;
in vec3 v_color;
uniform vec3 u_camPos;
uniform vec3 u_sunDir;
uniform vec3 u_fogColor;
uniform float u_fogDensity;
uniform float u_sunGain;
uniform float u_wetGain;
uniform float u_isGround;
out vec4 outColor;

void main() {
  vec3 N = normalize(v_norm);
  float ndotl = max(dot(N, normalize(u_sunDir)), 0.0);
  vec3 base = v_color;

  if (u_isGround > 0.5) {
    // Procedural lane stripes & curbs in fixed world frame (x forward, y left in world XZ plane; here +X right, -Z forward in GL camera or mapped directly).
    float worldX = v_worldPos.x;
    float worldY = v_worldPos.z;
    float absY = abs(worldY);
    if (absY > 3.7) {
      // Shoulder / curb contrast
      base = vec3(0.18, 0.25, 0.16);
    } else if (abs(absY - 3.5) < 0.14) {
      // Continuous edge line
      base = vec3(0.88, 0.88, 0.85);
    } else if (absY < 0.11 && mod(floor(worldX * 0.25), 2.0) < 0.5) {
      // Dashed centerline every 4 m
      base = vec3(0.95, 0.82, 0.25);
    } else if (u_wetGain > 0.05) {
      // Wet asphalt specular sheen
      vec3 V = normalize(u_camPos - v_worldPos);
      vec3 H = normalize(V + normalize(u_sunDir));
      float spec = pow(max(dot(N, H), 0.0), 18.0) * u_wetGain;
      base = mix(base, vec3(0.45, 0.52, 0.62), clamp(spec, 0.0, 0.55));
    }
  }

  vec3 lit = base * (0.32 + 0.68 * ndotl * u_sunGain);
  float dist = length(u_camPos - v_worldPos);
  float fogT = clamp(1.0 - exp(-u_fogDensity * dist), 0.0, 0.92);
  vec3 col = mix(lit, u_fogColor, fogT);
  outColor = vec4(clamp(col, 0.0, 1.0), 1.0);
}`;

export function shaderHash() {
  if (!nodeCrypto) throw new Error('The WebGL2 scene generator requires Node.js');
  const h = nodeCrypto.createHash('sha256');
  h.update('frob.wm.renderset.webgl2/1\n');
  h.update(SCENE_SHADER_VS);
  h.update('\n---\n');
  h.update(SCENE_SHADER_FS);
  return `sha256:${h.digest('hex')}`;
}

export function buildSceneHtml(plan) {
  if (!plan || typeof plan !== 'object' || Array.isArray(plan))
    throw new TypeError('scene plan must be an object');
  if (plan.camera !== undefined && (!plan.camera || typeof plan.camera !== 'object' || Array.isArray(plan.camera)))
    throw new TypeError('plan.camera must be an object');
  const cam = plan.camera ?? {};
  const width = cam.width === undefined ? 256 : cam.width;
  const height = cam.height === undefined ? 144 : cam.height;
  const fovDeg = cam.fov_deg === undefined ? 70.0 : cam.fov_deg;
  const mount = cam.mount_pose_m === undefined ? [1.2, 0.0, 1.35] : cam.mount_pose_m;
  if (!Number.isSafeInteger(width) || width <= 0 || !Number.isSafeInteger(height) || height <= 0)
    throw new RangeError('camera width and height must be positive safe integers');
  if (typeof fovDeg !== 'number' || !Number.isFinite(fovDeg) || fovDeg <= 0 || fovDeg >= 180)
    throw new RangeError('camera fov_deg must be finite in (0, 180)');
  if (!Array.isArray(mount) || mount.length !== 3 ||
      !mount.every(v => typeof v === 'number' && Number.isFinite(v) && Number.isFinite(Math.fround(v))))
    throw new TypeError('camera mount_pose_m must be three finite WebGL numbers');
  const shHash = shaderHash();

  return `<!doctype html>
<html lang="en">
<head><meta charset="utf-8"><title>frob-wm-renderset-scene</title></head>
<body style="margin:0;padding:0;background:#000">
<canvas id="c" width="${width}" height="${height}"></canvas>
<script>
(() => {
  const VS_SRC = ${JSON.stringify(SCENE_SHADER_VS)};
  const FS_SRC = ${JSON.stringify(SCENE_SHADER_FS)};
  const CAM_FOV_DEG = ${fovDeg};
  const CAM_MOUNT = ${JSON.stringify(mount)};
  const SHADER_HASH = ${JSON.stringify(shHash)};
  const canvas = document.getElementById('c');
  const gl = canvas.getContext('webgl2', { preserveDrawingBuffer: true, antialias: false });
  if (!gl) {
    window.__frobWmScene = { ready: false, error: 'no-webgl2' };
    return;
  }

  function compile(type, src) {
    const sh = gl.createShader(type);
    gl.shaderSource(sh, src);
    gl.compileShader(sh);
    if (!gl.getShaderParameter(sh, gl.COMPILE_STATUS)) throw new Error(gl.getShaderInfoLog(sh));
    return sh;
  }
  const prog = gl.createProgram();
  gl.attachShader(prog, compile(gl.VERTEX_SHADER, VS_SRC));
  gl.attachShader(prog, compile(gl.FRAGMENT_SHADER, FS_SRC));
  gl.linkProgram(prog);
  if (!gl.getProgramParameter(prog, gl.LINK_STATUS)) throw new Error(gl.getProgramInfoLog(prog));
  gl.useProgram(prog);

  // Build unit ground patch (x in [-40, 200], z in [-24, 24], y=0) & unit cube centered at (0, 0.5, 0).
  function makeMesh(verts) {
    const vao = gl.createVertexArray();
    gl.bindVertexArray(vao);
    const buf = gl.createBuffer();
    gl.bindBuffer(gl.ARRAY_BUFFER, buf);
    gl.bufferData(gl.ARRAY_BUFFER, new Float32Array(verts), gl.STATIC_DRAW);
    const stride = 9 * 4;
    const locPos = gl.getAttribLocation(prog, 'a_pos');
    const locNorm = gl.getAttribLocation(prog, 'a_norm');
    const locCol = gl.getAttribLocation(prog, 'a_color');
    gl.enableVertexAttribArray(locPos);
    gl.vertexAttribPointer(locPos, 3, gl.FLOAT, false, stride, 0);
    gl.enableVertexAttribArray(locNorm);
    gl.vertexAttribPointer(locNorm, 3, gl.FLOAT, false, stride, 3 * 4);
    gl.enableVertexAttribArray(locCol);
    gl.vertexAttribPointer(locCol, 3, gl.FLOAT, false, stride, 6 * 4);
    return { vao, count: verts.length / 9 };
  }

  function pushQuad(arr, a, b, c, d, n, col) {
    for (const p of [a, b, c, a, c, d]) {
      arr.push(p[0], p[1], p[2], n[0], n[1], n[2], col[0], col[1], col[2]);
    }
  }

  // Ground quad spanning forward +X [-40, 260], lateral Z [-30, 30] in GL coordinates (Y up).
  const gVerts = [];
  pushQuad(gVerts, [-40, 0, -30], [260, 0, -30], [260, 0, 30], [-40, 0, 30], [0, 1, 0], [0.16, 0.17, 0.19]);
  const groundMesh = makeMesh(gVerts);

  // Unit cube [x in -0.5..0.5, y in 0..1, z in -0.5..0.5]
  function buildCubeMesh(col) {
    const v = [];
    pushQuad(v, [-0.5,0,0.5], [0.5,0,0.5], [0.5,1,0.5], [-0.5,1,0.5], [0,0,1], col);
    pushQuad(v, [0.5,0,-0.5], [-0.5,0,-0.5], [-0.5,1,-0.5], [0.5,1,-0.5], [0,0,-1], col);
    pushQuad(v, [-0.5,0,-0.5], [-0.5,0,0.5], [-0.5,1,0.5], [-0.5,1,-0.5], [-1,0,0], col);
    pushQuad(v, [0.5,0,0.5], [0.5,0,-0.5], [0.5,1,-0.5], [0.5,1,0.5], [1,0,0], col);
    pushQuad(v, [-0.5,1,0.5], [0.5,1,0.5], [0.5,1,-0.5], [-0.5,1,-0.5], [0,1,0], col);
    return makeMesh(v);
  }
  const actorMeshBlue = buildCubeMesh([0.18, 0.42, 0.86]);
  const actorMeshRed = buildCubeMesh([0.85, 0.20, 0.18]);
  const actorMeshAmber = buildCubeMesh([0.92, 0.65, 0.16]);

  function mat4Mul(a, b) {
    const o = new Float32Array(16);
    for (let c = 0; c < 4; c++) {
      for (let r = 0; r < 4; r++) {
        o[c * 4 + r] = a[0 * 4 + r] * b[c * 4 + 0] + a[1 * 4 + r] * b[c * 4 + 1] + a[2 * 4 + r] * b[c * 4 + 2] + a[3 * 4 + r] * b[c * 4 + 3];
      }
    }
    return o;
  }

  function mat4Perspective(fovRad, aspect, near, far) {
    const f = 1.0 / Math.tan(fovRad * 0.5);
    const nf = 1.0 / (near - far);
    const m = new Float32Array(16);
    m[0] = f / aspect; m[5] = f; m[10] = (far + near) * nf; m[11] = -1;
    m[14] = 2 * far * near * nf;
    return m;
  }

  function mat4LookAt(eye, target, up) {
    let zx = eye[0] - target[0], zy = eye[1] - target[1], zz = eye[2] - target[2];
    const zLen = Math.hypot(zx, zy, zz) || 1;
    zx /= zLen; zy /= zLen; zz /= zLen;
    let xx = up[1] * zz - up[2] * zy, xy = up[2] * zx - up[0] * zz, xz = up[0] * zy - up[1] * zx;
    const xLen = Math.hypot(xx, xy, xz) || 1;
    xx /= xLen; xy /= xLen; xz /= xLen;
    const yx = zy * xz - zz * xy, yy = zz * xx - zx * xz, yz = zx * xy - zy * xx;
    const m = new Float32Array(16);
    m[0] = xx; m[1] = yx; m[2] = zx;
    m[4] = xy; m[5] = yy; m[6] = zy;
    m[8] = xz; m[9] = yz; m[10] = zz;
    m[12] = -(xx * eye[0] + xy * eye[1] + xz * eye[2]);
    m[13] = -(yx * eye[0] + yy * eye[1] + yz * eye[2]);
    m[14] = -(zx * eye[0] + zy * eye[1] + zz * eye[2]);
    m[15] = 1;
    return m;
  }

  function mat4TRS(tx, ty, tz, sx, sy, sz) {
    const m = new Float32Array(16);
    m[0] = sx; m[5] = sy; m[10] = sz; m[15] = 1;
    m[12] = tx; m[13] = ty; m[14] = tz;
    return m;
  }

  const uViewProj = gl.getUniformLocation(prog, 'u_viewProj');
  const uModel = gl.getUniformLocation(prog, 'u_model');
  const uCamPos = gl.getUniformLocation(prog, 'u_camPos');
  const uSunDir = gl.getUniformLocation(prog, 'u_sunDir');
  const uFogColor = gl.getUniformLocation(prog, 'u_fogColor');
  const uFogDensity = gl.getUniformLocation(prog, 'u_fogDensity');
  const uSunGain = gl.getUniformLocation(prog, 'u_sunGain');
  const uWetGain = gl.getUniformLocation(prog, 'u_wetGain');
  const uIsGround = gl.getUniformLocation(prog, 'u_isGround');

  gl.enable(gl.DEPTH_TEST);

  function renderState(pose, factors) {
    const f = factors || {};
    const sunElev = Number(f.sun_elevation ?? 35.0);
    const fogDensity = Number(f.fog_density ?? 0.005);
    const wetGain = f.surface_look === 'wet' ? 1.0 : 0.0;
    const sunRad = (sunElev * Math.PI) / 180.0;
    const sunGain = Math.max(0.25, Math.min(1.25, Math.sin(sunRad) * 1.45));
    const sky = [0.22 + 0.45 * sunGain, 0.34 + 0.36 * sunGain, 0.52 + 0.30 * sunGain];
    const fogCol = [sky[0] * 0.92, sky[1] * 0.94, sky[2] * 0.96];

    gl.viewport(0, 0, canvas.width, canvas.height);
    gl.clearColor(fogCol[0], fogCol[1], fogCol[2], 1.0);
    gl.clear(gl.COLOR_BUFFER_BIT | gl.DEPTH_BUFFER_BIT);

    // Map world (x_m forward, y_m left, z_m up) -> GL (X=x_m, Y=z_m, Z=-y_m).
    const cy = Math.cos(pose.yaw_rad || 0);
    const sy = Math.sin(pose.yaw_rad || 0);
    const eyeX = (pose.x_m || 0) + CAM_MOUNT[0] * cy - CAM_MOUNT[1] * sy;
    const eyeY = CAM_MOUNT[2];
    const eyeZ = -((pose.y_m || 0) + CAM_MOUNT[0] * sy + CAM_MOUNT[1] * cy);
    const target = [eyeX + 20.0 * cy, eyeY - 0.8, eyeZ - 20.0 * sy];
    const proj = mat4Perspective((CAM_FOV_DEG * Math.PI) / 180.0, canvas.width / canvas.height, 0.2, 400.0);
    const view = mat4LookAt([eyeX, eyeY, eyeZ], target, [0, 1, 0]);
    const vp = mat4Mul(proj, view);

    gl.uniformMatrix4fv(uViewProj, false, vp);
    gl.uniform3f(uCamPos, eyeX, eyeY, eyeZ);
    gl.uniform3f(uSunDir, 0.4, Math.max(0.15, Math.sin(sunRad)), -0.35);
    gl.uniform3f(uFogColor, fogCol[0], fogCol[1], fogCol[2]);
    gl.uniform1f(uFogDensity, fogDensity);
    gl.uniform1f(uSunGain, sunGain);
    gl.uniform1f(uWetGain, wetGain);

    // 1. Ground road plane snapped around camera X on 4 m dash period so infinite cruise stays aligned and pose-only!
    const roadSnapX = Math.floor(eyeX / 8.0) * 8.0;
    gl.uniform1f(uIsGround, 1.0);
    gl.uniformMatrix4fv(uModel, false, mat4TRS(roadSnapX, 0, 0, 1, 1, 1));
    gl.bindVertexArray(groundMesh.vao);
    gl.drawArrays(gl.TRIANGLES, 0, groundMesh.count);

    // 2. Road actors
    gl.uniform1f(uIsGround, 0.0);
    const actors = Array.isArray(pose.actors) ? pose.actors : [];
    for (const act of actors) {
      const r = Math.max(0.35, Number(act.radius_m || 0.8));
      const h = act.kind === 'pedestrian' ? 1.75 : 1.55;
      const len = act.kind === 'pedestrian' ? r * 1.1 : r * 2.2;
      const wid = act.kind === 'pedestrian' ? r * 1.1 : r * 1.4;
      const mesh = f.actor_skin === 'sedan_red'
        ? actorMeshRed
        : (act.kind === 'pedestrian' ? actorMeshAmber : actorMeshBlue);
      gl.uniformMatrix4fv(uModel, false, mat4TRS(act.x_m || 0, 0, -(act.y_m || 0), len, h, wid));
      gl.bindVertexArray(mesh.vao);
      gl.drawArrays(gl.TRIANGLES, 0, mesh.count);
    }

    gl.finish();
    return { width: canvas.width, height: canvas.height, shaderHash: SHADER_HASH };
  }

  window.__frobWmScene = {
    ready: true,
    width: canvas.width,
    height: canvas.height,
    shaderHash: SHADER_HASH,
    renderState,
  };
})();
</script>
</body>
</html>
`;
}

// ---------------------------------------------------------------------------------------------
// The offline preview scene for clip pairs (used by preview.mjs).
// ---------------------------------------------------------------------------------------------
// Draw one planned synthetic clip (UWM-12). SI poses use x forward, y left, z up.
// The shared scene takes its renderer from the caller so both routes see identical geometry.
export function mountScene(THREE, renderer, clip) {
  if (THREE.REVISION !== "186") throw new Error("The render-set scene requires Three.js r186");
  const { camera, appearance, frames } = clip;
  if (!camera || !appearance || !Array.isArray(frames) || !frames.length)
    throw new Error("Expected camera, appearance and a nonempty frames array");
  const { width, height, height_m, fov_y_deg } = camera;
  if (![width, height].every(n => Number.isInteger(n) && n >= 1 && n <= 4096) ||
      !Number.isFinite(height_m) || height_m <= 0 || !(fov_y_deg > 0 && fov_y_deg < 180) ||
      !Number.isFinite(fov_y_deg)) throw new Error("Invalid camera dimensions, height or vertical field of view");
  const { sun_elevation_deg, fog_density, surface_look, actor_skin } = appearance;
  if (!Number.isFinite(sun_elevation_deg) || sun_elevation_deg < 0 || sun_elevation_deg > 90 ||
      !Number.isFinite(fog_density) || fog_density < 0 || !["wet", "dry"].includes(surface_look) ||
      !/^#[0-9a-f]{6}$/i.test(actor_skin)) throw new Error("Invalid scene appearance");

  const actors = new Map();
  function validPose(p) { return p && [p.x_m, p.y_m, p.yaw_rad].every(Number.isFinite); }
  let lastTime = -1;
  for (const [k, frame] of frames.entries()) {
    if (frame.frame_index !== k || !Number.isSafeInteger(frame.timestamp_ms) ||
        frame.timestamp_ms <= lastTime || !validPose(frame.pose) || !Array.isArray(frame.actors))
      throw new Error("Invalid pose, timestamp or alignment at frame " + k);
    lastTime = frame.timestamp_ms;
    const seen = new Set();
    for (const actor of frame.actors) {
      if (typeof actor.id !== "string" || !actor.id || seen.has(actor.id) ||
          !["car", "pedestrian"].includes(actor.kind) || !validPose(actor.pose) ||
          (actors.has(actor.id) && actors.get(actor.id).kind !== actor.kind))
        throw new Error("Invalid or conflicting actor at frame " + k);
      seen.add(actor.id);
      actors.set(actor.id, { kind: actor.kind });
    }
  }

  renderer.setPixelRatio(1);
  renderer.setSize(width, height, false);
  const scene = new THREE.Scene();
  scene.background = new THREE.Color(0xabc7de);
  scene.fog = new THREE.FogExp2(scene.background, fog_density);
  const eye = new THREE.PerspectiveCamera(fov_y_deg, width / height, 0.05, 500);
  const sky = new THREE.HemisphereLight(0xf0f7ff, 0x55503d, 1.4);
  const sun = new THREE.DirectionalLight(0xfff0d3, 2);
  const elevation = sun_elevation_deg * Math.PI / 180;
  sun.position.set(Math.cos(elevation), Math.sin(elevation), 0.3 * Math.cos(elevation));
  scene.add(sky, sun);

  // One ten-metre road tile. Its longitudinal phase is fixed in world coordinates.
  const texWidth = 128, texHeight = 64;
  const texels = new Uint8Array(texWidth * texHeight * 4);
  for (let y = 0; y < texHeight; y++) {
    for (let x = 0; x < texWidth; x++) {
      const stripe = x === 2 || x === 125 || (y < 22 && (x === 42 || x === 85));
      const shade = stripe ? 224 : 68;
      const i = (y * texWidth + x) * 4;
      texels.set([shade, shade, shade, 255], i);
    }
  }
  const texture = new THREE.DataTexture(texels, texWidth, texHeight);
  texture.wrapT = THREE.RepeatWrapping;
  texture.repeat.set(1, 120);
  texture.colorSpace = THREE.SRGBColorSpace;
  texture.magFilter = THREE.LinearFilter;
  texture.minFilter = THREE.LinearMipmapLinearFilter;
  texture.generateMipmaps = true;
  texture.needsUpdate = true;
  const wet = surface_look === "wet";
  const road = new THREE.Mesh(new THREE.PlaneGeometry(12, 1200),
    new THREE.MeshPhysicalMaterial({ map: texture, roughness: wet ? 0.12 : 0.95, clearcoat: wet ? 1 : 0 }));
  road.rotation.x = -Math.PI / 2;
  const ground = new THREE.Mesh(new THREE.PlaneGeometry(1600, 1600),
    new THREE.MeshStandardMaterial({ color: 0x657555, roughness: 1 }));
  ground.rotation.x = -Math.PI / 2;
  ground.position.y = -0.025;
  scene.add(road, ground);

  const skin = new THREE.MeshStandardMaterial({ color: actor_skin, roughness: 0.62 });
  const glass = new THREE.MeshStandardMaterial({ color: 0x456276, roughness: 0.28 });
  const bodyGeometry = new THREE.BoxGeometry(1.8, 0.8, 4.2);
  const cabinGeometry = new THREE.BoxGeometry(1.65, 0.65, 2.25);
  const pedestrianGeometry = new THREE.CapsuleGeometry(0.26, 1.15, 6, 12);
  for (const actor of actors.values()) {
    const group = new THREE.Group();
    if (actor.kind === "car") {
      const body = new THREE.Mesh(bodyGeometry, skin), cabin = new THREE.Mesh(cabinGeometry, glass);
      body.position.y = 0.58; cabin.position.set(0, 1.29, 0.1);
      group.add(body, cabin);
    } else {
      const body = new THREE.Mesh(pedestrianGeometry, skin);
      body.position.y = 1.15 / 2 + 0.26;
      group.add(body);
    }
    scene.add(group);
    actor.mesh = group;
  }
  function position(object, pose, z) {
    // Three cameras face -Z. A positive yaw turns x-forward toward y-left.
    object.position.set(-pose.y_m, z, -pose.x_m);
    object.rotation.y = pose.yaw_rad;
  }
  return {
    frameCount: frames.length,
    async render(k) {
      if (!Number.isInteger(k) || k < 0 || k >= frames.length) throw new RangeError("Frame index out of range");
      const frame = frames[k];
      position(eye, frame.pose, height_m);
      road.position.z = -10 * Math.floor(frame.pose.x_m / 10);
      ground.position.x = eye.position.x;
      ground.position.z = road.position.z;
      for (const actor of actors.values()) actor.mesh.visible = false;
      for (const actor of frame.actors) {
        const mesh = actors.get(actor.id).mesh;
        mesh.visible = true;
        position(mesh, actor.pose, 0);
      }
      await renderer.render(scene, eye);
    },
    dispose() {
      for (const asset of [texture, road.geometry, road.material, ground.geometry, ground.material,
          bodyGeometry, cabinGeometry, pedestrianGeometry, skin, glass]) asset.dispose();
    },
  };
}

if (inNode && process.argv[1] && import.meta.url === (await import('node:url')).pathToFileURL((await import('node:fs')).realpathSync(process.argv[1])).href) {
  const fs = await import('node:fs');
  const path = await import('node:path');
  const args = process.argv.slice(2);
  let planPath, outPath;
  const usage = () => {
    console.error('usage: scene.mjs --plan <plan.json> --out <scene.html>');
    process.exit(2);
  };
  if (args.length !== 4) usage();
  for (let i = 0; i < args.length; i += 2) {
    const flag = args[i], val = args[i + 1];
    if (!val || val.startsWith('--')) usage();
    if (flag === '--plan' && planPath === undefined) planPath = val;
    else if (flag === '--out' && outPath === undefined) outPath = val;
    else usage();
  }
  if (!planPath || !outPath) usage();
  const plan = JSON.parse(fs.readFileSync(planPath, 'utf8'));
  const html = buildSceneHtml(plan);
  fs.mkdirSync(path.dirname(outPath), { recursive: true });
  fs.writeFileSync(outPath, html, 'utf8');
  console.log(JSON.stringify({ schema: 'frob.wm.scene/1', shader_hash: shaderHash(), out: outPath }));
}
