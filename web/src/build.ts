import { blurbs } from "./blurbs";
import { cpSync, existsSync, mkdirSync, mkdtempSync, readdirSync, readFileSync, renameSync, statSync, writeFileSync } from "node:fs";
import { dirname, join, resolve } from "node:path";
import { parseArgs } from "node:util";
import { home, homeNav } from "./home";
import { kitchenPage, patrolPage } from "./kitchen/page";
import { BADAS_COMPACT } from "./kitchen/weighted_camera";
import { origin, shell, type Shell } from "./layout";
import { bytes, codeUnder, definitions, entries, ref, render, version, words } from "./plan";
import { library, missing, reader, readerDock, search } from "./reader";

const root = resolve(import.meta.dir, "..");
const registry = Bun.TOML.parse(readFileSync(join(root, "../registries/gates.toml"), "utf8"));
if (!("gate" in registry) || !Array.isArray(registry.gate) || !registry.gate.length) throw Error("Missing gate register");
const { values } = parseArgs({ options: { "fresh-out": { type: "string" } } });
const fresh = values["fresh-out"] !== undefined;
if (fresh && !values["fresh-out"]) throw new Error("--fresh-out needs a new output directory");
const destination = values["fresh-out"] ? resolve(values["fresh-out"]) : join(root, "out");
if (fresh && existsSync(destination)) throw new Error("--fresh-out needs a new output directory");
// Each builder owns a new directory on the destination filesystem. Never clear
// a preview being served, even if the next cache download fails half way through.
const staging = fresh ? dirname(destination) : join(root, ".wrangler");
mkdirSync(staging, { recursive: true });
const out = mkdtempSync(join(staging, ".kitchen-build-"));
function treeBytes(dir: string): number {
  return readdirSync(dir, { withFileTypes: true }).reduce((total, file) => {
    const path = join(dir, file.name);
    return total + (file.isDirectory() ? treeBytes(path) : statSync(path).size);
  }, 0);
}
// Allow for the rendered plan, its download and search index, fonts, JS and
// filesystem metadata in addition to the actual source asset trees.
const siteBytes = treeBytes(join(root, "static")) + treeBytes(join(root, "media")) + 6 * bytes.length + 16 * 1024 ** 2;
const { installBrowserCheckpoint, installQuantizedCheckpoint } = await import(resolve(root, "../tools/kitchen_demo/package_browser_checkpoint.mjs"));
const checkpoint = await installBrowserCheckpoint({
  siteRoot: out, siteBytes, runtimeDir: join(root, "node_modules/onnxruntime-web"), nobleDir: join(root, "node_modules/@noble/hashes"),
});
console.log(JSON.stringify({step: "checkpoint-installed", ...checkpoint}));
const compact = await installQuantizedCheckpoint({siteRoot: out, siteBytes, model: BADAS_COMPACT});
console.log(JSON.stringify({step: "compact-checkpoint-installed", ...compact}));

function emit(path: string, data: string | Uint8Array) {
  const dest = join(out, path);
  mkdirSync(dirname(dest), { recursive: true });
  writeFileSync(dest, data);
}
const hash = (data: string | Uint8Array) => Bun.hash(data).toString(16).padStart(16, "0").slice(0, 10);
const versions = new Map<string, string>();
/** A static file's address, with its content hash so that a deploy never mixes two versions. */
function asset(file: string) {
  if (!versions.has(file)) versions.set(file, `${file}?v=${hash(readFileSync(join(root, "static", file)))}`);
  return versions.get(file)!;
}

/* ---------- Scripts ---------- */
const bundle = await Bun.build({
  entrypoints: [join(root, "src/client/home.ts")],
  target: "browser",
  format: "esm",
  splitting: true,
  minify: true,
  naming: { entry: "[name]-[hash].[ext]", chunk: "[name]-[hash].[ext]" },
});
if (!bundle.success) throw new AggregateError(bundle.logs, "The figures did not bundle");
let client = "";
for (const file of bundle.outputs) {
  const path = `/assets/${file.path.replace(/^\.?\//, "")}`;
  if (file.kind === "entry-point") client = path;
  emit(path, new Uint8Array(await file.arrayBuffer()));
}

// FrankenSim's kitchen world steps on its own thread. A module worker has no import map, so this bundle carries
// everything it imports (it uses no three.js).
const worldWorker = await Bun.build({
  entrypoints: [join(root, "src/kitchen/world_worker.ts")],
  target: "browser",
  format: "esm",
  minify: true,
  external: ["/kitchen/*"],
  naming: { entry: "[name]-[hash].[ext]" },
});
if (!worldWorker.success) throw new AggregateError(worldWorker.logs, "The kitchen world worker did not bundle");
const worldWorkerFile = worldWorker.outputs.find((f) => f.kind === "entry-point")!;
const worldWorkerPath = `/kitchen/${worldWorkerFile.path.replace(/^\.?\//, "")}`;
emit(worldWorkerPath, new Uint8Array(await worldWorkerFile.arrayBuffer()));

const kitchenBundle = await Bun.build({
  entrypoints: [join(root, "src/kitchen/app.ts")],
  target: "browser",
  format: "esm",
  minify: true,
  external: ["three", "three/*", "/kitchen/*"],
  naming: { entry: "[name]-[hash].[ext]", chunk: "[name]-[hash].[ext]" },
  define: { __KITCHEN_WORLD_WORKER__: JSON.stringify(worldWorkerPath) },
});
if (!kitchenBundle.success) throw new AggregateError(kitchenBundle.logs, "The kitchen app did not bundle");
let kitchenScript = "";
for (const file of kitchenBundle.outputs) {
  const path = `/kitchen/${file.path.replace(/^\.?\//, "")}`;
  if (file.kind === "entry-point") kitchenScript = path;
  emit(path, new Uint8Array(await file.arrayBuffer()));
}

// A separate entry keeps the floor plan usable even when the 3D module
// graph, WebGL or the native solver cannot start. No import map required.
const patrol = await Bun.build({
  entrypoints: [join(root, "src/kitchen/patrol_view.ts")],
  target: "browser",
  format: "esm",
  minify: true,
  naming: { entry: "[name]-[hash].[ext]" },
});
if (!patrol.success) throw new AggregateError(patrol.logs, "The kitchen patrol did not bundle");
const patrolScript = patrol.outputs.find(file => file.kind === "entry-point")!;
const patrolPath = `/kitchen/${patrolScript.path.replace(/^\.?\//, "")}`;
emit(patrolPath, new Uint8Array(await patrolScript.arrayBuffer()));

/* ---------- Pages ---------- */
/** A page's share card, drawn by `bun run stills`. A page without one yet shows the home card. */
function share(id: string, alt: string): Shell["share"] {
  const file = (name: string) => {
    const path = `/media/share/${name}.jpg`;
    const disk = join(root, path);
    return existsSync(disk) ? `${path}?v=${hash(readFileSync(disk))}` : undefined;
  };
  const home = {
    src: file("home")!,
    wide: file("home-wide"),
    alt: "A dark hall of robots facing a lit doorway. Those that fit it glow; the rest are dark. Headline: Name the job. Get every robot that can do it.",
  };
  if (id === "home") return home;
  const src = file(id);
  return src ? { src, alt } : home;
}
const page = (o: Omit<Shell, "version">) =>
  emit(`${o.path}index.html`, shell({ ...o, version: asset }));
const round = (v: number) => (Math.round(v / 1000) * 1000).toLocaleString("en-US");
// The class is set before the first paint, so that content waits for its entrance only where scripts run.
const picker = await Bun.build({
  entrypoints: [join(root, "src/client/stage-picker.ts")], target: "browser", format: "iife", minify: true,
});
if (!picker.success) throw new AggregateError(picker.logs, "The catalog controls did not bundle");
const pickerScript = (await picker.outputs[0]!.text()).replace(/<\/script/gi, "<\\/script");
const js = `<script>document.documentElement.classList.add("js");${pickerScript}</script>`;
page({
  path: "/",
  share: share("home", ""),
  title: "FrankenRobotics · Every robot that can do the job",
  description:
    "A robotics lab for AI agents. Describe a mission and get every robot that can do it, why the others fail, and a build packet for the one you pick.",
  body: home({
    ref, session: codeUnder("32.16", 1), sections: entries.length - 1, words: round(words),
    gates: registry.gate,
  }),
  nav: homeNav,
  head: `${js}<link rel="stylesheet" href="${asset("/home.css")}"><link rel="modulepreload" href="${client}"><script type="module" src="${client}" onerror="document.documentElement.classList.remove('js')"></script>`,
});
for (const entry of entries) {
  const { html, used } = render(entry);
  const cards: Record<string, [string, string]> = {};
  for (const id of used) {
    const d = definitions.get(id)!;
    cards[id] = [d.entry.label, d.text];
  }
  emit(`${entry.url}definitions.json`, JSON.stringify(cards));
  page({
    path: entry.url,
    share: share(entry.id, `${entry.label}, ${entry.title}. A robot stands on a dark grid beside the section's name.`),
    title: `${entry.label} · ${entry.title}`,
    description: blurbs[entry.id] ?? (entry.summary || undefined),
    body: reader(entry, html),
    dock: readerDock(entry),
    head: js,
    solid: true,
  });
}
page({ path: "/plan/", share: share("library", "Every section of the plan, over a field of walking robots."), title: "Plan library", body: library(), head: js, solid: true });
page({ path: "/search/", share: share("search", "Find anything in the plan, over a cutaway apartment."), title: "Search the plan", body: search, head: js, solid: true });
emit(
  "kitchen/index.html",
  kitchenPage({
    appScript: kitchenScript,
    asset,
    share: share("kitchen", "Live 3D commissary catering kitchen simulation rendered in FrankenThreeD with closed-loop SE(3) Lie control and onboard pseudo-video."),
  }),
);
emit("kitchen/patrol/index.html", patrolPage(patrolPath, share("kitchen", "The commissary kitchen from above.")));
emit("404.html", shell({ path: "/404/", share: share("home", ""), title: "Page not found", body: missing, head: js, solid: true, version: asset }));

/* ---------- Files ---------- */
emit("plan.md", bytes);
// What the search palette can jump to without reading the index.
const NUMBERED = /^(\d+(?:\.\d+)+|[A-O]\.\d+(?:\.\d+)*|C-\d+)\.?\s+(.+)$/;
const jumps = entries.flatMap((e) => [
  [e.label, e.title, e.url],
  ...e.sub.flatMap((s) => {
    const m = s.title.match(NUMBERED);
    return m ? [[/^\d/.test(m[1]!) ? `§${m[1]}` : m[1]!, m[2]!, `${e.url}#${s.id}`]] : [];
  }),
]);
emit("jump.json", JSON.stringify({ sections: jumps, ids: Object.fromEntries([...definitions].map(([id, d]) => [id, d.href])) }));
cpSync(join(root, "static"), out, { recursive: true });
// The still from the first site is kept in the repository and no longer published.
cpSync(join(root, "media"), join(out, "media"), {
  recursive: true,
  filter: (from) => !/quadruped\.webp$|manifest\.json$/.test(from),
});
for (const [font, pkg, file] of [
  ["inter-latin", "inter", "inter-latin-opsz-normal"],
  ["inter-greek", "inter", "inter-greek-opsz-normal"],
  ["mono-latin", "jetbrains-mono", "jetbrains-mono-latin-wght-normal"],
  ["mono-greek", "jetbrains-mono", "jetbrains-mono-greek-wght-normal"],
] as const) {
  const dir = join(root, "node_modules/@fontsource-variable", pkg);
  emit(`fonts/${font}.woff2`, readFileSync(join(dir, "files", `${file}.woff2`)));
  if (!existsSync(join(out, `fonts/${pkg}-license.txt`))) emit(`fonts/${pkg}-license.txt`, readFileSync(join(dir, "LICENSE")));
}
emit(
  "sitemap.xml",
  `<?xml version="1.0" encoding="UTF-8"?><urlset xmlns="http://www.sitemaps.org/schemas/sitemap/0.9">${[
    "/",
    "/kitchen/",
    "/plan/",
    "/search/",
    ...entries.map((e) => e.url),
  ]
    .map((p) => `<url><loc>${origin}${p}</loc></url>`)
    .join("")}</urlset>`,
);
emit("robots.txt", `User-agent: *\nAllow: /\nSitemap: ${origin}/sitemap.xml\n`);
// Read by hosts that take a headers file; everything under these paths has a hash in its name.
emit("_headers", "/assets/*\n  Cache-Control: public, max-age=31536000, immutable\n/fonts/*\n  Cache-Control: public, max-age=31536000, immutable\n/kitchen/badas/*\n  Cache-Control: public, max-age=31536000, immutable\n");
const previous = out + ".previous";
if (!fresh && existsSync(destination)) renameSync(destination, previous);
try {
  renameSync(out, destination);
} catch (error) {
  if (!existsSync(destination) && existsSync(previous)) renameSync(previous, destination);
  throw error;
}
console.log(
  `Built plan ${version}: ${entries.length} reader entries, ${definitions.size} linked identifiers, ${bytes.length} Markdown bytes.`,
);
