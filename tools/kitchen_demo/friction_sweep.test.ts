import { expect, test } from "bun:test";
import { noSlip } from "../../web/src/kitchen/floor_zones";
import { FRICTIONS, frozenPredictions, killFilm, ROBOTS, summarizeCell, ZONES, type Episode } from "./friction_sweep";

const episode = (e: Partial<Episode>): Episode => ({ robot: "g1", zone: "sink", mu: 0.78, seed: 1, fell: false, finished: true, phase: "done", endS: 40,
  dockedS: 15, qpFailures: 0, fixtureN: 0, slip: noSlip(), digest: "0", ...e });

test("an outcome is changed when the same seed falls or fails to finish where it did not on the dry floor", () => {
  const seeds = [1, 2, 3, 4], dry = seeds.map((seed) => episode({ seed, fell: seed === 4, finished: seed !== 4 }));
  const wet = [episode({ mu: 0.28, seed: 1, endS: 43 }), episode({ mu: 0.28, seed: 2, fell: true, finished: false, slip: { ...noSlip(), stances: 4, slips: 1, maxSlipM: 0.2, slipM: 0.24 } }),
    episode({ mu: 0.28, seed: 3, finished: false, endS: 90 }), episode({ mu: 0.28, seed: 4, fell: true, finished: false })];
  const s = summarizeCell(wet, dry);
  // Seed 4 fell on both floors: no change.
  expect([s.fell, s.finished, s.changed, s.changedShare]).toEqual([2, 1, 2, 0.5]);
  expect([s.medianDelayS, s.slipEvents, s.maxSlipMm, s.meanStanceSlipMm]).toEqual([3, 1, 200, 60]);
  expect(() => summarizeCell([episode({ mu: 0.28, seed: 9 })], dry)).toThrow("no dry episode");
});

test("KILL-FILM keeps wet zones from 10 % of changed outcomes on, at the cited sink friction alone", () => {
  const run = (changed: number) => killFilm(Array.from({ length: 50 }, (_, i) => [
    episode({ seed: i }), episode({ seed: i, mu: 0.28, fell: i < changed, finished: i >= changed }),
    // Every outcome at 0.14 changes, and counts for nothing.
    episode({ seed: i, mu: 0.14, fell: true, finished: false }),
  ]).flat());
  expect(run(4)).toMatchObject({ friction: 0.28, episodes: 50, changed: 4, wetZonesJoinTheShift: false });
  expect(run(5)).toMatchObject({ changed: 5, changedShare: 0.1, wetZonesJoinTheShift: true });
});

test("the frozen predictions cover every robot at every friction and their own verdict follows from them", () => {
  const { sha256, predictions } = frozenPredictions();
  expect(sha256).toMatch(/^[0-9a-f]{64}$/);
  for (const robot of ROBOTS) for (const mu of FRICTIONS) {
    const p = predictions.predicted_crossings[robot][mu.toFixed(2)];
    for (const share of [p.fall_share, p.finished_share]) expect(share).toBeWithin(0, 1.0001);
    expect(p.fall_share + p.finished_share).toBeLessThanOrEqual(1);
  }
  expect(ZONES.length).toBe(2);
  expect(predictions.predicted_verdict.wet_zones_join_the_shift).toBe(predictions.predicted_verdict["changed_share_at_0.28"] >= 0.1);
});
