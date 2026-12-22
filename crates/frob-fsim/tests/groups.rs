#![forbid(unsafe_code)]

//! Airlock feature-group, `BUILT_WITH`, `FROB-REF-790`, stub, `conformance`
//! isolation, and public-API hygiene tests (`N33a-11`).

use std::collections::btree_map::Entry;
use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::path::{Path, PathBuf};

use frob_core::refusal::{RefusalCode, RetryPolicy};
use frob_core::registry::refusals::RefusalRegistry;
use frob_core::registry::toml::{self, Table, Value};
use frob_fsim::{
    BUILT_WITH, EXIT_CLASS_GROUP_ABSENT, GROUP_REGISTRY, Group, GroupAbsent,
    REFUSAL_CODE_GROUP_ABSENT, built_with_names, group_descriptor, require,
};

fn crate_dir() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
}

fn workspace_root() -> PathBuf {
    crate_dir()
        .parent()
        .and_then(Path::parent)
        .expect("crates/frob-fsim must sit two levels below workspace root")
        .to_path_buf()
}

fn parse_toml_file(path: &Path) -> Table {
    let bytes = fs::read(path).unwrap_or_else(|e| panic!("failed reading {}: {e}", path.display()));
    toml::parse(&bytes).unwrap_or_else(|e| panic!("failed parsing {}: {e}", path.display()))
}

fn str_list(tbl: &Table, key: &str) -> Vec<String> {
    tbl.get(key)
        .and_then(Value::as_array)
        .unwrap_or_else(|| panic!("missing array `{key}`"))
        .iter()
        .map(|sp| {
            sp.value
                .as_str()
                .unwrap_or_else(|| panic!("non-string entry in `{key}`"))
                .to_owned()
        })
        .collect()
}

#[derive(Debug, Default)]
struct CargoDepSpec {
    optional: bool,
    features: Vec<String>,
}

#[derive(Debug, Default)]
struct ParsedCargoManifest {
    package_name: String,
    normal_frob_fsim: Option<CargoDepSpec>,
    any_frob_fsim_features: BTreeSet<String>,
    normal_deps: BTreeMap<String, CargoDepSpec>,
    features: BTreeMap<String, Vec<String>>,
}

fn strip_toml_comment(line: &str) -> &str {
    let (mut in_dq, mut in_sq, mut esc) = (false, false, false);
    for (i, b) in line.bytes().enumerate() {
        if esc {
            esc = false;
            continue;
        }
        if in_dq {
            if b == b'\\' {
                esc = true;
            } else if b == b'"' {
                in_dq = false;
            }
        } else if in_sq {
            if b == b'\'' {
                in_sq = false;
            }
        } else if b == b'"' {
            in_dq = true;
        } else if b == b'\'' {
            in_sq = true;
        } else if b == b'#' {
            return &line[..i];
        }
    }
    line
}

fn parse_string_array(raw: &str) -> Vec<String> {
    let mut out = Vec::new();
    let bytes = raw.as_bytes();
    let mut i = 0usize;
    while i < bytes.len() {
        if bytes[i] == b'"' || bytes[i] == b'\'' {
            let q = bytes[i];
            i += 1;
            let start = i;
            while i < bytes.len() && bytes[i] != q {
                if bytes[i] == b'\\' && q == b'"' && i + 1 < bytes.len() {
                    i += 2;
                    continue;
                }
                i += 1;
            }
            out.push(raw[start..i].to_owned());
            if i < bytes.len() {
                i += 1;
            }
            continue;
        }
        i += 1;
    }
    out
}

fn parse_inline_dep_spec(val: &str) -> CargoDepSpec {
    let mut spec = CargoDepSpec::default();
    let inner = val
        .trim()
        .strip_prefix('{')
        .and_then(|s| s.strip_suffix('}'))
        .unwrap_or(val);
    if let Some(pos) = inner.find("features")
        && let Some(eq) = inner[pos..].find('=')
        && let Some(lb) = inner[pos + eq..].find('[')
        && let Some(rb) = inner[pos + eq + lb..].find(']')
    {
        spec.features = parse_string_array(&inner[pos + eq + lb..=pos + eq + lb + rb]);
    }
    if let Some(pos) = inner.find("optional")
        && let Some(eq) = inner[pos..].find('=')
    {
        let after = inner[pos + eq + 1..].trim_start();
        if after.starts_with("true") {
            spec.optional = true;
        }
    }
    spec
}

fn bracket_balance(line: &str) -> (isize, isize) {
    let (mut braces, mut brackets) = (0isize, 0isize);
    let (mut in_dq, mut in_sq, mut esc) = (false, false, false);
    for b in line.bytes() {
        if esc {
            esc = false;
            continue;
        }
        if in_dq {
            if b == b'\\' {
                esc = true;
            } else if b == b'"' {
                in_dq = false;
            }
        } else if in_sq {
            if b == b'\'' {
                in_sq = false;
            }
        } else {
            match b {
                b'"' => in_dq = true,
                b'\'' => in_sq = true,
                b'{' => braces += 1,
                b'}' => braces -= 1,
                b'[' => brackets += 1,
                b']' => brackets -= 1,
                _ => {}
            }
        }
    }
    (braces, brackets)
}

fn parse_inline_package_name(val: &str) -> Option<String> {
    let pos = val.find("package")?;
    let after = &val[pos + "package".len()..];
    let eq = after.find('=')?;
    parse_string_array(&after[eq + 1..]).into_iter().next()
}

fn apply_manifest_assignment(out: &mut ParsedCargoManifest, section: &str, key: &str, val: &str) {
    match section {
        "[package]" => {
            if key == "name" {
                out.package_name = val.trim_matches('"').trim_matches('\'').to_owned();
            }
        }
        "[features]" => {
            out.features.insert(key.to_owned(), parse_string_array(val));
        }
        "[dependencies]" | "[dev-dependencies]" | "[build-dependencies]" => {
            let pkg_name = parse_inline_package_name(val).unwrap_or_else(|| key.to_owned());
            let spec = parse_inline_dep_spec(val);
            if pkg_name == "frob-fsim" {
                for f in &spec.features {
                    out.any_frob_fsim_features.insert(f.clone());
                }
                if section == "[dependencies]" {
                    out.normal_frob_fsim = Some(CargoDepSpec {
                        optional: spec.optional,
                        features: spec.features.clone(),
                    });
                }
            }
            if section == "[dependencies]" {
                out.normal_deps.insert(key.to_owned(), spec);
            }
        }
        "[dependencies.frob-fsim]"
        | "[dev-dependencies.frob-fsim]"
        | "[build-dependencies.frob-fsim]" => {
            let is_normal = section == "[dependencies.frob-fsim]";
            if key == "features" {
                let fs = parse_string_array(val);
                for f in &fs {
                    out.any_frob_fsim_features.insert(f.clone());
                }
                if is_normal {
                    out.normal_frob_fsim
                        .get_or_insert_with(CargoDepSpec::default)
                        .features
                        .extend(fs.iter().cloned());
                    out.normal_deps
                        .entry("frob-fsim".to_owned())
                        .or_default()
                        .features
                        .extend(fs);
                }
            } else if key == "optional" && is_normal {
                let opt = val == "true";
                out.normal_frob_fsim
                    .get_or_insert_with(CargoDepSpec::default)
                    .optional = opt;
                out.normal_deps
                    .entry("frob-fsim".to_owned())
                    .or_default()
                    .optional = opt;
            }
        }
        _ => {
            if let Some(dep_name) = section
                .strip_prefix("[dependencies.")
                .and_then(|s| s.strip_suffix(']'))
            {
                let entry = out.normal_deps.entry(dep_name.to_owned()).or_default();
                if key == "features" {
                    entry.features.extend(parse_string_array(val));
                } else if key == "optional" {
                    entry.optional = val == "true";
                }
            } else if section.ends_with(".dependencies]") {
                let pkg_name = parse_inline_package_name(val).unwrap_or_else(|| key.to_owned());
                if pkg_name == "frob-fsim" {
                    let spec = parse_inline_dep_spec(val);
                    for f in &spec.features {
                        out.any_frob_fsim_features.insert(f.clone());
                    }
                }
            }
        }
    }
}

/// Minimal Cargo manifest reader that tolerates Cargo's full TOML syntax
/// (such as `version.workspace = true` dotted keys and multi-line arrays/inline tables)
/// while extracting `[package].name`, dependency feature lists, and `[features]` tables.
fn parse_cargo_manifest_str(content: &str) -> ParsedCargoManifest {
    let mut out = ParsedCargoManifest::default();
    let mut section = String::new();
    let mut pending: Option<(String, String, isize, isize)> = None;

    for raw_line in content.lines() {
        let line = strip_toml_comment(raw_line).trim();
        if line.is_empty() {
            continue;
        }
        if let Some((key, mut buf, mut braces, mut brackets)) = pending.take() {
            buf.push(' ');
            buf.push_str(line);
            let (db, dk) = bracket_balance(line);
            braces += db;
            brackets += dk;
            if braces <= 0 && brackets <= 0 {
                apply_manifest_assignment(&mut out, &section, &key, &buf);
            } else {
                pending = Some((key, buf, braces, brackets));
            }
            continue;
        }
        if line.starts_with('[') && line.ends_with(']') {
            section = line.to_owned();
            continue;
        }
        let Some((k_raw, v_raw)) = line.split_once('=') else {
            continue;
        };
        let key = k_raw.trim().trim_matches('"').trim_matches('\'');
        let val = v_raw.trim();
        let (braces, brackets) = bracket_balance(val);
        if braces > 0 || brackets > 0 {
            pending = Some((key.to_owned(), val.to_owned(), braces, brackets));
        } else {
            apply_manifest_assignment(&mut out, &section, key, val);
        }
    }
    if let Some((key, buf, _, _)) = pending {
        apply_manifest_assignment(&mut out, &section, &key, &buf);
    }
    out
}

fn parse_cargo_manifest(path: &Path) -> ParsedCargoManifest {
    let content = fs::read_to_string(path)
        .unwrap_or_else(|e| panic!("failed reading {}: {e}", path.display()));
    parse_cargo_manifest_str(&content)
}

/// Discover every workspace member manifest declared in root `Cargo.toml` `[workspace].members`,
/// including both `crates/*` globs and explicit members such as `surface/frob-mcp`.
fn workspace_member_manifests(root: &Path) -> Vec<PathBuf> {
    let root_toml = fs::read_to_string(root.join("Cargo.toml"))
        .expect("workspace root Cargo.toml must be readable");
    let mut section = String::new();
    let mut members_buf = String::new();
    let mut capturing = false;
    for raw_line in root_toml.lines() {
        let line = strip_toml_comment(raw_line).trim();
        if line.is_empty() {
            continue;
        }
        if capturing {
            members_buf.push(' ');
            members_buf.push_str(line);
            if line.contains(']') {
                break;
            }
            continue;
        }
        if line.starts_with('[') && line.ends_with(']') {
            section = line.to_owned();
            continue;
        }
        if section == "[workspace]"
            && let Some((k, v)) = line.split_once('=')
            && k.trim() == "members"
        {
            members_buf.push_str(v.trim());
            if !v.contains(']') {
                capturing = true;
            } else {
                break;
            }
        }
    }

    let mut manifests = Vec::new();
    for member in parse_string_array(&members_buf) {
        if let Some(prefix) = member.strip_suffix("/*") {
            let dir = root.join(prefix);
            for entry in fs::read_dir(&dir).expect("read workspace member dir") {
                let manifest = entry.expect("dir entry").path().join("Cargo.toml");
                if manifest.is_file() {
                    manifests.push(manifest);
                }
            }
        } else {
            let manifest = root.join(&member).join("Cargo.toml");
            assert!(
                manifest.is_file(),
                "workspace member `{member}` missing Cargo.toml at {}",
                manifest.display()
            );
            manifests.push(manifest);
        }
    }
    manifests.sort();
    manifests.dedup();
    manifests
}

fn manifest_enables_frob_fsim_feature(
    manifest: &ParsedCargoManifest,
    target_feature: &str,
) -> bool {
    if manifest.any_frob_fsim_features.contains(target_feature) {
        return true;
    }
    let needle_direct = format!("frob-fsim/{target_feature}");
    let needle_weak = format!("frob-fsim?/{target_feature}");
    manifest.features.values().any(|items| {
        items
            .iter()
            .any(|x| x == &needle_direct || x == &needle_weak)
    })
}

fn manifest_enables_feature_in_default(
    manifest: &ParsedCargoManifest,
    target_feature: &str,
) -> bool {
    if let Some(spec) = &manifest.normal_frob_fsim
        && !spec.optional
        && spec.features.iter().any(|f| f == target_feature)
    {
        return true;
    }

    let needle_direct = format!("frob-fsim/{target_feature}");
    let needle_weak = format!("frob-fsim?/{target_feature}");
    let opt_fsim_has_target = manifest
        .normal_frob_fsim
        .as_ref()
        .is_some_and(|spec| spec.optional && spec.features.iter().any(|f| f == target_feature));
    let mut visited = BTreeSet::new();
    let mut stack: Vec<String> = manifest
        .features
        .get("default")
        .cloned()
        .unwrap_or_default();
    while let Some(item) = stack.pop() {
        if item == needle_direct
            || item == needle_weak
            || (manifest.package_name == "frob-fsim" && item == target_feature)
            || (opt_fsim_has_target && (item == "dep:frob-fsim" || item == "frob-fsim"))
        {
            return true;
        }
        if visited.insert(item.clone())
            && let Some(sub) = manifest.features.get(&item)
        {
            stack.extend(sub.iter().cloned());
        }
    }
    false
}

/// Check whether `pkg` activates `frob-fsim/<target_feature>` under default features,
/// including cross-crate transitive default feature edges across workspace members.
fn workspace_default_enables_frob_fsim_feature(
    pkg: &str,
    manifests: &BTreeMap<String, ParsedCargoManifest>,
    target_feature: &str,
) -> bool {
    let mut visited_feats: BTreeSet<(String, String)> = BTreeSet::new();
    let mut visited_pkgs: BTreeSet<String> = BTreeSet::new();
    let mut queue: Vec<(String, String)> = Vec::new();
    let mut pkg_queue: Vec<String> = vec![pkg.to_owned()];

    while !pkg_queue.is_empty() || !queue.is_empty() {
        while let Some(cur_pkg) = pkg_queue.pop() {
            if !visited_pkgs.insert(cur_pkg.clone()) {
                continue;
            }
            let Some(m) = manifests.get(&cur_pkg) else {
                continue;
            };
            if manifest_enables_feature_in_default(m, target_feature) {
                return true;
            }
            queue.push((cur_pkg.clone(), "default".to_owned()));
            for (dep, spec) in &m.normal_deps {
                if !spec.optional {
                    if dep == "frob-fsim" && spec.features.iter().any(|f| f == target_feature) {
                        return true;
                    }
                    if manifests.contains_key(dep) {
                        pkg_queue.push(dep.clone());
                        for feat in &spec.features {
                            queue.push((dep.clone(), feat.clone()));
                        }
                    }
                }
            }
        }
        if let Some((cur_pkg, feat)) = queue.pop() {
            if !visited_feats.insert((cur_pkg.clone(), feat.clone())) {
                continue;
            }
            if cur_pkg == "frob-fsim" && feat == target_feature {
                return true;
            }
            let Some(m) = manifests.get(&cur_pkg) else {
                continue;
            };
            let Some(items) = m.features.get(&feat) else {
                continue;
            };
            for item in items {
                if let Some(dep) = item.strip_prefix("dep:") {
                    if let Some(spec) = m.normal_deps.get(dep) {
                        if dep == "frob-fsim" && spec.features.iter().any(|f| f == target_feature) {
                            return true;
                        }
                        if manifests.contains_key(dep) {
                            pkg_queue.push(dep.to_owned());
                            for df in &spec.features {
                                queue.push((dep.to_owned(), df.clone()));
                            }
                        }
                    }
                } else if let Some((dep_raw, dep_feat)) = item.split_once('/') {
                    let dep = dep_raw.trim_end_matches('?');
                    if dep == "frob-fsim" && dep_feat == target_feature {
                        return true;
                    }
                    if manifests.contains_key(dep) {
                        queue.push((dep.to_owned(), dep_feat.to_owned()));
                    }
                } else {
                    if m.features.contains_key(item) {
                        queue.push((cur_pkg.clone(), item.clone()));
                    }
                    if let Some(spec) = m.normal_deps.get(item) {
                        if item == "frob-fsim" && spec.features.iter().any(|f| f == target_feature)
                        {
                            return true;
                        }
                        if manifests.contains_key(item) {
                            pkg_queue.push(item.clone());
                            for df in &spec.features {
                                queue.push((item.clone(), df.clone()));
                            }
                        }
                    }
                }
            }
        }
    }
    false
}

#[test]
#[cfg(all(
    feature = "referee",
    feature = "geometry",
    feature = "ledger",
    not(feature = "optimize"),
    not(feature = "stats"),
    not(feature = "spectral"),
    not(feature = "actuation"),
    not(feature = "structure"),
    not(feature = "multiphysics")
))]
fn built_with_default_is_three() {
    assert_eq!(
        BUILT_WITH,
        &[Group::Referee, Group::Geometry, Group::Ledger],
        "default build must compile exactly [Referee, Geometry, Ledger]"
    );
}

#[test]
#[cfg(all(
    feature = "mode-inproc",
    not(feature = "referee"),
    not(feature = "geometry"),
    not(feature = "ledger"),
    not(feature = "optimize"),
    not(feature = "stats"),
    not(feature = "spectral"),
    not(feature = "actuation"),
    not(feature = "structure"),
    not(feature = "multiphysics")
))]
fn built_with_none_is_empty() {
    assert!(
        BUILT_WITH.is_empty(),
        "--no-default-features --features mode-inproc must have empty BUILT_WITH, got {BUILT_WITH:?}"
    );
}

#[test]
fn built_with_matches_enabled_features() {
    let mut expected = Vec::new();
    if cfg!(feature = "referee") {
        expected.push(Group::Referee);
    }
    if cfg!(feature = "geometry") {
        expected.push(Group::Geometry);
    }
    if cfg!(feature = "ledger") {
        expected.push(Group::Ledger);
    }
    if cfg!(feature = "optimize") {
        expected.push(Group::Optimize);
    }
    if cfg!(feature = "stats") {
        expected.push(Group::Stats);
    }
    if cfg!(feature = "spectral") {
        expected.push(Group::Spectral);
    }
    if cfg!(feature = "actuation") {
        expected.push(Group::Actuation);
    }
    if cfg!(feature = "structure") {
        expected.push(Group::Structure);
    }
    if cfg!(feature = "multiphysics") {
        expected.push(Group::Multiphysics);
    }
    assert_eq!(
        BUILT_WITH,
        expected.as_slice(),
        "BUILT_WITH must equal the exact enabled runtime feature groups"
    );
    for &g in Group::ALL {
        assert_eq!(g.is_compiled(), expected.contains(&g));
    }
}

#[test]
fn every_group_feature_implies_inproc() {
    let manifest = parse_toml_file(&crate_dir().join("Cargo.toml"));
    let features = manifest
        .get("features")
        .and_then(Value::as_table)
        .expect("Cargo.toml must declare [features]");

    let default_items = str_list(features, "default");
    assert_eq!(
        default_items,
        vec!["referee", "geometry", "ledger", "mode-inproc"],
        "default feature set must be [referee, geometry, ledger, mode-inproc]"
    );

    let mode_remote_items = str_list(features, "mode-remote");
    let all_group_names: BTreeSet<&str> = GROUP_REGISTRY.iter().map(|d| d.name).collect();
    for item in &mode_remote_items {
        assert!(
            !all_group_names.contains(item.as_str()),
            "mode-remote must enable no group feature, found `{item}`"
        );
    }

    for desc in GROUP_REGISTRY {
        let items = str_list(features, desc.name);
        assert!(
            items.iter().any(|x| x == "mode-inproc"),
            "group feature `{}` must imply `mode-inproc`, got {items:?}",
            desc.name
        );
        for &krate in desc.crates {
            let expected_dep = format!("dep:{krate}");
            assert!(
                items.iter().any(|x| x == &expected_dep),
                "group feature `{}` must enable `{expected_dep}`, got {items:?}",
                desc.name
            );
        }
        for item in &items {
            if let Some(dep_crate) = item.strip_prefix("dep:") {
                let shared_referee_scene =
                    desc.name == "referee" && matches!(dep_crate, "fs-io" | "fs-query");
                assert!(
                    desc.crates.contains(&dep_crate) || shared_referee_scene,
                    "group feature `{}` in Cargo.toml enables undocumented crate `{dep_crate}`",
                    desc.name
                );
            }
        }
    }
}

#[test]
fn require_present_ok() {
    assert!(require(&[]).is_ok());
    assert!(require(BUILT_WITH).is_ok());
    for &group in BUILT_WITH {
        assert!(
            require(&[group]).is_ok(),
            "require(&[{group:?}]) must succeed when group is compiled in"
        );
    }
}

#[test]
fn require_absent_refuses_790() {
    let reg = RefusalRegistry::load().expect("registries/refusals.toml must load cleanly");
    assert_eq!(
        reg.exit_for(REFUSAL_CODE_GROUP_ABSENT),
        Ok(EXIT_CLASS_GROUP_ABSENT),
        "FROB-REF-790 must map to exit class 5 in registries/refusals.toml"
    );

    let missing = if !Group::Stats.is_compiled() {
        Group::Stats
    } else if let Some(&g) = Group::ALL.iter().find(|g| !g.is_compiled()) {
        g
    } else {
        // Every group enabled (--all-features): still verify GroupAbsent::into_refusal directly.
        let r = GroupAbsent::new(Group::Stats).into_refusal();
        assert_eq!(r.code, RefusalCode::FrobRef790);
        assert_eq!(r.pointer, "foundation/stats/compiled");
        assert_eq!(r.required, "stats");
        assert_eq!(r.observed, built_with_names());
        assert_eq!(r.retry, RetryPolicy::AfterChange);
        return;
    };

    let err =
        require(&[missing]).expect_err("require on absent group must refuse with FROB-REF-790");
    assert_eq!(err.code, RefusalCode::FrobRef790);
    assert_eq!(
        err.pointer,
        format!("foundation/{}/compiled", missing.as_str())
    );
    assert_eq!(err.required, missing.as_str());
    assert_eq!(err.observed, built_with_names());
    assert_eq!(err.retry, RetryPolicy::AfterChange);
    assert_eq!(EXIT_CLASS_GROUP_ABSENT, 5);
    assert_eq!(err, GroupAbsent::new(missing).into_refusal());
}

#[test]
fn group_absent_stub_returns_typed_error() {
    #[cfg(not(feature = "stats"))]
    {
        assert_eq!(
            frob_fsim::stats::available(),
            Err(GroupAbsent {
                group: Group::Stats
            })
        );
        assert_eq!(
            frob_fsim::stats::new_uncertainty(),
            Err(GroupAbsent {
                group: Group::Stats
            })
        );
        assert_eq!(
            frob_fsim::stats::new_value_of_information(),
            Err(GroupAbsent {
                group: Group::Stats
            })
        );
        assert_eq!(
            frob_fsim::stats::new_surrogate(),
            Err(GroupAbsent {
                group: Group::Stats
            })
        );
        assert_eq!(
            frob_fsim::stats::new_assimilation(),
            Err(GroupAbsent {
                group: Group::Stats
            })
        );
    }

    #[cfg(not(feature = "spectral"))]
    {
        assert_eq!(
            frob_fsim::spectral::new_spectral(),
            Err(GroupAbsent {
                group: Group::Spectral
            })
        );
    }

    #[cfg(not(feature = "actuation"))]
    {
        assert_eq!(
            frob_fsim::actuation::new_magnetics(),
            Err(GroupAbsent {
                group: Group::Actuation
            })
        );
        assert_eq!(
            frob_fsim::actuation::new_thermal_network(),
            Err(GroupAbsent {
                group: Group::Actuation
            })
        );
        assert_eq!(
            frob_fsim::actuation::new_current_loop(),
            Err(GroupAbsent {
                group: Group::Actuation
            })
        );
        assert_eq!(
            frob_fsim::actuation::new_port_hamiltonian(),
            Err(GroupAbsent {
                group: Group::Actuation
            })
        );
    }

    #[cfg(not(feature = "structure"))]
    {
        assert_eq!(
            frob_fsim::structure::new_structural_opt(),
            Err(GroupAbsent {
                group: Group::Structure
            })
        );
        assert_eq!(
            frob_fsim::structure::new_tolerance_allocation(),
            Err(GroupAbsent {
                group: Group::Structure
            })
        );
        assert_eq!(
            frob_fsim::structure::new_as_built(),
            Err(GroupAbsent {
                group: Group::Structure
            })
        );
        assert_eq!(
            frob_fsim::structure::new_fabrication_rules(),
            Err(GroupAbsent {
                group: Group::Structure
            })
        );
    }

    #[cfg(not(feature = "multiphysics"))]
    {
        assert_eq!(
            frob_fsim::multiphysics::new_fluid_island(),
            Err(GroupAbsent {
                group: Group::Multiphysics
            })
        );
        assert_eq!(
            frob_fsim::multiphysics::new_coupled_island(),
            Err(GroupAbsent {
                group: Group::Multiphysics
            })
        );
    }

    #[cfg(not(feature = "optimize"))]
    {
        assert_eq!(
            frob_fsim::optimize::new_optimizer(),
            Err(GroupAbsent {
                group: Group::Optimize
            })
        );
        assert_eq!(
            frob_fsim::optimize::new_archive(),
            Err(GroupAbsent {
                group: Group::Optimize
            })
        );
    }

    #[cfg(not(any(feature = "optimize", feature = "optimize-race")))]
    {
        assert_eq!(
            frob_fsim::optimize::new_racing(),
            Err(GroupAbsent {
                group: Group::Optimize
            })
        );
    }

    #[cfg(not(feature = "referee"))]
    {
        assert_eq!(
            frob_fsim::referee::new_referee_dynamics(),
            Err(GroupAbsent {
                group: Group::Referee
            })
        );
        assert_eq!(
            frob_fsim::referee::new_referee_contact(),
            Err(GroupAbsent {
                group: Group::Referee
            })
        );
        assert_eq!(
            frob_fsim::referee::new_integrator(),
            Err(GroupAbsent {
                group: Group::Referee
            })
        );
        assert_eq!(
            frob_fsim::referee::new_port_system(),
            Err(GroupAbsent {
                group: Group::Referee
            })
        );
    }

    #[cfg(not(feature = "geometry"))]
    {
        assert_eq!(
            frob_fsim::geometry::new_geometry_kernel(),
            Err(GroupAbsent {
                group: Group::Geometry
            })
        );
        assert_eq!(
            frob_fsim::geometry::new_scene_query(),
            Err(GroupAbsent {
                group: Group::Geometry
            })
        );
        assert_eq!(
            frob_fsim::geometry::new_mesh_exchange(),
            Err(GroupAbsent {
                group: Group::Geometry
            })
        );
    }

    #[cfg(not(feature = "ledger"))]
    {
        assert_eq!(
            frob_fsim::ledger::new_ledger(),
            Err(GroupAbsent {
                group: Group::Ledger
            })
        );
        assert_eq!(
            frob_fsim::ledger::new_session(),
            Err(GroupAbsent {
                group: Group::Ledger
            })
        );
        assert_eq!(
            frob_fsim::ledger::new_recompute(),
            Err(GroupAbsent {
                group: Group::Ledger
            })
        );
    }

    // Verify no group stub module source names any `fs_*` / `fs-*` FrankenSim crate.
    for group in Group::ALL {
        let mod_path = crate_dir().join("src").join(group.as_str()).join("mod.rs");
        let src = fs::read_to_string(&mod_path).expect("group mod.rs must exist");
        for desc in GROUP_REGISTRY {
            for &krate in desc.crates {
                let rust_ident = krate.replace('-', "_");
                assert!(
                    !src.contains(&format!("{rust_ident}::")) && !src.contains(krate),
                    "stub/skeleton `{}` must not name FrankenSim crate `{krate}`",
                    mod_path.display()
                );
            }
        }
    }
}

#[test]
fn require_reports_first_absent_in_declared_order() {
    let absent: Vec<Group> = Group::ALL
        .iter()
        .copied()
        .filter(|g| !g.is_compiled())
        .collect();
    if absent.len() >= 2 {
        let first = absent[0];
        let second = absent[1];
        let err_ab = require(&[first, second]).expect_err("expected refusal");
        assert_eq!(err_ab.code, RefusalCode::FrobRef790);
        assert_eq!(err_ab.required, first.as_str());
        assert_eq!(err_ab.pointer, first.compiled_pointer());

        let err_ba = require(&[second, first]).expect_err("expected refusal");
        assert_eq!(err_ba.code, RefusalCode::FrobRef790);
        assert_eq!(err_ba.required, second.as_str());
        assert_eq!(err_ba.pointer, second.compiled_pointer());
    }

    #[cfg(all(not(feature = "stats"), not(feature = "spectral")))]
    {
        let err = require(&[Group::Stats, Group::Spectral]).expect_err("expected refusal");
        assert_eq!(err.code, RefusalCode::FrobRef790);
        assert_eq!(err.required, "stats");
        assert_eq!(err.pointer, "foundation/stats/compiled");
    }
}

#[test]
fn group_records_match_manifest() {
    let manifest = parse_toml_file(&crate_dir().join("Cargo.toml"));
    let contract = parse_toml_file(&crate_dir().join("contract.toml"));

    let m_feats = manifest
        .get("features")
        .and_then(Value::as_table)
        .expect("Cargo.toml must have [features]");
    let c_feats = contract
        .get("features")
        .and_then(Value::as_table)
        .expect("contract.toml must have [features]");

    let non_group: BTreeSet<&str> = ["default", "mode-inproc", "mode-remote", "conformance"]
        .into_iter()
        .collect();
    let manifest_group_keys: BTreeSet<String> = m_feats
        .iter()
        .map(|(k, _)| k.clone())
        .filter(|k| !non_group.contains(k.as_str()))
        .collect();
    let contract_group_keys: BTreeSet<String> = c_feats.iter().map(|(k, _)| k.clone()).collect();
    let registry_keys: BTreeSet<String> =
        GROUP_REGISTRY.iter().map(|d| d.name.to_owned()).collect();

    assert_eq!(
        manifest_group_keys, contract_group_keys,
        "Cargo.toml group features (less mode/conformance) must equal contract.toml [features]"
    );
    assert_eq!(
        contract_group_keys, registry_keys,
        "contract.toml [features] must equal GROUP_REGISTRY"
    );

    // Ten primary groups (excluding sub-feature `optimize-race`).
    let primary_count = GROUP_REGISTRY
        .iter()
        .filter(|d| d.parent_group.is_none())
        .count();
    assert_eq!(primary_count, 10, "expected ten primary airlock groups");

    // Cross-check every record's fields between contract.toml and GROUP_REGISTRY.
    for desc in GROUP_REGISTRY {
        let rec = c_feats
            .get(desc.name)
            .and_then(Value::as_table)
            .unwrap_or_else(|| panic!("contract.toml missing [features.{}]", desc.name));
        assert_eq!(
            rec.get("default").and_then(Value::as_bool),
            Some(desc.default_on),
            "default mismatch for {}",
            desc.name
        );
        assert_eq!(
            rec.get("dev_only").and_then(Value::as_bool),
            Some(desc.dev_only),
            "dev_only mismatch for {}",
            desc.name
        );
        assert_eq!(
            str_list(rec, "crates"),
            desc.crates
                .iter()
                .map(|s| (*s).to_owned())
                .collect::<Vec<_>>(),
            "crates mismatch for {}",
            desc.name
        );
        assert_eq!(
            str_list(rec, "traits"),
            desc.traits
                .iter()
                .map(|s| (*s).to_owned())
                .collect::<Vec<_>>(),
            "traits mismatch for {}",
            desc.name
        );
        assert_eq!(
            str_list(rec, "consumers"),
            desc.consumers
                .iter()
                .map(|s| (*s).to_owned())
                .collect::<Vec<_>>(),
            "consumers mismatch for {}",
            desc.name
        );
        assert_eq!(
            str_list(rec, "test_consumers"),
            desc.test_consumers
                .iter()
                .map(|s| (*s).to_owned())
                .collect::<Vec<_>>(),
            "test_consumers mismatch for {}",
            desc.name
        );
        assert_eq!(
            rec.get("gate").and_then(Value::as_str),
            Some(desc.gate),
            "gate mismatch for {}",
            desc.name
        );
    }
}

#[test]
fn conformance_feature_is_not_a_group() {
    let manifest = parse_toml_file(&crate_dir().join("Cargo.toml"));
    let features = manifest
        .get("features")
        .and_then(Value::as_table)
        .expect("Cargo.toml [features]");

    assert_eq!(
        str_list(features, "conformance"),
        vec!["mode-inproc"],
        "`conformance` feature must list only `mode-inproc`"
    );
    assert!(
        !str_list(features, "default")
            .iter()
            .any(|f| f == "conformance"),
        "`conformance` must be off by default"
    );
    assert!(
        group_descriptor("conformance").is_none(),
        "`conformance` must be absent from GROUP_REGISTRY"
    );
    assert!(
        Group::parse("conformance").is_none(),
        "`conformance` must be absent from Group"
    );

    let contract = parse_toml_file(&crate_dir().join("contract.toml"));
    let c_feats = contract
        .get("features")
        .and_then(Value::as_table)
        .expect("contract.toml [features]");
    for non_group in ["conformance", "mode-inproc", "mode-remote"] {
        assert!(
            c_feats.get(non_group).is_none(),
            "non-group feature `{non_group}` must be absent from contract.toml [features]"
        );
    }

    // Verify `pub mod conformance;` in src/lib.rs is gated on `#[cfg(any(test, feature = "conformance"))]`.
    let lib_src = fs::read_to_string(crate_dir().join("src/lib.rs")).expect("read src/lib.rs");
    let lines: Vec<&str> = lib_src.lines().collect();
    let conf_idx = lines
        .iter()
        .position(|l| l.trim() == "pub mod conformance;")
        .expect("src/lib.rs must declare `pub mod conformance;`");
    assert!(
        conf_idx > 0
            && lines[conf_idx - 1].trim() == "#[cfg(any(test, feature = \"conformance\"))]",
        "pub mod conformance must be gated by #[cfg(any(test, feature = \"conformance\"))]"
    );

    // When `conformance` is enabled with default groups, BUILT_WITH still matches default groups only.
    #[cfg(all(
        feature = "conformance",
        feature = "referee",
        feature = "geometry",
        feature = "ledger",
        not(feature = "optimize"),
        not(feature = "stats"),
        not(feature = "spectral"),
        not(feature = "actuation"),
        not(feature = "structure"),
        not(feature = "multiphysics")
    ))]
    assert_eq!(
        BUILT_WITH,
        &[Group::Referee, Group::Geometry, Group::Ledger],
        "`conformance` must not add any entry to BUILT_WITH"
    );
}

#[test]
fn conformance_enabled_only_by_frob_conformance() {
    let root = workspace_root();
    let manifest_paths = workspace_member_manifests(&root);
    assert!(
        manifest_paths
            .iter()
            .any(|p| p.ends_with("surface/frob-mcp/Cargo.toml")),
        "workspace member scan must include surface/frob-mcp/Cargo.toml"
    );
    for manifest_path in &manifest_paths {
        let manifest = parse_cargo_manifest(manifest_path);
        let pkg = manifest.package_name.as_str();
        if pkg != "frob-conformance" {
            assert!(
                !manifest_enables_frob_fsim_feature(&manifest, "conformance"),
                "workspace crate `{pkg}` ({}) must not enable `frob-fsim/conformance`",
                manifest_path.display()
            );
        }
    }

    // Negative control fixture: planted `frob-verbs` manifest enabling `frob-fsim/conformance` is caught.
    let planted_path = crate_dir().join("tests/fixtures/frob_verbs_enables_conformance/Cargo.toml");
    let planted = parse_cargo_manifest(&planted_path);
    assert!(
        manifest_enables_frob_fsim_feature(&planted, "conformance"),
        "planted fixture `{}` enabling frob-fsim/conformance must be reported",
        planted_path.display()
    );

    // Negative control: multi-line inline table enabling conformance must also be caught.
    let multiline = parse_cargo_manifest_str(
        "[package]\nname = \"frob-verbs\"\n[dependencies]\nfrob-fsim = {\n  path = \"../frob-fsim\",\n  features = [\n    \"referee\",\n    \"conformance\",\n  ],\n}\n",
    );
    assert!(
        manifest_enables_frob_fsim_feature(&multiline, "conformance"),
        "multi-line inline dependency enabling frob-fsim/conformance must be reported"
    );
}

#[derive(Debug, Clone, PartialEq, Eq)]
enum Lexeme {
    Ident(String),
    ColonColon,
    Colon,
    Dot,
    Semi,
    Comma,
    Pound,
    Star,
    Eq,
    Lt,
    Gt,
    LBrace,
    RBrace,
    LParen,
    RParen,
    LBracket,
    RBracket,
    Other,
}

fn lex_rust_lexemes(src: &str) -> Vec<(Lexeme, usize)> {
    let bytes = src.as_bytes();
    let len = bytes.len();
    let mut i = 0usize;
    let mut line = 1usize;
    let mut out = Vec::new();

    while i < len {
        let b = bytes[i];
        if b == b'\n' {
            line += 1;
            i += 1;
            continue;
        }
        if b.is_ascii_whitespace() {
            i += 1;
            continue;
        }
        if b == b'/' && i + 1 < len && bytes[i + 1] == b'/' {
            i += 2;
            while i < len && bytes[i] != b'\n' {
                i += 1;
            }
            continue;
        }
        if b == b'/' && i + 1 < len && bytes[i + 1] == b'*' {
            let mut depth = 1usize;
            i += 2;
            while i < len && depth > 0 {
                if bytes[i] == b'\n' {
                    line += 1;
                    i += 1;
                } else if bytes[i] == b'/' && i + 1 < len && bytes[i + 1] == b'*' {
                    depth += 1;
                    i += 2;
                } else if bytes[i] == b'*' && i + 1 < len && bytes[i + 1] == b'/' {
                    depth -= 1;
                    i += 2;
                } else {
                    i += 1;
                }
            }
            continue;
        }
        let raw_prefix = if b == b'r' {
            Some(i + 1)
        } else if (b == b'b' || b == b'c') && i + 1 < len && bytes[i + 1] == b'r' {
            Some(i + 2)
        } else {
            None
        };
        if let Some(mut j) = raw_prefix {
            let mut hashes = 0usize;
            while j < len && bytes[j] == b'#' {
                hashes += 1;
                j += 1;
            }
            if j < len && bytes[j] == b'"' {
                i = j + 1;
                while i < len {
                    if bytes[i] == b'\n' {
                        line += 1;
                    }
                    if bytes[i] == b'"' {
                        let mut k = 0usize;
                        while k < hashes && i + 1 + k < len && bytes[i + 1 + k] == b'#' {
                            k += 1;
                        }
                        if k == hashes {
                            i += 1 + hashes;
                            break;
                        }
                    }
                    i += 1;
                }
                out.push((Lexeme::Other, line));
                continue;
            }
        }
        if b == b'"' || ((b == b'b' || b == b'c') && i + 1 < len && bytes[i + 1] == b'"') {
            i += if b == b'"' { 1 } else { 2 };
            while i < len {
                if bytes[i] == b'\\' {
                    i += 2;
                    continue;
                }
                if bytes[i] == b'\n' {
                    line += 1;
                }
                if bytes[i] == b'"' {
                    i += 1;
                    break;
                }
                i += 1;
            }
            out.push((Lexeme::Other, line));
            continue;
        }
        if b == b'b' && i + 1 < len && bytes[i + 1] == b'\'' {
            i += 2;
            while i < len {
                if bytes[i] == b'\\' {
                    i += 2;
                    continue;
                }
                if bytes[i] == b'\'' {
                    i += 1;
                    break;
                }
                i += 1;
            }
            out.push((Lexeme::Other, line));
            continue;
        }
        if b == b'\'' {
            if i + 1 < len && bytes[i + 1] == b'\\' {
                i += 2;
                while i < len {
                    if bytes[i] == b'\\' {
                        i += 2;
                        continue;
                    }
                    if bytes[i] == b'\'' {
                        i += 1;
                        break;
                    }
                    i += 1;
                }
                out.push((Lexeme::Other, line));
                continue;
            }
            if let Some(ch) = src[i + 1..].chars().next() {
                let after_ch = i + 1 + ch.len_utf8();
                if after_ch < len && bytes[after_ch] == b'\'' {
                    i = after_ch + 1;
                    out.push((Lexeme::Other, line));
                    continue;
                }
            }
            i += 1;
            while i < len && (bytes[i].is_ascii_alphanumeric() || bytes[i] == b'_') {
                i += 1;
            }
            out.push((Lexeme::Other, line));
            continue;
        }
        if b == b'r'
            && i + 2 < len
            && bytes[i + 1] == b'#'
            && (bytes[i + 2].is_ascii_alphabetic() || bytes[i + 2] == b'_')
        {
            let start = i + 2;
            i = start + 1;
            while i < len && (bytes[i].is_ascii_alphanumeric() || bytes[i] == b'_') {
                i += 1;
            }
            out.push((Lexeme::Ident(src[start..i].to_owned()), line));
            continue;
        }
        if b.is_ascii_alphabetic() || b == b'_' {
            let start = i;
            i += 1;
            while i < len && (bytes[i].is_ascii_alphanumeric() || bytes[i] == b'_') {
                i += 1;
            }
            out.push((Lexeme::Ident(src[start..i].to_owned()), line));
            continue;
        }
        let tok = match b {
            b':' if i + 1 < len && bytes[i + 1] == b':' => {
                i += 2;
                Lexeme::ColonColon
            }
            b':' => {
                i += 1;
                Lexeme::Colon
            }
            b'.' => {
                i += 1;
                Lexeme::Dot
            }
            b';' => {
                i += 1;
                Lexeme::Semi
            }
            b',' => {
                i += 1;
                Lexeme::Comma
            }
            b'#' => {
                i += 1;
                Lexeme::Pound
            }
            b'*' => {
                i += 1;
                Lexeme::Star
            }
            b'-' if i + 1 < len && bytes[i + 1] == b'>' => {
                i += 2;
                Lexeme::Other
            }
            b'=' if i + 1 < len && matches!(bytes[i + 1], b'>' | b'=') => {
                i += 2;
                Lexeme::Other
            }
            b'!' | b'<' | b'>' if i + 1 < len && bytes[i + 1] == b'=' => {
                i += 2;
                Lexeme::Other
            }
            b'=' => {
                i += 1;
                Lexeme::Eq
            }
            b'<' => {
                i += 1;
                Lexeme::Lt
            }
            b'>' => {
                i += 1;
                Lexeme::Gt
            }
            b'{' => {
                i += 1;
                Lexeme::LBrace
            }
            b'}' => {
                i += 1;
                Lexeme::RBrace
            }
            b'(' => {
                i += 1;
                Lexeme::LParen
            }
            b')' => {
                i += 1;
                Lexeme::RParen
            }
            b'[' => {
                i += 1;
                Lexeme::LBracket
            }
            b']' => {
                i += 1;
                Lexeme::RBracket
            }
            _ => {
                i += 1;
                Lexeme::Other
            }
        };
        out.push((tok, line));
    }
    out
}

fn find_matching(
    lexemes: &[(Lexeme, usize)],
    open_idx: usize,
    open: &Lexeme,
    close: &Lexeme,
) -> usize {
    let mut depth = 0usize;
    for (idx, (tok, _)) in lexemes.iter().enumerate().skip(open_idx) {
        if tok == open {
            depth += 1;
        } else if tok == close {
            depth -= 1;
            if depth == 0 {
                return idx;
            }
        }
    }
    lexemes.len().saturating_sub(1)
}

fn is_ident(lex: &Lexeme, name: &str) -> bool {
    matches!(lex, Lexeme::Ident(s) if s == name)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum CfgVal {
    False,
    True,
    Unknown,
}

fn split_top_level_commas(lexemes: &[(Lexeme, usize)]) -> Vec<&[(Lexeme, usize)]> {
    let mut parts = Vec::new();
    let mut start = 0usize;
    let mut depth = 0usize;
    for (i, (tok, _)) in lexemes.iter().enumerate() {
        match tok {
            Lexeme::LParen | Lexeme::LBrace | Lexeme::LBracket => depth += 1,
            Lexeme::RParen | Lexeme::RBrace | Lexeme::RBracket => {
                depth = depth.saturating_sub(1);
            }
            Lexeme::Comma if depth == 0 => {
                if start < i {
                    parts.push(&lexemes[start..i]);
                }
                start = i + 1;
            }
            _ => {}
        }
    }
    if start < lexemes.len() {
        parts.push(&lexemes[start..]);
    }
    parts
}

/// Three-valued Kleene evaluation of a `cfg(...)` predicate under non-test builds (`test = false`).
/// An item is test-only iff the predicate evaluates strictly to `CfgVal::False`.
fn eval_cfg_without_test(expr: &[(Lexeme, usize)]) -> CfgVal {
    if expr.len() == 1 && is_ident(&expr[0].0, "test") {
        return CfgVal::False;
    }
    if expr.len() >= 3 && expr[1].0 == Lexeme::LParen {
        let close = find_matching(expr, 1, &Lexeme::LParen, &Lexeme::RParen);
        if close + 1 == expr.len() {
            let inner = &expr[2..close];
            if is_ident(&expr[0].0, "not") {
                return match eval_cfg_without_test(inner) {
                    CfgVal::False => CfgVal::True,
                    CfgVal::True => CfgVal::False,
                    CfgVal::Unknown => CfgVal::Unknown,
                };
            }
            if is_ident(&expr[0].0, "all") {
                let mut all_true = true;
                for arg in split_top_level_commas(inner) {
                    match eval_cfg_without_test(arg) {
                        CfgVal::False => return CfgVal::False,
                        CfgVal::True => {}
                        CfgVal::Unknown => all_true = false,
                    }
                }
                return if all_true {
                    CfgVal::True
                } else {
                    CfgVal::Unknown
                };
            }
            if is_ident(&expr[0].0, "any") {
                let mut all_false = true;
                for arg in split_top_level_commas(inner) {
                    match eval_cfg_without_test(arg) {
                        CfgVal::True => return CfgVal::True,
                        CfgVal::False => {}
                        CfgVal::Unknown => all_false = false,
                    }
                }
                return if all_false {
                    CfgVal::False
                } else {
                    CfgVal::Unknown
                };
            }
        }
    }
    CfgVal::Unknown
}

fn is_cfg_test_attribute(attr_inner: &[(Lexeme, usize)]) -> bool {
    if attr_inner.len() < 3
        || !is_ident(&attr_inner[0].0, "cfg")
        || attr_inner[1].0 != Lexeme::LParen
    {
        return false;
    }
    let close = find_matching(attr_inner, 1, &Lexeme::LParen, &Lexeme::RParen);
    close + 1 == attr_inner.len() && eval_cfg_without_test(&attr_inner[2..close]) == CfgVal::False
}

struct ScanCtx<'a> {
    volatile_idents: &'a BTreeSet<String>,
    label: &'a str,
}

#[derive(Debug, Default, Clone)]
struct InlineModSummary {
    /// Exported names (`pub use`, `pub type`) that resolve directly to a volatile type.
    volatile_exports: BTreeMap<String, String>,
    /// True when the module performs a volatile glob `pub use`.
    has_volatile_glob: bool,
    /// Public items (and `impl` blocks targeting them) with volatile public-API violations.
    leaky_items: BTreeMap<String, Vec<String>>,
    /// Nested inline child modules exported by this module.
    pub_submods: BTreeMap<String, InlineModSummary>,
}

#[derive(Debug, Default, Clone)]
struct ModuleScope {
    /// Local crate aliases (`extern crate fs_mbd as mbd;`) treated like `volatile_idents`.
    volatile_crates: BTreeSet<String>,
    /// Local names (`use` bindings and `type` aliases) pointing to volatile types -> origin.
    volatile_bindings: BTreeMap<String, String>,
    /// Parent module's volatile bindings (reachable via `super::Ident`).
    parent_volatile: BTreeMap<String, String>,
    /// Local names imported from private inline modules that carry item-level leaks.
    leaky_bindings: BTreeMap<String, Vec<String>>,
    /// Inline child modules (`mod name { ... }`) declared in this module.
    inline_mods: BTreeMap<String, InlineModSummary>,
}

struct ExpandedUse {
    path: Vec<String>,
    alias: Option<String>,
}

struct UseSlice<'a> {
    slice: &'a [(Lexeme, usize)],
    line: usize,
}

struct TypeAlias<'a> {
    name: String,
    rhs: &'a [(Lexeme, usize)],
}

/// Expand any Rust `use` tree into `(path, bound_local_name_or_None_for_glob)` entries.
fn expand_use_tree(lexemes: &[(Lexeme, usize)], prefix: &[String], out: &mut Vec<ExpandedUse>) {
    let mut i = 0usize;
    let mut cur: Vec<String> = prefix.to_vec();
    while i < lexemes.len() {
        match &lexemes[i].0 {
            Lexeme::Comma => {
                cur.clear();
                cur.extend_from_slice(prefix);
                i += 1;
            }
            Lexeme::ColonColon => {
                i += 1;
            }
            Lexeme::Star => {
                out.push(ExpandedUse {
                    path: cur.clone(),
                    alias: None,
                });
                i += 1;
            }
            Lexeme::LBrace => {
                let end = find_matching(lexemes, i, &Lexeme::LBrace, &Lexeme::RBrace);
                expand_use_tree(&lexemes[i + 1..end], &cur, out);
                i = end + 1;
                cur.clear();
                cur.extend_from_slice(prefix);
            }
            Lexeme::Ident(seg) => {
                let is_self_leaf = seg == "self" && !cur.is_empty();
                let mut next_path = cur.clone();
                if !is_self_leaf {
                    next_path.push(seg.clone());
                }
                if i + 1 < lexemes.len() && lexemes[i + 1].0 == Lexeme::ColonColon {
                    cur = next_path;
                    i += 2;
                } else if i + 2 < lexemes.len()
                    && is_ident(&lexemes[i + 1].0, "as")
                    && let Lexeme::Ident(alias) = &lexemes[i + 2].0
                {
                    if alias != "_" && !next_path.is_empty() {
                        out.push(ExpandedUse {
                            path: next_path,
                            alias: Some(alias.clone()),
                        });
                    }
                    i += 3;
                } else {
                    if let Some(bound) = next_path.last()
                        && bound != "_"
                    {
                        out.push(ExpandedUse {
                            path: next_path.clone(),
                            alias: Some(bound.clone()),
                        });
                    }
                    i += 1;
                }
            }
            _ => {
                i += 1;
            }
        }
    }
}

#[derive(Debug, Default)]
struct ResolvedUse {
    volatile_origin: Option<String>,
    volatile_glob: Option<String>,
    leaky_messages: Vec<String>,
    submod: Option<InlineModSummary>,
    glob_volatile: BTreeMap<String, String>,
    glob_leaky: BTreeMap<String, Vec<String>>,
    glob_submods: BTreeMap<String, InlineModSummary>,
}

fn resolve_use_target(
    raw_path: &[String],
    alias: Option<&str>,
    scope: &ModuleScope,
    volatile_idents: &BTreeSet<String>,
) -> ResolvedUse {
    let mut res = ResolvedUse::default();
    let mut path = raw_path;
    while path.first().is_some_and(|s| s == "self") {
        path = &path[1..];
    }
    if path.is_empty() {
        return res;
    }
    if volatile_idents.contains(&path[0]) || scope.volatile_crates.contains(&path[0]) {
        if alias.is_none() {
            res.volatile_glob = Some(path[0].clone());
        } else {
            res.volatile_origin = Some(path[0].clone());
        }
        return res;
    }
    if path[0] == "super" {
        if path.len() == 2
            && alias.is_some()
            && let Some(origin) = scope.parent_volatile.get(&path[1])
        {
            res.volatile_origin = Some(origin.clone());
        }
        return res;
    }
    if path.len() == 1 {
        let name = &path[0];
        if alias.is_none() {
            if let Some(m) = scope.inline_mods.get(name) {
                res.glob_volatile = m.volatile_exports.clone();
                res.glob_leaky = m.leaky_items.clone();
                res.glob_submods = m.pub_submods.clone();
                if m.has_volatile_glob {
                    res.volatile_glob = Some(name.clone());
                }
            }
        } else {
            if let Some(origin) = scope.volatile_bindings.get(name) {
                res.volatile_origin = Some(origin.clone());
            }
            if let Some(msgs) = scope.leaky_bindings.get(name) {
                res.leaky_messages = msgs.clone();
            }
            if let Some(m) = scope.inline_mods.get(name) {
                res.submod = Some(m.clone());
            }
        }
        return res;
    }
    let Some(mut cur_mod) = scope.inline_mods.get(&path[0]) else {
        return res;
    };
    if alias.is_none() {
        for seg in &path[1..] {
            let Some(next) = cur_mod.pub_submods.get(seg) else {
                return res;
            };
            cur_mod = next;
        }
        res.glob_volatile = cur_mod.volatile_exports.clone();
        res.glob_leaky = cur_mod.leaky_items.clone();
        res.glob_submods = cur_mod.pub_submods.clone();
        if cur_mod.has_volatile_glob {
            res.volatile_glob = Some(path.join("::"));
        }
    } else {
        for seg in &path[1..path.len() - 1] {
            let Some(next) = cur_mod.pub_submods.get(seg) else {
                return res;
            };
            cur_mod = next;
        }
        let leaf = &path[path.len() - 1];
        if let Some(origin) = cur_mod.volatile_exports.get(leaf) {
            res.volatile_origin = Some(origin.clone());
        } else if cur_mod.has_volatile_glob {
            res.volatile_origin = Some(path[..path.len() - 1].join("::"));
        }
        if let Some(msgs) = cur_mod.leaky_items.get(leaf) {
            res.leaky_messages = msgs.clone();
        }
        if let Some(sub) = cur_mod.pub_submods.get(leaf) {
            res.submod = Some(sub.clone());
        }
    }
    res
}

fn emit_submod_violations(
    sub: &InlineModSummary,
    path_label: &str,
    label: &str,
    line: usize,
    violations: &mut Vec<String>,
) {
    if sub.has_volatile_glob {
        violations.push(format!(
            "{label}:{line}: `pub use {path_label}` exposes module with volatile glob re-export"
        ));
    }
    for (name, origin) in &sub.volatile_exports {
        violations.push(format!(
            "{label}:{line}: `pub use {path_label}` exposes volatile type `{name}` from `{origin}`"
        ));
    }
    for (name, msgs) in &sub.leaky_items {
        for msg in msgs {
            violations.push(format!(
                "{label}:{line}: `pub use {path_label}` exposes leaky item `{name}` ({msg})"
            ));
        }
    }
    for (child_name, child) in &sub.pub_submods {
        let nested = format!("{path_label}::{child_name}");
        emit_submod_violations(child, &nested, label, line, violations);
    }
}

fn is_self_qualified(lexemes: &[(Lexeme, usize)], idx: usize) -> bool {
    idx >= 2
        && lexemes[idx - 1].0 == Lexeme::ColonColon
        && is_ident(&lexemes[idx - 2].0, "self")
        && (idx < 3 || !matches!(lexemes[idx - 3].0, Lexeme::ColonColon | Lexeme::Dot))
}

fn is_super_qualified(lexemes: &[(Lexeme, usize)], idx: usize) -> bool {
    idx >= 2
        && lexemes[idx - 1].0 == Lexeme::ColonColon
        && is_ident(&lexemes[idx - 2].0, "super")
        && (idx < 3 || !matches!(lexemes[idx - 3].0, Lexeme::ColonColon | Lexeme::Dot))
}

fn resolve_inline_mod_member<'a>(
    lexemes: &[(Lexeme, usize)],
    start_idx: usize,
    start_mod: &'a InlineModSummary,
) -> Option<(String, &'a InlineModSummary, String)> {
    let mut cur_mod = start_mod;
    let mut pos = start_idx;
    let mut path_parts = Vec::new();
    if let Lexeme::Ident(first) = &lexemes[pos].0 {
        path_parts.push(first.clone());
    }
    while pos + 2 < lexemes.len() && lexemes[pos + 1].0 == Lexeme::ColonColon {
        let Lexeme::Ident(seg) = &lexemes[pos + 2].0 else {
            break;
        };
        if let Some(next) = cur_mod.pub_submods.get(seg)
            && pos + 4 < lexemes.len()
            && lexemes[pos + 3].0 == Lexeme::ColonColon
        {
            path_parts.push(seg.clone());
            cur_mod = next;
            pos += 2;
            continue;
        }
        return Some((path_parts.join("::"), cur_mod, seg.clone()));
    }
    None
}

fn check_public_slice(
    lexemes: &[(Lexeme, usize)],
    scope: &ModuleScope,
    ctx: &ScanCtx<'_>,
    context: &str,
    violations: &mut Vec<String>,
) {
    let label = ctx.label;
    for (idx, (tok, line)) in lexemes.iter().enumerate() {
        let Lexeme::Ident(ident) = tok else {
            continue;
        };
        if (ctx.volatile_idents.contains(ident) || scope.volatile_crates.contains(ident))
            && idx + 1 < lexemes.len()
            && lexemes[idx + 1].0 == Lexeme::ColonColon
        {
            violations.push(format!(
                "{label}:{line}: {context} names volatile crate `{ident}::`"
            ));
            continue;
        }
        let unqualified =
            idx == 0 || !matches!(lexemes[idx - 1].0, Lexeme::Dot | Lexeme::ColonColon);
        let self_path = is_self_qualified(lexemes, idx);
        let super_path = is_super_qualified(lexemes, idx);
        let followed_by_single_colon =
            idx + 1 < lexemes.len() && lexemes[idx + 1].0 == Lexeme::Colon;

        if (unqualified || self_path)
            && let Some(sub) = scope.inline_mods.get(ident)
            && let Some((mod_path, target_mod, member)) =
                resolve_inline_mod_member(lexemes, idx, sub)
        {
            if let Some(origin) = target_mod.volatile_exports.get(&member) {
                violations.push(format!(
                    "{label}:{line}: {context} exposes volatile export `{mod_path}::{member}` from `{origin}`"
                ));
            } else if target_mod.has_volatile_glob {
                violations.push(format!(
                    "{label}:{line}: {context} references `{mod_path}::{member}` from module with volatile glob"
                ));
            }
            if let Some(msgs) = target_mod.leaky_items.get(&member) {
                for msg in msgs {
                    violations.push(format!(
                        "{label}:{line}: {context} exposes leaky item `{mod_path}::{member}` ({msg})"
                    ));
                }
            }
            continue;
        }

        if followed_by_single_colon {
            continue;
        }
        if unqualified || self_path {
            if let Some(origin_crate) = scope.volatile_bindings.get(ident) {
                violations.push(format!(
                    "{label}:{line}: {context} exposes volatile type/alias `{ident}` from `{origin_crate}`"
                ));
            }
            if let Some(msgs) = scope.leaky_bindings.get(ident) {
                for msg in msgs {
                    violations.push(format!(
                        "{label}:{line}: {context} exposes leaky type `{ident}` ({msg})"
                    ));
                }
            }
        } else if super_path && let Some(origin_crate) = scope.parent_volatile.get(ident) {
            violations.push(format!(
                "{label}:{line}: {context} exposes volatile parent type `super::{ident}` from `{origin_crate}`"
            ));
        }
    }
}

fn find_slice_volatile_origin(
    lexemes: &[(Lexeme, usize)],
    scope: &ModuleScope,
    volatile_idents: &BTreeSet<String>,
) -> Option<String> {
    for (idx, (tok, _)) in lexemes.iter().enumerate() {
        let Lexeme::Ident(ident) = tok else {
            continue;
        };
        if (volatile_idents.contains(ident) || scope.volatile_crates.contains(ident))
            && idx + 1 < lexemes.len()
            && lexemes[idx + 1].0 == Lexeme::ColonColon
        {
            return Some(ident.clone());
        }
        let unqualified =
            idx == 0 || !matches!(lexemes[idx - 1].0, Lexeme::Dot | Lexeme::ColonColon);
        let self_path = is_self_qualified(lexemes, idx);
        let super_path = is_super_qualified(lexemes, idx);
        if (unqualified || self_path)
            && let Some(sub) = scope.inline_mods.get(ident)
            && let Some((mod_path, target_mod, member)) =
                resolve_inline_mod_member(lexemes, idx, sub)
        {
            if let Some(origin) = target_mod.volatile_exports.get(&member) {
                return Some(origin.clone());
            }
            if target_mod.has_volatile_glob {
                return Some(mod_path);
            }
        }
        if (unqualified || self_path)
            && let Some(origin) = scope.volatile_bindings.get(ident)
        {
            return Some(origin.clone());
        }
        if super_path && let Some(origin) = scope.parent_volatile.get(ident) {
            return Some(origin.clone());
        }
    }
    None
}

fn find_slice_leaky_messages(
    lexemes: &[(Lexeme, usize)],
    scope: &ModuleScope,
) -> Option<Vec<String>> {
    for (idx, (tok, _)) in lexemes.iter().enumerate() {
        let Lexeme::Ident(ident) = tok else {
            continue;
        };
        let unqualified =
            idx == 0 || !matches!(lexemes[idx - 1].0, Lexeme::Dot | Lexeme::ColonColon);
        let self_path = is_self_qualified(lexemes, idx);
        if (unqualified || self_path)
            && let Some(sub) = scope.inline_mods.get(ident)
            && let Some((_, target_mod, member)) = resolve_inline_mod_member(lexemes, idx, sub)
            && let Some(msgs) = target_mod.leaky_items.get(&member)
        {
            return Some(msgs.clone());
        }
        if (unqualified || self_path)
            && let Some(msgs) = scope.leaky_bindings.get(ident)
        {
            return Some(msgs.clone());
        }
    }
    None
}

fn skip_item(lexemes: &[(Lexeme, usize)], mut i: usize) -> usize {
    while i < lexemes.len() {
        match lexemes[i].0 {
            Lexeme::Semi => return i + 1,
            Lexeme::LBrace => {
                return find_matching(lexemes, i, &Lexeme::LBrace, &Lexeme::RBrace) + 1;
            }
            Lexeme::LParen => i = find_matching(lexemes, i, &Lexeme::LParen, &Lexeme::RParen) + 1,
            Lexeme::LBracket => {
                i = find_matching(lexemes, i, &Lexeme::LBracket, &Lexeme::RBracket) + 1
            }
            _ => i += 1,
        }
    }
    lexemes.len()
}

fn parse_visibility_and_qualifiers(
    lexemes: &[(Lexeme, usize)],
    mut i: usize,
    all_items_public: bool,
) -> (usize, bool) {
    let mut crate_public = all_items_public;
    if i < lexemes.len() && is_ident(&lexemes[i].0, "pub") {
        if i + 1 < lexemes.len() && lexemes[i + 1].0 == Lexeme::LParen {
            let close = find_matching(lexemes, i + 1, &Lexeme::LParen, &Lexeme::RParen);
            crate_public = false;
            i = close + 1;
        } else {
            crate_public = true;
            i += 1;
        }
    }
    while i < lexemes.len() {
        if is_ident(&lexemes[i].0, "async")
            || is_ident(&lexemes[i].0, "unsafe")
            || is_ident(&lexemes[i].0, "default")
            || (is_ident(&lexemes[i].0, "const")
                && i + 1 < lexemes.len()
                && is_ident(&lexemes[i + 1].0, "fn"))
        {
            i += 1;
        } else if is_ident(&lexemes[i].0, "extern") {
            if i + 1 < lexemes.len() && is_ident(&lexemes[i + 1].0, "crate") {
                break;
            }
            i += 1;
            if i < lexemes.len() && lexemes[i].0 == Lexeme::Other {
                i += 1;
            }
        } else {
            break;
        }
    }
    (i, crate_public)
}

fn parse_type_alias_rhs(
    lexemes: &[(Lexeme, usize)],
    type_kw_idx: usize,
) -> (Option<TypeAlias<'_>>, usize) {
    let alias_name = match lexemes.get(type_kw_idx + 1) {
        Some((Lexeme::Ident(name), _)) => Some(name.clone()),
        _ => None,
    };
    let mut j = type_kw_idx + 1;
    let mut eq_idx: Option<usize> = None;
    let mut angle = 0usize;
    while j < lexemes.len() {
        match lexemes[j].0 {
            Lexeme::Semi => {
                let parsed = alias_name.zip(eq_idx).map(|(name, eq)| TypeAlias {
                    name,
                    rhs: &lexemes[eq + 1..j],
                });
                return (parsed, j + 1);
            }
            Lexeme::LParen => j = find_matching(lexemes, j, &Lexeme::LParen, &Lexeme::RParen) + 1,
            Lexeme::LBracket => {
                j = find_matching(lexemes, j, &Lexeme::LBracket, &Lexeme::RBracket) + 1;
            }
            Lexeme::LBrace => {
                j = find_matching(lexemes, j, &Lexeme::LBrace, &Lexeme::RBrace) + 1;
            }
            Lexeme::Lt => {
                angle += 1;
                j += 1;
            }
            Lexeme::Gt => {
                angle = angle.saturating_sub(1);
                j += 1;
            }
            Lexeme::Eq if angle == 0 && eq_idx.is_none() => {
                eq_idx = Some(j);
                j += 1;
            }
            _ => j += 1,
        }
    }
    (None, lexemes.len())
}

fn propagate_use_and_alias_fixpoint(
    scope: &mut ModuleScope,
    use_items: &[UseSlice<'_>],
    type_aliases: &[TypeAlias<'_>],
    ctx: &ScanCtx<'_>,
    glob_violations: &mut Vec<String>,
    seen_globs: &mut BTreeSet<(usize, String)>,
) {
    let mut changed = true;
    while changed {
        changed = false;
        for item in use_items {
            let line = item.line;
            let mut expanded = Vec::new();
            expand_use_tree(item.slice, &[], &mut expanded);
            for entry in expanded {
                let resolved = resolve_use_target(
                    &entry.path,
                    entry.alias.as_deref(),
                    scope,
                    ctx.volatile_idents,
                );
                if let Some(origin) = resolved.volatile_glob
                    && seen_globs.insert((line, origin.clone()))
                {
                    glob_violations.push(format!(
                        "{}:{line}: glob import from volatile crate `{origin}` prevents airlock audit",
                        ctx.label
                    ));
                }
                if let Some(local_name) = entry.alias {
                    if let Some(origin) = resolved.volatile_origin
                        && let Entry::Vacant(slot) =
                            scope.volatile_bindings.entry(local_name.clone())
                    {
                        slot.insert(origin);
                        changed = true;
                    }
                    if !resolved.leaky_messages.is_empty()
                        && let Entry::Vacant(slot) = scope.leaky_bindings.entry(local_name.clone())
                    {
                        slot.insert(resolved.leaky_messages);
                        changed = true;
                    }
                    if let Some(sub) = resolved.submod
                        && let Entry::Vacant(slot) = scope.inline_mods.entry(local_name)
                    {
                        slot.insert(sub);
                        changed = true;
                    }
                } else {
                    for (name, origin) in resolved.glob_volatile {
                        if let Entry::Vacant(slot) = scope.volatile_bindings.entry(name) {
                            slot.insert(origin);
                            changed = true;
                        }
                    }
                    for (name, msgs) in resolved.glob_leaky {
                        if let Entry::Vacant(slot) = scope.leaky_bindings.entry(name) {
                            slot.insert(msgs);
                            changed = true;
                        }
                    }
                    for (name, sub) in resolved.glob_submods {
                        if let Entry::Vacant(slot) = scope.inline_mods.entry(name) {
                            slot.insert(sub);
                            changed = true;
                        }
                    }
                }
            }
        }
        for alias in type_aliases {
            if let Some(origin) = find_slice_volatile_origin(alias.rhs, scope, ctx.volatile_idents)
                && let Entry::Vacant(slot) = scope.volatile_bindings.entry(alias.name.clone())
            {
                slot.insert(origin);
                changed = true;
            }
            if let Some(msgs) = find_slice_leaky_messages(alias.rhs, scope)
                && let Entry::Vacant(slot) = scope.leaky_bindings.entry(alias.name.clone())
            {
                slot.insert(msgs);
                changed = true;
            }
        }
    }
}

fn build_module_scope(
    lexemes: &[(Lexeme, usize)],
    parent_volatile: &BTreeMap<String, String>,
    ctx: &ScanCtx<'_>,
    glob_violations: &mut Vec<String>,
) -> ModuleScope {
    let mut scope = ModuleScope {
        parent_volatile: parent_volatile.clone(),
        ..ModuleScope::default()
    };
    let mut use_items: Vec<UseSlice<'_>> = Vec::new();
    let mut type_aliases: Vec<TypeAlias<'_>> = Vec::new();
    let mut inline_mod_slices: Vec<(String, &[(Lexeme, usize)])> = Vec::new();

    let mut i = 0usize;
    let mut cfg_test = false;
    while i < lexemes.len() {
        if lexemes[i].0 == Lexeme::Pound {
            let mut j = i + 1;
            if j < lexemes.len() && lexemes[j].0 == Lexeme::Other {
                j += 1;
            }
            if j < lexemes.len() && lexemes[j].0 == Lexeme::LBracket {
                let end = find_matching(lexemes, j, &Lexeme::LBracket, &Lexeme::RBracket);
                if j == i + 1 && is_cfg_test_attribute(&lexemes[j + 1..end]) {
                    cfg_test = true;
                }
                i = end + 1;
                continue;
            }
        }
        if cfg_test {
            cfg_test = false;
            i = skip_item(lexemes, i);
            continue;
        }
        let (kw_idx, _) = parse_visibility_and_qualifiers(lexemes, i, false);
        if kw_idx >= lexemes.len() {
            break;
        }
        match &lexemes[kw_idx].0 {
            Lexeme::Ident(kw) if kw == "use" => {
                let line = lexemes[kw_idx].1;
                let start = kw_idx + 1;
                let mut semi = start;
                while semi < lexemes.len() && lexemes[semi].0 != Lexeme::Semi {
                    semi += 1;
                }
                use_items.push(UseSlice {
                    slice: &lexemes[start..semi],
                    line,
                });
                i = (semi + 1).min(lexemes.len());
            }
            Lexeme::Ident(kw) if kw == "extern" => {
                let mut semi = kw_idx + 1;
                while semi < lexemes.len() && lexemes[semi].0 != Lexeme::Semi {
                    semi += 1;
                }
                if semi > kw_idx + 2
                    && is_ident(&lexemes[kw_idx + 1].0, "crate")
                    && let Lexeme::Ident(crate_name) = &lexemes[kw_idx + 2].0
                    && ctx.volatile_idents.contains(crate_name)
                {
                    let local_name = if semi > kw_idx + 4
                        && is_ident(&lexemes[kw_idx + 3].0, "as")
                        && let Lexeme::Ident(alias) = &lexemes[kw_idx + 4].0
                    {
                        alias.clone()
                    } else {
                        crate_name.clone()
                    };
                    if local_name != "_" {
                        scope.volatile_crates.insert(local_name);
                    }
                }
                i = (semi + 1).min(lexemes.len());
            }
            Lexeme::Ident(kw) if kw == "type" => {
                let (parsed, next) = parse_type_alias_rhs(lexemes, kw_idx);
                if let Some(alias) = parsed {
                    type_aliases.push(alias);
                }
                i = next;
            }
            Lexeme::Ident(kw) if kw == "mod" => {
                let mod_name = match lexemes.get(kw_idx + 1) {
                    Some((Lexeme::Ident(n), _)) => Some(n.clone()),
                    _ => None,
                };
                let mut j = kw_idx + 1;
                while j < lexemes.len()
                    && lexemes[j].0 != Lexeme::LBrace
                    && lexemes[j].0 != Lexeme::Semi
                {
                    j += 1;
                }
                if j < lexemes.len() && lexemes[j].0 == Lexeme::LBrace {
                    let close = find_matching(lexemes, j, &Lexeme::LBrace, &Lexeme::RBrace);
                    if let Some(name) = mod_name {
                        inline_mod_slices.push((name, &lexemes[j + 1..close]));
                    }
                    i = close + 1;
                } else {
                    i = (j + 1).min(lexemes.len());
                }
            }
            _ => {
                i = skip_item(lexemes, kw_idx).max(kw_idx + 1);
            }
        }
    }

    // Round 1: resolve direct imports and type aliases so inline child modules see parent bindings.
    let mut seen_globs = BTreeSet::new();
    propagate_use_and_alias_fixpoint(
        &mut scope,
        &use_items,
        &type_aliases,
        ctx,
        glob_violations,
        &mut seen_globs,
    );

    // Summarize inline child modules (private or public) and fold their exports into this scope.
    for (mod_name, inner) in inline_mod_slices {
        let summary = summarize_inline_mod(inner, &scope.volatile_bindings, ctx);
        scope.inline_mods.insert(mod_name, summary);
    }

    // Round 2: resolve imports and aliases referencing inline child modules.
    propagate_use_and_alias_fixpoint(
        &mut scope,
        &use_items,
        &type_aliases,
        ctx,
        glob_violations,
        &mut seen_globs,
    );
    scope
}

fn extract_impl_target_name(header: &[(Lexeme, usize)]) -> Option<String> {
    let mut depth = 0usize;
    let mut for_idx = None;
    for (idx, (tok, _)) in header.iter().enumerate() {
        match tok {
            Lexeme::Lt | Lexeme::LParen | Lexeme::LBracket | Lexeme::LBrace => depth += 1,
            Lexeme::Gt | Lexeme::RParen | Lexeme::RBracket | Lexeme::RBrace => {
                depth = depth.saturating_sub(1);
            }
            Lexeme::Ident(s) if depth == 0 && s == "for" => {
                for_idx = Some(idx);
                break;
            }
            _ => {}
        }
    }
    let mut i = if let Some(fi) = for_idx {
        fi + 1
    } else if header.first().is_some_and(|(t, _)| *t == Lexeme::Lt) {
        let mut g = 0usize;
        let mut d = 0usize;
        while g < header.len() {
            match header[g].0 {
                Lexeme::Lt => d += 1,
                Lexeme::Gt => {
                    d = d.saturating_sub(1);
                    if d == 0 {
                        g += 1;
                        break;
                    }
                }
                _ => {}
            }
            g += 1;
        }
        g
    } else {
        0
    };
    let mut last_ident = None;
    while i < header.len() {
        match &header[i].0 {
            Lexeme::Lt => break,
            Lexeme::Ident(s) if s == "where" => break,
            Lexeme::Ident(s) => {
                if !matches!(s.as_str(), "mut" | "dyn" | "impl") {
                    last_ident = Some(s.clone());
                }
                i += 1;
            }
            _ => i += 1,
        }
    }
    last_ident
}

fn summarize_inline_mod(
    lexemes: &[(Lexeme, usize)],
    parent_volatile: &BTreeMap<String, String>,
    ctx: &ScanCtx<'_>,
) -> InlineModSummary {
    let mut summary = InlineModSummary::default();
    let mut unused_globs = Vec::new();
    let scope = build_module_scope(lexemes, parent_volatile, ctx, &mut unused_globs);

    let mut i = 0usize;
    let mut cfg_test = false;
    while i < lexemes.len() {
        if lexemes[i].0 == Lexeme::Pound {
            let mut j = i + 1;
            if j < lexemes.len() && lexemes[j].0 == Lexeme::Other {
                j += 1;
            }
            if j < lexemes.len() && lexemes[j].0 == Lexeme::LBracket {
                let end = find_matching(lexemes, j, &Lexeme::LBracket, &Lexeme::RBracket);
                if j == i + 1 && is_cfg_test_attribute(&lexemes[j + 1..end]) {
                    cfg_test = true;
                }
                i = end + 1;
                continue;
            }
        }
        if cfg_test {
            cfg_test = false;
            i = skip_item(lexemes, i);
            continue;
        }

        let (kw_idx, crate_public) = parse_visibility_and_qualifiers(lexemes, i, false);
        if kw_idx >= lexemes.len() {
            break;
        }
        match &lexemes[kw_idx].0 {
            Lexeme::Ident(kw) if kw == "use" => {
                let start = kw_idx + 1;
                let mut semi = start;
                while semi < lexemes.len() && lexemes[semi].0 != Lexeme::Semi {
                    semi += 1;
                }
                if crate_public {
                    let mut expanded = Vec::new();
                    expand_use_tree(&lexemes[start..semi], &[], &mut expanded);
                    for entry in expanded {
                        let resolved = resolve_use_target(
                            &entry.path,
                            entry.alias.as_deref(),
                            &scope,
                            ctx.volatile_idents,
                        );
                        if resolved.volatile_glob.is_some() {
                            summary.has_volatile_glob = true;
                        }
                        if let Some(export_name) = entry.alias {
                            if let Some(origin) = resolved.volatile_origin {
                                summary.volatile_exports.insert(export_name.clone(), origin);
                            }
                            if !resolved.leaky_messages.is_empty() {
                                summary
                                    .leaky_items
                                    .entry(export_name.clone())
                                    .or_default()
                                    .extend(resolved.leaky_messages);
                            }
                            if let Some(sub) = resolved.submod {
                                summary.pub_submods.insert(export_name, sub);
                            }
                        } else {
                            summary.volatile_exports.extend(resolved.glob_volatile);
                            for (name, msgs) in resolved.glob_leaky {
                                summary.leaky_items.entry(name).or_default().extend(msgs);
                            }
                            summary.pub_submods.extend(resolved.glob_submods);
                        }
                    }
                }
                i = (semi + 1).min(lexemes.len());
            }
            Lexeme::Ident(kw) if kw == "mod" => {
                let mod_name = match lexemes.get(kw_idx + 1) {
                    Some((Lexeme::Ident(n), _)) => Some(n.clone()),
                    _ => None,
                };
                let mut j = kw_idx + 1;
                while j < lexemes.len()
                    && lexemes[j].0 != Lexeme::LBrace
                    && lexemes[j].0 != Lexeme::Semi
                {
                    j += 1;
                }
                if j < lexemes.len() && lexemes[j].0 == Lexeme::LBrace {
                    let close = find_matching(lexemes, j, &Lexeme::LBrace, &Lexeme::RBrace);
                    if crate_public
                        && let Some(name) = mod_name
                        && let Some(sub) = scope.inline_mods.get(&name)
                    {
                        summary.pub_submods.insert(name, sub.clone());
                    }
                    i = close + 1;
                } else {
                    i = (j + 1).min(lexemes.len());
                }
            }
            Lexeme::Ident(kw) if kw == "impl" => {
                let mut j = kw_idx + 1;
                while j < lexemes.len()
                    && lexemes[j].0 != Lexeme::LBrace
                    && lexemes[j].0 != Lexeme::Semi
                {
                    j += 1;
                }
                let header = &lexemes[kw_idx + 1..j];
                let mut item_violations = Vec::new();
                let next = scan_item_at(lexemes, kw_idx, false, &scope, ctx, &mut item_violations);
                if !item_violations.is_empty()
                    && let Some(target) = extract_impl_target_name(header)
                {
                    summary
                        .leaky_items
                        .entry(target)
                        .or_default()
                        .extend(item_violations);
                }
                i = next.max(kw_idx + 1);
            }
            Lexeme::Ident(kw)
                if matches!(
                    kw.as_str(),
                    "fn" | "type" | "const" | "static" | "struct" | "enum" | "trait"
                ) =>
            {
                let item_name = match lexemes.get(kw_idx + 1) {
                    Some((Lexeme::Ident(n), _)) => Some(n.clone()),
                    _ => None,
                };
                let mut item_violations = Vec::new();
                let next = scan_item_at(
                    lexemes,
                    kw_idx,
                    crate_public,
                    &scope,
                    ctx,
                    &mut item_violations,
                );
                if crate_public && let Some(name) = item_name {
                    if kw == "type"
                        && let Some(origin) = scope.volatile_bindings.get(&name)
                    {
                        summary
                            .volatile_exports
                            .insert(name.clone(), origin.clone());
                    }
                    if !item_violations.is_empty() {
                        summary
                            .leaky_items
                            .entry(name)
                            .or_default()
                            .extend(item_violations);
                    }
                }
                i = next.max(kw_idx + 1);
            }
            _ => {
                i = skip_item(lexemes, kw_idx).max(kw_idx + 1);
            }
        }
    }
    summary
}

/// Scan Rust source for any public API signature, public struct field, enum variant,
/// trait item, impl public method, private type alias exposure, private inline module
/// re-export, or `pub use` re-export naming a volatile FrankenSim crate (`N33a-11`, INV-SUITE-01).
fn scan_public_api_for_volatile_types(
    src: &str,
    label: &str,
    volatile_idents: &BTreeSet<String>,
) -> Vec<String> {
    let lexemes = lex_rust_lexemes(src);
    let ctx = ScanCtx {
        volatile_idents,
        label,
    };
    let mut violations = Vec::new();
    let scope = build_module_scope(&lexemes, &BTreeMap::new(), &ctx, &mut violations);
    scan_module_items(&lexemes, &scope, &ctx, false, &mut violations);
    violations
}

fn scan_item_at(
    lexemes: &[(Lexeme, usize)],
    kw_idx: usize,
    crate_public: bool,
    scope: &ModuleScope,
    ctx: &ScanCtx<'_>,
    violations: &mut Vec<String>,
) -> usize {
    let label = ctx.label;
    match &lexemes[kw_idx].0 {
        Lexeme::Ident(kw) if kw == "use" => {
            let line = lexemes[kw_idx].1;
            let start = kw_idx + 1;
            let mut semi = start;
            while semi < lexemes.len() && lexemes[semi].0 != Lexeme::Semi {
                semi += 1;
            }
            if crate_public {
                let slice = &lexemes[start..semi];
                let mut expanded = Vec::new();
                expand_use_tree(slice, &[], &mut expanded);
                for entry in expanded {
                    let path_str = entry.path.join("::");
                    let resolved = resolve_use_target(
                        &entry.path,
                        entry.alias.as_deref(),
                        scope,
                        ctx.volatile_idents,
                    );
                    if let Some(origin) = resolved.volatile_origin {
                        violations.push(format!(
                            "{label}:{line}: `pub use {path_str}` re-exports volatile type from `{origin}`"
                        ));
                    }
                    if let Some(origin) = resolved.volatile_glob {
                        violations.push(format!(
                            "{label}:{line}: `pub use {path_str}::*` re-exports volatile glob from `{origin}`"
                        ));
                    }
                    for msg in resolved.leaky_messages {
                        violations.push(format!(
                            "{label}:{line}: `pub use {path_str}` re-exports leaky item ({msg})"
                        ));
                    }
                    if let Some(sub) = resolved.submod {
                        emit_submod_violations(&sub, &path_str, label, line, violations);
                    }
                    for (name, origin) in resolved.glob_volatile {
                        violations.push(format!(
                            "{label}:{line}: `pub use {path_str}::*` re-exports volatile `{name}` from `{origin}`"
                        ));
                    }
                    for (name, msgs) in resolved.glob_leaky {
                        for msg in msgs {
                            violations.push(format!(
                                "{label}:{line}: `pub use {path_str}::*` re-exports leaky `{name}` ({msg})"
                            ));
                        }
                    }
                    for (name, sub) in resolved.glob_submods {
                        let nested = format!("{path_str}::{name}");
                        emit_submod_violations(&sub, &nested, label, line, violations);
                    }
                }
                check_public_slice(slice, scope, ctx, "pub use", violations);
            }
            (semi + 1).min(lexemes.len())
        }
        Lexeme::Ident(kw) if kw == "extern" => {
            let line = lexemes[kw_idx].1;
            let mut semi = kw_idx + 1;
            while semi < lexemes.len() && lexemes[semi].0 != Lexeme::Semi {
                semi += 1;
            }
            if crate_public {
                for (t, _) in &lexemes[kw_idx + 1..semi] {
                    if let Lexeme::Ident(id) = t
                        && ctx.volatile_idents.contains(id)
                    {
                        violations.push(format!(
                            "{label}:{line}: `pub extern crate` exposes volatile crate `{id}`"
                        ));
                    }
                }
            }
            (semi + 1).min(lexemes.len())
        }
        Lexeme::Ident(kw) if matches!(kw.as_str(), "fn" | "type" | "const" | "static") => {
            let kind = kw.clone();
            let head_start = kw_idx + 1;
            let mut j = head_start;
            while j < lexemes.len() {
                match lexemes[j].0 {
                    Lexeme::Semi => {
                        if crate_public {
                            check_public_slice(
                                &lexemes[head_start..j],
                                scope,
                                ctx,
                                &format!("pub {kind}"),
                                violations,
                            );
                        }
                        return j + 1;
                    }
                    Lexeme::LBrace => {
                        if crate_public {
                            check_public_slice(
                                &lexemes[head_start..j],
                                scope,
                                ctx,
                                &format!("pub {kind}"),
                                violations,
                            );
                        }
                        return find_matching(lexemes, j, &Lexeme::LBrace, &Lexeme::RBrace) + 1;
                    }
                    Lexeme::LParen => {
                        j = find_matching(lexemes, j, &Lexeme::LParen, &Lexeme::RParen) + 1;
                    }
                    Lexeme::LBracket => {
                        j = find_matching(lexemes, j, &Lexeme::LBracket, &Lexeme::RBracket) + 1;
                    }
                    _ => j += 1,
                }
            }
            j
        }
        Lexeme::Ident(kw) if kw == "struct" => {
            let header_start = kw_idx + 1;
            let mut j = header_start;
            while j < lexemes.len() {
                match lexemes[j].0 {
                    Lexeme::Semi => {
                        if crate_public {
                            check_public_slice(
                                &lexemes[header_start..j],
                                scope,
                                ctx,
                                "pub struct",
                                violations,
                            );
                        }
                        return j + 1;
                    }
                    Lexeme::LParen => {
                        if crate_public {
                            check_public_slice(
                                &lexemes[header_start..j],
                                scope,
                                ctx,
                                "pub struct",
                                violations,
                            );
                        }
                        let close = find_matching(lexemes, j, &Lexeme::LParen, &Lexeme::RParen);
                        if crate_public {
                            scan_pub_fields(
                                &lexemes[j + 1..close],
                                scope,
                                ctx,
                                "pub tuple struct field",
                                violations,
                            );
                        }
                        j = close + 1;
                        let where_start = j;
                        while j < lexemes.len() && lexemes[j].0 != Lexeme::Semi {
                            j += 1;
                        }
                        if crate_public {
                            check_public_slice(
                                &lexemes[where_start..j],
                                scope,
                                ctx,
                                "pub struct where",
                                violations,
                            );
                        }
                        return (j + 1).min(lexemes.len());
                    }
                    Lexeme::LBrace => {
                        if crate_public {
                            check_public_slice(
                                &lexemes[header_start..j],
                                scope,
                                ctx,
                                "pub struct",
                                violations,
                            );
                        }
                        let close = find_matching(lexemes, j, &Lexeme::LBrace, &Lexeme::RBrace);
                        if crate_public {
                            scan_pub_fields(
                                &lexemes[j + 1..close],
                                scope,
                                ctx,
                                "pub struct field",
                                violations,
                            );
                        }
                        return close + 1;
                    }
                    _ => j += 1,
                }
            }
            j
        }
        Lexeme::Ident(kw) if kw == "enum" => {
            let header_start = kw_idx + 1;
            let mut j = header_start;
            while j < lexemes.len()
                && lexemes[j].0 != Lexeme::LBrace
                && lexemes[j].0 != Lexeme::Semi
            {
                j += 1;
            }
            if crate_public {
                check_public_slice(
                    &lexemes[header_start..j],
                    scope,
                    ctx,
                    "pub enum",
                    violations,
                );
            }
            if j < lexemes.len() && lexemes[j].0 == Lexeme::LBrace {
                let close = find_matching(lexemes, j, &Lexeme::LBrace, &Lexeme::RBrace);
                if crate_public {
                    check_public_slice(
                        &lexemes[j + 1..close],
                        scope,
                        ctx,
                        "pub enum variant",
                        violations,
                    );
                }
                close + 1
            } else {
                (j + 1).min(lexemes.len())
            }
        }
        Lexeme::Ident(kw) if kw == "trait" => {
            let header_start = kw_idx + 1;
            let mut j = header_start;
            while j < lexemes.len()
                && lexemes[j].0 != Lexeme::LBrace
                && lexemes[j].0 != Lexeme::Semi
            {
                j += 1;
            }
            if crate_public {
                check_public_slice(
                    &lexemes[header_start..j],
                    scope,
                    ctx,
                    "pub trait",
                    violations,
                );
            }
            if j < lexemes.len() && lexemes[j].0 == Lexeme::LBrace {
                let close = find_matching(lexemes, j, &Lexeme::LBrace, &Lexeme::RBrace);
                if crate_public {
                    scan_module_items(&lexemes[j + 1..close], scope, ctx, true, violations);
                }
                close + 1
            } else {
                (j + 1).min(lexemes.len())
            }
        }
        Lexeme::Ident(kw) if kw == "impl" => {
            let header_start = kw_idx + 1;
            let mut j = header_start;
            while j < lexemes.len()
                && lexemes[j].0 != Lexeme::LBrace
                && lexemes[j].0 != Lexeme::Semi
            {
                j += 1;
            }
            let header = &lexemes[header_start..j];
            let is_trait_impl = header.iter().any(|(t, _)| is_ident(t, "for"));
            if is_trait_impl {
                check_public_slice(header, scope, ctx, "trait impl header", violations);
            }
            if j < lexemes.len() && lexemes[j].0 == Lexeme::LBrace {
                let close = find_matching(lexemes, j, &Lexeme::LBrace, &Lexeme::RBrace);
                scan_module_items(
                    &lexemes[j + 1..close],
                    scope,
                    ctx,
                    is_trait_impl,
                    violations,
                );
                close + 1
            } else {
                (j + 1).min(lexemes.len())
            }
        }
        Lexeme::Ident(kw) if kw == "mod" => {
            let mut j = kw_idx + 1;
            while j < lexemes.len()
                && lexemes[j].0 != Lexeme::LBrace
                && lexemes[j].0 != Lexeme::Semi
            {
                j += 1;
            }
            if j < lexemes.len() && lexemes[j].0 == Lexeme::LBrace {
                let close = find_matching(lexemes, j, &Lexeme::LBrace, &Lexeme::RBrace);
                if crate_public {
                    let inner_slice = &lexemes[j + 1..close];
                    let inner_scope =
                        build_module_scope(inner_slice, &scope.volatile_bindings, ctx, violations);
                    scan_module_items(inner_slice, &inner_scope, ctx, false, violations);
                }
                close + 1
            } else {
                (j + 1).min(lexemes.len())
            }
        }
        _ => skip_item(lexemes, kw_idx),
    }
}

fn scan_module_items(
    lexemes: &[(Lexeme, usize)],
    scope: &ModuleScope,
    ctx: &ScanCtx<'_>,
    all_items_public: bool,
    violations: &mut Vec<String>,
) {
    let mut i = 0usize;
    let mut cfg_test = false;
    while i < lexemes.len() {
        if lexemes[i].0 == Lexeme::Pound {
            let mut j = i + 1;
            if j < lexemes.len() && lexemes[j].0 == Lexeme::Other {
                j += 1;
            }
            if j < lexemes.len() && lexemes[j].0 == Lexeme::LBracket {
                let end = find_matching(lexemes, j, &Lexeme::LBracket, &Lexeme::RBracket);
                if j == i + 1 && is_cfg_test_attribute(&lexemes[j + 1..end]) {
                    cfg_test = true;
                }
                i = end + 1;
                continue;
            }
        }
        if cfg_test {
            cfg_test = false;
            i = skip_item(lexemes, i);
            continue;
        }
        let (kw_idx, crate_public) = parse_visibility_and_qualifiers(lexemes, i, all_items_public);
        if kw_idx >= lexemes.len() {
            break;
        }
        let next = scan_item_at(lexemes, kw_idx, crate_public, scope, ctx, violations);
        i = next.max(kw_idx + 1);
    }
}

/// Scan comma-separated fields of a `pub struct` (braced or tuple), checking only fields
/// with crate-public `pub` visibility (ignoring private or `pub(crate)`/`pub(super)` fields).
fn scan_pub_fields(
    lexemes: &[(Lexeme, usize)],
    scope: &ModuleScope,
    ctx: &ScanCtx<'_>,
    context: &str,
    violations: &mut Vec<String>,
) {
    let mut start = 0usize;
    let mut depth = 0usize;
    let mut i = 0usize;
    while i <= lexemes.len() {
        let at_end = i == lexemes.len();
        let at_split = !at_end && depth == 0 && lexemes[i].0 == Lexeme::Comma;
        if !at_end && !at_split {
            match lexemes[i].0 {
                Lexeme::LParen | Lexeme::LBrace | Lexeme::LBracket => depth += 1,
                Lexeme::RParen | Lexeme::RBrace | Lexeme::RBracket => {
                    depth = depth.saturating_sub(1)
                }
                _ => {}
            }
            i += 1;
            continue;
        }
        let field = &lexemes[start..i];
        let mut f = 0usize;
        while f < field.len()
            && field[f].0 == Lexeme::Pound
            && f + 1 < field.len()
            && field[f + 1].0 == Lexeme::LBracket
        {
            f = find_matching(field, f + 1, &Lexeme::LBracket, &Lexeme::RBracket) + 1;
        }
        if f < field.len()
            && is_ident(&field[f].0, "pub")
            && field.get(f + 1).is_none_or(|(t, _)| *t != Lexeme::LParen)
        {
            check_public_slice(&field[f + 1..], scope, ctx, context, violations);
        }
        i += 1;
        start = i;
    }
}

#[test]
fn public_api_names_no_volatile_type() {
    // Collect every volatile crate Rust identifier across all airlock groups.
    let volatile_idents: BTreeSet<String> = GROUP_REGISTRY
        .iter()
        .flat_map(|d| d.crates.iter().copied())
        .map(|c| c.replace('-', "_"))
        .collect();

    // Negative controls: the scanner must catch every public-API leak shape, including
    // private type aliases, transitive alias chains, `self::` paths, re-exports and structs
    // from private inline modules, and negated/compound `cfg(...)` attributes.
    for (name, planted) in [
        (
            "direct_pub_fn",
            "pub fn leak() -> fs_mbd::RigidBody { loop {} }",
        ),
        (
            "imported_pub_fn",
            "use fs_mbd::RigidBody;\npub fn leak() -> RigidBody { loop {} }",
        ),
        (
            "aliased_pub_struct_field",
            "use fs_mbd::{RigidBody as Body};\npub struct S { pub body: Body }",
        ),
        (
            "pub_tuple_struct_field",
            "use fs_runtime::robotics_world::RoboticsSceneCheckpoint;\npub struct S(pub RoboticsSceneCheckpoint);",
        ),
        (
            "pub_enum_variant",
            "pub enum E { Hit(fs_contact::ContactPoint) }",
        ),
        (
            "pub_trait_method",
            "use fs_query::Hit;\npub trait Q { fn probe(&self) -> Hit; }",
        ),
        ("pub_use_reexport", "pub use fs_ledger::Ledger;"),
        (
            "private_type_alias",
            "type Body = fs_mbd::RigidBody;\npub fn leak() -> Body { loop {} }",
        ),
        (
            "alias_of_import",
            "use fs_mbd::RigidBody;\ntype Body = RigidBody;\npub fn leak() -> Body { loop {} }",
        ),
        (
            "transitive_type_alias_chain",
            "type B = A;\ntype A = fs_mbd::RigidBody;\npub fn leak() -> Option<B> { None }",
        ),
        (
            "self_qualified_import",
            "use fs_mbd::RigidBody;\npub fn leak() -> self::RigidBody { loop {} }",
        ),
        (
            "reexport_from_private_inline_mod",
            "mod inner { pub use fs_mbd::RigidBody; }\npub use inner::RigidBody;",
        ),
        (
            "struct_in_private_inline_mod",
            "mod inner { pub struct S { pub b: fs_mbd::RigidBody } }\npub use inner::S;",
        ),
        (
            "impl_method_in_private_inline_mod",
            "mod inner { pub struct S { x: u32 } impl S { pub fn leak(&self) -> fs_mbd::RigidBody { loop {} } } }\npub use inner::S;",
        ),
        (
            "nested_private_inline_mod",
            "mod outer { mod inner { pub struct S { pub b: fs_mbd::RigidBody } } pub use inner::S; }\npub use outer::S;",
        ),
        (
            "negated_test_cfg",
            "#[cfg(all(feature = \"structure\", not(test)))]\npub fn leak() -> fs_mbd::RigidBody { loop {} }",
        ),
        (
            "any_test_or_feature_cfg",
            "#[cfg(any(test, feature = \"structure\"))]\npub fn leak() -> fs_mbd::RigidBody { loop {} }",
        ),
    ] {
        let found = scan_public_api_for_volatile_types(planted, name, &volatile_idents);
        assert!(
            !found.is_empty(),
            "planted volatile leak `{name}` must be caught by public-API scanner"
        );
    }

    // Positive controls: opaque private wrappers, bedrock-direct `fs_ga`, private-field
    // re-exports from private inline modules, and strictly test-only `cfg` items are allowed.
    for (name, clean) in [
        (
            "opaque_wrapper",
            "use fs_runtime::robotics_world::RoboticsSceneCheckpoint;\n\
             pub struct SceneCheckpoint(RoboticsSceneCheckpoint);\n\
             fn internal() -> RoboticsSceneCheckpoint { loop {} }",
        ),
        (
            "bedrock_direct_fs_ga",
            "pub fn ok(v: fs_ga::Vec3) -> fs_ga::Vec3 { v }",
        ),
        (
            "opaque_private_alias_wrapper",
            "type Body = fs_mbd::RigidBody;\npub struct Handle(Body);",
        ),
        (
            "opaque_struct_reexported_from_private_mod",
            "mod inner { use fs_mbd::RigidBody; pub struct Clean { body: RigidBody } }\npub use inner::Clean;",
        ),
        (
            "unexported_private_mod_in_private_field",
            "mod internal { pub struct Raw { pub b: fs_mbd::RigidBody } }\npub struct Wrapper(internal::Raw);",
        ),
        (
            "cfg_all_test_and_feature_skipped",
            "#[cfg(all(test, feature = \"structure\"))]\npub fn test_only() -> fs_mbd::RigidBody { loop {} }",
        ),
    ] {
        let found = scan_public_api_for_volatile_types(clean, name, &volatile_idents);
        assert!(
            found.is_empty(),
            "clean control `{name}` must not trip public-API scanner: {found:?}"
        );
    }

    let mut rs_files = Vec::new();
    fn collect(dir: &Path, out: &mut Vec<PathBuf>) {
        for entry in fs::read_dir(dir).expect("read src dir") {
            let path = entry.expect("entry").path();
            if path.is_dir() {
                collect(&path, out);
            } else if path.extension().and_then(|e| e.to_str()) == Some("rs") {
                out.push(path);
            }
        }
    }
    collect(&crate_dir().join("src"), &mut rs_files);
    rs_files.sort();

    let mut all_violations = Vec::new();
    for path in rs_files {
        let src = fs::read_to_string(&path).expect("read rs");
        let label = path.display().to_string();
        all_violations.extend(scan_public_api_for_volatile_types(
            &src,
            &label,
            &volatile_idents,
        ));
    }
    assert!(
        all_violations.is_empty(),
        "frob-fsim public API exposes volatile FrankenSim types:\n{}",
        all_violations.join("\n")
    );
}

#[test]
fn multiphysics_not_in_any_default() {
    let root = workspace_root();
    let manifest_paths = workspace_member_manifests(&root);
    assert!(
        manifest_paths
            .iter()
            .any(|p| p.ends_with("surface/frob-mcp/Cargo.toml")),
        "workspace member scan must include surface/frob-mcp/Cargo.toml"
    );
    let mut manifests = BTreeMap::new();
    for manifest_path in &manifest_paths {
        let manifest = parse_cargo_manifest(manifest_path);
        assert!(
            !manifest_enables_feature_in_default(&manifest, "multiphysics"),
            "manifest `{}` must not enable `multiphysics` in default features",
            manifest_path.display()
        );
        manifests.insert(manifest.package_name.clone(), manifest);
    }
    for pkg in manifests.keys() {
        assert!(
            !workspace_default_enables_frob_fsim_feature(pkg, &manifests, "multiphysics"),
            "workspace crate `{pkg}` transitively enables `frob-fsim/multiphysics` by default"
        );
    }

    // Negative controls: every default-activation pattern for `multiphysics` must be caught.
    for (name, planted) in [
        (
            "direct_non_optional_dep",
            "[package]\nname = \"frob-scene\"\n[dependencies]\nfrob-fsim = { path = \"../frob-fsim\", features = [\"multiphysics\"] }\n",
        ),
        (
            "default_feature_edge",
            "[package]\nname = \"frob-scene\"\n[dependencies]\nfrob-fsim = { path = \"../frob-fsim\", optional = true }\n[features]\ndefault = [\"frob-fsim/multiphysics\"]\n",
        ),
        (
            "optional_dep_enabled_by_default",
            "[package]\nname = \"frob-scene\"\n[dependencies]\nfrob-fsim = { path = \"../frob-fsim\", features = [\"multiphysics\"], optional = true }\n[features]\ndefault = [\"dep:frob-fsim\"]\n",
        ),
        (
            "multiline_inline_dep",
            "[package]\nname = \"frob-scene\"\n[dependencies]\nfrob-fsim = {\n  path = \"../frob-fsim\",\n  features = [\n    \"multiphysics\",\n  ],\n}\n",
        ),
    ] {
        let m = parse_cargo_manifest_str(planted);
        assert!(
            manifest_enables_feature_in_default(&m, "multiphysics"),
            "planted multiphysics default `{name}` must be caught"
        );
    }

    // Positive control: an opt-in non-default feature enabling `multiphysics` is permitted.
    let opt_in = parse_cargo_manifest_str(
        "[package]\nname = \"frob-scene\"\n[dependencies]\nfrob-fsim = { path = \"../frob-fsim\", default-features = false }\n[features]\ndefault = []\nmultiphysics = [\"frob-fsim/multiphysics\"]\n",
    );
    assert!(
        !manifest_enables_feature_in_default(&opt_in, "multiphysics"),
        "opt-in non-default multiphysics feature must be allowed"
    );
}

#[test]
fn crate_line_count_within_20k_cap() {
    fn count_rs_lines(dir: &Path) -> usize {
        let mut total = 0usize;
        for entry in fs::read_dir(dir).expect("read dir") {
            let path = entry.expect("entry").path();
            if path.is_dir() {
                total += count_rs_lines(&path);
            } else if path.extension().and_then(|e| e.to_str()) == Some("rs") {
                total += fs::read_to_string(&path).expect("read rs").lines().count();
            }
        }
        total
    }
    let src_lines = count_rs_lines(&crate_dir().join("src"));
    let test_lines = count_rs_lines(&crate_dir().join("tests"));
    let total = src_lines + test_lines;
    assert!(
        total <= 20_000,
        "frob-fsim Rust line count ({src_lines} src + {test_lines} tests = {total}) exceeds 20,000-line cap"
    );
}

#[test]
fn planted_frob_dyn_structure_fixture_exists() {
    // Shipped for N33c-29's `airlock_fixture_frob_dyn_structure_refused` test (Review Note 3).
    let path = crate_dir().join("tests/fixtures/frob_dyn_enables_structure/Cargo.toml");
    let manifest = parse_cargo_manifest(&path);
    assert_eq!(manifest.package_name, "frob-dyn");
    assert!(
        manifest_enables_frob_fsim_feature(&manifest, "structure"),
        "planted fixture must enable `frob-fsim` feature `structure`"
    );
}
