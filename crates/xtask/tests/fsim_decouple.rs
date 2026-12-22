//! UBR-03: default builds stay off the volatile `frob-fsim/referee` airlock group, and the
//! KILL-FSIM effort ledger stays readable.
//!
//! The feature walk reads `cargo metadata --no-deps` (declared manifests only, no resolution,
//! nothing downloaded) and follows Cargo's feature syntax from a root package's enabled
//! features: `dep:x`, `x/f`, `x?/f`, plain feature names and implicit optional-dependency
//! features. It over-approximates (a weak `x?/f` is followed as if `x` were on), so an absence
//! it reports is real.

use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::path::{Path, PathBuf};

use frob_core::registry::toml::{self, Value};
use xtask::metadata::{DepKind, PackageMeta, WorkspaceRoot, load_declared_metadata};

fn repo_root() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .and_then(Path::parent)
        .expect("crates/xtask sits two levels below repo root")
        .to_path_buf()
}

/// The referee group's FrankenSim crates as `frob-fsim` declares them.
const REFEREE_GROUP_CRATES: [&str; 9] = [
    "fs-contact",
    "fs-mbd",
    "fs-mbd-material",
    "fs-motion",
    "fs-ports",
    "fs-runtime",
    "fs-system",
    "fs-time",
    "fs-tribo",
];

#[derive(Default)]
struct Walk<'a> {
    members: BTreeMap<&'a str, &'a PackageMeta>,
    /// `(package, feature)` pairs switched on.
    features: BTreeSet<(String, String)>,
    /// `(package, dependency package name)` edges linked.
    deps: BTreeSet<(String, String)>,
    based: BTreeSet<String>,
}

impl<'a> Walk<'a> {
    fn new(members: &'a [PackageMeta]) -> Self {
        Self {
            members: members.iter().map(|m| (m.name.as_str(), m)).collect(),
            ..Self::default()
        }
    }

    fn enable_package(&mut self, pkg: &str, features: &[String], default: bool) {
        let Some(meta) = self.members.get(pkg).copied() else {
            return;
        };
        if self.based.insert(pkg.to_owned()) {
            for dep in meta
                .dependencies
                .iter()
                .filter(|d| links(d.kind) && !d.optional)
            {
                self.link(meta, dep_key(dep));
            }
        }
        if default {
            self.activate(meta, "default");
        }
        for f in features {
            self.activate(meta, f);
        }
    }

    fn activate(&mut self, meta: &'a PackageMeta, item: &str) {
        if let Some(dep) = item.strip_prefix("dep:") {
            self.link(meta, dep);
        } else if let Some((dep, feature)) = item.split_once('/') {
            let dep = dep.trim_end_matches('?');
            self.link(meta, dep);
            for d in matching(meta, dep) {
                self.enable_package(&d, &[feature.to_owned()], false);
            }
        } else if let Some(items) = meta.features.get(item) {
            if self.features.insert((meta.name.clone(), item.to_owned())) {
                for sub in items.clone() {
                    self.activate(meta, &sub);
                }
            }
        } else if item != "default" {
            self.link(meta, item);
        }
    }

    fn link(&mut self, meta: &'a PackageMeta, key: &str) {
        for dep in meta
            .dependencies
            .iter()
            .filter(|d| links(d.kind) && dep_key(d) == key)
        {
            if self.deps.insert((meta.name.clone(), dep.name.clone())) {
                let features = dep.features.clone();
                self.enable_package(&dep.name, &features, dep.uses_default_features);
            }
        }
    }

    fn referee_hits(&self) -> Vec<String> {
        let mut hits: Vec<String> = self
            .features
            .iter()
            .filter(|(p, f)| p == "frob-fsim" && f == "referee")
            .map(|(p, f)| format!("{p}/{f}"))
            .collect();
        hits.extend(
            self.deps
                .iter()
                .filter(|(_, d)| REFEREE_GROUP_CRATES.contains(&d.as_str()))
                .map(|(p, d)| format!("{p} -> {d}")),
        );
        hits
    }
}

fn links(kind: DepKind) -> bool {
    matches!(kind, DepKind::Normal | DepKind::Build)
}

fn dep_key(dep: &xtask::metadata::DeclaredDep) -> &str {
    dep.rename.as_deref().unwrap_or(&dep.name)
}

fn matching(meta: &PackageMeta, key: &str) -> Vec<String> {
    meta.dependencies
        .iter()
        .filter(|d| links(d.kind) && dep_key(d) == key)
        .map(|d| d.name.clone())
        .collect()
}

fn walk_from<'a>(
    members: &'a [PackageMeta],
    pkg: &str,
    features: &[&str],
    default: bool,
) -> Walk<'a> {
    let mut walk = Walk::new(members);
    let features: Vec<String> = features.iter().map(|f| (*f).to_owned()).collect();
    walk.enable_package(pkg, &features, default);
    walk
}

#[test]
fn verbs_default_features_do_not_link_fsim_referee() {
    let root = repo_root();
    let declared = load_declared_metadata(&root, &WorkspaceRoot::core(&root))
        .expect("load declared metadata of the core workspace");
    let members = &declared.members;

    // Every crate UBR-03 names builds by default without the referee group.
    for pkg in [
        "frob-verbs",
        "frob-cli",
        "xtask",
        "frob-core",
        "frob-cert",
        "frob-weights",
        "frob-worldmodel",
    ] {
        assert!(
            members.iter().any(|m| m.name == pkg),
            "{pkg} is a core workspace member"
        );
        let walk = walk_from(members, pkg, &[], true);
        assert_eq!(
            walk.referee_hits(),
            Vec::<String>::new(),
            "{pkg} default features reach the frob-fsim referee group"
        );
    }

    // `frob-verbs --no-default-features --features handlers` is the CLI's default selection.
    let handlers = walk_from(members, "frob-verbs", &["handlers"], false);
    assert_eq!(handlers.referee_hits(), Vec::<String>::new());

    // Positive control: the opt-in feature does reach the group, so the walk sees the edge.
    let referee = walk_from(members, "frob-verbs", &["referee"], false);
    let hits = referee.referee_hits();
    assert!(hits.contains(&"frob-fsim/referee".to_owned()), "{hits:?}");
    assert!(hits.contains(&"frob-fsim -> fs-mbd".to_owned()), "{hits:?}");
    let cli_referee = walk_from(members, "frob-cli", &["referee"], false);
    assert!(!cli_referee.referee_hits().is_empty());

    // Negative control: a planted `default = ["referee"]` on frob-verbs is caught.
    let mut planted: Vec<PackageMeta> = members.clone();
    let verbs = planted
        .iter_mut()
        .find(|m| m.name == "frob-verbs")
        .expect("frob-verbs member");
    verbs
        .features
        .insert("default".to_owned(), vec!["referee".to_owned()]);
    let caught = walk_from(&planted, "frob-cli", &[], true);
    assert!(
        caught.referee_hits().is_empty(),
        "frob-cli does not take frob-verbs defaults"
    );
    let caught = walk_from(&planted, "frob-verbs", &[], true);
    assert!(
        caught
            .referee_hits()
            .contains(&"frob-fsim/referee".to_owned()),
        "planted default referee must be caught"
    );
}

fn is_iso_date(s: &str) -> bool {
    let b = s.as_bytes();
    b.len() == 10
        && b[4] == b'-'
        && b[7] == b'-'
        && b.iter()
            .enumerate()
            .all(|(i, c)| i == 4 || i == 7 || c.is_ascii_digit())
        && (1..=12).contains(&s[5..7].parse::<u8>().unwrap_or(0))
        && (1..=31).contains(&s[8..10].parse::<u8>().unwrap_or(0))
}

#[test]
fn kill_fsim_ledger_parses_and_monotone_dates() {
    let path = repo_root().join("docs/delivery/kill-fsim/ledger.toml");
    let bytes = fs::read(&path).expect("read the KILL-FSIM ledger");
    let table = toml::parse(&bytes).expect("ledger stays inside the registry TOML subset");
    let clock = table
        .get("effort_clock")
        .and_then(Value::as_table)
        .expect("[effort_clock] table");
    let started = clock
        .get("started")
        .and_then(Value::as_str)
        .expect("effort_clock.started");
    assert!(is_iso_date(started), "started = {started:?}");
    let entries = clock
        .get("entries")
        .and_then(Value::as_array)
        .expect("effort_clock.entries array");
    assert!(!entries.is_empty(), "the clock has entries");

    let mut previous = started.to_owned();
    for (i, entry) in entries.iter().enumerate() {
        let row = entry
            .value
            .as_table()
            .expect("each entry is an inline table");
        let keys: Vec<&str> = row.keys().map(String::as_str).collect();
        assert_eq!(keys, ["date", "hours", "note", "session"], "entry {i} keys");
        let date = row.get("date").and_then(Value::as_str).expect("date");
        assert!(is_iso_date(date), "entry {i} date {date:?}");
        assert!(
            date >= previous.as_str(),
            "entry {i} date {date} precedes {previous}: the ledger is append-only"
        );
        previous = date.to_owned();
        let hours = row.get("hours").and_then(Value::as_int).expect("hours");
        assert!((0..=24).contains(&hours), "entry {i} hours {hours}");
        for key in ["session", "note"] {
            let text = row.get(key).and_then(Value::as_str).expect(key);
            assert!(!text.trim().is_empty(), "entry {i} {key} is empty");
        }
    }

    // Negative control: an entry dated before its predecessor is caught by the same rule.
    let planted = String::from_utf8(bytes).expect("utf-8 ledger").replacen(
        "date = \"2026-11-29\"",
        "date = \"2026-11-23\"",
        1,
    );
    let planted = toml::parse(planted.as_bytes()).expect("planted ledger parses");
    let dates: Vec<String> = planted
        .get("effort_clock")
        .and_then(Value::as_table)
        .and_then(|c| c.get("entries"))
        .and_then(Value::as_array)
        .expect("entries")
        .iter()
        .filter_map(|e| e.value.as_table()?.get("date")?.as_str().map(str::to_owned))
        .collect();
    assert!(
        dates.windows(2).any(|w| w[1] < w[0]),
        "the planted out-of-order date must be visible to the monotone check: {dates:?}"
    );
}
