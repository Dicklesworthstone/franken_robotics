//! `design_check_survey FIRST COUNT [THREADS]`: random robots, checked and then held on a slope in the referee
//! (RC2-13). Prints one line of JSON for each robot. `scripts/e2e/design_check_any.sh` runs all 200.
#![forbid(unsafe_code)]

#[path = "../tests/design_check_any/survey.rs"]
mod survey;

use std::{
    io::Write as _,
    process::ExitCode,
    sync::atomic::{AtomicU64, Ordering},
};

/// Rule 4 of `AGENTS.md`: at most eight cores.
const MOST_THREADS: usize = 8;

fn main() -> ExitCode {
    let numbers: Option<Vec<u64>> = std::env::args().skip(1).map(|a| a.parse().ok()).collect();
    let (first, count, threads) = match numbers.as_deref() {
        Some(&[first, count]) => (first, count, 1),
        Some(&[first, count, threads]) => (first, count, threads as usize),
        _ => (0, 0, 0),
    };
    let mut out = std::io::stdout().lock();
    if count == 0 || threads == 0 || threads > MOST_THREADS {
        let _ = writeln!(
            out,
            "usage: design_check_survey FIRST COUNT [THREADS up to {MOST_THREADS}]"
        );
        return ExitCode::from(2);
    }
    let next = AtomicU64::new(first);
    let work = || {
        let mut rows = Vec::new();
        loop {
            let index = next.fetch_add(1, Ordering::Relaxed);
            if index >= first + count {
                return rows;
            }
            rows.push((index, survey::row(survey::SEED, index)));
        }
    };
    let mut rows: Vec<_> = std::thread::scope(|s| {
        let running: Vec<_> = (0..threads).map(|_| s.spawn(work)).collect();
        running
            .into_iter()
            .flat_map(|t| t.join().unwrap_or_default())
            .collect()
    });
    rows.sort_by_key(|(index, _)| *index);
    let mut whole = rows.len() as u64 == count;
    for (index, row) in rows {
        let line = match row {
            Ok(row) => row.json(),
            Err(e) => {
                whole = false;
                format!("{{\"index\":{index},\"error\":{:?}}}", e.to_string())
            }
        };
        if writeln!(out, "{line}").is_err() {
            return ExitCode::FAILURE;
        }
    }
    if whole {
        ExitCode::SUCCESS
    } else {
        ExitCode::FAILURE
    }
}
