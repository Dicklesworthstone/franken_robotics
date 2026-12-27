/** Exercise the actual browser staff reader on textured GLBs through walking and a working grip.
 * Pass a PNG path to save the two drawn cohorts in their final poses. */
import assert from "node:assert/strict";
import { createRequire } from "node:module";
import { resolve, sep } from "node:path";
import { parseArgs } from "node:util";
const { chromium } = createRequire(new URL("../../web/package.json", import.meta.url))("playwright-core");
const { values, positionals } = parseArgs({
  options: { renderer: { type: "string", default: "webgl2" } },
  allowPositionals: true,
});
assert(values.renderer === "webgpu" || values.renderer === "webgl2");
const web = resolve(import.meta.dir, "../../web");
const staged = await Bun.build({
  entrypoints: ["staff_rig", "kitchen_staff", "staff_hand_contacts", "spatial_contacts", "fixture_materials"].map((name) =>
    resolve(web, "src/kitchen", name + ".ts")
  ),
  target: "browser",
  format: "esm",
  external: ["three", "three/*"],
});
if (!staged.success) throw new AggregateError(staged.logs, "Cannot build the browser staff reader");
const modules = new Map(staged.outputs.map((o) => [o.path.replace(/^\./, ""), o]));
const html =
  `<link rel="icon" href="data:,"><style>*{margin:0}</style><script type="importmap">{"imports":{"three":"/kitchen/vendor/three/build/three.module.js","three/webgpu":"/kitchen/vendor/three/build/three.webgpu.js","three/tsl":"/kitchen/vendor/three/build/three.tsl.js","three/addons/":"/kitchen/vendor/three/examples/jsm/","three/examples/jsm/":"/kitchen/vendor/three/examples/jsm/"}}</script>`;
const root = resolve(web, "static");
const server = Bun.serve({
  hostname: "127.0.0.1",
  port: 0,
  async fetch(req) {
    const p = new URL(req.url).pathname;
    if (p === "/") return new Response(html, { headers: { "content-type": "text/html" } });
    if (modules.has(p)) {
      return new Response(modules.get(p), { headers: { "content-type": "text/javascript" } });
    }
    const path = resolve(root, "." + p), file = Bun.file(path);
    if (!path.startsWith(root + sep) || !await file.exists()) return new Response(null, { status: 404 });
    return new Response(file);
  },
});
let browser;
try {
  browser = await chromium.launch({
    channel: "chrome",
    headless: true,
    args: [
      ...(process.platform === "darwin" ? ["--use-gl=angle", "--use-angle=metal"] : []),
      "--enable-gpu",
      "--enable-unsafe-webgpu",
      "--ignore-gpu-blocklist",
    ],
  });
  const page = await browser.newPage({ viewport: { width: 1000, height: 740 } });
  const errors: string[] = [];
  page.on("pageerror", (e: Error) => errors.push(e.message));
  page.on("console", (m: { type(): string; text(): string }) => {
    if (m.type() === "error" || m.text().includes("keeping the procedural body")) errors.push(m.text());
  });
  await page.goto(server.url.href);
  const evidence = await page.evaluate(async (route: string) => {
    const { KitchenStaffView } = await import("/staff_rig.js");
    const { parseStaffManifest, KitchenStaffCrew } = await import("/kitchen_staff.js");
    const { handModel } = await import("/staff_hand_contacts.js");
    const { solidGap } = await import("/spatial_contacts.js");
    const T = await import("three");
    const manifest = parseStaffManifest(await (await fetch("/kitchen/staff/staff_rig_manifest.json")).json());
    const started = performance.now();
    const view = await KitchenStaffView.load(manifest, ["p50", "p95"]);
    const loadMs = performance.now() - started;
    function placeCrew(x: number, y: number) {
      const crew = new KitchenStaffCrew(manifest);
      crew.dispatch({
        staff_id: "prep",
        preset: "p50",
        seq: 1,
        at: { x, y: y + 0.56, yaw: 0 },
        goal: { x, y: y + 0.56 },
        activity: "walk",
      });
      crew.dispatch({
        staff_id: "line",
        preset: "p95",
        seq: 1,
        at: { x: x - 3.5, y: y - 0.58, yaw: 0 },
        goal: { x: x + 2, y: y - 0.58 },
        activity: "walk",
      });
      const initial = crew.frames();
      crew.dispatch({
        staff_id: "prep",
        preset: "p50",
        seq: 2,
        goal: { x, y: y + 0.56 },
        activity: "prep",
        work_point: { x: x + 0.48, y: y + 0.53, z: 1.16 },
        gesture: "touch",
      });
      return { crew, initial };
    }
    const { crew, initial } = placeCrew(0, 0);
    const offset = new T.Vector3(9, 0, -13);
    const shiftedCrew = placeCrew(offset.x, -offset.z).crew;
    let frames = initial;
    view.sync(frames);
    const vertex = new T.Vector3();
    let boundSamples = 0, maxOutsideM = -Infinity;
    function checkPosedBounds(currentFrames: typeof frames) {
      for (const f of currentFrames) {
        const sphere = view.object(f.staff_id).userData.posedStaffSphere;
        if (!sphere?.isSphere) throw new Error(`No fitted bounds for ${f.staff_id}`);
        for (const mesh of view.meshes(f.staff_id)) {
          for (let i = 0; i < mesh.geometry.attributes.position.count; i++) {
            mesh.getVertexPosition(i, vertex).applyMatrix4(mesh.matrixWorld);
            maxOutsideM = Math.max(maxOutsideM, sphere.distanceToPoint(vertex));
            boundSamples++;
          }
        }
      }
    }
    checkPosedBounds(frames);
    const before = new Map(
      frames.map(
        (f) => [f.staff_id, view.object(f.staff_id).getObjectByName("index_02_R").quaternion.clone()],
      ),
    );
    for (let t = 0; t < 111; t++) {
      frames = crew.step(1 / 30);
      shiftedCrew.step(1 / 30);
      view.sync(frames);
      if (t % 22 === 0) checkPosedBounds(frames);
    }
    const scene = new T.Scene();
    scene.background = new T.Color(0xb9bdc1);
    const floor = new T.Mesh(new T.PlaneGeometry(12, 12), new T.MeshStandardMaterial({ color: 0x888782 }));
    floor.rotation.x = -Math.PI / 2;
    const key = new T.DirectionalLight(0xfff3e4, 2.5);
    key.position.set(3, 4, 2);
    scene.add(view.group, floor, key, new T.HemisphereLight(0xfff7ed, 0xa0b2c0, 1.45));
    const camera = new T.PerspectiveCamera(32, 1000 / 740, 0.05, 25);
    camera.position.set(3.85, 1.64, 0.70);
    camera.lookAt(0, 1.02, 0);
    const proposals = crew.propose(1 / 30);
    const readings = frames.map((f) => {
      const root = view.object(f.staff_id), meshes = view.meshes(f.staff_id);
      const skeleton = meshes[0].skeleton, p = new T.Vector3();
      let errorM = 0;
      for (const [id, pose] of Object.entries(f.bones)) {
        const [x, y, z] = pose.head;
        const joint = skeleton.bones.find((b) => b.name === id);
        errorM = Math.max(errorM, joint.getWorldPosition(p).distanceTo(new T.Vector3(x, z, -y)));
      }
      const shoes = meshes.find((m) => m.name.endsWith("-shoes"));
      let lowestShoeM = Infinity;
      for (let i = 0; i < shoes.geometry.getAttribute("position").count; i++) {
        lowestShoeM = Math.min(lowestShoeM, shoes.getVertexPosition(i, p).applyMatrix4(shoes.matrixWorld).y);
      }
      const body = meshes.find((m) => m.name.endsWith("-skin"));
      const poses = proposals.find((m) => m.staff_id === f.staff_id).hands.from;
      const hands = new Map(handModel(f.preset).bones.map((b) => [b.name, {kind:"hull",points:b.vertices}]));
      let handJointErrorM = 0, handAngleErrorRad = 0, fingerSurfaceGapM = 0, testedSkinVertices = 0;
      for (const name of hands.keys()) {
        const joint = skeleton.bones.find((b) => b.name === name), {p:[x,y,z],q} = poses[name];
        handJointErrorM = Math.max(handJointErrorM,joint.getWorldPosition(p).distanceTo(new T.Vector3(x,z,-y)));
        handAngleErrorRad = Math.max(handAngleErrorRad,joint.getWorldQuaternion(new T.Quaternion())
          .angleTo(new T.Quaternion(q[0],q[2],-q[1],q[3]).normalize()));
      }
      let nearestFingerM = Infinity;
      const socket = f.sockets.pinch_grip_R, target = new T.Vector3(socket[0], socket[2], -socket[1]);
      const idx = body.geometry.getAttribute("skinIndex"), weight = body.geometry.getAttribute("skinWeight");
      for (let i = 0; i < idx.count; i++) {
        const name = body.skeleton.bones[idx.getX(i)].name;
        if (weight.getX(i) >= 0.98 && hands.has(name) && !name.startsWith("hand_")) {
          body.getVertexPosition(i,p).applyMatrix4(body.matrixWorld);
          fingerSurfaceGapM = Math.max(fingerSurfaceGapM,
            solidGap(hands.get(name),poses[name],{kind:"sphere",c:[p.x,-p.z,p.y],r:0},null).gap);
          testedSkinVertices++;
        }
        if (
          !(weight.getX(i) > 0.5 && /^(thumb|index)_0[23]_R$/.test(body.skeleton.bones[idx.getX(i)].name))
        ) continue;
        nearestFingerM = Math.min(
          nearestFingerM,
          body.getVertexPosition(i, p).applyMatrix4(body.matrixWorld).distanceTo(target),
        );
      }
      const mat = body.material;
      return {
        id: f.staff_id,
        phase: f.phase,
        gesture: f.gesture,
        appearance: root.userData.appearance,
        meshNames: meshes.map((m) => m.name),
        tris: meshes.reduce((n, m) => n + m.geometry.index.count / 3, 0),
        sourceSkinPixels: mat.map.image.width * mat.map.image.height,
        material: mat.type,
        joints: skeleton.bones.length,
        palettes: new Set(meshes.map((m) => m.skeleton)).size,
        errorM,
        handJointErrorM, handAngleErrorRad, fingerSurfaceGapM, testedSkinVertices, handSolids: hands.size,
        lowestShoeM,
        nearestFingerM,
        fingerCurlRad: before.get(f.staff_id).angleTo(root.getObjectByName("index_02_R").quaternion),
      };
    });
    // Translate an accepted pose across the room. Every visible corner must translate rigidly,
    // including the apron straps whose joint weights were fitted to the underlying jacket.
    const surfaces = frames.flatMap((f) => view.meshes(f.staff_id)).map((mesh) => ({
      mesh,
      before: Array.from(
        { length: mesh.geometry.getAttribute("position").count },
        (_, i) => mesh.getVertexPosition(i, new T.Vector3()).applyMatrix4(mesh.matrixWorld),
      ),
    }));
    const shifted = shiftedCrew.frames();
    view.sync(shifted);
    checkPosedBounds(shifted);
    let skinTranslationErrorM = 0;
    const posed = new T.Vector3();
    for (const { mesh, before } of surfaces) {
      before.forEach((p, i) => {
        mesh.getVertexPosition(i, posed).applyMatrix4(mesh.matrixWorld);
        skinTranslationErrorM = Math.max(skinTranslationErrorM, posed.sub(p).distanceTo(offset));
      });
    }
    view.sync(frames);
    const { createKitchenRenderer } = await import("/kitchen/f3d_renderer.mjs");
    const { fixtureMaterialSetup } = await import("/fixture_materials.js");
    const host = document.createElement("div");
    host.style.cssText = "width:1000px;height:740px";
    document.body.append(host);
    const rendered = await createKitchenRenderer(
      host,
      scene,
      camera,
      route,
      [],
      fixtureMaterialSetup([scene]),
    );
    await rendered.render();
    return { route: rendered.route, attempts: rendered.attempts, loadMs, readings, skinTranslationErrorM,
      boundSamples, maxOutsideM };
  }, values.renderer);
  console.log(JSON.stringify(evidence));
  if (positionals[0]) await page.screenshot({ path: positionals[0] });
  assert.deepEqual(errors, []);
  assert.equal(evidence.route, values.renderer, JSON.stringify(evidence.attempts));
  assert(evidence.skinTranslationErrorM < 1e-5, "Translating the cook must preserve every body part");
  assert(evidence.boundSamples > 400000 && evidence.maxOutsideM <= 0,
    "The current bounds must enclose every posed vertex of both detailed cooks, including after a room-scale move");
  const readings = evidence.readings;
  assert.deepEqual(readings.map((r) => r.phase).sort(), ["walking", "working"]);
  for (const r of readings) {
    assert.equal(r.appearance, "frankensim-kitchen-web-makehuman");
    assert.equal(r.meshNames.length, 11);
    assert(r.meshNames.every((s: string) => s.startsWith("staff-p")));
    assert(r.tris > 40000 && r.joints === 61 && r.palettes === 1);
    assert(r.sourceSkinPixels >= 512 * 512 && r.material === "MeshPhysicalMaterial");
    assert(r.errorM < 1e-5, "Drawn wrist, grip and every other physical joint must agree");
    assert.equal(r.handSolids,32);
    assert(r.handJointErrorM < 1e-5 && r.handAngleErrorRad < 1e-5, "Each finger solid must follow its rendered joint");
    assert(r.testedSkinVertices > 400 && r.fingerSurfaceGapM < 0.0015, "Each rigid fingertip vertex must stay inside the collision skin");
    assert(Math.abs(r.lowestShoeM) < 0.016, "The detailed shoe must land on the floor");
  }
  const prep = readings.find((r) => r.id === "prep");
  assert(prep.gesture === "touch" && prep.fingerCurlRad > 0.1);
  assert(prep.nearestFingerM < 0.022, "The visible grip must reach the work point");
  // A missing visual asset must surface as a failed load, even though upstream can build a procedural stand-in.
  const missing = await browser.newPage();
  await missing.route("**/staff/p50.glb", (route) => route.fulfill({ status: 404, body: "" }));
  await missing.goto(server.url.href);
  const failure = await missing.evaluate(async () => {
    const { KitchenStaffView } = await import("/staff_rig.js");
    const { parseStaffManifest } = await import("/kitchen_staff.js");
    const m = parseStaffManifest(await (await fetch("/kitchen/staff/staff_rig_manifest.json")).json());
    try {
      await KitchenStaffView.load(m, ["p50"]);
      return "unexpectedly loaded";
    } catch (e) {
      return String(e);
    }
  });
  assert.match(failure, /Failed to load the detailed FrankenSim kitchen-web cook \(p50\)/);
} finally {
  await browser?.close();
  server.stop(true);
}
