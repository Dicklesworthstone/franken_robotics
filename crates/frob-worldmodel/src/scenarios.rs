//! 12-Scenario Canonical Euro NCAP & Split-$\mu$ Stress Suite (`UWM-02`).
//!
//! Loads `fixtures/wm/nexar_12_scenarios/suite.toml` via `frob_core::registry::toml` and scores
//! each scenario's trajectory deterministically through `physics_audit::audit_trajectory`.
//! Determinism D0; zero `unsafe`.

use std::fs;
use std::io::Read;
use std::path::Path;

use frob_core::registry::toml::{self, Fields, Value};

use crate::WorldModelError;
use crate::license::MAX_MANIFEST_BYTES;
use crate::physics_audit::{
    PhysicsLawfulnessScore, STANDARD_GRAVITY_MPS2, TrajectoryPoint, VehicleKinematics,
    audit_trajectory, sample_circular_arc, sample_constant_decel_stop,
};

/// One scenario specification loaded from `fixtures/wm/nexar_12_scenarios/suite.toml`.
#[derive(Debug, Clone, PartialEq)]
pub struct StressScenario {
    pub id: String,
    pub title: String,
    pub category: String,
    pub vehicle_profile: String,
    pub mu: f64,
    pub initial_speed_mps: f64,
    pub geometry_kind: String,
    pub param_a: f64,
    pub param_b: f64,
    pub expect_impossible_stop: bool,
    pub expect_phantom_cornering: bool,
    pub expect_ackermann_infeasible: bool,
}

/// Evaluated scenario output pairing specification with its exact `PhysicsLawfulnessScore`.
#[derive(Debug, Clone, PartialEq)]
pub struct ScenarioAuditResult {
    pub scenario: StressScenario,
    pub score: PhysicsLawfulnessScore,
    pub expectations_matched: bool,
}

/// Load all scenarios from `suite_toml_path` using a bounded, non-symlink file read.
pub fn load_scenario_suite(
    suite_toml_path: impl AsRef<Path>,
) -> Result<Vec<StressScenario>, WorldModelError> {
    let path = suite_toml_path.as_ref();
    let meta = fs::symlink_metadata(path).map_err(|e| WorldModelError::Io {
        context: format!("stat scenario suite {}", path.display()),
        detail: e.to_string(),
    })?;
    if meta.file_type().is_symlink() || !meta.file_type().is_file() {
        return Err(WorldModelError::ManifestCorrupt {
            detail: format!(
                "scenario suite `{}` must be a regular non-symlink file",
                path.display()
            ),
        });
    }
    if meta.len() > MAX_MANIFEST_BYTES as u64 {
        return Err(WorldModelError::ManifestCorrupt {
            detail: format!(
                "scenario suite `{}` exceeds {} byte cap",
                path.display(),
                MAX_MANIFEST_BYTES
            ),
        });
    }
    let file = fs::File::open(path).map_err(|e| WorldModelError::Io {
        context: format!("open scenario suite {}", path.display()),
        detail: e.to_string(),
    })?;
    let mut bytes = Vec::with_capacity(meta.len() as usize);
    file.take(MAX_MANIFEST_BYTES as u64 + 1)
        .read_to_end(&mut bytes)
        .map_err(|e| WorldModelError::Io {
            context: format!("read scenario suite {}", path.display()),
            detail: e.to_string(),
        })?;
    if bytes.len() > MAX_MANIFEST_BYTES {
        return Err(WorldModelError::ManifestCorrupt {
            detail: format!(
                "scenario suite `{}` grew past {} byte cap",
                path.display(),
                MAX_MANIFEST_BYTES
            ),
        });
    }
    parse_scenario_suite(&bytes)
}

/// Parse scenario suite TOML bytes strictly.
pub fn parse_scenario_suite(bytes: &[u8]) -> Result<Vec<StressScenario>, WorldModelError> {
    let root = toml::parse(bytes).map_err(|e| WorldModelError::ManifestCorrupt {
        detail: format!("invalid scenario suite TOML: {e}"),
    })?;
    let mut tf = Fields::new(root, "nexar_12_scenarios");
    let schema = tf
        .require_str("schema")
        .map_err(|e| WorldModelError::ManifestCorrupt {
            detail: e.to_string(),
        })?;
    if schema != "frob.wm.scenarios/1" {
        return Err(tf.fail(WorldModelError::ManifestCorrupt {
            detail: format!("expected scenario suite schema `frob.wm.scenarios/1`, got `{schema}`"),
        }));
    }
    let arr = tf
        .require_array("scenario")
        .map_err(|e| WorldModelError::ManifestCorrupt {
            detail: e.to_string(),
        })?;
    tf.finish().map_err(|e| WorldModelError::ManifestCorrupt {
        detail: e.to_string(),
    })?;

    let mut out = Vec::with_capacity(arr.len());
    for (idx, sp) in arr.into_iter().enumerate() {
        let Value::Table(tbl) = sp.value else {
            return Err(WorldModelError::ManifestCorrupt {
                detail: format!("scenario[{idx}] must be a table"),
            });
        };
        let mut f = Fields::new(tbl, format!("scenario[{idx}]"));
        let id = f
            .require_str("id")
            .map_err(|e| WorldModelError::ManifestCorrupt {
                detail: e.to_string(),
            })?;
        let title = f
            .require_str("title")
            .map_err(|e| WorldModelError::ManifestCorrupt {
                detail: e.to_string(),
            })?;
        let category = f
            .require_str("category")
            .map_err(|e| WorldModelError::ManifestCorrupt {
                detail: e.to_string(),
            })?;
        let vehicle_profile =
            f.require_str("vehicle_profile")
                .map_err(|e| WorldModelError::ManifestCorrupt {
                    detail: e.to_string(),
                })?;
        let mu = match parse_f64_field(&mut f, "mu") {
            Ok(v) => v,
            Err(e) => return Err(f.fail(e)),
        };
        let initial_speed_mps = match parse_f64_field(&mut f, "initial_speed_mps") {
            Ok(v) => v,
            Err(e) => return Err(f.fail(e)),
        };
        let geometry_kind =
            f.require_str("geometry_kind")
                .map_err(|e| WorldModelError::ManifestCorrupt {
                    detail: e.to_string(),
                })?;
        let param_a = match parse_f64_field(&mut f, "param_a") {
            Ok(v) => v,
            Err(e) => return Err(f.fail(e)),
        };
        let param_b = match parse_f64_field(&mut f, "param_b") {
            Ok(v) => v,
            Err(e) => return Err(f.fail(e)),
        };
        let expect_impossible_stop = f.require_bool("expect_impossible_stop").map_err(|e| {
            WorldModelError::ManifestCorrupt {
                detail: e.to_string(),
            }
        })?;
        let expect_phantom_cornering = f.require_bool("expect_phantom_cornering").map_err(|e| {
            WorldModelError::ManifestCorrupt {
                detail: e.to_string(),
            }
        })?;
        let expect_ackermann_infeasible =
            f.require_bool("expect_ackermann_infeasible").map_err(|e| {
                WorldModelError::ManifestCorrupt {
                    detail: e.to_string(),
                }
            })?;
        f.finish().map_err(|e| WorldModelError::ManifestCorrupt {
            detail: e.to_string(),
        })?;

        out.push(StressScenario {
            id,
            title,
            category,
            vehicle_profile,
            mu,
            initial_speed_mps,
            geometry_kind,
            param_a,
            param_b,
            expect_impossible_stop,
            expect_phantom_cornering,
            expect_ackermann_infeasible,
        });
    }
    Ok(out)
}

fn parse_f64_field(f: &mut Fields, key: &str) -> Result<f64, WorldModelError> {
    let sp = f
        .take(key)
        .ok_or_else(|| WorldModelError::ManifestCorrupt {
            detail: format!("missing numeric field `{key}`"),
        })?;
    match sp.value {
        Value::Int(i) => Ok(i as f64),
        Value::Str(s) => {
            let v = s
                .parse::<f64>()
                .map_err(|e| WorldModelError::ManifestCorrupt {
                    detail: format!("invalid decimal string `{s}` for `{key}`: {e}"),
                })?;
            if !v.is_finite() {
                return Err(WorldModelError::ManifestCorrupt {
                    detail: format!("non-finite decimal string `{s}` for `{key}`"),
                });
            }
            Ok(v)
        }
        other => Err(WorldModelError::ManifestCorrupt {
            detail: format!(
                "field `{key}` must be decimal string or int, found {}",
                other.type_name()
            ),
        }),
    }
}

/// Synthesize the canonical trajectory for a `StressScenario` and audit it cleanly in `f64`.
pub fn evaluate_scenario(s: &StressScenario) -> Result<ScenarioAuditResult, WorldModelError> {
    let vehicle = match s.vehicle_profile.as_str() {
        "zoo-ackermann" => VehicleKinematics::zoo_ackermann(),
        "passenger-car" => VehicleKinematics::passenger_car(),
        other => {
            return Err(WorldModelError::PhysicsAuditInput {
                detail: format!(
                    "unknown vehicle_profile `{other}` in scenario `{}`; expected `passenger-car` or `zoo-ackermann`",
                    s.id
                ),
            });
        }
    };
    let pts: Vec<TrajectoryPoint> = match s.geometry_kind.as_str() {
        "stop" => {
            if !(s.initial_speed_mps.is_finite()
                && s.initial_speed_mps > 0.0
                && s.param_a.is_finite()
                && s.param_a > 0.0)
            {
                return Err(WorldModelError::PhysicsAuditInput {
                    detail: format!(
                        "stop scenario `{}` requires finite initial_speed_mps > 0 and stop_dist (param_a) > 0",
                        s.id
                    ),
                });
            }
            sample_constant_decel_stop(s.initial_speed_mps, s.param_a, 21)
        }
        "arc" => {
            if !(s.param_a.is_finite()
                && s.param_a > 0.0
                && s.initial_speed_mps.is_finite()
                && s.param_b.is_finite()
                && s.param_b > 0.0)
            {
                return Err(WorldModelError::PhysicsAuditInput {
                    detail: format!(
                        "arc scenario `{}` requires finite radius (param_a) > 0 and dt (param_b) > 0",
                        s.id
                    ),
                });
            }
            sample_circular_arc(s.param_a, s.initial_speed_mps, s.param_b, 21)
        }
        "straight" => {
            if !(s.initial_speed_mps.is_finite()
                && s.param_a.is_finite()
                && s.param_b.is_finite()
                && s.param_b > 0.0)
            {
                return Err(WorldModelError::PhysicsAuditInput {
                    detail: format!(
                        "straight scenario `{}` requires finite speed/accel and dt (param_b) > 0",
                        s.id
                    ),
                });
            }
            (0..21)
                .map(|k| {
                    let t = (k as f64) * s.param_b;
                    TrajectoryPoint {
                        x_m: s.initial_speed_mps * t + 0.5 * s.param_a * t * t,
                        y_m: 0.0,
                        t_s: t,
                    }
                })
                .collect()
        }
        other => {
            return Err(WorldModelError::PhysicsAuditInput {
                detail: format!("unknown scenario geometry_kind `{other}` in `{}`", s.id),
            });
        }
    };
    let score = audit_trajectory(&s.id, &pts, &vehicle, s.mu, STANDARD_GRAVITY_MPS2)?;
    let expectations_matched = score.impossible_stop == s.expect_impossible_stop
        && score.phantom_cornering == s.expect_phantom_cornering
        && score.ackermann_infeasible == s.expect_ackermann_infeasible;
    Ok(ScenarioAuditResult {
        scenario: s.clone(),
        score,
        expectations_matched,
    })
}

/// Evaluate an entire scenario suite deterministically.
pub fn evaluate_suite(
    scenarios: &[StressScenario],
) -> Result<Vec<ScenarioAuditResult>, WorldModelError> {
    scenarios.iter().map(evaluate_scenario).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parse_scenario_suite_errors_return_512_without_fields_drop_panic() {
        let wrong_schema = br#"
schema = "frob.wm.scenarios/999"
[[scenario]]
id = "s1"
"#;
        assert_eq!(
            parse_scenario_suite(wrong_schema)
                .unwrap_err()
                .refusal_code(),
            "FROB-REF-512"
        );

        let bad_mu = br#"
schema = "frob.wm.scenarios/1"
[[scenario]]
id = "s1"
title = "bad"
category = "stop"
vehicle_profile = "passenger-car"
mu = "NaN"
initial_speed_mps = "10.0"
geometry_kind = "stop"
param_a = "10.0"
param_b = "0.1"
expect_impossible_stop = false
expect_phantom_cornering = false
expect_ackermann_infeasible = false
"#;
        assert_eq!(
            parse_scenario_suite(bad_mu).unwrap_err().refusal_code(),
            "FROB-REF-512"
        );
    }

    #[test]
    fn evaluate_scenario_refuses_unknown_vehicle_profile() {
        let s = StressScenario {
            id: "bad-prof".to_owned(),
            title: "typo profile".to_owned(),
            category: "stop".to_owned(),
            vehicle_profile: "zoo_ackermann".to_owned(),
            mu: 0.85,
            initial_speed_mps: 10.0,
            geometry_kind: "stop".to_owned(),
            param_a: 10.0,
            param_b: 0.0,
            expect_impossible_stop: false,
            expect_phantom_cornering: false,
            expect_ackermann_infeasible: false,
        };
        let err = evaluate_scenario(&s).unwrap_err();
        assert_eq!(err.refusal_code(), "FROB-REF-512");
        assert!(err.to_string().contains("vehicle_profile"));
    }
}
