//! `xtask check-generated`: regenerates registry-derived artifacts and checks
//! committed outputs byte-for-byte (or by manifest BLAKE3 digest for derived
//! kernels) under rule L-8 and INV-SPARK-08 (bead `N34p4-03`, GATE-WS-01 plant 5).
//!
//! Pure in check mode (writes nothing); `--write` atomically rewrites only
//! `Regenerate`-mode outputs in the outputs column. `Digest` and `Authored`
//! files are read-only. Determinism class D0, zero
//! `unsafe`, prints nothing (rule L-7), never deletes files (COMMON.md 9b).

use std::collections::{BTreeMap, BTreeSet};
use std::fs::{self, File};
use std::io::Write;
use std::path::Path;
use std::sync::atomic::{AtomicU64, Ordering};

use crate::cli::{CheckContext, CheckError, CheckOutcome};
use crate::crate_map::Finding;
use crate::generate::{
    BUILTIN_GENERATORS, ExpectedMarker, GeneratorMode, GeneratorOutput, GeneratorRow, OutputKind,
    RULE_DIFFERS, RULE_DIGEST, RULE_MARKER_MISSING, RULE_MISSING, RULE_ORPHAN, RULE_STATUS_INVALID,
    admission_doc, expand_globs,
};
use crate::report::FactValue;
use crate::status_table;

/// Schema identifier for the `check-generated` facts block (`N34p4-03`).
pub const CHECK_GENERATED_FACTS_SCHEMA: &str = "frob.check-generated/1";

/// Complete closed set of finding rule identifiers owned exclusively by `check-generated`.
pub const OWNED_RULES: &[&str] = &[
    RULE_DIFFERS,
    RULE_MISSING,
    RULE_ORPHAN,
    RULE_DIGEST,
    RULE_MARKER_MISSING,
    RULE_STATUS_INVALID,
];

/// CLI handler registered in `src/main.rs`'s static `COMMANDS` array.
pub fn run_command(ctx: &CheckContext) -> Result<CheckOutcome, CheckError> {
    let (write_mode, rows) = parse_args(&ctx.extra_args).map_err(CheckError::Usage)?;
    run_check_with_known_owners(&ctx.repo_root, &rows, BUILTIN_GENERATORS, write_mode)
}

/// Parse `--write` and optional `--generator <name>` flags for isolated checks.
///
/// Repeated `--generator` flags accumulate and are emitted in canonical
/// [`BUILTIN_GENERATORS`] order without duplicates.
fn parse_args(extra: &[String]) -> Result<(bool, Vec<GeneratorRow>), String> {
    let mut write_mode = false;
    let mut selected_names: BTreeSet<&'static str> = BTreeSet::new();
    let mut args = extra.iter();
    while let Some(arg) = args.next() {
        match arg.as_str() {
            "--write" => write_mode = true,
            "--generator" => {
                let name = args.next().ok_or("--generator requires a generator name")?;
                let selected = BUILTIN_GENERATORS
                    .iter()
                    .find(|row| row.name == name)
                    .ok_or_else(|| format!("unknown check-generated generator `{name}`"))?;
                selected_names.insert(selected.name);
            }
            _ => return Err(format!("unknown check-generated flag `{arg}`")),
        }
    }
    let rows = if selected_names.is_empty() {
        BUILTIN_GENERATORS.to_vec()
    } else {
        BUILTIN_GENERATORS
            .iter()
            .copied()
            .filter(|row| selected_names.contains(row.name))
            .collect()
    };
    Ok((write_mode, rows))
}

/// Execute `check-generated` over `rows` on `repo_root`.
///
/// Parameterized by `rows` so both the built-in rows and synthetic
/// multi-glob test rows execute through the exact same code path.
pub fn run_check(
    repo_root: &Path,
    rows: &[GeneratorRow],
    write_mode: bool,
) -> Result<CheckOutcome, CheckError> {
    run_check_with_known_owners(repo_root, rows, rows, write_mode)
}

fn run_check_with_known_owners(
    repo_root: &Path,
    rows: &[GeneratorRow],
    known_owner_rows: &[GeneratorRow],
    write_mode: bool,
) -> Result<CheckOutcome, CheckError> {
    let mut findings: Vec<Finding> = Vec::new();
    let mut registered_paths: BTreeSet<String> = BTreeSet::new();
    let mut written_files: Vec<String> = Vec::new();
    let mut row_facts: Vec<FactValue> = Vec::with_capacity(rows.len());
    let mut checked_files: usize = 0;
    let mut digest_files_checked: usize = 0;

    for row in rows {
        if row.mode == GeneratorMode::Authored {
            registered_paths.extend(row.input_globs.iter().map(|&path| path.to_owned()));
        }
        let inputs = expand_globs(repo_root, row.input_globs);
        let mut produced_paths: Vec<String> = Vec::new();
        let mut rf = BTreeMap::new();

        match (row.run)(repo_root, &inputs) {
            Ok(
                output @ (GeneratorOutput::Regenerated(_)
                | GeneratorOutput::RegeneratedWithFacts(..)),
            ) => {
                let files = match output {
                    GeneratorOutput::Regenerated(files) => files,
                    GeneratorOutput::RegeneratedWithFacts(files, facts) => {
                        rf = facts;
                        files
                    }
                    GeneratorOutput::Digests(_) | GeneratorOutput::Authored(_) => unreachable!(),
                };
                for gf in files {
                    registered_paths.insert(gf.rel_path.clone());
                    produced_paths.push(gf.rel_path.clone());
                    checked_files += 1;

                    let abs = repo_root.join(&gf.rel_path);
                    match gf.kind {
                        OutputKind::WholeFile => {
                            if write_mode {
                                atomic_write_bytes(&abs, &gf.bytes).map_err(|e| {
                                    CheckError::Fault(format!(
                                        "failed writing `{}`: {e}",
                                        gf.rel_path
                                    ))
                                })?;
                                written_files.push(gf.rel_path.clone());
                            } else if !abs.is_file() {
                                findings.push(Finding {
                                    rule: RULE_MISSING,
                                    subject: row.name.to_owned(),
                                    path: gf.rel_path.clone(),
                                    line: None,
                                    message: format!(
                                        "generated file `{}` is missing (generator `{}`)",
                                        gf.rel_path, row.name
                                    ),
                                    repair: "run `cargo xtask check-generated --write` to regenerate outputs"
                                        .to_owned(),
                                });
                            } else {
                                let actual = fs::read(&abs).map_err(|e| {
                                    CheckError::Fault(format!(
                                        "failed reading `{}`: {e}",
                                        gf.rel_path
                                    ))
                                })?;
                                if !has_expected_marker(&actual, &gf.marker) {
                                    findings.push(Finding {
                                        rule: RULE_MARKER_MISSING,
                                        subject: row.name.to_owned(),
                                        path: gf.rel_path.clone(),
                                        line: Some(1),
                                        message: format!(
                                            "generated file `{}` is missing its generator marker (generator `{}`)",
                                            gf.rel_path, row.name
                                        ),
                                        repair: "run `cargo xtask check-generated --write` to restore the generated header and contents".to_owned(),
                                    });
                                }
                                if actual != gf.bytes {
                                    let line_no = first_diff_line_bytes(&actual, &gf.bytes);
                                    findings.push(Finding {
                                        rule: RULE_DIFFERS,
                                        subject: row.name.to_owned(),
                                        path: gf.rel_path.clone(),
                                        line: Some(line_no),
                                        message: format!(
                                            "generated file `{}` differs from generator `{}` at line {line_no}",
                                            gf.rel_path, row.name
                                        ),
                                        repair: "do not edit generated files by hand; run `cargo xtask check-generated --write`".to_owned(),
                                    });
                                }
                            }
                        }
                        OutputKind::ReadmeStatusBlock => {
                            let expected_block = String::from_utf8(gf.bytes).map_err(|e| {
                                CheckError::Fault(format!("non-UTF-8 status block: {e}"))
                            })?;
                            if !abs.is_file() {
                                findings.push(Finding {
                                    rule: RULE_MISSING,
                                    subject: row.name.to_owned(),
                                    path: gf.rel_path.clone(),
                                    line: None,
                                    message: format!(
                                        "target file `{}` is missing for generator `{}`",
                                        gf.rel_path, row.name
                                    ),
                                    repair: "restore README.md with `<!-- status:begin -->` and `<!-- status:end -->` markers".to_owned(),
                                });
                                continue;
                            }
                            let readme_text = fs::read_to_string(&abs).map_err(|e| {
                                CheckError::Fault(format!("failed reading `{}`: {e}", gf.rel_path))
                            })?;
                            let Ok((before, actual_block, after, first_inner_line)) =
                                status_table::split_readme_status_block(&readme_text)
                            else {
                                findings.push(Finding {
                                    rule: RULE_MARKER_MISSING,
                                    subject: row.name.to_owned(),
                                    path: gf.rel_path.clone(),
                                    line: Some(1),
                                    message: format!(
                                        "`{}` is missing valid `<!-- status:begin -->` / `<!-- status:end -->` markers",
                                        gf.rel_path
                                    ),
                                    repair: "restore the `<!-- status:begin -->` and `<!-- status:end -->` markers in README.md".to_owned(),
                                });
                                continue;
                            };
                            if write_mode {
                                let mut updated = String::with_capacity(
                                    before.len() + expected_block.len() + after.len(),
                                );
                                updated.push_str(before);
                                updated.push_str(&expected_block);
                                updated.push_str(after);
                                atomic_write_bytes(&abs, updated.as_bytes()).map_err(|e| {
                                    CheckError::Fault(format!(
                                        "failed writing `{}`: {e}",
                                        gf.rel_path
                                    ))
                                })?;
                                written_files.push(gf.rel_path.clone());
                            } else if actual_block != expected_block {
                                let offset = first_diff_offset_str(actual_block, &expected_block);
                                let line_no =
                                    u32::try_from(first_inner_line + offset).unwrap_or(u32::MAX);
                                findings.push(Finding {
                                    rule: RULE_DIFFERS,
                                    subject: row.name.to_owned(),
                                    path: gf.rel_path.clone(),
                                    line: Some(line_no),
                                    message: format!(
                                        "generated status block in `{}` differs from registries/gates.toml at line {line_no}",
                                        gf.rel_path
                                    ),
                                    repair: "do not edit the README status block by hand; run `cargo xtask check-generated --write`".to_owned(),
                                });
                            }
                        }
                        OutputKind::ReadmeCratesBlock => {
                            let expected_block = String::from_utf8(gf.bytes).map_err(|e| {
                                CheckError::Fault(format!("non-UTF-8 crates block: {e}"))
                            })?;
                            if !abs.is_file() {
                                findings.push(Finding {
                                    rule: RULE_MISSING,
                                    subject: row.name.to_owned(),
                                    path: gf.rel_path.clone(),
                                    line: None,
                                    message: format!(
                                        "target file `{}` is missing for generator `{}`",
                                        gf.rel_path, row.name
                                    ),
                                    repair: "restore README.md with `<!-- crates:begin -->` and `<!-- crates:end -->` markers".to_owned(),
                                });
                                continue;
                            }
                            let readme_text = fs::read_to_string(&abs).map_err(|e| {
                                CheckError::Fault(format!("failed reading `{}`: {e}", gf.rel_path))
                            })?;
                            let Ok((before, actual_block, after, first_inner_line)) =
                                crate::generate::crate_status::split_readme_crates_block(
                                    &readme_text,
                                )
                            else {
                                findings.push(Finding {
                                    rule: RULE_MARKER_MISSING,
                                    subject: row.name.to_owned(),
                                    path: gf.rel_path.clone(),
                                    line: Some(1),
                                    message: format!(
                                        "`{}` is missing valid `<!-- crates:begin -->` / `<!-- crates:end -->` markers",
                                        gf.rel_path
                                    ),
                                    repair: "restore the `<!-- crates:begin -->` and `<!-- crates:end -->` markers in README.md".to_owned(),
                                });
                                continue;
                            };
                            if write_mode {
                                let mut updated = String::with_capacity(
                                    before.len() + expected_block.len() + after.len(),
                                );
                                updated.push_str(before);
                                updated.push_str(&expected_block);
                                updated.push_str(after);
                                atomic_write_bytes(&abs, updated.as_bytes()).map_err(|e| {
                                    CheckError::Fault(format!(
                                        "failed writing `{}`: {e}",
                                        gf.rel_path
                                    ))
                                })?;
                                written_files.push(gf.rel_path.clone());
                            } else if actual_block != expected_block {
                                let offset = first_diff_offset_str(actual_block, &expected_block);
                                let line_no =
                                    u32::try_from(first_inner_line + offset).unwrap_or(u32::MAX);
                                let diff_crates =
                                    crate::generate::crate_status::differing_crate_names(
                                        actual_block,
                                        &expected_block,
                                    );
                                let detail = if diff_crates.is_empty() {
                                    String::new()
                                } else {
                                    let joined = diff_crates
                                        .iter()
                                        .map(|c| format!("`{c}`"))
                                        .collect::<Vec<_>>()
                                        .join(", ");
                                    format!(" (crates: {joined})")
                                };
                                findings.push(Finding {
                                    rule: RULE_DIFFERS,
                                    subject: row.name.to_owned(),
                                    path: gf.rel_path.clone(),
                                    line: Some(line_no),
                                    message: format!(
                                        "generated crate status block in `{}` differs from workspace metadata at line {line_no}{detail}",
                                        gf.rel_path
                                    ),
                                    repair: "do not edit the README crate status block by hand; run `cargo xtask check-generated --generator crate-status-table --write`".to_owned(),
                                });
                            }
                        }
                        OutputKind::ReadmeBetsBlock => {
                            let expected_block = String::from_utf8(gf.bytes).map_err(|e| {
                                CheckError::Fault(format!("non-UTF-8 bets block: {e}"))
                            })?;
                            if !abs.is_file() {
                                findings.push(Finding {
                                    rule: RULE_MISSING,
                                    subject: row.name.to_owned(),
                                    path: gf.rel_path.clone(),
                                    line: None,
                                    message: format!(
                                        "target file `{}` is missing for generator `{}`",
                                        gf.rel_path, row.name
                                    ),
                                    repair: "restore README.md with `<!-- bets:begin -->` and `<!-- bets:end -->` markers".to_owned(),
                                });
                                continue;
                            }
                            let readme_text = fs::read_to_string(&abs).map_err(|e| {
                                CheckError::Fault(format!("failed reading `{}`: {e}", gf.rel_path))
                            })?;
                            let Ok((before, actual_block, after, first_inner_line)) =
                                crate::bets::split_readme_bets_block(&readme_text)
                            else {
                                findings.push(Finding {
                                    rule: RULE_MARKER_MISSING,
                                    subject: row.name.to_owned(),
                                    path: gf.rel_path.clone(),
                                    line: Some(1),
                                    message: format!(
                                        "`{}` is missing valid `<!-- bets:begin -->` / `<!-- bets:end -->` markers",
                                        gf.rel_path
                                    ),
                                    repair: "restore the `<!-- bets:begin -->` and `<!-- bets:end -->` markers in README.md".to_owned(),
                                });
                                continue;
                            };
                            if write_mode {
                                let mut updated = String::with_capacity(
                                    before.len() + expected_block.len() + after.len(),
                                );
                                updated.push_str(before);
                                updated.push_str(&expected_block);
                                updated.push_str(after);
                                atomic_write_bytes(&abs, updated.as_bytes()).map_err(|e| {
                                    CheckError::Fault(format!(
                                        "failed writing `{}`: {e}",
                                        gf.rel_path
                                    ))
                                })?;
                                written_files.push(gf.rel_path.clone());
                            } else if actual_block != expected_block {
                                let offset = first_diff_offset_str(actual_block, &expected_block);
                                let line_no =
                                    u32::try_from(first_inner_line + offset).unwrap_or(u32::MAX);
                                findings.push(Finding {
                                    rule: RULE_DIFFERS,
                                    subject: row.name.to_owned(),
                                    path: gf.rel_path.clone(),
                                    line: Some(line_no),
                                    message: format!(
                                        "generated bets block in `{}` differs from crates/frob-conformance/registry/bets.toml at line {line_no}",
                                        gf.rel_path
                                    ),
                                    repair: "do not edit the README bets block by hand; run `cargo xtask check-generated --write`".to_owned(),
                                });
                            }
                        }
                        OutputKind::ReadmeGoalsBlock => {
                            let expected_block = String::from_utf8(gf.bytes).map_err(|e| {
                                CheckError::Fault(format!("non-UTF-8 goals block: {e}"))
                            })?;
                            if !abs.is_file() {
                                findings.push(Finding {
                                    rule: RULE_MISSING,
                                    subject: row.name.to_owned(),
                                    path: gf.rel_path.clone(),
                                    line: None,
                                    message: format!(
                                        "target file `{}` is missing for generator `{}`",
                                        gf.rel_path, row.name
                                    ),
                                    repair: "restore README.md with `<!-- goals:begin -->` and `<!-- goals:end -->` markers".to_owned(),
                                });
                                continue;
                            }
                            let readme_text = fs::read_to_string(&abs).map_err(|e| {
                                CheckError::Fault(format!("failed reading `{}`: {e}", gf.rel_path))
                            })?;
                            let Ok((before, actual_block, after, first_inner_line)) =
                                crate::generate::goals::print::split_readme_goals_block(
                                    &readme_text,
                                )
                            else {
                                findings.push(Finding {
                                    rule: RULE_MARKER_MISSING,
                                    subject: row.name.to_owned(),
                                    path: gf.rel_path.clone(),
                                    line: Some(1),
                                    message: format!(
                                        "`{}` is missing valid `<!-- goals:begin -->` / `<!-- goals:end -->` markers",
                                        gf.rel_path
                                    ),
                                    repair: "restore the `<!-- goals:begin -->` and `<!-- goals:end -->` markers in README.md".to_owned(),
                                });
                                continue;
                            };
                            if write_mode {
                                let mut updated = String::with_capacity(
                                    before.len() + expected_block.len() + after.len(),
                                );
                                updated.push_str(before);
                                updated.push_str(&expected_block);
                                updated.push_str(after);
                                atomic_write_bytes(&abs, updated.as_bytes()).map_err(|e| {
                                    CheckError::Fault(format!(
                                        "failed writing `{}`: {e}",
                                        gf.rel_path
                                    ))
                                })?;
                                written_files.push(gf.rel_path.clone());
                            } else if actual_block != expected_block {
                                let offset = first_diff_offset_str(actual_block, &expected_block);
                                let line_no =
                                    u32::try_from(first_inner_line + offset).unwrap_or(u32::MAX);
                                findings.push(Finding {
                                    rule: RULE_DIFFERS,
                                    subject: row.name.to_owned(),
                                    path: gf.rel_path.clone(),
                                    line: Some(line_no),
                                    message: format!(
                                        "generated goals block in `{}` differs from registries/goals.toml at line {line_no}",
                                        gf.rel_path
                                    ),
                                    repair: "do not edit the README goals block by hand; run `cargo xtask check-generated --write`".to_owned(),
                                });
                            }
                        }
                        OutputKind::SourcesSummaryBlock => {
                            let expected_block = String::from_utf8(gf.bytes).map_err(|e| {
                                CheckError::Fault(format!("non-UTF-8 sources summary block: {e}"))
                            })?;
                            if !abs.is_file() {
                                findings.push(Finding {
                                    rule: RULE_MISSING,
                                    subject: row.name.to_owned(),
                                    path: gf.rel_path.clone(),
                                    line: None,
                                    message: format!(
                                        "target file `{}` is missing for generator `{}`",
                                        gf.rel_path, row.name
                                    ),
                                    repair: "restore docs/SOURCES.md with `<!-- sources-summary:begin -->` and `<!-- sources-summary:end -->` markers".to_owned(),
                                });
                                continue;
                            }
                            let doc_text = fs::read_to_string(&abs).map_err(|e| {
                                CheckError::Fault(format!("failed reading `{}`: {e}", gf.rel_path))
                            })?;
                            let Ok((before, actual_block, after, first_inner_line)) =
                                crate::generate::sources_summary::split_sources_summary_block(
                                    &doc_text,
                                )
                            else {
                                findings.push(Finding {
                                    rule: RULE_MARKER_MISSING,
                                    subject: row.name.to_owned(),
                                    path: gf.rel_path.clone(),
                                    line: Some(1),
                                    message: format!(
                                        "`{}` is missing valid `<!-- sources-summary:begin -->` / `<!-- sources-summary:end -->` markers",
                                        gf.rel_path
                                    ),
                                    repair: "restore the `<!-- sources-summary:begin -->` and `<!-- sources-summary:end -->` markers in docs/SOURCES.md".to_owned(),
                                });
                                continue;
                            };
                            if write_mode {
                                let mut updated = String::with_capacity(
                                    before.len() + expected_block.len() + after.len(),
                                );
                                updated.push_str(before);
                                updated.push_str(&expected_block);
                                updated.push_str(after);
                                atomic_write_bytes(&abs, updated.as_bytes()).map_err(|e| {
                                    CheckError::Fault(format!(
                                        "failed writing `{}`: {e}",
                                        gf.rel_path
                                    ))
                                })?;
                                written_files.push(gf.rel_path.clone());
                            } else if actual_block != expected_block {
                                let offset = first_diff_offset_str(actual_block, &expected_block);
                                let line_no =
                                    u32::try_from(first_inner_line + offset).unwrap_or(u32::MAX);
                                findings.push(Finding {
                                    rule: RULE_DIFFERS,
                                    subject: row.name.to_owned(),
                                    path: gf.rel_path.clone(),
                                    line: Some(line_no),
                                    message: format!(
                                        "generated sources summary block in `{}` differs from registries/sources.toml at line {line_no}",
                                        gf.rel_path
                                    ),
                                    repair: "do not edit the docs/SOURCES.md summary block by hand; run `cargo xtask check-generated --generator sources-summary --write`".to_owned(),
                                });
                            }
                        }
                    }
                }
            }
            Ok(GeneratorOutput::Digests(expectations)) => {
                // Digest mode NEVER rewrites files, even under `--write`.
                for exp in expectations {
                    registered_paths.insert(exp.rel_path.clone());
                    produced_paths.push(exp.rel_path.clone());
                    digest_files_checked += 1;

                    let abs = repo_root.join(&exp.rel_path);
                    if !abs.is_file() {
                        findings.push(Finding {
                            rule: RULE_MISSING,
                            subject: exp.subject.clone(),
                            path: exp.rel_path.clone(),
                            line: None,
                            message: format!(
                                "derived kernel file `{}` declared in registries/kernels.toml is missing",
                                exp.rel_path
                            ),
                            repair: "re-run the symbolic derivation lane (`derive/frob-derive`) to regenerate the kernel".to_owned(),
                        });
                        continue;
                    }
                    let actual = fs::read(&abs).map_err(|e| {
                        CheckError::Fault(format!("failed reading `{}`: {e}", exp.rel_path))
                    })?;
                    if !has_kernel_generated_marker(&actual) {
                        findings.push(Finding {
                            rule: RULE_MARKER_MISSING,
                            subject: exp.subject.clone(),
                            path: exp.rel_path.clone(),
                            line: Some(1),
                            message: format!(
                                "generated kernel file `{}` lacks a `@generated` first-line marker",
                                exp.rel_path
                            ),
                            repair: "regenerate the kernel from derive/frob-derive so line 1 carries `@generated`".to_owned(),
                        });
                    }
                    let actual_hex = fs_blake3::hash_bytes(&actual).to_hex();
                    if actual_hex != exp.expected_blake3 {
                        findings.push(Finding {
                            rule: RULE_DIGEST,
                            subject: exp.subject.clone(),
                            path: exp.rel_path.clone(),
                            line: None,
                            message: format!(
                                "kernel `{}` (`{}`) BLAKE3 `b3:{actual_hex}` differs from manifest digest `b3:{}`",
                                exp.subject, exp.rel_path, exp.expected_blake3
                            ),
                            repair: "never hand-edit generated kernel arithmetic; re-derive through derive/frob-derive (INV-SPARK-08)".to_owned(),
                        });
                    }
                }
            }
            Ok(GeneratorOutput::Authored(paths)) => {
                checked_files += paths.len();
                rf.insert(
                    "authored".to_owned(),
                    FactValue::str_array(paths.iter().cloned()),
                );
            }
            Err(err) => {
                findings.push(Finding {
                    rule: err.rule,
                    subject: err.subject,
                    path: err.path,
                    line: None,
                    message: err.message,
                    repair: err.repair,
                });
            }
        }

        rf.insert("name".to_owned(), FactValue::str(row.name));
        rf.insert("mode".to_owned(), FactValue::str(row.mode.as_str()));
        rf.insert(
            "inputs".to_owned(),
            FactValue::str_array(row.input_globs.iter().copied()),
        );
        rf.insert(
            "outputs".to_owned(),
            FactValue::str_array(produced_paths.iter().cloned()),
        );
        row_facts.push(FactValue::Object(rf));
    }

    // Orphan check: strictly over wildcard output_globs declared by rows (never touches
    // hand-written schemas under schemas/registries/, schemas/demo.schema.json,
    // schemas/contract.schema.json, schemas/xtask.report.schema.json, etc.).
    // When running a subset via `--generator`, literal paths owned by unselected sibling
    // rows in `known_owner_rows` remain recognized owners so they are not misreported as
    // orphans under a sibling's wildcard glob (e.g. `schemas/frob.*.json`).
    let selected_names: BTreeSet<&str> = rows.iter().map(|r| r.name).collect();
    for sibling in known_owner_rows {
        if selected_names.contains(sibling.name) {
            continue;
        }
        let owner_globs = if sibling.mode == GeneratorMode::Authored {
            sibling.input_globs
        } else {
            sibling.output_globs
        };
        for &g in owner_globs {
            if !g.contains('*') {
                registered_paths.insert(g.replace('\\', "/"));
            }
        }
    }
    let mut wildcard_globs: Vec<&str> = Vec::new();
    for row in rows {
        for &g in row.output_globs {
            if g.contains('*') {
                wildcard_globs.push(g);
            }
        }
    }
    for rel_pb in expand_globs(repo_root, &wildcard_globs) {
        let rel = rel_pb.to_string_lossy().replace('\\', "/");
        if !registered_paths.contains(&rel) {
            findings.push(Finding {
                rule: RULE_ORPHAN,
                subject: rel.clone(),
                path: rel.clone(),
                line: None,
                message: format!(
                    "file `{rel}` in a generated directory has no registered owner"
                ),
                repair: "register the file's producer or authored owner, or remove the stale file with owner approval".to_owned(),
            });
        }
    }

    // Ensure rows in facts are deterministically ordered and written_files sorted.
    written_files.sort();
    written_files.dedup();

    let mut facts = BTreeMap::new();
    facts.insert(
        "schema".to_owned(),
        FactValue::str(CHECK_GENERATED_FACTS_SCHEMA),
    );
    facts.insert("write_mode".to_owned(), FactValue::Bool(write_mode));
    facts.insert("rows".to_owned(), FactValue::Array(row_facts));
    facts.insert(
        "checked_files".to_owned(),
        FactValue::int_usize(checked_files),
    );
    facts.insert(
        "digest_files_checked".to_owned(),
        FactValue::int_usize(digest_files_checked),
    );
    facts.insert(
        "written_files".to_owned(),
        FactValue::str_array(written_files),
    );

    Ok(CheckOutcome { findings, facts })
}

// ============================================================================
// Marker checking, line-diff calculation, and atomic writing helpers
// ============================================================================

fn has_expected_marker(bytes: &[u8], marker: &ExpectedMarker) -> bool {
    let Ok(text) = std::str::from_utf8(bytes) else {
        return false;
    };
    match marker {
        ExpectedMarker::LinePrefix(prefix) => {
            text.lines().next().is_some_and(|l| l.starts_with(prefix))
        }
        ExpectedMarker::JsonGeneratedComment => text.lines().take(8).any(|l| {
            (l.contains("\"$comment\"") && l.contains("@generated"))
                || (l.contains("\"description\"") && l.contains("Generated from "))
        }),
        ExpectedMarker::ReadmeStatusMarkers => {
            status_table::split_readme_status_block(text).is_ok()
        }
        ExpectedMarker::ReadmeCratesMarkers => {
            crate::generate::crate_status::split_readme_crates_block(text).is_ok()
        }
        ExpectedMarker::ReadmeBetsMarkers => crate::bets::split_readme_bets_block(text).is_ok(),
        ExpectedMarker::ReadmeGoalsMarkers => {
            crate::generate::goals::print::split_readme_goals_block(text).is_ok()
        }
        ExpectedMarker::SourcesSummaryMarkers => {
            crate::generate::sources_summary::split_sources_summary_block(text).is_ok()
        }
        ExpectedMarker::AdmissionDocHeader => {
            text.starts_with(admission_doc::FIRST_COMMIT_HEADER)
                && text.contains(admission_doc::STATUS_TABLE_HEADING)
        }
    }
}

fn has_kernel_generated_marker(bytes: &[u8]) -> bool {
    let Ok(text) = std::str::from_utf8(bytes) else {
        return false;
    };
    text.lines().next().is_some_and(|first| {
        let t = first.trim_start();
        (t.starts_with("//") || t.starts_with("/*") || t.starts_with('#'))
            && t.contains("@generated")
    })
}

fn first_diff_line_bytes(actual: &[u8], expected: &[u8]) -> u32 {
    let a = String::from_utf8_lossy(actual);
    let e = String::from_utf8_lossy(expected);
    u32::try_from(first_diff_offset_str(&a, &e) + 1).unwrap_or(u32::MAX)
}

fn first_diff_offset_str(actual: &str, expected: &str) -> usize {
    let a_lines: Vec<&str> = actual.split('\n').collect();
    let e_lines: Vec<&str> = expected.split('\n').collect();
    let max_len = a_lines.len().max(e_lines.len());
    for i in 0..max_len {
        if a_lines.get(i) != e_lines.get(i) {
            return i;
        }
    }
    0
}

fn atomic_write_bytes(dest: &Path, bytes: &[u8]) -> Result<(), String> {
    if let Some(parent) = dest.parent() {
        fs::create_dir_all(parent).map_err(|e| format!("create_dir_all: {e}"))?;
    }
    static SEQ: AtomicU64 = AtomicU64::new(0);
    let seq = SEQ.fetch_add(1, Ordering::Relaxed);
    let name = dest
        .file_name()
        .and_then(|s| s.to_str())
        .unwrap_or("generated");
    let tmp = dest.with_file_name(format!(".{name}-{}-{seq}.tmp", std::process::id()));
    let mut f = File::create(&tmp).map_err(|e| format!("create temp: {e}"))?;
    f.write_all(bytes)
        .and_then(|()| f.sync_all())
        .map_err(|e| format!("write/sync temp: {e}"))?;
    drop(f);
    fs::rename(&tmp, dest).map_err(|e| format!("rename temp: {e}"))?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::PathBuf;

    fn repo_root() -> PathBuf {
        Path::new(env!("CARGO_MANIFEST_DIR"))
            .parent()
            .and_then(Path::parent)
            .expect("xtask lives at crates/xtask")
            .to_path_buf()
    }

    #[test]
    fn readme_honest_status_matches_gates_toml() {
        let root = repo_root();
        let status_row = BUILTIN_GENERATORS
            .iter()
            .copied()
            .find(|r| r.name == "honest-status-table")
            .expect("honest-status-table generator must be registered");
        let outcome = run_check_with_known_owners(&root, &[status_row], BUILTIN_GENERATORS, false)
            .expect("status-table check must succeed");
        assert!(
            outcome.findings.is_empty(),
            "README honest-status table diverged from registries/gates.toml: {:?}",
            outcome.findings
        );

        // Negative control (UBR-05): hand-editing one gate row from `open` to `PASS` in a scratch
        // copy of README.md must fail with RULE_DIFFERS.
        let scratch =
            std::env::temp_dir().join(format!("frob_ubr05_readme_nc_{}", std::process::id()));
        fs::create_dir_all(scratch.join("registries")).expect("create scratch registries dir");
        fs::copy(
            root.join("registries/gates.toml"),
            scratch.join("registries/gates.toml"),
        )
        .expect("copy gates.toml");
        let readme = fs::read_to_string(root.join("README.md")).expect("read README.md");
        let planted = readme.replacen(
            "| open                   |",
            "| PASS                   |",
            1,
        );
        assert_ne!(
            planted, readme,
            "expected at least one `| open |` row in README.md status table"
        );
        fs::write(scratch.join("README.md"), planted).expect("write planted README.md");

        let nc = run_check_with_known_owners(&scratch, &[status_row], BUILTIN_GENERATORS, false)
            .expect("negative-control run must return findings");
        assert!(
            nc.findings.iter().any(|f| f.rule == RULE_DIFFERS),
            "hand-edited README gate row must trigger RULE_DIFFERS, got: {:?}",
            nc.findings
        );
    }

    #[test]
    fn readme_contains_no_stale_no_rust_source_claim() {
        let root = repo_root();
        let readme = fs::read_to_string(root.join("README.md")).expect("read README.md");
        let lower = readme.to_ascii_lowercase();
        for stale in [
            "there is no rust source yet",
            "no rust source yet",
            "with nine crates",
            "there is no `frob` command yet",
        ] {
            assert!(
                !lower.contains(stale),
                "README.md still contains stale Nov 25 claim `{stale}`"
            );
        }

        let review_log = fs::read_to_string(root.join("docs/provenance/REVIEW_LOG.md"))
            .expect("read docs/provenance/REVIEW_LOG.md");
        for adr in [
            "docs/adr/ADR-WS-08-loc-cap-informational.md",
            "docs/adr/ADR-WS-09-worldmodel-and-weights-crates.md",
        ] {
            assert!(
                root.join(adr).is_file(),
                "referenced ADR `{adr}` must exist on disk"
            );
            assert!(readme.contains(adr), "README.md must link `{adr}`");
            assert!(
                review_log.contains(adr),
                "docs/provenance/REVIEW_LOG.md must record `{adr}`"
            );
        }
        assert!(
            review_log.contains("2026-11-29")
                && review_log.contains("WP-81")
                && review_log.contains("WP-82")
                && review_log.contains("WP-83"),
            "REVIEW_LOG.md must record the 2026-11-29 implementation-stage review and WP-81/WP-82/WP-83"
        );
    }

    #[test]
    fn readme_crate_status_matches_workspace_and_drops_lossless_import() {
        let root = repo_root();
        let crate_row = BUILTIN_GENERATORS
            .iter()
            .copied()
            .find(|r| r.name == crate::generate::crate_status::CRATE_STATUS_GENERATOR)
            .expect("crate-status-table generator must be registered");
        let outcome = run_check_with_known_owners(&root, &[crate_row], BUILTIN_GENERATORS, false)
            .expect("crate-status-table check must succeed");
        assert!(
            outcome.findings.is_empty(),
            "README crate status table diverged from workspace metadata: {:?}",
            outcome.findings
        );

        let readme = fs::read_to_string(root.join("README.md")).expect("read README.md");
        assert!(
            !readme.to_ascii_lowercase().contains("lossless"),
            "README.md must not describe import as lossless"
        );
        assert!(
            readme.contains("URDF and MJCF import with a loss report"),
            "README.md must describe URDF and MJCF import with a loss report"
        );
        assert!(
            readme.contains("RC2-01") && readme.contains("RC2-02"),
            "README.md must state the reaffirmed kitchen freeze boundary (RC2-01 and RC2-02)"
        );
    }
}
