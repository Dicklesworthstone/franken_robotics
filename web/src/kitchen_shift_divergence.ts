/**
 * The world-versus-planar divergence table of one meal-shift scenario (`kitchen/shift_divergence.ts`):
 *   bun src/kitchen_shift_divergence.ts <planar.jsonl> <world.jsonl> [--bands bands.json] [--title T] [--out PREFIX]
 * Both logs come from `kitchen_service_mechanics.ts --record` (the world one with `--physics world`). `--bands` accepts
 * shift_screen's analysis.json or bands by output key (`duration`, `staffedCook`, `job:<id>`, ...). Prints Markdown; with `--out`, also
 * writes PREFIX.md and PREFIX.json.
 */
import { writeFileSync } from "node:fs";
import { parseArgs } from "node:util";
import { comparisonBands, divergenceInputs, divergenceMarkdown, divergenceTable } from "./kitchen/shift_divergence";

const { values, positionals } = parseArgs({ allowPositionals: true,
  options: {
    bands: { type: "string" },
    title: { type: "string" },
    out: { type: "string" },
    "same-physics": { type: "boolean", default: false },
    labels: { type: "string" },
  } });
if (positionals.length !== 2) {
  console.error("usage: bun src/kitchen_shift_divergence.ts <baseline.jsonl> <candidate.jsonl> [--bands bands.json] [--title T] [--out PREFIX] [--same-physics] [--labels a,b]");
  process.exit(2);
}
const labels: [string, string] = values.labels
  ? (() => {
    const parts = values.labels.split(",").map((s) => s.trim());
    if (parts.length !== 2 || !parts[0] || !parts[1]) throw new Error("--labels expects two comma-separated names");
    return [parts[0], parts[1]];
  })()
  : ["planar", "world"];
const planar = divergenceInputs(await Bun.file(positionals[0]!).text());
const world = divergenceInputs(await Bun.file(positionals[1]!).text());
const bands = comparisonBands(planar, world, values.bands ? await Bun.file(values.bands).json() : undefined,
  { samePhysics: values["same-physics"] });
const rows = divergenceTable(planar, world, bands);
const md = divergenceMarkdown(values.title ?? "World against planar physics", planar, world, rows, labels);
console.log(md);
if (values.out) {
  writeFileSync(values.out + ".md", md);
  writeFileSync(values.out + ".json", JSON.stringify({ planar: positionals[0], world: positionals[1], planarDigest: planar.digest,
    worldDigest: world.digest, bands: values.bands, rows }, null, 1) + "\n");
}
