/** Print the Markdown report of headless meal-shift logs: `bun src/kitchen_shift_report.ts <log.jsonl>...`. */
import { basename } from "node:path";
import { shiftReportMarkdown, summarizeShift } from "./kitchen/shift_report";

const paths = process.argv.slice(2);
if (!paths.length) {
  console.error("usage: bun src/kitchen_shift_report.ts <shift log .jsonl>...");
  process.exit(2);
}
for (const path of paths) {
  const err = path.endsWith(".jsonl") ? Bun.file(path.slice(0, -6) + ".stderr.log") : undefined;
  const stderr = err && await err.exists() ? await err.text() : "";
  console.log(shiftReportMarkdown(basename(path, ".jsonl"), summarizeShift(await Bun.file(path).text(), stderr)));
}
