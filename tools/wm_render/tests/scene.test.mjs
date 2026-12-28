import { execFileSync } from "node:child_process";
import { createHash } from "node:crypto";
import { exportFrames } from "../export.mjs";
import assert from "node:assert/strict";
import { access, mkdtemp, readFile, rm, writeFile } from "node:fs/promises";
import { tmpdir } from "node:os";
import { join, resolve } from "node:path";
import { fileURLToPath, pathToFileURL } from "node:url";
import test from "node:test";
import { mountScene, SCENE_SHADER_VS, SCENE_SHADER_FS } from "../scene.mjs";
import { buildPreview } from "../preview.mjs";

const clipPath = fileURLToPath(new URL("../../../fixtures/wm/renderset/crossing.preview.json", import.meta.url));
const threeDir = process.env.THREE_R186_DIR || fileURLToPath(new URL("../../../viewer/vendor/three-r186/", import.meta.url));
const clip = JSON.parse(await readFile(clipPath, "utf8"));
const minified = join(resolve(threeDir), "three.module.min.js");
const entry = await access(minified).then(() => minified, () => join(resolve(threeDir), "three.module.js"));
const THREE = await import(pathToFileURL(entry));
function inspectRenderer() {
  return {
    setPixelRatio(n) { assert.equal(n, 1); },
    setSize(w, h, style) { assert.deepEqual([w, h, style], [256, 144, false]); },
    render(scene, camera) { this.scene = scene; this.camera = camera; },
  };
}

test("embedded scene loads with no Node globals or module resolver", async () => {
  // The preview imports this file verbatim from a data URL. Check the
  // module graph even on hosts without an installed browser.
  const source = await readFile(new URL("../scene.mjs", import.meta.url));
  const probe = `
    import { readFileSync } from "node:fs";
    import { createContext, SourceTextModule } from "node:vm";
    const scene = new SourceTextModule(readFileSync(0, "utf8"), { context: createContext({}) });
    await scene.link(name => { throw new Error("Unexpected scene dependency: " + name); });
    await scene.evaluate();
    if (typeof scene.namespace.mountScene !== "function") throw new Error("Missing scene entry point");
  `;
  execFileSync(process.execPath, ["--experimental-vm-modules", "--input-type=module", "-e", probe],
    { input: source, timeout: 15000 });
});

test("standalone scene CLI retains the WebGL2 shader identity and requested dimensions", async t => {
  const dir = await mkdtemp(join(tmpdir(), "renderset-scene-"));
  t.after(() => rm(dir, { recursive: true, force: true }));
  const plan = join(dir, "camera.json"), out = join(dir, "scene.html");
  await writeFile(plan, JSON.stringify({ camera: { width: 160, height: 120 } }));
  const script = fileURLToPath(new URL("../scene.mjs", import.meta.url));
  const result = JSON.parse(execFileSync(process.execPath, [script, "--plan", plan, "--out", out],
    { timeout: 15000 }));
  const hash = createHash("sha256").update("frob.wm.renderset.webgl2/1\n")
    .update(SCENE_SHADER_VS).update("\n---\n").update(SCENE_SHADER_FS).digest("hex");
  assert.deepEqual(result, { schema: "frob.wm.scene/1", shader_hash: "sha256:" + hash, out });
  const html = await readFile(out, "utf8");
  assert.ok(html.includes(JSON.stringify(result.shader_hash)));
  assert.match(html, /<canvas id="c" width="160" height="120">/);
});

test("frame poses map forward and left to the Three camera and actors", async () => {
  const source = structuredClone(clip);
  source.frames[1].pose.y_m = 2;
  source.frames[1].pose.yaw_rad = Math.PI / 2;
  source.frames[2].actors = [];
  const renderer = inspectRenderer();
  const scene = mountScene(THREE, renderer, source);
  await scene.render(1);
  assert.deepEqual(renderer.camera.position.toArray(), [-2, 1.55, -1]);
  const direction = renderer.camera.getWorldDirection(new THREE.Vector3());
  assert.ok(direction.distanceTo(new THREE.Vector3(-1, 0, 0)) < 1e-10);
  const car = renderer.scene.children.find(child => child.isGroup);
  assert.deepEqual(car.position.toArray(), [-2, 0, -16]);
  assert.equal(car.rotation.y, -Math.PI / 2);
  await scene.render(2);
  assert.equal(car.visible, false);
  await scene.render(0);
  assert.equal(car.visible, true);
  assert.deepEqual(car.position.toArray(), [-4, 0, -16]);
  await assert.rejects(scene.render(-1), RangeError);
  await assert.rejects(scene.render(clip.frames.length), RangeError);
  scene.dispose();
});

test("frame alignment and actor identity are checked before drawing", () => {
  for (const corrupt of [
    c => { c.frames[1].frame_index = 2; }, c => { c.frames[1].timestamp_ms = 0; },
    c => { c.frames[1].pose.yaw_rad = Infinity; },
    c => { c.frames[1].actors[0].kind = "pedestrian"; },
    c => { c.frames[1].actors.push(c.frames[1].actors[0]); },
  ]) {
    const broken = structuredClone(clip);
    corrupt(broken);
    assert.throws(() => mountScene(THREE, inspectRenderer(), broken));
  }
});

test("export limits reject before rendering or PNG encoding", async () => {
  for (const [width, height, count] of [[1, 1, 513], [4096, 4096, 3]]) {
    await assert.rejects(exportFrames({ clip: { camera: { width, height }, frames: Array(count).fill({}) },
      canvas: { width, height }, render() { throw new Error("unexpected render"); } }), /limit/);
  }
});

test("plain preview renders offline, replays exact pixels and shows a crossing actor on the correct side",
  { skip: process.env.RENDERSET_CHROMIUM ? false : "set RENDERSET_CHROMIUM to a local browser executable" }, async t => {
  const { chromium } = await import(process.env.RENDERSET_PLAYWRIGHT || "playwright");
  const dir = await mkdtemp(join(tmpdir(), "renderset-preview-"));
  t.after(() => rm(dir, { recursive: true, force: true }));
  const sample = structuredClone(clip);
  for (const [i, k] of [0, 3, 0].entries()) {
    const frame = structuredClone(clip.frames[k]);
    frame.frame_index = sample.frames.length;
    frame.timestamp_ms = frame.frame_index * 250;
    if (i < 2) frame.actors = [];
    sample.frames.push(frame);
  }
  const plan = join(dir, "clip.json"), html = join(dir, "preview.html");
  await writeFile(plan, JSON.stringify(sample));
  await buildPreview(threeDir, plan, html);
  await assert.rejects(buildPreview(threeDir, plan, html), { code: "EEXIST" });
  const browser = await chromium.launch({
    executablePath: process.env.RENDERSET_CHROMIUM, headless: true,
    args: process.env.RENDERSET_BROWSER_ARGS ? JSON.parse(process.env.RENDERSET_BROWSER_ARGS) :
      ["--use-angle=swiftshader", "--enable-unsafe-swiftshader"],
  });
  t.after(() => browser.close());
  const page = await browser.newPage();
  const remoteRequests = [];
  await page.route(/^https?:/, route => { remoteRequests.push(route.request().url()); return route.abort(); });
  await page.goto(pathToFileURL(html).href);
  await page.evaluate(() => window.__frobRenderSetReady);
  const result = await page.evaluate(async () => {
    const api = window.__frobRenderSet;
    const source = document.querySelector("canvas");
    const canvas = document.createElement("canvas");
    canvas.width = source.width; canvas.height = source.height;
    const ctx = canvas.getContext("2d", { willReadFrequently: true });
    async function pixels(k) {
      await api.render(k);
      ctx.drawImage(source, 0, 0);
      return ctx.getImageData(0, 0, canvas.width, canvas.height).data;
    }
    function changed(a, b) {
      let sumX = 0, count = 0;
      for (let p = 0; p < a.length; p += 4) {
        if (a[p] !== b[p] || a[p+1] !== b[p+1] || a[p+2] !== b[p+2]) {
          count++; sumX += (p / 4) % canvas.width;
        }
      }
      return { count, x: sumX / count };
    }
    const left = await pixels(0), right = await pixels(3);
    return { left: changed(left, await pixels(4)), right: changed(right, await pixels(5)),
      identicalPose: changed(left, await pixels(6)).count, replay: changed(left, await pixels(0)).count,
      width: canvas.width, height: canvas.height, length: api.frameCount };
  });
  assert.deepEqual([result.width, result.height, result.length], [256, 144, 7]);
  assert.ok(result.left.count > 15 && result.right.count > 15);
  assert.ok(result.left.x < 128 && result.right.x > 128);
  assert.equal(result.identicalPose, 0);
  assert.equal(result.replay, 0);
  // Use the actual export button and read the saved TAR with an independent
  // implementation. All paths below are generated by the exporter.
  const download = page.waitForEvent("download");
  const conflict = await page.evaluate(async () => {
    await window.__frobRenderSet.render(3);
    document.querySelector("#export").click();
    try { await window.__frobRenderSet.render(1); } catch (error) { return error.message; }
    return null;
  });
  assert.equal(conflict, "Export in progress");
  const archive = join(dir, "frames.tar");
  await (await download).saveAs(archive);
  const member = name => execFileSync("tar", ["-xOf", archive, name]);
  const sha = bytes => createHash("sha256").update(bytes).digest("hex");
  const manifest = JSON.parse(member("manifest.json"));
  assert.equal(manifest.schema, "frob.wm.preview-export/1");
  assert.equal(manifest.capture_admitted, false);
  assert.equal(manifest.dataset_scope, "synthetic");
  assert.equal(manifest.clip_sha256, sha(member("clip.json")));
  assert.deepEqual(JSON.parse(member("clip.json")), sample);
  assert.equal(manifest.frame_count, sample.frames.length);
  assert.ok(manifest.renderer.gpu_renderer && manifest.renderer.browser_user_agent);
  assert.equal(manifest.renderer.scene_sha256, sha(await readFile(new URL("../scene.mjs", import.meta.url))));
  for (const [k, frame] of manifest.frames.entries()) {
    assert.equal(frame.frame_index, k);
    assert.equal(frame.timestamp_ms, sample.frames[k].timestamp_ms);
    const png = member(frame.path);
    assert.equal(png.length, frame.bytes);
    assert.equal(sha(png), frame.sha256);
    assert.equal(png.subarray(0, 8).toString("hex"), "89504e470d0a1a0a");
    assert.deepEqual([png.readUInt32BE(16), png.readUInt32BE(20)], [256, 144]);
  }
  const first = manifest.frames[0].sha256;
  assert.equal(manifest.same_session_repeat.sha256, first);
  assert.equal(manifest.frames[6].sha256, first);
  assert.notEqual(manifest.frames[4].sha256, first);
  const failed = await page.evaluate(async () => {
    const canvas = document.querySelector("canvas"), encode = canvas.toBlob;
    canvas.toBlob = cb => cb(null);
    try { await window.__frobRenderSet.exportFrames(); }
    catch (error) { return [error.message, document.querySelector("#frame").value,
      document.querySelector("#export").disabled]; }
    finally { canvas.toBlob = encode; }
  });
  assert.deepEqual(failed, ["Browser could not encode the rendered PNG", "3", false]);
  assert.deepEqual(remoteRequests, []);
});

test("buildSceneHtml validates camera dimensions, fov_deg, and mount_pose_m and scene CLI rejects malformed flags", async t => {
  const { buildSceneHtml } = await import("../scene.mjs");
  const { spawnSync } = await import("node:child_process");
  const validHtml = buildSceneHtml({ camera: { width: 128, height: 72, fov_deg: 65, mount_pose_m: [1.1, 0, 1.3] } });
  assert.match(validHtml, /width="128" height="72"/);
  assert.match(buildSceneHtml({}), /width="256" height="144"/);

  for (const badCamera of [
    { width: 0, height: 144 },
    { width: -16, height: 144 },
    { width: "128", height: 72 },
    { width: 128, height: NaN },
    { fov_deg: 0 },
    { fov_deg: -70 },
    { fov_deg: 180 },
    { fov_deg: "bad" },
    { mount_pose_m: [1.2, 0] },
    { mount_pose_m: [1.2, 0, "bad"] },
    { mount_pose_m: [1.2, 0, 1e100] },
  ]) {
    assert.throws(() => buildSceneHtml({ camera: badCamera }), /RangeError|TypeError/);
  }

  const sceneCli = fileURLToPath(new URL("../scene.mjs", import.meta.url));
  const work = await mkdtemp(join(tmpdir(), "frob-scene-cli-"));
  t.after(() => rm(work, { recursive: true, force: true }));
  const planFile = join(work, "plan.json");
  await writeFile(planFile, JSON.stringify({ camera: { width: 64, height: 36 } }));

  for (const cliArgs of [
    ["--out", "--plan", planFile],
    ["--plan", planFile, "--out"],
    ["--plan", planFile, "--out", join(work, "out.html"), "--extra", "1"],
  ]) {
    const res = spawnSync(process.execPath, [sceneCli, ...cliArgs], { cwd: work, encoding: "utf8" });
    assert.equal(res.status, 2);
  }
  const ok = spawnSync(process.execPath, [sceneCli, "--plan", planFile, "--out", join(work, "scene.html")], { cwd: work, encoding: "utf8" });
  assert.equal(ok.status, 0);
});
