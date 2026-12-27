/**
 * Coplanar audit of the running kitchen: every pair of surfaces whose faces are parallel, overlap and lie close
 * enough that one of the kitchen's cameras cannot keep them apart in its depth buffer, sampled across the whole
 * simulation. The geometry and the depth-precision model are in `web/src/kitchen/coplanar_audit.ts`.
 *
 * It loads a built site in headless Chrome and, with the simulation paused at each sample, reads every visible
 * mesh's world-space triangles (skinned meshes posed on the CPU as the GPU poses them, instanced meshes per
 * instance, material groups apart) and render state. Samples cover:
 * - the opening service run, then the run as it goes on (robots, cooks, carried cookware moving);
 * - every scenario `setScenario` offers, and all hazards switched on (doors held open, spill, rolling rack);
 * - every fitted fixture's doors and lids swept through their range (closed, half, open), through a
 *   measurement-only hook the audit's own server adds to `/kitchen/equipment.mjs`;
 * - optionally the FrankenThreeD route's scene graph (`--routes webgl2,webgpu`).
 *
 * Pairs are merged across samples by surface, keeping the worst. The JSON report groups them by owner (fixture,
 * robot, staff, meal, guide, props, hazard) and class (`VISIBLE`, `same-look`, `unviewable`, `resolved`,
 * `blended`, `hidden`). The command exits 1 if any pair is `VISIBLE`.
 *
 *   cd web && bun run build
 *   bun ../tools/kitchen_demo/coplanar_audit.ts out --report /tmp/coplanar.json
 *   options: --samples N (per phase, default 3)  --interval S (seconds of simulation between samples, default 8)
 *            --routes webgl2[,webgpu]  --no-doors  --quick (opening sample only)
 *            --depth standard|log|reversed  --near-scale K  (what-if depth precision; default: as the app renders)
 */
import { readFileSync, statSync, writeFileSync } from "node:fs";
import { join, resolve } from "node:path";
import { chromium } from "playwright-core";

const args = process.argv.slice(2);
const out = args.find((a, i) => !a.startsWith("--") && !isOptionValue(i));
function isOptionValue(i: number) {
  return i > 0 && ["--report", "--samples", "--interval", "--routes", "--depth", "--near-scale"].includes(args[i - 1]!);
}
const option = (name: string, fallback: string) => {
  const i = args.indexOf(name);
  return i >= 0 && args[i + 1] ? args[i + 1]! : fallback;
};
if (!out) {
  console.error("usage: bun tools/kitchen_demo/coplanar_audit.ts <site out dir> [--report file] [--samples N] " +
    "[--interval S] [--routes webgl2,webgpu] [--no-doors] [--quick]");
  process.exit(2);
}
const reportPath = option("--report", "coplanar_audit.json");
const samplesPerPhase = Number(option("--samples", "3"));
const intervalS = Number(option("--interval", "8"));
const routes = option("--routes", "webgl2").split(",");
const sweepDoors = !args.includes("--no-doors");
const quick = args.includes("--quick");
// What-if depth precision (the app renders `standard` with a fixed 0.18 m near plane today).
const depth = option("--depth", "standard");
const nearScale = Number(option("--near-scale", "0"));

// The geometry core, transpiled for the page and published as one global.
const corePath = resolve(import.meta.dir, "../../web/src/kitchen/coplanar_audit.ts");
const coreJs = new Bun.Transpiler({ loader: "ts" }).transformSync(readFileSync(corePath, "utf8"))
  .replace(/^export /gm, "");
const coreScript = `(() => { ${coreJs}
globalThis.__coplanarAudit = { findPlanePairs, classifyPair, SolidIndex, isClosedOutward, kitchenCameras,
  requiredSeparationM }; })();`;

const server = Bun.serve({
  port: 0,
  hostname: "127.0.0.1",
  async fetch(req) {
    const pathname = decodeURIComponent(new URL(req.url).pathname);
    const root = resolve(out);
    let path = resolve(join(root, pathname));
    if (path !== root && !path.startsWith(root + "/")) return new Response("Not found", { status: 404 });
    if (statSync(path, { throwIfNoEntry: false })?.isDirectory()) path = join(path, "index.html");
    if (!statSync(path, { throwIfNoEntry: false })?.isFile()) return new Response("Not found", { status: 404 });
    if (pathname === "/kitchen/equipment.mjs") {
      // Measurement only: keep the fitted fixtures' handle so the audit can sweep their doors and lids.
      const src = (await Bun.file(path).text()).replace(
        "export function createEquipmentTwin(",
        "function auditedCreateEquipmentTwin(",
      );
      return new Response(
        `${src}\nexport function createEquipmentTwin(...a) {\n  const twin = auditedCreateEquipmentTwin(...a);\n` +
          `  (globalThis.__kitchenAudit ??= {}).equipment = twin;\n  return twin;\n}\n`,
        { headers: { "content-type": "text/javascript" } },
      );
    }
    return new Response(Bun.file(path));
  },
});

/** Runs in the page: extract the scene, find and classify pairs. Returns plain data. */
function sampleInPage(input: { label: string; doors: (number | null)[]; maxSeparationM: number; depth: string; nearScale: number }) {
  const g = globalThis as any;
  const audit = g.__coplanarAudit;
  const scene = g.__scenes__.filter((s: any) => s.isScene)
    .sort((a: any, b: any) => count(b) - count(a))[0];
  function count(o: any) {
    let n = 0;
    o.traverse(() => n++);
    return n;
  }
  const shell = { width: 15.24, depth: 19.507, height: 3.658 };
  const cameras = audit.kitchenCameras(Math.hypot(shell.width, shell.depth, shell.height), 70,
    { depth: input.depth, mainNearScale: input.nearScale });
  const closedCache: WeakMap<object, boolean> = (g.__auditClosed ??= new WeakMap());
  const visibleChain = (o: any) => {
    for (let a = o; a; a = a.parent) if (!a.visible) return false;
    return true;
  };
  const path = (o: any) => {
    const names: string[] = [];
    for (let a = o; a && !a.isScene; a = a.parent) names.push(a.name || a.type);
    return names.reverse().join("/");
  };
  const owner = (p: string, layers: number) => {
    if (layers & 2) return "guide";
    if (/robot_/.test(p)) return "robot";
    if (/Family service|Meal cargo|meal|cookware|ladle|stockpot|kettle pan|hotel pan/i.test(p)) return "meal";
    if (/staff[:-]|MakeHuman/i.test(p)) return "staff";
    if (/commissary_rich_props/.test(p)) return "props";
    if (/wet-floor|hazard/.test(p)) return "hazard";
    if (/^Scene\/|kitchen-web equipment|Static kitchen surfaces/.test(p)) return "fixture";
    return "other";
  };
  const results: any[] = [];
  const equipment = g.__kitchenAudit?.equipment;
  for (const door of input.doors) {
    if (door !== null && equipment) {
      for (const item of equipment.fixtures.values()) {
        item.built?.hooks?.open?.(door);
        for (const joint of item.moving ?? []) joint.follow?.();
      }
    }
    scene.updateMatrixWorld(true);
    const positions: number[] = [];
    const surface: number[] = [];
    const metas: any[] = [];
    const ranges: { start: number; end: number; closed: boolean }[] = [];
    let skipped = 0;
    scene.traverse((o: any) => {
      if (!(o.isMesh || o.isInstancedMesh) || !visibleChain(o) || !o.geometry?.attributes?.position) return;
      const geo = o.geometry, pos = geo.attributes.position, idx = geo.index;
      const triCount = (idx ? idx.count : pos.count) / 3;
      const instances = o.isInstancedMesh ? o.count : 1;
      if (triCount * instances > 600_000) { skipped += triCount * instances; return; }
      let closed = closedCache.get(geo);
      if (closed === undefined) {
        closed = audit.isClosedOutward(pos.array, idx ? idx.array : null);
        closedCache.set(geo, closed);
      }
      const mats = Array.isArray(o.material) ? o.material : [o.material];
      const groups = geo.groups?.length ? geo.groups : [{ start: 0, count: idx ? idx.count : pos.count, materialIndex: 0 }];
      const m = new o.matrixWorld.constructor(), im = new o.matrixWorld.constructor();
      const sv = o.isSkinnedMesh ? new o.position.constructor() : null;
      const p = path(o);
      for (let k = 0; k < instances; k++) {
        m.copy(o.matrixWorld);
        if (o.isInstancedMesh) { o.getMatrixAt(k, im); m.multiply(im); }
        const e = m.elements;
        // A mirrored instance flips the winding: the triangles' facing follows the world-space winding below.
        for (const [gi, grp] of groups.entries()) {
          const mat = mats[grp.materialIndex ?? 0];
          if (!mat || mat.visible === false) continue;
          const sid = metas.length;
          const start = surface.length;
          metas.push({
            path: `${p}${o.isInstancedMesh ? `#${k}` : ""}${groups.length > 1 ? `[${gi}]` : ""}`,
            owner: owner(p, o.layers.mask),
            side: mat.side, transparent: !!mat.transparent, depthWrite: mat.depthWrite !== false,
            depthTest: mat.depthTest !== false,
            offsetFactor: mat.polygonOffset ? mat.polygonOffsetFactor : 0,
            offsetUnits: mat.polygonOffset ? mat.polygonOffsetUnits : 0,
            layers: o.layers.mask,
            look: `${mat.uuid}`,
            textured: !!(mat.map || mat.alphaMap || mat.normalMap),
            closed: closed && (groups.length === 1),
            material: `${mat.type}${mat.name ? ":" + mat.name : ""}#${mat.color?.getHexString?.() ?? ""}`,
          });
          const end = Math.min(grp.start + grp.count, idx ? idx.count : pos.count);
          for (let t = grp.start; t + 2 < end; t += 3) {
            for (let c = 0; c < 3; c++) {
              const i = idx ? idx.getX(t + c) : t + c;
              if (sv) o.getVertexPosition(i, sv);
              const x = sv ? sv.x : pos.getX(i), y = sv ? sv.y : pos.getY(i), z = sv ? sv.z : pos.getZ(i);
              positions.push(e[0] * x + e[4] * y + e[8] * z + e[12], e[1] * x + e[5] * y + e[9] * z + e[13],
                e[2] * x + e[6] * y + e[10] * z + e[14]);
            }
            surface.push(sid);
          }
          ranges.push({ start, end: surface.length, closed: metas[sid].closed });
        }
      }
    });
    const pairs = audit.findPlanePairs(positions, surface, {
      maxSeparationM: input.maxSeparationM, maxAngleDeg: 1, minAreaM2: 2e-7, cellM: 0.5,
    });
    const solids = new audit.SolidIndex(positions, ranges);
    const counts: Record<string, number> = {};
    const kept: any[] = [];
    for (const pair of pairs) {
      const c = audit.classifyPair(pair, metas, cameras, (pt: number[]) => solids.inside(pt));
      counts[c.class] = (counts[c.class] ?? 0) + 1;
      if (c.class === "hidden" || c.class === "blended") continue;
      const A = metas[c.a], B = metas[c.b];
      kept.push({
        class: c.class, camera: c.camera, sameFacing: c.sameFacing,
        separationMm: +(c.minSeparationM * 1000).toFixed(4), requiredMm: +(c.requiredM * 1000).toFixed(4),
        effectiveMm: +(c.effectiveM * 1000).toFixed(4), distanceM: +c.distanceM.toFixed(2),
        areaCm2: +(c.areaM2 * 1e4).toFixed(3), triangles: c.triangles,
        at: c.at.map((v: number) => +v.toFixed(3)), facing: c.facingA.map((v: number) => +v.toFixed(3)),
        a: { path: A.path, owner: A.owner, material: A.material, side: A.side, transparent: A.transparent,
          depthWrite: A.depthWrite, offset: [A.offsetFactor, A.offsetUnits], outer: c.outer === c.a },
        b: { path: B.path, owner: B.owner, material: B.material, side: B.side, transparent: B.transparent,
          depthWrite: B.depthWrite, offset: [B.offsetFactor, B.offsetUnits], outer: c.outer === c.b },
      });
    }
    results.push({ label: `${input.label}${door === null ? "" : ` doors=${door}`}`, triangles: surface.length,
      surfaces: metas.length, skippedTriangles: skipped, counts, pairs: kept });
  }
  return results;
}

const browser = await chromium.launch({
  channel: "chrome",
  headless: true,
  args: [
    ...(process.platform === "darwin" ? ["--use-gl=angle", "--use-angle=metal"] : []),
    "--enable-gpu", "--enable-unsafe-webgpu", "--ignore-gpu-blocklist",
  ],
});
const allSamples: any[] = [];
const maxSeparationM = 0.004;
try {
  for (const route of routes) {
    const page = await browser.newPage({ viewport: { width: 1440, height: 900 } });
    page.setDefaultTimeout(240_000);
    const errors: string[] = [];
    page.on("pageerror", (e) => errors.push(e.message));
    await page.addInitScript(() => {
      (window as any).__scenes__ = [];
      const hook = new EventTarget();
      hook.addEventListener("observe", (e: any) => (window as any).__scenes__.push(e.detail));
      (window as any).__THREE_DEVTOOLS__ = hook;
    });
    await page.addInitScript(coreScript);
    const query = route === "webgl2" ? "" : `?renderer=${route}`;
    await page.goto(`http://127.0.0.1:${server.port}/kitchen/${query}`);
    await page.waitForFunction(() => (window as any).__KITCHEN_DEMO__?.getStats?.().renderReady, undefined, { timeout: 240_000 });
    const paused = async (want: boolean) => {
      for (let i = 0; i < 200; i++) {
        const label = await page.locator("#pause-sim").textContent().catch(() => "");
        if (/resume/i.test(label ?? "") === want) return;
        await page.locator("#pause-sim").click({ timeout: 2000 }).catch(() => {});
        await page.waitForTimeout(150);
      }
      throw new Error(`Could not ${want ? "pause" : "resume"} the simulation`);
    };
    const sample = async (label: string, doors: (number | null)[] = [null]) => {
      await paused(true);
      await page.waitForTimeout(400);
      const t0 = performance.now();
      const results = await page.evaluate(sampleInPage, { label: `${route} ${label}`, doors, maxSeparationM, depth, nearScale });
      for (const r of results) {
        console.log(`${r.label}: ${r.triangles} triangles, ${r.surfaces} surfaces, ${JSON.stringify(r.counts)} ` +
          `(${((performance.now() - t0) / 1000 / results.length).toFixed(1)} s)`);
        allSamples.push(r);
      }
    };
    const run = async (seconds: number) => {
      await paused(false);
      await page.waitForTimeout(seconds * 1000);
    };
    // The opening service run, with every fitted door and lid swept.
    await sample("opening", sweepDoors && route === "webgl2" ? [null, 0, 0.5, 1] : [null]);
    if (!quick && route === "webgl2") {
      for (let s = 1; s <= samplesPerPhase; s++) {
        await run(intervalS);
        await sample(`service +${s * intervalS}s`);
      }
      const demo = "(window as any).__KITCHEN_DEMO__";
      // Every hazard on: doors held open, the spill, the rolling rack.
      for (const hazard of ["combi_door", "walkin_door", "wet_floor", "speedrack_aisle"]) {
        await page.evaluate(([h]) => (window as any).__KITCHEN_DEMO__.toggleHazard(h, true), [hazard]).catch(() => {});
      }
      await run(3);
      await sample("hazards on");
      for (const hazard of ["combi_door", "walkin_door", "wet_floor", "speedrack_aisle"]) {
        await page.evaluate(([h]) => (window as any).__KITCHEN_DEMO__.toggleHazard(h, false), [hazard]).catch(() => {});
      }
      for (const scenario of ["shift", "squeeze", "wet_skid", "blocked_aisle"]) {
        await page.evaluate((s) => (window as any).__KITCHEN_DEMO__.setScenario(s), scenario).catch((e) =>
          console.log(`scenario ${scenario}: ${e.message}`));
        for (let s = 1; s <= samplesPerPhase; s++) {
          await run(intervalS);
          await sample(`${scenario} +${s * intervalS}s`);
        }
      }
      void demo;
    }
    if (errors.length) console.log(`${route} page errors: ${JSON.stringify([...new Set(errors)].slice(0, 5))}`);
    await page.close();
  }
} finally {
  await browser.close();
  server.stop(true);
}

// Merge pairs across samples by surface pair and facing, keeping the worst (smallest effective margin).
const rank: Record<string, number> = { VISIBLE: 0, "same-look": 1, unviewable: 2, resolved: 3 };
const merged = new Map<string, any>();
for (const s of allSamples) {
  for (const p of s.pairs) {
    const [x, y] = [p.a.path, p.b.path].sort();
    const key = `${x}|${y}|${p.sameFacing}`;
    const prev = merged.get(key);
    const worse = !prev || rank[p.class]! < rank[prev.class]! ||
      (rank[p.class] === rank[prev.class] && p.effectiveMm - p.requiredMm < prev.effectiveMm - prev.requiredMm);
    if (worse) merged.set(key, { ...p, samples: [...(prev?.samples ?? []), s.label] });
    else prev.samples.push(s.label);
  }
}
const pairs = [...merged.values()].sort((p, q) => rank[p.class]! - rank[q.class]! || q.areaCm2 - p.areaCm2);
const byClass: Record<string, number> = {};
const visibleByOwner: Record<string, number> = {};
const band = (mm: number) => (mm < 0.1 ? "<0.1mm" : mm < 1 ? "0.1-1mm" : "1-4mm");
for (const p of pairs) {
  byClass[p.class] = (byClass[p.class] ?? 0) + 1;
  if (p.class !== "VISIBLE") continue;
  const owners = [p.a.owner, p.b.owner].sort().join(" × ");
  const k = `${owners} ${band(p.separationMm)}`;
  visibleByOwner[k] = (visibleByOwner[k] ?? 0) + 1;
}
writeFileSync(reportPath, JSON.stringify({
  site: resolve(out), routes, depth, nearScale, samples: allSamples.map(({ pairs: _p, ...rest }) => rest), byClass, visibleByOwner, pairs,
}, null, 1));
console.log(`\n${pairs.length} pairs across ${allSamples.length} samples: ${JSON.stringify(byClass)}`);
for (const [k, n] of Object.entries(visibleByOwner).sort((a, b) => b[1] - a[1])) console.log(`  VISIBLE ${String(n).padStart(4)}  ${k}`);
console.log(`report: ${reportPath}`);
process.exit(byClass.VISIBLE ? 1 : 0);
