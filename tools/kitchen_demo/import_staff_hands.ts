/** Bake the actual kitchen-web hand surfaces and grasp angles for headless and browser physics. */
import { createRequire } from "node:module";
import { resolve, sep } from "node:path";
const web = resolve(import.meta.dir, "../../web"), root = resolve(web, "static");
const { chromium } = createRequire(resolve(web, "package.json"))("playwright-core");
const build = await Bun.build({
  entrypoints: [resolve(web, "src/kitchen/staff_skin.ts")],
  target: "browser",
  format: "esm",
  external: ["three", "three/*"],
});
if (!build.success) throw new AggregateError(build.logs);
const modules = new Map(build.outputs.map((x) => [x.path.replace(/^\./, ""), x]));
const html = '<link rel="icon" href="data:,"><script type="importmap">' + JSON.stringify({
  imports: {
    three: "/kitchen/vendor/three/build/three.module.js",
    "three/addons/": "/kitchen/vendor/three/examples/jsm/",
    "three/examples/jsm/": "/kitchen/vendor/three/examples/jsm/",
  },
}) + "</script>";
const server = Bun.serve({
  hostname: "127.0.0.1",
  port: 0,
  async fetch(req) {
    const name = new URL(req.url).pathname;
    if (name === "/") return new Response(html, { headers: { "content-type": "text/html" } });
    if (name === "/kitchen/vendor/three/examples/jsm/math/ConvexHull.js") {
      return new Response(Bun.file(resolve(web, "node_modules/three/examples/jsm/math/ConvexHull.js")), {
        headers: { "content-type": "text/javascript" },
      });
    }
    if (modules.has(name)) {
      return new Response(modules.get(name), { headers: { "content-type": "text/javascript" } });
    }
    const path = resolve(root, "." + name), file = Bun.file(path);
    if (!path.startsWith(root + sep) || !await file.exists()) return new Response(null, { status: 404 });
    return new Response(file);
  },
});
let browser;
try {
  browser = await chromium.launch({ channel: "chrome", headless: true });
  const page = await browser.newPage();
  await page.goto(server.url.href);
  const models = await page.evaluate(async () => {
    const { loadStaffSkins, measureStaffHands } = await import("/staff_skin.js");
    const { ConvexHull } = await import("three/addons/math/ConvexHull.js");
    const base = "/kitchen/staff/";
    const { rigs } = await (await fetch(base + "staff_rig_manifest.json")).json();
    const out = [];
    for (const preset of ["p05", "p50", "p95"]) {
      const [[, skin]] = await loadStaffSkins(base, [rigs[preset]]);
      out.push([preset, measureStaffHands(skin, ConvexHull)]);
    }
    return Object.fromEntries(out);
  });
  const out = resolve(root, "kitchen/staff/hand_contacts.json");
  await Bun.write(
    out,
    JSON.stringify(models, (_key, v) => typeof v === "number" ? Number(v.toFixed(8)) : v) + "\n",
  );
  console.log(out);
} finally {
  await browser?.close();
  await server.stop(true);
}
