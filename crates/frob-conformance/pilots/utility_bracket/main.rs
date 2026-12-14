#![deny(unsafe_code)]
#![allow(clippy::print_stdout, clippy::print_stderr)]

//! Standalone CLI runner for the `N25e-13` utility-bracket pilot.
//!
//! Usage:
//!   cargo run -p frob-conformance --example pilot_utility_bracket -- \
//!     [--mode complete|incomplete] [--plant-tuned-controller] [--assert-sound] \
//!     [--out-json <path>] [--out-report <path>] [--json]

use std::env;
use std::fs;
use std::path::PathBuf;
use std::process;

use frob_conformance::utility_bracket::{
    ControllerProvenance, Rat, RelaxationMode, family_designs, family_scenarios,
    force_cap_binds_case, run_family_pilot, worked_case,
};
use frob_core::canon::{self, Canonical};

struct SummaryEnvelope<'a> {
    mode: &'a str,
    ok: bool,
    controller_provenance_valid: bool,
    pair_count: usize,
    upper_below_optimum_complete: usize,
    lower_above_optimum: usize,
    false_stops_complete: usize,
    false_stops_incomplete: usize,
    first_violating_pair: String,
    sound_stops_complete: usize,
    total_ordered_comparisons: usize,
    sound_stop_share: String,
    worked_complete_false_stop_vs_060: bool,
    worked_incomplete_false_stop_vs_060: bool,
    worked_u_star: String,
    worked_l: String,
    worked_u_complete: String,
    worked_u_incomplete: String,
    force_cap_u_star: String,
    force_cap_l: String,
    force_cap_u_complete: String,
    force_cap_u_incomplete: String,
}

impl Canonical for SummaryEnvelope<'_> {
    fn write(&self, w: frob_core::canon::Value<'_>) -> Result<(), frob_core::canon::CanonError> {
        w.object(|o| {
            o.bool(
                "controller_provenance_valid",
                self.controller_provenance_valid,
            )?;
            o.int53("false_stops_complete", self.false_stops_complete as i64)?;
            o.int53("false_stops_incomplete", self.false_stops_incomplete as i64)?;
            o.str("first_violating_pair", &self.first_violating_pair)?;
            o.str("force_cap_l", &self.force_cap_l)?;
            o.str("force_cap_u_complete", &self.force_cap_u_complete)?;
            o.str("force_cap_u_incomplete", &self.force_cap_u_incomplete)?;
            o.str("force_cap_u_star", &self.force_cap_u_star)?;
            o.int53("lower_above_optimum", self.lower_above_optimum as i64)?;
            o.str("mode", self.mode)?;
            o.bool("ok", self.ok)?;
            o.int53("pair_count", self.pair_count as i64)?;
            o.str("sound_stop_share", &self.sound_stop_share)?;
            o.int53("sound_stops_complete", self.sound_stops_complete as i64)?;
            o.int53(
                "total_ordered_comparisons",
                self.total_ordered_comparisons as i64,
            )?;
            o.int53(
                "upper_below_optimum_complete",
                self.upper_below_optimum_complete as i64,
            )?;
            o.bool(
                "worked_complete_false_stop_vs_060",
                self.worked_complete_false_stop_vs_060,
            )?;
            o.bool(
                "worked_incomplete_false_stop_vs_060",
                self.worked_incomplete_false_stop_vs_060,
            )?;
            o.str("worked_l", &self.worked_l)?;
            o.str("worked_u_complete", &self.worked_u_complete)?;
            o.str("worked_u_incomplete", &self.worked_u_incomplete)?;
            o.str("worked_u_star", &self.worked_u_star)?;
            Ok(())
        })
    }
}

fn main() {
    let args: Vec<String> = env::args().skip(1).collect();
    let mut mode = RelaxationMode::Complete;
    let mut provenance = ControllerProvenance::Frozen;
    let mut assert_sound = false;
    let mut out_json: Option<PathBuf> = None;
    let mut out_report: Option<PathBuf> = None;
    let mut as_json = false;

    let mut i = 0usize;
    while i < args.len() {
        match args[i].as_str() {
            "--mode" => {
                i += 1;
                if i >= args.len() {
                    eprintln!("pilot_utility_bracket: --mode requires complete|incomplete");
                    process::exit(2);
                }
                mode = match args[i].as_str() {
                    "complete" => RelaxationMode::Complete,
                    "incomplete" => RelaxationMode::IncompleteNoRunUp,
                    other => {
                        eprintln!(
                            "pilot_utility_bracket: unknown --mode `{other}` (expected complete|incomplete)"
                        );
                        process::exit(2);
                    }
                };
            }
            "--plant-tuned-controller" => {
                provenance = ControllerProvenance::TunedAfterSeeingScenario;
            }
            "--assert-sound" => assert_sound = true,
            "--out-json" => {
                i += 1;
                if i >= args.len() {
                    eprintln!("pilot_utility_bracket: --out-json requires a path");
                    process::exit(2);
                }
                out_json = Some(PathBuf::from(&args[i]));
            }
            "--out-report" => {
                i += 1;
                if i >= args.len() {
                    eprintln!("pilot_utility_bracket: --out-report requires a path");
                    process::exit(2);
                }
                out_report = Some(PathBuf::from(&args[i]));
            }
            "--json" => as_json = true,
            other => {
                eprintln!("pilot_utility_bracket: unknown argument `{other}`");
                process::exit(2);
            }
        }
        i += 1;
    }

    let designs = family_designs();
    let scenarios = family_scenarios();
    let run = run_family_pilot(&designs, &scenarios, Rat::one(), provenance);

    if let Some(ref p) = out_json {
        if let Some(parent) = p.parent()
            && !parent.as_os_str().is_empty()
        {
            fs::create_dir_all(parent).unwrap_or_else(|e| {
                eprintln!("pilot_utility_bracket: mkdir `{}`: {e}", parent.display());
                process::exit(2);
            });
        }
        let json_body = run.to_canonical_json().unwrap_or_else(|e| {
            eprintln!("pilot_utility_bracket: canonical JSON error: {e}");
            process::exit(2);
        });
        fs::write(p, format!("{json_body}\n")).unwrap_or_else(|e| {
            eprintln!("pilot_utility_bracket: write `{}`: {e}", p.display());
            process::exit(2);
        });
    }

    if let Some(ref p) = out_report {
        if let Some(parent) = p.parent()
            && !parent.as_os_str().is_empty()
        {
            fs::create_dir_all(parent).unwrap_or_else(|e| {
                eprintln!("pilot_utility_bracket: mkdir `{}`: {e}", parent.display());
                process::exit(2);
            });
        }
        let md = run.render_markdown_report();
        fs::write(p, md.as_bytes()).unwrap_or_else(|e| {
            eprintln!("pilot_utility_bracket: write `{}`: {e}", p.display());
            process::exit(2);
        });
    }

    let ok = run.passes_soundness(mode);
    let (wk_d, wk_s) = worked_case();
    let (fc_d, fc_s) = force_cap_binds_case();
    let wk_pair = run
        .pairs
        .iter()
        .find(|p| p.design.index == wk_d.index && p.scenario.index == wk_s.index);
    let fc_pair = run
        .pairs
        .iter()
        .find(|p| p.design.index == fc_d.index && p.scenario.index == fc_s.index);
    let first_violating_pair = run.first_violating_pair(mode).unwrap_or_default();

    if as_json {
        let env_obj = SummaryEnvelope {
            mode: mode.as_str(),
            ok,
            controller_provenance_valid: run.controller_provenance_valid,
            pair_count: run.pairs.len(),
            upper_below_optimum_complete: run.upper_below_optimum_complete,
            lower_above_optimum: run.lower_above_optimum,
            false_stops_complete: run.false_stops_complete.len(),
            false_stops_incomplete: run.false_stops_incomplete.len(),
            first_violating_pair,
            sound_stops_complete: run.sound_stops_complete,
            total_ordered_comparisons: run.total_ordered_comparisons,
            sound_stop_share: run.sound_stop_share().format_decimal_nearest(4),
            worked_complete_false_stop_vs_060: run.worked_complete_false_stop_vs_060,
            worked_incomplete_false_stop_vs_060: run.worked_incomplete_false_stop_vs_060,
            worked_u_star: wk_pair
                .map(|p| p.u_star.format_decimal_nearest(4))
                .unwrap_or_else(|| "0.0000".to_owned()),
            worked_l: wk_pair
                .map(|p| p.l_utility.format_decimal_nearest(4))
                .unwrap_or_else(|| "0.0000".to_owned()),
            worked_u_complete: wk_pair
                .map(|p| p.u_complete.format_decimal_nearest(4))
                .unwrap_or_else(|| "0.0000".to_owned()),
            worked_u_incomplete: wk_pair
                .map(|p| p.u_incomplete.format_decimal_nearest(4))
                .unwrap_or_else(|| "0.0000".to_owned()),
            force_cap_u_star: fc_pair
                .map(|p| p.u_star.format_decimal_nearest(4))
                .unwrap_or_else(|| "0.0000".to_owned()),
            force_cap_l: fc_pair
                .map(|p| p.l_utility.format_decimal_nearest(4))
                .unwrap_or_else(|| "0.0000".to_owned()),
            force_cap_u_complete: fc_pair
                .map(|p| p.u_complete.format_decimal_nearest(4))
                .unwrap_or_else(|| "0.0000".to_owned()),
            force_cap_u_incomplete: fc_pair
                .map(|p| p.u_incomplete.format_decimal_nearest(4))
                .unwrap_or_else(|| "0.0000".to_owned()),
        };
        let encoded = canon::to_canonical(&env_obj)
            .map(|b| b.as_str().to_owned())
            .unwrap_or_else(|_| "{\"ok\":false}".to_owned());
        println!("{encoded}");
    } else {
        println!(
            "pilot_utility_bracket mode={} ok={} pairs={} false_complete={} false_incomplete={} sound_stops={}/{}",
            mode.as_str(),
            ok,
            run.pairs.len(),
            run.false_stops_complete.len(),
            run.false_stops_incomplete.len(),
            run.sound_stops_complete,
            run.total_ordered_comparisons
        );
    }

    if assert_sound && !ok {
        process::exit(3);
    }
}
