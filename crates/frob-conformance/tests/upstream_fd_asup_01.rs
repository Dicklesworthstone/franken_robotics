//! FD-ASUP-01: FrankenRobotics and the siblings it consumes agree on one published asupersync version.
//!
//! `consumers_agree_on_one_asupersync` is the upstream fixture that BD-037 adopts. It reads each consumer
//! at its pin in `franken-stack.lock`, so it needs the siblings' Git objects and is run by
//! `scripts/e2e/upstream_fd_asup_01.sh`, which also runs `registry_and_path_unify`.

use std::collections::BTreeSet;
use std::fmt::Write as _;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

use frob_conformance::exit::firewall::StackLockView;
use frob_core::id::hash_blob;
use frob_core::registry::toml::{self, Value};

const FIXTURE: &str = "tests/upstream/FD-ASUP-01";

/// The three consumers of the M0 graph that NFp4-01 moved to the one version.
const CONSUMERS: [&str; 3] = ["FD-FSIM", "FD-FT", "FD-FMCP"];

fn root() -> PathBuf {
    // A worker-built test binary may be executed in the primary checkout.
    let cwd = std::env::current_dir().expect("test working directory");
    cwd.ancestors()
        .find(|dir| dir.join("franken-stack.lock").is_file())
        .expect("run from the FrankenRobotics workspace")
        .to_owned()
}

fn expected(root: &Path, key: &str) -> String {
    let bytes = fs::read(root.join(FIXTURE).join("expected.toml")).expect("read expected.toml");
    let table = toml::parse(&bytes).expect("expected.toml parses");
    let value = table.get(key).and_then(Value::as_str);
    value
        .unwrap_or_else(|| panic!("expected.toml has no `{key}`"))
        .to_owned()
}

fn stack(root: &Path) -> StackLockView {
    StackLockView::load(&root.join("franken-stack.lock")).expect("franken-stack.lock loads")
}

/// A file of a sibling at one commit, whatever its checkout holds now.
fn pinned(repo: &Path, rev: &str, file: &str) -> String {
    let out = Command::new("git")
        .arg("-C")
        .arg(repo)
        .args(["cat-file", "blob", &format!("{rev}:{file}")])
        .output()
        .expect("start git");
    assert!(
        out.status.success(),
        "{} has no {file} at {rev}: {}",
        repo.display(),
        String::from_utf8_lossy(&out.stderr)
    );
    String::from_utf8(out.stdout).expect("a UTF-8 file")
}

/// Every version of asupersync that a `Cargo.lock` resolves.
fn locked(lock: &str) -> BTreeSet<&str> {
    lock.split("[[package]]")
        .filter(|package| package.lines().any(|line| line == "name = \"asupersync\""))
        .filter_map(|package| {
            let line = package
                .lines()
                .find(|line| line.starts_with("version = "))?;
            line.split('"').nth(1)
        })
        .collect()
}

/// The version that a manifest asks for in `[workspace.dependencies]` or `[dependencies]`; `None` for a
/// bare path, which takes whatever stands there.
fn required(manifest: &str) -> Option<&str> {
    let mut wanted = false;
    for line in manifest.lines() {
        if line.starts_with('[') {
            wanted = matches!(
                line.trim_end(),
                "[workspace.dependencies]" | "[dependencies]"
            );
        } else if wanted && let Some(value) = line.strip_prefix("asupersync = ") {
            let version = value.strip_prefix('"').or_else(|| {
                let (_, rest) = value.split_once("version = \"")?;
                Some(rest)
            })?;
            return version.split('"').next();
        }
    }
    None
}

/// The version of the asupersync row in FrankenSim's `constellation.lock`, one JSON object to a line.
fn constellation(lock: &str) -> Option<&str> {
    let row = lock
        .lines()
        .find(|line| line.contains("\"lib\": \"asupersync\""))?;
    let (_, rest) = row.split_once("\"version\": \"")?;
    rest.split('"').next()
}

/// What a consumer's own files say about asupersync, or `None` where all of them say `v`.
fn disagreement(
    v: &str,
    manifest: &str,
    lock: &str,
    constellation_lock: Option<&str>,
) -> Option<String> {
    let mut said = Vec::new();
    let mut agrees = true;
    if let Some(text) = constellation_lock {
        let version = constellation(text).unwrap_or("none");
        agrees &= version == v;
        said.push(format!("constellation.lock {version}"));
    }
    if let Some(version) = required(manifest) {
        agrees &= version.trim_start_matches('=') == v;
        said.push(format!("requires {version}"));
    }
    let versions = locked(lock);
    agrees &= versions.len() == 1 && versions.contains(v);
    let versions: Vec<_> = versions.into_iter().collect();
    said.push(match versions.as_slice() {
        [] => "Cargo.lock none".to_owned(),
        _ => format!("Cargo.lock {}", versions.join(" and ")),
    });
    (!agrees).then(|| said.join(", "))
}

#[test]
#[ignore = "FD-ASUP-01 reads the siblings' Git objects and must fail before the pins are adopted"]
fn consumers_agree_on_one_asupersync() {
    let root = root();
    let v = expected(&root, "expected");
    let stack = stack(&root);
    let mut found = String::new();
    for id in CONSUMERS {
        let row = stack
            .foundation(id)
            .unwrap_or_else(|| panic!("no {id} row"));
        let (path, rev) = (
            row.path.as_deref().expect("a sibling path"),
            row.git_rev.as_deref().expect("a pinned commit"),
        );
        let repo = root.join(path);
        let constellation = (id == "FD-FSIM").then(|| pinned(&repo, rev, "constellation.lock"));
        if let Some(said) = disagreement(
            &v,
            &pinned(&repo, rev, "Cargo.toml"),
            &pinned(&repo, rev, "Cargo.lock"),
            constellation.as_deref(),
        ) {
            let gap = if found.is_empty() { "" } else { "; " };
            write!(found, "{gap}{} {}: {said}", row.name, &rev[..12]).expect("write to a string");
        }
    }
    assert!(found.is_empty(), "FD-ASUP-01 {found}");
}

/// The control of `[patch.crates-io]` in the root manifest: with it a registry requirement on V is the
/// path package, without it a second package appears.
#[test]
#[ignore = "needs asupersync's registry index entries, which a worker without network may lack"]
fn registry_and_path_unify() {
    let root = root();
    let v = expected(&root, "expected");
    let path = root
        .join("../asupersync")
        .canonicalize()
        .expect("the asupersync sibling");
    let scratch = std::env::temp_dir().join(format!("frob-fd-asup-01-{}", std::process::id()));
    let count = |patched: bool| {
        let dir = scratch.join(if patched { "patched" } else { "plain" });
        let source = path.display();
        let patch = if patched {
            format!("[patch.crates-io]\nasupersync = {{ path = \"{source}\" }}\n")
        } else {
            String::new()
        };
        let manifest = format!(
            "[workspace]\nresolver = \"3\"\nmembers = [\"by_path\", \"by_version\"]\n{patch}"
        );
        for (name, dependency) in [
            ("by_path", format!("path = \"{source}\"")),
            ("by_version", format!("version = \"={v}\"")),
        ] {
            fs::create_dir_all(dir.join(name).join("src")).expect("scratch crate");
            fs::write(dir.join(name).join("src/lib.rs"), "").expect("empty library");
            let text = format!(
                "[package]\nname = \"{name}\"\nversion = \"0.0.0\"\nedition = \"2024\"\n\n[dependencies]\n\
                 asupersync = {{ {dependency}, default-features = false }}\n"
            );
            fs::write(dir.join(name).join("Cargo.toml"), text).expect("scratch manifest");
        }
        fs::write(dir.join("Cargo.toml"), manifest).expect("scratch workspace");
        let out = Command::new("cargo")
            .current_dir(&dir)
            .args(["metadata", "--offline", "--format-version", "1"])
            .output()
            .expect("start cargo metadata");
        assert!(
            out.status.success(),
            "cargo metadata: {}",
            String::from_utf8_lossy(&out.stderr)
        );
        let lock = fs::read_to_string(dir.join("Cargo.lock")).expect("the resolved lock");
        lock.lines()
            .filter(|line| *line == "name = \"asupersync\"")
            .count()
    };
    assert_eq!(count(true), 1, "with the patch entry");
    assert_eq!(count(false), 2, "without the patch entry");
}

#[test]
fn one_asupersync_package_per_workspace() {
    let root = root();
    let v = expected(&root, "expected");
    let stack = stack(&root);
    let pin = stack
        .foundation("FD-ASUP")
        .and_then(|row| row.version.as_deref());
    assert_eq!(pin, Some(format!("={v}").as_str()), "franken-stack.lock");
    // The core with `surface/frob-mcp`, the worker, and every application that links the runtime.
    let mut locks = vec![root.join("Cargo.lock"), root.join("worker/Cargo.lock")];
    for app in fs::read_dir(root.join("apps")).expect("apps") {
        locks.push(app.expect("an entry of apps").path().join("Cargo.lock"));
    }
    let mut seen = 0;
    for lock in locks.iter().filter(|lock| lock.is_file()) {
        let text = fs::read_to_string(lock).expect("a lock file");
        let packages = text
            .lines()
            .filter(|line| *line == "name = \"asupersync\"")
            .count();
        assert_eq!(packages, 1, "{}", lock.display());
        assert_eq!(
            locked(&text),
            BTreeSet::from([v.as_str()]),
            "{}",
            lock.display()
        );
        seen += 1;
    }
    assert!(seen >= 2, "the core and the worker have a lock file");
}

#[test]
fn before_listing_is_the_recorded_one() {
    let root = root();
    let bytes = fs::read(root.join(FIXTURE).join("before.tree-d.txt")).expect("before.tree-d.txt");
    assert_eq!(
        hash_blob(&bytes).to_hex(),
        expected(&root, "before_tree_d_blake3")
    );
}

/// The reader sees each way in which a consumer can leave the version, `=V+1` among them.
#[test]
fn every_disagreement_is_seen() {
    let lock = |versions: &[&str]| -> String {
        let package =
            |v: &&str| format!("[[package]]\nname = \"asupersync\"\nversion = \"{v}\"\n\n");
        let other = "[[package]]\nname = \"asupersync-macros\"\nversion = \"0.1.0\"\n\n";
        versions
            .iter()
            .map(package)
            .chain([other.to_owned()])
            .collect()
    };
    let pin = |v: &str| {
        format!("  \"libraries\": [\n    {{\"lib\": \"asupersync\", \"version\": \"{v}\"}},\n")
    };
    let table = |v: &str| {
        format!(
            "[workspace.dependencies]\nasupersync = {{ version = \"{v}\", default-features = false }}\n"
        )
    };
    let path = "[workspace.dependencies]\nasupersync = { path = \"../asupersync\" }\n";
    let say = |manifest: &str, versions: &[&str], constellation: Option<&str>| {
        let text = constellation.map(pin);
        disagreement("0.7.0", manifest, &lock(versions), text.as_deref())
    };

    assert_eq!(say(path, &["0.7.0"], Some("0.7.0")), None);
    assert_eq!(say(&table("0.7.0"), &["0.7.0"], None), None);
    assert_eq!(say(&table("=0.7.0"), &["0.7.0"], None), None);
    assert_eq!(
        say("[dependencies]\nasupersync = \"0.7.0\"\n", &["0.7.0"], None),
        None
    );

    let said = |text: &str| Some(text.to_owned());
    assert_eq!(
        say(&table("=0.7.1"), &["0.7.0"], None),
        said("requires =0.7.1, Cargo.lock 0.7.0")
    );
    assert_eq!(
        say(&table("0.7.0"), &["0.6.2", "0.7.0"], None),
        said("requires 0.7.0, Cargo.lock 0.6.2 and 0.7.0")
    );
    assert_eq!(
        say(path, &["0.7.0"], Some("0.5.0")),
        said("constellation.lock 0.5.0, Cargo.lock 0.7.0")
    );
    assert_eq!(
        say(path, &[], Some("0.7.0")),
        said("constellation.lock 0.7.0, Cargo.lock none")
    );
    // A patch entry is not a requirement.
    let patch =
        "[patch.crates-io]\nasupersync = { version = \"0.5.0\", path = \"../asupersync\" }\n";
    assert_eq!(required(patch), None);
}
