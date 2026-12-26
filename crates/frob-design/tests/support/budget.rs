//! C-12.B1–B5. Exact reference and the production order binding for B1–B4.
use frob_algebra::order::{
    Chain, Monotonicity, Outcome, Upper, bracket, check_monotone, is_upper_witness, kleene,
    try_kleene,
};
use frob_core::exact::{Budget, Rational as Q};
use frob_design::{FbotDocument, SiUnit, parse_fbot};
use std::collections::BTreeSet;

pub const SHORT: &str = include_str!("../../../../fixtures/budget/spiral_L030.fbot");
pub const LONG: &str = include_str!("../../../../fixtures/budget/spiral_L052.fbot");

pub fn q(n: i64, d: i64) -> Q {
    Q::new(n.into(), d.into(), &mut Budget::default()).unwrap()
}

pub fn real(x: &Q) -> f64 {
    x.numerator().to_string().parse::<f64>().unwrap()
        / x.denominator().to_string().parse::<f64>().unwrap()
}

// Keep the source decimal exact. Check the actual DSL parser's unit and
// value as well, so a misspelt field cannot silently fall back to a default.
fn quantity(src: &str, doc: &FbotDocument, key: &str, unit: SiUnit) -> Q {
    let value = doc.params[key];
    assert_eq!(value.unit, unit, "{key}");
    let mut matches = src.lines().filter_map(|line| {
        let (name, rhs) = line.split_once('=')?;
        (name.trim() == key).then(|| rhs.split_whitespace().next().unwrap())
    });
    let token = matches.next().unwrap();
    assert!(matches.next().is_none(), "duplicate {key}");
    assert_eq!(value.raw_value, token.parse::<f64>().unwrap());
    Q::parse_design(token, &mut Budget::default()).unwrap()
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Spiral {
    pub structure: Q,
    pub bound: Q,
    pub length: Q,
    pub count: Q,
    pub share: Q,
    pub gravity: Q,
    pub density: Q,
}

impl Spiral {
    pub fn read(src: &str) -> Self {
        use SiUnit::{Kilogram, Millimeter, Newton, NewtonMeter, One};
        let doc = parse_fbot(src).unwrap();
        assert_eq!(doc.family, "mass_spiral");
        let field = |key, unit| quantity(src, &doc, key, unit);
        let b = &mut Budget::default();
        Self {
            structure: field("structure_mass", Kilogram),
            bound: field("mass_bound", Kilogram),
            length: field("leg_length", Millimeter)
                .divide(&Q::from(1000), b)
                .unwrap(),
            count: field("actuators", One),
            share: field("support_ratio", One),
            gravity: field("gravity_force", Newton)
                .divide(&field("gravity_mass", Kilogram), b)
                .unwrap(),
            density: field("actuator_torque", NewtonMeter)
                .divide(&field("actuator_mass", Kilogram), b)
                .unwrap(),
        }
    }

    pub fn gain(&self) -> Q {
        let b = &mut Budget::default();
        self.count
            .times(&self.share, b)
            .unwrap()
            .times(&self.gravity, b)
            .unwrap()
            .times(&self.length, b)
            .unwrap()
            .divide(&self.density, b)
            .unwrap()
    }
}

#[derive(Debug, PartialEq, Eq)]
pub enum Closure {
    Fixed(Q),
    AboveBound,
    Divergent {
        code: &'static str,
        gain: Q,
        parameters: Box<Spiral>,
    },
    Exhausted,
}

#[derive(Debug)]
pub struct Trace {
    pub verdict: Closure,
    pub chain: Vec<Q>,
}

#[derive(Debug, PartialEq, Eq)]
pub enum Invalid {
    OutsideChain,
    Decreasing(usize),
    DidNotStabilize,
}

#[derive(Debug)]
pub struct Bus {
    pub needs: [u16; 2],
    pub capacity: u16,
    pub deadline: usize,
}

impl Bus {
    pub fn read() -> Self {
        let src = include_str!("../../../../fixtures/budget/two_finger.fbot");
        let doc = parse_fbot(src).unwrap();
        assert_eq!(doc.family, "shared_bus");
        let units = |k| {
            let n = quantity(src, &doc, k, SiUnit::One);
            assert_eq!(n.denominator().to_string(), "1");
            n.numerator().to_string().parse::<u16>().unwrap()
        };
        Self {
            needs: [units("finger_a"), units("finger_b")],
            capacity: units("capacity"),
            deadline: units("deadline_ticks").into(),
        }
    }
}

pub trait BudgetSubject {
    // Keep the original E2E fields unique when both subjects run.
    const METRIC_PREFIX: &'static str = "c12";
    fn least(map: &[usize]) -> Result<usize, Invalid>;
    fn close(p: &Spiral, steps: usize) -> Trace;
    fn iterate_f64(p: &Spiral, steps: usize) -> f64;
    /// Entries are (rated torque, mass) in ascending order.
    fn catalogue(p: &Spiral, entries: &[(Q, Q)]) -> Result<Option<usize>, Invalid>;
    /// Ordered pairs of activation ticks (A, B). Each needs exactly one tick.
    fn schedules(bus: &Bus, ticks: usize) -> BTreeSet<[usize; 2]>;
}

pub struct Reference;

impl BudgetSubject for Reference {
    fn least(map: &[usize]) -> Result<usize, Invalid> {
        if map.is_empty() || map.iter().any(|&i| i >= map.len()) {
            return Err(Invalid::OutsideChain);
        }
        if let Some(i) = map.windows(2).position(|w| w[0] > w[1]) {
            return Err(Invalid::Decreasing(i));
        }
        let mut x = 0;
        while x != map[x] {
            x = map[x];
        }
        Ok(x)
    }

    fn close(p: &Spiral, steps: usize) -> Trace {
        let gain = p.gain();
        let b = &mut Budget::default();
        let mut chain = vec![Q::from(0)];
        for _ in 0..steps {
            let next = p
                .structure
                .plus(&gain.times(chain.last().unwrap(), b).unwrap(), b)
                .unwrap();
            chain.push(next);
            if chain.last().unwrap() > &p.bound {
                break;
            }
        }
        let verdict = if gain < Q::from(1) {
            let mass = p
                .structure
                .divide(&Q::from(1).minus(&gain, b).unwrap(), b)
                .unwrap();
            if mass <= p.bound {
                Closure::Fixed(mass)
            } else {
                Closure::AboveBound
            }
        } else if chain.last().unwrap() > &p.bound {
            Closure::Divergent {
                code: "FROB-REF-116",
                gain,
                parameters: Box::new(p.clone()),
            }
        } else if frob_core::planted!(frob_design::planted::CATALOG, "ka-077") {
            Closure::Fixed(chain.last().unwrap().clone())
        } else {
            Closure::Exhausted
        };
        Trace { verdict, chain }
    }

    fn iterate_f64(p: &Spiral, steps: usize) -> f64 {
        let (gain, base) = (real(&p.gain()), real(&p.structure));
        (0..steps).fold(0.0, |mass, _| base + gain * mass)
    }

    fn catalogue(p: &Spiral, entries: &[(Q, Q)]) -> Result<Option<usize>, Invalid> {
        if let Some(i) = entries
            .windows(2)
            .position(|w| w[0].0 > w[1].0 || w[0].1 > w[1].1)
        {
            return Err(Invalid::Decreasing(i));
        }
        // Adjoin an absorbing infeasible top. The map sends each proposed
        // actuator to the lightest entry able to drive the resulting robot.
        let b = &mut Budget::default();
        let lever = p
            .share
            .times(&p.gravity, b)
            .unwrap()
            .times(&p.length, b)
            .unwrap();
        let mut map: Vec<_> = entries
            .iter()
            .map(|(_, mass)| {
                let total = p
                    .structure
                    .plus(&p.count.times(mass, b).unwrap(), b)
                    .unwrap();
                let torque = lever.times(&total, b).unwrap();
                entries.partition_point(|(rating, _)| rating < &torque)
            })
            .collect();
        map.push(entries.len());
        let x = Self::least(&map)?;
        Ok((x < entries.len()).then_some(x))
    }

    fn schedules(bus: &Bus, ticks: usize) -> BTreeSet<[usize; 2]> {
        let [a, b] = bus.needs.map(u32::from);
        let limit = u32::from(bus.capacity);
        if frob_core::planted!(frob_design::planted::CATALOG, "ka-080") && a + b > limit {
            return BTreeSet::new();
        }
        let mut out = BTreeSet::new();
        for i in 0..ticks {
            for j in 0..ticks {
                if (0..ticks).all(|t| a * u32::from(i == t) + b * u32::from(j == t) <= limit) {
                    out.insert([i, j]);
                }
            }
        }
        out
    }
}

/// BD-052 supplies the order operations. Robot equations and the consumer's
/// interpretation of a first exit stay here in the C-12 test adapter.
pub struct WithOrder;

impl BudgetSubject for WithOrder {
    const METRIC_PREFIX: &'static str = "c12_order";

    fn least(map: &[usize]) -> Result<usize, Invalid> {
        if map.is_empty() || map.iter().any(|&i| i >= map.len()) {
            return Err(Invalid::OutsideChain);
        }
        let order = Chain(0);
        let step = |i: &usize| map[*i];
        let domain: Vec<_> = (0..map.len()).collect();
        if let Monotonicity::Violation { a, b } = check_monotone(step, &order, &domain) {
            // The suite reports the first decreasing adjacent edge.
            let edge = (a..b).find(|&i| map[i] > map[i + 1]).unwrap();
            return Err(Invalid::Decreasing(edge));
        }
        let top = map.len() - 1;
        match kleene(step, &order, &top, map.len()).unwrap() {
            Outcome::FixedPoint { value, .. } => Ok(value),
            Outcome::LeftBound { .. } => Err(Invalid::OutsideChain),
            Outcome::Budget { .. } => Err(Invalid::DidNotStabilize),
        }
    }

    fn close(p: &Spiral, steps: usize) -> Trace {
        let gain = p.gain();
        let b = &mut Budget::default();
        let affine = |mass: &Q, b: &mut Budget| p.structure.plus(&gain.times(mass, b)?, b);
        let mut chain = vec![Q::from(0)];
        let outcome = try_kleene(
            |x| {
                let next = affine(x, b)?;
                chain.push(next.clone());
                Ok::<_, frob_core::exact::Error>(next)
            },
            &Chain(Q::from(0)),
            &p.bound,
            steps,
        )
        .unwrap();
        let verdict = match outcome {
            Outcome::FixedPoint { value, .. } => Closure::Fixed(value),
            Outcome::LeftBound { chain: witness, .. } => {
                assert_eq!(chain, witness);
                if gain < Q::from(1) {
                    Closure::AboveBound
                } else {
                    Closure::Divergent {
                        code: "FROB-REF-116",
                        gain,
                        parameters: Box::new(p.clone()),
                    }
                }
            }
            Outcome::Budget { .. } if gain < Q::from(1) => {
                // C-12 also asks for the exact affine solution. The finite
                // prefix alone cannot justify this verdict.
                let mass = p
                    .structure
                    .divide(&Q::from(1).minus(&gain, b).unwrap(), b)
                    .unwrap();
                assert!(is_upper_witness(|u| affine(u, b), &mass).unwrap());
                assert_eq!(affine(&mass, b).unwrap(), mass);
                if mass <= p.bound {
                    Closure::Fixed(mass)
                } else {
                    Closure::AboveBound
                }
            }
            Outcome::Budget { last, .. } => {
                if frob_core::planted!(frob_design::planted::CATALOG, "ka-077") {
                    Closure::Fixed(last)
                } else {
                    Closure::Exhausted
                }
            }
        };
        Trace { verdict, chain }
    }

    fn iterate_f64(p: &Spiral, steps: usize) -> f64 {
        let (gain, base) = (real(&p.gain()), real(&p.structure));
        let result = bracket(
            |x: &f64, _| Ok(base + gain * x),
            0.0,
            steps,
            Upper::None,
            &mut Budget::default(),
        )
        .unwrap();
        assert_eq!(result.label(), "lower-bound-only");
        *result.lower()
    }

    fn catalogue(p: &Spiral, entries: &[(Q, Q)]) -> Result<Option<usize>, Invalid> {
        if let Some(i) = entries
            .windows(2)
            .position(|w| w[0].0 > w[1].0 || w[0].1 > w[1].1)
        {
            return Err(Invalid::Decreasing(i));
        }
        let b = &mut Budget::default();
        let torque_per_kg = p
            .gravity
            .times(&p.length, b)
            .unwrap()
            .times(&p.share, b)
            .unwrap();
        // A missing rating is the first step outside the actual catalogue.
        let Some(top) = entries.len().checked_sub(1) else {
            return Ok(None);
        };
        let step = |i: &usize| {
            let motor_mass = entries[*i].1.times(&p.count, b).unwrap();
            let mass = motor_mass.plus(&p.structure, b).unwrap();
            let need = mass.times(&torque_per_kg, b).unwrap();
            entries
                .iter()
                .position(|(rated, _)| *rated >= need)
                .unwrap_or(entries.len())
        };
        match kleene(step, &Chain(0), &top, entries.len()).unwrap() {
            Outcome::FixedPoint { value, .. } => Ok(Some(value)),
            Outcome::LeftBound { .. } => Ok(None),
            Outcome::Budget { .. } => Err(Invalid::DidNotStabilize),
        }
    }

    fn schedules(bus: &Bus, ticks: usize) -> BTreeSet<[usize; 2]> {
        // B5 is the separate scheduling law. Only the reference runs B5.
        Reference::schedules(bus, ticks)
    }
}
