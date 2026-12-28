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
import { captureSet, expandPairs } from "../capture.mjs";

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

test("TTC misses and nonlinear motion cannot hide behind a translated origin", async () => {
  const plan = JSON.parse(await readFile(fixture("hazard.pairs.json")));
  for (const offset of [0, 1e12, -1e12]) {
    const [late, soon] = structuredClone([base, early]);
    for (const clip of [late, soon]) for (const frame of clip.frames) {
      for (const pose of [frame.pose, frame.actors[0].pose]) {
        pose.x_m += offset;
        pose.y_m -= offset;
      }
    }
    const expand = clip => expandPairs(plan, late, new Map([[plan.variants[0].clip, clip]]));
    assert.equal(expand(soon).length, 2);
    for (const coord of ["x_m", "y_m"]) {
      const miss = structuredClone(soon);
      for (const frame of miss.frames) frame.actors[0].pose[coord] += 0.5;
      assert.throws(() => expand(miss), /do not meet/);
      const jump = structuredClone(soon);
      jump.frames[1].actors[0].pose[coord] += 0.25;
      assert.throws(() => expand(jump), /nonlinear/);
    }
  }
});

test("TTC labels retain positive, zero and null states across the crossing", () => {
  for (const [index, value] of [[1, 0], [2, -1e-9], [2, 1e-9], [2, null], [3, 0]]) {
    const clip = structuredClone(early);
    clip.frames[index].ttc_s = value;
    assert.throws(() => verifyTtcPair(base, clip), /speed or TTC/);
  }
});

test("oblique crossings work in both axes and coordinates must be numbers", () => {
  const [late, soon] = structuredClone([base, early]);
  for (const clip of [late, soon]) for (const frame of clip.frames) {
    // Rotate both tracks and their headings together. Both axes now move.
    for (const pose of [frame.pose, frame.actors[0].pose]) {
      const { x_m: x, y_m: y } = pose;
      pose.x_m = 0.6 * x - 0.8 * y;
      pose.y_m = 0.8 * x + 0.6 * y;
      pose.yaw_rad += Math.atan2(0.8, 0.6);
    }
  }
  verifyTtcPair(late, soon);
  const wrongType = structuredClone(early);
  wrongType.frames[1].actors[0].pose.x_m = "15";
  assert.throws(() => verifyTtcPair(base, wrongType), /nonlinear/);
});

test("crossingMotion requires integer strictly increasing timestamp_ms values", () => {
  for (const bad of ["500", 500.4, null, 0]) {
    const clip = structuredClone(early);
    clip.frames[1].timestamp_ms = bad;
    if (bad === 0) clip.frames[1].time_s = 0.0004;
    assert.throws(() => verifyTtcPair(base, clip), /frame time/);
  }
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
