//! Build script for `frob-conformance` (`N10a-01`, D-2 `rust_type` resolution check).
//!
//! Reads `registry/constructions.toml` and emits `$OUT_DIR/d2_rust_type_checks.rs`
//! containing compile-time `use <rust_type> as _;` items for every `active`
//! construction row whose `rust_type` obligation is populated. Included by
//! `tests/g0_doctrine.rs` so that an unresolved public item fails compilation.
#![deny(unsafe_code)]
#![allow(clippy::print_stdout, clippy::print_stderr)]

use std::env;
use std::fs;
use std::path::PathBuf;

use frob_core::registry::toml;

fn is_valid_rust_path(path: &str) -> bool {
    let parts: Vec<&str> = path.split("::").collect();
    if parts.len() < 2 {
        return false;
    }
    parts.iter().all(|seg| {
        !seg.is_empty()
            && seg
                .bytes()
                .next()
                .is_some_and(|b| b.is_ascii_alphabetic() || b == b'_')
            && seg.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_')
    })
}

// Keep each path and its import in the same expression. The integration test can
// then compare exactly what rustc checked against the runtime register.
fn type_checks(bytes: &[u8], name: &str) -> String {
    let root = toml::parse(bytes).expect("parse construction register");
    let rows = root
        .get("construction")
        .and_then(|v| v.as_array())
        .expect("construction rows");
    let mut code = format!("const {name}: &[&str] = &[\n");
    for item in rows {
        let row = item.value.as_table().expect("construction table");
        if row.get("status").and_then(|v| v.as_str()) != Some("active") {
            continue;
        }
        let path = row
            .get("rust_type")
            .and_then(|v| v.as_str())
            .expect("rust_type")
            .trim();
        if path.is_empty() {
            continue;
        }
        let id = row
            .get("id")
            .and_then(|v| v.as_str())
            .expect("construction id");
        assert!(is_valid_rust_path(path), "{id}: invalid rust_type {path:?}");
        code.push_str(&format!(
            "{{ #[allow(unused_imports)] use {path} as _; {path:?} }},\n"
        ));
    }
    code.push_str("];\n");
    code
}

fn main() {
    let manifest_dir =
        PathBuf::from(env::var_os("CARGO_MANIFEST_DIR").expect("CARGO_MANIFEST_DIR"));
    let register = manifest_dir.join("registry/constructions.toml");
    // NC-0449 plants an empty verb but has a real type. Compile it separately so
    // the generator is exercised even while every committed type is pending.
    let plant = manifest_dir.join("../../fixtures/gauntlet/d2_empty_verb_past_milestone.toml");
    println!("cargo:rerun-if-changed={}", register.display());
    println!("cargo:rerun-if-changed={}", plant.display());
    let mut generated = type_checks(
        &fs::read(register).expect("read constructions.toml"),
        "D2_CHECKED_TYPES",
    );
    generated.push_str(&type_checks(
        &fs::read(plant).expect("read NC-0449"),
        "D2_NC_0449_TYPES",
    ));
    let out_dir = PathBuf::from(env::var_os("OUT_DIR").expect("OUT_DIR"));
    fs::write(out_dir.join("d2_rust_type_checks.rs"), generated)
        .expect("write d2_rust_type_checks.rs");
}
