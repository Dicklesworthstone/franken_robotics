#![forbid(unsafe_code)]
//! PO-MARROW-03 (KA-257). Only the test oracle integrates angles. The
//! implementation under test advances the stored unit complex number.

use frob_core::id::{Blake3, BlobHasher};
use frob_lie::{LieGroup, So2, So2Tangent};
use fs_math::det::no_fma as det;
use fs_rand::StreamKey;
use std::f64::consts::TAU;
use std::io::{self, Write};
use std::time::Instant;

const FULL: u64 = 1_000_000_000;
const STREAMS: u32 = 8;

#[derive(Debug, PartialEq)]
struct Track {
    steps: u64,
    turns: u64,
    crossings: u64,
    disagreements: u64,
    norm: f64,
    drift: f64,
    digest: Blake3,
}

fn stream(seed: u64, tile: u32, steps: u64) -> Track {
    let key = StreamKey {
        seed,
        kernel: 257,
        tile,
    };
    let mut rng = key.stream();
    let mut state = So2::identity();
    let mut sum = 0f64;
    let mut correction = 0f64;
    let mut peak_turns = 0;
    let mut crossings = 0;
    let mut disagreements = 0;
    let mut norm = 0f64;
    let mut drift = 0f64;
    let mut checkpoint = BlobHasher::new();
    let mut reverse = 0.;
    let mut dither_left = 0;
    let lo = det::ln(1e-6);
    let span = det::ln(0.2) - lo;
    for index in 1..=steps {
        // The first 2^21 steps run in one direction, then alternate
        // long blocks with random signs. Some crossings trigger a dozen
        // immediate reversals of the increment straddling the cut.
        let dither = dither_left > 0;
        let a = if dither {
            dither_left -= 1;
            reverse
        } else {
            let block = (index - 1) >> 21;
            let positive = if block.is_multiple_of(2) {
                (block / 2 + u64::from(tile)).is_multiple_of(2)
            } else {
                rng.next_f64() < 0.5
            };
            let magnitude = det::exp(lo + span * rng.next_f64()).min(0.2_f64.next_down());
            if positive { magnitude } else { -magnitude }
        };
        let previous = state.turns();
        state = state.cay_step(So2Tangent(a), 1.).unwrap_or_else(|e| {
            panic!("PO03 refused {key:?} index={index} state={state:?} step={a:e} {e}")
        });
        if state.turns() != previous {
            crossings += 1;
            if !dither && crossings % 17 == 1 {
                dither_left = 12;
            }
        }
        reverse = -a;
        let increment = 2. * det::atan(0.5 * a);
        let t = sum + increment;
        correction += if sum.abs() >= increment.abs() {
            (sum - t) + increment
        } else {
            (increment - t) + sum
        };
        sum = t;
        let truth = sum + correction;
        let phase = state.principal_angle_rad();
        let expected = ((truth - phase) / TAU).round() as i64;
        disagreements += u64::from(expected != state.turns());
        let delta = (truth - state.lifted_angle()).abs();
        let defect =
            (state.cos() * state.cos() + state.sin() * state.sin() - 1.).abs() / f64::EPSILON;
        assert!(
            disagreements == 0 && delta < 1e-6 && defect <= 4.,
            "PO03 failure seed={seed} kernel=257 tile={tile} step={index} c={:016x} s={:016x} k={:016x} theta={:016x} expected={expected} drift={delta} norm={defect}",
            state.cos().to_bits(),
            state.sin().to_bits(),
            state.turns(),
            truth.to_bits()
        );
        peak_turns = peak_turns.max(state.turns().unsigned_abs());
        drift = drift.max(delta);
        norm = norm.max(defect);
        if index.is_multiple_of(1_000_000) || index == steps {
            checkpoint.update(&index.to_le_bytes());
            checkpoint.update(&state.cos().to_bits().to_le_bytes());
            checkpoint.update(&state.sin().to_bits().to_le_bytes());
            checkpoint.update(&state.turns().to_le_bytes());
        }
    }
    Track {
        steps,
        turns: peak_turns,
        crossings,
        disagreements,
        norm,
        drift,
        digest: checkpoint.finalize(),
    }
}

fn tracks(seed: u64, steps: u64, parallel: bool) -> Vec<Track> {
    assert!(steps > 0 && steps <= FULL);
    let task = |tile: u32| {
        let count =
            steps / u64::from(STREAMS) + u64::from(u64::from(tile) < steps % u64::from(STREAMS));
        stream(seed, tile, count)
    };
    if !parallel {
        return (0..STREAMS).map(task).collect();
    }
    std::thread::scope(|scope| {
        let workers = (1..STREAMS)
            .map(|tile| scope.spawn(move || task(tile)))
            .collect::<Vec<_>>();
        let mut out = vec![task(0)];
        out.extend(workers.into_iter().map(|w| w.join().unwrap()));
        out
    })
}

#[test]
fn keyed_turn_tracks_reproduce() {
    let serial = tracks(0x040521, 80_003, false);
    assert_eq!(serial, tracks(0x040521, 80_003, true));
    assert!(serial.iter().all(|r| r.crossings > 10 && r.turns > 10));
    assert_ne!(serial[0].digest, serial[1].digest);
    assert_eq!(serial.iter().map(|r| r.steps).sum::<u64>(), 80_003);
}

// A plain cargo test runs the short serial/parallel adversary above.
// The logged stage selects these two named long tracks explicitly,
// allowing a billion-step run its own bounded E0 allocation.
#[test]
#[ignore = "PO-MARROW-03 full eight-shard lane, scripts/e2e/marrow_laws.sh --suite so2"]
fn po_marrow_03_turn_counter_1e9() {
    campaign(true)
}

#[test]
#[ignore = "PO-MARROW-03 full serial replay of the eight keyed streams"]
fn po_marrow_03_serial_replay() {
    campaign(false)
}

fn campaign(parallel: bool) {
    let steps =
        std::env::var("MARROW_LAW_CASES").map_or(FULL, |s| s.parse::<u64>().unwrap().min(FULL));
    let seed = std::env::var("FROB_TEST_SEED").map_or(0, |s| s.parse::<u64>().unwrap());
    let start = Instant::now();
    let records = tracks(seed, steps, parallel);
    let mut digest = BlobHasher::new();
    let mut total = 0;
    let mut turns = 0;
    let mut crossings = 0;
    let mut disagreements = 0;
    let mut norm = 0f64;
    let mut drift = 0f64;
    for (i, t) in records.iter().enumerate() {
        writeln!(
            io::stdout().lock(),
            "PO03stream {i} {} {} {} {}",
            t.steps,
            t.turns,
            t.crossings,
            t.digest.to_hex()
        )
        .unwrap();
        digest.update(&(i as u64).to_le_bytes());
        digest.update(t.digest.as_bytes());
        total += t.steps;
        turns = turns.max(t.turns);
        crossings += t.crossings;
        disagreements += t.disagreements;
        norm = norm.max(t.norm);
        drift = drift.max(t.drift);
    }
    assert_eq!(total, steps);
    if steps == FULL {
        assert!(turns > 1000 && crossings > 1000)
    }
    writeln!(io::stdout().lock(),
        "PO03summary {seed} {total} {turns} {crossings} {disagreements} {norm:.17e} {drift:.17e} {} partial={} wall_ns={}",
        digest.finalize().to_hex(),steps<FULL,start.elapsed().as_nanos()).unwrap();
}

#[cfg(feature = "testkit")]
mod planar {
    use super::*;
    use frob_lie::LieError;
    use frob_lie::testkit::*;
    fn angle(c: Case) -> Result<f64, LieError> {
        let w = c.twist(0)?.angular;
        Ok(w.norm().copysign(w.z))
    }
    fn compare(a: So2, b: So2) -> Residual {
        Residual::components([a.cos(), a.sin()], [b.cos(), b.sin()], 1.).worst(Residual::scalar(
            a.lifted_angle(),
            b.lifted_angle(),
            1.,
        ))
    }
    fn evaluate(id: LawId, c: Case) -> Result<Residual, LieError> {
        let x = angle(c)?;
        let e = So2::identity();
        let q = So2Tangent(x);
        let opposite = So2Tangent(-x);
        match id {
            LawId::GroupAxioms => {
                let a = c.so2(0)?;
                let inverse = a.inverse()?;
                Ok(compare(a.compose(e)?, a)
                    .worst(compare(e.compose(a)?, a))
                    .worst(compare(a.compose(inverse)?, e))
                    .worst(compare(inverse.compose(a)?, e)))
            }
            LawId::Retraction => {
                let zero = So2Tangent(0.);
                Ok(compare(So2::exp(q)?.compose(So2::exp(opposite)?)?, e)
                    .worst(compare(So2::cay(q)?.compose(So2::cay(opposite)?)?, e))
                    .worst(compare(So2::exp(zero)?, e))
                    .worst(compare(So2::cay(zero)?, e))
                    .worst(Residual::scalar(So2::dexp(zero)?, 1., 1.))
                    .worst(Residual::scalar(So2::dcay(zero)?, 1., 1.)))
            }
            LawId::RoundTrip => {
                let bare = Residual::scalar(So2::cay(q)?.cay_inv()?.0, x, x.abs());
                let exponential = Residual::scalar(So2::exp(q)?.log()?.0, x, x.abs());
                Ok(bare.worst(exponential))
            }
            _ => unreachable!("planar laws are explicitly enumerated"),
        }
    }

    #[test]
    fn so2_laws() {
        for id in [LawId::GroupAxioms, LawId::Retraction, LawId::RoundTrip] {
            let mut spec = LawSpec {
                threads: 8,
                ..LawSpec::new(id, Group::So2, Scalar::F64)
            }
            .configured()
            .unwrap();
            if id == LawId::RoundTrip {
                spec.expected_refusals = &[
                    (Boundary::PlanarCut, RefusalKind::ChartCut),
                    (Boundary::PlanarBefore, RefusalKind::ChartCut),
                    (Boundary::PlanarAfter, RefusalKind::ChartCut),
                ];
            }
            let result = run_law(spec, |c| evaluate(id, c)).unwrap();
            let line = result.line("unlabelled", "unlabelled").unwrap();
            writeln!(io::stdout().lock(), "so2_law {line}").unwrap();
            assert!(result.passed(), "{line}");
        }
    }
}
