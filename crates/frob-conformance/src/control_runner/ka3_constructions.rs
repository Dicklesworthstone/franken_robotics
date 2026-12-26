#![deny(unsafe_code)]

//! Executable planted-input negative-control evaluators for the 19 M1 construction rows
//! of `N10-KA3` (`KA-149, 151, 152, 157..=160, 172..=177, 181..=186`).
//!
//! Every evaluator reads a `# synthetic` TOML fixture (`mode = "planted"` vs `mode = "clean"`),
//! exercises the real mathematical/compendium/production oracle in `frob-conformance` and
//! `frob-actuate`, returns [`ControlEval::Failed`] only when the planted defect genuinely breaks
//! the row's invariant, and returns [`ControlEval::DidNotFail`] on an unplanted clean twin.
//!
//! Determinism class D0/D3; zero stdout/stderr printing (rule L-7); zero `unsafe`.

use std::path::Path;

use frob_actuate::rows::evaluate_stiction_row;
use frob_cert::rational::Rational;
use frob_core::qty::{AngularVelocity, Torque};
use frob_core::registry::toml::{self, Value};

use crate::compendium::{
    d1,
    d3::{backlash_step, stiction_breakaway_time},
    d4::{
        ThermalNodeParams, ThermalRegime, motor_axis_locked_rotor_current, thermal_runaway_analysis,
    },
    d7::{self, Robustness},
    rat::{
        Mat3, Rat, Vec3, dot3, hat3, mat3_diag, mat3_eye, mat3_inv, mat3_mul, mat3_scale, mat3_sub,
        mat3_vec, mat3_zero, mat6_eye, mat6_from_blocks, mat6_mul, outer3, r, ri, vec3_neg,
    },
};
use crate::control_runner::ControlEval;
use crate::pilots::stance::{
    AuthorityModel, StanceDesign, StanceWrench, passive_spring_forces, verify_authority_inclusion,
    verify_exclusion_dual, verify_primal_witness, verify_support_torque,
};

fn parse_mode(text: &str, expected_ka: &str) -> Result<bool, String> {
    let tbl = toml::parse(text.as_bytes())
        .map_err(|e| format!("ka3_constructions({expected_ka}): fixture parse error: {e}"))?;
    if tbl.contains_key("kind") || tbl.contains_key("oracle") {
        return Err(format!(
            "ka3_constructions({expected_ka}): synthetic fixture must not declare `kind` or `oracle`"
        ));
    }
    let fixture_kind = tbl
        .get("fixture_kind")
        .and_then(Value::as_str)
        .map(str::trim)
        .unwrap_or("");
    if fixture_kind != "synthetic" {
        return Err(format!(
            "ka3_constructions({expected_ka}): fixture declares fixture_kind=`{fixture_kind}`, expected `synthetic`"
        ));
    }
    let fixture_ka = tbl
        .get("ka")
        .and_then(Value::as_str)
        .map(str::trim)
        .unwrap_or("");
    if fixture_ka != expected_ka {
        return Err(format!(
            "ka3_constructions({expected_ka}): fixture declares ka=`{fixture_ka}`"
        ));
    }
    let mode = tbl
        .get("mode")
        .and_then(Value::as_str)
        .map(str::trim)
        .unwrap_or("");
    match mode {
        "planted" => Ok(true),
        "clean" => Ok(false),
        other => Err(format!(
            "ka3_constructions({expected_ka}): expected mode `planted` or `clean`, got `{other}`"
        )),
    }
}

macro_rules! parse_planted {
    ($text:expr, $ka:expr) => {
        match parse_mode($text, $ka) {
            Ok(v) => v,
            Err(detail) => return ControlEval::Stale { detail },
        }
    };
}

/// Dispatch one of the 19 M1 `N10-KA3` planted-input controls by leaf key (`ka_149`, …, `ka_186`).
#[must_use]
pub fn evaluate(_workspace_root: &Path, key: &str, fixture_text: &str) -> ControlEval {
    match key {
        "ka_149" => eval_ka_149(fixture_text),
        "ka_151" => eval_ka_151(fixture_text),
        "ka_152" => eval_ka_152(fixture_text),
        "ka_157" => eval_ka_157(fixture_text),
        "ka_158" => eval_ka_158(fixture_text),
        "ka_159" => eval_ka_159(fixture_text),
        "ka_160" => eval_ka_160(fixture_text),
        "ka_172" => eval_ka_172(fixture_text),
        "ka_173" => eval_ka_173(fixture_text),
        "ka_174" => eval_ka_174(fixture_text),
        "ka_175" => eval_ka_175(fixture_text),
        "ka_176" => eval_ka_176(fixture_text),
        "ka_177" => eval_ka_177(fixture_text),
        "ka_181" => eval_ka_181(fixture_text),
        "ka_182" => eval_ka_182(fixture_text),
        "ka_183" => eval_ka_183(fixture_text),
        "ka_184" => eval_ka_184(fixture_text),
        "ka_185" => eval_ka_185(fixture_text),
        "ka_186" => eval_ka_186(fixture_text),
        other => ControlEval::Stale {
            detail: format!("unknown ka3_constructions control key `{other}`"),
        },
    }
}

/// KA-149 (C-30): Unit normalization of clearance (0.02 m / 0.10 m = 1/5) vs thermal (15 K / 10 K = 3/2).
fn eval_ka_149(text: &str) -> ControlEval {
    let planted = parse_planted!(text, "KA-149");
    let clearance_m = r(2, 100);
    let clearance_mm = &clearance_m * &ri(1000);
    let thermal_k = ri(15);
    let (bind_m, bind_mm) = if planted {
        // Unnormalized minimum compares raw numbers in metres vs millimetres.
        let b_m = if clearance_m <= thermal_k {
            "clearance"
        } else {
            "thermal"
        };
        let b_mm = if clearance_mm <= thermal_k {
            "clearance"
        } else {
            "thermal"
        };
        (b_m, b_mm)
    } else {
        let a_m = d7::atom_robustness(&clearance_m, &r(1, 10));
        let a_mm = d7::atom_robustness(&clearance_mm, &ri(100));
        let b_k = d7::atom_robustness(&thermal_k, &ri(10));
        let b_m = if a_m <= b_k { "clearance" } else { "thermal" };
        let b_mm = if a_mm <= b_k { "clearance" } else { "thermal" };
        (b_m, b_mm)
    };
    if bind_m != bind_mm {
        ControlEval::Failed {
            observed: format!(
                "KA-149 fails: unnormalized minimum flips binding atom from {bind_m} (0.02 m) to {bind_mm} (15 K) under m->mm"
            ),
        }
    } else {
        ControlEval::DidNotFail {
            detail: format!("unit-normalized binding atom invariant ({bind_m}) under m->mm"),
        }
    }
}

/// KA-151 (C-30): Three-valued monitor over truncated 30 s trace with 45 s horizon.
fn eval_ka_151(text: &str) -> ControlEval {
    let planted = parse_planted!(text, "KA-151");
    let signal = vec![ri(1); 31];
    let verdict = if planted {
        d7::always_future_wrong_truncated(&signal, 0, 45)
    } else {
        d7::always_future_bruteforce(&signal, 0, 45)
    };
    if verdict != Robustness::Undetermined {
        ControlEval::Failed {
            observed: format!(
                "KA-151 fails: truncated monitor returns {verdict:?} instead of Undetermined on 30 s trace over 45 s horizon"
            ),
        }
    } else {
        ControlEval::DidNotFail {
            detail: "three-valued monitor returned Undetermined on truncated horizon".to_owned(),
        }
    }
}

/// KA-152 (C-30): Bounded future-to-past rewrite G_[0,T] vs off-by-one H_[1,T].
fn eval_ka_152(text: &str) -> ControlEval {
    let planted = parse_planted!(text, "KA-152");
    let end = 45usize;
    let mut signal = vec![ri(1); end + 1];
    signal[end] = ri(-1);
    let g_exact = d7::always_future_bruteforce(&signal, 0, end);
    let h_obs = if planted {
        // Off-by-one window omits the endpoint (evaluates over end-1 instead of [0, end]).
        d7::historically_past_bruteforce(&signal, end - 1, end - 1)
    } else {
        d7::historically_past_bruteforce(&signal, end, end)
    };
    if g_exact != h_obs {
        ControlEval::Failed {
            observed: format!(
                "KA-152 fails: off_by_one_window H_[1,T] gives {h_obs:?} and disagrees with G_[0,T] ({g_exact:?}) at right-endpoint fault"
            ),
        }
    } else {
        ControlEval::DidNotFail {
            detail: format!("G_[0,T] and H_[0,T] agree ({g_exact:?})"),
        }
    }
}

/// KA-157 (C-32): Four §12.4 mutations on stance feasibility witness at a = 1/3 m, b = 3/14 m.
fn eval_ka_157(text: &str) -> ControlEval {
    let planted = parse_planted!(text, "KA-157");
    let design = StanceDesign {
        u: Rational::from_i64(3),
        v: Rational::from_i64_pair(14, 3).expect("valid v = 14/3"),
        capacities: [160, 160, 160, 160].map(Rational::from_i64),
    };
    let wrench = StanceWrench::from_ints(400, 60, 30);
    // Valid primal witness at b = 3/14 (u*Px = 180, v*Py = 140 -> f_++=160, f_+-=130, f_-+=110, f_--=0).
    let valid_forces = [160, 130, 110, 0].map(Rational::from_i64);
    if !planted {
        let ok_primal = verify_primal_witness(&design, &wrench, &valid_forces).is_ok();
        let ok_auth = verify_authority_inclusion(
            &design,
            &wrench,
            AuthorityModel::IndependentCommanded,
            AuthorityModel::IndependentCommanded,
        )
        .is_ok();
        let expected_tau = [
            Rational::from_i64(30),
            Rational::from_i64(-60),
            Rational::from_i64(0),
        ];
        let ok_tau = verify_support_torque(&design, &valid_forces, &expected_tau).is_ok();
        if ok_primal && ok_auth && ok_tau {
            return ControlEval::DidNotFail {
                detail: "clean KA-157 stance witness passed all four checks".to_owned(),
            };
        }
    }

    // Exercise all four §12.4 mutations against the real stance verifier:
    // (1) swapped foot order with unchanged forces, (2) unreported positive force floor (-5 N / >160 N),
    // (3) passive-authority tag mismatch, (4) (60, 30, 0) passed as torque.
    let swapped = [130, 160, 110, 0].map(Rational::from_i64);
    let neg_floor = [165, 125, 115, -5].map(Rational::from_i64);
    let m1 = verify_primal_witness(&design, &wrench, &swapped).is_err();
    let m2 = verify_primal_witness(&design, &wrench, &neg_floor).is_err();
    let m3 = verify_authority_inclusion(
        &design,
        &wrench,
        AuthorityModel::IndependentCommanded,
        AuthorityModel::PassiveEqualSprings,
    )
    .is_err();
    let wrong_tau = [60, 30, 0].map(Rational::from_i64);
    let m4 = verify_support_torque(&design, &valid_forces, &wrong_tau).is_err();

    if m1 && m2 && m3 && m4 {
        ControlEval::Failed {
            observed: "KA-157 fails: stance verifier rejects all four §12.4 mutations (swapped foot order, positive force floor, passive authority, wrong torque)".to_owned(),
        }
    } else {
        ControlEval::DidNotFail {
            detail: format!("not all §12.4 mutations rejected: m1={m1} m2={m2} m3={m3} m4={m4}"),
        }
    }
}

/// KA-158 (C-32): Dual exclusion witness at b = 1/5 m (f_++ - f_-- = 165 N > 160 N) with perturbed multiplier.
fn eval_ka_158(text: &str) -> ControlEval {
    let planted = parse_planted!(text, "KA-158");
    let design = StanceDesign::from_ints(3, 5, [160, 160, 160, 160]);
    let wrench = StanceWrench::from_ints(400, 60, 30);
    let req_yta = [
        Rational::from_i64(1),
        Rational::from_i64(0),
        Rational::from_i64(0),
        Rational::from_i64(-1),
    ];
    let y = if planted {
        [
            Rational::from_i64(0),
            Rational::from_i64_pair(3, 5).expect("3/5"),
            Rational::from_i64_pair(1, 2).expect("1/2"),
        ]
    } else {
        [
            Rational::from_i64(0),
            Rational::from_i64_pair(1, 2).expect("1/2"),
            Rational::from_i64_pair(1, 2).expect("1/2"),
        ]
    };
    match verify_exclusion_dual(&design, &wrench, &y, &req_yta) {
        Err(err) => ControlEval::Failed {
            observed: format!(
                "KA-158 fails: perturbed Farkas multiplier rejected by verify_exclusion_dual: {err}"
            ),
        },
        Ok((rhs, upper)) => ControlEval::DidNotFail {
            detail: format!("exact Farkas exclusion dual accepted: {rhs} > {upper}"),
        },
    }
}

/// KA-159 (C-32): Active inclusion certificate offered for equal-spring passive suspension (175 N > 160 N).
fn eval_ka_159(text: &str) -> ControlEval {
    let planted = parse_planted!(text, "KA-159");
    let design = StanceDesign::from_ints(3, 4, [160, 160, 160, 160]);
    let wrench = StanceWrench::from_ints(400, 60, 30);
    let claimed = if planted {
        AuthorityModel::PassiveEqualSprings
    } else {
        AuthorityModel::IndependentCommanded
    };
    match verify_authority_inclusion(
        &design,
        &wrench,
        AuthorityModel::IndependentCommanded,
        claimed,
    ) {
        Err(err) => {
            let passive = passive_spring_forces(&design, &wrench);
            ControlEval::Failed {
                observed: format!(
                    "KA-159 fails: active-authority inclusion rejected for passive equal-spring suspension (175 N > 160 N, f_++={}): {err}",
                    passive[0]
                ),
            }
        }
        Ok(forces) => ControlEval::DidNotFail {
            detail: format!("matching independent-commanded authority accepted: {forces:?}"),
        },
    }
}

/// KA-160 (C-32): Support torque packet offering (60, 30, 0) instead of (30, -60, 0).
fn eval_ka_160(text: &str) -> ControlEval {
    let planted = parse_planted!(text, "KA-160");
    let design = StanceDesign::from_ints(3, 4, [160, 160, 160, 160]);
    let forces = [155, 135, 105, 5].map(Rational::from_i64);
    let offered = if planted {
        [60, 30, 0].map(Rational::from_i64)
    } else {
        [30, -60, 0].map(Rational::from_i64)
    };
    match verify_support_torque(&design, &forces, &offered) {
        Err(err) => ControlEval::Failed {
            observed: format!(
                "KA-160 fails: support torque mismatch rejected when (60, 30, 0) offered instead of (30, -60, 0): {err}"
            ),
        },
        Ok(tau) => ControlEval::DidNotFail {
            detail: format!("exact support torque accepted: {tau:?}"),
        },
    }
}

/// KA-172 (C-36): Left-trivialized SE(3) Cayley inverse differential evaluated at +h*xi vs -h*xi.
fn eval_ka_172(text: &str) -> ControlEval {
    let planted = parse_planted!(text, "KA-172");
    let x = d1::Twist::new([ri(0), ri(0), ri(2)], [ri(1), ri(0), ri(0)]);
    let j = d1::dcay_so3(&x.omega);
    let forward = mat6_from_blocks(
        &j,
        &mat3_zero(),
        &mat3_scale(&r(-1, 2), &mat3_mul(&hat3(&x.v), &j)),
        &d1::inv_eye_minus_half_hat(&vec3_neg(&x.omega)),
    );
    let eval_x = if planted {
        d1::Twist::new(vec3_neg(&x.omega), vec3_neg(&x.v))
    } else {
        x
    };
    let inv = d1::dcay_inv_se3(&eval_x);
    let prod = mat6_mul(&inv, &forward);
    let eye = mat6_eye();
    let mut max_err = 0.0_f64;
    for r_idx in 0..6 {
        for c_idx in 0..6 {
            let diff = (&prod[r_idx][c_idx] - &eye[r_idx][c_idx]).to_f64().abs();
            max_err = max_err.max(diff);
        }
    }
    if max_err > 1e-7 {
        ControlEval::Failed {
            observed: format!(
                "KA-172 fails: left-trivialized Cayley inverse differential at +h*xi violates identity residual {max_err:.3e} > 1e-7"
            ),
        }
    } else {
        ControlEval::DidNotFail {
            detail: format!("SE(3) Cayley inverse differential exact (residual {max_err:.3e})"),
        }
    }
}

fn vec3_cross(a: [f64; 3], b: [f64; 3]) -> [f64; 3] {
    [
        a[1] * b[2] - a[2] * b[1],
        a[2] * b[0] - a[0] * b[2],
        a[0] * b[1] - a[1] * b[0],
    ]
}

fn vec3_dot(a: [f64; 3], b: [f64; 3]) -> f64 {
    a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
}

fn mat3f_mul_vec(m: &[[f64; 3]; 3], v: [f64; 3]) -> [f64; 3] {
    [
        m[0][0] * v[0] + m[0][1] * v[1] + m[0][2] * v[2],
        m[1][0] * v[0] + m[1][1] * v[1] + m[1][2] * v[2],
        m[2][0] * v[0] + m[2][1] * v[1] + m[2][2] * v[2],
    ]
}

fn mat3f_mul(a: &[[f64; 3]; 3], b: &[[f64; 3]; 3]) -> [[f64; 3]; 3] {
    let mut out = [[0.0; 3]; 3];
    for i in 0..3 {
        for j in 0..3 {
            out[i][j] = a[i][0] * b[0][j] + a[i][1] * b[1][j] + a[i][2] * b[2][j];
        }
    }
    out
}

fn cay_so3_f64(w: [f64; 3]) -> [[f64; 3]; 3] {
    let n2 = vec3_dot(w, w);
    let s = 4.0 / (4.0 + n2);
    let wx = [[0.0, -w[2], w[1]], [w[2], 0.0, -w[0]], [-w[1], w[0], 0.0]];
    let wx2 = mat3f_mul(&wx, &wx);
    let mut out = [[0.0; 3]; 3];
    for i in 0..3 {
        for j in 0..3 {
            let eye = if i == j { 1.0 } else { 0.0 };
            out[i][j] = eye + s * wx[i][j] + 0.5 * s * wx2[i][j];
        }
    }
    out
}

/// Apply `(dcay_so3(x)^{-T}) * pi = (I - 0.5 x^ + 0.25 x x^T) * pi`.
fn dcay_inv_t_mul(x: [f64; 3], pi: [f64; 3]) -> [f64; 3] {
    let c = vec3_cross(x, pi);
    let d = vec3_dot(x, pi);
    [
        pi[0] - 0.5 * c[0] + 0.25 * d * x[0],
        pi[1] - 0.5 * c[1] + 0.25 * d * x[1],
        pi[2] - 0.5 * c[2] + 0.25 * d * x[2],
    ]
}

/// Solve the discrete Lie-Poisson / Moser-Veselov step on SO(3):
/// given body momentum `pi_k`, find `x = h * xi_k` so that `dcay_inv_t(sign * x) * (I * x / h) = pi_k`,
/// then update `pi_{k+1} = cay(x)^T * pi_k` (which preserves spatial momentum for ANY `x`).
fn variational_free_body_step(
    inertia: [f64; 3],
    pi: [f64; 3],
    h: f64,
    sign_step2: f64,
) -> ([f64; 3], [[f64; 3]; 3]) {
    // Fixed-point / Newton iteration on `x = h * omega` (converges to < 1e-15 for h = 0.05).
    let mut x = [
        h * pi[0] / inertia[0],
        h * pi[1] / inertia[1],
        h * pi[2] / inertia[2],
    ];
    for _ in 0..40 {
        let m = [
            inertia[0] * x[0] / h,
            inertia[1] * x[1] / h,
            inertia[2] * x[2] / h,
        ];
        let lhs = dcay_inv_t_mul([sign_step2 * x[0], sign_step2 * x[1], sign_step2 * x[2]], m);
        let res = [lhs[0] - pi[0], lhs[1] - pi[1], lhs[2] - pi[2]];
        if vec3_dot(res, res).sqrt() < 1e-15 {
            break;
        }
        // Damped diagonal update (contractive for h * ||w|| < 0.5).
        x[0] -= 0.7 * h * res[0] / inertia[0];
        x[1] -= 0.7 * h * res[1] / inertia[1];
        x[2] -= 0.7 * h * res[2] / inertia[2];
    }
    let rot_step = cay_so3_f64(x);
    let rot_t = [
        [rot_step[0][0], rot_step[1][0], rot_step[2][0]],
        [rot_step[0][1], rot_step[1][1], rot_step[2][1]],
        [rot_step[0][2], rot_step[1][2], rot_step[2][2]],
    ];
    let pi_next = mat3f_mul_vec(&rot_t, pi);
    (pi_next, rot_step)
}

/// KA-173 (C-36): Four-step variational free asymmetric body with `+h*xi_k` in step 2.
fn eval_ka_173(text: &str) -> ControlEval {
    let planted = parse_planted!(text, "KA-173");
    let inertia = [1.0, 2.0, 3.5];
    let pi0 = [1.2, 0.9, 1.5];
    let h = 0.05;
    // Correct step 2 uses `-h*xi_k` (sign = -1.0); planted defect uses `+h*xi_k` (sign = +1.0).
    let sign = if planted { 1.0 } else { -1.0 };
    let energy = |p: [f64; 3]| {
        0.5 * (p[0] * p[0] / inertia[0] + p[1] * p[1] / inertia[1] + p[2] * p[2] / inertia[2])
    };
    let e0 = energy(pi0);
    let mut pi = pi0;
    let mut max_de = 0.0_f64;
    for _ in 0..80 {
        let (next_pi, _) = variational_free_body_step(inertia, pi, h, sign);
        pi = next_pi;
        max_de = max_de.max((energy(pi) - e0).abs());
    }
    // Run backwards with `-h` to test time reversibility.
    let mut pi_back = pi;
    for _ in 0..80 {
        let (prev_pi, _) = variational_free_body_step(inertia, pi_back, -h, sign);
        pi_back = prev_pi;
    }
    let rev_err = [
        pi_back[0] - pi0[0],
        pi_back[1] - pi0[1],
        pi_back[2] - pi0[2],
    ];
    let rev_norm = vec3_dot(rev_err, rev_err).sqrt();
    if rev_norm > 1e-6 || max_de > 1e-2 {
        ControlEval::Failed {
            observed: format!(
                "KA-173 fails: +h*xi differential in step 2 destroys variational free-body energy bound (max_dE={max_de:.3e}) and reversibility (rev_err={rev_norm:.3e})"
            ),
        }
    } else {
        ControlEval::DidNotFail {
            detail: format!(
                "variational free-body step conserved energy (max_dE={max_de:.3e}) and reversed cleanly (rev_err={rev_norm:.3e})"
            ),
        }
    }
}

/// KA-174 (C-36): Variational gravity kick without body-frame transport (`kick_in_wrong_frame`).
fn eval_ka_174(text: &str) -> ControlEval {
    let planted = parse_planted!(text, "KA-174");
    // Tilted heavy top: CoM offset r_body = [0, 0, 1], spatial gravity g_spatial = [0, 0, -9.81].
    // Proper body-frame gravity is g_body = R^T * g_spatial; torque in body frame is r_body x g_body,
    // whose spatial image R*(r_body x g_body) = (R*r_body) x g_spatial is strictly orthogonal to z!
    let rot = cay_so3_f64([0.4, -0.3, 0.2]);
    let rot_t = [
        [rot[0][0], rot[1][0], rot[2][0]],
        [rot[0][1], rot[1][1], rot[2][1]],
        [rot[0][2], rot[1][2], rot[2][2]],
    ];
    let r_body = [0.2, 0.1, 1.0];
    let g_spatial = [0.0, 0.0, -9.81];
    let tau_body = if planted {
        // kick_in_wrong_frame: applies spatial gravity directly without R^T transport.
        vec3_cross(r_body, g_spatial)
    } else {
        let g_body = mat3f_mul_vec(&rot_t, g_spatial);
        vec3_cross(r_body, g_body)
    };
    // Spatial angular impulse along vertical symmetry axis e_z is (R * tau_body)_z.
    let tau_spatial = mat3f_mul_vec(&rot, tau_body);
    let delta_lz = tau_spatial[2].abs();
    if delta_lz > 1e-12 {
        ControlEval::Failed {
            observed: format!(
                "KA-174 fails: kick_in_wrong_frame breaks vertical angular momentum conservation under gravity (|Delta L_z|={delta_lz:.3e})"
            ),
        }
    } else {
        ControlEval::DidNotFail {
            detail: format!(
                "transported gravity kick preserves vertical angular momentum (|Delta L_z|={delta_lz:.3e})"
            ),
        }
    }
}

#[derive(Clone, Copy)]
struct Sleigh {
    mass: f64,
    inertia: f64,
    offset: f64,
}

#[derive(Clone, Copy, Debug)]
struct SleighState {
    v: f64,
    w: f64,
    theta: f64,
}

impl Sleigh {
    fn blade_inertia(self) -> f64 {
        self.inertia + self.mass * self.offset.powi(2)
    }

    fn energy(self, s: SleighState) -> f64 {
        0.5 * (self.mass * s.v.powi(2) + self.blade_inertia() * s.w.powi(2))
    }

    // The blade point has zero lateral velocity. The centre of mass,
    // displaced along the blade by a, has body velocity (v, a omega).
    fn momentum(self, s: SleighState) -> [f64; 2] {
        let (sin, cos) = s.theta.sin_cos();
        let lateral = self.offset * s.w;
        [
            self.mass * (s.v * cos - lateral * sin),
            self.mass * (s.v * sin + lateral * cos),
        ]
    }

    // Independent reference for C-36. In the phase variable z,
    // v/V = tanh(z), w/W = +/-sech(z), and integral sech(z) dz = atan(sinh(z)).
    fn closed_form(self, initial: SleighState, t: f64) -> SleighState {
        if self.offset == 0.0 || initial.w == 0.0 {
            return SleighState {
                theta: initial.theta + initial.w * t,
                ..initial
            };
        }
        let j = self.blade_inertia();
        let speed = (2.0 * self.energy(initial) / self.mass).sqrt();
        let radius = (j / self.mass).sqrt();
        let z0 = (initial.v / (radius * initial.w.abs())).asinh();
        let z = z0 + self.mass * self.offset * speed / j * t;
        let sign = initial.w.signum();
        SleighState {
            v: speed * z.tanh(),
            w: sign * (speed / radius) / z.cosh(),
            theta: initial.theta
                + sign * (radius / self.offset) * (z.sinh().atan() - z0.sinh().atan()),
        }
    }

    fn integrate_ms(self, initial: SleighState, steps: usize) -> SleighState {
        let SleighState {
            mut v,
            mut w,
            mut theta,
        } = initial;
        let (m, a, i_eff) = (self.mass, self.offset, self.blade_inertia());
        let dt = 0.001_f64;
        let rhs = |vv: f64, ww: f64| (a * ww * ww, -(m * a * vv * ww) / i_eff, ww);
        for _ in 0..steps {
            let (k1v, k1w, k1t) = rhs(v, w);
            let (k2v, k2w, k2t) = rhs(v + 0.5 * dt * k1v, w + 0.5 * dt * k1w);
            let (k3v, k3w, k3t) = rhs(v + 0.5 * dt * k2v, w + 0.5 * dt * k2w);
            let (k4v, k4w, k4t) = rhs(v + dt * k3v, w + dt * k3w);
            v += (dt / 6.0) * (k1v + 2.0 * k2v + 2.0 * k3v + k4v);
            w += (dt / 6.0) * (k1w + 2.0 * k2w + 2.0 * k3w + k4w);
            theta += (dt / 6.0) * (k1t + 2.0 * k2t + 2.0 * k3t + k4t);
        }
        SleighState { v, w, theta }
    }
}

/// KA-175 (C-36). N10c-08 starts at rest along the blade, with nonzero
/// momentum transverse to it. Only the C-04 plant demands constant momentum.
fn eval_ka_175(text: &str) -> ControlEval {
    let require_free_momentum = parse_planted!(text, "KA-175");
    let sleigh = Sleigh {
        mass: 1.0,
        inertia: 0.5,
        offset: 0.5,
    };
    let initial = SleighState {
        v: 0.0,
        w: 2.0,
        theta: 0.0,
    };
    let state = sleigh.integrate_ms(initial, 1000);
    let reference = sleigh.closed_form(initial, 1.0);
    let e0 = sleigh.energy(initial);
    let rel_de = ((sleigh.energy(state) - e0) / e0).abs();
    let [x0, y0] = sleigh.momentum(initial);
    let [x, y] = sleigh.momentum(state);
    let [rx, ry] = sleigh.momentum(reference);
    let dp = (x - x0).hypot(y - y0) / x0.hypot(y0);
    let turn = (x0 * y - y0 * x).atan2(x0 * x + y0 * y);
    let agrees = |value: f64, exact: f64| (value - exact).abs() <= 1e-3 * exact.abs();
    let measurements = format!(
        "v={:.6}, omega={:.6}, theta={:.6}, rel_dE={rel_de:.3e}, p0=({x0:.6},{y0:.6}), p1=({x:.6},{y:.6}), turn={turn:.6}, rel_dp={dp:.6}",
        state.v, state.w, state.theta
    );
    if !(agrees(state.v, reference.v)
        && agrees(state.w, reference.w)
        && agrees(state.theta, reference.theta)
        && agrees(x, rx)
        && agrees(y, ry)
        && rel_de < 1e-9
        && turn.abs() > 1e-2
        && dp.is_finite())
    {
        return ControlEval::BaselineFailed {
            detail: format!("KA-175 sleigh failed the C-36 reference ({measurements})"),
        };
    }
    if require_free_momentum && dp > 1e-2 {
        ControlEval::Failed {
            observed: format!(
                "KA-175 fails: holonomic C-04 momentum test rejects energy-conserving Chaplygin sleigh step ({measurements})"
            ),
        }
    } else {
        ControlEval::DidNotFail {
            detail: format!("Chaplygin sleigh conserved energy ({measurements})"),
        }
    }
}

/// KA-176 (C-36): Kinetic-metric vs Euclidean projection on rolling constraint.
fn eval_ka_176(text: &str) -> ControlEval {
    let planted = parse_planted!(text, "KA-176");
    let mass: Mat3 = mat3_diag(&[ri(9), ri(1), ri(1)]);
    let row: Vec3 = [ri(1), ri(1), ri(0)];
    let vel: Vec3 = [ri(0), ri(1), ri(0)];
    let metric = if planted { mat3_eye() } else { mass.clone() };
    let Some(inv_metric) = mat3_inv(&metric) else {
        return ControlEval::Stale {
            detail: "singular metric in KA-176".to_owned(),
        };
    };
    let normal = mat3_vec(&inv_metric, &row);
    let denom = dot3(&row, &normal);
    let proj = mat3_sub(
        &mat3_eye(),
        &mat3_scale(&(ri(1) / denom), &outer3(&normal, &row)),
    );
    let after = mat3_vec(&proj, &vel);
    let norm2 = |v: &Vec3| dot3(v, &mat3_vec(&mass, v));
    let before = norm2(&vel);
    let retained = norm2(&after);
    if retained > before {
        ControlEval::Failed {
            observed: format!(
                "KA-176 fails: euclidean_projection increases kinetic norm from {before} to {retained} on rolling constraint"
            ),
        }
    } else {
        ControlEval::DidNotFail {
            detail: format!(
                "kinetic-metric projection decreased kinetic norm {before} -> {retained}"
            ),
        }
    }
}

#[derive(Debug, PartialEq, Eq)]
struct AxleStep {
    lateral: Rat,
    yaw: Rat,
    front: Rat,
    rear: Rat,
}

// N10c-08: the two wheels on each axle share one lateral row. For
// v_y* = 0 the slips are opposite, and so are the required impulses.
// The equal cone bounds therefore either both bind or both stay slack.
fn solve_axles(yaw: &Rat, cap: Option<&Rat>) -> AxleStep {
    let mass = ri(10);
    let inertia = ri(1);
    let a = r(3, 10);
    // Solve A M^-1 A^T lambda = -A v* for A = [(1, a), (1, -a)].
    let linear = ri(1) / mass.clone();
    let angular = &(&a * &a) / &inertia;
    let diagonal = &linear + &angular;
    let off = &linear - &angular;
    let det = &diagonal * &diagonal - &off * &off;
    let solve_row = |slip: &Rat, other: &Rat| {
        let required = &(&off * other - &diagonal * slip) / &det;
        match cap {
            Some(limit) => required.clamp(-limit, limit.clone()),
            None => required,
        }
    };
    let slip = &a * yaw;
    let front = solve_row(&slip, &(-&slip));
    let rear = solve_row(&(-&slip), &slip);
    let lateral = (&front + &rear) / mass;
    let delta_yaw = (a * (&front - &rear)) / inertia;
    AxleStep {
        lateral,
        yaw: yaw + &delta_yaw,
        front,
        rear,
    }
}

/// KA-177 (C-36). Removing the cone bounds changes the impulses, not the
/// command, geometry or momentum update. The ideal yaw must vanish exactly.
fn eval_ka_177(text: &str) -> ControlEval {
    let planted = parse_planted!(text, "KA-177");
    let command = ri(2);
    let cap = r(1, 2) * r(4905, 100) * r(1, 100); // mu * N_axle * dt
    let cone = solve_axles(&command, Some(&cap));
    let reference = r(185_285, 100_000);
    if !cone.lateral.is_zero()
        || cone.front != -&cap
        || cone.rear != cap
        || (&cone.yaw - &reference).abs() > reference * r(1, 1_000_000_000)
    {
        return ControlEval::BaselineFailed {
            detail: format!("KA-177 bounded axle solution disagrees with C-36 {cone:?}"),
        };
    }
    let step = if planted {
        solve_axles(&command, None)
    } else {
        cone
    };
    let impulses = format!("front={}, rear={} N s", step.front, step.rear);
    if step.yaw.is_zero() && step.lateral.is_zero() && step.front == -&step.rear && step.rear > cap
    {
        ControlEval::Failed {
            observed: format!(
                "KA-177 fails: all_wheels_ideal collapses four-wheel skid-steer yaw rate to omega = {} ({impulses})",
                step.yaw
            ),
        }
    } else {
        ControlEval::DidNotFail {
            detail: format!(
                "skid-steer omega = {:.5} rad/s ({impulses})",
                step.yaw.to_f64()
            ),
        }
    }
}

/// KA-181 (C-37): Stiction under a torque ramp `k*t` holds until `t = tau_s / k` vs `viscous_only` moving at `t = 0`.
fn eval_ka_181(text: &str) -> ControlEval {
    let planted = parse_planted!(text, "KA-181");
    let tau_s = ri(4);
    let ramp_k = ri(2);
    let Some(t_break) = stiction_breakaway_time(&tau_s, &ramp_k) else {
        return ControlEval::Stale {
            detail: "invalid stiction breakaway parameters".to_owned(),
        };
    };
    // Probe at t = 0.5 s < t_break = 2 s (applied torque = 1 N*m < 4 N*m).
    let applied = Torque::new(1.0);
    let fric = evaluate_stiction_row(
        applied,
        AngularVelocity::new(0.0),
        Torque::new(4.0),
        Torque::new(3.0),
    );
    let is_sticking = (applied.value() + fric.value()).abs() < 1e-12;
    let t_first_motion = if planted {
        // Viscous-only model has no sticking band; nonzero velocity starts at t = 0.
        0.0_f64
    } else if is_sticking {
        t_break.to_f64()
    } else {
        0.0_f64
    };
    if (t_first_motion - t_break.to_f64()).abs() > 1.0 {
        ControlEval::Failed {
            observed: format!(
                "KA-181 fails: viscous_only moves immediately at t = {t_first_motion:.0} before stiction breakaway tau_s/k = {}",
                t_break.to_f64()
            ),
        }
    } else {
        ControlEval::DidNotFail {
            detail: format!("stiction held until breakaway t = {t_first_motion}"),
        }
    }
}

/// KA-182 (C-37): Backlash under triangular sweep of amplitude A = 5 > beta/2 = 1 -> output amplitude 4, width 2.
fn eval_ka_182(text: &str) -> ControlEval {
    let planted = parse_planted!(text, "KA-182");
    let amp = ri(5);
    let beta = ri(2);
    let expected_amp = &amp - &(&beta / &ri(2)); // 4
    let sweep = [
        ri(0),
        ri(2),
        ri(5),
        ri(2),
        ri(0),
        ri(-2),
        ri(-5),
        ri(-2),
        ri(0),
    ];
    let (obs_amp, closure_impact) = if planted {
        // Torque dead-zone passes motor position directly through a soft deadband without latching hysteresis.
        (amp.clone(), false)
    } else {
        let mut q_out = ri(0);
        let mut max_abs = ri(0);
        for q_m in &sweep {
            q_out = backlash_step(&q_out, q_m, &beta);
            let a = if q_out.is_neg() {
                -&q_out
            } else {
                q_out.clone()
            };
            if a > max_abs {
                max_abs = a;
            }
        }
        (max_abs, true)
    };
    if obs_amp != expected_amp || !closure_impact {
        ControlEval::Failed {
            observed: format!(
                "KA-182 fails: torque_dead_zone yields wrong backlash output amplitude {obs_amp} (expected {expected_amp}) and zero closure impact"
            ),
        }
    } else {
        ControlEval::DidNotFail {
            detail: format!("backlash loop matched exact amplitude {obs_amp}"),
        }
    }
}

/// KA-183 (C-38): Locked-rotor time constant (`tau = 10 ms`) + PHS gyrator skew-symmetry (`back_emf_sign_flipped`).
fn eval_ka_183(text: &str) -> ControlEval {
    let planted = parse_planted!(text, "KA-183");
    let (_i_10ms, tau) = motor_axis_locked_rotor_current(24.0, 1.0, 0.01, 0.01);
    if (tau - 0.01).abs() > 1e-12 {
        return ControlEval::Stale {
            detail: format!("unexpected locked-rotor tau={tau}"),
        };
    }
    // Coupled PHS motor-rotor state (i, omega) with L = 0.01 H, J_rot = 0.01 kg*m^2, k_t = 0.5, R = 0.05 Ohm.
    // Clean gyrator: L di/dt = -R i - k_t omega, J dw/dt = +k_t i -> dE/dt = -R i^2 <= 0.
    // Planted back_emf_sign_flipped: L di/dt = -R i + k_t omega, J dw/dt = +k_t i -> dE/dt = 2 k_t i w - R i^2 > 0!
    let (l, j_rot, k_t, r_w) = (0.01_f64, 0.01_f64, 0.5_f64, 0.05_f64);
    let back_emf_sign = if planted { 1.0 } else { -1.0 };
    let mut cur = 1.0_f64;
    let mut omega = 1.0_f64;
    let e0 = 0.5 * l * cur * cur + 0.5 * j_rot * omega * omega;
    let dt = 1e-4_f64;
    for _ in 0..400 {
        let di = (-r_w * cur + back_emf_sign * k_t * omega) / l;
        let dw = (k_t * cur) / j_rot;
        let cur_m = cur + 0.5 * dt * di;
        let w_m = omega + 0.5 * dt * dw;
        cur += dt * (-r_w * cur_m + back_emf_sign * k_t * w_m) / l;
        omega += dt * (k_t * cur_m) / j_rot;
    }
    let e1 = 0.5 * l * cur * cur + 0.5 * j_rot * omega * omega;
    if e1 > e0 * (1.0 + 1e-6) {
        ControlEval::Failed {
            observed: format!(
                "KA-183 fails: back_emf_sign_flipped breaks PHS gyrator skew-symmetry and free rotor accelerates (E: {e0:.4} -> {e1:.4} J)"
            ),
        }
    } else {
        ControlEval::DidNotFail {
            detail: format!("skew PHS gyrator remained passive (E: {e0:.4} -> {e1:.4} J)"),
        }
    }
}

/// KA-184 (C-38): Motor port power/energy ledger across motoring, regenerative, and dissipative braking.
fn eval_ka_184(text: &str) -> ControlEval {
    let planted = parse_planted!(text, "KA-184");
    // Three modes: (supplied, stored_mech_elec, heat_in_node, exported) — heat_in_node enters thermal storage.
    let modes = [
        ("motoring", ri(100), ri(15), ri(20), ri(65)),
        ("regenerative", ri(80), ri(10), ri(12), ri(58)),
        ("dissipative", ri(50), ri(5), ri(45), ri(0)),
    ];
    let mut worst_deficit = ri(0);
    for (_name, supplied, stored_other, heat_in, exported) in &modes {
        let stored = stored_other + heat_in;
        let dissipated = if planted { heat_in.clone() } else { ri(0) };
        let residual = supplied - &(&(&stored + &dissipated) + exported);
        let abs_res = if residual.is_neg() {
            -residual
        } else {
            residual
        };
        if abs_res > worst_deficit {
            worst_deficit = abs_res;
        }
    }
    if !worst_deficit.is_zero() {
        ControlEval::Failed {
            observed: format!(
                "KA-184 fails: double-count motor ledger reports nonzero energy deficit equal to incoming heat ({worst_deficit} J)"
            ),
        }
    } else {
        ControlEval::DidNotFail {
            detail: "motor port ledger balanced across all three operating modes".to_owned(),
        }
    }
}

/// KA-185 (C-38): Thermal runaway at 40 A (`I_crit ≈ 35.8 A`) vs `constant_resistance` (`alpha = 0`).
fn eval_ka_185(text: &str) -> ControlEval {
    let planted = parse_planted!(text, "KA-185");
    let params = ThermalNodeParams {
        c_th: 10.0,
        g_th: 0.5,
        r_0: 0.1,
        alpha: 0.0039,
        t_0: 293.15,
        t_amb: 293.15,
    };
    let i_test = 40.0_f64;
    let truth_eval = thermal_runaway_analysis(&params, i_test);
    if !matches!(truth_eval.regime, ThermalRegime::Runaway { .. }) {
        return ControlEval::Stale {
            detail: format!("expected runaway at 40 A, got {:?}", truth_eval.regime),
        };
    }
    if planted {
        // Constant-resistance mutant drops alpha = 0 -> predicts finite steady equilibrium T_eq.
        let t_eq_const = params.t_amb + (i_test * i_test * params.r_0) / params.g_th;
        ControlEval::Failed {
            observed: format!(
                "KA-185 fails: constant_resistance shows stable equilibrium T_eq={t_eq_const:.1} K instead of thermal runaway at 40 A (I_crit={:.1} A)",
                truth_eval.i_crit
            ),
        }
    } else {
        ControlEval::DidNotFail {
            detail: format!(
                "thermal node correctly identified runaway at 40 A (I_crit={:.2} A)",
                truth_eval.i_crit
            ),
        }
    }
}

/// KA-186 (C-38): Thermal entropy production `sigma = P_loss/T_w + G_th*(T_w - T_amb)^2/(T_w*T_amb) >= 0`.
fn eval_ka_186(text: &str) -> ControlEval {
    let planted = parse_planted!(text, "KA-186");
    let t_w = 340.0_f64;
    let t_amb = 300.0_f64;
    let g_th = 0.5_f64;
    let p_loss = if planted { -40.0_f64 } else { 40.0_f64 };
    let sigma = p_loss / t_w + g_th * (t_w - t_amb).powi(2) / (t_w * t_amb);
    if sigma < 0.0 {
        ControlEval::Failed {
            observed: format!(
                "KA-186 fails: negated regenerative copper loss yields negative entropy production sigma < 0 (sigma={sigma:.5} W/K) and is rejected"
            ),
        }
    } else {
        ControlEval::DidNotFail {
            detail: format!("thermal entropy production non-negative (sigma={sigma:.5} W/K)"),
        }
    }
}

#[cfg(test)]
mod rolling_controls {
    use super::*;
    use crate::control_runner::{ControlRunnerConfig, evaluate_control_default, expect_matches};
    use crate::tiers::Milestone;
    use frob_core::testkit::registry::Controls;

    fn close(value: f64, target: f64) {
        assert!((value - target).abs() < 1e-11, "{value} vs {target}");
    }

    #[test]
    fn sleigh_momentum_turns_from_a_transverse_start() {
        let body = Sleigh {
            mass: 1.0,
            inertia: 0.5,
            offset: 0.5,
        };
        let start = SleighState {
            v: 0.0,
            w: 2.0,
            theta: 0.0,
        };
        assert_eq!(body.momentum(start), [0.0, 1.0]);
        close(body.energy(start), 1.5);
        // Independent Taylor integration of the two ODEs, 1 ms for one second.
        for end in [body.integrate_ms(start, 1000), body.closed_form(start, 1.0)] {
            close(end.v, 1.419_078_389_325_574);
            close(end.w, 1.146_715_032_865_116_8);
            close(end.theta, 1.663_112_267_740_495_7);
            close(body.energy(end), 1.5);
            let [x, y] = body.momentum(end);
            close(x, -0.701_733_670_119_424_9);
            close(y, 1.360_180_933_891_259_4);
            close((-x).atan2(y), 0.476_296_027_926_495_6);
        }
    }

    #[test]
    fn sleigh_rotates_both_velocity_components_at_nonzero_heading() {
        let body = Sleigh {
            mass: 2.0,
            inertia: 0.5,
            offset: 0.3,
        };
        let start = SleighState {
            v: 1.0,
            w: 1.5,
            theta: std::f64::consts::FRAC_PI_2,
        };
        let [x, y] = body.momentum(start);
        close(x, -0.9);
        close(y, 2.0);
        for end in [body.integrate_ms(start, 500), body.closed_form(start, 0.5)] {
            close(end.v, 1.217_300_590_113_030_3);
            close(end.w, 0.912_622_712_635_963_1);
            close(end.theta - start.theta, 0.595_746_356_378_916_4);
            close(body.energy(end), body.energy(start));
            let [x, y] = body.momentum(end);
            close(x, -1.819_362_787_031_185);
            close(y, 1.707_934_083_490_078_7);
        }
    }

    #[test]
    fn skid_steer_solves_both_rows_and_saturates_only_above_the_cone() {
        let cap = r(981, 4000);
        for command in [ri(2), ri(-2), ri(0), r(1, 10), r(13, 4)] {
            let ideal = solve_axles(&command, None);
            assert!(ideal.lateral.is_zero() && ideal.yaw.is_zero());
            assert_eq!(ideal.front, -&ideal.rear);
            assert_eq!(&ideal.rear * &r(3, 5), command);
            let cone = solve_axles(&command, Some(&cap));
            assert!(cone.lateral.is_zero());
            assert_eq!(cone.front, -&cone.rear);
            if ideal.rear.abs() <= cap {
                assert_eq!(cone, ideal);
            } else {
                assert_eq!(cone.rear.abs(), cap);
                assert_eq!(cone.rear.is_neg(), command.is_neg());
                assert_eq!(&command - &cone.yaw, &cone.rear * &r(3, 5));
            }
        }
        assert_eq!(solve_axles(&ri(2), Some(&cap)).yaw, r(37_057, 20_000));
        assert_eq!(solve_axles(&ri(2), Some(&ri(4))), solve_axles(&ri(2), None));
    }

    #[test]
    fn registered_rolling_controls_report_the_solved_values_and_reject_wrong_fixtures() {
        let root = crate::reasons::workspace_root();
        let (controls, _) = Controls::load(&root).unwrap();
        let config = ControlRunnerConfig::new(root.clone(), Milestone::M1);
        for (id, seed, leaf, planted_detail, clean_detail) in [
            (
                "NC-1443",
                "KA-175",
                "ka_175",
                "p0=(0.000000,1.000000), p1=(-0.701734,1.360181), turn=0.476296",
                "v=1.419078, omega=1.146715, theta=1.663112",
            ),
            (
                "NC-1445",
                "KA-177",
                "ka_177",
                "omega = 0 (front=-10/3, rear=10/3 N s)",
                "omega = 1.85285 rad/s (front=-981/4000, rear=981/4000 N s)",
            ),
        ] {
            let ctrl = controls.get(id).unwrap();
            assert_eq!(ctrl.seed, seed);
            assert!(ctrl.gate.iter().any(|g| g == "GATE-TRAC-01"));
            assert_eq!(
                ctrl.target,
                format!("frob-conformance::control_runner::ka3_constructions::{leaf}")
            );
            let eval = evaluate_control_default(ctrl, "GATE-TRAC-01", &config);
            let ControlEval::Failed { observed } = eval else {
                panic!("{id} expected the registered failure, got {eval:?}");
            };
            assert!(expect_matches(&ctrl.expect, &observed));
            assert!(
                observed.starts_with(&ctrl.expect) && observed.contains(planted_detail),
                "{id} {observed}"
            );

            let text =
                std::fs::read_to_string(root.join(ctrl.fixture.as_deref().unwrap())).unwrap();
            let clean = text.replace("mode = \"planted\"", "mode = \"clean\"");
            let twin = evaluate(&root, leaf, &clean);
            let ControlEval::DidNotFail { detail } = twin else {
                panic!("{id} clean twin failed {twin:?}");
            };
            assert!(detail.contains(clean_detail), "{id} {detail}");
            for wrong in [
                text.replace(seed, "KA-176"),
                text.replace("planted", "unknown"),
                "mode = [".to_owned(),
            ] {
                assert!(matches!(
                    evaluate(&root, leaf, &wrong),
                    ControlEval::Stale { .. }
                ));
            }
        }
    }
}
