//! Inspect resolved production edges. In particular, a dependency alias in a
//! manifest is not the name of the package Cargo actually linked.
use std::collections::BTreeSet;
use std::path::Path;
use std::process::Command;

use super::{OracleRegister, Posture};
use frob_core::json::{self, Limits};

const BINARIES: &[&str] = &[
    "frob",
    "frobd",
    "frob-mcp",
    "frob-verify",
    "frob-fsim-worker",
];

fn normalize(name: &str) -> String {
    name.to_ascii_lowercase().replace('_', "-")
}

fn forbidden(reg: &OracleRegister, name: &str) -> bool {
    let name = normalize(name);
    // The register has tool IDs as well as concrete package names. Check
    // bindings and interpreters even for comparators not yet admitted.
    let family =
        |stem: &str| name == stem || name.strip_prefix(stem).is_some_and(|s| s.starts_with('-'));
    reg.oracles
        .iter()
        .any(|r| r.posture == Posture::OutOfProcess && family(&normalize(&r.id)))
        || [
            "mujoco",
            "libmujoco",
            "mujocojs",
            "mujoco-rs",
            "pinocchio",
            "hpp-fcl",
            "physx",
            "bullet",
            "pybullet",
            "pyo3",
            "python3",
            "python",
            "cpython",
            "numpy",
            "rustpython",
            "isaacgym",
            "isaacsim",
            "isaaclab",
            "brax",
        ]
        .iter()
        .any(|s| family(s))
        || name.starts_with("rustpython")
}

fn cargo(dir: &Path, args: &[&str]) -> Result<String, String> {
    let out = Command::new("cargo")
        .current_dir(dir)
        .args(args)
        .args(["--locked", "--offline"])
        .output()
        .map_err(|e| format!("{} cargo {}: {e}", dir.display(), args[0]))?;
    if !out.status.success() {
        return Err(format!(
            "{} cargo {} {}: {}",
            dir.display(),
            args[0],
            out.status,
            String::from_utf8_lossy(&out.stderr)
        ));
    }
    String::from_utf8(out.stdout).map_err(|e| e.to_string())
}

/// Walk the actual binary targets, including implicit targets and renamed
/// packages. Use all target triples and features, excluding dev/test edges.
pub fn inspect_workspace(dir: &Path, reg: &OracleRegister) -> Result<BTreeSet<String>, String> {
    let metadata = cargo(dir, &["metadata", "--format-version", "1", "--no-deps"])?;
    let doc = json::admit(metadata.as_bytes(), &Limits::default()).map_err(|e| e.to_string())?;
    let packages = doc
        .value()
        .get("packages")
        .and_then(|p| p.as_array())
        .ok_or("missing Cargo packages")?;
    let mut seen = BTreeSet::new();
    for pkg in packages {
        let package = pkg
            .get("name")
            .and_then(|s| s.as_str())
            .ok_or("missing package name")?;
        let targets = pkg
            .get("targets")
            .and_then(|s| s.as_array())
            .ok_or("missing targets")?;
        for target in targets {
            let bin = target
                .get("name")
                .and_then(|s| s.as_str())
                .ok_or("missing target name")?;
            if !BINARIES.contains(&bin)
                || !target
                    .get("kind")
                    .and_then(|s| s.as_array())
                    .is_some_and(|k| k.iter().any(|t| t.as_str() == Some("bin")))
            {
                continue;
            }
            let tree = cargo(
                dir,
                &[
                    "tree",
                    "-p",
                    package,
                    "--prefix",
                    "none",
                    "--format",
                    "{p}",
                    "--edges",
                    "normal,build",
                    "--target",
                    "all",
                    "--all-features",
                ],
            )?;
            let mut found_root = false;
            for line in tree.lines().filter(|line| !line.trim().is_empty()) {
                let name = line
                    .split_whitespace()
                    .next()
                    .ok_or("missing resolved package")?;
                found_root |= name == package;
                if forbidden(reg, name) {
                    return Err(format!("foreign-dependency: {bin} reaches {name}"));
                }
            }
            if !found_root {
                return Err(format!("missing resolved root {package} for {bin}"));
            }
            seen.insert(bin.to_owned());
        }
    }
    Ok(seen)
}

/// Run the actual resolver on a tiny, offline workspace. The foreign
/// package is transitive and renamed. Its presence in Cargo.lock alone
/// must not trigger the check when it is reachable only from a dev edge.
pub fn probe_dependency(reg: &OracleRegister, package: &str, dev_only: bool) -> Result<(), String> {
    use std::fs;
    use std::time::{SystemTime, UNIX_EPOCH};
    if package.is_empty()
        || !package
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'-'))
    {
        return Err("invalid probe package".into());
    }
    let timestamp_ns = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_err(|e| e.to_string())?
        .as_nanos();
    let dir = std::env::var_os("BIG_SCRATCH")
        .map(std::path::PathBuf::from)
        .unwrap_or_else(std::env::temp_dir)
        .join(format!("frob-parity-{}-{timestamp_ns}", std::process::id()));
    fs::create_dir(&dir).map_err(|e| e.to_string())?;
    let edge = if dev_only {
        "dev-dependencies"
    } else {
        "dependencies"
    };
    let write = |path: &str, s: &str| fs::write(dir.join(path), s).map_err(|e| e.to_string());
    // The dependency has a real exported value. No build or network access
    // is necessary to ask Cargo about the edges.
    write(
        "Cargo.toml",
        &format!(
            r#"[workspace]
members = ["bridge", "solver"]
[package]
name = "frob"
edition = "2024"
version = "0.1.0"
[[bin]]
name = "frob"
path = "main.rs"
[{edge}]
bridge = {{ path = "bridge" }}
"#
        ),
    )?;
    write(
        "main.rs",
        if dev_only {
            "fn main() { println!(\"dev only\"); }"
        } else {
            "fn main() { println!(\"{}\", bridge::value()); }"
        },
    )?;
    for (sub, name, deps, body) in [
        (
            "bridge",
            "bridge",
            format!("[dependencies]\nalias = {{ package = \"{package}\", path = \"../solver\" }}"),
            "pub fn value() -> i32 { alias::add(1, 2) }",
        ),
        (
            "solver",
            package,
            String::new(),
            "pub fn add(a: i32, b: i32) -> i32 { a + b }",
        ),
    ] {
        fs::create_dir(dir.join(sub)).map_err(|e| e.to_string())?;
        write(
            &format!("{sub}/Cargo.toml"),
            &format!(
                "[package]\nname = \"{name}\"\nversion = \"0.1.0\"\nedition = \"2024\"\n[lib]\npath = \"lib.rs\"\n{deps}\n"
            ),
        )?;
        write(&format!("{sub}/lib.rs"), body)?;
    }
    write(
        "Cargo.lock",
        &format!(
            r#"version = 4
[[package]]
name = "bridge"
version = "0.1.0"
dependencies = ["{package}"]
[[package]]
name = "frob"
version = "0.1.0"
dependencies = ["bridge"]
[[package]]
name = "{package}"
version = "0.1.0"
"#
        ),
    )?;
    if !inspect_workspace(&dir, reg)?.contains("frob") {
        return Err("probe binary absent".into());
    }
    Ok(())
}

pub fn production_graph(root: &Path, reg: &OracleRegister) -> Result<BTreeSet<String>, String> {
    let mut seen = inspect_workspace(root, reg)?;
    for required in ["frob", "frob-verify"] {
        if !seen.contains(required) {
            return Err(format!("production target {required} absent"));
        }
    }
    for rel in [
        "worker",
        "worker/frob-fsim-worker",
        "surface",
        "surface/frob-mcp",
        "surface/frobd",
    ] {
        let dir = root.join(rel);
        if dir.join("Cargo.toml").is_file() {
            seen.extend(inspect_workspace(&dir, reg)?);
        }
    }
    Ok(seen)
}
