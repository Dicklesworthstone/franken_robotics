#!/usr/bin/env node
// Build an offline plain-route preview. This emits no renderer admission or dataset manifest.
import { createHash } from "node:crypto";
import { readFile, writeFile } from "node:fs/promises";
import { join } from "node:path";
import { pathToFileURL } from "node:url";

const moduleUrl = source => "data:text/javascript;base64," + Buffer.from(source).toString("base64");

export async function buildPreview(threeDir, clipFile, outputFile) {
  // The viewer vendors minified files. The published r186 npm build is unminified.
  let module;
  try { module = await readFile(join(threeDir, "three.module.min.js"), "utf8"); }
  catch (error) {
    if (error.code !== "ENOENT") throw error;
    module = await readFile(join(threeDir, "three.module.js"), "utf8");
  }
  const coreSpecifier = /(["'])\.\/(three\.core(?:\.min)?\.js)\1/g;
  const dependency = coreSpecifier.exec(module);
  if (!dependency) throw new Error("Expected the Three.js r186 module and its sibling core");
  const [core, scene, exporter, serializedClip] = await Promise.all([
    readFile(join(threeDir, dependency[2]), "utf8"),
    readFile(new URL("./scene.mjs", import.meta.url), "utf8"),
    readFile(new URL("./export.mjs", import.meta.url), "utf8"),
    readFile(clipFile, "utf8"),
  ]);
  const clip = JSON.parse(serializedClip);
  if (!Array.isArray(clip?.frames) || !clip.frames.length)
    throw new Error("Expected a clip with at least one frame");
  // Three's published ESM entry references its sibling core relatively. A data URL
  // has no base directory, so map that single specifier to the embedded local core.
  const imports = {
    "three": moduleUrl(module.replace(coreSpecifier, '"three/core"')),
    "three/core": moduleUrl(core),
    "frob/scene": moduleUrl(scene),
    "frob/export": moduleUrl(exporter),
  };
  // Clip strings are inert JSON even when an actor ID contains an HTML end tag.
  const digest = source => createHash("sha256").update(source).digest("hex");
  const assets = { three_revision: "186", three_module_sha256: digest(module), three_core_sha256: digest(core),
    scene_sha256: digest(scene), exporter_sha256: digest(exporter) };
  const inertClip = JSON.stringify(clip).replaceAll("<", "\\u003c");
  const html = `<!doctype html>
<html lang="en"><meta charset="utf-8"><meta name="viewport" content="width=device-width,initial-scale=1">
<meta http-equiv="Content-Security-Policy" content="default-src 'none'; script-src 'unsafe-inline' data:; style-src 'unsafe-inline'; connect-src 'none'; img-src data: blob:">
<title>Render-set preview</title>
<style>
:root{color-scheme:dark;font:1rem system-ui}body{max-width:70rem;margin:3vh auto;padding:0 1rem}
canvas{display:block;max-width:100%;height:auto;margin-bottom:1rem}label{display:flex;align-items:center;gap:1rem}
input{width:min(32rem,60vw)}
</style>
<script type="importmap">${JSON.stringify({ imports })}</script>
<main><canvas aria-label="Synthetic dashcam frame"></canvas>
<label>Frame <input id="frame" type="range" min="0" max="${clip.frames.length - 1}" value="0"><output id="number">0</output></label>
<button type="button" id="export">Export diagnostic frames (.tar)</button>
<p role="alert" id="error"></p></main>
<script type="application/json" id="clip">${inertClip}</script>
<script type="module">
import * as THREE from "three";
import { mountScene } from "frob/scene";
import { captureArchive } from "frob/export";
window.__frobRenderSetReady = (async () => {
  const renderer = new THREE.WebGLRenderer({ canvas: document.querySelector("canvas"),
    antialias: false, alpha: false, preserveDrawingBuffer: true });
  const clip = JSON.parse(document.querySelector("#clip").textContent);
  const scene = mountScene(THREE, renderer, clip);
  const slider = document.querySelector("#frame");
  const number = document.querySelector("#number");
  const render = async k => {
    await scene.render(k);
    slider.value = String(k);
    number.value = String(k);
  };
  await render(0);
  const button = document.querySelector("#export");
  const error = document.querySelector("#error");
  const gl = renderer.getContext();
  const debug = gl.getExtension("WEBGL_debug_renderer_info");
  const identity = { ...${JSON.stringify(assets)}, browser_user_agent: navigator.userAgent,
    gpu_vendor: gl.getParameter(debug ? debug.UNMASKED_VENDOR_WEBGL : gl.VENDOR),
    gpu_renderer: gl.getParameter(debug ? debug.UNMASKED_RENDERER_WEBGL : gl.RENDERER) };
  let exporting = false;
  async function captureClip() {
    if (exporting) throw new Error("Export in progress");
    const original = Number(slider.value);
    exporting = true;
    slider.disabled = button.disabled = true;
    try {
      return await captureArchive({ clip, canvas: renderer.domElement, render, identity });
    } finally {
      try { await render(original); }
      finally { slider.disabled = button.disabled = exporting = false; }
    }
  }
  async function download() {
    const { archive, manifest } = await captureClip();
    const link = document.createElement("a");
    link.href = URL.createObjectURL(archive);
    link.download = "render-frames.tar";
    link.click();
    setTimeout(() => URL.revokeObjectURL(link.href), 60000);
    return manifest;
  }
  window.__frobRenderSet = { render: async k => {
    if (exporting) throw new Error("Export in progress");
    await render(k);
  }, frameCount: scene.frameCount, exportFrames: async () => (await captureClip()).archive, download };
  slider.addEventListener("input", () => render(Number(slider.value)));
  button.addEventListener("click", async () => {
    error.textContent = "";
    try { await download(); }
    catch (cause) { error.textContent = cause.message; }
  });
  return window.__frobRenderSet;
})();
window.__frobRenderSetReady.catch(error => { document.querySelector("#error").textContent = error.message; });
</script></html>\n`;
  await writeFile(outputFile, html, { flag: "wx" });
}

if (process.argv[1] && import.meta.url === pathToFileURL(process.argv[1]).href) {
  const args = process.argv.slice(2);
  if (args.length !== 3) {
    console.error("Usage: node tools/wm_render/preview.mjs <three-r186-build-directory> <clip.json> <new-preview.html>");
    process.exitCode = args.length === 1 && args[0] === "--help" ? 0 : 2;
  } else {
    try { await buildPreview(...args); }
    catch (error) { console.error(error.message); process.exitCode = 1; }
  }
}
