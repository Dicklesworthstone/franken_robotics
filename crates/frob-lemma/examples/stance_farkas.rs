#![allow(clippy::print_stdout, clippy::print_stderr)]

//! Emit independent-auditor inputs for the documented stance exclusion.
//!
//! cargo run -p frob-lemma --example stance_farkas -- /tmp/stance affine
//! frob-verify --json --query /tmp/stance/stance-affine.query.json \
//!     /tmp/stance/stance-affine.frobcert
//!
//! Modes: fixed (KA-208), affine (v in (14/3,6]), closed-threshold and bad-dual.
//! The last two are deliberately invalid arguments for testing the auditor.
//! Emission constructs a candidate certificate; it does not audit the argument.

use std::env;
use std::error::Error;
use std::fs::{self, OpenOptions};
use std::io::Write;
use std::path::{Path, PathBuf};

use frob_core::evidence::EvidenceClass;
use frob_core::proof::{OrderedPorts, PortId, Ratio};
use frob_lemma::bundle::mission::{
    AffineParameter, FarkasBundleInput, FarkasContext, FarkasRhs, ForceAuthority, ParameterUnit,
    RationalInterval, write_farkas_bundle,
};

fn ratios(values: &[i128]) -> Vec<Ratio> {
    values.iter().copied().map(Ratio::from_int).collect()
}

fn candidate(mode: &str) -> Result<FarkasBundleInput, Box<dyn Error>> {
    let rhs = match mode {
        "fixed" | "bad-dual" => FarkasRhs::Fixed {
            rhs_newton: ratios(&[400, 180, 150]),
        },
        "affine" | "closed-threshold" => FarkasRhs::Affine {
            parameter: AffineParameter {
                name: "v".to_owned(),
                unit: ParameterUnit::InverseMetre,
            },
            offset: ratios(&[400, 180, 0]),
            slope: ratios(&[0, 0, 30]),
            domain: RationalInterval {
                lower: Ratio::new(14, 3)?,
                upper: Ratio::from_int(6),
                lower_closed: mode == "closed-threshold",
                upper_closed: true,
            },
        },
        _ => return Err("mode must be fixed, affine, closed-threshold or bad-dual".into()),
    };
    Ok(FarkasBundleInput {
        context: FarkasContext {
            model: "stance:rect4-normalized-load-vertex".to_owned(),
            ports: OrderedPorts::new(
                ["++", "+-", "-+", "--"]
                    .into_iter()
                    .map(PortId::new)
                    .collect::<Result<_, _>>()?,
            )?,
            authority: ForceAuthority::IndependentNormalForce,
            class: EvidenceClass::Certified,
        },
        matrix: vec![
            ratios(&[1, 1, 1, 1]),
            ratios(&[1, 1, -1, -1]),
            ratios(&[1, -1, 1, -1]),
        ],
        capacities_newton: ratios(&[160; 4]),
        force_floors_newton: ratios(&[0; 4]),
        multipliers: vec![
            Ratio::zero(),
            Ratio::new(1, 2)?,
            Ratio::new(1, if mode == "bad-dual" { 3 } else { 2 })?,
        ],
        rhs,
    })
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
        return Err(
            "usage: stance_farkas <output-directory> [fixed|affine|closed-threshold|bad-dual]"
                .into(),
        );
    };
    if directory == "--help" || directory == "-h" {
        println!(
            "usage: stance_farkas <output-directory> [fixed|affine|closed-threshold|bad-dual]"
        );
        println!("Default mode: affine. Existing output files are never overwritten.");
        println!(
            "Emission prepares a candidate bundle and its offered query; run frob-verify to audit them."
        );
        return Ok(());
    }
    let mode = args
        .next()
        .map(|arg| arg.into_string())
        .transpose()
        .map_err(|_| "mode must be UTF-8")?
        .unwrap_or_else(|| "affine".to_owned());
    if args.next().is_some() {
        return Err("unexpected argument after mode".into());
    }
    let written = write_farkas_bundle(&candidate(&mode)?)?;
    let directory = PathBuf::from(directory);
    fs::create_dir_all(&directory)?;
    let bundle_path = directory.join(format!("stance-{mode}.frobcert"));
    let query_path = directory.join(format!("stance-{mode}.query.json"));
    if bundle_path.exists() || query_path.exists() {
        return Err("output file already exists; choose another output directory".into());
    }
    write_new(&bundle_path, &written.bundle_bytes)?;
    write_new(&query_path, &written.query_bytes)?;
    println!("bundle: {}", bundle_path.display());
    println!("query: {}", query_path.display());
    println!("bundle BLAKE3: {}", written.bundle_digest);
    println!("query BLAKE3: {}", written.query_digest);
    println!("single-leaf Merkle root: {}", written.merkle_root);
    println!("Candidate emitted with all authorization flags false and equations_reviewed false.");
    Ok(())
}
