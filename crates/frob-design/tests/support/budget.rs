//! C-12.B1–B5. Exact reference subject for the finite and affine fragments.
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
