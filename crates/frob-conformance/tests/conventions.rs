#![forbid(unsafe_code)]
//! N13-01. The domain report, not libtest's count of successful functions,
//! is authoritative when --include-ignored also checks later registrations.
#[cfg(feature = "planted")]
#[path = "conventions/controls.rs"]
mod controls;
#[path = "conventions/geometry.rs"]
mod geometry;
#[path = "conventions/source.rs"]
mod source;

use frob_lie::{GaError, Se3, testkit::Ops};
use std::{
    io::{self, Write},
    path::{Path, PathBuf},
};

type Check = Result<(), String>;
type Test = fn(Subject) -> Check;

fn root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../..")
}

#[derive(Clone, Copy)]
struct Subject {
    ops: Ops,
    read_pose: fn(Se3) -> Result<Se3, GaError>,
    extra_source: Option<&'static str>,
}

impl Default for Subject {
    fn default() -> Self {
        Self {
            ops: Ops::default(),
            read_pose: Ok,
            extra_source: None,
        }
    }
}

#[derive(Clone, Copy)]
struct Row {
    number: usize,
    name: &'static str,
    owner: &'static str,
    boundary: &'static str,
    deferred: &'static str,
    check: Option<Test>,
}

const M0: &[usize] = &[2, 3, 4, 5, 7, 8];

#[derive(Debug, Clone, PartialEq, Eq)]
enum Outcome {
    Pass,
    Fail(String),
    NotRun(&'static str),
}

impl Row {
    fn measure(&self, subject: Subject) -> Outcome {
        if !self.deferred.is_empty() {
            return Outcome::NotRun(self.deferred);
        }
        match self.check {
            Some(test) => test(subject).map_or_else(Outcome::Fail, |()| Outcome::Pass),
            None => Outcome::Fail("missing M0 test".to_owned()),
        }
    }
}

macro_rules! reason {
    () => {
        ""
    };
    ($reason:literal) => {
        $reason
    };
}

// Each registration emits the actual libtest function and a typed binding
// to its implementation. A misspelled test reference cannot compile.
macro_rules! battery {
    ($($(#[ignore = $why:literal])? $n:literal $name:ident, $owner:literal, $boundary:literal, $check:expr;)*) => {
        const ROWS: &[Row] = &[
            $(Row { number: $n, name: stringify!($name), owner: $owner,
                boundary: $boundary, deferred: reason!($($why)?), check: $check },)*
        ];
        $(
            #[test]
            $(#[ignore = $why])?
            fn $name() -> Check {
                let row = &ROWS[$n - 1];
                assert_eq!(row.name, stringify!($name));
                match row.measure(Subject::default()) {
                    Outcome::Fail(detail) => Err(detail),
                    Outcome::Pass => {
                        assert!(M0.contains(&$n));
                        Ok(())
                    }
                    Outcome::NotRun(owner) => {
                        assert!(!M0.contains(&$n) && row.check.is_none());
                        assert_eq!(owner, reason!($($why)?));
                        Ok(())
                    }
                }
            }
        )*
    };
}

battery! {
    #[ignore = "N13-07 M2"]
    1 conv_01_world_frame, "frob-io, frob-scene", "Scene import and compilation", None;
    2 conv_02_transform_names, "BD-010, BD-047", "Transform::new", Some(geometry::transform_names);
    3 conv_03_twist_order, "BD-010", "frob_lie::twist", Some(geometry::twist_order);
    4 conv_04_wrench_order, "BD-010, BD-047", "frob_lie::wrench", Some(geometry::wrench_order);
    5 conv_05_adjoint_coadjoint, "BD-010, BD-011, BD-047", "LieAlgebra::coad", Some(geometry::adjoint_coadjoint);
    #[ignore = "N13-02 M1"]
    6 conv_06_reflection, "N13-02", "Isometry::axial", None;
    7 conv_07_rotation_storage, "BD-010, N13-09", "So3Ops::try_from_quat_lie", Some(geometry::rotation_storage);
    8 conv_08_revolute_coordinate, "BD-012, N13-35", "So2::from_angle", Some(geometry::revolute_coordinate);
    #[ignore = "BD-148 M2"]
    9 conv_09_link_numbering, "frob-model, BD-148", "Model compiler", None;
    #[ignore = "N13-04 M1"]
    10 conv_10_inertia, "frob-model, frob-algebra, N13-04", "Geometry and inertia functor", None;
    #[ignore = "N13-05 M1"]
    11 conv_11_connection, "N13-05", "curvature_form", None;
    #[ignore = "N13-07 M2"]
    12 conv_12_units, "frob-core, frob-kir", "frob_core::qty", None;
    #[ignore = "N13-06 M1"]
    13 conv_13_time, "frob-sense, N13-06", "Clock admission", None;
    #[ignore = "N13-06 M1"]
    14 conv_14_instants, "frob-sense, N13-06", "Observation service", None;
    #[ignore = "N13-06 M1"]
    15 conv_15_windows, "frob-sense, N13-06, N20a-49", "Sensor window membership", None;
    #[ignore = "N13-10 M1"]
    16 conv_16_comparators, "frob-spec, N13-10", "Requirement predicate evaluation", None;
    #[ignore = "BD-180 M2"]
    17 conv_17_world_address, "frob-kernels, BD-180", "Addressed draw kernel", None;
    #[ignore = "BD-179 M2"]
    18 conv_18_anchored_position, "frob-kernels, BD-179", "K-anchor", None;
    #[ignore = "N13-07 M2"]
    19 conv_19_tier_names, "frob-core", "Verb registry tier parser", None;
    #[ignore = "N13-07 M2"]
    20 conv_20_identities, "frob-core", "frob_core::id", None;
    #[ignore = "N13-07 M2"]
    21 conv_21_exact_numbers, "frob-core, frob-cert", "Canonical reader and writer", None;
}

fn validate(rows: &[Row]) -> Check {
    let table: Vec<_> = include_str!("../../../docs/conventions.md")
        .lines()
        .filter(|line| line.starts_with("| ") && line.as_bytes()[2].is_ascii_digit())
        .map(|line| {
            line.trim_matches('|')
                .split('|')
                .map(str::trim)
                .collect::<Vec<_>>()
        })
        .collect();
    if rows.len() != 21 || table.len() != rows.len() {
        return Err(format!(
            "expected 21 rows, got {} tests and {} documented rows",
            rows.len(),
            table.len()
        ));
    }
    for (idx, (row, fields)) in rows.iter().zip(table).enumerate() {
        let n = idx + 1;
        let live = M0.contains(&n);
        if row.number != n
            || !row.name.starts_with(&format!("conv_{n:02}_"))
            || row.boundary.trim().is_empty()
            || row.owner.trim().is_empty()
            || row.check.is_some() != live
            || row.deferred.is_empty() != live
            || (!live && !row.deferred.contains(" M"))
            || fields.len() != 5
            || fields[0].parse::<usize>() != Ok(n)
            || !fields[3].contains(row.boundary)
            || fields[4] != row.owner
        {
            return Err(format!(
                "row {n} binding differs from the contract ({})",
                row.name
            ));
        }
    }
    Ok(())
}

#[test]
fn conventions_table_is_total() -> Check {
    validate(ROWS)?;
    for n in 0..21 {
        let mut broken = ROWS.to_vec();
        broken[n].name = "";
        assert!(validate(&broken).is_err());
        broken[n] = Row {
            boundary: "",
            ..ROWS[n]
        };
        assert!(validate(&broken).is_err());
        if ROWS[n].check.is_some() {
            broken[n] = Row {
                check: None,
                ..ROWS[n]
            };
            assert!(validate(&broken).is_err());
        }
    }
    Ok(())
}

#[test]
fn conventions_report_never_passes_ignored_rows() {
    let mut skipped = 0;
    for row in ROWS.iter().filter(|row| !M0.contains(&row.number)) {
        assert!(!row.deferred.is_empty() && row.check.is_none());
        assert_eq!(
            row.measure(Subject::default()),
            Outcome::NotRun(row.deferred)
        );
        skipped += 1;
    }
    assert_eq!(skipped, 15);
}

fn report() -> (String, usize) {
    let mut text = String::new();
    let mut failed = 0;
    for row in ROWS {
        let (status, detail) = match row.measure(Subject::default()) {
            Outcome::Pass => ("pass", "host".to_owned()),
            Outcome::Fail(e) => {
                failed += 1;
                ("fail", e.replace(['\n', '\r', '\t'], " "))
            }
            Outcome::NotRun(reason) => ("not run", reason.to_owned()),
        };
        text.push_str(&format!(
            "CONV_ROW\t{:02}\t{}\t{status}\t{}\t{}\t{detail}\n",
            row.number, row.name, row.owner, row.boundary
        ));
    }
    (text, failed)
}

#[test]
fn conventions_report() -> Check {
    validate(ROWS)?;
    let (first, failed) = report();
    let (replay, _) = report();
    let mut out = io::stdout().lock();
    write!(out, "{first}").map_err(|e| e.to_string())?;
    if first != replay {
        return Err("host report changed between runs".into());
    }
    writeln!(
        out,
        "CONV_REPEAT\t{}",
        frob_core::id::hash_blob(first.as_bytes())
    )
    .map_err(|e| e.to_string())?;
    if failed > 0 {
        return Err(format!(
            "{failed} failed rows, see CONV_ROW for test names and first differences"
        ));
    }
    Ok(())
}
