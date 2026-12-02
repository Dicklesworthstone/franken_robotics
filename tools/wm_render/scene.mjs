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
