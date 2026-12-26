#![allow(clippy::print_stdout, clippy::print_stderr)] // The table is this program's output.

//! A second enumeration of the fixed-n rules (`N24b-06`, PO-ARENA-03), for comparison with `frob eval preanalyze`:
//! double precision, endpoints from the regularized incomplete beta function, and nothing taken from `frob-arena`.
//!
//! ```text
//! cargo run -p frob-conformance --example preanalysis_reference -- \
//!     --rule paired-clopper-pearson/1 --n 64 --margin 0.05 --level 0.05 --json
//! ```
//! Exits 0 with the table, or 2 when it cannot read its arguments.

use std::process::ExitCode;

use frob_core::id::hash_blob;

pub const PAIRED: &str = "paired-clopper-pearson/1";
pub const DISCORDANCE: &str = "paired-total-discordance/1";
pub const ONE_COUNT: &str = "one-sided-binomial-bound/1";
const ANSWERS: [&str; 4] = ["promote", "inferior", "practical-tie", "inconclusive"];

/// The logarithms of 0! to n!.
fn log_factorials(n: usize) -> Vec<f64> {
    let mut logs = vec![0.0];
    for i in 1..=n {
        logs.push(logs[i - 1] + (i as f64).ln());
    }
    logs
}

/// The continued fraction of the incomplete beta function (DLMF 8.17.22), by Lentz's method.
fn fraction(a: f64, b: f64, x: f64) -> f64 {
    let sound = |v: f64| if v.abs() < 1e-300 { 1e-300 } else { v };
    let mut c = 1.0;
    let mut d = 1.0 / sound(1.0 - (a + b) * x / (a + 1.0));
    let mut value = d;
    for m in 1..=2_000 {
        let m = f64::from(m);
        let even = m * (b - m) * x / ((a + 2.0 * m - 1.0) * (a + 2.0 * m));
        let odd = -(a + m) * (a + b + m) * x / ((a + 2.0 * m) * (a + 2.0 * m + 1.0));
        let before = value;
        for step in [even, odd] {
            d = 1.0 / sound(1.0 + step * d);
            c = sound(1.0 + step / c);
            value *= c * d;
        }
        if (value / before - 1.0).abs() < 1e-16 {
            break;
        }
    }
    value
}

/// I_x(a, b) for whole a and b above zero.
fn incomplete_beta(a: usize, b: usize, x: f64, logs: &[f64]) -> f64 {
    let (p, q) = (a as f64, b as f64);
    let front = logs[a + b - 1] - logs[a - 1] - logs[b - 1] + p * x.ln() + q * (-x).ln_1p();
    if x < (p + 1.0) / (p + q + 2.0) {
        front.exp() * fraction(p, q, x) / p
    } else {
        1.0 - front.exp() * fraction(q, p, 1.0 - x) / q
    }
}

/// The upper Clopper-Pearson endpoint of each count from 0 to n: where P(X <= k) = I_(1-p)(n - k, k + 1) falls to `tail`.
pub fn uppers(n: usize, tail: f64) -> Vec<f64> {
    let logs = log_factorials(n + 1);
    let endpoint = |k: usize| {
        if k == n {
            return 1.0;
        }
        let (mut low, mut high) = (0.0, 1.0);
        for _ in 0..100 {
            let middle = 0.5 * (low + high);
            if middle <= low || middle >= high {
                break;
            }
            if incomplete_beta(n - k, k + 1, 1.0 - middle, &logs) > tail {
                low = middle;
            } else {
                high = middle;
            }
        }
        high
    };
    (0..=n).map(endpoint).collect()
}

/// How many outcomes lead to each answer: prefer the candidate, candidate inferior, practical tie, inconclusive.
pub fn counts(rule: &str, n: usize, margin: f64, level: f64) -> Option<[u32; 4]> {
    let mut found = [0; 4];
    let established = match rule {
        PAIRED => {
            let upper = uppers(n, level / 4.0);
            for a in 0..=n {
                for b in 0..=n - a {
                    let low = 1.0 - upper[n - b] - upper[a];
                    let high = upper[b] - (1.0 - upper[n - a]);
                    let answer = if low > margin {
                        0
                    } else if high < -margin {
                        1
                    } else if low >= -margin && high <= margin {
                        2
                    } else {
                        3
                    };
                    found[answer] += 1;
                }
            }
            return Some(found);
        }
        DISCORDANCE => 2,
        ONE_COUNT => 0,
        _ => return None,
    };
    for upper in uppers(n, level) {
        found[if upper <= margin { established } else { 3 }] += 1;
    }
    Some(found)
}

/// `0.05`, `1/20` or `0.05/2`.
pub fn number(text: &str) -> Option<f64> {
    let plain = |part: &str| {
        let digits = part.bytes().all(|b| b.is_ascii_digit() || b == b'.');
        part.parse::<f64>().ok().filter(|_| digits)
    };
    let (top, bottom) = text.split_once('/').unwrap_or((text, "1"));
    let value = plain(top)? / plain(bottom)?;
    (0.0..1.0).contains(&value).then_some(value)
}

fn table(args: &[String]) -> Option<String> {
    let mut values = [None, None, None, None];
    let mut json = false;
    let mut args = args.iter();
    while let Some(flag) = args.next() {
        let place = match flag.as_str() {
            "--rule" => 0,
            "--n" => 1,
            "--margin" => 2,
            "--level" => 3,
            "--json" => {
                json = true;
                continue;
            }
            _ => return None,
        };
        values[place] = Some(args.next()?.as_str());
    }
    let [Some(rule), Some(n), Some(margin), Some(level)] = values else {
        return None;
    };
    let n: usize = n.parse().ok().filter(|n| (1..=1_024).contains(n))?;
    let level_value = number(level).filter(|level| *level > 0.0)?;
    let found = counts(rule, n, number(margin)?, level_value)?;
    let outcomes: u32 = found.iter().sum();
    let mut rows: Vec<_> = ANSWERS.into_iter().zip(found).collect();
    if !json {
        let rows: Vec<_> = rows.iter().map(|(k, v)| format!("{k} {v}")).collect();
        let rows = rows.join(", ");
        return Some(format!(
            "{rule}, n = {n}, level {level}, margin {margin}: {rows}"
        ));
    }
    rows.sort_unstable();
    let rows: Vec<_> = rows.iter().map(|(k, v)| format!("\"{k}\":{v}")).collect();
    let head = format!("{{\"counts\":{{{}}},", rows.join(","));
    let tail = format!(
        "\"level\":\"{level}\",\"margin\":\"{margin}\",\"n\":{n},\"outcomes\":{outcomes},\"rule\":\"{rule}\"}}"
    );
    let digest = hash_blob(format!("{head}{tail}").as_bytes()).to_hex();
    Some(format!("{head}\"digest\":\"b3:{digest}\",{tail}"))
}

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    match table(&args) {
        Some(table) => {
            println!("{table}");
            ExitCode::SUCCESS
        }
        None => {
            eprintln!(
                "usage: preanalysis_reference --rule {PAIRED} | {DISCORDANCE} | {ONE_COUNT} --n 1..1024 --margin M --level A [--json]"
            );
            ExitCode::from(2)
        }
    }
}
