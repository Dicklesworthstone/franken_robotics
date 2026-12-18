/** Print headless meal-shift reports. With --duty-log-dir add the measured and modeled load per joint.
 * --drivetrain-replay reads the optional --nocapture output of tests/actuator_duty.rs for that trace. */
import { basename } from "node:path";
import { parseArgs } from "node:util";
import { dutyMarkdown, readDuty } from "./kitchen/actuator_duty";
import { shiftReportMarkdown, summarizeShift } from "./kitchen/shift_report";

const { positionals: paths, values } = parseArgs({ allowPositionals: true, options: {
  "duty-log-dir": { type: "string" }, "drivetrain-replay": { type: "string" },
} });
const dir = values["duty-log-dir"], replay = values["drivetrain-replay"];
if (!paths.length || dir === "" || replay === "" || (dir && paths.length !== 1) || (replay && !dir)) {
  console.error("usage: bun src/kitchen_shift_report.ts [--duty-log-dir DIR [--drivetrain-replay FILE]] <shift log .jsonl>...");
  process.exit(2);
}
for (const path of paths) {
  const err = path.endsWith(".jsonl") ? Bun.file(path.slice(0, -6) + ".stderr.log") : undefined;
  const stderr = err && await err.exists() ? await err.text() : "";
  const summary = summarizeShift(await Bun.file(path).text(), stderr);
  const duty = dir ? dutyMarkdown(summary, await readDuty(dir, summary), replay && await Bun.file(replay).text()) : "";
  console.log(shiftReportMarkdown(basename(path, ".jsonl"), summary, duty));
}
