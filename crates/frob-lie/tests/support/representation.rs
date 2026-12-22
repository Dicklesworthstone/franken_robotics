//! ADR-MARROW-01. Geometry is stored in fs-ga objects. Check the fields
//! of each permitted wrapper as well as its name and source file. Keep
//! this check shared between the contract and parity suites.
use std::{fs, path::Path};

fn declarations(path: &str) -> &'static [&'static str] {
    match path {
        "charts.rs" => &[
            "struct ChartCut { pub operation: &'static str, pub quaternion: [f64; 4],
                pub translation: Option<[f64; 3]>, pub margin_rad: f64,
                pub requested_chart: RotationChart, pub covering_charts: [bool; 4],
                pub suggested_chart: RotationChart, }",
        ],
        "steps.rs" => &[
            "struct CayleyBound { pub omega: [f64; 3], pub step_seconds: f64,
                pub omega_h: f64, pub substeps: u64, pub substep_seconds: f64, }",
            "struct CayleySubdivisionLimit { pub omega: [f64; 3], pub step_seconds: f64,
                pub maximum_substeps: u64, }",
        ],
        "so2.rs" => &[
            "struct So2Tangent(pub f64);",
            "struct So2 { cos: f64, sin: f64, turns: i64, }",
        ],
        // Planar frames have no winding counter. Every spatial column
        // remains an fs-ga value, including inside a block operator.
        "se2.rs" => &[
            "struct Se2 { z: [f64; 2], p: [f64; 2], }",
            "struct Se2Tangent { pub angular: f64, pub linear: [f64; 2], }",
            "struct Se2Wrench { pub torque: f64, pub force: [f64; 2], }",
        ],
        "extended.rs" => &[
            "struct ExtendedPose<const N: usize> { rotation: So3, columns: [Vec3; N], }",
            "struct ExtendedTangent<const N: usize> { pub angular: Vec3, pub linear: [Vec3; N], }",
            "struct ExtendedDual<const N: usize> { pub torque: Vec3, pub forces: [Vec3; N], }",
            "struct ExtendedOperator<const N: usize> { pub angular: Mat3, pub linear: Mat3,
                pub coupling: [Mat3; N], }",
        ],
        "product.rs" => &["struct Product<A, B>(pub A, pub B);"],
        "product/dynamic.rs" => &["struct DynProduct<T = Factor>(Vec<T>);"],
        // Rational design coordinates are distinct from host kinematics.
        // Compiled axes use fs-ga Twist, including for a non-closed joint.
        "subgroups.rs" => &[
            "struct ScrewBasis { screws: Vec<Screw>, }",
            "struct JointSubgroup { pub class: HerveClass, pub screws: ScrewBasis,
                pub normal_form: NormalForm, pub angular_rows: Vec<u8>,
                pub witness: ClosureWitness, pub reduced: ScrewBasis,
                pub digest: Blake3, pub frame_digest: Blake3, }",
        ],
        "subgroups/maps.rs" => &["struct JointMap { factors: Vec<(Twist, Parameter)>, }"],
        // Predicate metadata, measured residuals and integer widths never
        // carry spatial poses, vectors or alternative frame storage.
        "predicates.rs" => &[
            "struct InputRange { pub lo: i16, pub hi: i16, }",
            "struct PredicateSpec<'a> { pub id: &'a str, pub polynomial: Polynomial<'a>,
                pub inputs: &'a [InputRange], pub comparator: Comparator,
                pub class: PredicateClass, pub outcome: &'a str, }",
            "struct Predicate<'a> { spec: PredicateSpec<'a>, budget_bits: usize, operations: usize, }",
            "struct Decision { pub sign: Sign, pub accepted: bool, pub route: Route,
                pub rounded: f32, pub bound: f32, }",
            "struct Dyadic { pub coefficient: Int, pub exponent: i32, pub peak_bits: usize, }",
        ],
        "predicates/budget.rs" => &["struct Width { scale: i32, upper: i32, terms: Int, }"],
        "predicates/guarded.rs" => &["struct Estimate { value: f32, absolute: f32, safe: bool, }"],
        // Opt-in test metadata may reference host operations, but may
        // neither introduce nor hide additional geometry storage.
        "testkit/mod.rs" => &[
            "struct Ops { pub compose: fn(Se3, Se3) -> Result<Se3, LieError>,
                 pub coad: fn(Twist, Wrench) -> Wrench, pub bracket: fn(Twist, Twist) -> Twist,
                 pub se2_column: fn([f64; 2]) -> [f64; 2],
                 pub curvature_bracket: fn(i8) -> i8,
                 pub coadjoint: fn(Se3, Wrench) -> Wrench,
                 pub move_load: fn(Se3, Wrench) -> Result<Wrench, LieError>,
                 pub axis: fn(Isometry, Vec3) -> Vec3, pub twist: fn(Vec3, Vec3) -> Twist,
                 mutation: Option<MutationId>, }",
            "struct LawSpec { pub id: LawId, pub group: Group, pub cases: u32, pub tol_ulp: u32,
                 pub scalar: Scalar, pub expected_refusals: &'static [(Boundary, RefusalKind)],
                 pub seed: u64, pub threads: u8, pub ops: Ops, }",
        ],
        "testkit/generate.rs" => &[
            "struct Case { pub index: u32, pub seed: u64, pub law: LawId, pub group: Group,
                 pub boundary: Option<Boundary>, pub ops: Ops, }",
        ],
        "testkit/metrics.rs" => &[
            "struct Residual { pub ulp: f64, pub component: usize, pub left: u64, pub right: u64, }",
        ],
        "testkit/runner.rs" => &[
            "struct LawReport { pub spec: LawSpec, pub cases: u32, pub boundary: u32,
                 pub refused_expected: u32, pub worst: Option<(u32, Residual)>,
                 pub first_failure: Option<(u32, Failure)>, pub wall: Duration, }",
        ],
        "isometry.rs" => &[
            "struct Isometry { p: Mat3, t: Vec3, det: Parity, }",
            "struct MirroredJoint { pub axis: Vec3, pub sign: JointSign, }",
        ],
        "frames.rs" => &[
            "struct $name<F: Frame>($value, In<F>);",
            "in_frame!(TwistIn, Twist);",
            "in_frame!(WrenchIn, Wrench);",
            "in_frame!(PointIn, Vec3);",
            "in_frame!(ForceIn, Vec3);",
            "in_frame!(VelocityIn, Vec3);",
            "struct Transform<A: Frame, B: Frame>(Se3, In<(A, B)>);",
            "struct TwistMap<A: Frame, B: Frame>(Transform<A, B>);",
            "struct WrenchPushforward<A: Frame, B: Frame>(Transform<A, B>);",
            "struct WrenchPullback<A: Frame, B: Frame>(Transform<A, B>);",
            "struct FrameTag(pub u32);",
            "struct Tagged<T> { pub frame: FrameTag, pub value: T, }",
            "struct TaggedTransform { pub a: FrameTag, pub b: FrameTag, pub motor: Se3, }",
            "struct JointForces(Vec<f64>);",
            "struct ScrewJacobian<F: Frame>(Vec<TwistIn<F>>);",
            "struct PointJacobian<F: Frame> { point: PointIn<F>, columns: Vec<VelocityIn<F>>, }",
        ],
        _ => &[],
    }
}

fn type_declarations(path: &str) -> &'static [&'static str] {
    match path {
        "connection.rs" => &[
            "type AlgebraOf<G, S> = <<G as LieGroup>::Algebra as ConnectionAlgebra>::Coordinates<S>;",
        ],
        "frames.rs" => &[
            "type In<F> = PhantomData<fn(F) -> F>;",
            "type AdjointMap<A, B> = TwistMap<A, B>;",
        ],
        "predicates.rs" => &["type Sign = Ordering;"],
        "subgroups.rs" => &[
            "type Screw = [Q; 6];",
            "type Direction = [Q; 3];",
            "type Constants = Vec<Vec<Vec<Q>>>;",
        ],
        _ => &[],
    }
}

// Lex Rust source while stripping `//` line comments, nested `/* ... */` block
// comments, string/raw-string/byte-string literals, and char literals so a `//`
// inside a block comment or doc string cannot hide a declaration.
fn lex_words(source: &str) -> Vec<String> {
    let bytes = source.as_bytes();
    let len = bytes.len();
    let mut i = 0usize;
    let mut words = Vec::new();

    while i < len {
        let b = bytes[i];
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
                if bytes[i] == b'/' && i + 1 < len && bytes[i + 1] == b'*' {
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
                words.push("<lit>".to_owned());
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
                if bytes[i] == b'"' {
                    i += 1;
                    break;
                }
                i += 1;
            }
            words.push("<lit>".to_owned());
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
            words.push("<lit>".to_owned());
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
                words.push("<lit>".to_owned());
                continue;
            }
            if let Some(ch) = source[i + 1..].chars().next() {
                let after = i + 1 + ch.len_utf8();
                if after < len && bytes[after] == b'\'' {
                    i = after + 1;
                    words.push("<lit>".to_owned());
                    continue;
                }
            }
            let start = i;
            i += 1;
            while i < len && (bytes[i].is_ascii_alphanumeric() || bytes[i] == b'_') {
                i += 1;
            }
            words.push(source[start..i].to_owned());
            continue;
        }
        if b == b'r'
            && i + 2 < len
            && bytes[i + 1] == b'#'
            && (bytes[i + 2].is_ascii_alphabetic() || bytes[i + 2] == b'_')
        {
            let start = i;
            i += 3;
            while i < len && (bytes[i].is_ascii_alphanumeric() || bytes[i] == b'_') {
                i += 1;
            }
            words.push(source[start..i].to_owned());
            continue;
        }
        if b.is_ascii_alphanumeric() || b == b'_' {
            let start = i;
            i += 1;
            while i < len && (bytes[i].is_ascii_alphanumeric() || bytes[i] == b'_') {
                i += 1;
            }
            words.push(source[start..i].to_owned());
            continue;
        }
        if let Some(ch) = source[i..].chars().next() {
            words.push(ch.to_string());
            i += ch.len_utf8();
        } else {
            break;
        }
    }
    words
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum BlockKind {
    TraitOrImpl,
    Other,
}

fn find_matching_brace(words: &[String], open_idx: usize) -> usize {
    let mut depth = 0usize;
    for (idx, word) in words.iter().enumerate().skip(open_idx) {
        if word == "{" {
            depth += 1;
        } else if word == "}" {
            depth -= 1;
            if depth == 0 {
                return idx;
            }
        }
    }
    words.len().saturating_sub(1)
}

fn is_ident_word(word: &str) -> bool {
    let s = word.strip_prefix("r#").unwrap_or(word);
    s.as_bytes()
        .first()
        .is_some_and(|b| b.is_ascii_alphabetic() || *b == b'_')
}

fn contains_raw_float_spatial_storage(slice: &[String]) -> bool {
    let mut float_count = 0usize;
    for (idx, word) in slice.iter().enumerate() {
        if word == "f64" || word == "f32" {
            float_count += 1;
            if idx > 0
                && slice[idx - 1] == "["
                && slice.get(idx + 1).map(String::as_str) == Some(";")
                && let Some(len_word) = slice.get(idx + 2)
                && len_word.parse::<usize>().is_ok_and(|n| n >= 2)
            {
                return true;
            }
        }
    }
    float_count >= 2
}

fn check_enum_variants(path: &str, enum_name: &str, body: &[String]) -> Result<(), String> {
    let mut start = 0usize;
    let mut depth = 0usize;
    let mut i = 0usize;
    while i <= body.len() {
        let at_end = i == body.len();
        let at_comma = !at_end && depth == 0 && body[i] == ",";
        if !at_end && !at_comma {
            match body[i].as_str() {
                "(" | "{" | "[" => depth += 1,
                ")" | "}" | "]" => depth = depth.saturating_sub(1),
                _ => {}
            }
            i += 1;
            continue;
        }
        let variant = &body[start..i];
        if !variant.is_empty() && contains_raw_float_spatial_storage(variant) {
            return Err(format!(
                "{path}: enum `{enum_name}` variant carries raw float spatial storage {:?}",
                &variant[..variant.len().min(14)]
            ));
        }
        i += 1;
        start = i;
    }
    Ok(())
}

fn check_impl(path: &str, source: &str, require_all_types: bool) -> Result<(), String> {
    let mut allowed: Vec<Vec<String>> = declarations(path).iter().map(|s| lex_words(s)).collect();
    let mut allowed_types: Vec<Vec<String>> = type_declarations(path)
        .iter()
        .map(|s| lex_words(s))
        .collect();
    let words = lex_words(source);

    let mut block_stack: Vec<BlockKind> = Vec::new();
    let mut pending_trait_or_impl = false;
    let mut paren_depth = 0usize;
    let mut bracket_depth = 0usize;

    for (i, word) in words.iter().enumerate() {
        let prev = if i > 0 {
            Some(words[i - 1].as_str())
        } else {
            None
        };
        let preceded_by_access = matches!(prev, Some("." | ":"));
        match word.as_str() {
            "(" => {
                paren_depth += 1;
                continue;
            }
            ")" => {
                paren_depth = paren_depth.saturating_sub(1);
                continue;
            }
            "[" => {
                bracket_depth += 1;
                continue;
            }
            "]" => {
                bracket_depth = bracket_depth.saturating_sub(1);
                continue;
            }
            "{" => {
                let kind = if pending_trait_or_impl {
                    BlockKind::TraitOrImpl
                } else {
                    BlockKind::Other
                };
                block_stack.push(kind);
                pending_trait_or_impl = false;
                continue;
            }
            "}" => {
                block_stack.pop();
                pending_trait_or_impl = false;
                continue;
            }
            ";" if paren_depth == 0 && bracket_depth == 0 => {
                pending_trait_or_impl = false;
                continue;
            }
            "trait" if paren_depth == 0 && bracket_depth == 0 && !preceded_by_access => {
                pending_trait_or_impl = true;
                continue;
            }
            "impl"
                if paren_depth == 0
                    && bracket_depth == 0
                    && matches!(
                        prev,
                        None | Some(";" | "}" | "{" | "]" | "unsafe" | "default")
                    ) =>
            {
                pending_trait_or_impl = true;
                continue;
            }
            "fn" if paren_depth == 0 && bracket_depth == 0 => {
                pending_trait_or_impl = false;
                continue;
            }
            _ => {}
        }

        if word == "struct"
            || (word == "in_frame" && words.get(i + 1).map(String::as_str) == Some("!"))
        {
            pending_trait_or_impl = false;
            let tail = &words[i..];
            let Some(index) = allowed.iter().position(|sig| tail.starts_with(sig)) else {
                return Err(format!(
                    "{path}: unrecognized declaration {:?}",
                    &tail[..tail.len().min(14)]
                ));
            };
            allowed.swap_remove(index);
            continue;
        }

        if word == "union"
            && !matches!(prev, Some("." | ":" | "fn" | "let"))
            && words.get(i + 1).is_some_and(|w| is_ident_word(w))
        {
            return Err(format!(
                "{path}: forbidden union declaration {:?}",
                &words[i..words.len().min(i + 8)]
            ));
        }

        if word == "enum" && !preceded_by_access {
            pending_trait_or_impl = false;
            let enum_name = words.get(i + 1).map_or("<anon>", String::as_str);
            let mut j = i + 1;
            while j < words.len() && words[j] != "{" && words[j] != ";" {
                j += 1;
            }
            if j < words.len() && words[j] == "{" {
                let close = find_matching_brace(&words, j);
                check_enum_variants(path, enum_name, &words[j + 1..close])?;
            }
            continue;
        }

        if word == "type" && !preceded_by_access {
            let in_trait_or_impl = block_stack.last() == Some(&BlockKind::TraitOrImpl);
            if in_trait_or_impl {
                let mut semi = i + 1;
                let mut nest = 0usize;
                while semi < words.len() {
                    match words[semi].as_str() {
                        "[" | "(" | "{" => nest += 1,
                        "]" | ")" | "}" => nest = nest.saturating_sub(1),
                        ";" if nest == 0 => break,
                        _ => {}
                    }
                    semi += 1;
                }
                if let Some(eq_off) = words[i + 1..semi].iter().position(|w| w == "=") {
                    let rhs = &words[i + 1 + eq_off + 1..semi];
                    if contains_raw_float_spatial_storage(rhs) {
                        return Err(format!(
                            "{path}: associated type carries raw float spatial storage {:?}",
                            &words[i..semi.min(i + 14)]
                        ));
                    }
                }
            } else {
                let tail = &words[i..];
                let Some(index) = allowed_types.iter().position(|sig| tail.starts_with(sig)) else {
                    return Err(format!(
                        "{path}: unrecognized type alias {:?}",
                        &tail[..tail.len().min(14)]
                    ));
                };
                allowed_types.swap_remove(index);
            }
        }
    }

    if !allowed.is_empty() {
        return Err(format!("{path}: stale declarations {allowed:?}"));
    }
    if require_all_types && !allowed_types.is_empty() {
        return Err(format!("{path}: stale type declarations {allowed_types:?}"));
    }
    Ok(())
}

fn check(path: &str, source: &str) -> Result<(), String> {
    check_impl(path, source, false)
}

pub fn assert_host_storage() {
    fn visit(root: &Path, dir: &Path) -> usize {
        let mut n = 0;
        for item in fs::read_dir(dir).expect("read frob-lie sources") {
            let path = item.expect("read entry").path();
            if path.is_dir() {
                n += visit(root, &path);
            } else if path.extension().is_some_and(|ext| ext == "rs") {
                let name = path.strip_prefix(root).unwrap().to_str().unwrap();
                check_impl(name, &fs::read_to_string(&path).expect("read source"), true)
                    .expect("ADR-MARROW-01: storage declaration");
                n += 1;
            }
        }
        n
    }
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("src");
    assert!(visit(&root, &root) > 0, "no Rust sources scanned");
}

#[test]
fn rejects_private_storage_and_disguised_replacements() {
    for source in [
        "struct Point([f64; 3]);",
        "#[repr(C)] pub(crate) struct\nQuat { w: f64, xyz: [f64;3] }",
        "mod hidden { pub struct Pose(Se3); }",
        "in_frame!(FakeIn, [f64; 3]);",
        // Bypass shapes: `//` inside a block comment or doc string, raw idents, unions,
        // type aliases, and enums carrying raw float spatial storage.
        "/* // */ pub struct FakeVec([f64; 3]);",
        "#[doc = \"https://example.com\"] pub struct FakeVec([f64; 3]);",
        "pub struct r#Vec3([f64; 3]);",
        "pub union FakeQuat { q: [f64; 4] }",
        "pub type FakeVec = [f64; 3];",
        "type FakeQuat = (f64, f64, f64, f64);",
        "mod hidden { pub type FakePose = ([f64; 4], [f64; 3]); }",
        "pub fn f(x: impl Copy) -> impl Copy { type FakeVec = [f64; 3]; x }",
        "impl Foo for Bar { type Vec = [f64; 3]; }",
        "pub enum FakePose { Rt([f64; 4], [f64; 3]) }",
        "pub enum FakeVec { V(f64, f64, f64) }",
        "pub enum FakeQuat { Q { w: f64, x: f64, y: f64, z: f64 } }",
    ] {
        assert!(
            check("other.rs", source).is_err(),
            "ADR-MARROW-01 scanner missed disguised storage: {source}"
        );
    }
    // Positive controls: comments, strings, single-scalar enums, and non-spatial associated types.
    for clean in [
        "/* struct NotCode([f64; 3]);\n   type NotAlias = [f64; 3]; */",
        "const DOC: &str = \"struct NotCode([f64; 3]);\";",
        "pub enum ScalarOnly { Unit, Scalar(f64) }",
        "impl LieGroup for So3 { type Algebra = So3Tangent; }",
    ] {
        assert!(
            check("other.rs", clean).is_ok(),
            "ADR-MARROW-01 scanner false-positived on clean source: {clean}"
        );
    }
    let iso = declarations("isometry.rs").join("\n");
    check("isometry.rs", &iso).unwrap();
    for replacement in ["[f64; 3]", "Vec3, xyz: [f64; 3]"] {
        assert!(check("isometry.rs", &iso.replacen("Vec3", replacement, 1)).is_err());
    }
    let frames = declarations("frames.rs").join("\n");
    check("frames.rs", &frames).unwrap();
    assert!(
        check(
            "frames.rs",
            &frames.replace("PointIn, Vec3", "PointIn, [f64; 3]")
        )
        .is_err()
    );
}

#[test]
fn reject_substitution_addition_or_loss_in_every_product_and_pose() {
    for (path, field) in [
        ("se2.rs", "[f64; 2]"),
        ("extended.rs", "So3"),
        ("product.rs", "pub B"),
        ("product/dynamic.rs", "Vec<T>"),
        ("subgroups.rs", "Vec<Screw>"),
        ("subgroups/maps.rs", "Twist"),
    ] {
        let valid = declarations(path).join("\n");
        check(path, &valid).unwrap();
        for invalid in [
            valid.replacen(field, "[f64; 4]", 1),
            format!("{valid}\nstruct Extra(Vec3);"),
            declarations(path)[1..].join("\n"),
        ] {
            assert!(check(path, &invalid).is_err(), "{path} accepted {invalid}");
        }
    }
}

#[test]
fn test_metadata_cannot_substitute_or_hide_host_storage() {
    for (path, field) in [
        ("predicates.rs", "Int"),
        ("predicates/budget.rs", "Int"),
        ("predicates/guarded.rs", "f32"),
        ("testkit/mod.rs", "Twist"),
        ("testkit/generate.rs", "LawId"),
        ("testkit/metrics.rs", "usize"),
        ("testkit/runner.rs", "Duration"),
    ] {
        let valid = declarations(path).join("\n");
        check(path, &valid).unwrap();
        for invalid in [
            valid.replacen(field, "[f64; 3]", 1),
            valid.replacen('}', "private: Quat, }", 1),
            format!("{valid}\nstruct Hidden([f64; 6]);"),
            declarations(path)[1..].join("\n"),
        ] {
            assert!(check(path, &invalid).is_err(), "{path} accepted {invalid}");
        }
    }
}
