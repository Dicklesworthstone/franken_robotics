//! INT-FSIM-09. Use only the explicitly signed reciprocal map. A conserved
//! sum alone cannot choose an orientation (the motion witness is N33c-43).

use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::OnceLock;
use std::time::{SystemTime, UNIX_EPOCH};
use std::{env, fs};

use frob_core::planted;
use fs_matdb::{
    InterfaceSystemCard, MaterialAnswer, NormalizedInterfacePack, QueryPoint, SelectionPolicy,
};
use fs_phs::{InterconnectionBudget, PortHamiltonian, QuadraticStorage, interconnect_mapped};
use fs_tribo::matdb::{
    DryFrictionQuerySpec, MatDbFrictionLaw, MatDbTriboError, is_explicitly_dry_medium,
    query_dry_interface_card,
};
use fs_tribo::{FrictionLaw, InputAuthority};

use crate::record::{Draw, Fact, Report, Source, Threshold, Worst, seed};

const MAP: Source = Source {
    path: "../frankensim/crates/fs-phs/src/interconnection.rs",
    text: include_str!("../../../../../frankensim/crates/fs-phs/src/interconnection.rs"),
};
const LAW: Source = Source {
    path: "../frankensim/crates/fs-tribo/src/matdb.rs",
    text: include_str!("../../../../../frankensim/crates/fs-tribo/src/matdb.rs"),
};
const EPS: f64 = 1e-12;
const CASES: u32 = 1000;

fn element(q: f64) -> PortHamiltonian {
    let energy = QuadraticStorage::new(vec![q], 1).expect("positive scalar storage");
    PortHamiltonian::new(1, 1, vec![0.], vec![0.], vec![1.], Box::new(energy))
        .expect("one lossless port")
}

fn mapped(left: f64, right: f64, ratio: f64, state: [f64; 2]) -> ([f64; 2], [f64; 2]) {
    let sys = interconnect_mapped(
        element(left),
        element(right),
        &[0],
        &[0],
        &[ratio],
        InterconnectionBudget {
            max_states: 2,
            max_total_ports: 2,
            max_dense_bytes: 8192,
            max_coupling_multiply_terms: 16,
        },
    )
    .expect("two original ports");
    assert_eq!((sys.state_dim(), sys.port_dim()), (2, 0));
    let effort = sys.effort(&state);
    let mut field = [0.; 2];
    sys.vector_field_from_effort_into(&effort, &[], &mut field)
        .expect("finite coupled vector field");
    ([effort[0], effort[1]], field)
}

#[derive(Debug, Clone, Copy)]
struct Junction {
    input: [f64; 2],
    output: [f64; 2],
}

impl Junction {
    fn powers(self) -> [f64; 2] {
        [
            self.input[0] * self.input[1],
            self.output[0] * self.output[1],
        ]
    }
    fn relative(self) -> f64 {
        let [a, b] = self.powers();
        let scale = a.abs() + b.abs();
        if scale == 0. {
            0.
        } else {
            (a - b).abs() / scale
        }
    }
    fn scaled(self, k: f64) -> Self {
        let change = |[e, f]: [f64; 2]| [e * k, f / k];
        Self {
            input: change(self.input),
            output: change(self.output),
        }
    }
}

fn motor(k: f64, i: f64, omega: f64) -> Junction {
    const L: f64 = 0.125;
    const J: f64 = 0.03125;
    let ([current, speed], [minus_emf, torque]) = mapped(1. / L, 1. / J, k, [L * i, J * omega]);
    Junction {
        input: [-minus_emf, current],
        output: [torque, speed],
    }
}

// A torsional spring presents torque on the first side and a rotor
// presents speed on the second. The reciprocal field gives -omega1
// and tau2. Using two inertias instead would test a second gyrator.
fn gear(n: f64, tau1: f64, omega1: f64, bad_flow: bool) -> Junction {
    const K: f64 = 4.;
    const J: f64 = 0.25;
    let ([torque, speed], [minus_input_speed, out_torque]) =
        mapped(K, 1. / J, n, [tau1 / K, J * (omega1 / n)]);
    let output_speed = if bad_flow { n * omega1 } else { speed };
    Junction {
        input: [torque, -minus_input_speed],
        output: [out_torque, output_speed],
    }
}

#[test]
fn fsim09_gyrator_hand_case() {
    let j = motor(0.05, 4., 100.);
    assert_eq!(j.input, [5., 4.]);
    assert_eq!(j.output, [0.2, 100.]);
    assert_eq!(j.powers(), [20., 20.]);
}

#[test]
fn fsim09_transformer_power_sum_zero() {
    let j = gear(
        3.,
        2.,
        12.,
        planted!(frob_fsim::planted::CATALOG, "nc-2822"),
    );
    let [a, b] = j.powers();
    assert!(
        j.relative() <= EPS,
        "fsim09 gear power residual {:.0} W, expected zero",
        a - b
    );
    assert_eq!(j.input, [2., 12.]);
    assert_eq!(j.output, [6., 4.]);
}

fn power_error(index: u32) -> f64 {
    let mut draw = Draw::new(90, index);
    let n = draw.between(0.1, 100.);
    let k = draw.between(0.1, 100.);
    let omega = draw.within(1000.);
    let scale = draw.between(0.1, 100.);
    let torque = draw.within(200.);
    let current = draw.within(80.);
    let m = motor(k, current, omega);
    let g = gear(
        n,
        torque,
        omega,
        planted!(frob_fsim::planted::CATALOG, "nc-2822"),
    );
    let mut largest = 0.0_f64;
    for (j, expected) in [(m, k * current * omega), (g, torque * omega)] {
        for p in [j, j.scaled(scale)] {
            let [a, b] = p.powers();
            let tol = EPS * expected.abs();
            let err = p.relative();
            assert!(
                err <= EPS && (a - expected).abs() <= tol && (b - expected).abs() <= tol,
                "case_index={index} input={a:e} output={b:e} expected={expected:e} err={err:e}"
            );
            largest = largest.max(err);
        }
    }
    largest
}

#[test]
fn fsim09_power_sum_zero_1000() {
    let worst = Worst::over(CASES, power_error);
    assert_eq!(worst, Worst::over(CASES, power_error), "seed={}", seed());
    let data = census(planted!(frob_fsim::planted::CATALOG, "nc-2824"));
    let report = Report {
        gate: "int-fsim-09",
        measured: vec![
            Threshold::at_most("power_sum_rel_max", worst.error, EPS, "1"),
            Threshold::count("states_per_junction", CASES as usize, "==", 1000, "states"),
            Threshold::count("material_pairs", cards().len(), ">=", 1, "pairs"),
            Threshold::count("dry_law_pairs", data.bound, ">=", 1, "pairs"),
            Threshold::count("law_parameters", data.parameters, ">=", 1, "parameters"),
            Threshold::count(
                "parameters_without_provenance",
                data.missing,
                "==",
                0,
                "parameters",
            ),
        ],
        facts: vec![
            Fact {
                fact: "ports",
                path: MAP.at("pub fn interconnect_mapped("),
                value: format!(
                    "Unconstrained junctions only, seed={} case_index={}. First test at M0, re-run at first production use (BD-068).",
                    seed(),
                    worst.case
                ),
            },
            Fact {
                fact: "ordered_pairs",
                path: LAW.at("pub fn query_dry_interface_card("),
                value: format!(
                    "Seed-v1 interface cards, {} dry laws, {} medium refusals, {} missing coefficients. Kinetic data alone cannot establish static friction.",
                    data.bound, data.wet, data.absent
                ),
            },
        ],
    };
    report.print();
}

const KINETIC: &str = "kinetic-friction-coefficient";
const STATIC: &str = "static-friction-coefficient";
const MISSING: (&str, &str) = ("frob-test:unobtainium", "frob-test:void");

// Restrict the data compiler to the sibling's existing Cargo artifacts.
// An RCH worker can point at a separate target directory.
fn importer(root: &Path) -> PathBuf {
    let target =
        env::var_os("FROB_MATDB_TARGET_DIR").map_or_else(|| root.join("target"), PathBuf::from);
    assert!(
        target.is_absolute(),
        "expected an absolute Cargo target directory"
    );
    let target = target.canonicalize().expect("FrankenSim target directory");
    for profile in ["debug", "release"] {
        let dir = target.join(profile);
        let path = dir.join("xtask");
        if path.is_file() && path.canonicalize().as_ref().ok() == Some(&path) {
            return dir;
        }
    }
    unreachable!(
        "need a prebuilt FrankenSim xtask under {}",
        target.display()
    )
}

// Compile the ordered cards from the sibling's actual seed manifests.
fn read_card(root: &Path, profile: &Path, output: &Path, dir: &Path) -> NormalizedInterfacePack {
    let mut filename = dir.file_name().expect("pack directory").to_owned();
    filename.push(".fsintpk");
    let path = output.join(filename);
    let run = Command::new(profile.join("xtask"))
        .current_dir(root)
        .env("CARGO_WORKSPACE_DIR", root)
        .arg("matdb-pack")
        .arg("--manifest")
        .arg(dir.join("manifest.tsv"))
        .arg("--out")
        .arg(&path)
        .output()
        .expect("prebuilt FrankenSim xtask");
    assert!(
        run.status.success()
            && String::from_utf8_lossy(&run.stdout)
                .contains("runtime_interface_pack_self_verified"),
        "{}: {} {} {}",
        dir.display(),
        run.status,
        String::from_utf8_lossy(&run.stdout),
        String::from_utf8_lossy(&run.stderr)
    );
    let bytes = fs::read(&path).expect("interface bytes");
    let pack = NormalizedInterfacePack::from_bytes(&bytes).expect("verify normalized card");
    assert_eq!(pack.to_bytes(), bytes);
    // The identity comes from the manifest; some folders have a shorter name.
    let manifest = fs::read_to_string(dir.join("manifest.tsv")).expect("card manifest");
    let named = manifest
        .lines()
        .find_map(|line| line.strip_prefix("pack_id\t"));
    assert_eq!(Some(pack.pack_id()), named, "{}", dir.display());
    pack
}

fn cards() -> &'static [NormalizedInterfacePack] {
    static CARDS: OnceLock<Vec<NormalizedInterfacePack>> = OnceLock::new();
    CARDS.get_or_init(|| {
        let here = env::current_dir().expect("workspace or crate");
        let repo = here
            .ancestors()
            .find(|p| p.join("franken-stack.lock").is_file())
            .expect("workspace root");
        let root = repo
            .join("../frankensim")
            .canonicalize()
            .expect("FrankenSim checkout");
        let profile = importer(&root);
        let base = env::var_os("BIG_SCRATCH")
            .filter(|p| !p.is_empty())
            .map_or_else(env::temp_dir, PathBuf::from);
        let created_ns = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .expect("clock")
            .as_nanos();
        let scratch = base.join(format!("frob-fsim09-{}-{created_ns}", std::process::id()));
        fs::create_dir(&scratch).expect("fresh material output");
        let mut dirs = Vec::new();
        for ent in fs::read_dir(root.join("data/matdb/seed-v1")).expect("material catalogue") {
            let path = ent.expect("material entry").path();
            // The catalogue also holds notes and tables beside its material folders.
            if !path.is_dir() {
                continue;
            }
            if path
                .join("interface.tsv")
                .try_exists()
                .expect("check interface source")
            {
                dirs.push(path);
            }
        }
        dirs.sort();
        assert!(!dirs.is_empty(), "empty interface catalogue");
        dirs.iter()
            .map(|dir| read_card(&root, &profile, &scratch, dir))
            .collect()
    })
}

#[derive(Debug, PartialEq)]
enum PairError<'a> {
    MissingPair(&'a str, &'a str),
    AmbiguousPair,
}

enum Selection {
    Card(&'static InterfaceSystemCard),
    DefaultCoefficient(f64),
}

fn pair_of(card: &InterfaceSystemCard) -> (&str, &str) {
    (
        &card.surface_a().material.chemistry,
        &card.surface_b().material.chemistry,
    )
}

fn lookup<'a>(
    pair: (&'a str, &'a str),
    key: Option<[u8; 32]>,
    default: bool,
) -> Result<Selection, PairError<'a>> {
    let mut found = cards()
        .iter()
        .map(|p| p.card())
        .filter(|c| pair_of(c) == pair && key.is_none_or(|id| id == c.content_hash().0));
    match (found.next(), found.next()) {
        (None, _) if default => Ok(Selection::DefaultCoefficient(0.5)),
        (None, _) => Err(PairError::MissingPair(pair.0, pair.1)),
        (Some(c), None) => Ok(Selection::Card(c)),
        (Some(_), Some(_)) => Err(PairError::AmbiguousPair),
    }
}

#[test]
fn fsim09_missing_pair_refused_typed() {
    let got = lookup(
        MISSING,
        None,
        planted!(frob_fsim::planted::CATALOG, "nc-2823"),
    );
    let observed = match &got {
        Ok(Selection::DefaultCoefficient(mu)) => format!("coefficient {mu}"),
        Ok(Selection::Card(c)) => format!("card {:?}", pair_of(c)),
        Err(e) => format!("{e:?}"),
    };
    assert!(
        matches!(got,Err(PairError::MissingPair(a,b)) if (a,b)==MISSING),
        "fsim09 missing interface returned {observed}, expected MissingPair"
    );
}

#[derive(Default, Debug)]
struct Census {
    bound: usize,
    wet: usize,
    absent: usize,
    parameters: usize,
    missing: usize,
}

// Carry both the original source and its evidence class. Validate the
// actual selected claim and replay the usage receipt, even if a caller
// supplies a plausible-looking source string.
fn provenance<'a>(
    card: &'a InterfaceSystemCard,
    a: &MaterialAnswer,
    strip: bool,
) -> Option<(&'a str, bool)> {
    let r = &a.receipt;
    card.claims()
        .verify_receipt(r)
        .expect("replay selected friction property");
    let claim = card.claims().claim(r.selected).expect("selected claim");
    assert!(!r.source_hashes.is_empty() && !claim.provenance.license.trim().is_empty());
    assert_eq!(r.observation_backed, !claim.observations.is_empty());
    if strip || claim.provenance.source.trim().is_empty() {
        None
    } else {
        Some((&claim.provenance.source, r.observation_backed))
    }
}

fn census(strip: bool) -> Census {
    let mut tally = Census::default();
    for pack in cards() {
        let named = pack.card();
        let Ok(Selection::Card(card)) = lookup(pair_of(named), Some(named.content_hash().0), false)
        else {
            unreachable!("cannot recover the ordered card {}", pack.pack_id())
        };
        let kinetics = card.claims_for(KINETIC);
        let statics = card.claims_for(STATIC);
        let spec = if statics.is_empty() {
            DryFrictionQuerySpec::KineticOnly {
                kinetic_property: KINETIC.into(),
            }
        } else {
            DryFrictionQuerySpec::Coulomb {
                static_property: STATIC.into(),
                kinetic_property: KINETIC.into(),
            }
        };
        let mut points = Vec::new();
        for (id, claim) in &kinetics {
            let mut point = QueryPoint::new();
            for (axis, &(lo, hi)) in claim.validity.bounds() {
                point = point
                    .with(axis.clone(), lo.midpoint(hi))
                    .expect("finite operating point");
            }
            points.push((Some(*id), point));
        }
        if points.is_empty() {
            points.push((None, QueryPoint::new()));
        }
        let mut bound = false;
        let mut seen = Vec::new();
        for (kinetic_id, point) in points {
            let law =
                query_dry_interface_card(card, &point, SelectionPolicy::SingleClaimOnly, &spec);
            let binding = match law {
                Ok(value) => value,
                Err(MatDbTriboError::NonDryMedium { medium }) => {
                    let from_card = if is_explicitly_dry_medium(card.medium()) {
                        let third = card
                            .third_body()
                            .expect("dry interface needs a wet third body");
                        assert!(!is_explicitly_dry_medium(&format!("dry {third}")));
                        format!("third_body:{third}")
                    } else {
                        card.medium().to_owned()
                    };
                    assert_eq!(
                        medium,
                        from_card,
                        "unrelated refusal for {}",
                        pack.pack_id()
                    );
                    tally.wet += 1;
                    break;
                }
                Err(MatDbTriboError::MissingProperty { property, .. })
                    if kinetic_id.is_none() && property == KINETIC =>
                {
                    tally.absent += 1;
                    break;
                }
                Err(e) => unreachable!("{} at {point:?}: {e:?}", pack.pack_id()),
            };
            assert!(is_explicitly_dry_medium(card.medium()));
            assert_eq!(binding.card_hash(), card.content_hash().0);
            let source = binding.interface().provenance();
            assert!(!source.source_id().is_empty());
            let class = if binding.all_observation_backed() && binding.all_stated_uncertainty() {
                InputAuthority::CallerDeclared
            } else {
                InputAuthority::Estimated
            };
            assert_eq!(source.authority(), class);
            let answers = binding.answers();
            let value = |a: &MaterialAnswer| a.evidence.value.value;
            match (binding.law(), answers) {
                (MatDbFrictionLaw::KineticOnly { kinetic_mu }, [k]) => {
                    assert!(statics.is_empty() && binding.complete_law().is_err());
                    assert_eq!(*kinetic_mu, value(k));
                }
                (
                    MatDbFrictionLaw::Complete(FrictionLaw::Coulomb {
                        static_mu,
                        kinetic_mu,
                    }),
                    [s, k],
                ) => {
                    assert_eq!((*static_mu, *kinetic_mu), (value(s), value(k)));
                    assert_eq!(s.receipt.property, STATIC);
                }
                _ => unreachable!("{} has a mismatched law or parameter count", pack.pack_id()),
            }
            assert_eq!(answers.last().map(|a| a.receipt.selected), kinetic_id);
            for a in answers {
                assert!(value(a).is_finite() && value(a) >= 0.);
                tally.parameters += 1;
                if provenance(card, a, strip).is_none() {
                    tally.missing += 1;
                }
                seen.push(a.receipt.selected);
            }
            bound = true;
        }
        if bound {
            for (id, _) in kinetics.iter().chain(statics.iter()) {
                assert!(seen.contains(id), "{} skipped a parameter", pack.pack_id());
            }
            tally.bound += 1;
        }
    }
    assert_eq!(tally.bound + tally.wet + tally.absent, cards().len());
    assert!(
        tally.parameters >= tally.bound && tally.bound > 0,
        "empty dry ledger {tally:?}"
    );
    tally
}

#[test]
fn fsim09_every_parameter_has_provenance() {
    let data = census(planted!(frob_fsim::planted::CATALOG, "nc-2824"));
    assert!(
        data.missing == 0,
        "fsim09 friction parameter without provenance\nmissing={} parameters={}",
        data.missing,
        data.parameters
    );
}

#[test]
fn fsim09_mutants_caught() {
    let j = gear(3., 2., 12., true);
    let [a, b] = j.powers();
    assert_eq!(a - b, (1. - 3. * 3.) * 2. * 12.);
    assert!(j.relative() > EPS);
    assert!(matches!(lookup(MISSING,None,true),Ok(Selection::DefaultCoefficient(mu)) if mu==0.5));
    assert!(
        matches!(lookup(MISSING,None,false),Err(PairError::MissingPair(a,b)) if (a,b)==MISSING)
    );
    let stripped = census(true);
    assert!(stripped.missing > 0 && stripped.missing == stripped.parameters);
}
