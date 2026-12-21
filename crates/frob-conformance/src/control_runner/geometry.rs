//! Exact replay of the two synthetic C-03 design defects. Malformed
//! fixtures are stale. A well-formed repaired design is a missed plant.

use super::{Control, ControlEval, ControlRunnerConfig, verify_synthetic_fixture};
use crate::compendium::{
    d1,
    rat::{Rat, mat3_eye, mat3_scale, r, ri, vec3_zero},
};
use frob_core::json::{Json, Limits, admit};

const SUPPORT: &str = "SPEC-C-03:cx-021";
const SHELL: &str = "SPEC-C-03:cx-022";

pub(super) fn recognizes(target: &str) -> bool {
    matches!(target, SUPPORT | SHELL)
}

pub(super) fn evaluate(ctrl: &Control, config: &ControlRunnerConfig) -> ControlEval {
    let Some(name) = &ctrl.fixture else {
        return stale("missing mechanical fixture");
    };
    let path = match verify_synthetic_fixture(&config.workspace_root, name) {
        Ok(path) => path,
        Err(why) => return ControlEval::Stale { detail: why },
    };
    match std::fs::read(path) {
        Ok(bytes) => check(&ctrl.target, &bytes),
        Err(e) => ControlEval::Stale {
            detail: e.to_string(),
        },
    }
}

fn stale(why: &str) -> ControlEval {
    ControlEval::Stale {
        detail: why.to_owned(),
    }
}

fn read_si(v: &Json<'_>, key: &str, scale: i64) -> Option<Rat> {
    let value = v.get(key)?.as_int53().ok()?;
    (value > 0).then(|| r(value, scale))
}

fn check(target: &str, bytes: &[u8]) -> ControlEval {
    let Ok(doc) = admit(bytes, &Limits::default()) else {
        return stale("invalid geometry fixture");
    };
    let v = doc.root();
    // `kind` is the oracle scanner's plant header and `fixture_kind` the origin lint's; both must say synthetic.
    if v.get("kind").and_then(|x| x.as_str()) != Some("synthetic")
        || v.get("fixture_kind").and_then(|x| x.as_str()) != Some("synthetic")
        || v.get("plant").and_then(|x| x.as_str()) != Some(target)
    {
        return stale("expected matching synthetic mechanical plant");
    }
    match target {
        SUPPORT => support(v),
        SHELL => shell(v),
        _ => None,
    }
    .unwrap_or_else(|| stale("malformed mechanical quantities"))
}

fn support(v: &Json<'_>) -> Option<ControlEval> {
    if v.as_object()?.len() != 6 {
        return None;
    }
    let m = read_si(v, "mass_g", 1000)?;
    let radius = read_si(v, "radius_mm", 1000)?;
    let moment = read_si(v, "isotropic_moment_g_mm2", 1_000_000_000)?;
    let i = mat3_scale(&moment, &mat3_eye());
    let o = vec3_zero();
    let p = d1::pseudo_inertia_from_rotational(&m, &o, &i);
    let lhs = d1::mass_support_lhs(&o, &o, &m, &i);
    let rhs = &radius * &radius;
    let positive = d1::pseudo_inertia_is_consistent(&p);
    let fits = d1::mass_support_holds(&o, &o, &m, &i, &radius);
    if positive && !fits && lhs > rhs {
        Some(ControlEval::Failed {
            observed: format!(
                "CX-021 positive inertia violates mass support: {lhs} exceeds {rhs} m²"
            ),
        })
    } else {
        Some(ControlEval::DidNotFail {
            detail: format!("positive={positive}, fits={fits}, lhs={lhs}, rhs={rhs}"),
        })
    }
}

fn shell(v: &Json<'_>) -> Option<ControlEval> {
    if v.as_object()?.len() != 9 {
        return None;
    }
    let x = read_si(v, "length_mm", 1000)?;
    let y = read_si(v, "width_mm", 1000)?;
    let z = read_si(v, "height_mm", 1000)?;
    let wall = read_si(v, "wall_um", 1_000_000)?;
    let density = read_si(v, "density_kg_m3", 1)?;
    let declared = read_si(v, "declared_mass_g", 1000)?;
    let twice = &wall * &ri(2);
    if [&x, &y, &z].iter().any(|&d| d <= &twice) {
        return None;
    }
    let solid = d1::solid_box_pseudo_inertia(&x, &y, &z, &density);
    let shell = d1::box_shell_pseudo_inertia(&x, &y, &z, &wall, &density);
    let full = &solid[3][3];
    let thin = &shell[3][3];
    if &declared == full && full > thin && d1::pseudo_inertia_is_consistent(&shell) {
        Some(ControlEval::Failed {
            observed: format!("CX-022 declared solid mass {full} kg exceeds shell mass {thin} kg"),
        })
    } else {
        Some(ControlEval::DidNotFail {
            detail: format!("declared={declared}, solid={full}, shell={thin}"),
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    const A: &str = include_str!("../../fixtures/marrow-plants/cx-021.json");
    const B: &str = include_str!("../../fixtures/marrow-plants/cx-022.json");

    #[test]
    fn exact_mechanical_plants_require_both_violations() {
        for (target, bytes, observation) in [
            (
                SUPPORT,
                A,
                "CX-021 positive inertia violates mass support: 3/250 exceeds 1/100 m²",
            ),
            (
                SHELL,
                B,
                "CX-022 declared solid mass 324/5 kg exceeds shell mass 275967/80000 kg",
            ),
        ] {
            assert_eq!(
                check(target, bytes.as_bytes()),
                ControlEval::Failed {
                    observed: observation.into()
                }
            );
            assert!(matches!(
                check(target, bytes.replace("synthetic", "unknown").as_bytes()),
                ControlEval::Stale { .. }
            ));
        }
        assert!(matches!(
            check(SUPPORT, B.as_bytes()),
            ControlEval::Stale { .. }
        ));
        assert!(matches!(
            check(SHELL, B.replace("2500", "100000").as_bytes()),
            ControlEval::Stale { .. }
        ));
        assert!(matches!(
            check(SUPPORT, A.replace("8000000", "6000000").as_bytes()),
            ControlEval::DidNotFail { .. }
        ));
        assert!(matches!(
            check(SHELL, B.replace("64800", "3450").as_bytes()),
            ControlEval::DidNotFail { .. }
        ));
    }
}
