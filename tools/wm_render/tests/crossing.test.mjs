import assert from "node:assert/strict";
import { execFileSync } from "node:child_process";
import { createHash } from "node:crypto";
import { createReadStream } from "node:fs";
import { mkdtemp, readFile, rm } from "node:fs/promises";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { fileURLToPath } from "node:url";
import test from "node:test";
import { verifyTtcPair } from "../crossing.mjs";
import { captureSet } from "../capture.mjs";

const fixture = name => fileURLToPath(new URL("../../../fixtures/wm/renderset/" + name, import.meta.url));
const [base, early] = await Promise.all([2, 1].map(async s => JSON.parse(await readFile(fixture("hazard-" + s + "s.preview.json")))));

test("independent crossing geometry distinguishes TTC, an offset miss, changed velocities, labels and scenery", () => {
  verifyTtcPair(base, early);
  const run = (breakPair, pattern) => {
    const broken = structuredClone(early);
    breakPair(broken);
    assert.throws(() => verifyTtcPair(base, broken), pattern);
  };
  run(c => c.frames.forEach(f => { f.actors[0].pose.y_m += 1; }), /do not meet/);
  run(c => c.frames.forEach(f => { f.actors[0].pose.y_m *= 2; }), /velocity changed/);
  run(c => { c.frames[1].actors[0].pose.y_m += 0.25; }, /nonlinear/);
  run(c => { c.frames[0].speed_mps = 14; }, /speed or TTC/);
  run(c => { c.frames[4].ttc_s = -1; }, /speed or TTC/);
  run(c => { c.camera.height_m = 2; }, /frozen factor/);
  run(c => { c.frames[0].pose.yaw_rad = Math.PI; }, /heading/);
  run(c => { c.frames[0].a_y_mps2 = 99; }, /unrelated frame/);
});

test("capture records a two-second to one-second TTC intervention with known crossing poses", {
  skip: !(process.env.RENDERSET_CHROMIUM && process.env.THREE_R186_DIR) && "set RENDERSET_CHROMIUM and THREE_R186_DIR",
  timeout: 90000,
}, async t => {
  const work = await mkdtemp(join(tmpdir(), "frob-ttc-pair-"));
  t.after(() => rm(work, { recursive: true, force: true }));
  const binary = process.env.RENDERSET_CHROMIUM, out = join(work, "hazards");
  const hash = createHash("sha256");
  for await (const bytes of createReadStream(binary)) hash.update(bytes);
  const report = await captureSet({ plan: fixture("hazard.pairs.json"), binary, sha256: hash.digest("hex"),
    three: process.env.THREE_R186_DIR, out });
  const [pair] = report.pairs;
  assert.deepEqual([pair.kind, pair.factor, pair.base_value, pair.variant_value], ["physics", "ttc", 2, 1]);
  assert.ok(pair.different_png_frames.includes(0));
  assert.ok(!pair.different_png_frames.includes(5)); // Both actors are behind the moving camera by 2.5 s.
  for (const [i, source] of [base, early].entries()) {
    const path = join(out, report.recordings[i].archive);
    const labels = JSON.parse(execFileSync("tar", ["-xOf", path, "clip.json"]));
    assert.deepEqual(labels, source);
    const hit = labels.frames.find(f => f.ttc_s === 0);
    assert.equal(hit.timestamp_ms, labels.factors.ttc * 1000);
    assert.equal(hit.pose.x_m, hit.actors[0].pose.x_m);
    assert.equal(hit.pose.y_m, hit.actors[0].pose.y_m);
    assert.equal(labels.frames.at(-1).ttc_s, null);
  }
});
