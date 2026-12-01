//! Shard-order and thread-count invariance harness for `frob_core::hist` (`N35-21`).
//!
//! Invoked by `scripts/e2e/num_histogram.sh --seed <s>`:
//! - Generates `10^6` seeded `f32` values (including `±0.0`, subnormals, `±∞`, and `NaN`).
//! - Builds one whole `Hist14` and splits across 1..=8 shards merged in seeded permuted orders
//!   on 1 thread and on 8 threads, verifying identical `bins`, identical interval quantiles at
//!   `q = 1/2`, `0.95`, and `1`, and identical canonical `frob.hist14/1` bytes.
//! - Runs the values' integer magnitudes through `int_bin` at `s = 5` and `s = 3`, verifying
//!   `int_bin_bounds` is its exact inverse.
//! - Runs the KA-800 closest-pair two-centroid sketch negative control in both orders and
//!   confirms the two summaries differ.
//!
//! Optional `--plant <name>` supports STD-E2E `--verify-plants`:
//! - `sketch-instead-of-hist`: compares two-centroid sketch summaries across orders as if they
//!   were order-invariant, inducing a mismatch (`mismatches > 0`).
//! - `scalar-quantile`: emits a scalar (`41.7`) in place of `QuantileInterval` and validates it,
//!   failing the `QuantileInterval` schema check.

#![deny(unsafe_code)]

use std::collections::BTreeSet;
use std::env;
use std::io::{self, Write};
use std::process::ExitCode;
use std::thread;

use frob_core::canon::CanonWriter;
use frob_core::hist::{
    Hist14, QuantileShape, bin14_bounds_f64, int_bin, int_bin_bounds, two_centroid_sketch,
    validate_quantile_interval_json,
};
use frob_core::id::hash_blob;

#[inline]
fn splitmix64(state: &mut u64) -> u64 {
    *state = state.wrapping_add(0x9E37_79B9_7F4A_7C15);
    let mut z = *state;
    z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
    z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
    z ^ (z >> 31)
}

fn generate_samples(seed: u64, count: usize) -> Vec<f32> {
    let mut rng = seed ^ 0xA076_1D64_78BD_642F;
    let mut out = Vec::with_capacity(count);
    for i in 0..count {
        let w = splitmix64(&mut rng);
        let x = match i % 64 {
            0 => 0.0_f32,
            1 => -0.0_f32,
            2 => f32::INFINITY,
            3 => f32::NEG_INFINITY,
            4 => f32::NAN,
            5 => f32::from_bits(((w as u32) & 0x007F_FFFF) | 1), // positive subnormal
            6 => f32::from_bits(0x8000_0000 | ((w as u32) & 0x007F_FFFF) | 1), // negative subnormal
            _ => f32::from_bits((w >> 32) as u32),
        };
        out.push(x);
    }
    out
}

fn build_sharded(samples: &[f32], shards: usize, threads: usize, order_seed: u64) -> Hist14 {
    let chunk_size = samples.len().div_ceil(shards);
    let mut per_shard: Vec<Hist14> = if threads <= 1 || shards <= 1 {
        samples
            .chunks(chunk_size)
            .map(|slice| {
                let mut h = Hist14::new();
                for &x in slice {
                    h.add(x);
                }
                h
            })
            .collect()
    } else {
        thread::scope(|s| {
            let handles: Vec<_> = samples
                .chunks(chunk_size)
                .map(|slice| {
                    s.spawn(move || {
                        let mut h = Hist14::new();
                        for &x in slice {
                            h.add(x);
                        }
                        h
                    })
                })
                .collect();
            handles
                .into_iter()
                .map(|h| h.join().expect("shard worker thread"))
                .collect()
        })
    };

    // Permute shard merge order deterministically from `order_seed`.
    let mut rng = order_seed ^ ((shards as u64).wrapping_mul(0x9E37_79B9_7F4A_7C15));
    let mut order: Vec<usize> = (0..per_shard.len()).collect();
    for i in (1..order.len()).rev() {
        let j = (splitmix64(&mut rng) as usize) % (i + 1);
        order.swap(i, j);
    }

    let mut merged = Hist14::new();
    for idx in order {
        merged.merge(&per_shard[idx]);
    }
    // Keep per_shard mut-used cleanly.
    per_shard.clear();
    merged
}

fn count_bin_mismatches(a: &Hist14, b: &Hist14) -> u64 {
    let mut keys = BTreeSet::new();
    keys.extend(a.counts().keys().copied());
    keys.extend(b.counts().keys().copied());
    let mut mismatches = 0u64;
    for k in keys {
        if a.bin_count(k) != b.bin_count(k) {
            mismatches += 1;
        }
    }
    mismatches
}

fn usage() -> &'static str {
    "usage: hist_shards [--seed <u64>] [--count <usize>] [--plant <sketch-instead-of-hist|scalar-quantile>]"
}

fn main() -> ExitCode {
    let args: Vec<String> = env::args().skip(1).collect();
    let mut seed: u64 = 42;
    let mut count: usize = 1_000_000;
    let mut plant: Option<String> = None;

    let mut i = 0;
    while i < args.len() {
        match args[i].as_str() {
            "--seed" => {
                i += 1;
                let Some(val) = args.get(i) else {
                    let _ = writeln!(io::stderr(), "missing value for --seed\n{}", usage());
                    return ExitCode::from(2);
                };
                match val.parse::<u64>() {
                    Ok(v) => seed = v,
                    Err(_) => {
                        let _ = writeln!(io::stderr(), "invalid --seed `{val}`\n{}", usage());
                        return ExitCode::from(2);
                    }
                }
            }
            "--count" => {
                i += 1;
                let Some(val) = args.get(i) else {
                    let _ = writeln!(io::stderr(), "missing value for --count\n{}", usage());
                    return ExitCode::from(2);
                };
                match val.parse::<usize>() {
                    Ok(v) if v > 0 => count = v,
                    _ => {
                        let _ = writeln!(io::stderr(), "invalid --count `{val}`\n{}", usage());
                        return ExitCode::from(2);
                    }
                }
            }
            "--plant" => {
                i += 1;
                let Some(val) = args.get(i) else {
                    let _ = writeln!(io::stderr(), "missing value for --plant\n{}", usage());
                    return ExitCode::from(2);
                };
                if !val.is_empty() {
                    plant = Some(val.clone());
                }
            }
            "-h" | "--help" => {
                let _ = writeln!(io::stdout(), "{}", usage());
                return ExitCode::SUCCESS;
            }
            other => {
                let _ = writeln!(io::stderr(), "unknown argument `{other}`\n{}", usage());
                return ExitCode::from(2);
            }
        }
        i += 1;
    }

    let samples = generate_samples(seed, count);

    let mut whole = Hist14::new();
    for &x in &samples {
        whole.add(x);
    }
    let whole_bytes = whole
        .to_canonical_bytes()
        .expect("whole Hist14 serializes cleanly");
    let whole_digest = hash_blob(whole_bytes.as_bytes()).to_hex();

    let whole_q50 = whole.quantile(1, 2).expect("q50");
    let whole_q95 = whole.quantile(95, 100).expect("q95");
    let whole_q100 = whole.quantile(1, 1).expect("q100");

    let mut bins_compared: u64 = 0;
    let mut mismatches: u64 = 0;
    let mut byte_mismatches: u64 = 0;
    let mut quantile_mismatches: u64 = 0;

    for shards in 1usize..=8 {
        for threads in [1usize, 8usize] {
            let order_seed = seed ^ ((shards as u64) << 8) ^ (threads as u64);
            let merged = build_sharded(&samples, shards, threads, order_seed);
            bins_compared += whole.counts().len() as u64;
            mismatches += count_bin_mismatches(&whole, &merged);

            let bytes = merged
                .to_canonical_bytes()
                .expect("merged Hist14 serializes cleanly");
            if bytes.as_bytes() != whole_bytes.as_bytes() {
                byte_mismatches += 1;
            }
            if merged.quantile(1, 2).ok() != Some(whole_q50)
                || merged.quantile(95, 100).ok() != Some(whole_q95)
                || merged.quantile(1, 1).ok() != Some(whole_q100)
            {
                quantile_mismatches += 1;
            }
        }
    }

    // Check `int_bin` and `int_bin_bounds` on the samples' integer magnitudes at s = 5 and s = 3.
    let mut seen_s5 = BTreeSet::new();
    let mut seen_s3 = BTreeSet::new();
    let mut int_bin_errors: u64 = 0;
    for &x in &samples {
        if !x.is_finite() {
            continue;
        }
        // Take the finite magnitude's integer part clamped below 2^24 (channel default range).
        let mag = (x.abs() as u64) & ((1u64 << 24) - 1);
        let b5 = int_bin(mag, 5);
        let (lo5, hi5) = int_bin_bounds(b5, 5);
        if mag < lo5 || mag > hi5 {
            int_bin_errors += 1;
        }
        seen_s5.insert(b5);

        let mag16 = mag & ((1u64 << 16) - 1);
        let b3 = int_bin(mag16, 3);
        let (lo3, hi3) = int_bin_bounds(b3, 3);
        if mag16 < lo3 || mag16 > hi3 {
            int_bin_errors += 1;
        }
        seen_s3.insert(b3);
    }
    for &b in &seen_s5 {
        let (lo, hi) = int_bin_bounds(b, 5);
        if int_bin(lo, 5) != b || int_bin(hi, 5) != b || int_bin(hi + 1, 5) != b + 1 {
            int_bin_errors += 1;
        }
    }
    for &b in &seen_s3 {
        let (lo, hi) = int_bin_bounds(b, 3);
        if int_bin(lo, 3) != b || int_bin(hi, 3) != b || int_bin(hi + 1, 3) != b + 1 {
            int_bin_errors += 1;
        }
    }

    // KA-800 two-centroid sketch negative control in both orders.
    let sketch_a = two_centroid_sketch(&[0.0, 3.0, 5.0, 9.0]);
    let sketch_b = two_centroid_sketch(&[0.0, 9.0, 5.0, 3.0]);
    let sketch_differs = sketch_a != sketch_b;

    // Apply optional plant for STD-E2E `--verify-plants`.
    if plant.as_deref() == Some("sketch-instead-of-hist") && sketch_differs {
        mismatches += 1;
    }

    let q50_json_bytes = if plant.as_deref() == Some("scalar-quantile") {
        b"41.7".to_vec()
    } else {
        whole_q50
            .to_canonical_bytes()
            .expect("q50 canonical JSON")
            .as_bytes()
            .to_vec()
    };
    let quantile_schema_ok =
        validate_quantile_interval_json(&q50_json_bytes) == Ok(QuantileShape::Hist14);
    let quantile_field_type = if plant.as_deref() == Some("scalar-quantile") {
        "scalar"
    } else {
        "object"
    };

    let (q50_lo, q50_hi) = bin14_bounds_f64(whole_q50.bin).expect("q50 f64 bounds");
    let (q95_lo, q95_hi) = bin14_bounds_f64(whole_q95.bin).expect("q95 f64 bounds");
    let (q100_lo, q100_hi) = bin14_bounds_f64(whole_q100.bin).expect("q100 f64 bounds");

    let mut w = CanonWriter::new();
    w.value()
        .expect("root value")
        .object(|o| {
            o.u64str("bins_compared", bins_compared)?;
            o.u64str("byte_mismatches", byte_mismatches)?;
            o.u64str("count", count as u64)?;
            o.u64str("finite_count", whole.finite_count())?;
            o.str("hist_digest", &whole_digest)?;
            o.u64str("int_bin_errors", int_bin_errors)?;
            o.u64str("int_bin_s3_bins", seen_s3.len() as u64)?;
            o.u64str("int_bin_s5_bins", seen_s5.len() as u64)?;
            o.u64str("mismatches", mismatches)?;
            o.u64str("non_finite_count", whole.non_finite_count())?;
            o.f64_shortest("q100_lower", q100_lo)?;
            o.f64_shortest("q100_upper", q100_hi)?;
            o.f64_shortest("q50_lower", q50_lo)?;
            o.f64_shortest("q50_upper", q50_hi)?;
            o.f64_shortest("q95_lower", q95_lo)?;
            o.f64_shortest("q95_upper", q95_hi)?;
            o.str("quantile_field_type", quantile_field_type)?;
            o.u64str("quantile_mismatches", quantile_mismatches)?;
            o.bool("quantile_schema_ok", quantile_schema_ok)?;
            o.u64str("seed", seed)?;
            o.bool("sketch_differs", sketch_differs)?;
            Ok(())
        })
        .expect("encode summary");
    let summary = w.finish().expect("finish canonical summary");
    let _ = writeln!(
        io::stdout(),
        "{}",
        std::str::from_utf8(summary.as_bytes()).expect("utf8")
    );

    if mismatches == 0
        && byte_mismatches == 0
        && quantile_mismatches == 0
        && int_bin_errors == 0
        && quantile_schema_ok
        && sketch_differs
    {
        ExitCode::SUCCESS
    } else {
        ExitCode::from(1)
    }
}
