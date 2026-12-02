#!/usr/bin/env node
// Capture preplanned synthetic clips using the same scene and exporter as the offline preview.
import { createHash } from "node:crypto";
import { createReadStream } from "node:fs";
import { link, lstat, mkdir, mkdtemp, readFile, rm, rmdir, writeFile } from "node:fs/promises";
import { tmpdir } from "node:os";
import { basename, dirname, join, resolve } from "node:path";
import { pathToFileURL } from "node:url";
import { parseArgs } from "node:util";
import { buildPreview } from "./preview.mjs";
import { verifyTtcPair } from "./crossing.mjs";

const appearanceFactors = new Set(["actor_skin", "sun_elevation_deg", "surface_look", "fog_density"]);
const digest = bytes => createHash("sha256").update(bytes).digest("hex");

async function hashFile(path) {
  const hash = createHash("sha256");
  for await (const bytes of createReadStream(path)) hash.update(bytes);
  return hash.digest("hex");
}

export function expandPairs(plan, base, planned = new Map()) {
  if (!Array.isArray(plan.variants) || plan.variants.length > 16)
    throw new Error("Expected at most 16 paired variants");
  const ids = new Set(["base"]);
  const clips = [{ id: "base", clip: base }];
  for (const variant of plan.variants) {
    const { id, factor, value } = variant;
    if (typeof id !== "string" || !/^[a-z][a-z0-9-]{0,39}$/.test(id) || ids.has(id))
      throw new Error("Invalid or duplicate variant id");
    ids.add(id);
    if (factor === "ttc") {
      if (Object.keys(variant).length !== 3 || !planned.has(variant.clip))
        throw new Error("A TTC pair needs an independently planned variant clip");
      const clip = planned.get(variant.clip);
      verifyTtcPair(base, clip);
      clips.push({ id, kind: "physics", factor, baseValue: base.factors.ttc, value: clip.factors.ttc, clip });
      continue;
    }
    if (Object.keys(variant).some(key => !["id", "factor", "value"].includes(key)) ||
        !appearanceFactors.has(factor) || !Object.hasOwn(base.appearance, factor) ||
        value === base.appearance[factor] || typeof value !== typeof base.appearance[factor])
      throw new Error("Expected exactly one changed appearance factor");
    if (factor === "actor_skin" && (!base.frames.some(f => f.actors.length) ||
        value.toLowerCase() === base.appearance.actor_skin.toLowerCase()))
      throw new Error("An actor-skin pair needs a visible actor candidate and distinct colours");
    clips.push({ id, kind: "nuisance", factor, baseValue: base.appearance[factor], value,
      clip: { ...base, appearance: { ...base.appearance, [factor]: value } } });
  }
  return clips;
}

export { expandPairs as expandNuisancePairs };

async function recordSession({ chromium, binary, sha256, pages, output, repeat }) {
  if (await hashFile(binary) !== sha256) throw new Error("Chromium binary SHA-256 changed before launch");
  const browser = await chromium.launch({
    executablePath: binary, headless: true,
    args: ["--use-gl=angle", "--use-angle=swiftshader", "--enable-unsafe-swiftshader", "--disable-background-networking"],
  });
  try {
    const context = await browser.newContext({ offline: true, serviceWorkers: "block", acceptDownloads: true });
    const requests = [];
    await context.route(/^https?:/i, route => {
      requests.push(route.request().url());
      return route.abort();
    });
    const captures = [];
    for (const { id, html } of pages) {
      const page = await context.newPage();
      try {
        await page.goto(pathToFileURL(html).href);
        await page.evaluate(() => window.__frobRenderSetReady.then(() => true));
        const [download, manifest] = await Promise.all([
          page.waitForEvent("download"), page.evaluate(() => window.__frobRenderSet.download()),
        ]);
        if (!/swiftshader/i.test(manifest.renderer.gpu_renderer))
          throw new Error("Expected the SwiftShader software renderer");
        if (repeat) {
          if (await download.failure()) throw new Error("Failed to download repeated base clip");
        } else {
          await download.saveAs(join(output, id + ".tar"));
        }
        captures.push(manifest);
      } finally { await page.close(); }
    }
    if (requests.length) throw new Error("Capture attempted an HTTP request");
    return { version: browser.version(), captures };
  } finally { await browser.close(); }
}

export async function captureSet({ plan, three, binary, sha256, out }) {
  if (!/^[a-f0-9]{64}$/.test(sha256) || await hashFile(binary) !== sha256)
    throw new Error("Chromium binary SHA-256 does not match the supplied pin");
  const planPath = resolve(plan), planBytes = await readFile(planPath);
  const specification = JSON.parse(planBytes);
  if (typeof specification.base !== "string" || !specification.base)
    throw new Error("Expected the path of a preplanned base clip");
  const base = JSON.parse(await readFile(resolve(dirname(planPath), specification.base), "utf8"));
  const planned = new Map();
  if (!Array.isArray(specification.variants) || specification.variants.length > 16)
    throw new Error("Expected at most 16 paired variants");
  for (const variant of specification.variants) {
    if (variant.factor === "ttc" && typeof variant.clip === "string" && !planned.has(variant.clip))
      planned.set(variant.clip, JSON.parse(await readFile(resolve(dirname(planPath), variant.clip), "utf8")));
  }
  const clips = expandPairs(specification, base, planned);
  const { chromium } = await import(process.env.RENDERSET_PLAYWRIGHT || "playwright");
  const destination = resolve(out);
  const staging = await mkdtemp(join(dirname(destination), ".frob-render-"));
  let work;
  try {
    work = await mkdtemp(join(tmpdir(), "frob-render-pages-"));
    const pages = [];
    for (const { id, clip } of clips) {
      const file = join(work, id + ".json"), html = join(work, id + ".html");
      await writeFile(file, JSON.stringify(clip));
      await buildPreview(three, file, html);
      pages.push({ id, html });
    }
    const args = { chromium, binary: resolve(binary), sha256, output: staging };
    const run = await recordSession({ ...args, pages, repeat: false });
    const replay = await recordSession({ ...args, pages: pages.slice(0, 1), repeat: true });
    const baseManifest = run.captures[0], repeated = replay.captures[0];
    const identical = run.version === replay.version &&
      JSON.stringify(baseManifest.renderer) === JSON.stringify(repeated.renderer) &&
      baseManifest.frames.every((f, k) => f.sha256 === repeated.frames[k].sha256);
    if (!identical) throw new Error("Base frames differ across fresh sessions on this host");

    const recordings = [], pairs = [];
    for (const [i, { id, kind, factor, baseValue, value }] of clips.entries()) {
      const captured = run.captures[i], archive = id + ".tar";
      recordings.push({ id, archive, archive_sha256: await hashFile(join(staging, archive)),
        clip_sha256: captured.clip_sha256, frame_count: captured.frame_count });
      if (i) {
        const changed = captured.frames.filter((f, k) => f.sha256 !== baseManifest.frames[k].sha256);
        pairs.push({ base: "base", variant: id, kind, factor, base_value: baseValue,
          variant_value: value, different_png_frames: changed.map(f => f.frame_index) });
      }
    }
    const report = {
      schema: "frob.wm.diagnostic-capture/1", route: "plain-preview", dataset_scope: "synthetic",
      capture_admitted: false, is_data_not_observation: true, execution_authorized: false,
      hardware_safety_signoff: false, sim_to_real_certified: false, plan_sha256: digest(planBytes),
      browser: { name: "chromium", version: run.version, binary_sha256: sha256, platform: process.platform,
        architecture: process.arch, network: "browser-context-offline", host_isolation_verified: false },
      renderer: baseManifest.renderer, bytes_reproducible_same_host: identical,
      repeated_base_frames: repeated.frames.map(f => f.sha256), recordings, pairs,
    };
    await writeFile(join(staging, "capture.json"), JSON.stringify(report, null, 2) + "\n");
    // Never replace a directory or existing member. Link the manifest last so a
    // reader only sees a complete set when capture.json becomes visible.
    await mkdir(destination);
    const published = [];
    try {
      for (const name of [...recordings.map(r => r.archive), "capture.json"]) {
        await link(join(staging, name), join(destination, name));
        published.push(name);
      }
    } catch (err) {
      for (const name of published) {
        const target = join(destination, name);
        const source = await lstat(join(staging, name));
        const current = await lstat(target).catch(() => null);
        if (current?.dev === source.dev && current.ino === source.ino) await rm(target);
      }
      await rmdir(destination).catch(e => { if (e.code !== "ENOTEMPTY" && e.code !== "ENOENT") throw e; });
      throw err;
    }
    return report;
  } finally {
    await rm(staging, { force: true, recursive: true });
    if (work) await rm(work, { force: true, recursive: true });
  }
}

if (process.argv[1] && import.meta.url === pathToFileURL(process.argv[1]).href) {
  const usage = "node tools/wm_render/capture.mjs --plan pairs.json --three three/build --binary chromium --sha256 <binary hash> --out <new directory>";
  try {
    const options = Object.fromEntries(["plan", "three", "binary", "sha256", "out"].map(key => [key, { type: "string" }]));
    const { values } = parseArgs({ options: { ...options, help: { type: "boolean" } } });
    if (values.help) console.log(usage);
    else {
      if (Object.keys(options).some(key => !values[key])) throw new Error(usage);
      const result = await captureSet(values);
      console.log(`Saved ${result.recordings.length} clips and ${result.pairs.length} pairs to ${basename(values.out)}`);
    }
  } catch (err) { console.error(err.message); process.exitCode = 1; }
}
