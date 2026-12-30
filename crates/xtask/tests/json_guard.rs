//! Integration and unit tests for `xtask check-deps` JSON-library guard (`N34-04`, GATE-WS-05).
//!
//! Synthetic scratch workspaces live under `${BIG_SCRATCH:-${TMPDIR:-/tmp}}/frob-AzureCarp/`
//! and are never deleted (AGENTS.md Rule 6). Every workspace resolves offline against a local
//! Cargo directory registry containing stand-in `serde_json` packages with matching feature
//! names (`std`, `preserve_order`, `arbitrary_precision`, `float_roundtrip`), through real
//! `cargo metadata --locked --offline` and real `cargo tree -p <pkg> -e features -i serde_json`.

use std::collections::BTreeMap;
use std::env;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

use xtask::check_deps::{
    JSON_GUARD_RULES, OWNED_RULES, RULE_JSON_DIRECT_OUTSIDE_BOUNDARY, RULE_JSON_EXACT_PIN_CONFLICT,
    RULE_JSON_FEATURE_DRIFT, RULE_JSON_MULTIPLE_VERSIONS, RULE_JSON_UNLISTED_BINARY,
    RULE_JSON_VERSION_DRIFT, RULE_L9_CERT_HAS_DEPS, check_deps,
};
use xtask::crate_map::Finding;
use xtask::metadata::{WorkspaceRoot, load_resolved_metadata, normalize_rel_path};
use xtask::report::{CheckReport, FactValue};

static COUNTER: AtomicU64 = AtomicU64::new(0);

const SAMPLE_GIT_REV: &str = "0123456789abcdef0123456789abcdef01234567";
const SAMPLE_RECEIPT: &str = "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa";

const STANDIN_SERDE_JSON_FEATURES: &str = "\
[features]
default = [\"std\"]
std = []
alloc = []
preserve_order = [\"alloc\"]
arbitrary_precision = []
float_roundtrip = []
";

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
        .join("frob-AzureCarp")
        .join(format!("xtask-json-guard-{label}-{ts}-{pid}-{n}"));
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

/// Offline synthetic workspace builder for `N34-04` tests.
struct JsonSynthEnv {
    base: PathBuf,
    repo: PathBuf,
    reg: PathBuf,
}

impl JsonSynthEnv {
    fn new(label: &str) -> Self {
        let base = make_scratch_dir(label);
        let repo = base.join("repo");
        let reg = base.join("local-reg");
        fs::create_dir_all(&repo).expect("create repo dir");
        fs::create_dir_all(&reg).expect("create local-reg dir");
        let env = Self { base, repo, reg };
        env.add_standin_serde_json("1.0.154");
        env.add_standin_serde_json("1.0.151");
        env.add_standin_serde_json("0.9.0");
        env.add_reg_crate("serde", "1.0.210", "");
        env
    }

    fn add_standin_serde_json(&self, version: &str) {
        self.add_reg_crate("serde_json", version, STANDIN_SERDE_JSON_FEATURES);
    }

    fn add_reg_crate(&self, name: &str, version: &str, extra_toml: &str) {
        let dir = self.reg.join(format!("{name}-{version}"));
        let manifest = format!(
            "# synthetic stand-in registry crate for N34-04\n\
             [package]\n\
             name = \"{name}\"\n\
             version = \"{version}\"\n\
             edition = \"2021\"\n\n\
             {extra_toml}\n"
        );
        write_file(&dir.join("Cargo.toml"), &manifest);
        write_file(&dir.join("src/lib.rs"), "// synthetic registry crate\n");
        write_file(&dir.join(".cargo-checksum.json"), "{\"files\":{}}\n");
    }

    fn write_cargo_config(&self) {
        let reg_str = normalize_rel_path(&self.reg);
        let cfg = format!(
            "# offline local directory registry for N34-04\n\
             [source.crates-io]\n\
             replace-with = \"local-reg\"\n\n\
             [source.local-reg]\n\
             directory = \"{reg_str}\"\n"
        );
        write_file(&self.base.join(".cargo/config.toml"), &cfg);
    }

    fn write_workspace(&self, members: &[&str]) {
        let m: Vec<String> = members.iter().map(|s| format!("\"{s}\"")).collect();
        let toml = format!(
            "# synthetic workspace for N34-04\n\
             [workspace]\n\
             resolver = \"3\"\n\
             members = [{}]\n",
            m.join(", ")
        );
        write_file(&self.repo.join("Cargo.toml"), &toml);
    }

    fn write_crate(
        &self,
        rel_dir: &str,
        name: &str,
        layer: u8,
        rank: u8,
        extra_toml: &str,
        bin_name: Option<&str>,
    ) {
        let dir = self.repo.join(rel_dir);
        let bin_section = match bin_name {
            Some(bn) => format!("\n[[bin]]\nname = \"{bn}\"\npath = \"src/main.rs\"\n"),
            None => String::new(),
        };
        let manifest = format!(
            "# synthetic crate for N34-04\n\
             [package]\n\
             name = \"{name}\"\n\
             version = \"0.0.1\"\n\
             edition = \"2024\"\n\n\
             [package.metadata.frob]\n\
             layer = {layer}\n\
             rank = {rank}\n\
             {bin_section}\n\
             {extra_toml}\n"
        );
        write_file(&dir.join("Cargo.toml"), &manifest);
        write_file(&dir.join("src/lib.rs"), "// synthetic lib\n");
        if bin_name.is_some() {
            write_file(&dir.join("src/main.rs"), "fn main() {}\n");
        }
    }

    fn write_frob_cert(&self, extra_deps_toml: &str) {
        let dir = self.repo.join("crates/frob-cert");
        let manifest = format!(
            "# synthetic frob-cert for N34-04\n\
             [package]\n\
             name = \"frob-cert\"\n\
             version = \"0.0.1\"\n\
             edition = \"2024\"\n\n\
             [package.metadata.frob]\n\
             layer = 0\n\
             rank = 1\n\n\
             [[bin]]\n\
             name = \"frob-verify\"\n\
             path = \"src/main.rs\"\n\n\
             {extra_deps_toml}\n"
        );
        write_file(&dir.join("Cargo.toml"), &manifest);
        write_file(
            &dir.join("rust-toolchain.toml"),
            "[toolchain]\nchannel = \"1.99.0\"\n",
        );
        write_file(&dir.join("src/lib.rs"), "#![forbid(unsafe_code)]\n");
        write_file(
            &dir.join("src/main.rs"),
            "#![forbid(unsafe_code)]\nfn main() {}\n",
        );
    }

    fn write_sibling(&self, sib_dir: &str, name: &str, version: &str, extra_toml: &str) {
        let dir = self.base.join(sib_dir);
        let manifest = format!(
            "# synthetic sibling crate for N34-04\n\
             [package]\n\
             name = \"{name}\"\n\
             version = \"{version}\"\n\
             edition = \"2021\"\n\n\
             {extra_toml}\n"
        );
        write_file(&dir.join("Cargo.toml"), &manifest);
        write_file(&dir.join("src/lib.rs"), "// synthetic sibling\n");
    }

    fn foundation_row(suffix: &str, name: &str, path: &str, confined_to: &str) -> String {
        let code = suffix.strip_prefix("FD").unwrap_or(suffix);
        format!(
            "[[foundation]]\n\
             id = \"FD-{code}\"\n\
             name = \"{name}\"\n\
             posture = \"consume-path\"\n\
             path = \"{path}\"\n\
             git_rev = \"{SAMPLE_GIT_REV}\"\n\
             toolchain = \"nightly-2026-08-31\"\n\
             confined_to = {confined_to}\n\
             admission_gate = \"INT-{code}-01\"\n\
             receipt = \"{SAMPLE_RECEIPT}\"\n\
             fallback = \"synthetic fallback\"\n\n"
        )
    }

    fn write_stack_lock(
        &self,
        json_version: &str,
        allowed_in: &[&str],
        features_lines: &str,
        extra_foundations: &str,
    ) {
        let allowed = allowed_in
            .iter()
            .map(|c| format!("\"{c}\""))
            .collect::<Vec<_>>()
            .join(", ");
        let lock_toml = format!(
            "# synthetic franken-stack.lock for N34-04\n\
             toolchain = \"nightly-2026-08-31\"\n\n\
             [auditor]\n\
             stable = \"1.99.0\"\n\n\
             [json_library]\n\
             package = \"serde_json\"\n\
             version = \"{json_version}\"\n\
             allowed_in = [{allowed}]\n\n\
             [json_library.features]\n\
             {features_lines}\n\n\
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
             fallback = \"synthetic fallback\"\n\n\
             {extra_foundations}\n"
        );
        write_file(&self.repo.join("franken-stack.lock"), &lock_toml);
        let contract_dst = self.repo.join("crates/frob-fsim/contract.toml");
        if !contract_dst.is_file() {
            let real_contract =
                fs::read_to_string(repo_root().join("crates/frob-fsim/contract.toml"))
                    .expect("read real crates/frob-fsim/contract.toml");
            let bd_start = real_contract
                .find("[bedrock_direct]")
                .expect("real crates/frob-fsim/contract.toml must contain [bedrock_direct]");
            write_file(&contract_dst, &real_contract[bd_start..]);
        }
        ensure_manifestless_frob_fsim_excluded(&self.repo);
    }

    fn generate_lockfile(&self) {
        ensure_manifestless_frob_fsim_excluded(&self.repo);
        self.write_cargo_config();
        let out = Command::new("cargo")
            .current_dir(&self.repo)
            .args(["generate-lockfile", "--offline", "--manifest-path"])
            .arg(self.repo.join("Cargo.toml"))
            .output()
            .expect("invoke cargo generate-lockfile --offline");
        assert!(
            out.status.success(),
            "cargo generate-lockfile --offline failed in {}:\n{}",
            self.repo.display(),
            String::from_utf8_lossy(&out.stderr)
        );
    }

    fn run_check(&self) -> xtask::cli::CheckOutcome {
        check_deps(&self.repo, &[WorkspaceRoot::core(&self.repo)])
            .expect("check_deps must return CheckOutcome")
    }
}

fn json_library_fact(facts: &BTreeMap<String, FactValue>) -> &BTreeMap<String, FactValue> {
    match facts.get("json_library") {
        Some(FactValue::Object(obj)) => obj,
        other => panic!("missing `json_library` object in facts: {other:?}"),
    }
}

fn fact_str(v: &FactValue) -> &str {
    match v {
        FactValue::Str(s) => s.as_str(),
        other => panic!("expected FactValue::Str, got {other:?}"),
    }
}

#[test]
fn one_version_per_binary() {
    let env = JsonSynthEnv::new("one-version-per-binary");
    env.write_workspace(&["crates/*"]);
    env.write_crate(
        "crates/frob-io",
        "frob-io",
        2,
        1,
        "[dependencies]\nserde_json = \"=1.0.154\"\n",
        None,
    );
    env.write_crate(
        "crates/frob-cli",
        "frob-cli",
        7,
        2,
        "[dependencies]\nfrob-io = { path = \"../frob-io\" }\n",
        Some("frob"),
    );
    env.write_frob_cert("");
    env.write_stack_lock(
        "1.0.154",
        &[
            "frob-io",
            "frob-verbs",
            "frob-chronicle",
            "frob-design",
            "frob-spec",
            "frob-mcp",
        ],
        "frob = [\"std\"]\nfrob-verify = []\n",
        "",
    );
    env.generate_lockfile();

    let out = env.run_check();
    assert!(
        out.findings.is_empty(),
        "clean workspace with one 1.0.154 serde_json in frob and zero in frob-verify must pass, got {:?}",
        out.findings
    );

    let jl = json_library_fact(&out.facts);
    let Some(FactValue::Array(lines)) = jl.get("report_lines") else {
        panic!("missing report_lines in json_library facts: {jl:?}");
    };
    assert_eq!(lines.len(), 2);
    let l0 = fact_str(&lines[0]);
    let l1 = fact_str(&lines[1]);
    assert!(
        l0.contains("frob")
            && l0.contains("version=1.0.154")
            && l0.contains("count=1")
            && l0.contains("features=[std]"),
        "unexpected frob report line: {l0}"
    );
    assert!(
        l1.contains("frob-verify")
            && l1.contains("version=none")
            && l1.contains("count=0")
            && l1.contains("features=[]"),
        "unexpected frob-verify report line: {l1}"
    );
}

#[test]
fn two_versions_is_finding() {
    let env = JsonSynthEnv::new("two-versions-is-finding");
    env.write_workspace(&["crates/*"]);
    env.write_sibling(
        "sib-legacy",
        "sib-legacy",
        "0.1.0",
        "[dependencies]\nserde_json = \"=0.9.0\"\n",
    );
    env.write_crate(
        "crates/frob-io",
        "frob-io",
        2,
        1,
        "[dependencies]\nserde_json = \"=1.0.154\"\nsib-legacy = { path = \"../../../sib-legacy\" }\n",
        None,
    );
    env.write_crate(
        "crates/frob-cli",
        "frob-cli",
        7,
        2,
        "[dependencies]\nfrob-io = { path = \"../frob-io\" }\n",
        Some("frob"),
    );
    let extra_fd =
        JsonSynthEnv::foundation_row("FDSIBL", "sib-legacy", "../sib-legacy", "[\"frob-io\"]");
    env.write_stack_lock("1.0.154", &["frob-io"], "frob = [\"std\"]\n", &extra_fd);
    env.generate_lockfile();

    let out = env.run_check();
    let multi = out
        .findings
        .iter()
        .find(|f| f.rule == RULE_JSON_MULTIPLE_VERSIONS)
        .unwrap_or_else(|| {
            panic!(
                "expected `{RULE_JSON_MULTIPLE_VERSIONS}` when closure holds 0.9.0 and 1.0.154, got {:?}",
                out.findings
            )
        });
    assert!(
        multi.message.contains("0.9.0") && multi.message.contains("1.0.154"),
        "finding must name both versions: {}",
        multi.message
    );
    assert!(
        multi.message.contains("sib-legacy") && multi.message.contains("frob-io"),
        "finding must include one dependency path per version: {}",
        multi.message
    );
}

#[test]
fn version_must_equal_stack_lock() {
    let env = JsonSynthEnv::new("version-must-equal-stack-lock");
    env.write_workspace(&["crates/*"]);
    env.write_crate(
        "crates/frob-io",
        "frob-io",
        2,
        1,
        "[dependencies]\nserde_json = \"=1.0.151\"\n",
        None,
    );
    env.write_crate(
        "crates/frob-cli",
        "frob-cli",
        7,
        2,
        "[dependencies]\nfrob-io = { path = \"../frob-io\" }\n",
        Some("frob"),
    );
    // Lock expects 1.0.154, graph resolves 1.0.151.
    env.write_stack_lock("1.0.154", &["frob-io"], "frob = [\"std\"]\n", "");
    env.generate_lockfile();

    let out = env.run_check();
    assert_eq!(
        rules_of(&out.findings),
        vec![RULE_JSON_VERSION_DRIFT],
        "expected only `{RULE_JSON_VERSION_DRIFT}`, got {:?}",
        out.findings
    );
    assert!(
        out.findings[0].message.contains("1.0.151") && out.findings[0].message.contains("1.0.154"),
        "version-drift finding must name resolved and expected versions: {}",
        out.findings[0].message
    );
}

#[test]
fn non_boundary_crate_with_serde_json_fails() {
    let env = JsonSynthEnv::new("non-boundary-serde-json");
    env.write_workspace(&["crates/*"]);
    env.write_crate(
        "crates/frob-dyn",
        "frob-dyn",
        3,
        3,
        "[dependencies]\nserde_json = \"=1.0.154\"\n",
        None,
    );
    env.write_stack_lock(
        "1.0.154",
        &[
            "frob-io",
            "frob-verbs",
            "frob-chronicle",
            "frob-design",
            "frob-spec",
            "frob-mcp",
        ],
        "",
        "",
    );
    env.generate_lockfile();

    let out = env.run_check();
    assert!(
        out.findings
            .iter()
            .any(|f| f.rule == RULE_JSON_DIRECT_OUTSIDE_BOUNDARY
                && f.subject == "frob-dyn -> serde_json"),
        "direct serde_json in frob-dyn must fail `{RULE_JSON_DIRECT_OUTSIDE_BOUNDARY}`, got {:?}",
        out.findings
    );
}

#[test]
fn auditor_links_none() {
    // Clean auditor: count 0, zero findings.
    let clean = JsonSynthEnv::new("auditor-links-none-clean");
    clean.write_workspace(&["crates/*"]);
    clean.write_frob_cert("");
    clean.write_stack_lock("1.0.154", &["frob-io"], "frob-verify = []\n", "");
    clean.generate_lockfile();

    let out_clean = clean.run_check();
    assert!(
        out_clean.findings.is_empty(),
        "clean frob-verify must pass, got {:?}",
        out_clean.findings
    );

    // Planted `serde_json` in `frob-cert` MUST fail with BOTH `L-9.cert-has-deps`
    // AND `json.unlisted-binary` inside this one check (AC6).
    let bad = JsonSynthEnv::new("auditor-links-none-planted");
    bad.write_workspace(&["crates/*"]);
    bad.write_frob_cert("[dependencies]\nserde_json = \"=1.0.154\"\n");
    bad.write_stack_lock("1.0.154", &["frob-io"], "frob-verify = []\n", "");
    bad.generate_lockfile();

    let out_bad = bad.run_check();
    let rules = rules_of(&out_bad.findings);
    assert!(
        rules.contains(&RULE_L9_CERT_HAS_DEPS),
        "planted serde_json in frob-cert must fire `{RULE_L9_CERT_HAS_DEPS}`, got {:?}",
        out_bad.findings
    );
    assert!(
        rules.contains(&RULE_JSON_UNLISTED_BINARY),
        "planted serde_json in frob-cert must fire `{RULE_JSON_UNLISTED_BINARY}`, got {:?}",
        out_bad.findings
    );
}

#[test]
fn preserve_order_added_is_drift() {
    let env = JsonSynthEnv::new("preserve-order-added");
    env.write_workspace(&["crates/*"]);
    env.write_sibling(
        "dummy-preserve",
        "dummy-preserve",
        "0.1.0",
        "[dependencies]\nserde_json = { version = \"=1.0.154\", features = [\"preserve_order\"] }\n",
    );
    env.write_crate(
        "crates/frob-io",
        "frob-io",
        2,
        1,
        "[dependencies]\nserde_json = \"=1.0.154\"\ndummy-preserve = { path = \"../../../dummy-preserve\", default-features = false }\n",
        None,
    );
    env.write_crate(
        "crates/frob-cli",
        "frob-cli",
        7,
        2,
        "[dependencies]\nfrob-io = { path = \"../frob-io\" }\n",
        Some("frob"),
    );
    let extra_fd = JsonSynthEnv::foundation_row(
        "FDDUMMYP",
        "dummy-preserve",
        "../dummy-preserve",
        "[\"frob-io\"]",
    );
    env.write_stack_lock("1.0.154", &["frob-io"], "frob = [\"std\"]\n", &extra_fd);
    env.generate_lockfile();

    let out = env.run_check();
    assert_eq!(
        rules_of(&out.findings),
        vec![RULE_JSON_FEATURE_DRIFT],
        "expected only `{RULE_JSON_FEATURE_DRIFT}`, got {:?}",
        out.findings
    );
    let msg = &out.findings[0].message;
    assert!(
        msg.contains("preserve_order") && msg.contains("dummy-preserve"),
        "finding must name preserve_order and dummy-preserve: {msg}"
    );

    // Live-dependency proof: removing the dummy dependency restores a clean report.
    env.write_crate(
        "crates/frob-io",
        "frob-io",
        2,
        1,
        "[dependencies]\nserde_json = \"=1.0.154\"\n",
        None,
    );
    env.generate_lockfile();
    let restored = env.run_check();
    assert!(
        restored.findings.is_empty(),
        "removing dummy-preserve must restore clean check, got {:?}",
        restored.findings
    );
}

#[test]
fn arbitrary_precision_added_is_drift() {
    let env = JsonSynthEnv::new("arbitrary-precision-added");
    env.write_workspace(&["crates/*"]);
    env.write_sibling(
        "dummy-arb",
        "dummy-arb",
        "0.1.0",
        "[dependencies]\nserde_json = { version = \"=1.0.154\", features = [\"arbitrary_precision\"] }\n",
    );
    env.write_crate(
        "crates/frob-io",
        "frob-io",
        2,
        1,
        "[dependencies]\nserde_json = \"=1.0.154\"\ndummy-arb = { path = \"../../../dummy-arb\", default-features = false }\n",
        None,
    );
    env.write_crate(
        "crates/frob-cli",
        "frob-cli",
        7,
        2,
        "[dependencies]\nfrob-io = { path = \"../frob-io\" }\n",
        Some("frob"),
    );
    let extra_fd =
        JsonSynthEnv::foundation_row("FDDUMMYA", "dummy-arb", "../dummy-arb", "[\"frob-io\"]");
    env.write_stack_lock("1.0.154", &["frob-io"], "frob = [\"std\"]\n", &extra_fd);
    env.generate_lockfile();

    let out = env.run_check();
    assert_eq!(
        rules_of(&out.findings),
        vec![RULE_JSON_FEATURE_DRIFT],
        "expected only `{RULE_JSON_FEATURE_DRIFT}`, got {:?}",
        out.findings
    );
    let msg = &out.findings[0].message;
    assert!(
        msg.contains("arbitrary_precision") && msg.contains("dummy-arb"),
        "finding must name arbitrary_precision and dummy-arb: {msg}"
    );
}

#[test]
fn float_roundtrip_removed_is_drift() {
    let env = JsonSynthEnv::new("float-roundtrip-removed");
    env.write_workspace(&["crates/*"]);
    env.write_crate(
        "crates/frob-io",
        "frob-io",
        2,
        1,
        "[dependencies]\nserde_json = \"=1.0.154\"\n",
        None,
    );
    env.write_crate(
        "crates/frob-cli",
        "frob-cli",
        7,
        2,
        "[dependencies]\nfrob-io = { path = \"../frob-io\" }\n",
        Some("frob"),
    );
    // Stack lock expects `float_roundtrip`, but the crate that enabled it was dropped.
    env.write_stack_lock(
        "1.0.154",
        &["frob-io"],
        "frob = [\"float_roundtrip\", \"std\"]\n",
        "",
    );
    env.generate_lockfile();

    let out = env.run_check();
    assert_eq!(
        rules_of(&out.findings),
        vec![RULE_JSON_FEATURE_DRIFT],
        "removing a listed feature must raise `{RULE_JSON_FEATURE_DRIFT}`, got {:?}",
        out.findings
    );
    let msg = &out.findings[0].message;
    assert!(
        msg.contains("removed") && msg.contains("float_roundtrip"),
        "finding must report removed `float_roundtrip`: {msg}"
    );
}

#[test]
fn drift_names_the_enabling_package() {
    let env = JsonSynthEnv::new("drift-names-enabling-package");
    env.write_workspace(&["crates/*"]);
    env.write_sibling(
        "dummy-enabler",
        "dummy-enabler",
        "0.1.0",
        "[dependencies]\nserde_json = { version = \"=1.0.154\", features = [\"preserve_order\"] }\n",
    );
    env.write_sibling(
        "mid-wrapper",
        "mid-wrapper",
        "0.1.0",
        "[dependencies]\ndummy-enabler = { path = \"../dummy-enabler\" }\n",
    );
    env.write_crate(
        "crates/frob-io",
        "frob-io",
        2,
        1,
        "[dependencies]\nserde_json = \"=1.0.154\"\nmid-wrapper = { path = \"../../../mid-wrapper\", default-features = false }\n",
        None,
    );
    env.write_crate(
        "crates/frob-cli",
        "frob-cli",
        7,
        2,
        "[dependencies]\nfrob-io = { path = \"../frob-io\" }\n",
        Some("frob"),
    );
    let extra_fd = format!(
        "{}{}",
        JsonSynthEnv::foundation_row("FDMID", "mid-wrapper", "../mid-wrapper", "[\"frob-io\"]"),
        JsonSynthEnv::foundation_row(
            "FDENAB",
            "dummy-enabler",
            "../dummy-enabler",
            "[\"frob-io\"]"
        ),
    );
    env.write_stack_lock("1.0.154", &["frob-io"], "frob = [\"std\"]\n", &extra_fd);
    env.generate_lockfile();

    let out = env.run_check();
    assert_eq!(rules_of(&out.findings), vec![RULE_JSON_FEATURE_DRIFT]);
    let msg = &out.findings[0].message;
    assert!(
        msg.contains("frob-cli -> frob-io -> mid-wrapper -> dummy-enabler"),
        "dependency path must end at enabling crate `dummy-enabler`: {msg}"
    );
}

#[test]
fn four_way_fixture_drifts() {
    let env = JsonSynthEnv::new("four-way-fixture-drifts");
    env.write_workspace(&["crates/*"]);
    env.write_sibling(
        "dummy-preserve",
        "dummy-preserve",
        "0.1.0",
        "[dependencies]\nserde_json = { version = \"=1.0.154\", features = [\"preserve_order\"] }\n",
    );
    env.write_sibling(
        "dummy-arb",
        "dummy-arb",
        "0.1.0",
        "[dependencies]\nserde_json = { version = \"=1.0.154\", features = [\"arbitrary_precision\"] }\n",
    );
    env.write_crate(
        "crates/frob-io",
        "frob-io",
        2,
        1,
        "[dependencies]\nserde_json = \"=1.0.154\"\n",
        None,
    );
    // Four binary packages sharing `frob-io`: baseline, preserve_order, arbitrary_precision, both.
    env.write_crate(
        "crates/bin-base",
        "bin-base",
        7,
        2,
        "[dependencies]\nfrob-io = { path = \"../frob-io\" }\n",
        Some("bin-base"),
    );
    env.write_crate(
        "crates/bin-preserve",
        "bin-preserve",
        7,
        2,
        "[dependencies]\nfrob-io = { path = \"../frob-io\" }\ndummy-preserve = { path = \"../../../dummy-preserve\" }\n",
        Some("bin-preserve"),
    );
    env.write_crate(
        "crates/bin-arb",
        "bin-arb",
        7,
        2,
        "[dependencies]\nfrob-io = { path = \"../frob-io\" }\ndummy-arb = { path = \"../../../dummy-arb\" }\n",
        Some("bin-arb"),
    );
    env.write_crate(
        "crates/bin-both",
        "bin-both",
        7,
        2,
        "[dependencies]\nfrob-io = { path = \"../frob-io\" }\ndummy-preserve = { path = \"../../../dummy-preserve\" }\ndummy-arb = { path = \"../../../dummy-arb\" }\n",
        Some("bin-both"),
    );

    let extra_fd = format!(
        "{}{}",
        JsonSynthEnv::foundation_row("FDP", "dummy-preserve", "../dummy-preserve", "[\"any\"]"),
        JsonSynthEnv::foundation_row("FDA", "dummy-arb", "../dummy-arb", "[\"any\"]"),
    );
    // All four keys hold the baseline set `["std"]`.
    env.write_stack_lock(
        "1.0.154",
        &["frob-io"],
        "bin-base = [\"std\"]\nbin-preserve = [\"std\"]\nbin-arb = [\"std\"]\nbin-both = [\"std\"]\n",
        &extra_fd,
    );
    env.generate_lockfile();

    let out = env.run_check();
    let drifts: Vec<&Finding> = out
        .findings
        .iter()
        .filter(|f| f.rule == RULE_JSON_FEATURE_DRIFT)
        .collect();
    assert_eq!(
        drifts.len(),
        3,
        "exactly the 3 non-baseline binaries must drift (none for bin-base): {:?}",
        out.findings
    );
    assert!(
        drifts.iter().all(|f| !f.subject.starts_with("bin-base")),
        "bin-base must have zero drift findings"
    );

    let f_preserve = drifts
        .iter()
        .find(|f| f.subject == "bin-preserve:features")
        .expect("bin-preserve drift");
    assert!(
        f_preserve.message.contains("preserve_order")
            && f_preserve.message.contains("dummy-preserve"),
        "bin-preserve drift must name preserve_order & dummy-preserve: {}",
        f_preserve.message
    );

    let f_arb = drifts
        .iter()
        .find(|f| f.subject == "bin-arb:features")
        .expect("bin-arb drift");
    assert!(
        f_arb.message.contains("arbitrary_precision") && f_arb.message.contains("dummy-arb"),
        "bin-arb drift must name arbitrary_precision & dummy-arb: {}",
        f_arb.message
    );

    let f_both = drifts
        .iter()
        .find(|f| f.subject == "bin-both:features")
        .expect("bin-both drift");
    assert!(
        f_both.message.contains("preserve_order")
            && f_both.message.contains("arbitrary_precision")
            && f_both.message.contains("dummy-preserve")
            && f_both.message.contains("dummy-arb"),
        "bin-both drift must name both features and both dummy crates: {}",
        f_both.message
    );
}

#[test]
fn per_binary_sets_differ_legitimately() {
    let env = JsonSynthEnv::new("per-binary-sets-differ");
    env.write_workspace(&["crates/*"]);
    env.write_sibling(
        "dummy-arb",
        "dummy-arb",
        "0.1.0",
        "[dependencies]\nserde_json = { version = \"=1.0.154\", features = [\"arbitrary_precision\"] }\n",
    );
    env.write_crate(
        "crates/frob-io",
        "frob-io",
        2,
        1,
        "[dependencies]\nserde_json = \"=1.0.154\"\n",
        None,
    );
    env.write_crate(
        "crates/bin-a",
        "bin-a",
        7,
        2,
        "[dependencies]\nfrob-io = { path = \"../frob-io\" }\ndummy-arb = { path = \"../../../dummy-arb\", default-features = false }\n",
        Some("bin-a"),
    );
    env.write_crate(
        "crates/bin-b",
        "bin-b",
        7,
        2,
        "[dependencies]\nfrob-io = { path = \"../frob-io\" }\n",
        Some("bin-b"),
    );
    let extra_fd = JsonSynthEnv::foundation_row("FDA", "dummy-arb", "../dummy-arb", "[\"any\"]");
    env.write_stack_lock(
        "1.0.154",
        &["frob-io"],
        "bin-a = [\"arbitrary_precision\", \"std\"]\nbin-b = [\"std\"]\n",
        &extra_fd,
    );
    env.generate_lockfile();

    let out = env.run_check();
    assert!(
        out.findings.is_empty(),
        "legitimately different per-binary feature sets matching their own keys must pass, got {:?}",
        out.findings
    );

    // Workspace-unified fact printed beside per-binary facts contains `arbitrary_precision`
    // even though `bin-b` does not!
    let jl = json_library_fact(&out.facts);
    let ws_unified_str = format!("{:?}", jl.get("workspace_unified"));
    assert!(
        ws_unified_str.contains("arbitrary_precision"),
        "workspace_unified fact must reflect workspace-wide union: {ws_unified_str}"
    );

    // Omitting `bin-b`'s key from `[json_library.features]` MUST fail with `json.feature-drift`.
    env.write_stack_lock(
        "1.0.154",
        &["frob-io"],
        "bin-a = [\"arbitrary_precision\", \"std\"]\n",
        &extra_fd,
    );
    let missing_out = env.run_check();
    assert_eq!(
        rules_of(&missing_out.findings),
        vec![RULE_JSON_FEATURE_DRIFT],
        "binary with no key in [json_library.features] must fail `{RULE_JSON_FEATURE_DRIFT}`, got {:?}",
        missing_out.findings
    );
    assert!(
        missing_out.findings[0].message.contains("bin-b"),
        "finding must name missing binary `bin-b`: {}",
        missing_out.findings[0].message
    );
}

#[test]
fn binary_without_boundary_crate_must_not_link() {
    // The referee worker gets the library with FrankenSim (`N33c-12`); nothing else may.
    for (name, refused) in [("rogue-bin", true), ("frob-fsim-worker", false)] {
        binary_that_links_a_sibling(name, refused);
    }
}

fn binary_that_links_a_sibling(name: &str, refused: bool) {
    let env = JsonSynthEnv::new("unlisted-binary-no-boundary");
    env.write_workspace(&["crates/*"]);
    env.write_sibling(
        "sib-json",
        "sib-json",
        "0.1.0",
        "[dependencies]\nserde_json = \"=1.0.154\"\n",
    );
    // The binary links `serde_json` via `sib-json` with NO crate from `allowed_in` in its closure.
    env.write_crate(
        &format!("crates/{name}"),
        name,
        7,
        2,
        "[dependencies]\nsib-json = { path = \"../../../sib-json\" }\n",
        Some(name),
    );
    let extra_fd = JsonSynthEnv::foundation_row("FDSIBJ", "sib-json", "../sib-json", "[\"any\"]");
    env.write_stack_lock(
        "1.0.154",
        &[
            "frob-io",
            "frob-verbs",
            "frob-chronicle",
            "frob-design",
            "frob-spec",
            "frob-mcp",
        ],
        &format!("{name} = [\"std\"]\n"),
        &extra_fd,
    );
    env.generate_lockfile();

    let out = env.run_check();
    let subject = format!("{name} -> serde_json");
    assert_eq!(
        out.findings
            .iter()
            .any(|f| f.rule == RULE_JSON_UNLISTED_BINARY && f.subject == subject),
        refused,
        "{name}: {:?}",
        out.findings
    );
}

#[test]
fn exact_pin_conflict_under_all_features() {
    let env = JsonSynthEnv::new("exact-pin-conflict-all-features");
    env.write_workspace(&["crates/*"]);
    env.write_sibling(
        "ftx-drape",
        "ftx-drape",
        "0.1.0",
        "[dependencies]\nserde_json = \"=1.0.151\"\n",
    );
    env.write_crate(
        "crates/frob-io",
        "frob-io",
        2,
        1,
        "[dependencies]\n\
         serde_json = \"=1.0.154\"\n\
         ftx-drape = { path = \"../../../ftx-drape\", optional = true }\n\n\
         [features]\n\
         default = []\n\
         cloth-oracle = [\"dep:ftx-drape\"]\n",
        None,
    );
    env.write_crate(
        "crates/frob-cli",
        "frob-cli",
        7,
        2,
        "[dependencies]\nfrob-io = { path = \"../frob-io\" }\n",
        Some("frob"),
    );
    let extra_fd =
        JsonSynthEnv::foundation_row("FDFTX", "ftx-drape", "../ftx-drape", "[\"frob-io\"]");
    env.write_stack_lock("1.0.154", &["frob-io"], "frob = [\"std\"]\n", &extra_fd);
    env.write_cargo_config();

    let out = env.run_check();
    let conflict = out
        .findings
        .iter()
        .find(|f| f.rule == RULE_JSON_EXACT_PIN_CONFLICT)
        .unwrap_or_else(|| {
            panic!(
                "conflicting exact pins `=1.0.151` vs `=1.0.154` must fail cleanly with `{RULE_JSON_EXACT_PIN_CONFLICT}` (never crash), got {:?}",
                out.findings
            )
        });
    assert!(
        conflict.message.contains("serde_json")
            && conflict.message.contains("=1.0.151")
            && conflict.message.contains("=1.0.154"),
        "finding must name serde_json and both exact pins: {}",
        conflict.message
    );
    assert!(
        conflict.message.contains("ftx-drape") && conflict.message.contains("frob-io"),
        "finding must name both requiring packages: {}",
        conflict.message
    );
}

#[test]
fn no_conflict_under_default_features() {
    // Baseline without the optional conflicting oracle crate resolves cleanly under default
    // features (counterexample to "a passing default build means exact pins are compatible").
    let env = JsonSynthEnv::new("no-conflict-default-features");
    env.write_workspace(&["crates/*"]);
    env.write_sibling(
        "ftx-drape",
        "ftx-drape",
        "0.1.0",
        "[dependencies]\nserde_json = \"=1.0.151\"\n",
    );
    env.write_crate(
        "crates/frob-io",
        "frob-io",
        2,
        1,
        "[dependencies]\nserde_json = \"=1.0.154\"\n",
        None,
    );
    env.write_crate(
        "crates/frob-cli",
        "frob-cli",
        7,
        2,
        "[dependencies]\nfrob-io = { path = \"../frob-io\" }\n",
        Some("frob"),
    );
    let extra_fd =
        JsonSynthEnv::foundation_row("FDFTX", "ftx-drape", "../ftx-drape", "[\"frob-io\"]");
    env.write_stack_lock("1.0.154", &["frob-io"], "frob = [\"std\"]\n", &extra_fd);
    env.generate_lockfile();

    // Default-only resolution succeeds cleanly with zero findings.
    let ws = WorkspaceRoot::core(&env.repo);
    let resolved = load_resolved_metadata(&env.repo, &ws).expect("default metadata resolves");
    assert!(
        resolved
            .packages
            .values()
            .any(|p| p.name == "serde_json" && p.version == "1.0.154")
    );
    let ok_out = env.run_check();
    assert!(
        ok_out.findings.is_empty(),
        "without conflicting optional pin, default + all-features check must pass, got {:?}",
        ok_out.findings
    );

    // Adding `ftx-drape` behind an off-by-default optional feature immediately triggers
    // `json.exact-pin-conflict` under `check-deps`.
    env.write_crate(
        "crates/frob-io",
        "frob-io",
        2,
        1,
        "[dependencies]\n\
         serde_json = \"=1.0.154\"\n\
         ftx-drape = { path = \"../../../ftx-drape\", optional = true }\n\n\
         [features]\n\
         default = []\n\
         cloth-oracle = [\"dep:ftx-drape\"]\n",
        None,
    );
    let bad_out = env.run_check();
    assert!(
        bad_out
            .findings
            .iter()
            .any(|f| f.rule == RULE_JSON_EXACT_PIN_CONFLICT),
        "adding conflicting optional pin must raise `{RULE_JSON_EXACT_PIN_CONFLICT}`, got {:?}",
        bad_out.findings
    );
}

#[test]
fn report_lines_sorted_by_binary() {
    let env = JsonSynthEnv::new("report-lines-sorted");
    env.write_workspace(&["crates/*"]);
    env.write_crate(
        "crates/frob-io",
        "frob-io",
        2,
        1,
        "[dependencies]\nserde_json = \"=1.0.154\"\n",
        None,
    );
    // Deliberately create binaries in unsorted order (zeta, alpha, mid).
    env.write_crate(
        "crates/zeta-pkg",
        "zeta-pkg",
        7,
        2,
        "[dependencies]\nfrob-io = { path = \"../frob-io\" }\n",
        Some("zeta-bin"),
    );
    env.write_crate(
        "crates/alpha-pkg",
        "alpha-pkg",
        7,
        2,
        "[dependencies]\nfrob-io = { path = \"../frob-io\" }\n",
        Some("alpha-bin"),
    );
    env.write_crate("crates/mid-pkg", "mid-pkg", 7, 2, "", Some("mid-bin"));
    env.write_stack_lock(
        "1.0.154",
        &["frob-io"],
        "zeta-bin = [\"std\"]\nalpha-bin = [\"std\"]\nmid-bin = []\n",
        "",
    );
    env.generate_lockfile();

    let out = env.run_check();
    assert!(
        out.findings.is_empty(),
        "sorted report-lines workspace must pass, got {:?}",
        out.findings
    );
    let jl = json_library_fact(&out.facts);
    let Some(FactValue::Array(lines)) = jl.get("report_lines") else {
        panic!("missing report_lines: {jl:?}");
    };
    let line_strs: Vec<&str> = lines
        .iter()
        .map(|v| match v {
            FactValue::Str(s) => s.as_str(),
            other => panic!("expected string report line, got {other:?}"),
        })
        .collect();
    assert_eq!(line_strs.len(), 3);
    assert!(
        line_strs[0].starts_with("alpha-bin "),
        "got {:?}",
        line_strs
    );
    assert!(line_strs[1].starts_with("mid-bin "), "got {:?}", line_strs);
    assert!(line_strs[2].starts_with("zeta-bin "), "got {:?}", line_strs);
}

#[test]
fn live_workspace_json_guard_is_clean_and_deterministic() {
    for &rule in JSON_GUARD_RULES {
        assert!(
            OWNED_RULES.contains(&rule),
            "rule `{rule}` must be listed in check_deps::OWNED_RULES"
        );
    }

    let root = repo_root();
    let roots = [WorkspaceRoot::core(&root)];
    let first = check_deps(&root, &roots).expect("live check_deps run 1");
    let second = check_deps(&root, &roots).expect("live check_deps run 2");

    assert!(
        first.findings.is_empty(),
        "live workspace must have zero check-deps findings (including json.*), got {:?}",
        first.findings
    );

    // Determinism (D0): canonical report JSON bytes are identical across two runs.
    let rep1 = CheckReport::new("check-deps", ".", first.findings, first.facts.clone(), 0)
        .to_canonical_json();
    let rep2 =
        CheckReport::new("check-deps", ".", second.findings, second.facts, 0).to_canonical_json();
    assert_eq!(
        rep1, rep2,
        "check-deps report bytes must be D0 deterministic"
    );

    let jl = json_library_fact(&first.facts);
    assert_eq!(jl.get("configured"), Some(&FactValue::Bool(true)));
    assert_eq!(jl.get("package"), Some(&FactValue::str("serde_json")));
    assert_eq!(jl.get("expected_version"), Some(&FactValue::str("1.0.154")));

    let Some(FactValue::Array(lines)) = jl.get("report_lines") else {
        panic!("missing report_lines on live workspace: {jl:?}");
    };
    assert_eq!(
        lines.len(),
        12,
        "expected all 12 core workspace binaries (frob, frob-e2e, frob-fsim-worker, frob-golden, frob-launch, frob-mcp, frob-surface-diff, frob-tenfold, frob-tenfold-score, frob-verify, pilot-coupling-budget, xtask), got: {lines:?}"
    );
    // The referee worker is the one binary that links the library, and only through FrankenSim (`N33c-12`).
    let linking: Vec<&FactValue> = lines
        .iter()
        .filter(|v| !matches!(v, FactValue::Str(s) if s.contains(" count=0 ")))
        .collect();
    assert!(
        matches!(linking[..], [FactValue::Str(s)] if s.starts_with("frob-fsim-worker ")
            && s.ends_with("features=[alloc,indexmap,preserve_order,std]")),
        "only the worker links serde_json: {linking:?}"
    );
    let verify_line = lines
        .iter()
        .find_map(|v| match v {
            FactValue::Str(s) if s.starts_with("frob-verify ") => Some(s.as_str()),
            _ => None,
        })
        .expect("frob-verify report line present");
    assert!(
        verify_line.contains("count=0") && verify_line.contains("all_features_count=0"),
        "frob-verify must link zero serde_json under both default and all-features: {verify_line}"
    );
}
