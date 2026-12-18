//! Run contact_replay on the directory produced by tools/pilots/contact_measurements.ts.
//! All estimators finish before the separate truth stream is opened.
#![allow(clippy::print_stdout)]

use std::fs;
use std::path::Path;
use std::time::Instant;

use frob_control::iekf_se23::contact::{ContactOdometry, Observation};
use frob_control::{NisGateOutcome, Se23State};
use frob_core::id::hash_blob;
use frob_core::json::{Json, Limits, admit};

type V = [f64; 3];
type ResultOf<T> = Result<T, String>;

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

fn observations(
    bytes: &[u8],
    id: &str,
    wet: bool,
    false_contacts: bool,
) -> ResultOf<Vec<Observation>> {
    let doc = admit(bytes, &Limits::default()).map_err(|e| format!("{e:?}"))?;
    let root = doc.root();
    if field(root, "id")?.as_str() != Some(id)
        || field(root, "wet")?.as_bool() != Some(wet)
        || number(field(root, "dt")?)? != 0.004
        || number(field(root, "gravity")?)? != 9.80665
        || number(field(root, "mass")?)? != 1.2
    {
        return Err("unexpected loaded turn".into());
    }
    let mut rows = Vec::new();
    let mut planted = 0;
    for row in field(root, "inputs")?.as_array().ok_or("inputs")? {
        let feet = field(row, "support")?.as_array().ok_or("support")?;
        if feet.len() != 2 {
            return Err("missing sole".into());
        }
        let mut stance = [None; 2];
        for (slot, foot) in stance.iter_mut().zip(feet) {
            let loaded = field(foot, "loaded")?.as_bool().ok_or("contact flag")?;
            if loaded != (number(field(foot, "normal")?)? > 20.) {
                return Err("contact label disagrees with sensor".into());
            }
            let lever = vector(field(foot, "lever")?)?;
            // A stuck-on switch through swing. Preserve the measured lever.
            if false_contacts && !loaded {
                planted += 1;
            }
            if loaded || false_contacts {
                *slot = Some(lever);
            }
        }
        rows.push(Observation {
            from: number(field(row, "from")?)?,
            time: number(field(row, "time")?)?,
            accel: vector(field(row, "accel")?)?,
            gyro: vector(field(row, "gyro")?)?,
            stance,
        });
    }
    if rows.len() != 1500 || (false_contacts && planted == 0) {
        return Err("incomplete turn or unexercised switch".into());
    }
    Ok(rows)
}

struct Run {
    states: Vec<Se23State>,
    innovations: usize,
    max_nis: f64,
    rejected: Vec<(usize, usize)>,
    max_recovery_ticks: usize,
    unrecovered: usize,
    elapsed_us: u128,
}

fn estimate(rows: &[Observation], limit: f64, yaw: f64, origin: V) -> ResultOf<Run> {
    let mut filter =
        ContactOdometry::new(0.004, yaw, origin, limit).map_err(|e| format!("{e:?}"))?;
    let mut run = Run {
        states: Vec::with_capacity(rows.len()),
        innovations: 0,
        max_nis: 0.,
        rejected: Vec::new(),
        max_recovery_ticks: 0,
        unrecovered: 0,
        elapsed_us: 0,
    };
    let mut since = [None; 2];
    let start = Instant::now();
    for (i, &row) in rows.iter().enumerate() {
        let updates = filter.step(row).map_err(|e| format!("tick {i} {e:?}"))?;
        for (foot, update) in updates.into_iter().enumerate() {
            let Some(outcome) = update else { continue };
            run.innovations += 1;
            let nis = match outcome {
                NisGateOutcome::Accepted { nis, .. } => {
                    if let Some(t) = since[foot].take() {
                        run.max_recovery_ticks = run.max_recovery_ticks.max(i - t);
                    }
                    nis
                }
                NisGateOutcome::SlipRejected { nis, .. } => {
                    since[foot].get_or_insert(i);
                    run.rejected.push((i, foot));
                    nis
                }
            };
            run.max_nis = run.max_nis.max(nis);
        }
        run.states.push(filter.filter().state);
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

fn truth(bytes: &[u8], digest: &str, rows: &[Observation]) -> ResultOf<Vec<Se23State>> {
    let doc = admit(bytes, &Limits::default()).map_err(|e| format!("{e:?}"))?;
    let root = doc.root();
    if field(root, "observations")?.as_str() != Some(digest) {
        return Err("score stream belongs to different observations".into());
    }
    let scores = field(root, "truth")?.as_array().ok_or("truth")?;
    if scores.len() != rows.len() {
        return Err("truth length".into());
    }
    scores
        .iter()
        .zip(rows)
        .map(|(row, sample)| {
            if number(field(row, "time")?)? != sample.time {
                return Err("unmatched truth clock".into());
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
        .collect()
}

// Base velocity and gravity in body coordinates, and relative displacement
// in each trajectory's first body frame. No fitted alignment or absolute yaw.
fn score(states: &[Se23State], reference: &[Se23State]) -> V {
    let mut velocity = 0.;
    let mut gravity = 0.;
    let mut drift = 0.;
    for (a, b) in states.iter().zip(reference) {
        velocity += squared(diff(local(a.r, a.v), local(b.r, b.v)));
        gravity += squared(diff(a.r[2], b.r[2]));
        let p = local(states[0].r, diff(a.p, states[0].p));
        let q = local(reference[0].r, diff(b.p, reference[0].p));
        drift += squared(diff(p, q));
    }
    [velocity, gravity, drift].map(|s| (s / states.len() as f64).sqrt())
}

fn main() -> ResultOf<()> {
    let dir = std::env::args_os()
        .nth(1)
        .ok_or("expected contact measurement directory")?;
    println!(
        "turn,observations,scores,stuck_switch,arm,ticks,velocity_rmse_mps,gravity_unit_rmse,displacement_rmse_m,updates,max_nis,rejected,max_ticks_to_accept,unrecovered_feet,wall_us"
    );
    for id in ["g1", "optimus"] {
        for wet in [false, true] {
            let turn = format!("{id}-{}", if wet { "wet" } else { "dry" });
            let read = |name: &str| {
                fs::read(Path::new(&dir).join(format!("{turn}-{name}.json")))
                    .map_err(|e| format!("{turn} {name} {e}"))
            };
            let inputs = read("observations")?;
            let digest = hash_blob(&inputs).to_hex();
            for stuck in [false, true] {
                let rows = observations(&inputs, id, wet, stuck)?;
                let mut runs = Vec::new();
                for (arm, limit) in [("ungated", f64::MAX), ("nis99", 11.345)] {
                    let run = estimate(&rows, limit, 0., [0.; 3])?;
                    let gauge = estimate(&rows, limit, 0.83, [4., -3., 0.7])?;
                    if run.innovations == 0 || run.rejected != gauge.rejected {
                        return Err(format!("{turn} {arm} empty or gauge-dependent updates"));
                    }
                    runs.push((arm, run, gauge));
                }
                let bytes = read("scores")?;
                let scores = hash_blob(&bytes).to_hex();
                let target = truth(&bytes, &digest, &rows)?;
                for (arm, run, gauge) in runs {
                    let errors = score(&run.states, &target);
                    let transformed = score(&gauge.states, &target);
                    if !diff(errors, transformed).iter().all(|x| x.abs() < 1e-9) {
                        return Err(format!("{turn} {arm} nonfinite or gauge-dependent error"));
                    }
                    let [v, g, d] = errors;
                    println!(
                        "{turn},{digest},{scores},{stuck},{arm},{},{v},{g},{d},{},{},{},{},{},{}",
                        rows.len(),
                        run.innovations,
                        run.max_nis,
                        run.rejected.len(),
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
