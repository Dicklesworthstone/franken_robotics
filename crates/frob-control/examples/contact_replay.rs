//! Run contact_replay on the directory produced by tools/pilots/contact_measurements.ts.
//! All estimators finish before the separate truth stream is opened.
#![allow(clippy::print_stdout)]

use std::fs;
use std::path::Path;
use std::time::Instant;

use frob_control::iekf_se23::contact::{ContactOdometry, Observation};
use frob_control::iekf_se23::landmarks::{LandmarkFilter, SensorNoise};
use frob_control::{NisGateOutcome, Se23State};
use frob_core::id::hash_blob;
use frob_core::json::{Json, Limits, admit};

type V = [f64; 3];
type ResultOf<T> = Result<T, String>;
const PERIOD: f64 = 0.004;
const TICKS: usize = 1500;
const TOLERANCE: f64 = 1e-9;
const SEED: u32 = 0x1400_7a11;

fn field<'a, 'b>(obj: &'a Json<'b>, key: &str) -> ResultOf<&'a Json<'b>> {
    obj.get(key)
        .map(|x| &x.value)
        .ok_or_else(|| format!("missing {key}"))
}

fn number(x: &Json<'_>) -> ResultOf<f64> {
    x.as_f64_lexeme()
        .map(|(_, v)| v)
        .map_err(|e| format!("{e:?}"))
}

fn vector<const N: usize>(x: &Json<'_>) -> ResultOf<[f64; N]> {
    let elements = x.as_array().ok_or("expected vector")?;
    if elements.len() != N {
        return Err("wrong vector length".into());
    }
    let mut out = [0.; N];
    for (y, value) in out.iter_mut().zip(elements) {
        *y = number(value)?;
    }
    Ok(out)
}

// One stream for every arm, every foot (including swing), both floors and
// both robots. Xorshift32 followed by uniform zero-mean unit variance noise.
fn perturb(seed: &mut u32, v: V, variance: f64) -> V {
    v.map(|x| {
        *seed ^= *seed << 13;
        *seed ^= *seed >> 17;
        *seed ^= *seed << 5;
        let u = f64::from(*seed) / f64::from(u32::MAX);
        x + (2. * u - 1.) * (3. * variance).sqrt()
    })
}

struct Samples {
    rows: Vec<Observation>,
    planted: usize,
    changes: usize,
    wasm: String,
    urdf: String,
}

fn observed_row(row: &Json<'_>, stuck: bool, seed: &mut u32) -> ResultOf<(Observation, usize, u8)> {
    let from = number(field(row, "from")?)?;
    let time = number(field(row, "time")?)?;
    let feet = field(row, "support")?.as_array().ok_or("support")?;
    if feet.len() != 2 || row.as_object().map(|o| o.len()) != Some(5) {
        return Err("unexpected observation fields".into());
    }
    let mut stance = [None; 2];
    let mut planted = 0;
    let mut mask = 0;
    let noise = SensorNoise::KITCHEN;
    for (i, foot) in feet.iter().enumerate() {
        let loaded = field(foot, "loaded")?.as_bool().ok_or("contact flag")?;
        if loaded != (number(field(foot, "normal")?)? > 20.)
            || foot.as_object().map(|o| o.len()) != Some(3)
        {
            return Err("contact label disagrees with sensor or extra fields".into());
        }
        let lever = perturb(seed, vector(field(foot, "lever")?)?, noise.lever);
        if loaded {
            mask |= 1 << i;
        } else if stuck {
            planted += 1;
        }
        if loaded || stuck {
            stance[i] = Some(lever);
        }
    }
    Ok((
        Observation {
            from,
            time,
            stance,
            accel: perturb(seed, vector(field(row, "accel")?)?, noise.accel / PERIOD),
            gyro: perturb(seed, vector(field(row, "gyro")?)?, noise.gyro / PERIOD),
        },
        planted,
        mask,
    ))
}

fn observations(bytes: &[u8], id: &str, wet: bool, false_contacts: bool) -> ResultOf<Samples> {
    let doc = admit(bytes, &Limits::default()).map_err(|e| format!("{e:?}"))?;
    let root = doc.root();
    if field(root, "id")?.as_str() != Some(id)
        || field(root, "wet")?.as_bool() != Some(wet)
        || number(field(root, "dt")?)? != PERIOD
        || number(field(root, "gravity")?)? != 9.80665
        || number(field(root, "mass")?)? != 1.2
        || field(root, "wrist")?.as_str()
            != Some(if id == "g1" {
                "left_wrist_yaw_link"
            } else {
                "left.wrist.yaw"
            })
        || root.as_object().map(|o| o.len()) != Some(10)
    {
        return Err("unexpected loaded turn".into());
    }
    let soles = field(root, "soles")?.as_array().ok_or("soles")?;
    if soles.len() != 2
        || soles
            .iter()
            .any(|s| !matches!(vector::<3>(s), Ok([_, _, z]) if z < 0.))
    {
        return Err("invalid sole calibration".into());
    }
    let source = |key: &str| -> ResultOf<String> {
        let digest = field(root, key)?.as_str().ok_or("missing source ID")?;
        if digest.len() != 64 || !digest.bytes().all(|b| b.is_ascii_hexdigit()) {
            return Err(format!("invalid {key} source ID"));
        }
        Ok(digest.into())
    };
    let mut rows = Vec::with_capacity(TICKS);
    let (mut planted, mut changes, mut previous, mut seed) = (0, 0, None, SEED);
    for (i, row) in field(root, "inputs")?
        .as_array()
        .ok_or("inputs")?
        .iter()
        .enumerate()
    {
        // Stick both switches during the middle half only, leaving a
        // quarter of the capture for post-fault recovery.
        let stuck = false_contacts && (TICKS / 4..3 * TICKS / 4).contains(&i);
        let (sample, faults, mask) = observed_row(row, stuck, &mut seed)?;
        changes += usize::from(previous.is_some_and(|last| last != mask));
        previous = Some(mask);
        planted += faults;
        rows.push(sample);
    }
    if rows.len() != TICKS || changes == 0 || (false_contacts && planted == 0) {
        return Err("incomplete turn or unexercised switch".into());
    }
    Ok(Samples {
        rows,
        planted,
        changes,
        wasm: source("wasm")?,
        urdf: source("urdf")?,
    })
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum Arm {
    Ungated,
    Nis99,
    Landmarks,
}

#[derive(Default)]
struct Run {
    states: Vec<Se23State>,
    innovations: usize,
    max_nis: f64,
    sum_nis: f64,
    dimensions: usize,
    rejected: Vec<(usize, usize)>,
    max_recovery_ticks: usize,
    unrecovered: usize,
    elapsed_us: u128,
}

fn estimate(rows: &[Observation], arm: Arm, yaw: f64, origin: V) -> ResultOf<Run> {
    let limit = if arm == Arm::Ungated {
        f64::MAX
    } else {
        11.345
    };
    let mut filter =
        ContactOdometry::new(PERIOD, yaw, origin, limit).map_err(|e| format!("{e:?}"))?;
    let mut landmarks = LandmarkFilter::new(PERIOD, yaw, origin, SensorNoise::KITCHEN)
        .map_err(|e| format!("{e:?}"))?;
    let mut run = Run {
        states: Vec::with_capacity(rows.len()),
        ..Run::default()
    };
    let mut since = [None; 2];
    let start = Instant::now();
    for (i, &row) in rows.iter().enumerate() {
        let updates = if arm == Arm::Landmarks {
            let update = landmarks.step(row).map_err(|e| format!("tick {i} {e:?}"))?;
            if update.dimension > 0 {
                run.innovations += 1;
                run.dimensions += update.dimension;
                run.sum_nis += update.nis;
                run.max_nis = run.max_nis.max(update.nis);
            }
            run.states.push(landmarks.state());
            std::array::from_fn(|foot| update.speed_mps[foot].map(|_| update.downweighted[foot]))
        } else {
            let outcomes = filter.step(row).map_err(|e| format!("tick {i} {e:?}"))?;
            run.states.push(filter.filter().state);
            outcomes.map(|result| {
                result.map(|outcome| {
                    let (nis, rejected) = match outcome {
                        NisGateOutcome::Accepted { nis, .. } => (nis, false),
                        NisGateOutcome::SlipRejected { nis, .. } => (nis, true),
                    };
                    run.innovations += 1;
                    run.dimensions += 3;
                    run.sum_nis += nis;
                    run.max_nis = run.max_nis.max(nis);
                    rejected
                })
            })
        };
        for (foot, update) in updates.into_iter().enumerate() {
            let Some(flagged) = update else { continue };
            if flagged {
                since[foot].get_or_insert(i);
                run.rejected.push((i, foot));
            } else if let Some(t) = since[foot].take() {
                run.max_recovery_ticks = run.max_recovery_ticks.max(i - t);
            }
        }
    }
    run.elapsed_us = start.elapsed().as_micros();
    run.unrecovered = since.iter().flatten().count();
    Ok(run)
}

fn local(r: [V; 3], v: V) -> V {
    std::array::from_fn(|j| (0..3).map(|i| r[i][j] * v[i]).sum())
}

fn diff(a: V, b: V) -> V {
    std::array::from_fn(|i| a[i] - b[i])
}

fn squared(v: V) -> f64 {
    v.iter().map(|x| x * x).sum()
}

fn truth(
    bytes: &[u8],
    digest: &str,
    rows: &[Observation],
    wet: bool,
) -> ResultOf<(Vec<Se23State>, f64)> {
    let doc = admit(bytes, &Limits::default()).map_err(|e| format!("{e:?}"))?;
    let root = doc.root();
    if field(root, "observations")?.as_str() != Some(digest) {
        return Err("score stream belongs to different observations".into());
    }
    let scores = field(root, "truth")?.as_array().ok_or("truth")?;
    if scores.len() != rows.len() {
        return Err("truth length".into());
    }
    let mut slip = 0.0_f64;
    let mut min_mu = f64::INFINITY;
    for foot in field(root, "stance")?
        .as_array()
        .ok_or("missing stance data")?
    {
        slip = slip.max(number(field(foot, "slipM")?)?);
        if number(field(foot, "loadedS")?)? > 0. {
            min_mu = min_mu.min(number(field(foot, "mu")?)?);
        }
    }
    if slip <= 0. || !min_mu.is_finite() || wet != (min_mu <= 0.3) {
        return Err("unexercised slip or floor".into());
    }
    let reference = scores
        .iter()
        .zip(rows)
        .map(|(row, sample)| {
            if number(field(row, "time")?)? != sample.time {
                return Err("unmatched truth clock".into());
            }
            if vector::<3>(field(row, "prop")?)?[2] <= 0.3 {
                return Err("dropped load".into());
            }
            let [x, y, z, w, a, b, c] = vector(field(row, "pose")?)?;
            if (w * w + a * a + b * b + c * c - 1.).abs() > 1e-8 {
                return Err("invalid truth rotation".into());
            }
            Ok(Se23State {
                p: [x, y, z],
                v: vector(field(row, "velocity")?)?,
                r: [
                    [
                        1. - 2. * (b * b + c * c),
                        2. * (a * b - w * c),
                        2. * (a * c + w * b),
                    ],
                    [
                        2. * (a * b + w * c),
                        1. - 2. * (a * a + c * c),
                        2. * (b * c - w * a),
                    ],
                    [
                        2. * (a * c - w * b),
                        2. * (b * c + w * a),
                        1. - 2. * (a * a + b * b),
                    ],
                ],
            })
        })
        .collect::<ResultOf<Vec<_>>>()?;
    Ok((reference, slip))
}

// One initial yaw and three translations. Roll, pitch, scale and clock
// remain observable. Use the second axis when x points along gravity.
fn heading(r: [V; 3]) -> (f64, char) {
    if r[0][0].hypot(r[1][0]) < 1e-3 {
        ((-r[0][1]).atan2(r[1][1]), 'y')
    } else {
        (r[1][0].atan2(r[0][0]), 'x')
    }
}

fn score(states: &[Se23State], reference: &[Se23State]) -> ResultOf<[f64; 6]> {
    if states.len() < 2 || states.len() != reference.len() {
        return Err("incomplete trajectory".into());
    }
    let yaw = heading(reference[0].r).0 - heading(states[0].r).0;
    let (s, c) = yaw.sin_cos();
    let mut velocity = 0.;
    let mut gravity = 0.;
    let mut displacement = 0.;
    let mut drift = 0.;
    let mut worst = 0.0_f64;
    for (a, b) in states.iter().zip(reference) {
        velocity += squared(diff(local(a.r, a.v), local(b.r, b.v)));
        // Chord length is well conditioned near zero tilt.
        let chord = squared(diff(a.r[2], b.r[2])).sqrt();
        gravity += (2. * (0.5 * chord).min(1.).asin()).powi(2);
        let [x, y, z] = diff(a.p, states[0].p);
        let q = diff(b.p, reference[0].p);
        drift = squared(diff([c * x - s * y, s * x + c * y, z], q)).sqrt();
        worst = worst.max(drift);
        displacement += drift * drift;
    }
    let length = reference
        .windows(2)
        .map(|w| squared(diff(w[0].p, w[1].p)).sqrt())
        .sum::<f64>();
    if length <= 0. || !length.is_finite() {
        return Err("no translation".into());
    }
    let [v, g, d] = [velocity, gravity, displacement].map(|s| (s / states.len() as f64).sqrt());
    let errors = [v, g, d, drift, drift / length, worst];
    if !errors.iter().all(|x| x.is_finite()) {
        return Err("nonfinite scores".into());
    }
    Ok(errors)
}

fn main() -> ResultOf<()> {
    let dir = std::env::args_os()
        .nth(1)
        .ok_or("expected contact measurement directory")?;
    println!(
        "turn,wasm,urdf,observations,scores,seed,stuck_switch,false_labels,support_changes,slip_m,arm,ticks,heading_axes,velocity_rmse_mps,tilt_rmse_rad,displacement_rmse_m,aligned_drift_m,drift_fraction,max_error_m,updates,nis_per_dimension,max_nis,rejected,downweighted,max_ticks_to_accept,unrecovered_feet,wall_us,gauge_max_error,decision"
    );
    let mut simulation_source = None;
    for id in ["g1", "optimus"] {
        let mut body_source = None;
        for wet in [false, true] {
            let turn = format!("{id}-{}", if wet { "wet" } else { "dry" });
            let read = |name: &str| {
                fs::read(Path::new(&dir).join(format!("{turn}-{name}.json")))
                    .map_err(|e| format!("{turn} {name} {e}"))
            };
            let inputs = read("observations")?;
            let digest = hash_blob(&inputs).to_hex();
            // Seal both nominal and corrupted predictions before scoring.
            let mut experiments = Vec::new();
            for stuck in [false, true] {
                let samples = observations(&inputs, id, wet, stuck)?;
                if simulation_source.get_or_insert_with(|| samples.wasm.clone()) != &samples.wasm
                    || body_source.get_or_insert_with(|| samples.urdf.clone()) != &samples.urdf
                {
                    return Err("simulation or robot source changed between paired captures".into());
                }
                let mut runs = Vec::new();
                for arm in [Arm::Nis99, Arm::Ungated, Arm::Landmarks] {
                    let run = estimate(&samples.rows, arm, 0., [0.; 3])?;
                    let gauge = estimate(&samples.rows, arm, 0.83, [4., -3., 0.7])?;
                    if run.innovations == 0
                        || run.rejected != gauge.rejected
                        || !run.sum_nis.is_finite()
                        || !gauge.sum_nis.is_finite()
                        || run.dimensions != gauge.dimensions
                        || (stuck && arm != Arm::Ungated && run.rejected.is_empty())
                    {
                        return Err(format!("{turn} {arm:?} empty or gauge-dependent updates"));
                    }
                    runs.push((arm, run, gauge));
                }
                experiments.push((stuck, samples, runs));
            }
            let bytes = read("scores")?;
            let scores = hash_blob(&bytes).to_hex();
            let (target, slip) = truth(&bytes, &digest, &experiments[0].1.rows, wet)?;
            for (stuck, samples, runs) in experiments {
                let baseline = score(&runs[0].1.states, &target)?;
                let cost = runs[0].1.elapsed_us;
                for (arm, run, gauge) in runs {
                    let errors = score(&run.states, &target)?;
                    let transformed = score(&gauge.states, &target)?;
                    let gauge_max = errors
                        .iter()
                        .zip(transformed)
                        .map(|(x, y)| (x - y).abs())
                        .fold(0., f64::max);
                    if gauge_max >= TOLERANCE {
                        return Err(format!("{turn} {arm:?} gauge error {gauge_max}"));
                    }
                    let [v, g, d, drift, fraction, worst] = errors;
                    let regressed = errors.iter().zip(baseline).any(|(x, b)| *x > b + TOLERANCE);
                    let decision = match arm {
                        Arm::Nis99 => "baseline",
                        Arm::Ungated => "control",
                        Arm::Landmarks if regressed && run.elapsed_us > cost => {
                            "keep-baseline-error-and-time"
                        }
                        Arm::Landmarks if regressed => "keep-baseline-error",
                        Arm::Landmarks if run.elapsed_us > cost => "keep-baseline-time",
                        Arm::Landmarks => "candidate-only",
                    };
                    let (rejected, downweighted) = if arm == Arm::Landmarks {
                        (0, run.rejected.len())
                    } else {
                        (run.rejected.len(), 0)
                    };
                    println!(
                        "{turn},{},{},{digest},{scores},{SEED},{stuck},{},{},{slip},{arm:?},{},{}{},{v},{g},{d},{drift},{fraction},{worst},{},{},{},{rejected},{downweighted},{},{},{},{gauge_max},{decision}",
                        samples.wasm,
                        samples.urdf,
                        samples.planted,
                        samples.changes,
                        samples.rows.len(),
                        heading(run.states[0].r).1,
                        heading(target[0].r).1,
                        run.innovations,
                        run.sum_nis / run.dimensions as f64,
                        run.max_nis,
                        run.max_recovery_ticks,
                        run.unrecovered,
                        run.elapsed_us
                    );
                }
            }
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn missing_timestamp_and_extra_truth_are_refused_before_replay() {
        let foot = r#"{"loaded":false,"normal":0,"lever":[0,0,-1]}"#;
        let record = |fields: &str, stuck| {
            let data = format!(
                r#"{{{fields}"gyro":[0,0,0],"accel":[0,0,9.80665],"support":[{foot},{foot}]}}"#
            );
            let doc = admit(data.as_bytes(), &Limits::default()).unwrap();
            let mut seed = SEED;
            observed_row(doc.root(), stuck, &mut seed)
        };
        assert_eq!(record(r#""from":0,"#, false).unwrap_err(), "missing time");
        assert_eq!(
            record(r#""time":0.004,"#, true).unwrap_err(),
            "missing from"
        );
        assert!(record(r#""from":0,"time":0.004,"truth":1,"#, false).is_err());
        let (normal, n, _) = record(r#""from":0,"time":0.004,"#, false).unwrap();
        let (stuck, s, _) = record(r#""from":0,"time":0.004,"#, true).unwrap();
        assert_eq!(normal.accel, stuck.accel);
        assert_eq!(normal.gyro, stuck.gyro);
        assert_eq!((n, s), (0, 2));
        assert_eq!(normal.stance, [None; 2]);
        assert!(stuck.stance.iter().all(Option::is_some));
        assert_ne!(normal.gyro, [0.; 3]);
    }

    #[test]
    fn alignment_removes_only_initial_heading_and_position() {
        let mut reference = [Se23State::default(); 2];
        reference[1].p[0] = 1.;
        let mut measured = [Se23State {
            r: [[0., -1., 0.], [1., 0., 0.], [0., 0., 1.]],
            p: [5., -3., 0.5],
            v: [0.; 3],
        }; 2];
        measured[1].p[1] += 1.;
        for e in score(&measured, &reference).unwrap() {
            assert!(e < 1e-14);
        }
        measured[1].p[1] += 0.5;
        assert!((score(&measured, &reference).unwrap()[3] - 0.5).abs() < 1e-14);
        // Pitch the entire estimate 90° and move along its x axis. A full
        // attitude fit would erase the tilt and vertical drift.
        let mut tipped = [Se23State {
            r: [[0., 0., 1.], [0., 1., 0.], [-1., 0., 0.]],
            ..Se23State::default()
        }; 2];
        tipped[1].p[2] = -1.;
        assert_eq!(heading(tipped[0].r).1, 'y');
        let errors = score(&tipped, &reference).unwrap();
        assert!((errors[1] - std::f64::consts::FRAC_PI_2).abs() < 1e-14);
        assert!((errors[3] - std::f64::consts::SQRT_2).abs() < 1e-14);
        assert!(score(&reference[..1], &reference).is_err());
    }
}
