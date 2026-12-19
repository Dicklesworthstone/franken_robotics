#![forbid(unsafe_code)]
//! N13-18. This downstream crate uses both production libraries without
//! unifying in the conformance runner's testkit dev dependencies.

use std::{
    env, fs,
    io::Write as _,
    path::{Path, PathBuf},
    process::Command,
};

const FORBIDDEN: &[&str] = &[
    "testkit",
    "with_mutation",
    "MutationId",
    "dexp_with_ops",
    "curvature_form_with_ops",
    "small_loop_with_ops",
    "projector_without_conjugate",
    "fixes_fourier_mode",
];

fn check<'a>(symbols: &'a str, name: &str, witness: &str) -> Result<usize, &'a str> {
    let mut count = 0;
    let mut witnessed = false;
    for line in symbols.lines() {
        let Some(symbol) = line.split_whitespace().last() else {
            continue;
        };
        if !symbol.contains(name) {
            continue;
        }
        if FORBIDDEN.iter().any(|f| symbol.contains(f)) {
            return Err(symbol);
        }
        // A reference from another member is no proof the implementation
        // was built. Require at least one defined text symbol in this crate.
        if line.split_whitespace().any(|part| part == "T") {
            count += 1;
            witnessed |= symbol.contains(witness);
        }
    }
    if witnessed {
        Ok(count)
    } else {
        Err("missing production witness")
    }
}

#[test]
fn symbol_scan_requires_real_implementations_and_rejects_plants() {
    let defined = "0000 T _ZN8frob_lie3so210from_angleE";
    assert_eq!(check(defined, "frob_lie", "from_angle"), Ok(1));
    assert!(check("", "frob_lie", "from_angle").is_err());
    assert!(check("U frob_lie_from_angle", "frob_lie", "from_angle").is_err());
    for needle in FORBIDDEN {
        let contaminated = format!("{defined}\n0001 T _ZN8frob_lie{needle}E");
        assert!(check(&contaminated, "frob_lie", "from_angle").is_err());
    }
}

fn artifact_id(text: &str) -> bool {
    text.len() == 16 && text.bytes().all(|x| x.is_ascii_hexdigit())
}

// Cargo's split build directory keeps each unit under its own id.
// Never search arbitrary ancestors or fall back to a debug archive.
fn release_root(exe: &Path) -> Option<&Path> {
    let dir = exe.parent()?;
    let id = exe.file_stem()?.to_str()?.strip_prefix("marrow_release-")?;
    if !artifact_id(id) {
        return None;
    }
    let profile = if dir.ends_with("release/deps") {
        dir.parent()?
    } else if dir.ends_with(Path::new("release/build/frob-contact").join(id).join("out")) {
        dir.ancestors().nth(4)?
    } else {
        return None;
    };
    Some(profile)
}

fn archives(root: &Path, name: &str) -> Vec<PathBuf> {
    let mut dirs = vec![root.join("deps")];
    let units = root.join("build").join(name.replace('_', "-"));
    if units.is_dir() {
        for unit in fs::read_dir(units).unwrap() {
            let path = unit.unwrap().path();
            if path
                .file_name()
                .and_then(|x| x.to_str())
                .is_some_and(artifact_id)
            {
                dirs.push(path.join("out"));
            }
        }
    }
    let prefix = format!("lib{name}-");
    dirs.into_iter()
        .filter(|p| p.is_dir())
        .flat_map(|dir| fs::read_dir(dir).unwrap())
        .map(|entry| entry.unwrap().path())
        .filter(|path| {
            path.extension().is_some_and(|ext| ext == "rlib")
                && path
                    .file_stem()
                    .and_then(|x| x.to_str())
                    .and_then(|s| s.strip_prefix(&prefix))
                    .is_some_and(artifact_id)
        })
        .collect()
}

#[test]
fn only_isolated_release_layouts_are_admitted() {
    for dir in [
        "release/deps",
        "release/build/frob-contact/82d9fa0186d32690/out",
    ] {
        let path = Path::new(dir).join("marrow_release-82d9fa0186d32690");
        assert_eq!(release_root(&path), Some(Path::new("release")));
    }
    for dir in [
        "debug/deps",
        "release/build/frob-contact/82d9fa0186d32691/out",
        "release/build/unrelated/82d9fa0186d32690/out",
        "release/deps/other",
    ] {
        let path = Path::new(dir).join("marrow_release-82d9fa0186d32690");
        assert_eq!(release_root(&path), None);
    }
}

#[test]
#[ignore = "Run in an isolated release target with frob-algebra/frontier-blocks and no testkit"]
fn mutations_absent_from_release_build() {
    let exe = env::current_exe().unwrap();
    let root = release_root(&exe).unwrap_or_else(|| panic!("unrecognized release layout {exe:?}"));
    for (name, witness) in [
        ("frob_lie", "from_angle"),
        ("frob_algebra", "trace_numerator"),
    ] {
        let candidates = archives(root, name);
        assert_eq!(
            candidates.len(),
            1,
            "use an isolated target: {candidates:?}"
        );
        let output = Command::new("nm")
            .arg("-g")
            .arg(&candidates[0])
            .output()
            .expect("read Rust archive symbol table");
        assert!(
            output.status.success(),
            "{name}: {}",
            String::from_utf8_lossy(&output.stderr)
        );
        let symbols = String::from_utf8(output.stdout).unwrap();
        let definitions = check(&symbols, name, witness).unwrap_or_else(|s| panic!("{name}: {s}"));
        writeln!(
            std::io::stdout().lock(),
            "marrow_release crate={name} witness={witness} defined={definitions} forbidden=0"
        )
        .expect("write the archive scan outcome");
    }
}
