//! Independence source-scan tests and standalone `frob-verify` CLI tests (BD-026).

use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::{SystemTime, UNIX_EPOCH};

use frob_cert::blake3::{self, hash_hex};
use frob_cert::json::{JsonValue, parse_canonical, serialize_canonical};
use frob_cert::kinds::rules::{REFUSAL_QUERY_MISMATCH, RuleId};
use frob_cert::limits::{
    COMPILED_LIMITS, RULE_INPUT_UNREADABLE, RULE_JSON_KEY_ORDER, RULE_KIND_UNKNOWN,
};
use frob_cert::schema::{BUNDLE_SCHEMA_VERSION, bundle_leaf_digest};

fn crate_root() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
}

fn collect_rs_files(dir: &Path, out: &mut Vec<PathBuf>) {
    for entry in fs::read_dir(dir).unwrap() {
        let entry = entry.unwrap();
        let path = entry.path();
        if path.is_dir() {
            collect_rs_files(&path, out);
        } else if path.extension().and_then(|s| s.to_str()) == Some("rs") {
            out.push(path);
        }
    }
}

/// Strip `//` line comments and `/* ... */` block comments so token checks operate on code.
fn strip_comments(src: &str) -> String {
    let bytes = src.as_bytes();
    let mut out = String::with_capacity(src.len());
    let mut i = 0;
    while i < bytes.len() {
        if i + 1 < bytes.len() && bytes[i] == b'/' && bytes[i + 1] == b'/' {
            while i < bytes.len() && bytes[i] != b'\n' {
                i += 1;
            }
            continue;
        }
        if i + 1 < bytes.len() && bytes[i] == b'/' && bytes[i + 1] == b'*' {
            i += 2;
            while i + 1 < bytes.len() && !(bytes[i] == b'*' && bytes[i + 1] == b'/') {
                i += 1;
            }
            i = (i + 2).min(bytes.len());
            continue;
        }
        out.push(bytes[i] as char);
        i += 1;
    }
    out
}

fn contains_ident(haystack: &str, ident: &str) -> bool {
    let bytes = haystack.as_bytes();
    let needle = ident.as_bytes();
    if needle.is_empty() || bytes.len() < needle.len() {
        return false;
    }
    for start in 0..=bytes.len() - needle.len() {
        if &bytes[start..start + needle.len()] == needle {
            let before_ok = start == 0 || !is_ident_char(bytes[start - 1]);
            let after_pos = start + needle.len();
            let after_ok = after_pos == bytes.len() || !is_ident_char(bytes[after_pos]);
            if before_ok && after_ok {
                return true;
            }
        }
    }
    false
}

fn is_ident_char(b: u8) -> bool {
    b.is_ascii_alphanumeric() || b == b'_'
}

fn check_planted_module_gated(lib_src: &str) -> Result<(), String> {
    let code = strip_comments(lib_src);
    let lines: Vec<&str> = code
        .lines()
        .map(str::trim)
        .filter(|l| !l.is_empty())
        .collect();
    let mut found = false;
    for (idx, line) in lines.iter().enumerate() {
        let is_planted_mod = *line == "mod planted;"
            || *line == "pub mod planted;"
            || line.starts_with("pub(") && line.ends_with("mod planted;");
        if is_planted_mod {
            found = true;
            let prev = idx.checked_sub(1).and_then(|i| lines.get(i)).copied();
            if prev != Some("#[cfg(feature = \"planted\")]") {
                return Err(format!(
                    "`{line}` in src/lib.rs must be directly gated by `#[cfg(feature = \"planted\")]` (found {prev:?})"
                ));
            }
        }
    }
    if !found {
        return Err("src/lib.rs missing `#[cfg(feature = \"planted\")]` `mod planted;`".to_owned());
    }
    Ok(())
}

fn check_planted_env_calls(code: &str) -> Result<(), String> {
    let stripped = code.replace("std::env::var_os(\"FROB_PLANTED\")", "");
    if stripped.contains("std::env") || stripped.contains("env::") {
        return Err(
            "src/planted.rs may call only `std::env::var_os(\"FROB_PLANTED\")`".to_owned(),
        );
    }
    Ok(())
}

#[test]
fn source_scan_forbid_unsafe_and_forbidden_imports() {
    let root = crate_root();

    // 1. Crate roots forbid unsafe code, and `src/planted.rs` is compiled only with `planted`.
    let lib_src = fs::read_to_string(root.join("src/lib.rs")).unwrap();
    let bin_src = fs::read_to_string(root.join("src/bin/frob-verify.rs")).unwrap();
    check_planted_module_gated(&lib_src).expect("frob-cert src/lib.rs must gate mod planted");
    let uncfg_lib = lib_src.replace("#[cfg(feature = \"planted\")]", "");
    assert!(
        check_planted_module_gated(&uncfg_lib).is_err(),
        "negative control: ungated `mod planted;` in src/lib.rs must fail"
    );
    assert!(
        lib_src.trim_start().starts_with("#![forbid(unsafe_code)]"),
        "src/lib.rs must begin with #![forbid(unsafe_code)]"
    );
    assert!(
        bin_src.trim_start().starts_with("#![forbid(unsafe_code)]"),
        "src/bin/frob-verify.rs must begin with #![forbid(unsafe_code)]"
    );

    // 2. Scan every source file under src/.
    let mut rs_files = Vec::new();
    collect_rs_files(&root.join("src"), &mut rs_files);
    assert!(rs_files.len() >= 8);

    for path in &rs_files {
        let raw = fs::read_to_string(path).unwrap();
        let code = strip_comments(&raw);
        let rel = path.strip_prefix(&root).unwrap();
        let is_bin = rel == Path::new("src/bin/frob-verify.rs");
        let is_planted = rel == Path::new("src/planted.rs");

        // Zero unsafe keyword anywhere (except inside forbid(unsafe_code)).
        let without_forbid = code.replace("#![forbid(unsafe_code)]", "");
        assert!(
            !contains_ident(&without_forbid, "unsafe"),
            "forbidden `unsafe` found in {}",
            rel.display()
        );

        // Zero floating-point types anywhere in src/.
        assert!(
            !contains_ident(&code, "f32") && !contains_ident(&code, "f64"),
            "forbidden floating-point type found in {}",
            rel.display()
        );

        // Zero network or subprocess spawning anywhere in src/.
        assert!(
            !code.contains("std::net") && !code.contains("net::"),
            "forbidden std::net reference in {}",
            rel.display()
        );
        assert!(
            !code.contains("Command"),
            "forbidden std::process::Command reference in {}",
            rel.display()
        );

        if is_planted {
            // `src/planted.rs` is compiled strictly under `#[cfg(feature = "planted")]`
            // (enforced above with its ungated negative control), and every `env::` call
            // in it must be literally `env::var_os("FROB_PLANTED")`.
            check_planted_env_calls(&code).unwrap_or_else(|e| panic!("{}: {e}", rel.display()));
            let bad_env = code.replace("FROB_PLANTED", "HOME");
            assert!(
                check_planted_env_calls(&bad_env).is_err(),
                "negative control: env::var_os(\"HOME\") in {} must fail",
                rel.display()
            );
        } else if !is_bin {
            assert!(
                !code.contains("std::env") && !code.contains("std::process"),
                "forbidden std::env or std::process in library module {}",
                rel.display()
            );
        } else {
            // Binary may only call std::env::args_os() for CLI arguments; never read env vars.
            for forbidden_env in [
                "env::var",
                "env::vars",
                "current_dir",
                "temp_dir",
                "home_dir",
                "current_exe",
                "set_var",
                "remove_var",
            ] {
                assert!(
                    !code.contains(forbidden_env),
                    "forbidden environment call `{forbidden_env}` in {}",
                    rel.display()
                );
            }
        }
    }

    // 3. Cargo.toml has zero dependencies and zero workspace inheritance.
    let cargo_toml = fs::read_to_string(root.join("Cargo.toml")).unwrap();
    assert!(
        !cargo_toml.contains("workspace = true") && !cargo_toml.contains("workspace=true"),
        "crates/frob-cert/Cargo.toml must not inherit any workspace keys"
    );
    let mut section = String::new();
    for line in cargo_toml.lines() {
        let trimmed = line.trim();
        if trimmed.is_empty() || trimmed.starts_with('#') {
            continue;
        }
        if trimmed.starts_with('[') && trimmed.ends_with(']') {
            section = trimmed.to_string();
            continue;
        }
        if matches!(
            section.as_str(),
            "[dependencies]" | "[dev-dependencies]" | "[build-dependencies]"
        ) {
            panic!("crates/frob-cert/Cargo.toml must keep {section} empty, found: {trimmed}");
        }
    }

    // 4. rust-toolchain.toml names a pinned stable release (not nightly/beta).
    let toolchain = fs::read_to_string(root.join("rust-toolchain.toml")).unwrap();
    let channel_line = toolchain
        .lines()
        .map(str::trim)
        .find(|l| l.starts_with("channel"))
        .expect("rust-toolchain.toml must declare channel");
    assert!(channel_line.contains("\"1."), "channel line: {channel_line}");
    assert!(
        !channel_line.contains("nightly") && !channel_line.contains("beta"),
        "channel must be a stable release: {channel_line}"
    );

    // 5. CONTRACT.md exists with all 10 required sections and determinism class D0.
    let contract = fs::read_to_string(root.join("CONTRACT.md")).unwrap();
    for required in [
        "Purpose",
        "Inputs",
        "Outputs",
        "Invariants",
        "Refusals",
        "Determinism",
        "Evidence",
        "Validity",
        "Oracles",
        "Known",
        "D0",
    ] {
        assert!(
            contract.contains(required),
            "CONTRACT.md missing required section/term {required:?}"
        );
    }
}

#[test]
fn verify_reads_only_named_files() {
    let base = std::env::var_os("BIG_SCRATCH")
        .or_else(|| std::env::var_os("TMPDIR"))
        .map(PathBuf::from)
        .unwrap_or_else(std::env::temp_dir);
    let stamp = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_nanos();
    let scratch = base
        .join("frob-BrownHeron")
        .join(format!("test-verify-{}-{stamp}", std::process::id()));
    fs::create_dir_all(&scratch).unwrap();

    // Named canonical bundle + unreadable sibling file in the same directory.
    let bundle_bytes = br#"{"a":2,"b":1}"#;
    let bundle_path = scratch.join("bundle.json");
    let sibling_path = scratch.join("unreadable_sibling.json");
    let reser_path = scratch.join("reserialized.json");
    fs::write(&bundle_path, bundle_bytes).unwrap();
    fs::write(&sibling_path, br#"{"secret":true}"#).unwrap();

    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(&sibling_path, fs::Permissions::from_mode(0o000)).unwrap();
    }

    let bin = env!("CARGO_BIN_EXE_frob-verify");
    let output = Command::new(bin)
        .env_clear()
        .current_dir(&scratch)
        .arg("bundle.json")
        .arg("--reserialize")
        .arg(&reser_path)
        .output()
        .unwrap();

    // Restore permissions on sibling file (never delete files; leave scratch readable).
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let _ = fs::set_permissions(&sibling_path, fs::Permissions::from_mode(0o644));
    }

    let stdout = String::from_utf8_lossy(&output.stdout);
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert_eq!(
        output.status.code(),
        Some(0),
        "expected exit 0, stdout={stdout:?}, stderr={stderr:?}"
    );
    assert!(stdout.contains("accept"), "stdout={stdout:?}");
    assert!(stdout.contains(&hash_hex(bundle_bytes)), "stdout={stdout:?}");
    assert!(stdout.contains("limits:"), "stdout={stdout:?}");
    assert!(stdout.contains("trusted base:"), "stdout={stdout:?}");

    // --reserialize output is byte-identical to input.
    let reser_bytes = fs::read(&reser_path).unwrap();
    assert_eq!(reser_bytes, bundle_bytes);

    // --json mode emits valid canonical JSON.
    let json_out = Command::new(bin)
        .env_clear()
        .arg("--json")
        .arg(&bundle_path)
        .output()
        .unwrap();
    assert_eq!(json_out.status.code(), Some(0));
    let json_line = String::from_utf8(json_out.stdout).unwrap();
    let trimmed = json_line.trim_end_matches('\n');
    let parsed_report = parse_canonical(trimmed.as_bytes(), &COMPILED_LIMITS).unwrap();
    assert_eq!(
        parsed_report.get("overall").and_then(|v| v.as_str()),
        Some("accept")
    );

    // Unknown proof kind -> reject with kind.unknown, exit 3.
    let unknown_path = scratch.join("unknown_kind.frobcert");
    fs::write(&unknown_path, br#"{"proof":{"kind":"mystery-proof/1"}}"#).unwrap();
    let unknown_out = Command::new(bin)
        .env_clear()
        .arg(&unknown_path)
        .output()
        .unwrap();
    assert_eq!(unknown_out.status.code(), Some(3));
    let u_stdout = String::from_utf8_lossy(&unknown_out.stdout);
    assert!(u_stdout.contains("reject"));
    assert!(u_stdout.contains(RULE_KIND_UNKNOWN));

    // Non-canonical JSON -> reject with json.key-order, exit 3.
    let noncanon_path = scratch.join("noncanon.json");
    fs::write(&noncanon_path, br#"{"b":1,"a":2}"#).unwrap();
    let noncanon_out = Command::new(bin)
        .env_clear()
        .arg(&noncanon_path)
        .output()
        .unwrap();
    assert_eq!(noncanon_out.status.code(), Some(3));
    let nc_stdout = String::from_utf8_lossy(&noncanon_out.stdout);
    assert!(nc_stdout.contains("reject"));
    assert!(nc_stdout.contains(RULE_JSON_KEY_ORDER));

    // Missing file -> reject with input.unreadable, exit 3.
    let missing_out = Command::new(bin)
        .env_clear()
        .arg(scratch.join("does_not_exist.frobcert"))
        .output()
        .unwrap();
    assert_eq!(missing_out.status.code(), Some(3));
    let m_stdout = String::from_utf8_lossy(&missing_out.stdout);
    assert!(m_stdout.contains("reject"));
    assert!(m_stdout.contains(RULE_INPUT_UNREADABLE));
}

fn cli_ldlt_doc(diag_a: i64, class_label: &str) -> JsonValue {
    let diag = diag_a.to_string();
    let matrix = JsonValue::Arr(vec![
        JsonValue::Arr(vec![JsonValue::Str(diag), JsonValue::Str("1".into())]),
        JsonValue::Arr(vec![JsonValue::Str("1".into()), JsonValue::Str("2".into())]),
    ]);
    let domain = JsonValue::Obj(vec![
        (
            "cell".into(),
            JsonValue::Obj(vec![
                (
                    "hi".into(),
                    JsonValue::Arr(vec![JsonValue::Str("0".into()), JsonValue::Str("1".into())]),
                ),
                (
                    "lo".into(),
                    JsonValue::Arr(vec![JsonValue::Str("0".into()), JsonValue::Str("1".into())]),
                ),
            ]),
        ),
        ("chart".into(), JsonValue::Str("fixed matrix instance".into())),
    ]);
    let policy_class = JsonValue::Obj(vec![
        ("kind".into(), JsonValue::Str("fixed-matrix".into())),
        ("randomization".into(), JsonValue::Str("none".into())),
    ]);
    let policy_digest = hash_hex(serialize_canonical(&policy_class).as_bytes());
    let query_obj = JsonValue::Obj(vec![
        ("assumptions".into(), JsonValue::Arr(vec![])),
        ("domain".into(), domain.clone()),
        ("model".into(), JsonValue::Str("matrix:synthetic".into())),
        ("policy_class".into(), policy_class),
        ("quantifiers".into(), JsonValue::Arr(vec![])),
        ("schema".into(), JsonValue::Str("frob.kernel.query/1".into())),
        (
            "statement".into(),
            JsonValue::Obj(vec![
                (
                    "claim".into(),
                    JsonValue::Str("symmetric with positive pivots".into()),
                ),
                ("matrix".into(), matrix.clone()),
                (
                    "schema".into(),
                    JsonValue::Str("frob.cert.payload.rational-ldlt/1".into()),
                ),
            ]),
        ),
    ]);
    let query_bytes = serialize_canonical(&query_obj);
    let query_blake3 = hash_hex(query_bytes.as_bytes());
    let mut entries: Vec<(String, JsonValue)> = vec![
        ("assumptions".into(), JsonValue::Arr(vec![])),
        (
            "authorization".into(),
            JsonValue::Obj(vec![
                ("execution_authorized".into(), JsonValue::Bool(false)),
                ("hardware_safety_signoff".into(), JsonValue::Bool(false)),
                ("sim_to_real_certified".into(), JsonValue::Bool(false)),
            ]),
        ),
        (
            "checker".into(),
            JsonValue::Obj(vec![
                ("build".into(), JsonValue::Str("0.0.1".into())),
                ("name".into(), JsonValue::Str("frob-verify".into())),
            ]),
        ),
        (
            "claim".into(),
            JsonValue::Obj(vec![
                ("class".into(), JsonValue::Str(class_label.into())),
                ("horizon".into(), JsonValue::Str("none".into())),
                ("kind".into(), JsonValue::Str("kernel-identity".into())),
                ("quantifiers".into(), JsonValue::Arr(vec![])),
            ]),
        ),
        (
            "definitions".into(),
            JsonValue::Obj(vec![
                ("clocks".into(), JsonValue::Arr(vec![])),
                ("frame".into(), JsonValue::Str("matrix basis".into())),
                ("ports_ordered".into(), JsonValue::Arr(vec![])),
                ("units".into(), JsonValue::Str("dimensionless".into())),
            ]),
        ),
        ("domain".into(), domain),
        ("expected_verdict".into(), JsonValue::Str("accept".into())),
        (
            "lineage".into(),
            JsonValue::Obj(vec![
                ("alpha_spend".into(), JsonValue::Arr(vec![])),
                ("merkle_root".into(), JsonValue::Str(String::new())),
            ]),
        ),
        (
            "plant".into(),
            JsonValue::Obj(vec![
                ("model".into(), JsonValue::Str("matrix:synthetic".into())),
                ("policy_class".into(), JsonValue::Str(policy_digest)),
            ]),
        ),
        (
            "proof".into(),
            JsonValue::Obj(vec![
                ("kind".into(), JsonValue::Str("rational-ldlt".into())),
                (
                    "payload".into(),
                    JsonValue::Obj(vec![
                        (
                            "claim".into(),
                            JsonValue::Str("symmetric with positive pivots".into()),
                        ),
                        ("matrix".into(), matrix),
                    ]),
                ),
                (
                    "primitive_equations".into(),
                    JsonValue::Arr(vec![
                        JsonValue::Str("A = transpose(A)".into()),
                        JsonValue::Str("A = L*diag(d)*transpose(L)".into()),
                        JsonValue::Str("diag(L) = 1".into()),
                        JsonValue::Str("d > 0".into()),
                    ]),
                ),
                ("version".into(), JsonValue::Int(1)),
            ]),
        ),
        (
            "query".into(),
            JsonValue::Obj(vec![
                ("blake3".into(), JsonValue::Str(query_blake3)),
                ("bytes".into(), JsonValue::Str(query_bytes)),
            ]),
        ),
        ("schema".into(), JsonValue::Str(BUNDLE_SCHEMA_VERSION.into())),
    ];
    entries.sort_by(|(a, _), (b, _)| a.cmp(b));
    JsonValue::Obj(entries)
}

fn cli_set_field(obj: &mut JsonValue, key: &str, val: JsonValue) {
    let entries = match obj {
        JsonValue::Obj(e) => e,
        _ => unreachable!("expected JSON object"),
    };
    if let Some((_, slot)) = entries.iter_mut().find(|(k, _)| k == key) {
        *slot = val;
    } else {
        entries.push((key.to_string(), val));
        entries.sort_by(|(a, _), (b, _)| a.cmp(b));
    }
}

fn cli_get_mut<'a>(obj: &'a mut JsonValue, key: &str) -> &'a mut JsonValue {
    let entries = match obj {
        JsonValue::Obj(e) => e,
        _ => unreachable!("expected JSON object"),
    };
    &mut entries
        .iter_mut()
        .find(|(k, _)| k == key)
        .expect("object key")
        .1
}

fn cli_independent_merkle_root(leaves: &[[u8; 32]]) -> String {
    let mut level = leaves.to_vec();
    level.sort();
    while level.len() > 1 {
        let mut next = Vec::with_capacity(level.len().div_ceil(2));
        let mut idx = 0;
        while idx < level.len() {
            if idx + 1 < level.len() {
                let mut buf = [0u8; 65];
                buf[0] = 0x01;
                buf[1..33].copy_from_slice(&level[idx]);
                buf[33..65].copy_from_slice(&level[idx + 1]);
                next.push(blake3::hash(&buf));
                idx += 2;
            } else {
                next.push(level[idx]);
                idx += 1;
            }
        }
        level = next;
    }
    blake3::to_hex(&level[0])
}

fn cli_seal_singleton(doc: &mut JsonValue) -> (Vec<u8>, String) {
    let leaf = bundle_leaf_digest(doc).expect("leaf digest");
    let root_hex = blake3::to_hex(&leaf);
    cli_set_field(
        cli_get_mut(doc, "lineage"),
        "merkle_root",
        JsonValue::Str(root_hex.clone()),
    );
    (serialize_canonical(doc).into_bytes(), root_hex)
}

fn run_cli_json(bin: &str, cwd: &Path, args: &[&str]) -> (Option<i32>, JsonValue, String) {
    let out = Command::new(bin)
        .env_clear()
        .current_dir(cwd)
        .arg("--json")
        .args(args)
        .output()
        .expect("run frob-verify --json");
    let stdout = String::from_utf8(out.stdout).expect("utf8 stdout");
    let stderr = String::from_utf8(out.stderr).expect("utf8 stderr");
    let parsed = parse_canonical(stdout.trim_end_matches('\n').as_bytes(), &COMPILED_LIMITS)
        .expect("frob-verify --json output must be canonical JSON");
    (out.status.code(), parsed, stderr)
}

fn run_cli_plain(bin: &str, cwd: &Path, args: &[&str]) -> (Option<i32>, String, String) {
    let out = Command::new(bin)
        .env_clear()
        .current_dir(cwd)
        .args(args)
        .output()
        .expect("run frob-verify plain");
    (
        out.status.code(),
        String::from_utf8(out.stdout).expect("utf8 stdout"),
        String::from_utf8(out.stderr).expect("utf8 stderr"),
    )
}

#[test]
fn cli_bundle_set_and_offered_query_scope_invariants() {
    let base = std::env::var_os("BIG_SCRATCH")
        .or_else(|| std::env::var_os("TMPDIR"))
        .map(PathBuf::from)
        .unwrap_or_else(std::env::temp_dir);
    let stamp = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_nanos();
    let scratch = base
        .join("frob-ChartreuseFern")
        .join(format!("test-set-scope-{}-{stamp}", std::process::id()));
    fs::create_dir_all(&scratch).unwrap();

    // Unreadable sibling file verifies frob-verify never scans the working directory.
    let sibling = scratch.join("unreadable_sibling.json");
    fs::write(&sibling, br#"{"secret":true}"#).unwrap();
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(&sibling, fs::Permissions::from_mode(0o000)).unwrap();
    }

    // Build B1, an identical copy under a distinct filename, B2, empty `{}`, unknown schema,
    // matching/different queries, an unsupported bundle, and a valid 6-leaf (5 Certified + 1 Tested) set.
    let mut b1_doc = cli_ldlt_doc(2, "Certified");
    let q_match = b1_doc
        .get("query")
        .and_then(|q| q.get("bytes"))
        .and_then(JsonValue::as_str)
        .unwrap()
        .as_bytes()
        .to_vec();
    let (b1_bytes, b1_root) = cli_seal_singleton(&mut b1_doc);

    let mut b2_doc = cli_ldlt_doc(3, "Certified");
    let q_diff = b2_doc
        .get("query")
        .and_then(|q| q.get("bytes"))
        .and_then(JsonValue::as_str)
        .unwrap()
        .as_bytes()
        .to_vec();
    let (b2_bytes, _b2_root) = cli_seal_singleton(&mut b2_doc);
    let expected_pair_root = cli_independent_merkle_root(&[
        bundle_leaf_digest(&b1_doc).unwrap(),
        bundle_leaf_digest(&b2_doc).unwrap(),
    ]);

    fs::write(scratch.join("b1.frobcert"), &b1_bytes).unwrap();
    fs::write(scratch.join("b1_copy.frobcert"), &b1_bytes).unwrap();
    fs::write(scratch.join("b2.frobcert"), &b2_bytes).unwrap();
    fs::write(scratch.join("empty.json"), b"{}").unwrap();
    fs::write(
        scratch.join("unknown_schema.json"),
        br#"{"schema":"frob.other/1"}"#,
    )
    .unwrap();
    fs::write(scratch.join("q_match.json"), &q_match).unwrap();
    fs::write(scratch.join("q_diff.json"), &q_diff).unwrap();

    let mut six_docs = [
        cli_ldlt_doc(2, "Certified"),
        cli_ldlt_doc(3, "Certified"),
        cli_ldlt_doc(4, "Certified"),
        cli_ldlt_doc(5, "Certified"),
        cli_ldlt_doc(6, "Certified"),
        cli_ldlt_doc(7, "Tested"),
    ];
    let six_leaves: Vec<[u8; 32]> = six_docs
        .iter()
        .map(|d| bundle_leaf_digest(d).unwrap())
        .collect();
    let six_root = cli_independent_merkle_root(&six_leaves);
    let six_names = [
        "s1.frobcert",
        "s2.frobcert",
        "s3.frobcert",
        "s4.frobcert",
        "s5.frobcert",
        "s6_tested.frobcert",
    ];
    for (doc, name) in six_docs.iter_mut().zip(six_names) {
        cli_set_field(
            cli_get_mut(doc, "lineage"),
            "merkle_root",
            JsonValue::Str(six_root.clone()),
        );
        fs::write(scratch.join(name), serialize_canonical(doc).as_bytes()).unwrap();
    }

    // One-member mutated copy of s1 keeping the original declared six_root.
    let mut s1_mut_doc = cli_ldlt_doc(99, "Certified");
    cli_set_field(
        cli_get_mut(&mut s1_mut_doc, "lineage"),
        "merkle_root",
        JsonValue::Str(six_root.clone()),
    );
    fs::write(
        scratch.join("s1_mutated.frobcert"),
        serialize_canonical(&s1_mut_doc).as_bytes(),
    )
    .unwrap();

    // Unsupported bundle pair sharing its 2-leaf root with an accepting leaf.
    let mut unsup_doc = cli_ldlt_doc(11, "Certified");
    cli_set_field(
        cli_get_mut(&mut unsup_doc, "proof"),
        "kind",
        JsonValue::Str("interval-root".into()),
    );
    let mut pair_unsup_docs = [cli_ldlt_doc(10, "Certified"), unsup_doc];
    let unsup_pair_root = cli_independent_merkle_root(&[
        bundle_leaf_digest(&pair_unsup_docs[0]).unwrap(),
        bundle_leaf_digest(&pair_unsup_docs[1]).unwrap(),
    ]);
    for (doc, name) in pair_unsup_docs
        .iter_mut()
        .zip(["u_accept.frobcert", "u_unsup.frobcert"])
    {
        cli_set_field(
            cli_get_mut(doc, "lineage"),
            "merkle_root",
            JsonValue::Str(unsup_pair_root.clone()),
        );
        fs::write(scratch.join(name), serialize_canonical(doc).as_bytes()).unwrap();
    }

    let bin = env!("CARGO_BIN_EXE_frob-verify");

    // 1. Valid singleton B1: exit 0, declared root reported with recomputed=false.
    let (code, doc, _) = run_cli_json(bin, &scratch, &["b1.frobcert"]);
    assert_eq!(code, Some(0));
    assert_eq!(doc.get("overall").and_then(JsonValue::as_str), Some("accept"));
    let set = doc.get("set").unwrap();
    assert_eq!(set.get("recomputed").and_then(JsonValue::as_bool), Some(false));
    assert_eq!(
        set.get("merkle_root").and_then(JsonValue::as_str),
        Some(b1_root.as_str())
    );
    let (pcode, pstdout, _) = run_cli_plain(bin, &scratch, &["b1.frobcert"]);
    assert_eq!(pcode, Some(0));
    assert!(pstdout.contains("merkle_root=not-recomputed"), "{pstdout}");
    assert!(
        pstdout.contains(&format!("declared_merkle_root={b1_root}")),
        "{pstdout}"
    );
    assert!(pstdout.contains("recomputed=false"), "{pstdout}");

    // 2. Pure duplicate set: both repeated path (B1 B1) and distinct filenames (B1 B1_copy).
    for pair_args in [
        ["b1.frobcert", "b1.frobcert"],
        ["b1.frobcert", "b1_copy.frobcert"],
    ] {
        let (code, doc, _) = run_cli_json(bin, &scratch, &pair_args);
        assert_eq!(code, Some(3), "duplicate pair {pair_args:?}");
        assert_eq!(doc.get("overall").and_then(JsonValue::as_str), Some("reject"));
        let set = doc.get("set").unwrap();
        assert_eq!(
            set.get("rule").and_then(JsonValue::as_str),
            Some(RuleId::HashMerkleDuplicate.as_str())
        );
        let (pcode, pstdout, _) = run_cli_plain(bin, &scratch, &pair_args);
        assert_eq!(pcode, Some(3));
        assert!(pstdout.contains("hash.merkle-duplicate"), "{pstdout}");
    }

    // 3. Adding schemaless `{}` in EVERY position to duplicate set still rejects (never accepts).
    for (mixed_args, empty_idx) in [
        (["empty.json", "b1.frobcert", "b1.frobcert"], 0usize),
        (["b1.frobcert", "empty.json", "b1.frobcert"], 1usize),
        (["b1.frobcert", "b1.frobcert", "empty.json"], 2usize),
        (["b1.frobcert", "b1_copy.frobcert", "empty.json"], 2usize),
    ] {
        let (code, doc, _) = run_cli_json(bin, &scratch, &mixed_args);
        assert_eq!(code, Some(3), "mixed duplicate {mixed_args:?}");
        assert_eq!(doc.get("overall").and_then(JsonValue::as_str), Some("reject"));
        let set = doc.get("set").unwrap();
        assert_eq!(
            set.get("rule").and_then(JsonValue::as_str),
            Some(RuleId::SchemaMissingField.as_str())
        );
        assert_eq!(
            set.get("path").and_then(JsonValue::as_str),
            Some(format!("bundles[{empty_idx}].schema").as_str())
        );
        let (pcode, pstdout, _) = run_cli_plain(bin, &scratch, &mixed_args);
        assert_eq!(pcode, Some(3));
        assert!(pstdout.contains("schema.missing-field"), "{pstdout}");
    }

    // 4. Two individually valid leaves with mismatched declared roots (B1 B2) and with `{}`.
    let (code, doc, _) = run_cli_json(bin, &scratch, &["b1.frobcert", "b2.frobcert"]);
    assert_eq!(code, Some(3));
    assert_eq!(doc.get("overall").and_then(JsonValue::as_str), Some("reject"));
    let set = doc.get("set").unwrap();
    assert_eq!(set.get("recomputed").and_then(JsonValue::as_bool), Some(true));
    assert_eq!(
        set.get("merkle_root").and_then(JsonValue::as_str),
        Some(expected_pair_root.as_str())
    );
    assert_eq!(
        set.get("rule").and_then(JsonValue::as_str),
        Some(RuleId::HashMerkleRoot.as_str())
    );
    let (pcode, pstdout, _) = run_cli_plain(bin, &scratch, &["b1.frobcert", "b2.frobcert"]);
    assert_eq!(pcode, Some(3));
    assert!(pstdout.contains("hash.merkle-root"), "{pstdout}");

    for mixed_pair in [
        ["b1.frobcert", "b2.frobcert", "empty.json"],
        ["empty.json", "b1.frobcert", "b2.frobcert"],
        ["b1.frobcert", "empty.json", "b2.frobcert"],
    ] {
        let (code, doc, _) = run_cli_json(bin, &scratch, &mixed_pair);
        assert_eq!(code, Some(3));
        assert_eq!(doc.get("overall").and_then(JsonValue::as_str), Some("reject"));
        let (pcode, pstdout, _) = run_cli_plain(bin, &scratch, &mixed_pair);
        assert_eq!(pcode, Some(3));
        assert!(pstdout.contains("schema.missing-field"), "{pstdout}");
    }

    // 5. Six-leaf 6/3/2/1 accepting set in original and reversed/permuted orders, plus mutation and non-bundle rejection.
    let six_permuted = [
        "s4.frobcert",
        "s6_tested.frobcert",
        "s1.frobcert",
        "s5.frobcert",
        "s2.frobcert",
        "s3.frobcert",
    ];
    for order in [&six_names[..], &six_permuted[..]] {
        let (code, doc, _) = run_cli_json(bin, &scratch, order);
        assert_eq!(code, Some(0), "six-leaf order {order:?}");
        assert_eq!(doc.get("overall").and_then(JsonValue::as_str), Some("accept"));
        let set = doc.get("set").unwrap();
        assert_eq!(set.get("recomputed").and_then(JsonValue::as_bool), Some(true));
        assert_eq!(
            set.get("merkle_root").and_then(JsonValue::as_str),
            Some(six_root.as_str())
        );
        assert_eq!(set.get("class").and_then(JsonValue::as_str), Some("Tested"));
        assert_eq!(
            set.get("weakest_entry").and_then(JsonValue::as_str),
            Some("s6_tested.frobcert")
        );
        assert_eq!(
            set.get("level_widths"),
            Some(&JsonValue::Arr(vec![
                JsonValue::Int(6),
                JsonValue::Int(3),
                JsonValue::Int(2),
                JsonValue::Int(1),
            ]))
        );
        let (pcode, pstdout, _) = run_cli_plain(bin, &scratch, order);
        assert_eq!(pcode, Some(0));
        assert!(pstdout.contains("set: accept entries=6 class=Tested"), "{pstdout}");
        assert!(pstdout.contains(&format!("merkle_root={six_root}")), "{pstdout}");
    }

    let six_mutated = [
        "s1_mutated.frobcert",
        "s2.frobcert",
        "s3.frobcert",
        "s4.frobcert",
        "s5.frobcert",
        "s6_tested.frobcert",
    ];
    let (code, doc, _) = run_cli_json(bin, &scratch, &six_mutated);
    assert_eq!(code, Some(3));
    assert_eq!(
        doc.get("set")
            .and_then(|s| s.get("rule"))
            .and_then(JsonValue::as_str),
        Some(RuleId::HashMerkleRoot.as_str())
    );
    assert_ne!(
        doc.get("set")
            .and_then(|s| s.get("merkle_root"))
            .and_then(JsonValue::as_str),
        Some(six_root.as_str())
    );

    let (code, doc, _) = run_cli_json(bin, &scratch, &["b1.frobcert", "unknown_schema.json"]);
    assert_eq!(code, Some(3));
    assert_eq!(
        doc.get("set")
            .and_then(|s| s.get("rule"))
            .and_then(JsonValue::as_str),
        Some(RuleId::SchemaUnknown.as_str())
    );

    // 6. Offered query and --canonical-only combinations.
    let (code, doc, _) = run_cli_json(bin, &scratch, &["--query", "q_match.json", "b1.frobcert"]);
    assert_eq!(code, Some(0));
    assert_eq!(doc.get("overall").and_then(JsonValue::as_str), Some("accept"));

    let (code, doc, _) = run_cli_json(bin, &scratch, &["--query", "q_diff.json", "b1.frobcert"]);
    assert_eq!(code, Some(3));
    let r0 = &doc.get("reports").unwrap().as_arr().unwrap()[0];
    assert_eq!(
        r0.get("rule").and_then(JsonValue::as_str),
        Some(RuleId::QueryMismatch.as_str())
    );
    assert_eq!(
        r0.get("refusal").and_then(JsonValue::as_str),
        Some(REFUSAL_QUERY_MISMATCH)
    );
    let (pcode, pstdout, _) =
        run_cli_plain(bin, &scratch, &["--query", "q_diff.json", "b1.frobcert"]);
    assert_eq!(pcode, Some(3));
    assert!(pstdout.contains("query.mismatch"), "{pstdout}");
    assert!(pstdout.contains(REFUSAL_QUERY_MISMATCH), "{pstdout}");

    // Incompatible mode: --canonical-only + --query refuses with exit 3 before emitting a report.
    for extra in [&["--json"][..], &[][..]] {
        let mut cmd = Command::new(bin);
        cmd.env_clear()
            .current_dir(&scratch)
            .args(extra)
            .args(["--canonical-only", "--query", "q_diff.json", "b1.frobcert"]);
        let out = cmd.output().unwrap();
        assert_eq!(out.status.code(), Some(3));
        assert!(out.stdout.is_empty(), "must not emit report on usage error");
        let stderr = String::from_utf8_lossy(&out.stderr);
        assert!(stderr.contains("--canonical-only"), "{stderr}");
        assert!(stderr.contains("--query"), "{stderr}");
    }

    // Offered query against `{}` alone rejects (never accepts).
    let (code, doc, _) = run_cli_json(bin, &scratch, &["--query", "q_diff.json", "empty.json"]);
    assert_eq!(code, Some(3));
    assert_eq!(doc.get("overall").and_then(JsonValue::as_str), Some("reject"));
    assert_eq!(
        doc.get("reports").unwrap().as_arr().unwrap()[0]
            .get("rule")
            .and_then(JsonValue::as_str),
        Some(RuleId::SchemaMissingField.as_str())
    );
    let (pcode, pstdout, _) =
        run_cli_plain(bin, &scratch, &["--query", "q_diff.json", "empty.json"]);
    assert_eq!(pcode, Some(3));
    assert!(pstdout.contains("schema.missing-field"), "{pstdout}");

    // Standalone `{}` without --query still accepts (M0 floor preserved).
    let (code, doc, _) = run_cli_json(bin, &scratch, &["empty.json"]);
    assert_eq!(code, Some(0));
    assert_eq!(doc.get("overall").and_then(JsonValue::as_str), Some("accept"));

    // Standalone --canonical-only + --reserialize still works and is byte-identical.
    let reser_out = scratch.join("b1_canonical_reserialized.frobcert");
    let (pcode, pstdout, _) = run_cli_plain(
        bin,
        &scratch,
        &[
            "--canonical-only",
            "--reserialize",
            reser_out.to_str().unwrap(),
            "b1.frobcert",
        ],
    );
    assert_eq!(pcode, Some(0), "{pstdout}");
    assert_eq!(fs::read(&reser_out).unwrap(), b1_bytes);

    // Preceding query mismatch on duplicate set reports query.mismatch (FROB-REF-826) first.
    let (code, doc, _) = run_cli_json(
        bin,
        &scratch,
        &["--query", "q_diff.json", "b1.frobcert", "b1.frobcert"],
    );
    assert_eq!(code, Some(3));
    let set = doc.get("set").unwrap();
    assert_eq!(
        set.get("rule").and_then(JsonValue::as_str),
        Some(RuleId::QueryMismatch.as_str())
    );
    assert_eq!(
        set.get("refusal").and_then(JsonValue::as_str),
        Some(REFUSAL_QUERY_MISMATCH)
    );

    // 7. Unsupported set returns exit 2; duplicate unsupported rejects with exit 3.
    let (code, doc, _) = run_cli_json(bin, &scratch, &["u_accept.frobcert", "u_unsup.frobcert"]);
    assert_eq!(code, Some(2));
    assert_eq!(
        doc.get("overall").and_then(JsonValue::as_str),
        Some("unsupported")
    );
    let (code, doc, _) = run_cli_json(bin, &scratch, &["u_unsup.frobcert", "u_unsup.frobcert"]);
    assert_eq!(code, Some(3));
    assert_eq!(
        doc.get("set")
            .and_then(|s| s.get("rule"))
            .and_then(JsonValue::as_str),
        Some(RuleId::HashMerkleDuplicate.as_str())
    );

    // Original input files remained untouched throughout.
    assert_eq!(fs::read(scratch.join("b1.frobcert")).unwrap(), b1_bytes);
    assert_eq!(fs::read(scratch.join("empty.json")).unwrap(), b"{}");

    // Restore sibling permissions (never delete files).
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let _ = fs::set_permissions(&sibling, fs::Permissions::from_mode(0o644));
    }
}
