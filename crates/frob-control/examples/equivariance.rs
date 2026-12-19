//! Exact simulator diagnostics for the two-latch and one-sided strip tasks.
#![forbid(unsafe_code)]

use frob_control::symmetry::{
    fixtures::{Fixture, leg_design, tied_search},
    parity::{Action, StepControl, step_residual},
    patch::Stance,
};
use frob_core::addr::WorldAddr;
use frob_core::canon::CanonWriter;
use frob_core::proof::CanonicalEncoder;
use std::error::Error;
use std::io::{self, Write};
use std::process::ExitCode;

type Outcome<T> = Result<T, Box<dyn Error>>;

fn patch(which: &str, worlds: u32, seed: u64, out: &mut CanonWriter) -> Outcome<bool> {
    if !(1..=1024).contains(&worlds) {
        return Err("invalid patch world count".into());
    }
    let name = match which {
        "terrain" => "fixture:patch-terrain",
        "mech-tied" => "fixture:patch-mech-tied",
        _ => return Err("unknown stance law".into()),
    };
    let law = Fixture::load(name)?;
    let stance = Stance::new(&law)?;
    let mut returns = Vec::new();
    let mut asymmetric = 0;
    let mut worst = 0f64;
    let mut first = None;
    let mut pair = CanonicalEncoder::new();
    pair.str("frob.patch.worlds/1");
    pair.u64(seed);
    for world in 0..worlds {
        let episode = stance.run(WorldAddr::recorded(seed, world, 0))?;
        pair.u32(episode.world.world);
        for mu in episode.friction {
            pair.u64(mu.value().to_bits());
        }
        returns.push(episode.score.value());
        asymmetric += i64::from(episode.asymmetric);
        worst = worst.max(episode.mirror_error.value());
        if episode.mirror_error.value() > 1e-10 || episode.asymmetric != (which == "terrain") {
            first.get_or_insert(world);
        }
    }
    out.value()?.object(|o| {
        o.str("controller_id", &law.identity())?;
        o.u64str("seed", seed)?;
        o.int53("worlds", worlds.into())?;
        o.str("world_digest", &pair.finish_digest().to_hex())?;
        o.int53("asymmetric", asymmetric)?;
        o.f64_shortest("mirror_error", worst)?;
        o.f64_shortest(
            "mean_return",
            returns.iter().sum::<f64>() / f64::from(worlds),
        )?;
        o.array("returns", |a| {
            for r in returns {
                a.push_f64_shortest(r)?;
            }
            Ok(())
        })?;
        if let Some(i) = first {
            o.int53("first_difference", i.into())?;
        }
        Ok(())
    })?;
    Ok(first.is_none())
}

fn diagnostics(args: &[&str], out: &mut CanonWriter) -> Outcome<bool> {
    match args {
        ["tied-search", "--fixture", "two-latch"] => {
            out.write_term(&tied_search()?)?;
            Ok(true)
        }
        [
            "parity",
            "--design",
            "mirrored-leg" | "fixtures/symmetry/mirrored-leg.fbot",
        ] => {
            let group = leg_design("mirrored-leg")?;
            let map = Action::new(&group, 1)?;
            out.value()?.object(|o| {
                o.array("signs", |a| {
                    for &sign in &map.positions().signs[..3] {
                        a.push_int53(sign.into())?;
                    }
                    Ok(())
                })
            })?;
            Ok(true)
        }
        ["in-law-check", "--fixture", "two-latch"] => {
            let check = Fixture::load("fixture:latch-in-law")?.exact_latch_law()?;
            out.value()?.object(|o| {
                o.int53("outcomes", check.count.into())?;
                o.int53("mass_moved", check.moved.into())?;
                o.bool("exact", check.moved == 0)
            })?;
            Ok(check.moved == 0)
        }
        ["step-check", "--signs", which] => {
            let control = match *which {
                "all" => StepControl::FlipAll,
                "none" => StepControl::FlipNone,
                "computed" => StepControl::Computed,
                _ => return Err("unknown sign control".into()),
            };
            let residual = step_residual(control)?.value();
            out.value()?.object(|o| {
                o.str("signs", which)?;
                o.f64_shortest("step_residual", residual)
            })?;
            Ok(residual <= 1e-12)
        }
        ["latch", "--shared-by", mode] => {
            let controller = Fixture::load("fixture:latch-in-law")?;
            let f = match *mode {
                "none" => controller.independent_latches()?,
                "pair" => controller,
                _ => return Err("unknown draw-sharing mode".into()),
            };
            let mut successes = 0;
            let mut first = None;
            for world in 0..10_000 {
                if f.latch(WorldAddr::recorded(1, world, 0))?.success() {
                    successes += 1;
                } else {
                    first.get_or_insert(world);
                }
            }
            out.value()?.object(|o| {
                o.member_term("equivariance", f.mode())?;
                o.int53("worlds", 10_000)?;
                o.int53("successes", successes)?;
                if let Some(i) = first {
                    o.int53("first_difference", i.into())?;
                }
                Ok(())
            })?;
            Ok(successes == 10_000)
        }
        [
            "patch",
            "--controller",
            which,
            "--worlds",
            worlds,
            "--seed",
            seed,
        ] => patch(which, worlds.parse()?, seed.parse()?, out),
        _ => Err("expected tied-search, parity, in-law-check, step-check, latch or patch".into()),
    }
}

fn main() -> Outcome<ExitCode> {
    let args: Vec<_> = std::env::args().skip(1).collect();
    let mut tokens: Vec<_> = args.iter().map(String::as_str).collect();
    if tokens.last() == Some(&"--json") {
        tokens.pop();
    }
    let mut out = CanonWriter::new();
    let passed = diagnostics(&tokens, &mut out)?;
    writeln!(io::stdout().lock(), "{}", out.finish()?.as_str())?;
    Ok(if passed {
        ExitCode::SUCCESS
    } else {
        ExitCode::from(3)
    })
}
