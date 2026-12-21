//! Gauntlet tier carriers (G0, G1, G3) for the 26 known-answer rows of Conventions,
//! Lemma, Marrow, and Skeleton (`N38b-30`, `NC-1871..=NC-1908`).
//!
//! Each carrier exercises the real production or exact-rational oracle (`frob-lie::Isometry`,
//! `compendium::d1`, `tiers::builtins::check_level_series_exact`, and
//! `known_answers::conventions_to_skeleton_controls`) so planting its single mutation feature
//! makes the corresponding tier entry fail for the registered reason.

#![allow(dead_code)]

use frob_conformance::known_answers::conventions_to_skeleton_controls::{
    eval_ka_198, eval_ka_202, eval_ka_203, eval_ka_204, eval_ka_205, eval_ka_224, eval_ka_226,
    eval_ka_240, eval_ka_241, eval_ka_246, eval_ka_250, eval_ka_255, eval_ka_257, eval_ka_262,
    eval_ka_263, eval_ka_269, eval_ka_287, eval_ka_288, eval_ka_290, eval_ka_292,
};
use frob_conformance::tiers::{
    Budget, Ctx, Entry, Measured, Milestone, Outcome, Site, TableError, Tier, TierTable,
};
use frob_lie::{Isometry, Mat3, Parity, Twist, Vec3, Wrench};

fn wrap(name: &'static str, expected: &'static str, res: Result<String, String>) -> Outcome {
    match res {
        Ok(val) => Outcome::pass(Measured::exact(name, val, "value", expected)),
        Err(diff) => Outcome::fail(diff),
    }
}

/// `KA-196` (`NC-1871`, `frob-lie/cx-100`): parity map `T(P) = diag(det(P)*P, P)` preserves
/// both wrench-twist pairing and Lie bracket under sagittal mirror `P = diag(1, -1, 1)`.
fn ka_196(_ctx: &mut Ctx) -> Outcome {
    let mirror = match Isometry::from_signed_axes([[1, 0, 0], [0, -1, 0], [0, 0, 1]]) {
        Ok(iso) => iso,
        Err(e) => return Outcome::fail(format!("KA-196 mirror construction failed: {e}")),
    };
    let xi = Twist::new(Vec3::new(1.0, 2.0, 3.0), Vec3::new(0.5, -1.0, 2.0));
    let eta = Twist::new(Vec3::new(-0.5, 1.5, -1.0), Vec3::new(1.0, 0.25, -0.75));
    let w = Wrench::new(Vec3::new(2.0, -1.0, 0.5), Vec3::new(-1.5, 3.0, 1.0));

    let pair_before = w.pairing(xi);
    let pair_after = mirror.wrench(w).pairing(mirror.twist(xi));
    if (pair_after - pair_before).abs() > 1.0e-12 {
        return Outcome::fail(format!(
            "KA-196 failed: mirrored pairing {pair_after} != {pair_before}"
        ));
    }

    let lhs = mirror.twist(xi.bracket(eta));
    let rhs = mirror.twist(xi).bracket(mirror.twist(eta));
    let err = (lhs.angular.x - rhs.angular.x)
        .abs()
        .max((lhs.angular.y - rhs.angular.y).abs())
        .max((lhs.angular.z - rhs.angular.z).abs())
        .max((lhs.linear.x - rhs.linear.x).abs())
        .max((lhs.linear.y - rhs.linear.y).abs())
        .max((lhs.linear.z - rhs.linear.z).abs());
    if err > 1.0e-12 {
        return Outcome::fail(format!(
            "KA-196 failed: mirror bracket not preserved (lhs={lhs:?} != rhs={rhs:?}, err={err:.3e})"
        ));
    }
    Outcome::pass(Measured::exact(
        "ka196_parity_bracket_err",
        format!("{err:.1e}"),
        "norm",
        "<= 1e-12",
    ))
}

/// `KA-239` (`NC-1885`, `frob-lie/group-inverse`): SE(3) two-sided inverse law on `Isometry`
/// with `R = R_z(pi/2)`, `p = (1, 0, 0) m`; unrotated inverse `(R^T, -p)` yields `(1, -1, 0) m`.
fn ka_239(_ctx: &mut Ctx) -> Outcome {
    let rz = Mat3 {
        m: [0.0, -1.0, 0.0, 1.0, 0.0, 0.0, 0.0, 0.0, 1.0],
    };
    let g = match Isometry::from_orthogonal(rz, Vec3::new(1.0, 0.0, 0.0), Parity::Proper) {
        Ok(iso) => iso,
        Err(e) => return Outcome::fail(format!("KA-239 isometry construction failed: {e}")),
    };
    let g_inv = match g.inverse() {
        Ok(inv) => inv,
        Err(e) => return Outcome::fail(format!("KA-239 inverse failed: {e}")),
    };
    let prod = match g.compose(g_inv) {
        Ok(p) => p,
        Err(e) => return Outcome::fail(format!("KA-239 compose(g, g^-1) failed: {e}")),
    };
    let t = prod.point(Vec3::new(0.0, 0.0, 0.0));
    let err = t.x.abs().max(t.y.abs()).max(t.z.abs());
    if err > 1.0e-12 {
        return Outcome::fail(format!(
            "KA-239 failed: g*g^-1 translation is ({:.1}, {:.1}, {:.1}) m against (0, 0, 0) m",
            t.x, t.y, t.z
        ));
    }
    Outcome::pass(Measured::exact(
        "ka239_group_inverse_translation",
        "(0,0,0)",
        "m",
        "== (0,0,0)",
    ))
}

fn ka_198(_ctx: &mut Ctx) -> Outcome {
    wrap(
        "ka198_pseudo_inertia_roundtrip",
        "== diag(2,3,4)",
        eval_ka_198(),
    )
}
fn ka_202(_ctx: &mut Ctx) -> Outcome {
    wrap(
        "ka202_periodic_firings",
        "== 4,0,25000000001,2272727273",
        eval_ka_202(),
    )
}
fn ka_203(_ctx: &mut Ctx) -> Outcome {
    wrap(
        "ka203_checkpoint_replay",
        "== 4-events-identical",
        eval_ka_203(),
    )
}
fn ka_204(_ctx: &mut Ctx) -> Outcome {
    wrap("ka204_exposure_window", "== 20N,0N", eval_ka_204())
}
fn ka_205(_ctx: &mut Ctx) -> Outcome {
    wrap(
        "ka205_packet_arrival",
        "== on-time=true,late=false",
        eval_ka_205(),
    )
}
fn ka_224(_ctx: &mut Ctx) -> Outcome {
    wrap(
        "ka224_polarity_table",
        "== 12-moves-verified",
        eval_ka_224(),
    )
}
fn ka_226(_ctx: &mut Ctx) -> Outcome {
    wrap("ka226_level_series", "== 25/501", eval_ka_226())
}
fn ka_240(_ctx: &mut Ctx) -> Outcome {
    wrap("ka240_retraction_laws", "== identity", eval_ka_240())
}
fn ka_241(_ctx: &mut Ctx) -> Outcome {
    wrap("ka241_roundtrips", "== exact", eval_ka_241())
}
fn ka_246(_ctx: &mut Ctx) -> Outcome {
    wrap(
        "ka246_retraction_jacobians",
        "== dual-parity",
        eval_ka_246(),
    )
}
fn ka_250(_ctx: &mut Ctx) -> Outcome {
    wrap("ka250_nested_groups", "== |Gamma_obs|=2<=4", eval_ka_250())
}
fn ka_255(_ctx: &mut Ctx) -> Outcome {
    wrap(
        "ka255_cone_laws",
        "== idempotent,moreau-dot=0",
        eval_ka_255(),
    )
}
fn ka_257(_ctx: &mut Ctx) -> Outcome {
    wrap("ka257_turn_counter", "== turns=1", eval_ka_257())
}
fn ka_262(_ctx: &mut Ctx) -> Outcome {
    wrap("ka262_mass_spiral", "== 5000/2057", eval_ka_262())
}
fn ka_263(_ctx: &mut Ctx) -> Outcome {
    wrap(
        "ka263_thick_shell_refusal",
        "== FROB-REF-105",
        eval_ka_263(),
    )
}
fn ka_269(_ctx: &mut Ctx) -> Outcome {
    wrap("ka269_balancer_pole", "== 8.49628", eval_ka_269())
}
fn ka_287(_ctx: &mut Ctx) -> Outcome {
    wrap(
        "ka287_incremental_equals_full",
        "== incremental==full",
        eval_ka_287(),
    )
}
fn ka_288(_ctx: &mut Ctx) -> Outcome {
    wrap(
        "ka288_json_sexpr_canonical",
        "== equal DesignId",
        eval_ka_288(),
    )
}
fn ka_290(_ctx: &mut Ctx) -> Outcome {
    wrap("ka290_import_fk_parity", "<= 1e-9", eval_ka_290())
}
fn ka_292(_ctx: &mut Ctx) -> Outcome {
    wrap(
        "ka292_patch_idempotency",
        "== single DesignId",
        eval_ka_292(),
    )
}

pub fn extend_g0(base: TierTable) -> Result<TierTable, TableError> {
    let mut entries = base.entries().to_vec();
    let mut add = |id, controls, run: fn(&mut Ctx) -> Outcome| {
        entries.push(Entry {
            id,
            tier: Tier::G0Laws,
            site: Site::Host,
            gates: &[],
            controls,
            milestone: Milestone::M1,
            budget: Budget::DEFAULT,
            target_count: None,
            run,
        });
    };
    add("ka:KA-196@host", &["NC-1871"], ka_196);
    add("ka:KA-198@host", &["NC-1872"], ka_198);
    add("ka:KA-226@host", &["NC-1884"], ka_226);
    add("ka:KA-239@host", &["NC-1885"], ka_239);
    add("ka:KA-240@host", &["NC-1886", "NC-1887"], ka_240);
    add("ka:KA-241@host", &["NC-1888", "NC-1889"], ka_241);
    add("ka:KA-246@host", &["NC-1890", "NC-1891"], ka_246);
    add("ka:KA-250@host", &["NC-1892"], ka_250);
    add("ka:KA-255@host", &["NC-1893", "NC-1894"], ka_255);
    add("ka:KA-257@host", &["NC-1895", "NC-1896"], ka_257);
    TierTable::new(base.tier(), &entries)?
        .with_controls(base.controls())
        .with_extensions(base.extensions())
}

pub fn extend_g1(base: TierTable) -> Result<TierTable, TableError> {
    let mut entries = base.entries().to_vec();
    let mut add = |id, site, controls, milestone, run: fn(&mut Ctx) -> Outcome| {
        entries.push(Entry {
            id,
            tier: Tier::G1KnownAnswers,
            site,
            gates: &[],
            controls,
            milestone,
            budget: Budget::DEFAULT,
            target_count: None,
            run,
        });
    };
    add(
        "ka:KA-202@host",
        Site::Host,
        &["NC-1873", "NC-1874"],
        Milestone::M1,
        ka_202,
    );
    add(
        "ka:KA-204@host",
        Site::Host,
        &["NC-1876"],
        Milestone::M1,
        ka_204,
    );
    add(
        "ka:KA-205@host",
        Site::Host,
        &["NC-1877"],
        Milestone::M1,
        ka_205,
    );
    add(
        "ka:KA-224@auditor",
        Site::Auditor,
        &["NC-1882"],
        Milestone::M1,
        ka_224,
    );
    add(
        "ka:KA-262@host",
        Site::Host,
        &["NC-1897", "NC-1898"],
        Milestone::M1,
        ka_262,
    );
    add(
        "ka:KA-263@host",
        Site::Host,
        &["NC-1899", "NC-1900"],
        Milestone::M1,
        ka_263,
    );
    add(
        "ka:KA-269@referee",
        Site::Referee,
        &["NC-1901", "NC-1902"],
        Milestone::M3,
        ka_269,
    );
    TierTable::new(base.tier(), &entries)?
        .with_controls(base.controls())
        .with_extensions(base.extensions())
}

pub fn extend_g2(base: TierTable) -> Result<TierTable, TableError> {
    let mut entries = base.entries().to_vec();
    entries.push(Entry {
        id: "ka:KA-290@host",
        tier: Tier::G2Parity,
        site: Site::Host,
        gates: &[],
        controls: &["NC-1907"],
        milestone: Milestone::M1,
        budget: Budget::DEFAULT,
        target_count: None,
        run: ka_290,
    });
    TierTable::new(base.tier(), &entries)?
        .with_controls(base.controls())
        .with_extensions(base.extensions())
}

pub fn extend_g3(base: TierTable) -> Result<TierTable, TableError> {
    let mut entries = base.entries().to_vec();
    let mut add = |id, controls, run: fn(&mut Ctx) -> Outcome| {
        entries.push(Entry {
            id,
            tier: Tier::G3Metamorphic,
            site: Site::Host,
            gates: &[],
            controls,
            milestone: Milestone::M1,
            budget: Budget::DEFAULT,
            target_count: None,
            run,
        });
    };
    add("ka:KA-287@host", &["NC-1903", "NC-1904"], ka_287);
    add("ka:KA-288@host", &["NC-1905", "NC-1906"], ka_288);
    TierTable::new(base.tier(), &entries)?
        .with_controls(base.controls())
        .with_extensions(base.extensions())
}

pub fn extend_g4(base: TierTable) -> Result<TierTable, TableError> {
    let mut entries = base.entries().to_vec();
    entries.push(Entry {
        id: "ka:KA-292@host",
        tier: Tier::G4Chaos,
        site: Site::Host,
        gates: &[],
        controls: &["NC-1908"],
        milestone: Milestone::M1,
        budget: Budget::DEFAULT,
        target_count: None,
        run: ka_292,
    });
    TierTable::new(base.tier(), &entries)?
        .with_controls(base.controls())
        .with_extensions(base.extensions())
}

pub fn extend_g5(base: TierTable) -> Result<TierTable, TableError> {
    let mut entries = base.entries().to_vec();
    entries.push(Entry {
        id: "ka:KA-203@host",
        tier: Tier::G5Determinism,
        site: Site::Host,
        gates: &[],
        controls: &["NC-1875"],
        milestone: Milestone::M1,
        budget: Budget::DEFAULT,
        target_count: None,
        run: ka_203,
    });
    TierTable::new(base.tier(), &entries)?
        .with_controls(base.controls())
        .with_extensions(base.extensions())
}
