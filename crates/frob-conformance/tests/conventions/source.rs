//! Public fields use the shared L-6 API walker. Inspect tokens in function
//! bodies as well, since a second decoder need not have a public signature.
use super::{Check, root};
use frob_core::testkit::{SigKind, first_bare_float, l6_l7::rust_code_tokens, public_signatures};
use std::{
    collections::BTreeSet,
    fs,
    path::{Path, PathBuf},
    sync::OnceLock,
};

fn entries(dir: &Path) -> Result<Vec<PathBuf>, String> {
    let mut files = fs::read_dir(dir)
        .map_err(|e| format!("{}: {e}", dir.display()))?
        .map(|item| item.map(|entry| entry.path()).map_err(|e| e.to_string()))
        .collect::<Result<Vec<_>, _>>()?;
    files.sort();
    Ok(files)
}

fn crates() -> Result<Vec<PathBuf>, String> {
    let mut dirs = Vec::new();
    for tree in ["crates", "surface"] {
        for dir in entries(&root().join(tree))? {
            if dir
                .file_name()
                .is_some_and(|n| n.to_string_lossy().starts_with("frob-"))
                && dir.join("src").is_dir()
            {
                dirs.push(dir);
            }
        }
    }
    if !dirs.contains(&root().join("crates/frob-lie")) {
        return Err("missing frob-lie source".into());
    }
    Ok(dirs)
}

fn inspect_api(dir: &Path, conversions: &mut BTreeSet<String>) -> Check {
    for item in public_signatures(dir) {
        let mut parts = item.path.rsplit("::");
        let name = parts.next().unwrap_or_default();
        let owner = parts.next().unwrap_or_default();
        if matches!(item.kind, SigKind::StructField | SigKind::EnumField)
            && (owner.contains("State") || owner.contains("Revolute") || owner == "So2")
            && (name.split('_').any(|part| part == "angle")
                || matches!(name, "theta" | "theta_rad" | "q_rad" | "position_rad"))
            && item.ret.as_deref().and_then(first_bare_float).is_some()
        {
            return Err(format!(
                "{}:{} raw angle field {}",
                item.file, item.line, item.path
            ));
        }
        if matches!(item.kind, SigKind::Method | SigKind::Fn)
            && (matches!(name, "from_angle" | "lifted_angle")
                || (matches!(owner, "So2" | "Revolute")
                    && matches!(name, "from_radians" | "to_radians" | "to_angle" | "angle")))
        {
            if !dir.ends_with("frob-lie") || item.file != "src/so2.rs" || owner != "So2" {
                return Err(format!("second angle boundary {}:{}", item.file, item.line));
            }
            conversions.insert(name.to_owned());
        }
    }
    Ok(())
}

fn workspace_api() -> Check {
    let mut conversions = BTreeSet::new();
    for dir in crates()? {
        inspect_api(&dir, &mut conversions)?;
    }
    if conversions != BTreeSet::from(["from_angle".to_owned(), "lifted_angle".to_owned()]) {
        return Err(format!(
            "expected So2 encoder boundaries, found {conversions:?}"
        ));
    }
    Ok(())
}

pub(super) fn state_api(extra: Option<&str>) -> Check {
    static API: OnceLock<Check> = OnceLock::new();
    API.get_or_init(workspace_api).clone()?;
    if let Some(relative) = extra {
        let dir = root().join(relative);
        if !dir.join("src/lib.rs").is_file() {
            return Err("missing synthetic source".into());
        }
        inspect_api(&dir, &mut BTreeSet::new())?;
    }
    Ok(())
}

// Split only at a top-level comma. Nested constructors often contain commas.
fn arguments(call: &str) -> Option<(&str, &str)> {
    let mut depth = 0;
    let mut split: Option<usize> = None;
    for (i, ch) in call.char_indices() {
        match ch {
            '(' | '[' | '{' => depth += 1,
            ')' if depth == 0 => {
                return split.map(|j| (&call[..j], call[j + 1..i].trim_end_matches(',')));
            }
            ')' | ']' | '}' => depth -= 1,
            ',' if depth == 0 && split.is_none() => split = Some(i),
            _ => {}
        }
    }
    None
}

fn foreign_order(code: &str) -> bool {
    if [
        "::from_xyzw(",
        "::from_linear_angular(",
        "::from_force_torque(",
    ]
    .iter()
    .any(|needle| code.contains(needle))
    {
        return true;
    }
    for tail in code.split("Quat{").skip(1) {
        let fields = tail.split('}').next().unwrap_or_default();
        let read = |name: &str, index: &str| {
            fields.split(',').any(|expr| {
                expr.strip_prefix(name)
                    .is_some_and(|value| value.contains(index))
            })
        };
        if read("w:", "[3]") && read("x:", "[0]") {
            return true;
        }
    }
    for (kind, first, second) in [
        (
            "Twist::new(",
            &["linear", "v", "velocity"][..],
            &["angular", "omega", "w"][..],
        ),
        (
            "Wrench::new(",
            &["force", "f"][..],
            &["torque", "tau", "moment"][..],
        ),
    ] {
        for tail in code.split(kind).skip(1) {
            let Some((a, b)) = arguments(tail) else {
                continue;
            };
            let named = |v: &str, names: &[&str]| {
                names.iter().any(|name| v.rsplit('.').next() == Some(*name))
            };
            if (named(a, first) && named(b, second))
                || (a.contains("[3]") && b.contains("[0]"))
                || (a.contains("[3..") && b.contains("[0.."))
            {
                return true;
            }
        }
    }
    false
}

fn inspect_code(file: &Path, text: &str) -> Check {
    if !["coad", "ad*", "ad *", "Twist", "Wrench", "Quat", "xyzw"]
        .iter()
        .any(|k| text.contains(k))
    {
        return Ok(());
    }
    let mut statement = String::new();
    let mut start = 0;
    for (line, token) in rust_code_tokens(text).chain(std::iter::once((0, ";".to_owned()))) {
        if statement.is_empty() {
            start = line;
        }
        // A block's last expression may have no semicolon. A later match
        // arm must not inherit its sign when we check a coadjoint.
        if token != ";" && token != "}" {
            statement.push_str(&token);
            continue;
        }
        let code = &statement;
        if (code.contains("coad") || code.contains("ad*"))
            && (code.contains("transpose(") || code.contains("ad_t("))
            && ["=-", "{-", "return-", ".neg(", ".scale(-1", "*-1"]
                .iter()
                .any(|s| code.contains(s))
        {
            return Err(format!(
                "{}:{start} negated algebra transpose bound to coad",
                file.display()
            ));
        }
        // The constructor and the testkit operation each have a deliberate
        // linear-first mutation. No other decoder may install one.
        let plant = (file.ends_with("frob-lie/src/se3.rs")
            && code.contains("Twist::new(linear,angular)"))
            || (file.ends_with("frob-lie/src/testkit/mod.rs") && code.contains("ops.twist="));
        if !plant && foreign_order(code) {
            return Err(format!(
                "{}:{start} foreign component order",
                file.display()
            ));
        }
        statement.clear();
    }
    Ok(())
}

fn visit(dir: &Path) -> Check {
    for path in entries(dir)? {
        if path.is_symlink() {
            return Err(format!("unexpected source symlink {}", path.display()));
        }
        if path.is_dir() {
            visit(&path)?;
        } else if path.extension().is_some_and(|e| e == "rs") {
            inspect_code(
                &path,
                &fs::read_to_string(&path).map_err(|e| format!("{}: {e}", path.display()))?,
            )?;
        }
    }
    Ok(())
}

#[test]
fn conversions_have_one_boundary_and_coad_keeps_its_sign() -> Check {
    for dir in crates()? {
        visit(&dir.join("src"))?;
    }
    Ok(())
}

#[test]
fn boundary_scan_detects_foreign_layouts_and_signs() {
    let file = Path::new("synthetic.rs");
    for bad in [
        "let coad = -xi.ad()\n.transpose();",
        "fn coad() { ad.transpose().scale(-1.) }",
        "match id { A => { ops.coad = |v| v.ad().transpose().scale(-1.) } }",
        "let wrong = Twist::new(x.linear, /* oops */ x.angular);",
        "Wrench::new(force, torque);",
        "let q = Quat { w: f[3], x: f[0], y: f[1], z: f[2] };",
        "let q = Quat { x: f[0], y: f[1], z: f[2], w: f[3] };",
        "Twist::new(vec(x[3],x[4],x[5]), vec(x[0],x[1],x[2]));",
    ] {
        assert!(inspect_code(file, bad).is_err(), "missed {bad}");
    }
    inspect_code(
        file,
        r#"// coad = -ad.transpose();
        let s = "Wrench::new(force, torque)";
        let correct = Twist::new(angular, linear);
        let q = Quat { w: f[0], x: f[1], y: f[2], z: f[3] };
        let q = Quat { w: f[3], x: f[4], y: f[5], z: f[6] };
        match id {
            A => { ops.opposite = |v| v.scale(-1.) }
            B => { ops.coadjoint = |g, w| g.adjoint().transpose().apply_wrench(w) }
        }
        let coad = xi.ad().transpose().apply_wrench(mu);"#,
    )
    .unwrap();
}
