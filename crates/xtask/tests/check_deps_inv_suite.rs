//! INV-SUITE-01 (only the airlock names volatile FrankenSim crates) and INV-SUITE-02 (one
//! `asupersync` package per binary) as `check-deps` enforces them (bead N33c-29).
//!
//! The single cases of the rules that N34-03 defines are in `deps_suite.rs`. Here are the
//! scope of INV-SUITE-01, both invariants over generated graphs against a direct statement of
//! the rule, and the control on the check itself. Plants A to F on the real tree run in
//! `scripts/e2e/suite_deps_rules.sh`.
//!
//! Scratch workspaces live under `${BIG_SCRATCH:-${TMPDIR:-/tmp}}` and are never deleted.

mod check_deps_inv_suite {
    use std::collections::{BTreeMap, BTreeSet};
    use std::env;
    use std::fs;
    use std::path::{Path, PathBuf};
    use std::process::Command;
    use std::sync::atomic::{AtomicU64, Ordering};
    use std::time::{SystemTime, UNIX_EPOCH};

    use xtask::check_deps::{
        RULE_ASUP_DUPLICATE, RULE_FSIM_DEFAULT_SET, RULE_FSIM_VOLATILE_EDGE, RULE_L2_FS_QTY_DIRECT,
        check_deps, discover_workspace_roots, volatile_edge_finding,
    };
    use xtask::check_deps_airlock::{
        AsupInstance, BedrockDirectConfig, RULE_FSIM_GROUP_NOT_ALLOWED, evaluate_airlock_groups,
        evaluate_binary_asupersync_with, load_bedrock_direct, parse_cargo_tree_depth_asupersync,
    };
    use xtask::check_deps_standalone::{
        DEPENDENCY_FREE_EDGES, RULE_FSIM_STANDALONE_EDGE, StandaloneWorkspaces,
    };
    use xtask::cli::CheckOutcome;
    use xtask::crate_map::{CRATE_MAP, Finding};
    use xtask::metadata::{
        DeclaredDep, DepKind, PackageMeta, ResolveDep, ResolveNode, ResolvedPackage,
        ResolvedWorkspace, WorkspaceRoot, load_declared_metadata, load_resolved_metadata,
        normalize_rel_path,
    };
    use xtask::report::{CheckReport, FactValue};
    use xtask::stack::lock::{self, StackLock};

    static COUNTER: AtomicU64 = AtomicU64::new(0);

    /// Volatile FrankenSim crates used by the synthetic cases; none is on the bedrock list.
    const VOLATILE: [&str; 8] = [
        "fs-mbd",
        "fs-contact",
        "fs-runtime",
        "fs-la",
        "fs-solid",
        "fs-lbm",
        "fs-ledger",
        "fs-geom",
    ];

    fn repo_root() -> PathBuf {
        PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .ancestors()
            .nth(2)
            .expect("crates/xtask sits two levels below the repository root")
            .to_path_buf()
    }

    fn real_lock() -> StackLock {
        lock::load(&repo_root().join("franken-stack.lock")).expect("load franken-stack.lock")
    }

    fn real_bedrock() -> BedrockDirectConfig {
        load_bedrock_direct(&repo_root().join("crates/frob-fsim/contract.toml"))
            .expect("load [bedrock_direct]")
    }

    fn write_file(path: &Path, content: &str) {
        fs::create_dir_all(path.parent().expect("parent")).expect("create parent dirs");
        fs::write(path, content).expect("write synthetic file");
    }

    fn rules_of(findings: &[Finding]) -> Vec<&'static str> {
        findings.iter().map(|f| f.rule).collect()
    }

    /// A synthetic repository next to its synthetic siblings, resolved offline.
    struct Env {
        base: PathBuf,
        repo: PathBuf,
    }

    impl Env {
        fn new(label: &str, exclude: &[&str]) -> Self {
            let scratch = env::var_os("BIG_SCRATCH")
                .or_else(|| env::var_os("TMPDIR"))
                .map_or_else(|| PathBuf::from("/tmp"), PathBuf::from);
            let secs = SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .map_or(0, |d| d.as_secs());
            let n = COUNTER.fetch_add(1, Ordering::Relaxed);
            let base = scratch
                .join("frob-inv-suite")
                .join(format!("{label}-{secs}-{}-{n}", std::process::id()));
            let this = Self {
                repo: base.join("repo"),
                base,
            };
            let mut excluded = vec!["\"crates/frob-fsim\"".to_owned()];
            excluded.extend(exclude.iter().map(|e| format!("\"{e}\"")));
            this.write(
                "Cargo.toml",
                &format!(
                    "# synthetic workspace\n[workspace]\nresolver = \"3\"\nmembers = [\"crates/*\"]\nexclude = [{}]\n",
                    excluded.join(", ")
                ),
            );
            for file in [
                "franken-stack.lock",
                "registries/siblings.toml",
                "crates/frob-fsim/contract.toml",
            ] {
                let text = fs::read_to_string(repo_root().join(file)).expect("read real file");
                this.write(file, &text);
            }
            write_file(
                &this.base.join(".cargo/config.toml"),
                &format!(
                    "[source.crates-io]\nreplace-with = \"local-reg\"\n\n[source.local-reg]\ndirectory = \"{}\"\n",
                    normalize_rel_path(&this.base.join("local-reg"))
                ),
            );
            fs::create_dir_all(this.base.join("local-reg")).expect("create local registry");
            this
        }

        fn write(&self, rel: &str, content: &str) {
            write_file(&self.repo.join(rel), content);
        }

        fn krate(&self, rel_dir: &str, name: &str, layer: &str, rank: u8, rest: &str) {
            let layer = if layer.is_empty() {
                String::new()
            } else {
                format!("[package.metadata.frob]\nlayer = {layer}\nrank = {rank}\n\n")
            };
            self.write(
                &format!("{rel_dir}/Cargo.toml"),
                &format!(
                    "# synthetic crate\n[package]\nname = \"{name}\"\nversion = \"0.0.1\"\nedition = \"2024\"\n\n{layer}{rest}\n"
                ),
            );
            self.write(&format!("{rel_dir}/src/lib.rs"), "");
        }

        fn sibling(&self, rel_dir: &str, name: &str, version: &str, rest: &str) {
            let dir = self.base.join(rel_dir);
            write_file(
                &dir.join("Cargo.toml"),
                &format!(
                    "# synthetic sibling\n[package]\nname = \"{name}\"\nversion = \"{version}\"\nedition = \"2021\"\n\n[workspace]\n\n{rest}\n"
                ),
            );
            write_file(&dir.join("src/lib.rs"), "");
        }

        fn lock(&self, rel_dir: &str) {
            let out = Command::new("cargo")
                .current_dir(self.repo.join(rel_dir))
                .args(["generate-lockfile", "--offline"])
                .output()
                .expect("run cargo generate-lockfile");
            assert!(
                out.status.success(),
                "cargo generate-lockfile in `{rel_dir}`: {}",
                String::from_utf8_lossy(&out.stderr)
            );
        }

        fn check(&self) -> CheckOutcome {
            check_deps(&self.repo, &discover_workspace_roots(&self.repo)).expect("check_deps")
        }
    }

    fn skipped(outcome: &CheckOutcome) -> BTreeMap<String, String> {
        match outcome.facts.get("workspaces_skipped") {
            Some(FactValue::Object(map)) => map
                .iter()
                .map(|(dir, reason)| match reason {
                    FactValue::Str(reason) => (dir.clone(), reason.clone()),
                    other => panic!("reason of {dir} is not a string: {other:?}"),
                })
                .collect(),
            other => panic!("facts.workspaces_skipped is missing: {other:?}"),
        }
    }

    // ---- scope of INV-SUITE-01 -------------------------------------------------------------

    #[test]
    fn inv_suite_01_planted_volatile_edge() {
        let env = Env::new("volatile-edge", &[]);
        env.sibling("frankensim/crates/fs-mbd", "fs-mbd", "0.1.0", "");
        env.krate(
            "crates/frob-analyze",
            "frob-analyze",
            "5",
            2,
            "[dependencies]\nfs-mbd = { path = \"../../../frankensim/crates/fs-mbd\" }",
        );
        env.lock("");
        let out = env.check();
        assert_eq!(rules_of(&out.findings), [RULE_FSIM_VOLATILE_EDGE]);
        assert_eq!(out.findings[0].subject, "frob-analyze -> fs-mbd");
        assert_eq!(out.findings[0].path, "crates/frob-analyze/Cargo.toml");
        assert!(out.findings[0].message.contains("INV-SUITE-01"));
    }

    #[test]
    fn inv_suite_01_bedrock_allowed() {
        let env = Env::new("bedrock", &[]);
        env.sibling("frankensim/crates/fs-ga", "fs-ga", "0.1.0", "");
        env.krate(
            "crates/frob-lie",
            "frob-lie",
            "1",
            1,
            "[dependencies]\nfs-ga = { path = \"../../../frankensim/crates/fs-ga\", default-features = false }",
        );
        env.lock("");
        let out = env.check();
        assert!(out.findings.is_empty(), "{:?}", out.findings);
    }

    #[test]
    fn inv_suite_01_fs_qty_special_case() {
        let qty =
            "fs-qty = { path = \"../../../frankensim/crates/fs-qty\", default-features = false }";
        for (label, core_deps, lie_deps, expected) in [
            (
                "direct",
                String::new(),
                qty.to_owned(),
                vec![RULE_L2_FS_QTY_DIRECT],
            ),
            (
                "through-core",
                qty.to_owned(),
                "frob-core = { path = \"../frob-core\" }".to_owned(),
                vec![],
            ),
        ] {
            let env = Env::new(&format!("fs-qty-{label}"), &[]);
            env.sibling("frankensim/crates/fs-qty", "fs-qty", "0.1.0", "");
            env.krate(
                "crates/frob-core",
                "frob-core",
                "0",
                1,
                &format!("[dependencies]\n{core_deps}"),
            );
            env.krate(
                "crates/frob-lie",
                "frob-lie",
                "1",
                1,
                &format!("[dependencies]\n{lie_deps}"),
            );
            env.lock("");
            let out = env.check();
            assert_eq!(
                rules_of(&out.findings),
                expected,
                "{label}: {:?}",
                out.findings
            );
        }
    }

    const PROBE: &str =
        "[workspace]\n\n[dependencies]\nfs-la = { path = \"../../../../frankensim/crates/fs-la\" }";

    #[test]
    fn inv_suite_01_probe_workspaces_skipped() {
        let env = Env::new("probe-skipped", &[]);
        env.sibling("frankensim/crates/fs-la", "fs-la", "0.1.0", "");
        env.krate("crates/frob-core", "frob-core", "0", 1, "");
        env.krate("tests/admission/fs_la", "frob-probe-fs-la", "", 0, PROBE);
        env.krate(
            "tools/pilots/some_pilot",
            "some_pilot",
            "",
            0,
            "[workspace]",
        );
        env.krate(
            "tools/oracle/some_worker",
            "some_worker",
            "",
            0,
            "[workspace]",
        );
        env.krate(
            "crates/frob-core/tests/fixtures/ws",
            "ws",
            "",
            0,
            "[workspace]",
        );
        env.lock("");
        let out = env.check();
        assert!(out.findings.is_empty(), "{:?}", out.findings);
        let expected = [
            ("crates/frob-core/tests/fixtures/ws", "test input"),
            ("tests/admission/fs_la", "standalone"),
            ("tools/oracle/some_worker", "standalone"),
            ("tools/pilots/some_pilot", "standalone"),
        ];
        assert_eq!(
            skipped(&out),
            expected
                .iter()
                .map(|(d, r)| ((*d).to_owned(), (*r).to_owned()))
                .collect()
        );
        // The text report names each one too, not only the JSON.
        let text = CheckReport::new("check-deps", ".", out.findings, out.facts, 0).format_human();
        for (dir, reason) in expected {
            assert!(
                text.contains(&format!("skipped workspace {dir}: {reason}\n")),
                "{text}"
            );
        }
    }

    #[test]
    fn inv_suite_01_standalone_edge_fails() {
        // Cargo accepts the edge when the probe is excluded from the workspace and refuses the
        // whole workspace when it is not. Both must end in the same finding.
        for (label, exclude) in [("excluded", vec!["tests/admission"]), ("inside", vec![])] {
            let env = Env::new(&format!("standalone-{label}"), &exclude);
            env.sibling("frankensim/crates/fs-la", "fs-la", "0.1.0", "");
            env.krate("tests/admission/fs_la", "frob-probe-fs-la", "", 0, PROBE);
            env.krate("crates/frob-verbs", "frob-verbs", "6", 4, "");
            env.lock("");
            assert!(
                env.check().findings.is_empty(),
                "{label}: clean before the plant"
            );
            env.krate(
                "crates/frob-verbs",
                "frob-verbs",
                "6",
                4,
                "[dependencies]\nfrob-probe-fs-la = { path = \"../../tests/admission/fs_la\" }",
            );
            if label == "excluded" {
                env.lock("");
            }
            let out = env.check();
            assert_eq!(
                rules_of(&out.findings),
                [RULE_FSIM_STANDALONE_EDGE],
                "{label}: {:?}",
                out.findings
            );
            let finding = &out.findings[0];
            assert_eq!(finding.subject, "frob-verbs -> frob-probe-fs-la");
            assert_eq!(finding.path, "crates/frob-verbs/Cargo.toml");
            assert!(finding.message.contains("tests/admission/fs_la"));
            assert!(finding.message.contains("INV-SUITE-01"));
        }
    }

    #[test]
    fn inv_suite_01_dependency_free_edge() {
        // The one listed edge holds only while the target has no dependencies of its own.
        let (from, target) = DEPENDENCY_FREE_EDGES[0];
        let name = target.rsplit('/').next().expect("directory name");
        for (label, rest, expected) in [
            ("free", "[workspace]", vec![]),
            (
                "with-dependency",
                "[workspace]\n\n[dependencies]\nfs-la = { path = \"../../../../frankensim/crates/fs-la\" }",
                vec![RULE_FSIM_STANDALONE_EDGE],
            ),
        ] {
            let env = Env::new(&format!("listed-{label}"), &["tools/pilots"]);
            env.sibling("frankensim/crates/fs-la", "fs-la", "0.1.0", "");
            env.krate(target, name, "", 0, rest);
            env.krate(
                &format!("crates/{from}"),
                from,
                "7",
                4,
                &format!("[dev-dependencies]\n{name} = {{ path = \"../../{target}\" }}"),
            );
            env.lock("");
            let out = env.check();
            assert_eq!(
                rules_of(&out.findings),
                expected,
                "{label}: {:?}",
                out.findings
            );
        }
    }

    #[test]
    fn inv_suite_01_worker_retarget_package() {
        // `worker/` re-targets `frob-fsim`: it may name what the airlock names, but only while
        // it is manifest-only (or the one-line main that N33c-12 allows).
        for (label, main, expected) in [
            ("manifest-only", None, vec![]),
            (
                "one-line",
                Some("// worker entry point\nfn main() { frob_fsim::worker::main() }\n"),
                vec![],
            ),
            (
                "own-code",
                Some("fn main() {\n    fs_mbd::step();\n}\n"),
                vec![RULE_FSIM_GROUP_NOT_ALLOWED, RULE_FSIM_VOLATILE_EDGE],
            ),
        ] {
            let env = Env::new(&format!("worker-{label}"), &["worker"]);
            // Here the airlock is a crate of the workspace, as in the repository.
            env.write(
                "Cargo.toml",
                "# synthetic workspace\n[workspace]\nresolver = \"3\"\nmembers = [\"crates/*\"]\nexclude = [\"worker\"]\n",
            );
            let groups = "[features]\ndefault = [\"mode-inproc\", \"referee\", \"geometry\", \"ledger\"]\nmode-inproc = []\nreferee = []\ngeometry = []\nledger = []";
            env.krate("crates/frob-fsim", "frob-fsim", "0", 2, groups);
            env.sibling("frankensim/crates/fs-mbd", "fs-mbd", "0.1.0", "");
            env.krate("crates/frob-core", "frob-core", "0", 1, "");
            // Every binary has a row in the stack lock's table of JSON features. This one links no JSON library.
            let lock = fs::read_to_string(env.repo.join("franken-stack.lock")).expect("lock");
            let row = "frob-fsim-worker = [\"alloc\", \"indexmap\", \"preserve_order\", \"std\"]\n";
            assert_eq!(lock.matches(row).count(), 1);
            env.write(
                "franken-stack.lock",
                &lock.replace(row, "frob-fsim-worker = []\n"),
            );
            env.write("worker-main/main.rs", "fn main() {}\n");
            let path = if main.is_some() {
                "src/main.rs"
            } else {
                "../worker-main/main.rs"
            };
            env.write(
                "worker/Cargo.toml",
                &format!(
                    "# synthetic worker\n[workspace]\n\n[package]\nname = \"frob-fsim-worker\"\nversion = \"0.0.1\"\nedition = \"2024\"\n\n[[bin]]\nname = \"frob-fsim-worker\"\npath = \"{path}\"\n\n[dependencies]\nfs-mbd = {{ path = \"../../frankensim/crates/fs-mbd\", default-features = false }}\nfrob-fsim = {{ path = \"../crates/frob-fsim\", default-features = false, features = [\"referee\"] }}\n"
                ),
            );
            if let Some(main) = main {
                env.write("worker/src/main.rs", main);
            }
            env.lock("");
            env.lock("worker");
            let out = env.check();
            assert_eq!(
                rules_of(&out.findings),
                expected,
                "{label}: {:?}",
                out.findings
            );
        }
    }

    // ---- the airlock rules of N34-03 on the real records -------------------------------------

    #[test]
    fn real_default_groups_are_three() {
        let root = repo_root();
        let core = WorkspaceRoot::core(&root);
        let resolved = load_resolved_metadata(&root, &core).expect("resolve the real tree");
        let mut airlock = load_declared_metadata(&root, &core)
            .expect("read the real tree")
            .members
            .into_iter()
            .find(|p| p.name == "frob-fsim")
            .expect("frob-fsim");
        let default = airlock.features["default"].clone();
        let groups: BTreeSet<&str> = default
            .iter()
            .map(String::as_str)
            .filter(|f| *f != "mode-inproc")
            .collect();
        assert_eq!(groups, BTreeSet::from(["geometry", "ledger", "referee"]));

        let default_set = |pkg: &PackageMeta| {
            let mut findings = Vec::new();
            evaluate_airlock_groups(&root, std::slice::from_ref(pkg), &resolved, &mut findings)
                .expect("evaluate the real feature records");
            findings.retain(|f| f.rule == RULE_FSIM_DEFAULT_SET);
            findings
        };
        assert_eq!(default_set(&airlock), []);
        airlock
            .features
            .get_mut("default")
            .expect("default")
            .push("stats".to_owned());
        let findings = default_set(&airlock);
        assert_eq!(findings.len(), 1, "{findings:?}");
        assert!(findings[0].message.contains("stats"), "{findings:?}");
    }

    #[test]
    fn real_tree_skips_only_workspaces_that_ship_nothing() {
        let root = repo_root();
        let standalone = StandaloneWorkspaces::scan(&root, &[WorkspaceRoot::core(&root)]);
        for dir in [
            "tests/admission/toolchain/set1_fs_qty",
            "tests/admission/toolchain/set2_bedrock",
            "tools/oracle/marrow_fsga_capture",
            "tools/pilots/docking_exact",
            "tools/pilots/foundry_packet",
        ] {
            assert_eq!(standalone.skipped().get(dir), Some(&"standalone"), "{dir}");
            assert!(standalone.is_standalone(dir), "{dir}");
        }
        for row in CRATE_MAP {
            let dir = format!("crates/{}", row.name);
            assert!(!standalone.is_standalone(&dir), "{dir} is covered");
        }
        // Every listed exception still exists and still has no dependency.
        for (from, target) in DEPENDENCY_FREE_EDGES {
            assert!(
                root.join(target).join("Cargo.toml").is_file(),
                "{from} -> {target}"
            );
        }
        let members = load_declared_metadata(&root, &WorkspaceRoot::core(&root))
            .expect("read the real tree")
            .members;
        assert_eq!(standalone.edges(&members), []);
    }

    // ---- both invariants over generated graphs ------------------------------------------------

    const GRAPHS: u64 = 1_000;

    /// SplitMix64, seeded per case so that a failing case number is enough to repeat it.
    struct Draw(u64);

    impl Draw {
        fn case(case: u64) -> Self {
            Self(case.wrapping_mul(0xA076_1D64_78BD_642F) ^ 0x4E33_3363_2D32_3921)
        }
        fn next(&mut self) -> u64 {
            self.0 = self.0.wrapping_add(0x9E37_79B9_7F4A_7C15);
            let mut z = self.0;
            z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
            z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
            z ^ (z >> 31)
        }
        fn below(&mut self, n: usize) -> usize {
            usize::try_from(self.next() % u64::try_from(n).expect("small")).expect("small")
        }
        fn percent(&mut self, p: usize) -> bool {
            self.below(100) < p
        }
        fn pick<'a, T: ?Sized>(&mut self, items: &[&'a T]) -> &'a T {
            items[self.below(items.len())]
        }
        fn kind(&mut self) -> DepKind {
            [DepKind::Normal, DepKind::Dev, DepKind::Build][self.below(3)]
        }
    }

    fn dep(name: &str, kind: DepKind) -> DeclaredDep {
        DeclaredDep {
            name: name.to_owned(),
            rename: None,
            kind,
            req: "*".to_owned(),
            source: None,
            path: None,
            rel_path: None,
            sibling_rel_path: None,
            uses_default_features: false,
            features: Vec::new(),
            optional: false,
            target: None,
        }
    }

    fn package(name: &str, rel_dir: &str, dependencies: Vec<DeclaredDep>) -> PackageMeta {
        PackageMeta {
            id: format!("path+file:///synthetic/{rel_dir}#{name}@0.0.1"),
            name: name.to_owned(),
            manifest_path: PathBuf::from(format!("/synthetic/{rel_dir}/Cargo.toml")),
            rel_dir: rel_dir.to_owned(),
            rel_manifest: format!("{rel_dir}/Cargo.toml"),
            frob_metadata: None,
            dependencies,
            features: BTreeMap::new(),
            bin_targets: Vec::new(),
        }
    }

    /// INV-SUITE-01 as the plan states it, on (from, to) pairs of package names.
    fn airlock_holds(edges: &[(String, String)]) -> bool {
        edges.iter().all(|(from, to)| {
            !VOLATILE.contains(&to.as_str()) || from == "frob-fsim" || from == "frob-fsim-worker"
        })
    }

    #[test]
    fn inv_suite_01_property_over_generated_graphs() {
        let lock = real_lock();
        let bedrock = real_bedrock();
        assert!(VOLATILE.iter().all(|v| !bedrock.contains(v)));
        let own: Vec<&str> = CRATE_MAP.iter().map(|r| r.name).collect();
        let bedrock_names: Vec<&str> = bedrock.crates.iter().map(String::as_str).collect();
        let core = WorkspaceRoot::core("/synthetic");
        let worker = WorkspaceRoot::retarget("worker", "worker", "/synthetic/worker");
        let (mut accepted, mut refused) = (0, 0);
        for case in 0..GRAPHS {
            let mut draw = Draw::case(case);
            // Up to twelve crates of ours in a fixed order; each may depend on earlier ones.
            let mut names: Vec<&str> = own.iter().copied().filter(|_| draw.percent(30)).collect();
            names.truncate(12);
            if draw.percent(60) && !names.contains(&"frob-fsim") {
                names.insert(0, "frob-fsim");
            }
            if draw.percent(50) {
                names.push("frob-fsim-worker");
            }
            let mut edges = Vec::new();
            let mut packages = Vec::new();
            for (i, from) in names.iter().enumerate() {
                let airlock = from.starts_with("frob-fsim");
                let mut deps = Vec::new();
                for _ in 0..draw.below(5) {
                    let kind = draw.kind();
                    let volatile = draw.percent(if airlock { 60 } else { 4 });
                    let mut d = if volatile || draw.percent(40) {
                        let name = if volatile {
                            draw.pick(&VOLATILE)
                        } else {
                            draw.pick(&bedrock_names)
                        };
                        let mut d = dep(name, kind);
                        if draw.percent(80) {
                            d.sibling_rel_path = Some(format!("../frankensim/crates/{name}"));
                        } else {
                            d.source = Some(
                                "git+https://github.com/Dicklesworthstone/frankensim?rev=0".into(),
                            );
                        }
                        d
                    } else if i > 0 && draw.percent(80) {
                        let name = names[draw.below(i)];
                        let mut d = dep(name, kind);
                        d.rel_path = Some(format!("crates/{name}"));
                        d
                    } else {
                        let mut d = dep("asupersync", kind);
                        d.sibling_rel_path = Some("../asupersync".to_owned());
                        d
                    };
                    d.optional = draw.percent(20);
                    if draw.percent(10) {
                        d.rename = Some("renamed".to_owned());
                    }
                    edges.push(((*from).to_owned(), d.name.clone()));
                    deps.push(d);
                }
                packages.push(if *from == "frob-fsim-worker" {
                    (&worker, package(from, "worker", deps))
                } else {
                    (&core, package(from, &format!("crates/{from}"), deps))
                });
            }
            let findings: Vec<Finding> = packages
                .iter()
                .flat_map(|(ws, pkg)| {
                    pkg.dependencies
                        .iter()
                        .filter_map(|d| volatile_edge_finding(ws, pkg, d, &lock, &bedrock))
                })
                .collect();
            assert_eq!(
                findings.is_empty(),
                airlock_holds(&edges),
                "case {case}: {edges:?} gave {findings:?}"
            );
            // Not only the verdict: the findings are exactly the forbidden edges.
            let forbidden: Vec<String> = edges
                .iter()
                .filter(|e| !airlock_holds(std::slice::from_ref(e)))
                .map(|(from, to)| format!("{from} -> {to}"))
                .collect();
            let reported: Vec<String> = findings.into_iter().map(|f| f.subject).collect();
            assert_eq!(reported, forbidden, "case {case}");
            if forbidden.is_empty() {
                accepted += 1;
            } else {
                refused += 1;
            }
        }
        assert!(
            accepted >= 200 && refused >= 200,
            "the generator is one-sided: {accepted} accepted, {refused} refused"
        );
    }

    fn resolved_package(
        id: &str,
        name: &str,
        version: &str,
        source: Option<&str>,
    ) -> ResolvedPackage {
        ResolvedPackage {
            id: id.to_owned(),
            name: name.to_owned(),
            version: version.to_owned(),
            source: source.map(str::to_owned),
            links: None,
            manifest_path: PathBuf::from(format!("/synthetic/{id}/Cargo.toml")),
            rel_dir: None,
            sibling_rel_path: source.is_none().then(|| format!("../{id}")),
            dependencies: Vec::new(),
            features: BTreeMap::new(),
            bin_targets: Vec::new(),
        }
    }

    #[test]
    fn inv_suite_02_names_each_source_as_cargo_prints_it() {
        let tree = "0app v0.1.0 (/w/app)\n1asupersync v0.7.0 (/w/asupersync)\n1dummy v0.1.0 (/w/dummy)\n\
                    2asupersync v0.7.0 (registry `planted`)\n1asupersync v0.7.0\n";
        let sources: Vec<_> = parse_cargo_tree_depth_asupersync(tree)
            .into_iter()
            .map(|found| found.source)
            .collect();
        assert_eq!(
            sources,
            ["path:/w/asupersync", "registry", "registry `planted`"]
        );
    }

    #[test]
    fn inv_suite_02_property_over_generated_closures() {
        const SOURCES: [(&str, Option<&str>); 4] = [
            ("0.7.0", None),
            (
                "0.7.0",
                Some("registry+https://github.com/rust-lang/crates.io-index"),
            ),
            ("0.6.2", None),
            (
                "0.5.0",
                Some("registry+https://github.com/rust-lang/crates.io-index"),
            ),
        ];
        let ws = WorkspaceRoot::core("/synthetic");
        // Cases seen per (auditor, number of linked packages).
        let mut seen: BTreeMap<(bool, usize), usize> = BTreeMap::new();
        for case in 0..GRAPHS {
            let mut draw = Draw::case(case ^ 0xA5A5);
            let auditor = draw.percent(30);
            let (package, binary) = if auditor {
                ("frob-cert", "frob-verify")
            } else {
                ("frob-cli", "frob")
            };
            // Node 0 is the binary's package; edges go from lower to higher numbers.
            let plain = 1 + draw.below(9);
            let runtimes = draw.below(4);
            let total = plain + runtimes;
            let mut edges: Vec<(usize, usize, DepKind)> = Vec::new();
            for to in 1..total {
                for _ in 0..=draw.below(2) {
                    // Kinds repeat so that a runtime is often linked and sometimes dev-only.
                    let kind = [
                        DepKind::Normal,
                        DepKind::Normal,
                        DepKind::Build,
                        DepKind::Dev,
                    ][draw.below(4)];
                    edges.push((draw.below(to.min(plain)), to, kind));
                }
            }
            let id = |i: usize| format!("pkg{i}");
            let mut packages = BTreeMap::new();
            let mut nodes = BTreeMap::new();
            for i in 0..total {
                let pkg = if i == 0 {
                    let mut p = resolved_package(&id(0), package, "0.0.1", None);
                    p.rel_dir = Some(format!("crates/{package}"));
                    p.bin_targets = vec![binary.to_owned()];
                    p
                } else if i < plain {
                    resolved_package(&id(i), &format!("lib{i}"), "0.1.0", None)
                } else {
                    let (version, source) = SOURCES[i - plain];
                    resolved_package(&id(i), "asupersync", version, source)
                };
                let deps: Vec<ResolveDep> = edges
                    .iter()
                    .filter(|(from, _, _)| *from == i)
                    .map(|(_, to, kind)| ResolveDep {
                        pkg: id(*to),
                        name: packages_name(*to, plain),
                        dep_kinds: vec![*kind],
                    })
                    .collect();
                nodes.insert(
                    id(i),
                    ResolveNode {
                        id: id(i),
                        dependencies: deps.iter().map(|d| d.pkg.clone()).collect(),
                        deps,
                        features: Vec::new(),
                    },
                );
                packages.insert(id(i), pkg);
            }
            let resolved = ResolvedWorkspace {
                workspace_root: PathBuf::from("/synthetic"),
                workspace_members: BTreeSet::from([id(0)]),
                packages,
                nodes,
            };

            // The rule restated: packages of that name reached without a dev edge.
            let mut linked = BTreeSet::from([0]);
            loop {
                let before = linked.len();
                for (from, to, kind) in &edges {
                    if linked.contains(from) && *kind != DepKind::Dev {
                        linked.insert(*to);
                    }
                }
                if linked.len() == before {
                    break;
                }
            }
            let count = linked.iter().filter(|i| **i >= plain).count();
            *seen.entry((auditor, count)).or_default() += 1;

            let instances: Vec<AsupInstance> = linked
                .iter()
                .filter(|i| **i >= plain)
                .map(|i| AsupInstance {
                    version: SOURCES[*i - plain].0.to_owned(),
                    source: SOURCES[*i - plain].1.unwrap_or("path").to_owned(),
                    path: vec![package.to_owned(), "asupersync".to_owned()],
                })
                .collect();
            let mut findings = Vec::new();
            let facts = evaluate_binary_asupersync_with(
                &ws,
                &[],
                &resolved,
                None,
                &mut |name, _| {
                    assert_eq!(name, package);
                    Ok(instances.clone())
                },
                &mut findings,
            );
            let allowed = usize::from(!auditor);
            let expected = if count > allowed {
                vec![RULE_ASUP_DUPLICATE]
            } else {
                vec![]
            };
            assert_eq!(
                rules_of(&findings),
                expected,
                "case {case}: {count} linked, auditor {auditor}: {edges:?} {findings:?}"
            );
            assert_eq!(facts.len(), 1);
            assert_eq!(
                facts[0].asupersync_version == "none",
                count == 0,
                "case {case}"
            );
            if let Some(finding) = findings.first() {
                assert!(finding.message.contains("INV-SUITE-02"));
                for instance in &instances {
                    assert!(
                        finding
                            .message
                            .contains(&format!("asupersync {}", instance.version)),
                        "case {case}: {}",
                        finding.message
                    );
                }
            }
        }
        for auditor in [false, true] {
            for count in 0..=3 {
                let cases = seen.get(&(auditor, count)).copied().unwrap_or(0);
                assert!(
                    cases >= 10,
                    "only {cases} cases with {count} packages, auditor {auditor}"
                );
            }
        }
    }

    fn packages_name(i: usize, plain: usize) -> String {
        if i < plain {
            format!("lib{i}")
        } else {
            "asupersync".to_owned()
        }
    }

    // ---- control on the check itself -----------------------------------------------------------

    #[test]
    fn inv_suite_02_core_only_variant_misses_the_apps_workspace() {
        // The shipped binaries are linked in `apps/`. A check that looks at the core alone
        // misses a second runtime there; the real one looks at every workspace.
        let env = Env::new("apps-duplicate", &["apps"]);
        env.sibling("asupersync", "asupersync", "0.7.0", "");
        env.sibling("asup-old", "asupersync", "0.6.2", "");
        env.sibling(
            "dummy-old",
            "dummy-old",
            "0.1.0",
            "[dependencies]\nasupersync = { path = \"../asup-old\" }",
        );
        env.krate("crates/frob-core", "frob-core", "0", 1, "");
        env.write(
            "apps/Cargo.toml",
            "# synthetic\n[workspace]\nresolver = \"3\"\nmembers = [\"frob\"]\n",
        );
        env.krate(
            "apps/frob",
            "frob",
            "",
            0,
            "[[bin]]\nname = \"frob\"\npath = \"src/main.rs\"\n\n[dependencies]\nfrob-core = { path = \"../../crates/frob-core\" }\nasupersync = { path = \"../../../asupersync\", default-features = false }\ndummy-old = { path = \"../../../dummy-old\" }",
        );
        env.write("apps/frob/src/main.rs", "fn main() {}\n");
        env.lock("");
        env.lock("apps");

        let core_only = check_deps(&env.repo, &[WorkspaceRoot::core(&env.repo)]).expect("core");
        assert!(
            !rules_of(&core_only.findings).contains(&RULE_ASUP_DUPLICATE),
            "{:?}",
            core_only.findings
        );
        let real = env.check();
        let duplicate: Vec<&Finding> = real
            .findings
            .iter()
            .filter(|f| f.rule == RULE_ASUP_DUPLICATE)
            .collect();
        assert_eq!(duplicate.len(), 1, "{:?}", real.findings);
        for part in [
            "INV-SUITE-02",
            "asupersync 0.6.2",
            "asupersync 0.7.0",
            "frob -> dummy-old -> asupersync",
        ] {
            assert!(
                duplicate[0].message.contains(part),
                "`{part}` is missing in {}",
                duplicate[0].message
            );
        }
    }
}
