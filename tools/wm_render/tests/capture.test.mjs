import assert from "node:assert/strict";
import { execFile, execFileSync } from "node:child_process";
import { createHash } from "node:crypto";
import { createReadStream } from "node:fs";
import { mkdtemp, readFile, rm, stat } from "node:fs/promises";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { fileURLToPath } from "node:url";
import { promisify } from "node:util";
import test from "node:test";
import { captureSet, expandNuisancePairs } from "../capture.mjs";

const plan = fileURLToPath(new URL("../../../fixtures/wm/renderset/crossing.pairs.json", import.meta.url));
const clip = JSON.parse(await readFile(new URL("../../../fixtures/wm/renderset/crossing.preview.json", import.meta.url)));
const spec = JSON.parse(await readFile(plan));
const sha = data => createHash("sha256").update(data).digest("hex");

test("nuisance interventions preserve every label and alter exactly one frozen appearance input", () => {
  const [base, ...variants] = expandNuisancePairs(spec, clip);
  assert.deepEqual(base.clip, clip);
  for (const { clip: changed, factor } of variants) {
    assert.deepEqual({ ...changed, appearance: clip.appearance }, clip);
    assert.deepEqual(Object.keys(clip.appearance).filter(k => changed.appearance[k] !== clip.appearance[k]), [factor]);
  }
  for (const variants of [
    [{ ...spec.variants[0], id: "../x" }], [{ ...spec.variants[0], value: clip.appearance.fog_density }],
    [{ ...spec.variants[0], factor: "camera" }], [spec.variants[0], spec.variants[0]],
    [{ ...spec.variants[0], frames: [] }], [{ ...spec.variants[1], value: clip.appearance.actor_skin.toUpperCase() }],
  ]) assert.throws(() => expandNuisancePairs({ variants }, clip));
});

test("a mismatched binary pin stops before the clip or browser is loaded", async () => {
  await assert.rejects(captureSet({ binary: plan, sha256: "0".repeat(64) }), /SHA-256/);
});

test("CLI records both pairs and replays every base frame in a new browser", {
  skip: !(process.env.RENDERSET_CHROMIUM && process.env.THREE_R186_DIR) && "set RENDERSET_CHROMIUM and THREE_R186_DIR",
  timeout: 90000,
}, async t => {
  const work = await mkdtemp(join(tmpdir(), "frob-capture-test-"));
  t.after(() => rm(work, { recursive: true, force: true }));
  const binary = process.env.RENDERSET_CHROMIUM, out = join(work, "pairs");
  const hash = createHash("sha256");
  for await (const bytes of createReadStream(binary)) hash.update(bytes);
  const pin = hash.digest("hex");
  const args = [fileURLToPath(new URL("../capture.mjs", import.meta.url)), "--plan", plan, "--binary", binary,
    "--sha256", pin, "--three", process.env.THREE_R186_DIR, "--out", out];
  await promisify(execFile)(process.execPath, args);
  const report = JSON.parse(await readFile(join(out, "capture.json")));
  assert.equal(report.browser.binary_sha256, pin);
  assert.equal(report.plan_sha256, sha(await readFile(plan)));
  assert.equal(report.capture_admitted, false);
  assert.equal(report.bytes_reproducible_same_host, true);
  const actual = [];
  for (const item of report.recordings) {
    const path = join(out, item.archive);
    assert.equal(item.archive_sha256, sha(await readFile(path)));
    const member = name => execFileSync("tar", ["-xOf", path, name]);
    const manifest = JSON.parse(member("manifest.json"));
    const labels = JSON.parse(member("clip.json"));
    assert.deepEqual(labels.frames, clip.frames);
    assert.equal(item.clip_sha256, sha(member("clip.json")));
    const hashes = manifest.frames.map(f => sha(member(f.path)));
    assert.deepEqual(hashes, manifest.frames.map(f => f.sha256));
    actual.push(hashes);
  }
  assert.deepEqual(actual[0], report.repeated_base_frames);
  assert.equal(report.pairs.length, 2);
  for (const [i, pair] of report.pairs.entries()) {
    const different = actual[0].map((hash, k) => hash !== actual[i + 1][k] ? k : -1).filter(k => k >= 0);
    assert.deepEqual(pair.different_png_frames, different);
    assert.deepEqual(different, [0, 1, 2, 3]);
  }
  // A previously published capture stays intact when the command is retried.
  await assert.rejects(promisify(execFile)(process.execPath, args), /EEXIST/);
  assert.ok((await stat(join(out, "base.tar"))).isFile());
});
