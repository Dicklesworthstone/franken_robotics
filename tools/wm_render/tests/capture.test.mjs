import assert from "node:assert/strict";
import { execFile, execFileSync } from "node:child_process";
import { createHash } from "node:crypto";
import { createReadStream, existsSync } from "node:fs";
import { mkdtemp, readdir, readFile, readlink, rm, stat, symlink, writeFile } from "node:fs/promises";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { fileURLToPath } from "node:url";
import { promisify } from "node:util";
import test from "node:test";
import {
  captureSet, expandNuisancePairs, parseAssetsToml, poolRgbaFeatures, renderU64, runCapture, runServeGym,
  verifyFrameReplays, verifyStaticPoseIdentity,
} from "../capture.mjs";
import {
  DEFAULT_LOCK_PATH, DEFAULT_REPO_ROOT, detectPlatform, parseBrowsersLock, resolveLockedBinary, resolveLockedNode,
} from "../../../viewer/build/browser.mjs";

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

test("asset registry keeps boolean refusals and rejects ambiguous approvals", async () => {
  const fixture = await readFile(new URL("../../../fixtures/wm/renderset/assets.toml", import.meta.url), "utf8");
  const assets = parseAssetsToml(fixture);
  assert.equal(assets.length, 4);
  assert.deepEqual(assets[0], { asset_id: "kit-road-plane", licence_id: "MIT", licence_admitted: true });
  assert.equal(assets[1].licence_id, "CC-BY-4.0");
  const base = '[[asset]] # first\nasset_id = "road#1" # label\nlicence_id = "MIT"\n';
  const row = base + 'licence_admitted = false # pending\n';
  assert.deepEqual(parseAssetsToml(row), [{ asset_id: "road#1", licence_id: "MIT", licence_admitted: false }]);
  for (const flag of ['"false"', '"true"', '0', '1', 'yes', 'true extra', 'false # text\nlicence_admitted = true'])
    assert.throws(() => parseAssetsToml(base + 'licence_admitted = ' + flag), /asset/);
  for (const doc of [base, row + row, row.replace('"road#1"', '""'), row.replace('"MIT"', '" "'),
    row.replace('asset_id', 'asset_name'), 'schema = "other"\n' + row])
    assert.throws(() => parseAssetsToml(doc), /asset/);
});

test("render seeds and timestamps stay exact across the int53 and u64 boundaries", () => {
  for (const field of ["seed", "timestamp_ms"]) {
    for (const value of [0, 1, Number.MAX_SAFE_INTEGER]) {
      assert.equal(renderU64(value, field), value);
      assert.equal(renderU64(String(value), field), value);
    }
    for (const value of ["9007199254740992", "9007199254740993", "18446744073709551615"])
      assert.equal(renderU64(value, field), value);
    for (const value of [2 ** 53, -1, 1.25, true, null, undefined, "", "01", " 2", "2 ", "+3", "-1", "1e3",
      "18446744073709551616", "123456789012345678901"])
      assert.throws(() => renderU64(value, field), new RegExp(field));
  }
});

test("frame replay rejects missing reads and a one-bit difference in either session", () => {
  const pixel = () => Buffer.from([94, 30, 107, 255]);
  const sample = () => ({ original: pixel(), repeated: pixel(), fresh: pixel() });
  assert.throws(() => verifyFrameReplays([]), /Missing frame replay/);
  for (const key of ["original", "repeated", "fresh"]) {
    assert.throws(() => verifyFrameReplays([sample(), { ...sample(), [key]: undefined }]), /Incomplete/);
  }
  const copied = sample();
  copied.repeated = copied.original;
  assert.throws(() => verifyFrameReplays([copied]), /Incomplete/);
  for (const key of ["repeated", "fresh"]) {
    const last = sample();
    last[key][2] ^= 1;
    assert.throws(() => verifyFrameReplays([sample(), last]),
      key === "repeated" ? /within the capture session/ : /across fresh browser sessions/);
  }
});

test("static identity checks every available double-speed frame, independent of clip order", () => {
  const make = (clip_id, speed_mps, length) => ({
    clip_id, family: "static",
    frames: Array.from({ length }, (_, k) => ({
      x_m: speed_mps * k / 8, y_m: 0, yaw_rad: 0, speed_mps, actors: [],
    })),
  });
  const slow = make("static_002", 4, 19), fast = make("static_000", 8, 11);
  const fastest = make("static_001", 16, 4), variant = make("changed", 8, 19);
  const clips = [fast, fastest, slow, variant];
  const grid = { clips, pairs: [{ kind: "nuisance", base_clip_id: slow.clip_id, variant_clip_id: "changed" }] };
  const reads = [];
  const read = (id, k) => {
    reads.push([id, k]);
    const frame = clips.find(c => c.clip_id === id).frames[k];
    return Buffer.from([frame.x_m * 8, 80, 90, 255]);
  };
  assert.equal(verifyStaticPoseIdentity(grid, read), true);
  assert.equal(reads.length, 2 * (10 + 4));
  assert.deepEqual(reads.slice(-2), [[slow.clip_id, 18], [fast.clip_id, 9]]);
  assert.ok(!reads.some(([id]) => id === "changed"));
  assert.throws(() => verifyStaticPoseIdentity(grid, (id, k) => {
    const rgba = read(id, k);
    if (id === fast.clip_id && k === 9) rgba[1] ^= 1;
    return rgba;
  }), /pose-identity RGBA/);
  fast.frames[9].x_m += 1;
  assert.throws(() => verifyStaticPoseIdentity(grid, read), /pose-identity labels/);
  for (const subset of [[], [slow], [slow, fastest], [make("a", 5, 2), make("b", 10, 2)]])
    assert.equal(verifyStaticPoseIdentity({ clips: subset }, () => assert.fail("no measurable pair")), false);
});

test("gym pooling keeps the exact requested dimension and ignores alpha", () => {
  const pixels = Buffer.from([255, 0, 0, 17, 0, 255, 255, 99]);
  assert.deepEqual(poolRgbaFeatures(pixels, 3), [0.5, 0.5, 0.5]);
  assert.deepEqual(poolRgbaFeatures(pixels, 7), [1, 0, 0, 0, 1, 1, 0]);
  for (const dim of [0, -3, false, true, "3", null, 1.5, 2 ** 22 - 1, 2 ** 32 + 1, Infinity, NaN])
    assert.throws(() => poolRgbaFeatures(pixels, dim), /feat_dim/);
});

const captureCli = fileURLToPath(new URL("../capture.mjs", import.meta.url));

test("serve-gym refuses invalid canvas sizes before starting the browser", async () => {
  // A scratch directory cannot be created inside a file.
  const env = { ...process.env, TMPDIR: captureCli };
  for (const dimensions of [["0", "64"], ["64", "32.5"], ["4294967392", "64"], ["", "32"], ["0x30", "16"]]) {
    await assert.rejects(promisify(execFile)(process.execPath,
      [captureCli, "serve-gym", "chromium", ...dimensions], { env, timeout: 15000 }),
      error => !error.stdout && /gym (width|height|dimensions)/.test(error.stderr));
  }
  for (const height of [true, "32", null, -16, Infinity, NaN, 2 ** 32])
    await assert.rejects(runServeGym({ height }), /gym (height|dimensions)/);
});

test("serve-gym leaves no scene behind on launch failure", async t => {
  const dir = await mkdtemp(join(tmpdir(), "frob-launch-test-"));
  t.after(() => rm(dir, { recursive: true, force: true }));
  await assert.rejects(promisify(execFile)(process.execPath, [captureCli, "serve-gym", "missing-browser"],
    { env: { ...process.env, TMPDIR: dir }, timeout: 15000 }), /missing-browser/);
  assert.deepEqual(await readdir(dir), []);
});

async function pinnedCapture() {
  const platform = detectPlatform();
  const lock = parseBrowsersLock(await readFile(DEFAULT_LOCK_PATH, "utf8"));
  const row = lock.browsers.find(entry => entry.name === "chromium" && entry.platform === platform);
  if (!row || row.status !== "available" || !existsSync(resolveLockedBinary(DEFAULT_REPO_ROOT, row))
      || !existsSync(resolveLockedNode(DEFAULT_REPO_ROOT, lock, platform))) {
    return {};
  }
  return { node: resolveLockedNode(DEFAULT_REPO_ROOT, lock, platform), row };
}

test("serve-gym and base replay refuse a clipped WebGL2 drawing buffer", { timeout: 140000 }, async t => {
  const { node } = await pinnedCapture();
  if (!node) return t.skip("requires the project's pinned Chromium and Node binaries");
  // SwiftShader clips the backing store while canvas.width retains the requested size.
  const workDir = await mkdtemp(join(tmpdir(), "frob-clipped-"));
  t.after(() => rm(workDir, { recursive: true, force: true }));
  const planPath = join(workDir, "plan.json");
  await writeFile(planPath, JSON.stringify({
    camera: { width: 32768, height: 16 },
    clips: [{ clip_id: "road", factors: {}, frames: [{ frame_index: 0 }] }],
  }));
  const run = promisify(execFile)(node, [captureCli, "serve-gym", "chromium", "32768", "16"], { timeout: 65000 });
  run.child.stdin.end('{"cmd":"quit"}\n');
  await assert.rejects(run, error => !error.stdout && /WebGL2 drawing buffer/.test(error.stderr));
  await assert.rejects(runCapture({ cmd: "rerender-base", planPath, workDir }), /WebGL2 drawing buffer/);
});

test("serve-gym rejects malformed ticks and replays valid pixels in the same session", { timeout: 120000 }, async t => {
  const { node } = await pinnedCapture();
  if (!node) return t.skip("requires the project's pinned Chromium and Node binaries");
  const valid = JSON.stringify({ cmd: "render", feat_dim: 5, include_rgba: true });
  const invalid = [
    ...[0, -1, 5.5, "5", true, null, 2 ** 32 + 1].map(feat_dim => ({ feat_dim })),
    { pose: null }, { pose: { x_m: "3.5" } }, { pose: { actors: "car" } },
    { pose: { actors: [null] } }, { pose: { actors: [{ radius_m: false }] } },
    { pose: { actors: [{ kind: 3 }] } }, { pose: { yaw_rad: null } }, { pose: { y_m: 1e100 } },
    { factors: [] }, { factors: { fog_density: "0.2" } }, { factors: { surface_look: 2 } },
    { include_rgba: "true" },
  ].map(fields => JSON.stringify({ cmd: "render", ...fields }));
  invalid.push('{"cmd":"render","pose":{"x_m":1e999}}', '{"cmd":"render","factors":{"sun_elevation":1e999}}');
  const input = [valid, ...invalid, valid, '{"cmd":"render"}', '{"cmd":"quit"}', ""].join("\n");
  const stdout = execFileSync(node, [captureCli, "serve-gym", "chromium", "48", "8"],
    { input, encoding: "utf8", timeout: 105000 });
  const [ready, first, ...replies] = stdout.trim().split("\n").map(line => JSON.parse(line));
  assert.deepEqual([ready.ready, ready.width, ready.height], [true, 48, 16]);
  const pixels = Buffer.from(first.rgba_b64, "base64");
  assert.equal(first.ok, true);
  assert.equal(pixels.length, 48 * 16 * 4);
  assert.equal(first.frame_digest, sha(pixels));
  assert.deepEqual(first.features, poolRgbaFeatures(pixels, 5));
  assert.equal(replies.length, invalid.length + 3);
  for (const [index, line] of invalid.entries()) {
    assert.equal(replies[index].ok, false, line);
    assert.match(replies[index].error, /feat_dim|pose|factors|include_rgba/, line);
    assert.equal(Object.hasOwn(replies[index], "frame_digest"), false);
  }
  assert.deepEqual(replies.at(-3), first);
  assert.equal(replies.at(-2).frame_digest, first.frame_digest);
  assert.deepEqual(replies.at(-2).features, poolRgbaFeatures(pixels, 16));
  assert.deepEqual(replies.at(-1), { ok: true, quit: true });
});

test("plain capture measures pair and fresh-session WebGL2 replay before publication", { timeout: 120000 }, async t => {
  const { row } = await pinnedCapture();
  if (!row) return t.skip("requires the project's pinned Chromium and Node binaries");
  const workDir = await mkdtemp(join(tmpdir(), "frob-plain-test-"));
  t.after(() => rm(workDir, { recursive: true, force: true }));
  const planPath = join(workDir, "plan.json"), framesDir = join(workDir, "frames");
  const ndjsonPath = join(workDir, "browser.ndjson");
  const assetsTomlPath = fileURLToPath(new URL("../../../fixtures/wm/renderset/assets.toml", import.meta.url));
  const args = { planPath, framesDir, assetsTomlPath, workDir, ndjsonPath };
  const makeClip = (clip_id, speed, sun_elevation) => ({
    clip_id, factors: { sun_elevation },
    frames: Array.from({ length: 16 }, (_, frame_index) => ({
      frame_index, timestamp_ms: 125 * frame_index, x_m: speed * frame_index / 8, y_m: 0, yaw_rad: 0, actors: [],
    })),
  });
  // The first pair's base need not be the first clip in the plan.
  const spec = {
    camera: { width: 128, height: 72 }, seed: 1,
    clips: [makeClip("static_000", 5, 35), makeClip("cruise_000", 10, 10), makeClip("static_001", 10, 35),
      makeClip("cruise_000__nuis_sun_elevation", 10, 35)],
    pairs: [
      { base_clip_id: "cruise_000", variant_clip_id: "cruise_000__nuis_sun_elevation" },
      { base_clip_id: "static_000", variant_clip_id: "static_001" },
    ],
  };
  const manifestPath = join(framesDir, "capture_manifest.json");
  await writeFile(planPath, JSON.stringify({ ...spec, pairs: false }));
  await assert.rejects(runCapture(args), /pair inventory/);
  await writeFile(planPath, JSON.stringify({ ...spec, pairs: [{ base_clip_id: "absent" }] }));
  await assert.rejects(runCapture(args), /Missing pair base/);
  for (const clip_id of ["", ".", "two..dots", "sub/name", "sub\\name", 42]) {
    await writeFile(planPath, JSON.stringify({ ...spec, clips: [...spec.clips, makeClip(clip_id, 5, 35)] }));
    await assert.rejects(runCapture(args), /Invalid capture clip_id/);
  }
  await writeFile(planPath, JSON.stringify({ ...spec, seed: 2 ** 53 }));
  await assert.rejects(runCapture(args), /unsigned 64-bit seed/);
  const badTime = structuredClone(spec);
  badTime.clips.at(-1).frames.at(-1).timestamp_ms = "18446744073709551616";
  await writeFile(planPath, JSON.stringify(badTime));
  await assert.rejects(runCapture(args), /unsigned 64-bit timestamp_ms/);
  assert.equal(existsSync(framesDir), false);
  await writeFile(planPath, JSON.stringify(spec));
  const registry = await readFile(assetsTomlPath, "utf8");
  const localAssets = join(workDir, "assets.toml");
  await writeFile(localAssets, registry.replace("licence_admitted = true", 'licence_admitted = "false"'));
  await assert.rejects(runCapture({ ...args, assetsTomlPath: localAssets }), /asset registry field type/);
  assert.equal(existsSync(manifestPath), false);
  assert.equal(existsSync(ndjsonPath), false);
  await writeFile(localAssets, registry.replace("licence_admitted = true", "licence_admitted = false # pending"));
  const result = await runCapture({ ...args, assetsTomlPath: localAssets });
  const events = (await readFile(ndjsonPath, "utf8")).trim().split("\n").map(line => JSON.parse(line));
  assert.deepEqual(events.map(e => e.event), ["browser_launch", "browser_close", "browser_launch", "browser_close"]);
  assert.notEqual(events[0].profile_dir, events[2].profile_dir);
  for (const event of [events[1], events[3]]) {
    assert.equal(event.binary_sha256, row.binary_sha256);
    assert.equal(event.network, "off");
    assert.equal(event.requests_attempted, 0);
    assert.equal(event.console_errors, 0);
  }
  const manifest = JSON.parse(await readFile(manifestPath));
  const pixels = async name => {
    const raw = await readFile(join(framesDir, name));
    const bytes = raw.subarray(raw.indexOf(10) + 1);
    assert.equal(bytes.length, 128 * 72 * 4);
    return bytes;
  };
  const base = await pixels("cruise_000_00.rawframe");
  assert.ok(!base.equals(await pixels("static_000_00.rawframe")));
  const input = Buffer.concat([Buffer.from("frob.wm.renderset.frame/1\0"), base]);
  const digest = execFileSync("b3sum", ["--no-names", "-"], { input, encoding: "utf8" }).trim();
  assert.equal(result.firstFrameDigest, digest);
  assert.deepEqual(manifest.pair_base_digests, [digest, digest]);
  const expectedAssets = parseAssetsToml(registry);
  expectedAssets[0].licence_admitted = false;
  assert.deepEqual(manifest.assets, expectedAssets);
  assert.equal(manifest.identity.seed, 1);
  assert.deepEqual(manifest.clips[0].timestamps_ms, spec.clips[0].frames.map(f => f.timestamp_ms));
  assert.equal(manifest.identity.same_host, true);
  assert.equal(manifest.reproducibility.pose_identity_bytes, true);
  assert.equal(manifest.reproducibility.bytes_reproducible_same_host, true);
  assert.equal(manifest.reproducibility.bytes_reproducible_cross_platform, null);
  const script = fileURLToPath(new URL("../capture.mjs", import.meta.url));
  const rerun = await promisify(execFile)(process.execPath, [script, "rerender-base", planPath, workDir]);
  assert.equal(rerun.stdout.trim(), digest);
  await assert.rejects(runCapture(args), /published capture/);
  assert.deepEqual(JSON.parse(await readFile(manifestPath)), manifest);

  // A short cruise needs fresh-session evidence but carries no static pose claim.
  const short = makeClip("cruise_000", 10, 35);
  short.frames.length = 4;
  const stamps = [0, Number.MAX_SAFE_INTEGER, "9007199254740993", "18446744073709551615"];
  for (const [i, frame] of short.frames.entries()) frame.timestamp_ms = stamps[i];
  const highSeed = "18446744073709551574";
  await writeFile(planPath, JSON.stringify({ camera: spec.camera, seed: highSeed, clips: [short] }));
  const plain = join(workDir, "short");
  const resultShort = await runCapture({ ...args, framesDir: plain });
  const saved = JSON.parse(await readFile(join(plain, "capture_manifest.json")));
  assert.equal(resultShort.poseIdentityOk, false);
  assert.equal(saved.reproducibility.pose_identity_bytes, false);
  assert.equal(saved.reproducibility.bytes_reproducible_same_host, true);
  assert.equal(saved.clips[0].frames.length, 4);
  assert.equal(saved.identity.seed, highSeed);
  assert.deepEqual(saved.clips[0].timestamps_ms, stamps);
});

test("an occupied capture path refuses before loading the renderer", async t => {
  const { node, row } = await pinnedCapture();
  if (!node) return t.skip("requires the project's pinned Chromium and Node binaries");
  const root = await mkdtemp(join(tmpdir(), "frob-occupied-"));
  t.after(() => rm(root, { recursive: true, force: true }));
  const file = join(root, "capture.json"), link = join(root, "dangling");
  await writeFile(file, "published");
  await symlink("missing", link);
  const binary = resolveLockedBinary(DEFAULT_REPO_ROOT, row);
  // A retry must be cheap even when the rendering dependencies are offline.
  const env = { ...process.env, RENDERSET_PLAYWRIGHT: join(root, "missing.mjs") };
  for (const out of [root, file, link]) {
    await assert.rejects(promisify(execFile)(node, [captureCli, "--plan", plan, "--binary", binary,
      "--sha256", row.binary_sha256, "--three", root, "--out", out], { env, timeout: 30000 }),
      error => error.code === 1 && !error.stdout && /EEXIST/.test(error.stderr));
  }
  assert.deepEqual((await readdir(root)).sort(), ["capture.json", "dangling"]);
  assert.equal(await readFile(file, "utf8"), "published");
  assert.equal(await readlink(link), "missing");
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

test("runCapture validates pose/actor/factor fields before browser launch and rerender-base cleans up temp dir on failure", async t => {
  const { runCapture } = await import("../capture.mjs");
  const { cp } = await import("node:fs/promises");
  const work = await mkdtemp(join(tmpdir(), "frob-capture-guard-"));
  t.after(() => rm(work, { recursive: true, force: true }));
  const assets = join(work, "assets.toml");
  await writeFile(assets, "");

  // 1) Invalid pose/factor/actor inputs must fail BEFORE touching disk or launching Chromium.
  for (const [label, mut] of [
    ["string x_m", p => { p.clips[0].frames[0].x_m = "10"; }],
    ["non-numeric factor", p => { p.clips[0].factors = { sun_elevation: "high" }; }],
    ["float32 overflow", p => { p.clips[0].frames[0].y_m = 1e100; }],
    ["bad actor radius", p => { p.clips[0].frames[0].actors = [{ x_m: 20, y_m: 0, radius_m: "bad" }]; }],
  ]) {
    const p = {
      seed: 1,
      camera: { width: 64, height: 36, fov_deg: 70, mount_pose_m: [1.2, 0, 1.35] },
      clips: [{ clip_id: "c0", factors: { sun_elevation: 0.5 }, frames: [{ frame_index: 0, timestamp_ms: 0, x_m: 0, y_m: 0, yaw_rad: 0 }] }],
    };
    mut(p);
    const planPath = join(work, `bad-${label.replace(/\s+/g, "_")}.json`);
    await writeFile(planPath, JSON.stringify(p));
    await assert.rejects(
      runCapture({ cmd: "rerender-base", planPath, workDir: work, browserName: "nonexistent-browser" }),
      TypeError,
      `expected TypeError for ${label}`,
    );
  }
  assert.deepEqual((await readdir(work)).filter(n => n.startsWith("rerender-")), []);

  // 2) rerender-base cleans up its rerender-XXXXXX temp dir even when launch fails.
  const validPlan = join(work, "valid.json");
  await writeFile(validPlan, JSON.stringify({
    seed: 1,
    camera: { width: 64, height: 36, fov_deg: 70, mount_pose_m: [1.2, 0, 1.35] },
    clips: [{ clip_id: "c0", factors: { sun_elevation: 0.5 }, frames: [{ frame_index: 0, timestamp_ms: 0, x_m: 0, y_m: 0, yaw_rad: 0 }] }],
  }));
  await assert.rejects(
    runCapture({ cmd: "rerender-base", planPath: validPlan, workDir: work, browserName: "nonexistent-browser" }),
  );
  assert.deepEqual((await readdir(work)).filter(n => n.startsWith("rerender-")), []);

  // 3) CLI entrypoint runs properly when invoked from a path containing spaces (percent-encoded URL check).
  const spaceDir = join(work, "tools", "dir with spaces");
  await symlink(fileURLToPath(new URL("../../../viewer", import.meta.url)), join(work, "viewer"));
  await cp(fileURLToPath(new URL("..", import.meta.url)), spaceDir, {
    recursive: true,
    filter: src => !src.includes("/tests") && !src.includes("node_modules"),
  });
  await assert.rejects(
    promisify(execFile)(process.execPath, [join(spaceDir, "capture.mjs"), "--unknown-flag"], { timeout: 15000 }),
    error => error.code !== 0 && /Unknown option/.test(error.stderr),
  );
});
