#![deny(unsafe_code)]

//! Execution of all twelve sibling-fact probe kinds (`N33a-09`).
//!
//! Pure `std` + `frob-core` (`json` for `constellation.lock`), zero `unsafe`, D0 exact
//! rational tolerance arithmetic (`i128` cross-multiplication).

use std::collections::{BTreeMap, BTreeSet};

use frob_core::json::{self, Limits};

use super::git::{RepoReader, normalize_rel};
use super::regex::Regex;
use super::{
    AdmissionLinkStatus, ClosureScope, FactKind, FactRow, FactStatus, LineCountScope, ProbeError,
    Tolerance,
};

#[derive(Debug, Clone)]
pub struct SingleProbeOutcome {
    pub observed: String,
    pub status: FactStatus,
    pub moved_to: Option<String>,
}

/// Evaluate a single non-`behaviour` fact against an opened `RepoReader`.
pub fn run_repo_probe(
    row: &FactRow,
    reader: &RepoReader,
) -> Result<SingleProbeOutcome, ProbeError> {
    match row.kind {
        FactKind::Constant | FactKind::Attribute => probe_capture(row, reader),
        FactKind::LineCount => probe_line_count(row, reader),
        FactKind::GitLogCount => probe_git_log_count(row, reader),
        FactKind::FileExists => Ok(probe_file_exists(row, reader)),
        FactKind::ManifestField => probe_manifest_field(row, reader),
        FactKind::Closure => probe_closure(row, reader),
        FactKind::LockEntry => probe_lock_entry(row, reader),
        FactKind::TextPresent => probe_text_present(row, reader),
        FactKind::TextAbsent => probe_text_absent(row, reader),
        FactKind::SymbolExists => probe_symbol_exists(row, reader),
        FactKind::Behaviour => unreachable!("behaviour rows are never probed against git"),
    }
}

/// Evaluate a `behaviour` row purely from admission records (never touches sibling code).
#[must_use]
pub fn evaluate_behaviour(
    row: &FactRow,
    admissions: &BTreeMap<String, AdmissionLinkStatus>,
) -> SingleProbeOutcome {
    let gate = row.admission.as_deref().unwrap_or("");
    let st = admissions
        .get(gate)
        .copied()
        .unwrap_or(AdmissionLinkStatus::NotRun);
    match st {
        AdmissionLinkStatus::NotRun => SingleProbeOutcome {
            observed: "not-run".into(),
            status: FactStatus::BehaviourNotRun,
            moved_to: None,
        },
        AdmissionLinkStatus::DefectPresent => SingleProbeOutcome {
            observed: "defect-present".into(),
            status: FactStatus::BehaviourDefectPresent,
            moved_to: None,
        },
        AdmissionLinkStatus::DefectFixed => SingleProbeOutcome {
            observed: "defect-fixed".into(),
            status: FactStatus::BehaviourDefectFixed,
            moved_to: None,
        },
    }
}

/// Exact rational tolerance check: `|observed - read| / read <= tol.num / tol.den`.
/// Uses exact `u128` cross-multiplication (`diff * tol.den <= read * tol.num`).
/// When `read == 0`, returns `observed == 0`.
#[must_use]
pub fn within_tolerance(observed: u64, read: u64, tol: Tolerance) -> bool {
    if read == 0 {
        return observed == 0;
    }
    let diff = u128::from(observed.abs_diff(read));
    let lhs = diff.saturating_mul(u128::from(tol.den));
    let rhs = u128::from(read).saturating_mul(u128::from(tol.num));
    lhs <= rhs
}

fn probe_capture(row: &FactRow, reader: &RepoReader) -> Result<SingleProbeOutcome, ProbeError> {
    let Some(text) = reader.read_text(&row.path)? else {
        return Ok(SingleProbeOutcome {
            observed: format!("unreadable: missing `{}`", row.path),
            status: FactStatus::Unreadable,
            moved_to: None,
        });
    };
    let pat = row.pattern.as_deref().unwrap_or("");
    let re = Regex::new(pat)
        .map_err(|e| ProbeError::InvalidPattern(format!("row `{}` regex `{pat}`: {e}", row.id)))?;
    let Some(m) = re.find(&text) else {
        return Ok(SingleProbeOutcome {
            observed: format!("unreadable: pattern not matched in `{}`", row.path),
            status: FactStatus::Unreadable,
            moved_to: None,
        });
    };
    let captured = m
        .captures
        .first()
        .and_then(|c| *c)
        .unwrap_or(m.full)
        .trim()
        .to_owned();
    let status = if captured == row.read.value.trim() {
        FactStatus::Unchanged
    } else {
        FactStatus::Changed
    };
    Ok(SingleProbeOutcome {
        observed: captured,
        status,
        moved_to: None,
    })
}

fn probe_line_count(row: &FactRow, reader: &RepoReader) -> Result<SingleProbeOutcome, ProbeError> {
    if !reader.path_exists(&row.path) {
        return Ok(SingleProbeOutcome {
            observed: format!("unreadable: missing `{}`", row.path),
            status: FactStatus::Unreadable,
            moved_to: None,
        });
    }
    let scope = row.line_scope.unwrap_or(LineCountScope::Crate);
    let target_dir = match scope {
        LineCountScope::Src => {
            let norm = normalize_rel(&row.path);
            if norm.is_empty() {
                "src".to_owned()
            } else {
                format!("{norm}/src")
            }
        }
        LineCountScope::Crate => normalize_rel(&row.path),
    };
    let rs_files: Vec<&str> = reader
        .list_files_under(&target_dir)
        .into_iter()
        .filter(|p| p.ends_with(".rs"))
        .collect();
    if rs_files.is_empty() {
        return Ok(SingleProbeOutcome {
            observed: format!("unreadable: no .rs files under `{target_dir}`"),
            status: FactStatus::Unreadable,
            moved_to: None,
        });
    }
    let contents = reader.read_many_texts(&rs_files)?;
    let total_lines: u64 = contents.values().map(|s| count_lines(s)).sum();
    let tol = row.tolerance.unwrap_or(Tolerance::DEFAULT_FIVE_PERCENT);
    let read_lines = parse_first_u64(&row.read.value);
    let status = match read_lines {
        Some(expected) if within_tolerance(total_lines, expected, tol) => FactStatus::Unchanged,
        Some(_) => FactStatus::Changed,
        None => FactStatus::Unreadable,
    };
    Ok(SingleProbeOutcome {
        observed: total_lines.to_string(),
        status,
        moved_to: None,
    })
}

fn probe_git_log_count(
    row: &FactRow,
    reader: &RepoReader,
) -> Result<SingleProbeOutcome, ProbeError> {
    if !row.path.is_empty() && !reader.path_exists(&row.path) {
        return Ok(SingleProbeOutcome {
            observed: format!("unreadable: missing `{}`", row.path),
            status: FactStatus::Unreadable,
            moved_to: None,
        });
    }
    let window = row.window_days.unwrap_or(30);
    let (commits, days) = reader.git_log_window_count(&row.path, window)?;
    let observed = format!("{commits} commits on {days} distinct days");
    let status = if observed == row.read.value.trim() {
        FactStatus::Unchanged
    } else {
        FactStatus::Changed
    };
    Ok(SingleProbeOutcome {
        observed,
        status,
        moved_to: None,
    })
}

fn probe_file_exists(row: &FactRow, reader: &RepoReader) -> SingleProbeOutcome {
    let exists = reader.path_exists(&row.path);
    let observed = if exists { "exists" } else { "missing" }.to_owned();
    let expected = row.read.value.trim();
    let status = match (exists, expected) {
        (true, "exists" | "true") => FactStatus::Unchanged,
        (false, "missing" | "false") => FactStatus::Unchanged,
        (false, "exists" | "true") => FactStatus::Unreadable,
        _ => FactStatus::Changed,
    };
    SingleProbeOutcome {
        observed,
        status,
        moved_to: None,
    }
}

fn probe_manifest_field(
    row: &FactRow,
    reader: &RepoReader,
) -> Result<SingleProbeOutcome, ProbeError> {
    let recorded_missing = row.read.value.trim() == "missing";
    let Some(text) = reader.read_text(&row.path)? else {
        // A manifest the sibling removed can be recorded as `missing`, as `file-exists` rows are.
        // Recorded with a value, an absent manifest stays unreadable, never unchanged.
        return Ok(if recorded_missing {
            SingleProbeOutcome {
                observed: "missing".to_owned(),
                status: FactStatus::Unchanged,
                moved_to: None,
            }
        } else {
            SingleProbeOutcome {
                observed: format!("unreadable: missing `{}`", row.path),
                status: FactStatus::Unreadable,
                moved_to: None,
            }
        });
    };
    if recorded_missing {
        return Ok(SingleProbeOutcome {
            observed: "present".to_owned(),
            status: FactStatus::Changed,
            moved_to: None,
        });
    }
    let field_spec = row.pattern.as_deref().unwrap_or("").trim();
    let Some(observed) = extract_manifest_field(&text, field_spec) else {
        return Ok(SingleProbeOutcome {
            observed: format!(
                "unreadable: manifest field `{field_spec}` not found in `{}`",
                row.path
            ),
            status: FactStatus::Unreadable,
            moved_to: None,
        });
    };
    let status = if observed.trim() == row.read.value.trim() {
        FactStatus::Unchanged
    } else {
        FactStatus::Changed
    };
    Ok(SingleProbeOutcome {
        observed,
        status,
        moved_to: None,
    })
}

fn probe_closure(row: &FactRow, reader: &RepoReader) -> Result<SingleProbeOutcome, ProbeError> {
    if !reader.path_exists(&row.path) {
        return Ok(SingleProbeOutcome {
            observed: format!("unreadable: missing `{}`", row.path),
            status: FactStatus::Unreadable,
            moved_to: None,
        });
    }
    let root_prefix = normalize_rel(&row.path);
    let manifest_paths: Vec<&str> = reader
        .list_files_under(&root_prefix)
        .into_iter()
        .filter(|p| {
            p.ends_with("/Cargo.toml") && {
                let rel_under = if root_prefix.is_empty() {
                    *p
                } else {
                    p.strip_prefix(&format!("{root_prefix}/")).unwrap_or(*p)
                };
                // Direct crate directory `<crate>/Cargo.toml`.
                rel_under.matches('/').count() == 1
            }
        })
        .collect();
    if manifest_paths.is_empty() {
        return Ok(SingleProbeOutcome {
            observed: format!("unreadable: no crate manifests under `{root_prefix}`"),
            status: FactStatus::Unreadable,
            moved_to: None,
        });
    }

    // Parse optional root workspace `[workspace.dependencies]` path mappings.
    let ws_path_deps = reader
        .read_text("Cargo.toml")?
        .map(|s| parse_workspace_path_deps(&s))
        .unwrap_or_default();

    let manifests = reader.read_many_texts(&manifest_paths)?;
    let mut deps_by_crate: BTreeMap<String, BTreeSet<String>> = BTreeMap::new();
    let mut dir_by_crate: BTreeMap<String, String> = BTreeMap::new();
    for (mpath, mtext) in &manifests {
        if let Some((pkg_name, deps)) = parse_crate_path_deps(mtext, &ws_path_deps) {
            let crate_dir = mpath.rsplit_once('/').map_or("", |(d, _)| d).to_owned();
            dir_by_crate.insert(pkg_name.clone(), crate_dir);
            deps_by_crate.insert(pkg_name, deps);
        }
    }

    let scope = row.closure_scope.unwrap_or(ClosureScope::Total);
    let seeds: Vec<&str> = row.crates.iter().map(String::as_str).collect();
    if seeds.is_empty() {
        return Ok(SingleProbeOutcome {
            observed: "unreadable: closure row declares no seed crates".into(),
            status: FactStatus::Unreadable,
            moved_to: None,
        });
    }
    // Every seed crate must exist in the workspace under `path`.
    for seed in &seeds {
        if !deps_by_crate.contains_key(*seed) {
            return Ok(SingleProbeOutcome {
                observed: format!("unreadable: seed crate `{seed}` missing under `{root_prefix}`"),
                status: FactStatus::Unreadable,
                moved_to: None,
            });
        }
    }

    let selected: BTreeSet<String> = match scope {
        ClosureScope::Total => compute_closure(&seeds, &deps_by_crate),
        ClosureScope::Other => {
            let mut full = compute_closure(&seeds, &deps_by_crate);
            for seed in &seeds {
                full.remove(*seed);
            }
            full
        }
        ClosureScope::Delta => {
            let base_seeds: Vec<&str> = row.base_crates.iter().map(String::as_str).collect();
            let base = compute_closure(&base_seeds, &deps_by_crate);
            let mut combined_seeds = base_seeds;
            combined_seeds.extend(seeds.iter().copied());
            let combined = compute_closure(&combined_seeds, &deps_by_crate);
            combined.difference(&base).cloned().collect()
        }
    };

    // Count library source lines (`<crate_dir>/src/**/*.rs`) across all selected crates.
    let mut rs_paths: Vec<&str> = Vec::new();
    for cname in &selected {
        if let Some(cdir) = dir_by_crate.get(cname) {
            let src_dir = format!("{cdir}/src");
            for f in reader.list_files_under(&src_dir) {
                if f.ends_with(".rs") {
                    rs_paths.push(f);
                }
            }
        }
    }
    rs_paths.sort_unstable();
    rs_paths.dedup();
    let rs_blobs = reader.read_many_texts(&rs_paths)?;
    let total_lines: u64 = rs_blobs.values().map(|s| count_lines(s)).sum();
    let crate_count = selected.len() as u64;
    let observed = format!("{crate_count} crates, {total_lines} lines");

    let tol = row.tolerance.unwrap_or(Tolerance::DEFAULT_FIVE_PERCENT);
    let status = match parse_closure_read(&row.read.value) {
        Some((exp_crates, exp_lines)) => {
            if within_tolerance(crate_count, exp_crates, tol)
                && within_tolerance(total_lines, exp_lines, tol)
            {
                FactStatus::Unchanged
            } else {
                FactStatus::Changed
            }
        }
        None => FactStatus::Unreadable,
    };

    Ok(SingleProbeOutcome {
        observed,
        status,
        moved_to: None,
    })
}

fn probe_lock_entry(row: &FactRow, reader: &RepoReader) -> Result<SingleProbeOutcome, ProbeError> {
    let Some(text) = reader.read_text(&row.path)? else {
        return Ok(SingleProbeOutcome {
            observed: format!("unreadable: missing `{}`", row.path),
            status: FactStatus::Unreadable,
            moved_to: None,
        });
    };
    let target = row.pattern.as_deref().unwrap_or("").trim();

    // JSON lockfile support (e.g., FrankenSim `constellation.lock`).
    if text.trim_start().starts_with('{') {
        let Some(observed) = probe_json_lock_entry(&text, target) else {
            return Ok(SingleProbeOutcome {
                observed: format!("unreadable: `{target}` not found in `{}`", row.path),
                status: FactStatus::Unreadable,
                moved_to: None,
            });
        };
        let status = if observed == row.read.value.trim() {
            FactStatus::Unchanged
        } else {
            FactStatus::Changed
        };
        return Ok(SingleProbeOutcome {
            observed,
            status,
            moved_to: None,
        });
    }

    // Cargo.lock `[[package]]` entries.
    let pkgs = parse_cargo_lock_packages(&text);
    if target == "*" {
        let total = pkgs.len();
        let registry = pkgs
            .iter()
            .filter(|(_, _, src)| src.starts_with("registry+"))
            .count();
        let observed = format!("{total} packages, {registry} from registry");
        let status = if observed == row.read.value.trim() {
            FactStatus::Unchanged
        } else {
            FactStatus::Changed
        };
        return Ok(SingleProbeOutcome {
            observed,
            status,
            moved_to: None,
        });
    }

    let mut matches: Vec<(String, String)> = pkgs
        .into_iter()
        .filter(|(name, _, _)| name == target)
        .map(|(_, ver, src)| (ver, src))
        .collect();
    if matches.is_empty() {
        return Ok(SingleProbeOutcome {
            observed: format!("unreadable: package `{target}` absent from `{}`", row.path),
            status: FactStatus::Unreadable,
            moved_to: None,
        });
    }
    matches.sort();
    let observed = matches
        .into_iter()
        .map(|(ver, src)| format!("{ver} ({src})"))
        .collect::<Vec<_>>()
        .join("; ");
    let status = if observed == row.read.value.trim() {
        FactStatus::Unchanged
    } else {
        FactStatus::Changed
    };
    Ok(SingleProbeOutcome {
        observed,
        status,
        moved_to: None,
    })
}

fn probe_text_present(
    row: &FactRow,
    reader: &RepoReader,
) -> Result<SingleProbeOutcome, ProbeError> {
    if !reader.path_exists(&row.path) {
        return Ok(SingleProbeOutcome {
            observed: format!("unreadable: missing `{}`", row.path),
            status: FactStatus::Unreadable,
            moved_to: None,
        });
    }
    let pat = row.pattern.as_deref().unwrap_or("");
    let re = Regex::new(pat)
        .map_err(|e| ProbeError::InvalidPattern(format!("row `{}` regex `{pat}`: {e}", row.id)))?;
    let files = reader.list_files_under(&row.path);
    let blobs = reader.read_many_texts(&files)?;
    let found = blobs.values().any(|s| re.is_match(s));
    let observed = if found { "present" } else { "absent" }.to_owned();
    let status = if observed == row.read.value.trim() {
        FactStatus::Unchanged
    } else {
        FactStatus::Changed
    };
    Ok(SingleProbeOutcome {
        observed,
        status,
        moved_to: None,
    })
}

fn probe_text_absent(row: &FactRow, reader: &RepoReader) -> Result<SingleProbeOutcome, ProbeError> {
    if !row.path.is_empty() && !reader.path_exists(&row.path) {
        return Ok(SingleProbeOutcome {
            observed: format!("unreadable: missing `{}`", row.path),
            status: FactStatus::Unreadable,
            moved_to: None,
        });
    }
    let pat = row.pattern.as_deref().unwrap_or("");
    let re = Regex::new(pat)
        .map_err(|e| ProbeError::InvalidPattern(format!("row `{}` regex `{pat}`: {e}", row.id)))?;
    let files = reader.list_files_under(&row.path);
    // The fact is the last reading: `not found at this commit`, or `found: <path>` once the text
    // has appeared and the posture was reviewed. Any other reading is a change.
    let outcome = |observed: String| {
        let status = if observed == row.read.value.trim() {
            FactStatus::Unchanged
        } else {
            FactStatus::Changed
        };
        Ok(SingleProbeOutcome {
            observed,
            status,
            moved_to: None,
        })
    };
    // First check file paths themselves (catches e.g. `subset_sim.rs` immediately).
    for &fpath in &files {
        if re.is_match(fpath) {
            return outcome(format!("found: {fpath}"));
        }
    }
    // Then scan file contents in deterministic path order.
    let blobs = reader.read_many_texts(&files)?;
    for (fpath, content) in &blobs {
        if re.is_match(content) {
            return outcome(format!("found: {fpath}"));
        }
    }
    outcome("not found at this commit".into())
}

fn probe_symbol_exists(
    row: &FactRow,
    reader: &RepoReader,
) -> Result<SingleProbeOutcome, ProbeError> {
    let pat = row.pattern.as_deref().unwrap_or("").trim();
    let re = compile_symbol_regex(pat)
        .map_err(|e| ProbeError::InvalidPattern(format!("row `{}` symbol `{pat}`: {e}", row.id)))?;
    let norm_path = normalize_rel(&row.path);
    let path_content = reader.read_text(&norm_path)?;
    if let Some(ref text) = path_content
        && re.is_match(text)
    {
        return Ok(SingleProbeOutcome {
            observed: format!("defined at {norm_path}"),
            status: FactStatus::Unchanged,
            moved_to: None,
        });
    }

    // Not at the expected path: search all `.rs` files in the repo at the pin for `moved`.
    let candidate_files: Vec<&str> = reader
        .tree_files()
        .iter()
        .map(String::as_str)
        .filter(|p| p.ends_with(".rs") && *p != norm_path.as_str())
        .collect();
    let blobs = reader.read_many_texts(&candidate_files)?;
    for (other_path, content) in &blobs {
        if re.is_match(content) {
            return Ok(SingleProbeOutcome {
                observed: format!("moved to {other_path}"),
                status: FactStatus::Moved,
                moved_to: Some(other_path.clone()),
            });
        }
    }

    if path_content.is_none() {
        Ok(SingleProbeOutcome {
            observed: format!("unreadable: missing `{norm_path}` and symbol not found"),
            status: FactStatus::Unreadable,
            moved_to: None,
        })
    } else {
        Ok(SingleProbeOutcome {
            observed: format!("symbol `{pat}` not defined"),
            status: FactStatus::Changed,
            moved_to: None,
        })
    }
}

fn compile_symbol_regex(spec: &str) -> Result<Regex, super::regex::RegexError> {
    // If the pattern already specifies a Rust keyword or regex syntax, use it with a word
    // boundary at the end if alphanumeric; if it's a bare identifier, match Rust definitions.
    let is_bare_ident =
        !spec.is_empty() && spec.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_');
    if is_bare_ident {
        Regex::new(&format!(
            r"\b(?:const|static|fn|struct|enum|trait|type|mod)\s+{spec}\b"
        ))
    } else {
        Regex::new(spec)
    }
}

fn count_lines(s: &str) -> u64 {
    s.lines().count() as u64
}

fn parse_first_u64(raw: &str) -> Option<u64> {
    let digits: String = raw
        .chars()
        .skip_while(|c| !c.is_ascii_digit())
        .take_while(|c| c.is_ascii_digit() || *c == ',' || *c == '_')
        .filter(char::is_ascii_digit)
        .collect();
    if digits.is_empty() {
        None
    } else {
        digits.parse().ok()
    }
}

fn parse_closure_read(raw: &str) -> Option<(u64, u64)> {
    let chars: Vec<char> = raw.chars().collect();
    let mut nums = Vec::new();
    let mut cur = String::new();
    for i in 0..chars.len() {
        let ch = chars[i];
        if ch.is_ascii_digit() {
            cur.push(ch);
        } else if (ch == '_' || (ch == ',' && chars.get(i + 1).is_some_and(char::is_ascii_digit)))
            && !cur.is_empty()
        {
            continue;
        } else if !cur.is_empty() {
            nums.push(cur.parse::<u64>().ok()?);
            cur.clear();
        }
    }
    if !cur.is_empty() {
        nums.push(cur.parse::<u64>().ok()?);
    }
    if nums.len() >= 2 {
        Some((nums[0], nums[1]))
    } else {
        None
    }
}

fn compute_closure(
    seeds: &[&str],
    deps_by_crate: &BTreeMap<String, BTreeSet<String>>,
) -> BTreeSet<String> {
    let mut seen = BTreeSet::new();
    let mut stack: Vec<String> = seeds.iter().map(|s| (*s).to_owned()).collect();
    while let Some(u) = stack.pop() {
        if !deps_by_crate.contains_key(&u) || !seen.insert(u.clone()) {
            continue;
        }
        if let Some(children) = deps_by_crate.get(&u) {
            for v in children {
                if deps_by_crate.contains_key(v) && !seen.contains(v) {
                    stack.push(v.clone());
                }
            }
        }
    }
    seen
}

/// Parse `[workspace.dependencies]` entries that point to local path crates.
fn parse_workspace_path_deps(toml_text: &str) -> BTreeMap<String, String> {
    let mut out = BTreeMap::new();
    let mut section = String::new();
    for raw_line in toml_text.lines() {
        let line = strip_toml_comment(raw_line).trim();
        if line.is_empty() {
            continue;
        }
        if let Some(hdr) = parse_section_header(line) {
            section = hdr.to_owned();
            continue;
        }
        if section == "workspace.dependencies"
            && let Some((key, val)) = line.split_once('=')
        {
            let dep_key = unquote_key(key.trim());
            let v = val.trim();
            if v.starts_with('{') && inline_table_has_key(v, "path") {
                let pkg = inline_table_str(v, "package").unwrap_or_else(|| dep_key.clone());
                out.insert(dep_key, pkg);
            }
        }
    }
    out
}

/// Parse a crate's `Cargo.toml` returning `(package.name, non-optional path dep crate names)`.
fn parse_crate_path_deps(
    toml_text: &str,
    ws_path_deps: &BTreeMap<String, String>,
) -> Option<(String, BTreeSet<String>)> {
    let mut section = String::new();
    let mut pkg_name: Option<String> = None;
    let mut deps = BTreeSet::new();

    // Track `[dependencies.<name>]` table blocks.
    let mut cur_dep_key: Option<String> = None;
    let mut cur_dep_pkg: Option<String> = None;
    let mut cur_dep_has_path = false;
    let mut cur_dep_optional = false;
    let mut cur_dep_workspace = false;

    let flush_dep = |cur_dep_key: &mut Option<String>,
                     cur_dep_pkg: &mut Option<String>,
                     cur_dep_has_path: &mut bool,
                     cur_dep_optional: &mut bool,
                     cur_dep_workspace: &mut bool,
                     deps: &mut BTreeSet<String>| {
        if let Some(k) = cur_dep_key.take() {
            if !*cur_dep_optional {
                if *cur_dep_has_path {
                    deps.insert(cur_dep_pkg.take().unwrap_or(k));
                } else if *cur_dep_workspace && let Some(ws_pkg) = ws_path_deps.get(&k) {
                    deps.insert(ws_pkg.clone());
                }
            }
            *cur_dep_pkg = None;
            *cur_dep_has_path = false;
            *cur_dep_optional = false;
            *cur_dep_workspace = false;
        }
    };

    for raw_line in toml_text.lines() {
        let line = strip_toml_comment(raw_line).trim();
        if line.is_empty() {
            continue;
        }
        if let Some(hdr) = parse_section_header(line) {
            flush_dep(
                &mut cur_dep_key,
                &mut cur_dep_pkg,
                &mut cur_dep_has_path,
                &mut cur_dep_optional,
                &mut cur_dep_workspace,
                &mut deps,
            );
            section = hdr.to_owned();
            if let Some(sub) = section.strip_prefix("dependencies.")
                && !sub.contains('.')
            {
                cur_dep_key = Some(unquote_key(sub));
            }
            continue;
        }
        let Some((k, v)) = line.split_once('=') else {
            continue;
        };
        let key = k.trim();
        let val = v.trim();
        if section == "package" && key == "name" {
            if let Some(s) = unquote_toml_str(val) {
                pkg_name = Some(s);
            }
        } else if section == "dependencies" {
            let dep_key = unquote_key(key);
            if val.starts_with('{') {
                let opt = inline_table_bool(val, "optional").unwrap_or(false);
                if !opt {
                    if inline_table_has_key(val, "path") {
                        let pkg =
                            inline_table_str(val, "package").unwrap_or_else(|| dep_key.clone());
                        deps.insert(pkg);
                    } else if inline_table_bool(val, "workspace").unwrap_or(false)
                        && let Some(ws_pkg) = ws_path_deps.get(&dep_key)
                    {
                        deps.insert(ws_pkg.clone());
                    }
                }
            } else if let Some((base, field)) = key.split_once('.') {
                let b = unquote_key(base.trim());
                if field.trim() == "workspace"
                    && val == "true"
                    && let Some(ws_pkg) = ws_path_deps.get(&b)
                {
                    deps.insert(ws_pkg.clone());
                }
            }
        } else if cur_dep_key.is_some() {
            match key {
                "path" => cur_dep_has_path = true,
                "optional" => cur_dep_optional = val == "true",
                "workspace" => cur_dep_workspace = val == "true",
                "package" => {
                    if let Some(s) = unquote_toml_str(val) {
                        cur_dep_pkg = Some(s);
                    }
                }
                _ => {}
            }
        }
    }
    flush_dep(
        &mut cur_dep_key,
        &mut cur_dep_pkg,
        &mut cur_dep_has_path,
        &mut cur_dep_optional,
        &mut cur_dep_workspace,
        &mut deps,
    );

    pkg_name.map(|name| (name, deps))
}

/// Extract a named field (`section.key`, e.g. `package.description`, `dependencies.libm`,
/// `features.default`) from an external `Cargo.toml`.
fn extract_manifest_field(toml_text: &str, field_spec: &str) -> Option<String> {
    let (want_section, want_key) = field_spec.rsplit_once('.')?;
    let mut section = String::new();
    for raw_line in toml_text.lines() {
        let line = strip_toml_comment(raw_line).trim();
        if line.is_empty() {
            continue;
        }
        if let Some(hdr) = parse_section_header(line) {
            section = hdr.to_owned();
            continue;
        }
        if section == want_section
            && let Some((k, v)) = line.split_once('=')
            && unquote_key(k.trim()) == want_key
        {
            let val = v.trim();
            if let Some(s) = unquote_toml_str(val) {
                return Some(s);
            }
            if val.starts_with('{')
                && let Some(ver) = inline_table_str(val, "version")
            {
                return Some(ver);
            }
            return Some(val.to_owned());
        }
    }
    None
}

/// Parse `[[package]]` entries from a `Cargo.lock` into `(name, version, source)`.
fn parse_cargo_lock_packages(text: &str) -> Vec<(String, String, String)> {
    let mut out = Vec::new();
    let mut in_pkg = false;
    let mut name: Option<String> = None;
    let mut version: Option<String> = None;
    let mut source: Option<String> = None;

    let flush = |in_pkg: bool,
                 name: &mut Option<String>,
                 version: &mut Option<String>,
                 source: &mut Option<String>,
                 out: &mut Vec<(String, String, String)>| {
        if in_pkg && let (Some(n), Some(v)) = (name.take(), version.take()) {
            let s = source.take().unwrap_or_else(|| "path".to_owned());
            out.push((n, v, s));
        } else {
            *name = None;
            *version = None;
            *source = None;
        }
    };

    for raw_line in text.lines() {
        let line = strip_toml_comment(raw_line).trim();
        if line.is_empty() {
            continue;
        }
        if line == "[[package]]" {
            flush(in_pkg, &mut name, &mut version, &mut source, &mut out);
            in_pkg = true;
            continue;
        }
        if line.starts_with('[') {
            flush(in_pkg, &mut name, &mut version, &mut source, &mut out);
            in_pkg = false;
            continue;
        }
        if !in_pkg {
            continue;
        }
        if let Some((k, v)) = line.split_once('=') {
            match k.trim() {
                "name" => name = unquote_toml_str(v.trim()),
                "version" => version = unquote_toml_str(v.trim()),
                "source" => source = unquote_toml_str(v.trim()),
                _ => {}
            }
        }
    }
    flush(in_pkg, &mut name, &mut version, &mut source, &mut out);
    out
}

/// Probe a JSON lockfile such as FrankenSim's `constellation.lock` via `frob_core::json`.
fn probe_json_lock_entry(text: &str, target: &str) -> Option<String> {
    let admitted = json::admit(text.as_bytes(), &Limits::default()).ok()?;
    let root = admitted.value();
    root.as_object()?;
    for array_key in ["libraries", "external_libs", "siblings", "packages", "libs"] {
        if let Some(arr) = root.get(array_key).and_then(|v| v.as_array()) {
            let mut matches = Vec::new();
            for item in arr {
                if item.as_object().is_some() {
                    let lib = item
                        .get("lib")
                        .or_else(|| item.get("name"))
                        .and_then(|v| v.as_str());
                    if lib == Some(target) {
                        let ver = item
                            .get("version")
                            .and_then(|v| v.as_str())
                            .unwrap_or("unknown");
                        let src = item
                            .get("git_head")
                            .or_else(|| item.get("rev"))
                            .or_else(|| item.get("source"))
                            .and_then(|v| v.as_str())
                            .unwrap_or("path");
                        matches.push((ver.to_owned(), src.to_owned()));
                    }
                }
            }
            if !matches.is_empty() {
                matches.sort();
                return Some(
                    matches
                        .into_iter()
                        .map(|(v, s)| format!("{v} ({s})"))
                        .collect::<Vec<_>>()
                        .join("; "),
                );
            }
        }
    }
    None
}

fn parse_section_header(line: &str) -> Option<&str> {
    if line.starts_with("[[") && line.ends_with("]]") {
        Some(line[2..line.len() - 2].trim())
    } else if line.starts_with('[') && line.ends_with(']') {
        Some(line[1..line.len() - 1].trim())
    } else {
        None
    }
}

fn strip_toml_comment(line: &str) -> &str {
    let mut in_double = false;
    let mut in_single = false;
    let mut escaped = false;
    for (idx, ch) in line.char_indices() {
        if escaped {
            escaped = false;
            continue;
        }
        if in_double {
            if ch == '\\' {
                escaped = true;
            } else if ch == '"' {
                in_double = false;
            }
            continue;
        }
        if in_single {
            if ch == '\'' {
                in_single = false;
            }
            continue;
        }
        match ch {
            '"' => in_double = true,
            '\'' => in_single = true,
            '#' => return &line[..idx],
            _ => {}
        }
    }
    line
}

fn unquote_key(k: &str) -> String {
    unquote_toml_str(k).unwrap_or_else(|| k.to_owned())
}

fn unquote_toml_str(v: &str) -> Option<String> {
    let t = v.trim();
    if t.starts_with('"') && t.ends_with('"') && t.len() >= 2 {
        let inner = &t[1..t.len() - 1];
        let mut out = String::with_capacity(inner.len());
        let mut chars = inner.chars();
        while let Some(c) = chars.next() {
            if c == '\\' {
                match chars.next()? {
                    '\\' => out.push('\\'),
                    '"' => out.push('"'),
                    'n' => out.push('\n'),
                    'r' => out.push('\r'),
                    't' => out.push('\t'),
                    other => {
                        out.push('\\');
                        out.push(other);
                    }
                }
            } else {
                out.push(c);
            }
        }
        Some(out)
    } else if t.starts_with('\'') && t.ends_with('\'') && t.len() >= 2 {
        Some(t[1..t.len() - 1].to_owned())
    } else {
        None
    }
}

fn split_inline_table(tbl: &str) -> Vec<(&str, &str)> {
    let inner = tbl
        .trim()
        .strip_prefix('{')
        .and_then(|s| s.strip_suffix('}'))
        .unwrap_or("");
    let mut pairs = Vec::new();
    let mut start = 0usize;
    let mut depth = 0usize;
    let mut in_double = false;
    let mut in_single = false;
    let mut escaped = false;
    for (idx, ch) in inner.char_indices() {
        if escaped {
            escaped = false;
            continue;
        }
        if in_double {
            if ch == '\\' {
                escaped = true;
            } else if ch == '"' {
                in_double = false;
            }
            continue;
        }
        if in_single {
            if ch == '\'' {
                in_single = false;
            }
            continue;
        }
        match ch {
            '"' => in_double = true,
            '\'' => in_single = true,
            '[' | '{' => depth += 1,
            ']' | '}' => depth = depth.saturating_sub(1),
            ',' if depth == 0 => {
                if let Some((k, v)) = inner[start..idx].split_once('=') {
                    pairs.push((k.trim(), v.trim()));
                }
                start = idx + 1;
            }
            _ => {}
        }
    }
    if let Some((k, v)) = inner[start..].split_once('=') {
        pairs.push((k.trim(), v.trim()));
    }
    pairs
}

fn inline_table_has_key(tbl: &str, key: &str) -> bool {
    split_inline_table(tbl)
        .into_iter()
        .any(|(k, _)| unquote_key(k) == key)
}

fn inline_table_str(tbl: &str, key: &str) -> Option<String> {
    split_inline_table(tbl)
        .into_iter()
        .find(|(k, _)| unquote_key(k) == key)
        .and_then(|(_, v)| unquote_toml_str(v))
}

fn inline_table_bool(tbl: &str, key: &str) -> Option<bool> {
    split_inline_table(tbl)
        .into_iter()
        .find(|(k, _)| unquote_key(k) == key)
        .and_then(|(_, v)| match v.trim() {
            "true" => Some(true),
            "false" => Some(false),
            _ => None,
        })
}
