#![deny(unsafe_code)]

//! Integration tests for the bedrock-direct list and per-crate rules (`N33a-12`, §33.3, §33.12, L-2).
//!
//! Run with:
//! - `cargo test -p xtask deps::bedrock`
//! - `cargo test -p xtask --test bedrock_deps`
//!
//! Synthetic scratch workspaces live under `${BIG_SCRATCH:-${TMPDIR:-/tmp}}/frob-WhiteShore/`
//! and are never deleted (AGENTS.md Rule 6). Every check resolves offline through real
//! `cargo metadata --locked --offline` and reads `[bedrock_direct]` dynamically from
//! `crates/frob-fsim/contract.toml`.

mod deps {
    mod bedrock {
        use std::env;
        use std::fs;
        use std::path::{Path, PathBuf};
        use std::process::{Command, ExitCode};
        use std::sync::atomic::{AtomicU64, Ordering};
        use std::time::{SystemTime, UNIX_EPOCH};

        use xtask::check_contracts::{self, RULE_CONTRACT_SCHEMA, check_contracts};
        use xtask::check_deps::{
            self, RULE_FSIM_BEDROCK_FEATURE, RULE_FSIM_VOLATILE_EDGE, RULE_L2_FS_QTY_DIRECT,
            check_deps, load_bedrock_direct, parse_bedrock_direct_bytes,
        };
        use xtask::cli::{self, CheckFn, EXIT_USAGE};
        use xtask::crate_map::Finding;
        use xtask::inversions::INVERSIONS;
        use xtask::metadata::{WorkspaceRoot, normalize_rel_path};
        use xtask::stack::lifts;

        static COUNTER: AtomicU64 = AtomicU64::new(0);

        const SAMPLE_RECEIPT: &str =
            "d3b0885b1d5bfbe09039a84ae190c40fce4ad3b0b81b5c28bf946201987462d4";
        const SAMPLE_GIT_REV: &str = "1111111111111111111111111111111111111111";

        const EXPECTED_TEN: [&str; 10] = [
            "fs-ga",
            "fs-math",
            "fs-qty",
            "fs-rand",
            "fs-blake3",
            "fs-ivl",
            "fs-simd",
            "fs-exec",
            "fs-evidence",
            "fs-ad",
        ];

        const CHECK_DEPS_CMD: &[(&str, CheckFn)] = &[("check-deps", check_deps::run_command)];

        fn repo_root() -> PathBuf {
            PathBuf::from(env!("CARGO_MANIFEST_DIR"))
                .parent()
                .and_then(Path::parent)
                .expect("crates/xtask sits two levels below repo root")
                .to_path_buf()
        }

        fn make_scratch_dir(label: &str) -> PathBuf {
            let base = env::var_os("BIG_SCRATCH")
                .or_else(|| env::var_os("TMPDIR"))
                .map(PathBuf::from)
                .unwrap_or_else(|| PathBuf::from("/tmp"));
            let ts = SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .map_or(0, |d| d.as_secs());
            let n = COUNTER.fetch_add(1, Ordering::Relaxed);
            let pid = std::process::id();
            let dir = base
                .join("frob-WhiteShore")
                .join(format!("xtask-bedrock-deps-{label}-{ts}-{pid}-{n}"));
            fs::create_dir_all(&dir).expect("create scratch dir");
            dir
        }

        fn write_file(path: &Path, content: &str) {
            if let Some(parent) = path.parent() {
                fs::create_dir_all(parent).expect("create parent dirs");
            }
            fs::write(path, content).expect("write synthetic fixture file");
        }

        fn ensure_manifestless_frob_fsim_excluded(repo: &Path) {
            if !repo.join("crates/frob-fsim/contract.toml").is_file()
                || repo.join("crates/frob-fsim/Cargo.toml").is_file()
            {
                return;
            }
            let ws_manifest = repo.join("Cargo.toml");
            let Ok(toml) = fs::read_to_string(&ws_manifest) else {
                return;
            };
            if !toml.contains("\"crates/*\"") || toml.contains("\"crates/frob-fsim\"") {
                return;
            }
            let updated = if let Some(idx) = toml.find("exclude = [") {
                let insert_at = idx + "exclude = [".len();
                let after = &toml[insert_at..];
                let sep = if after.trim_start().starts_with(']') {
                    ""
                } else {
                    ", "
                };
                format!("{}\"crates/frob-fsim\"{sep}{after}", &toml[..insert_at])
            } else if let Some(idx) = toml.find("[workspace]\n") {
                let insert_at = idx + "[workspace]\n".len();
                format!(
                    "{}exclude = [\"crates/frob-fsim\"]\n{}",
                    &toml[..insert_at],
                    &toml[insert_at..]
                )
            } else {
                return;
            };
            write_file(&ws_manifest, &updated);
        }

        fn rules_of(findings: &[Finding]) -> Vec<&'static str> {
            findings.iter().map(|f| f.rule).collect()
        }

        struct BedrockEnv {
            base: PathBuf,
            repo: PathBuf,
            reg: PathBuf,
        }

        impl BedrockEnv {
            fn new(label: &str) -> Self {
                let base = make_scratch_dir(label);
                let repo = base.join("repo");
                let reg = base.join("local-reg");
                fs::create_dir_all(&repo).expect("create repo dir");
                fs::create_dir_all(&reg).expect("create local-reg dir");
                Self { base, repo, reg }
            }

            fn write_workspace(&self, members: &[&str]) {
                let m: Vec<String> = members.iter().map(|s| format!("\"{s}\"")).collect();
                let toml = format!(
                    "# synthetic workspace for N33a-12\n[workspace]\nresolver = \"3\"\nmembers = [{}]\n",
                    m.join(", ")
                );
                write_file(&self.repo.join("Cargo.toml"), &toml);
                for row in INVERSIONS {
                    if let xtask::inversions::InversionAuthority::Adr(adr_path) = row.authority {
                        write_file(&self.repo.join(adr_path), "# synthetic ADR stub\n");
                    }
                }
            }

            fn write_crate(
                &self,
                rel_dir: &str,
                name: &str,
                layer: u8,
                rank: u8,
                extra_toml: &str,
                lib_rs: &str,
            ) {
                let dir = self.repo.join(rel_dir);
                let manifest = format!(
                    "# synthetic crate for N33a-12\n[package]\nname = \"{name}\"\nversion = \"0.0.1\"\nedition = \"2024\"\n\n[package.metadata.frob]\nlayer = {layer}\nrank = {rank}\n\n{extra_toml}\n"
                );
                write_file(&dir.join("Cargo.toml"), &manifest);
                write_file(
                    &dir.join("src/lib.rs"),
                    if lib_rs.is_empty() {
                        "// synthetic crate\n"
                    } else {
                        lib_rs
                    },
                );
            }

            fn write_sibling_crate(&self, name: &str, extra_toml: &str) {
                let dir = self.base.join("frankensim/crates").join(name);
                let manifest = format!(
                    "# synthetic FrankenSim crate for N33a-12\n[package]\nname = \"{name}\"\nversion = \"0.1.0\"\nedition = \"2021\"\n\n{extra_toml}\n"
                );
                write_file(&dir.join("Cargo.toml"), &manifest);
                write_file(&dir.join("src/lib.rs"), "// synthetic sibling crate\n");
            }

            fn write_stack_lock(&self) {
                let lock_toml = format!(
                    "# synthetic franken-stack.lock for N33a-12\n\
                     toolchain = \"nightly-2026-08-31\"\n\n\
                     [[foundation]]\n\
                     id = \"FD-FSIM\"\n\
                     name = \"frankensim\"\n\
                     posture = \"consume-path\"\n\
                     path = \"../frankensim\"\n\
                     git_rev = \"{SAMPLE_GIT_REV}\"\n\
                     toolchain = \"nightly-2026-07-06\"\n\
                     features = [\"referee\", \"geometry\", \"ledger\"]\n\
                     confined_to = [\"frob-fsim\", \"bedrock-direct\"]\n\
                     admission_gate = \"INT-FSIM-01\"\n\
                     receipt = \"{SAMPLE_RECEIPT}\"\n\
                     fallback = \"synthetic fallback\"\n"
                );
                write_file(&self.repo.join("franken-stack.lock"), &lock_toml);
            }

            fn write_fsim_contract(&self, content: &str) {
                write_file(&self.repo.join("crates/frob-fsim/contract.toml"), content);
                ensure_manifestless_frob_fsim_excluded(&self.repo);
            }

            fn copy_real_fsim_contract(&self) {
                let real = fs::read_to_string(repo_root().join("crates/frob-fsim/contract.toml"))
                    .expect("read real crates/frob-fsim/contract.toml");
                let bd_start = real
                    .find("[bedrock_direct]")
                    .expect("real crates/frob-fsim/contract.toml must contain [bedrock_direct]");
                self.write_fsim_contract(&real[bd_start..]);
            }

            fn generate_lockfile(&self) {
                self.generate_lockfile_of(&self.repo);
            }

            fn generate_lockfile_of(&self, workspace: &Path) {
                ensure_manifestless_frob_fsim_excluded(&self.repo);
                let reg_str = normalize_rel_path(&self.reg);
                let cfg = format!(
                    "[source.crates-io]\nreplace-with = \"local-reg\"\n\n\
                     [source.local-reg]\ndirectory = \"{reg_str}\"\n"
                );
                write_file(&self.base.join(".cargo/config.toml"), &cfg);
                let out = Command::new("cargo")
                    .current_dir(&self.repo)
                    .args(["generate-lockfile", "--offline", "--manifest-path"])
                    .arg(workspace.join("Cargo.toml"))
                    .output()
                    .expect("invoke cargo generate-lockfile --offline");
                assert!(
                    out.status.success(),
                    "cargo generate-lockfile --offline failed:\n{}",
                    String::from_utf8_lossy(&out.stderr)
                );
            }
        }

        fn full_contract_md(name: &str) -> String {
            let mut s = format!("# Contract: {name}\n\n");
            for sec in check_contracts::REQUIRED_CONTRACT_SECTIONS {
                s.push_str(&format!("## {sec}\n\nSynthetic body for {sec}.\n\n"));
            }
            s
        }

        #[test]
        fn bedrock_list_is_ten() {
            let contract_path = repo_root().join("crates/frob-fsim/contract.toml");
            let cfg = load_bedrock_direct(&contract_path)
                .expect("real crates/frob-fsim/contract.toml must parse [bedrock_direct]");
            let names: Vec<&str> = cfg.crates.iter().map(String::as_str).collect();
            assert_eq!(names.as_slice(), EXPECTED_TEN.as_slice());
            assert_eq!(cfg.crates.len(), 10);
            for crate_name in EXPECTED_TEN {
                let rule = cfg
                    .rules
                    .get(crate_name)
                    .unwrap_or_else(|| panic!("missing [bedrock_direct.rules.{crate_name}]"));
                assert!(
                    rule.features_allowed.is_empty(),
                    "default M0 features_allowed for `{crate_name}` must be empty"
                );
                if crate_name == "fs-qty" {
                    assert_eq!(
                        cfg.import_allowed_in("fs-qty"),
                        Some(vec!["frob-core", "frob-fsim"])
                    );
                } else {
                    assert_eq!(cfg.import_allowed_in(crate_name), None);
                }
            }

            // Negative control: an 11th crate without an ADR fails BOTH the bedrock loader
            // and `check-contracts` schema validation.
            let real_text = fs::read_to_string(&contract_path).expect("read contract.toml");
            let eleventh_no_adr = real_text.replace("\"fs-ad\"]", "\"fs-ad\", \"fs-extra\"]");
            assert_ne!(
                eleventh_no_adr, real_text,
                "expected fs-ad entry at end of crates array"
            );
            let err = parse_bedrock_direct_bytes(
                eleventh_no_adr.as_bytes(),
                "crates/frob-fsim/contract.toml",
            )
            .expect_err("11th bedrock crate without an ADR must fail");
            assert!(
                err.contains("ADR"),
                "11th-crate failure must mention ADR requirement, got: {err}"
            );

            // Verify check-contracts enforces the same ADR gate on a synthetic frob-fsim crate.
            let env = BedrockEnv::new("list-is-ten-adr-gate");
            env.write_workspace(&["crates/*"]);
            write_file(
                &env.repo.join("registries/gates.toml"),
                "schema = \"frob.gates/1\"\n",
            );
            write_file(
                &env.repo.join("registries/refusals.toml"),
                "schema = \"frob.refusals/1\"\n\n[[refusal]]\ncode = \"FROB-REF-790\"\nname = \"foundation-group-absent\"\nexit_class = 5\nretry = \"after-change\"\n",
            );
            env.write_crate("crates/frob-fsim", "frob-fsim", 0, 2, "", "");
            write_file(
                &env.repo.join("crates/frob-fsim/tests/conformance.rs"),
                "#[test] fn ok() {}\n",
            );
            write_file(
                &env.repo.join("crates/frob-fsim/CONTRACT.md"),
                &full_contract_md("frob-fsim"),
            );
            let minimal_no_adr = "\
[crate]
name = \"frob-fsim\"
layer = 0
rank = 2
plane = \"compute\"
determinism = \"D0\"
evidence = \"Tested\"
gates = []
refusals = [\"FROB-REF-790\"]

[budgets]
wall_ms = 50
memory_mib = 64

[safe_mode]
on_budget = \"reference-path\"
on_calibration = \"reference-path\"

[bedrock_direct]
crates = [\"fs-ga\", \"fs-math\", \"fs-qty\", \"fs-rand\", \"fs-blake3\", \"fs-ivl\", \"fs-simd\", \"fs-exec\", \"fs-evidence\", \"fs-ad\", \"fs-extra\"]
";
            env.write_fsim_contract(minimal_no_adr);
            let out_bad = check_contracts(&env.repo, &[WorkspaceRoot::core(&env.repo)])
                .expect("check-contracts runs");
            assert!(
                out_bad
                    .findings
                    .iter()
                    .any(|f| f.rule == RULE_CONTRACT_SCHEMA && f.message.contains("ADR")),
                "check-contracts must reject 11th bedrock crate without ADR: {:?}",
                out_bad.findings
            );

            // Positive control: citing an ADR (top-level or per-crate) accepts the 11th crate.
            let eleventh_top_adr = format!("{minimal_no_adr}adr = \"ADR-SUITE-99\"\n");
            parse_bedrock_direct_bytes(
                eleventh_top_adr.as_bytes(),
                "crates/frob-fsim/contract.toml",
            )
            .expect("11th crate with top-level ADR must pass loader");
            env.write_fsim_contract(&eleventh_top_adr);
            let out_ok = check_contracts(&env.repo, &[WorkspaceRoot::core(&env.repo)])
                .expect("check-contracts runs");
            assert!(
                out_ok
                    .findings
                    .iter()
                    .all(|f| f.rule != RULE_CONTRACT_SCHEMA),
                "11th crate with top-level ADR must pass schema check: {:?}",
                out_ok.findings
            );

            let eleventh_rule_adr = format!(
                "{minimal_no_adr}\n[bedrock_direct.rules.fs-extra]\nfeatures_allowed = []\nimport_rule = \"any\"\nadr = \"ADR-SUITE-99\"\n"
            );
            parse_bedrock_direct_bytes(
                eleventh_rule_adr.as_bytes(),
                "crates/frob-fsim/contract.toml",
            )
            .expect("11th crate with per-crate ADR must pass loader");
        }

        #[test]
        fn bedrock_list_has_one_copy() {
            // 1. Removing `fs-simd` from the scratch copy's `[bedrock_direct]` causes
            //    `frob-lie -> fs-simd` to fail as `fsim.volatile-edge`, proving `check-deps`
            //    reads the list dynamically from `crates/frob-fsim/contract.toml`.
            let env = BedrockEnv::new("one-copy-nine-crates");
            env.write_workspace(&["crates/*"]);
            env.write_sibling_crate("fs-simd", "");
            env.write_crate(
                "crates/frob-lie",
                "frob-lie",
                1,
                1,
                "[dependencies]\nfs-simd = { path = \"../../../frankensim/crates/fs-simd\", default-features = false }\n",
                "",
            );
            env.write_stack_lock();

            let real = fs::read_to_string(repo_root().join("crates/frob-fsim/contract.toml"))
                .expect("read real contract.toml");
            let nine_crates = real.replace("\"fs-simd\", ", "").replace(
                "[bedrock_direct.rules.fs-simd]\nfeatures_allowed = []\nimport_rule = \"any\"\n\n",
                "",
            );
            assert_ne!(nine_crates, real, "must strip fs-simd from scratch copy");
            env.write_fsim_contract(&nine_crates);
            env.generate_lockfile();

            let outcome =
                check_deps(&env.repo, &[WorkspaceRoot::core(&env.repo)]).expect("check_deps runs");
            assert_eq!(rules_of(&outcome.findings), vec![RULE_FSIM_VOLATILE_EDGE]);
            assert_eq!(outcome.findings[0].subject, "frob-lie -> fs-simd");

            // 2. A tree whose `crates/frob-fsim/contract.toml` lacks `[bedrock_direct]`
            //    is a usage error of `check-deps` (exit 3) naming the file, never read as empty.
            let missing = BedrockEnv::new("one-copy-missing-table");
            missing.write_workspace(&["crates/*"]);
            missing.write_crate("crates/frob-lie", "frob-lie", 1, 1, "", "");
            missing.write_stack_lock();
            let stripped = real
                .split("[bedrock_direct]")
                .next()
                .expect("real contract.toml contains [bedrock_direct]");
            missing.write_fsim_contract(stripped);
            missing.generate_lockfile();

            let args = vec![
                "check-deps".to_owned(),
                "--root".to_owned(),
                missing.repo.to_string_lossy().into_owned(),
            ];
            let (mut out, mut err) = (Vec::new(), Vec::new());
            let code = cli::run(CHECK_DEPS_CMD, &args, &mut out, &mut err);
            assert_eq!(
                code,
                ExitCode::from(EXIT_USAGE),
                "missing [bedrock_direct] must exit 3 (EXIT_USAGE); stdout={} stderr={}",
                String::from_utf8_lossy(&out),
                String::from_utf8_lossy(&err)
            );
            let combined = format!(
                "{}\n{}",
                String::from_utf8_lossy(&out),
                String::from_utf8_lossy(&err)
            );
            assert!(
                combined.contains("crates/frob-fsim/contract.toml")
                    || combined.contains("frob-fsim/contract.toml"),
                "exit-3 error must name crates/frob-fsim/contract.toml, got:\n{combined}"
            );
        }

        /// `check-stack` looks at the manifests as well, and takes the list from the same table.
        #[test]
        fn check_stack_reads_the_same_bedrock_list() {
            let env = BedrockEnv::new("one-copy-check-stack");
            env.write_workspace(&["crates/*"]);
            env.write_sibling_crate("fs-simd", "");
            env.write_crate(
                "crates/frob-lie",
                "frob-lie",
                1,
                1,
                "[dependencies]\nfs-simd = { path = \"../../../frankensim/crates/fs-simd\", default-features = false }\n",
                "",
            );
            write_file(
                &env.repo.join("registries/lifts.toml"),
                "schema = \"frob.lifts/1\"\n",
            );
            // The scan looks only at foundations that code was lifted from.
            write_file(
                &env.repo.join("franken-stack.lock"),
                &format!(
                    "toolchain = \"nightly-2026-08-31\"\n\n\
                     [[foundation]]\n\
                     id = \"FD-FSIM\"\n\
                     name = \"frankensim\"\n\
                     path = \"../frankensim\"\n\
                     git_rev = \"{SAMPLE_GIT_REV}\"\n\
                     admission_gate = \"INT-FSIM-01\"\n\
                     fallback = \"synthetic fallback\"\n\n\
                     [[foundation.uses]]\n\
                     posture = \"lift\"\n\n\
                     [[foundation.uses]]\n\
                     posture = \"consume-path\"\n\
                     confined_to = [\"frob-fsim\", \"bedrock-direct\"]\n"
                ),
            );
            env.copy_real_fsim_contract();
            let ten = lifts::validate(&env.repo).expect("the ten crates");
            assert!(ten.is_empty(), "{ten:?}");

            let real = fs::read_to_string(repo_root().join("crates/frob-fsim/contract.toml"))
                .expect("read real contract.toml");
            let nine = real.replace("\"fs-simd\", ", "").replace(
                "[bedrock_direct.rules.fs-simd]\nfeatures_allowed = []\nimport_rule = \"any\"\n\n",
                "",
            );
            assert_ne!(nine, real, "must strip fs-simd from scratch copy");
            env.write_fsim_contract(&nine);
            let without = lifts::validate(&env.repo).expect("nine crates");
            assert_eq!(without.len(), 1, "{without:?}");
            assert_eq!(without[0].rule, "lifts.forbidden-edge");
            assert_eq!(without[0].file, "crates/frob-lie/Cargo.toml");
            assert!(without[0].message.contains("fs-simd"), "{without:?}");
        }

        #[test]
        fn fs_qty_import_rule() {
            // 1. Direct `use fs_qty::Length;` in a crate outside `frob-core` and `frob-fsim`
            //    must produce a `L-2.fs-qty-direct` finding pointing at the offending source line.
            let bad = BedrockEnv::new("fs-qty-import-bad");
            bad.write_workspace(&["crates/*"]);
            bad.write_crate(
                "crates/frob-lie",
                "frob-lie",
                1,
                1,
                "",
                "use fs_qty::Length;\npub fn bad() -> usize { core::mem::size_of::<Length>() }\n",
            );
            bad.write_stack_lock();
            bad.copy_real_fsim_contract();
            bad.generate_lockfile();

            let out_bad =
                check_deps(&bad.repo, &[WorkspaceRoot::core(&bad.repo)]).expect("check_deps runs");
            assert_eq!(rules_of(&out_bad.findings), vec![RULE_L2_FS_QTY_DIRECT]);
            assert_eq!(out_bad.findings[0].subject, "frob-lie -> fs-qty");
            assert_eq!(out_bad.findings[0].path, "crates/frob-lie/src/lib.rs");
            assert_eq!(out_bad.findings[0].line, Some(1));

            // 2. Positive control: `use fs_qty::Length;` in `frob-core` and `frob-fsim`, plus
            //    comment/string mentions in `frob-lie`, produce zero findings.
            let ok = BedrockEnv::new("fs-qty-import-ok");
            ok.write_workspace(&["crates/*"]);
            ok.write_sibling_crate("fs-qty", "");
            ok.write_crate(
                "crates/frob-core",
                "frob-core",
                0,
                1,
                "[dependencies]\nfs-qty = { path = \"../../../frankensim/crates/fs-qty\", default-features = false }\n",
                "use fs_qty::Length;\n",
            );
            ok.write_crate(
                "crates/frob-fsim",
                "frob-fsim",
                0,
                2,
                "[dependencies]\nfs-qty = { path = \"../../../frankensim/crates/fs-qty\", default-features = false }\n",
                "use fs_qty::Length;\n",
            );
            ok.write_crate(
                "crates/frob-lie",
                "frob-lie",
                1,
                1,
                "",
                "// use fs_qty::Length;\npub const NOTE: &str = \"use fs_qty::Length;\";\n",
            );
            ok.write_stack_lock();
            ok.copy_real_fsim_contract();
            ok.generate_lockfile();

            let out_ok =
                check_deps(&ok.repo, &[WorkspaceRoot::core(&ok.repo)]).expect("check_deps runs");
            assert!(
                out_ok.findings.is_empty(),
                "allowed fs-qty imports and comments must pass cleanly, got {:?}",
                out_ok.findings
            );
        }

        #[test]
        fn bedrock_edge_rules() {
            // 1. `frob-lie -> fs-ga` (default-features = false) -> allowed.
            let allow_ga = BedrockEnv::new("edge-allow-ga");
            allow_ga.write_workspace(&["crates/*"]);
            allow_ga.write_sibling_crate("fs-ga", "");
            allow_ga.write_crate(
                "crates/frob-lie",
                "frob-lie",
                1,
                1,
                "[dependencies]\nfs-ga = { path = \"../../../frankensim/crates/fs-ga\", default-features = false }\n",
                "",
            );
            allow_ga.write_stack_lock();
            allow_ga.copy_real_fsim_contract();
            allow_ga.generate_lockfile();
            let out_ga = check_deps(&allow_ga.repo, &[WorkspaceRoot::core(&allow_ga.repo)])
                .expect("check_deps");
            assert!(
                out_ga.findings.is_empty(),
                "frob-lie -> fs-ga must be allowed, got {:?}",
                out_ga.findings
            );

            // 2. `frob-lie -> fs-mbd` -> refused as volatile edge.
            let deny_mbd = BedrockEnv::new("edge-deny-mbd");
            deny_mbd.write_workspace(&["crates/*"]);
            deny_mbd.write_sibling_crate("fs-mbd", "");
            deny_mbd.write_crate(
                "crates/frob-lie",
                "frob-lie",
                1,
                1,
                "[dependencies]\nfs-mbd = { path = \"../../../frankensim/crates/fs-mbd\", default-features = false }\n",
                "",
            );
            deny_mbd.write_stack_lock();
            deny_mbd.copy_real_fsim_contract();
            deny_mbd.generate_lockfile();
            let out_mbd = check_deps(&deny_mbd.repo, &[WorkspaceRoot::core(&deny_mbd.repo)])
                .expect("check_deps");
            assert_eq!(rules_of(&out_mbd.findings), vec![RULE_FSIM_VOLATILE_EDGE]);
            assert_eq!(out_mbd.findings[0].subject, "frob-lie -> fs-mbd");

            // 3. `frob-lie -> fs-qty` -> refused by import rule; `frob-core -> fs-qty` and
            //    `frob-fsim -> fs-qty` -> allowed.
            let qty_env = BedrockEnv::new("edge-qty");
            qty_env.write_workspace(&["crates/*"]);
            qty_env.write_sibling_crate("fs-qty", "");
            qty_env.write_crate(
                "crates/frob-core",
                "frob-core",
                0,
                1,
                "[dependencies]\nfs-qty = { path = \"../../../frankensim/crates/fs-qty\", default-features = false }\n",
                "",
            );
            qty_env.write_crate(
                "crates/frob-fsim",
                "frob-fsim",
                0,
                2,
                "[dependencies]\nfs-qty = { path = \"../../../frankensim/crates/fs-qty\", default-features = false }\n",
                "",
            );
            qty_env.write_crate(
                "crates/frob-lie",
                "frob-lie",
                1,
                1,
                "[dependencies]\nfs-qty = { path = \"../../../frankensim/crates/fs-qty\", default-features = false }\n",
                "",
            );
            qty_env.write_stack_lock();
            qty_env.copy_real_fsim_contract();
            qty_env.generate_lockfile();
            let out_qty = check_deps(&qty_env.repo, &[WorkspaceRoot::core(&qty_env.repo)])
                .expect("check_deps");
            assert_eq!(rules_of(&out_qty.findings), vec![RULE_L2_FS_QTY_DIRECT]);
            assert_eq!(out_qty.findings[0].subject, "frob-lie -> fs-qty");
        }

        #[test]
        fn bedrock_feature_rules() {
            // 1. `fs-ad` with `torch-bridge` (FrankenTorch feature) enabled in a core manifest -> refused.
            let ad_torch = BedrockEnv::new("feat-ad-torch-bridge");
            ad_torch.write_workspace(&["crates/*"]);
            ad_torch.write_sibling_crate("fs-ad", "[features]\ntorch-bridge = []\n");
            ad_torch.write_crate(
                "crates/frob-lie",
                "frob-lie",
                1,
                1,
                "[dependencies]\nfs-ad = { path = \"../../../frankensim/crates/fs-ad\", default-features = false, features = [\"torch-bridge\"] }\n",
                "",
            );
            ad_torch.write_stack_lock();
            ad_torch.copy_real_fsim_contract();
            ad_torch.generate_lockfile();
            let out_torch = check_deps(&ad_torch.repo, &[WorkspaceRoot::core(&ad_torch.repo)])
                .expect("check_deps");
            assert_eq!(
                rules_of(&out_torch.findings),
                vec![RULE_FSIM_BEDROCK_FEATURE]
            );
            assert!(
                out_torch.findings[0].message.contains("torch-bridge"),
                "finding must name torch-bridge: {:?}",
                out_torch.findings[0]
            );

            // 2. Bedrock crate with default features ON -> refused.
            let def_on = BedrockEnv::new("feat-default-on");
            def_on.write_workspace(&["crates/*"]);
            def_on.write_sibling_crate("fs-ga", "");
            def_on.write_crate(
                "crates/frob-lie",
                "frob-lie",
                1,
                1,
                "[dependencies]\nfs-ga = { path = \"../../../frankensim/crates/fs-ga\" }\n",
                "",
            );
            def_on.write_stack_lock();
            def_on.copy_real_fsim_contract();
            def_on.generate_lockfile();
            let out_def =
                check_deps(&def_on.repo, &[WorkspaceRoot::core(&def_on.repo)]).expect("check_deps");
            assert_eq!(rules_of(&out_def.findings), vec![RULE_FSIM_BEDROCK_FEATURE]);

            // 3. Bedrock crate with a non-default feature absent from `features_allowed` -> refused.
            let unlisted = BedrockEnv::new("feat-unlisted");
            unlisted.write_workspace(&["crates/*"]);
            unlisted.write_sibling_crate("fs-simd", "[features]\nwide-lanes = []\n");
            unlisted.write_crate(
                "crates/frob-lie",
                "frob-lie",
                1,
                1,
                "[dependencies]\nfs-simd = { path = \"../../../frankensim/crates/fs-simd\", default-features = false, features = [\"wide-lanes\"] }\n",
                "",
            );
            unlisted.write_stack_lock();
            unlisted.copy_real_fsim_contract();
            unlisted.generate_lockfile();
            let out_unlisted = check_deps(&unlisted.repo, &[WorkspaceRoot::core(&unlisted.repo)])
                .expect("check_deps");
            assert_eq!(
                rules_of(&out_unlisted.findings),
                vec![RULE_FSIM_BEDROCK_FEATURE]
            );
            assert!(
                out_unlisted.findings[0].message.contains("wide-lanes"),
                "finding must name unlisted feature: {:?}",
                out_unlisted.findings[0]
            );

            // 4. Same feature explicitly listed in `[bedrock_direct.rules.fs-simd].features_allowed` -> allowed.
            let real = fs::read_to_string(repo_root().join("crates/frob-fsim/contract.toml"))
                .expect("read real contract.toml");
            let listed = real.replace(
                "[bedrock_direct.rules.fs-simd]\nfeatures_allowed = []",
                "[bedrock_direct.rules.fs-simd]\nfeatures_allowed = [\"wide-lanes\"]",
            );
            assert_ne!(listed, real, "must update fs-simd features_allowed");
            unlisted.write_fsim_contract(&listed);
            let out_listed = check_deps(&unlisted.repo, &[WorkspaceRoot::core(&unlisted.repo)])
                .expect("check_deps");
            assert!(
                out_listed.findings.is_empty(),
                "listed feature in features_allowed must pass, got {:?}",
                out_listed.findings
            );
        }

        /// The rule is about the bedrock crate, so it holds for the apps and the annexes as for the core.
        #[test]
        fn bedrock_feature_rules_hold_in_apps_and_annexes() {
            let check = |label: &str, app: bool, line: &str, features: &str| {
                let env = BedrockEnv::new(label);
                env.write_workspace(&["crates/*"]);
                env.write_sibling_crate("fs-ad", "[features]\ndefault = []\ntorch-bridge = []\n");
                env.write_crate("crates/frob-lie", "frob-lie", 1, 1, "", "");
                env.write_stack_lock();
                env.copy_real_fsim_contract();
                env.generate_lockfile();
                let body = format!(
                    "[dependencies]\nfs-ad = {{ path = \"../../../frankensim/crates/fs-ad\"{line} }}\n\n{features}"
                );
                let (name, root) = if app {
                    let apps = env.repo.join("apps");
                    write_file(
                        &apps.join("Cargo.toml"),
                        "[workspace]\nresolver = \"3\"\nmembers = [\"frob\"]\n",
                    );
                    env.write_crate("apps/frob", "frob", 0, 0, &body, "");
                    let root = WorkspaceRoot::link("apps", "apps", apps, vec!["frob".to_owned()]);
                    ("frob", root)
                } else {
                    let (name, dir) = ("frob-gymnasium", "bindings/frob-gymnasium");
                    env.write_crate(dir, name, 0, 0, &format!("[workspace]\n\n{body}"), "");
                    (
                        name,
                        WorkspaceRoot::annex("bindings", dir, env.repo.join(dir)),
                    )
                };
                env.generate_lockfile_of(&root.root_dir);
                let found = check_deps(&env.repo, &[WorkspaceRoot::core(&env.repo), root])
                    .expect("check_deps")
                    .findings;
                (name, found)
            };
            const OFF: &str = ", default-features = false";
            const NAMED: &str = ", default-features = false, features = [\"torch-bridge\"]";
            const FORWARDED: &str = "[features]\ntorch = [\"fs-ad/torch-bridge\"]\n";
            for (place, app) in [("app", true), ("annex", false)] {
                let (_, none) = check(&format!("feat-{place}-off"), app, OFF, "");
                assert!(none.is_empty(), "{place}: {none:?}");
                for (label, line, features, observed) in [
                    ("named", NAMED, "", "torch-bridge"),
                    ("forwarded", OFF, FORWARDED, "torch-bridge"),
                    ("defaults", "", "", "default-features"),
                ] {
                    let (name, found) =
                        check(&format!("feat-{place}-{label}"), app, line, features);
                    assert_eq!(
                        rules_of(&found),
                        vec![RULE_FSIM_BEDROCK_FEATURE],
                        "{place} {label}: {found:?}"
                    );
                    assert_eq!(
                        found[0].subject,
                        format!("{name} -> fs-ad [{observed}]"),
                        "{place} {label}"
                    );
                }
            }
        }

        /// A core crate can also turn on a bedrock feature in its own `[features]` table. The
        /// dependency line then looks harmless.
        #[test]
        fn bedrock_features_forwarded_by_the_crate_are_refused() {
            const PLAIN: &str = "fs-simd = { path = \"../../../frankensim/crates/fs-simd\", default-features = false }";
            const OPTIONAL: &str = "fs-simd = { path = \"../../../frankensim/crates/fs-simd\", default-features = false, optional = true }";
            const RENAMED: &str = "lanes = { package = \"fs-simd\", path = \"../../../frankensim/crates/fs-simd\", default-features = false, optional = true }";
            let check = |label: &str, line: &str, items: &str, allow_wide_lanes: bool| {
                let env = BedrockEnv::new(label);
                env.write_workspace(&["crates/*"]);
                env.write_sibling_crate("fs-simd", "[features]\ndefault = []\nwide-lanes = []\n");
                env.write_crate(
                    "crates/frob-lie",
                    "frob-lie",
                    1,
                    1,
                    &format!("[dependencies]\n{line}\n\n[features]\nfast = [{items}]\n"),
                    "",
                );
                env.write_stack_lock();
                if allow_wide_lanes {
                    let real =
                        fs::read_to_string(repo_root().join("crates/frob-fsim/contract.toml"))
                            .expect("read real contract.toml");
                    let listed = real.replace(
                        "[bedrock_direct.rules.fs-simd]\nfeatures_allowed = []",
                        "[bedrock_direct.rules.fs-simd]\nfeatures_allowed = [\"wide-lanes\"]",
                    );
                    assert_ne!(listed, real, "must update fs-simd features_allowed");
                    env.write_fsim_contract(&listed);
                } else {
                    env.copy_real_fsim_contract();
                }
                env.generate_lockfile();
                check_deps(&env.repo, &[WorkspaceRoot::core(&env.repo)])
                    .expect("check_deps")
                    .findings
            };
            for (label, line, items, feature) in [
                ("fwd-plain", PLAIN, "\"fs-simd/wide-lanes\"", "wide-lanes"),
                (
                    "fwd-weak",
                    OPTIONAL,
                    "\"fs-simd?/wide-lanes\"",
                    "wide-lanes",
                ),
                ("fwd-renamed", RENAMED, "\"lanes/wide-lanes\"", "wide-lanes"),
                (
                    "fwd-renamed-weak",
                    RENAMED,
                    "\"dep:lanes\", \"lanes?/wide-lanes\"",
                    "wide-lanes",
                ),
                ("fwd-default", PLAIN, "\"fs-simd/default\"", "default"),
            ] {
                let findings = check(label, line, items, false);
                assert_eq!(
                    rules_of(&findings),
                    vec![RULE_FSIM_BEDROCK_FEATURE],
                    "{label}: {findings:?}"
                );
                assert_eq!(
                    findings[0].subject,
                    format!("frob-lie -> fs-simd [{feature}]"),
                    "{label}"
                );
            }
            // Switching the dependency itself on is no feature, and a listed feature may be forwarded.
            let only_dep = check("fwd-dep-only", OPTIONAL, "\"dep:fs-simd\"", false);
            assert!(only_dep.is_empty(), "{only_dep:?}");
            let listed = check("fwd-listed", PLAIN, "\"fs-simd/wide-lanes\"", true);
            assert!(listed.is_empty(), "{listed:?}");
        }
    }
}
