//! Replay the rank-edge and auditor-dependency plants through the owning
//! xtask binary. Importing xtask into the conformance crate would itself
//! reverse the layer-7 rank order.

use frob_cert::{
    json::{JsonValue, parse_non_canonical},
    limits::COMPILED_LIMITS,
};
use std::{
    env, fs,
    path::{Path, PathBuf},
    process::Command,
    sync::atomic::{AtomicU64, Ordering},
};

pub(super) const RANK: &str = "crates/frob-conformance/fixtures/gauntlet/edge_against_rank.toml";
const CERT: &str = "crates/xtask/tests/fixtures/cert-plants/cert-depends-on-core";
pub(super) const DEP: &str =
    "crates/xtask/tests/fixtures/cert-plants/cert-depends-on-core/plant.toml";
const ADR: &str = "docs/adr/ADR-WS-07-fork-service-inversion.md";

struct ProbeDir(PathBuf);

impl ProbeDir {
    fn new() -> Result<Self, String> {
        static SEQ: AtomicU64 = AtomicU64::new(0);
        let base = env::var_os("BIG_SCRATCH")
            .filter(|v| !v.is_empty())
            .map_or_else(env::temp_dir, PathBuf::from);
        let stamp = std::time::UNIX_EPOCH
            .elapsed()
            .map_err(|e| e.to_string())?
            .as_nanos();
        let path = base.join(format!(
            "frob-ws-{}-{stamp}-{}",
            std::process::id(),
            SEQ.fetch_add(1, Ordering::Relaxed)
        ));
        // Never acquire ownership of an existing directory, even on a collision.
        fs::create_dir(&path).map_err(|e| format!("{}: {e}", path.display()))?;
        Ok(Self(path))
    }
}

impl Drop for ProbeDir {
    fn drop(&mut self) {
        // Only this probe's private scratch exists under the freshly created root.
        let _ = fs::remove_dir_all(&self.0);
    }
}

#[derive(Clone, Copy)]
pub(super) enum Probe {
    Rank,
    Auditor,
}

impl Probe {
    fn check(self) -> &'static str {
        match self {
            Self::Rank => "check-layers",
            Self::Auditor => "check-deps",
        }
    }

    fn specimen(self) -> (&'static str, &'static str, &'static str) {
        match self {
            Self::Rank => ("frob-arena", "frob-opt", "L-1.rank"),
            Self::Auditor => ("frob-cert", "frob-core", "L-9.cert-has-deps"),
        }
    }

    fn prepare(self, repo: &Path, root: &Path, plant: Option<&str>) -> std::io::Result<()> {
        let (from, to, _) = self.specimen();
        let (left, right) = match self {
            Self::Rank => ((4, 6), (4, 7)),
            Self::Auditor => ((6, 1), (0, 1)),
        };
        fs::write(
            root.join("Cargo.toml"),
            "[workspace]\nresolver = \"3\"\nmembers = [\"crates/*\"]\n",
        )?;
        if matches!(self, Self::Rank) {
            fs::create_dir_all(root.join("docs/adr"))?;
            fs::copy(repo.join(ADR), root.join(ADR))?;
        } else {
            fs::write(
                root.join("franken-stack.lock"),
                "toolchain = \"nightly-2026-08-31\"\n[auditor]\nstable = \"1.99.0\"\n",
            )?;
        }
        let mut lock = String::from("version = 4\n");
        for (name, (layer, rank)) in [(from, left), (to, right)] {
            let dir = root.join("crates").join(name);
            fs::create_dir_all(dir.join("src"))?;
            let package = format!("name = \"{name}\"\nversion = \"0.0.1\"\n");
            let mut manifest = format!(
                "[package]\n{package}edition = \"2024\"\npublish = false\n[package.metadata.frob]\nlayer = {layer}\nrank = {rank}\n"
            );
            lock.push_str("[[package]]\n");
            lock.push_str(&package);
            if name == "frob-cert" {
                let fixture = repo.join(CERT);
                fs::copy(fixture.join("src/lib.rs"), dir.join("src/lib.rs"))?;
                fs::copy(
                    fixture.join("rust-toolchain.toml.fixture"),
                    dir.join("rust-toolchain.toml"),
                )?;
            } else {
                fs::write(dir.join("src/lib.rs"), "#![forbid(unsafe_code)]\n")?;
            }
            if let Some(text) = plant
                && name == from
            {
                match self {
                    Self::Rank => manifest.push_str(text),
                    Self::Auditor => {
                        manifest = fs::read_to_string(repo.join(CERT).join("Cargo.toml"))?
                    }
                }
                lock.push_str(&format!("dependencies = [\"{to}\"]\n"));
            }
            fs::write(dir.join("Cargo.toml"), manifest)?;
        }
        fs::write(root.join("Cargo.lock"), lock)
    }

    fn validate(self, code: Option<i32>, bytes: &[u8]) -> Result<Option<String>, String> {
        let doc = parse_non_canonical(bytes, &COMPILED_LIMITS).map_err(|e| format!("{e:?}"))?;
        let value = |name| doc.get(name).and_then(JsonValue::as_str);
        if value("schema") != Some("frob.xtask.report/1") || value("check") != Some(self.check()) {
            return Err("wrong workspace report schema or check".into());
        }
        let ok = doc.get("ok").and_then(JsonValue::as_bool);
        let rows = doc
            .get("findings")
            .and_then(JsonValue::as_arr)
            .ok_or("missing findings")?;
        let (from, to, rule) = self.specimen();
        let subject = format!("{from} -> {to}");
        let path = format!("crates/{from}/Cargo.toml");
        match (code, ok, rows) {
            (Some(0), Some(true), []) => Ok(None),
            (Some(2), Some(false), [row])
                if row.get("rule").and_then(JsonValue::as_str) == Some(rule)
                    && row.get("subject").and_then(JsonValue::as_str) == Some(subject.as_str())
                    && row.get("path").and_then(JsonValue::as_str) == Some(path.as_str()) =>
            {
                Ok(Some(format!(
                    "workspace {} rejects {subject} with {rule}",
                    self.check()
                )))
            }
            _ => Err(format!(
                "{} exit {code:?} with unexpected findings {rows:?}",
                self.check()
            )),
        }
    }

    pub(super) fn execute(
        self,
        repo: &Path,
        input: Option<&str>,
    ) -> Result<Option<String>, String> {
        let bin_name = format!("xtask{}", env::consts::EXE_SUFFIX);
        let bin = env::var_os("FROB_E2E_XTASK_BIN")
            .map(PathBuf::from)
            .or_else(|| crate::exit::firewall::find_existing_xtask_bin(&bin_name))
            .filter(|p| p.is_file())
            .ok_or(
                "build xtask beside the tier binaries or set FROB_E2E_XTASK_BIN or FROB_XTASK_BIN",
            )?;
        let scratch = ProbeDir::new()?;
        let root = &scratch.0;
        self.prepare(repo, root, input)
            .map_err(|e| format!("{}: {e}", root.display()))?;
        let output = Command::new(&bin)
            .arg(self.check())
            .arg("--root")
            .arg(root)
            .arg("--json")
            .env("CARGO_NET_OFFLINE", "true")
            .output()
            .map_err(|e| format!("{}: {e}", bin.display()))?;
        if !output.stderr.is_empty() {
            return Err(format!(
                "{}: {}",
                self.check(),
                String::from_utf8_lossy(&output.stderr)
            ));
        }
        self.validate(output.status.code(), &output.stdout)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn finds_prebuilt_xtask_from_both_cargo_test_layouts_and_releases_scratch() {
        let scratch = ProbeDir::new().expect("exclusive scratch");
        let debug = scratch.0.join("debug");
        fs::create_dir(&debug).expect("profile");
        let binary = debug.join("xtask");
        fs::write(&binary, []).expect("binary marker");
        for layout in ["deps/t", "build/p/h/out/t"] {
            let exe = debug.join(layout);
            fs::create_dir_all(exe.parent().unwrap()).expect("test directory");
            assert_eq!(
                crate::exit::firewall::xtask_near(&exe, "xtask").as_ref(),
                Some(&binary)
            );
        }
        drop(scratch);
        assert!(!debug.exists());
    }

    #[test]
    fn a_wrong_workspace_finding_or_failed_process_never_counts() {
        let rank = r#"{"check":"check-layers","schema":"frob.xtask.report/1","ok":false,"findings":[{"rule":"L-1.rank","subject":"frob-arena -> frob-opt","path":"crates/frob-arena/Cargo.toml"}]}"#;
        let validate = |code, text: &str| Probe::Rank.validate(code, text.as_bytes());
        assert_eq!(
            validate(Some(2), rank).unwrap().as_deref(),
            Some("workspace check-layers rejects frob-arena -> frob-opt with L-1.rank")
        );
        for code in [None, Some(0), Some(1), Some(3)] {
            assert!(validate(code, rank).is_err());
        }
        for altered in [
            rank.replace("L-1.rank", "L-1.upward"),
            rank.replace("frob-opt", "frob-design"),
            rank.replace("Cargo.toml", "Cargo.lock"),
            rank.replace("false", "true"),
        ] {
            assert!(validate(Some(2), &altered).is_err());
        }
        assert!(Probe::Auditor.validate(Some(2), rank.as_bytes()).is_err());
    }
}
