#![allow(clippy::print_stdout, clippy::print_stderr)]

//! Construct and emit a fixed rectangular-stance candidate with exact arithmetic.
//!
//! cargo run -p frob-lemma --example stance_primal -- /tmp/stance --half-width 3/14
//! frob-verify --json --query /tmp/stance/stance-primal.query.json \
//!     /tmp/stance/stance-primal.frobcert
//!
//! This configurable demonstration is not the mission engine. The library only
//! serializes candidates; construction lives in this example's support module.

#[path = "support/rectangular_stance.rs"]
mod rectangular_stance;

use std::env;
use std::error::Error;
use std::ffi::OsString;
use std::fs::{self, OpenOptions};
use std::io::Write;
use std::path::Path;

use frob_core::evidence::EvidenceClass;
use frob_core::proof::{OrderedPorts, PortId, Ratio};
use frob_lemma::bundle::mission::ForceAuthority;
use frob_lemma::bundle::stance::{LoadBox, StanceContext, write_stance_bundle};
use rectangular_stance::{RectangularStanceInput, construct_rectangular_stance};

fn help() {
    println!("usage: stance_primal <output-directory> [options]");
    println!("  --half-length a      metres, default 1/3");
    println!("  --half-width b       metres, default 3/14");
    println!("  --weight W           newtons, default 400");
    println!("  --px lo hi           first moment in N*m, default -60 60");
    println!("  --py lo hi           first moment in N*m, default -30 30");
    println!("  --capacities c0 c1 c2 c3    newtons, default 160 160 160 160");
    println!("  --floors l0 l1 l2 l3        newtons, default 0 0 0 0");
    println!("Numbers are signed integers or exact fractions p/q. Ports: ++, +-, -+, --.");
    println!(
        "Existing output files are never overwritten. Run frob-verify on the emitted candidate."
    );
}

fn parse_ratio(text: &str) -> Result<Ratio, Box<dyn Error>> {
    if let Some((numerator, denominator)) = text.split_once('/') {
        Ok(Ratio::new(numerator.parse()?, denominator.parse()?)?)
    } else {
        Ok(Ratio::from_int(text.parse()?))
    }
}

fn take_ratios<const N: usize>(
    args: &mut impl Iterator<Item = OsString>,
    flag: &str,
) -> Result<[Ratio; N], Box<dyn Error>> {
    let mut result = [Ratio::zero(); N];
    for value in &mut result {
        let raw = args
            .next()
            .ok_or_else(|| format!("{flag} requires {N} rational values"))?;
        let raw = raw
            .into_string()
            .map_err(|_| format!("{flag} requires UTF-8 rational values"))?;
        *value = parse_ratio(&raw)?;
    }
    Ok(result)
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
    let mut input = RectangularStanceInput {
        context: StanceContext {
            model: "stance:rect4-independent-normal-force".to_owned(),
            ports: OrderedPorts::new(
                ["++", "+-", "-+", "--"]
                    .into_iter()
                    .map(PortId::new)
                    .collect::<Result<_, _>>()?,
            )?,
            authority: ForceAuthority::IndependentNormalForce,
            class: EvidenceClass::Certified,
        },
        half_length_m: Ratio::new(1, 3)?,
        half_width_m: Ratio::new(3, 14)?,
        capacities_newton: [Ratio::from_int(160); 4],
        force_floors_newton: [Ratio::zero(); 4],
        weight_newton: Ratio::from_int(400),
        load_box: LoadBox {
            px: [Ratio::from_int(-60), Ratio::from_int(60)],
            py: [Ratio::from_int(-30), Ratio::from_int(30)],
        },
    };
    while let Some(flag) = args.next() {
        let flag = flag
            .into_string()
            .map_err(|_| "option names must be UTF-8")?;
        match flag.as_str() {
            "--half-length" => input.half_length_m = take_ratios::<1>(&mut args, &flag)?[0],
            "--half-width" => input.half_width_m = take_ratios::<1>(&mut args, &flag)?[0],
            "--weight" => input.weight_newton = take_ratios::<1>(&mut args, &flag)?[0],
            "--px" => input.load_box.px = take_ratios(&mut args, &flag)?,
            "--py" => input.load_box.py = take_ratios(&mut args, &flag)?,
            "--capacities" => input.capacities_newton = take_ratios(&mut args, &flag)?,
            "--floors" => input.force_floors_newton = take_ratios(&mut args, &flag)?,
            _ => return Err(format!("unknown option: {flag}").into()),
        }
    }
    // Construction, including infeasibility and arithmetic failure, precedes I/O.
    let candidate = construct_rectangular_stance(&input)?;
    let written = write_stance_bundle(&candidate)?;
    let directory = std::path::PathBuf::from(directory);
    fs::create_dir_all(&directory)?;
    let bundle_path = directory.join("stance-primal.frobcert");
    let query_path = directory.join("stance-primal.query.json");
    if bundle_path.exists() || query_path.exists() {
        return Err("output file already exists; choose another output directory".into());
    }
    write_new(&bundle_path, &written.bundle_bytes)?;
    write_new(&query_path, &written.query_bytes)?;
    for vertex in &candidate.vertices {
        let forces = vertex
            .forces_newton
            .iter()
            .map(ToString::to_string)
            .collect::<Vec<_>>()
            .join(", ");
        println!(
            "P=({}, {}) N*m: forces [{forces}] N",
            vertex.first_moment[0], vertex.first_moment[1]
        );
    }
    println!("bundle: {}", bundle_path.display());
    println!("query: {}", query_path.display());
    println!("bundle BLAKE3: {}", written.bundle_digest);
    println!("query BLAKE3: {}", written.query_digest);
    println!("single-leaf Merkle root: {}", written.merkle_root);
    println!("Candidate emitted with all authorization flags false and equations_reviewed false.");
    Ok(())
}
