import { expect, test } from "bun:test";
import { spawnSync } from "node:child_process";

/** Run the headless shift runner; its JSON lines and exit status. */
function runner(...args: string[]) {
  const run = spawnSync(process.execPath, [new URL("./kitchen_service_mechanics.ts", import.meta.url).pathname, ...args],
    { encoding: "utf8", timeout: 400_000, maxBuffer: 1 << 28 });
  const lines = run.stdout.split("\n").filter((l) => l.startsWith("{"));
  return { status: run.status, stdout: run.stdout, stderr: run.stderr, lines, final: JSON.parse(lines.at(-1) ?? "{}") };
}

/** The runner's output without the contact solver's wall-clock `ms`, the one value it prints that no run repeats. */
const exact = (stdout: string) => stdout.replace(/,"ms":[0-9.e+-]+/g, "");

test("world physics runs the shift deterministically, records it, and a reading delay changes it", () => {
  const args = ["--physics", "world", "--seconds", "6", "--interval", "3"];
  const a = runner(...args), b = runner(...args), late = runner(...args, "--read-delay", "2");
  for (const run of [a, b, late]) expect(run.status).toBe(0);
  expect(a.final.digest).toMatch(/^[0-9a-f]{16}$/);
  expect(b.final.digest).toBe(a.final.digest);
  expect(exact(b.stdout)).toBe(exact(a.stdout));
  expect(late.final.digest).not.toBe(a.final.digest);
  expect(a.final).toMatchObject({ physics: "world", readDelayTicks: 0, ticks: 180, stall: null });
  expect(late.final.readDelayTicks).toBe(2);
  const world = a.final.world;
  expect(world.falls).toEqual([]);
  expect(world.builds).toBeGreaterThanOrEqual(1);
  // The hybrid crew's G1, Optimus and arm-dog each stand in the world on every tick.
  expect(world.coverage.worldRobotTicks).toBe(3 * 180);
  expect(Object.keys(world.coverage.byRobot).sort()).toEqual(["g1-01", "optimus-01", "quad-arm-01"]);
  expect(Object.keys(world.qpFailures.byRobot).sort()).toEqual(["g1-01", "optimus-01", "quad-arm-01"]);
  for (const key of ["splitSubsteps", "contactsCulled", "narrowphaseErrors"]) expect(world[key].total).toBeGreaterThanOrEqual(0);
  // Each periodic report carries the digest so far.
  const periodic = a.lines.map((l) => JSON.parse(l)).filter((l) => "t" in l && "digest" in l);
  expect(periodic.length).toBeGreaterThanOrEqual(2);
}, 900_000);

test("recording a planar shift leaves its receipt unchanged and repeats its digest", () => {
  const args = ["--seconds", "5", "--interval", "5"];
  const plain = runner(...args), recorded = runner(...args, "--record"), again = runner(...args, "--record");
  for (const run of [plain, recorded, again]) expect(run.status).toBe(0);
  expect(plain.final.digest).toBeUndefined();
  expect(recorded.final).toMatchObject({ physics: "planar", readDelayTicks: 0, ticks: 150, stall: null });
  expect(recorded.final.world).toBeUndefined();
  expect(again.final.digest).toBe(recorded.final.digest);
  // Without the record's own fields, the recorded run prints exactly the plain run's lines.
  const strip = (stdout: string) => stdout.split("\n").filter(Boolean).map((line) => {
    const { digest: _d, falls: _f, fallen: _n, physics: _p, readDelayTicks: _r, ticks: _t, stall: _s, world: _w, ...rest } = JSON.parse(exact(line));
    return JSON.stringify(rest);
  });
  expect(strip(recorded.stdout)).toEqual(strip(plain.stdout));
}, 900_000);

test("the runner refuses physics and delay flags it cannot honour", () => {
  for (const args of [["--physics", "rigid"], ["--read-delay", "2"], ["--physics", "world", "--read-delay", "1.5"],
    ["--physics", "world", "--read-delay", "-1"], ["--stall-s", "0"]]) {
    const run = runner(...args, "--seconds", "1");
    expect(run.status).not.toBe(0);
    expect(run.stderr).toMatch(/--physics|--read-delay|--stall-s/);
  }
}, 120_000);
