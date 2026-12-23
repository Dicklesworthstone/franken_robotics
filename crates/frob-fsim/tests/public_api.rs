#![forbid(unsafe_code)]

//! INV-SUITE-01, the re-export hole: no public item of `frob-fsim` names a volatile FrankenSim
//! crate (bead N33c-29).
//!
//! `check-deps` stops every other crate from depending on a volatile crate, so a volatile type
//! could still reach them only through this crate's public API. The scan here reads rustdoc's
//! JSON, which has macros expanded, private items stripped and every path resolved to the crate
//! that defines it. `tests/groups.rs` scans the source text of all features; this one asks the
//! compiler about the default build. Rustdoc leaves out the body of an exported `macro_rules!`; such
//! a macro can reach a volatile crate only through a public re-export, which is found.
//!
//! The scanner is tested on two small crates documented by the pinned rustdoc. The scan of
//! `frob-fsim` itself compiles the crate's dependencies, so `scripts/e2e/suite_deps_rules.sh`
//! runs it, once on this tree and once on a scratch copy with plant B
//! (`FROB_PUBLIC_API_ROOT=<copy>`).

use std::collections::{BTreeMap, BTreeSet};
use std::env;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

use frob_core::json::{Json, Limits, Spanned, admit};
use frob_core::registry::toml::{self, Value};

/// Rustdoc's JSON layout this scanner was written against (`nightly-2026-08-31`).
const FORMAT_VERSION: i64 = 61;

fn repo_root() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .ancestors()
        .nth(2)
        .expect("crates/frob-fsim sits two levels below the repository root")
        .to_path_buf()
}

/// Every FrankenSim crate that is not on the `[bedrock_direct]` list, by its name in Rust code.
fn volatile_crates(root: &Path) -> BTreeSet<String> {
    let contract = fs::read(root.join("crates/frob-fsim/contract.toml")).expect("contract.toml");
    let contract = toml::parse(&contract).expect("parse contract.toml");
    let bedrock: BTreeSet<&str> = contract
        .get("bedrock_direct")
        .and_then(Value::as_table)
        .and_then(|t| t.get("crates"))
        .and_then(Value::as_array)
        .expect("[bedrock_direct].crates")
        .iter()
        .filter_map(|v| v.value.as_str())
        .collect();
    let crates = root.join("../frankensim/crates");
    let volatile: BTreeSet<String> = fs::read_dir(&crates)
        .unwrap_or_else(|e| panic!("{}: {e}", crates.display()))
        .map(|entry| entry.expect("directory entry"))
        .filter(|entry| entry.path().join("Cargo.toml").is_file())
        .map(|entry| entry.file_name().to_string_lossy().into_owned())
        .filter(|name| !bedrock.contains(name.as_str()))
        .map(|name| name.replace('-', "_"))
        .collect();
    assert!(volatile.contains("fs_mbd") && !volatile.contains("fs_ga"));
    volatile
}

fn int(value: &Json<'_>) -> Option<i64> {
    value.as_int53().ok()
}

fn object<'j, 'a>(value: &'j Json<'a>, key: &str) -> BTreeMap<&'j str, &'j Json<'a>> {
    value
        .get(key)
        .and_then(|v| v.value.as_object())
        .unwrap_or_else(|| panic!("rustdoc JSON has no object `{key}`"))
        .iter()
        .map(|m| (m.name.as_str(), &m.value.value))
        .collect()
}

struct Scan<'j, 'a> {
    index: BTreeMap<&'j str, &'j Json<'a>>,
    /// Item id to the name of the crate that defines it.
    defined_in: BTreeMap<&'j str, &'j str>,
    volatile: &'j BTreeSet<String>,
    /// Item id to the path under which the crate shows it.
    shown_as: BTreeMap<String, String>,
}

/// The public items of the documented crate that name a volatile crate, as
/// `<item>: names <path> (<crate>)`.
fn volatile_mentions(document: &str, volatile: &BTreeSet<String>) -> BTreeSet<String> {
    let limits = Limits::default();
    let admitted = admit(document.as_bytes(), &limits).expect("read rustdoc JSON");
    let doc = admitted.value();
    assert_eq!(
        doc.get("format_version").and_then(|v| int(&v.value)),
        Some(FORMAT_VERSION),
        "rustdoc changed its JSON layout; check this scanner against the new one"
    );
    let crate_names: BTreeMap<&str, &str> = object(doc, "external_crates")
        .into_iter()
        .filter_map(|(id, krate)| Some((id, krate.get("name")?.value.as_str()?)))
        .collect();
    let defined_in = object(doc, "paths")
        .into_iter()
        .filter_map(|(id, path)| {
            let Json::Num(crate_id) = path.get("crate_id")?.value else {
                return None;
            };
            Some((id, *crate_names.get(crate_id)?))
        })
        .collect();
    let mut scan = Scan {
        index: object(doc, "index"),
        defined_in,
        volatile,
        shown_as: BTreeMap::new(),
    };
    let root = doc.get("root").and_then(|v| int(&v.value)).expect("root");
    scan.name_items(&root.to_string(), "");

    let mut found = BTreeSet::new();
    let mut local = 0;
    for (id, item) in &scan.index {
        if item.get("crate_id").and_then(|v| int(&v.value)) != Some(0) {
            continue;
        }
        local += 1;
        let shown = scan.shown_as.get(*id).cloned().unwrap_or_else(|| {
            let name = item.get("name").and_then(|v| v.value.as_str());
            name.unwrap_or("<unnamed item>").to_owned()
        });
        let inner = item.get("inner").expect("`inner` of an item");
        for (path, krate) in scan.mentions(&inner.value) {
            found.insert(format!("{shown}: names `{path}` ({krate})"));
        }
    }
    assert!(local > 0, "rustdoc JSON lists no item of the crate itself");
    found
}

impl<'j, 'a> Scan<'j, 'a> {
    /// Walk from an item to its children and record the path of each.
    fn name_items(&mut self, id: &str, parent: &str) {
        let Some(item) = self.index.get(id).copied() else {
            return;
        };
        if self.shown_as.contains_key(id) {
            return;
        }
        let inner = item.get("inner").and_then(|v| v.value.as_object());
        let Some(member) = inner.and_then(<[_]>::first) else {
            return;
        };
        let body = &member.value.value;
        let name = item.get("name").and_then(|v| v.value.as_str());
        let shown = match (member.name.as_str(), name) {
            ("use", _) => {
                let name = body.get("name").and_then(|v| v.value.as_str());
                format!("{parent}::{}", name.unwrap_or("?"))
            }
            ("impl", _) => parent.to_owned(),
            (_, Some(name)) if parent.is_empty() => name.to_owned(),
            (_, Some(name)) => format!("{parent}::{name}"),
            (_, None) => parent.to_owned(),
        };
        self.shown_as.insert(id.to_owned(), shown.clone());
        let mut children = Vec::new();
        if member.name == "use" {
            // A re-export of a local item from a private module is where the crate shows it.
            children.extend(body.get("id").and_then(|v| int(&v.value)));
        } else {
            child_ids(body, &mut children);
        }
        for child in children {
            // `use` items carry the name themselves.
            let parent = if member.name == "use" { parent } else { &shown };
            self.name_items(&child.to_string(), parent);
        }
    }

    /// (path as written, defining or named crate) of every volatile path inside `value`.
    fn mentions(&self, value: &Json<'_>) -> Vec<(String, String)> {
        let mut out = Vec::new();
        self.collect(value, &mut out);
        out
    }

    fn collect(&self, value: &Json<'_>, out: &mut Vec<(String, String)>) {
        match value {
            Json::Arr(items) => items.iter().for_each(|v| self.collect(&v.value, out)),
            Json::Obj(members) => {
                let text = |key: &str| value.get(key).and_then(|v| v.value.as_str());
                // A type or trait has `path` and `id`, a re-export `source` and `id`, an
                // `extern crate` its names.
                let written = text("path").or_else(|| text("source"));
                let id = value.get("id").and_then(|v| match v.value {
                    Json::Num(id) => Some(id),
                    _ => None,
                });
                if let Some(written) = written {
                    let first = written.trim_start_matches("::").split("::").next();
                    let defined = id.and_then(|id| self.defined_in.get(id).copied());
                    if let Some(krate) = [defined, first]
                        .into_iter()
                        .flatten()
                        .find(|k| self.volatile.contains(*k))
                    {
                        out.push((written.to_owned(), krate.to_owned()));
                    }
                }
                for member in members {
                    match (&*member.name, &member.value.value) {
                        // For `extern crate a as b` rustdoc writes `b` as `name` and `a` as `rename`.
                        ("extern_crate", body) => {
                            for key in ["name", "rename"] {
                                let name = body.get(key).and_then(|v| v.value.as_str());
                                if let Some(name) = name.filter(|n| self.volatile.contains(*n)) {
                                    out.push((name.to_owned(), name.to_owned()));
                                }
                            }
                        }
                        (_, body) => self.collect(body, out),
                    }
                }
            }
            _ => {}
        }
    }
}

/// Ids of the items an item contains: module and trait items, impls, fields and variants.
fn child_ids(body: &Json<'_>, out: &mut Vec<i64>) {
    let Some(members) = body.as_object() else {
        return;
    };
    for member in members {
        let value: &Spanned<'_> = &member.value;
        match &*member.name {
            "items" | "impls" | "fields" | "variants" | "tuple" => {
                let ids = value.value.as_array().unwrap_or_default();
                out.extend(ids.iter().filter_map(|v| int(&v.value)));
            }
            // `kind` of a struct or variant holds its fields.
            "kind" | "plain" | "struct" => child_ids(&value.value, out),
            _ => {}
        }
    }
}

// ---- the scanner on small crates -----------------------------------------------------------

/// Stands in for a volatile FrankenSim crate.
const VOLATILE_CRATE: &str = r"
pub struct Body { pub m: f64 }
pub enum Fault { A }
pub trait Step { fn step(&self); }
pub mod deep { pub struct Inner; }
pub fn free() -> u8 { 0 }
";

/// Shows the volatile crate in every way an item can.
const LEAKY: &str = r"
pub use fs_mbd::deep::Inner;
pub use fs_mbd::deep as renamed;
pub use fs_mbd::*;
pub extern crate fs_mbd as whole;
mod private {
    pub struct Wrapped(pub fs_mbd::Body);
    pub struct Unreachable(pub fs_mbd::Body);
}
pub use private::Wrapped;
pub struct Field { pub body: fs_mbd::Body }
pub enum Variant { Hit(fs_mbd::Body), Miss { why: fs_mbd::Fault } }
pub type Alias = Option<fs_mbd::Body>;
pub const CONSTANT: fn(&fs_mbd::Body) = |_| {};
use fs_mbd::Body as Hidden;
pub fn through_private_import() -> Hidden { Hidden { m: 0.0 } }
pub struct Clean { body: fs_mbd::Body }
impl Clean {
    pub fn argument(&self, _: &fs_mbd::Body) {}
    pub fn nested(&self) -> Result<Vec<fs_mbd::Body>, ()> { Err(()) }
    pub fn bound<T: fs_mbd::Step>(&self, _: T) {}
    pub fn opaque(&self) -> impl fs_mbd::Step + 'static { S }
    pub fn dynamic(&self) -> Box<dyn fs_mbd::Step> { Box::new(S) }
    pub fn fine(&self) -> f64 { self.body.m }
    fn private(&self) -> fs_mbd::Body { fs_mbd::Body { m: self.body.m } }
    pub fn uses_private(&self) -> f64 { self.private().m }
}
struct S;
impl fs_mbd::Step for S { fn step(&self) {} }
impl From<fs_mbd::Fault> for Clean {
    fn from(_: fs_mbd::Fault) -> Self { Clean { body: fs_mbd::Body { m: 0.0 } } }
}
impl Iterator for Clean {
    type Item = fs_mbd::Body;
    fn next(&mut self) -> Option<Self::Item> { None }
}
pub trait Probe { fn probe(&self) -> fs_mbd::Body; }
";

/// Uses the volatile crate only behind its own types.
const SEALED: &str = r"
pub struct Clean { body: fs_mbd::Body }
impl Clean {
    #[must_use] pub fn new(m: f64) -> Self { Clean { body: fs_mbd::Body { m } } }
    #[must_use] pub fn mass(&self) -> f64 { self.body.m }
}
pub trait Step { fn step(&self); }
impl Step for Clean { fn step(&self) { fs_mbd::Step::step(&S) } }
struct S;
impl fs_mbd::Step for S { fn step(&self) { let _ = fs_mbd::free(); } }
";

fn run(command: &mut Command) {
    let out = command.output().expect("start the toolchain");
    assert!(
        out.status.success(),
        "{command:?}: {}",
        String::from_utf8_lossy(&out.stderr)
    );
}

fn document_small_crate(name: &str, source: &str) -> String {
    let dir = Path::new(env!("CARGO_TARGET_TMPDIR")).join(format!("public-api-{name}"));
    fs::create_dir_all(&dir).expect("scratch directory");
    let (dep, lib) = (dir.join("fs_mbd.rs"), dir.join(format!("{name}.rs")));
    fs::write(&dep, VOLATILE_CRATE).expect("write");
    fs::write(&lib, source).expect("write");
    let meta = dir.join("libfs_mbd.rmeta");
    // The working directory selects the toolchain of `rust-toolchain.toml`.
    run(Command::new("rustc")
        .current_dir(repo_root())
        .args(["--edition=2024", "--crate-type=lib", "--crate-name=fs_mbd"])
        .arg("--emit=metadata")
        .arg("-o")
        .arg(&meta)
        .arg(&dep));
    run(Command::new("rustdoc")
        .current_dir(repo_root())
        .args(["--edition=2024", "--crate-type=lib", "--crate-name"])
        .arg(name)
        .args(["-Zunstable-options", "--output-format=json", "--extern"])
        .arg(format!("fs_mbd={}", meta.display()))
        .arg("-o")
        .arg(&dir)
        .arg(&lib));
    fs::read_to_string(dir.join(format!("{name}.json"))).expect("rustdoc JSON")
}

fn only_fs_mbd() -> BTreeSet<String> {
    BTreeSet::from(["fs_mbd".to_owned()])
}

#[test]
fn scanner_finds_every_kind_of_leak() {
    let found = volatile_mentions(&document_small_crate("leaky", LEAKY), &only_fs_mbd());
    let items: BTreeSet<&str> = found
        .iter()
        .filter_map(|line| line.split(": names").next())
        .collect();
    let expected = BTreeSet::from([
        "leaky::Inner",
        "leaky::renamed",
        "leaky::fs_mbd",
        "leaky::whole",
        "leaky::Wrapped::0",
        "leaky::Field::body",
        "leaky::Variant::Hit::0",
        "leaky::Variant::Miss::why",
        "leaky::Alias",
        "leaky::CONSTANT",
        "leaky::through_private_import",
        "leaky::Clean::argument",
        "leaky::Clean::nested",
        "leaky::Clean::bound",
        "leaky::Clean::opaque",
        "leaky::Clean::dynamic",
        // `impl From<fs_mbd::Fault> for Clean` and its method.
        "leaky::Clean",
        "leaky::Clean::from",
        "leaky::Clean::Item",
        "leaky::Probe::probe",
    ]);
    assert_eq!(items, expected, "{found:#?}");
}

#[test]
fn scanner_accepts_a_sealed_crate() {
    let document = document_small_crate("sealed", SEALED);
    assert_eq!(
        volatile_mentions(&document, &only_fs_mbd()),
        BTreeSet::new()
    );
}

// ---- the airlock itself ----------------------------------------------------------------------

#[test]
#[ignore = "compiles the airlock's dependencies; run by scripts/e2e/suite_deps_rules.sh, clean and with plant B"]
fn airlock_public_api_names_no_volatile_crate() {
    let root = env::var_os("FROB_PUBLIC_API_ROOT").map_or_else(repo_root, PathBuf::from);
    let target = env::var_os("FROB_PUBLIC_API_TARGET").map_or_else(
        || Path::new(env!("CARGO_TARGET_TMPDIR")).join("public-api"),
        PathBuf::from,
    );
    run(Command::new("cargo")
        .current_dir(&root)
        .args(["rustdoc", "--locked", "--offline", "-p", "frob-fsim"])
        .args(["--lib", "--", "-Zunstable-options", "--output-format=json"])
        .env("CARGO_TARGET_DIR", &target)
        .env("CARGO_BUILD_BUILD_DIR", &target));
    let document =
        fs::read_to_string(target.join("doc/frob_fsim.json")).expect("rustdoc JSON of frob-fsim");
    let found = volatile_mentions(&document, &volatile_crates(&root));
    assert!(
        found.is_empty(),
        "INV-SUITE-01: the public API of `frob-fsim` names volatile FrankenSim crates:\n{}",
        found.into_iter().collect::<Vec<_>>().join("\n")
    );
}
