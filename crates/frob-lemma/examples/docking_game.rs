#![allow(clippy::print_stdout, clippy::print_stderr)]

//! Emit a derived threshold-policy candidate for the three-tick docking game.
//!
//! cargo run -p frob-lemma --example docking_game -- /tmp/docking
//! frob-verify --json --query /tmp/docking/docking-game.query.json \
//!     /tmp/docking/docking-game.frobcert
//!
//! This demonstration is not a mission solver. Sensor ambiguity and late arrival
//! are deliberately left to the independent auditor after candidate emission.

#[path = "support/docking_policy.rs"]
mod docking_policy;

use std::env;
use std::error::Error;
use std::ffi::OsString;
use std::fs::{self, OpenOptions};
use std::io::Write;
use std::path::Path;

use docking_policy::derive_two_gain_policy;
use frob_core::evidence::EvidenceClass;
use frob_core::proof::Ratio;
use frob_lemma::bundle::docking::{
    DockingBundleInput, DockingContext, DockingGame, write_docking_bundle,
};

fn help() {
    println!("usage: docking_game <output-directory> [options]");
    println!("  --bound U          command bound in [1/2,1], default 3/4");
    println!("  --epsilon e        nonnegative reading-error radius, default 1/4");
    println!("  --arrival t        packet arrival time >= 1, default 1");
    println!("Numbers are signed integers or exact fractions p/q. Gains are 1 and 2.");
    println!("The candidate is emitted even when observations overlap or the packet is late.");
    println!("Existing files are never overwritten. Run frob-verify to decide the candidate.");
}

fn take_ratio(
    args: &mut impl Iterator<Item = OsString>,
    flag: &str,
) -> Result<Ratio, Box<dyn Error>> {
    let raw = args
        .next()
        .ok_or_else(|| format!("{flag} requires a rational value"))?;
    let raw = raw
        .into_string()
        .map_err(|_| format!("{flag} requires a UTF-8 rational value"))?;
    if let Some((num, den)) = raw.split_once('/') {
        Ok(Ratio::new(num.parse()?, den.parse()?)?)
    } else {
        Ok(Ratio::from_int(raw.parse()?))
    }
}

fn write_new(path: &Path, bytes: &[u8]) -> Result<(), Box<dyn Error>> {
    let mut file = OpenOptions::new().write(true).create_new(true).open(path)?;
    file.write_all(bytes)?;
    file.sync_all()?;
    Ok(())
}

fn main() -> Result<(), Box<dyn Error>> {
    let mut args = env::args_os().skip(1);
    let Some(directory) = args.next() else {
        help();
        return Err("an output directory is required".into());
    };
    if directory == "--help" || directory == "-h" {
        help();
        return Ok(());
    }
    let mut game = DockingGame {
        gains: vec![Ratio::one(), Ratio::from_int(2)],
        command_bound: Ratio::new(3, 4)?,
        reading_error: Ratio::new(1, 4)?,
        packet_arrival_time: Ratio::one(),
    };
    while let Some(flag) = args.next() {
        let flag = flag
            .into_string()
            .map_err(|_| "option names must be UTF-8")?;
        match flag.as_str() {
            "--bound" => game.command_bound = take_ratio(&mut args, &flag)?,
            "--epsilon" => game.reading_error = take_ratio(&mut args, &flag)?,
            "--arrival" => game.packet_arrival_time = take_ratio(&mut args, &flag)?,
            _ => return Err(format!("unknown option: {flag}").into()),
        }
    }
    // Exact construction and structural serialization complete before file I/O.
    let policy = derive_two_gain_policy(game.command_bound, game.reading_error)?;
    let candidate = DockingBundleInput {
        context: DockingContext {
            model: "docking:three-unit-ticks-two-fixed-gains".into(),
            class: EvidenceClass::Certified,
        },
        game,
        policy,
    };
    let written = write_docking_bundle(&candidate)?;
    let directory = std::path::PathBuf::from(directory);
    fs::create_dir_all(&directory)?;
    let bundle_path = directory.join("docking-game.frobcert");
    let query_path = directory.join("docking-game.query.json");
    if bundle_path.exists() || query_path.exists() {
        return Err("output file already exists; choose another output directory".into());
    }
    write_new(&bundle_path, &written.bundle_bytes)?;
    write_new(&query_path, &written.query_bytes)?;
    println!("probe: {}", candidate.policy.probe);
    println!("reading threshold: {}", candidate.policy.threshold);
    println!(
        "reading <= threshold: [{}, {}]",
        candidate.policy.reading_le[0], candidate.policy.reading_le[1]
    );
    println!(
        "reading > threshold: [{}, {}]",
        candidate.policy.reading_gt[0], candidate.policy.reading_gt[1]
    );
    println!("without packet: [0, 0]");
    println!("bundle: {}", bundle_path.display());
    println!("query: {}", query_path.display());
    println!("bundle BLAKE3: {}", written.bundle_digest);
    println!("query BLAKE3: {}", written.query_digest);
    println!("single-leaf Merkle root: {}", written.merkle_root);
    println!("Candidate emitted with all authorization flags false and equations_reviewed false.");
    Ok(())
}
