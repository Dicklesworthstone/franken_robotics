#![forbid(unsafe_code)]

//! Owned integration test for `RCB-07E` AC1/AC6: composing `frob-mission::exact` with
//! `AU-05` `frob_mission::revalidate::Provenance` incremental provenance invalidation.

use frob_mission::revalidate::{FieldRef, Provenance};

#[test]
fn provenance_semiring_absorbs_redundant_terms_and_tracks_minimal_antichain() {
    let f_mass = FieldRef::new("chassis.mass_kg").expect("field");
    let f_wheel = FieldRef::new("front.wheel_radius_m").expect("field");
    let f_paint = FieldRef::new("chassis.color").expect("field");

    let p1 = Provenance::product([f_mass.clone(), f_wheel.clone()]);
    let p2 = Provenance::product([f_mass.clone(), f_wheel.clone(), f_paint.clone()]);

    // Disjunction absorbs superset `{mass, wheel, paint}` because `{mass, wheel}` already suffices
    let combined = p1.or(p2);
    assert_eq!(combined.terms().len(), 1);
    let only_term = combined.terms().iter().next().expect("minimal term");
    assert!(only_term.contains(&f_mass));
    assert!(only_term.contains(&f_wheel));
    assert!(!only_term.contains(&f_paint));
}
