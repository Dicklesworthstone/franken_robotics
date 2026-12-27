/**
 * The world-versus-planar divergence table of one meal-shift scenario (`kitchen/shift_divergence.ts`):
 *   bun src/kitchen_shift_divergence.ts <planar.jsonl> <world.jsonl> [--bands bands.json] [--title T] [--out PREFIX]
 * Both logs come from `kitchen_service_mechanics.ts --record` (the world one with `--physics world`). `--bands` accepts
 * shift_screen's analysis.json or bands by output key (`duration`, `staffedCook`, `job:<id>`, ...). Prints Markdown; with `--out`, also
 * writes PREFIX.md and PREFIX.json.
 * Use --same-physics for authored vs Spot world logs. The table follows the bodies in the two receipts.
 */
import { writeFileSync } from "node:fs";
import { parseArgs } from "node:util";
import { comparisonBands, comparisonLabels, divergenceInputs, divergenceMarkdown, divergenceTable } from "./kitchen/shift_divergence";

const { values, positionals } = parseArgs({ allowPositionals: true,
  options: {
    bands: { type: "string" },
    title: { type: "string" },
    out: { type: "string" },
    "same-physics": { type: "boolean", default: false },
    labels: { type: "string" },
  } });
if (positionals.length !== 2 || values.bands === "" || values.out === "" || values.labels === "") {
  console.error("usage: bun src/kitchen_shift_divergence.ts <baseline.jsonl> <candidate.jsonl> [--bands bands.json] [--title T] [--out PREFIX] [--same-physics] [--labels a,b]");
  process.exit(2);
}
const planar = divergenceInputs(await Bun.file(positionals[0]!).text());
const world = divergenceInputs(await Bun.file(positionals[1]!).text());
const labels: [string, string] = values.labels
  ? (() => {
    const parts = values.labels.split(",").map((s) => s.trim());
    if (parts.length !== 2 || !parts[0] || !parts[1]) throw new Error("--labels expects two comma-separated names");
    return [parts[0], parts[1]];
  })()
  : comparisonLabels(planar, world);
const bands = comparisonBands(planar, world, values.bands ? await Bun.file(values.bands).json() : undefined,
  { samePhysics: values["same-physics"] });
const rows = divergenceTable(planar, world, bands);
const title = values["same-physics"] ? `${labels[1]} against ${labels[0]}` : "World against planar physics";
const md = divergenceMarkdown(values.title ?? title, planar, world, rows, labels);
console.log(md);
if (values.out) {
  writeFileSync(values.out + ".md", md);
  // The historical row keys stay stable. Preserve the physical meaning of each column even with --labels.
  const columns = [planar, world].map(({ physics, armDogBody, readDelayTicks, drivetrains }, i) => ({
    key: i === 0 ? "planar" : "world", label: labels[i], physics, armDogBody, readDelayTicks, drivetrains,
  }));
  writeFileSync(values.out + ".json", JSON.stringify({ planar: positionals[0], world: positionals[1], planarDigest: planar.digest,
    worldDigest: world.digest, columns, bands: values.bands, rows }, null, 1) + "\n");
}
