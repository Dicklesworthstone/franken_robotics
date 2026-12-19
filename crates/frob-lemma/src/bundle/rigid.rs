//! Candidate proofs of rigid-frame identities, in the closed, unconditional
//! polynomial profile. Neither a claimed expected verdict nor this writer
//! is an auditor. All negative controls get fresh queries and Merkle roots.
use super::mission::WrittenBundle;
use frob_core::{
    auth::NoAuthorization,
    canon::{CanonError, CanonWriter, Object, Value},
    id::{CanonicalBytes, hash_blob},
};

mod adjoint;
mod convention;
mod pairing;

/// Named operator specimens. Each change alters an actual expression in
/// the statement and its matching witness, never just its surrounding bytes.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RigidCard {
    Adjoint,
    ReversedAdjoint,
    TransposeOnly,
    TripleSkew,
    DropProperness,
    Pairing,
    WrenchAsTwist,
    WrongMoment,
    FreeRotationEntry,
    Coadjoint,
    MinusCoadjoint,
    CoadjointCoefficient,
    Parity,
    AxialAsPolar,
}

impl RigidCard {
    pub const ALL: &[Self] = &[
        Self::Adjoint,
        Self::ReversedAdjoint,
        Self::TransposeOnly,
        Self::TripleSkew,
        Self::DropProperness,
        Self::Pairing,
        Self::WrenchAsTwist,
        Self::WrongMoment,
        Self::FreeRotationEntry,
        Self::Coadjoint,
        Self::MinusCoadjoint,
        Self::CoadjointCoefficient,
        Self::Parity,
        Self::AxialAsPolar,
    ];

    #[must_use]
    pub const fn stem(self) -> &'static str {
        match self {
            Self::Adjoint => "accept-T-04",
            Self::ReversedAdjoint => "reject-T-04-reversed",
            Self::TransposeOnly => "reject-T-04-transpose",
            Self::TripleSkew => "reject-T-04-coefficient",
            Self::DropProperness => "reject-T-04-rotation",
            Self::Pairing => "accept-T-05",
            Self::WrenchAsTwist => "reject-T-05-twist",
            Self::WrongMoment => "reject-T-05-coefficient",
            Self::FreeRotationEntry => "reject-T-05-rotation",
            Self::Coadjoint => "accept-T-16-coadjoint",
            Self::MinusCoadjoint => "reject-T-16-minus",
            Self::CoadjointCoefficient => "reject-T-16-coefficient",
            Self::Parity => "accept-T-16-parity",
            Self::AxialAsPolar => "reject-T-16-polar",
        }
    }

    fn equation(self) -> Equation {
        match self {
            Self::Adjoint
            | Self::ReversedAdjoint
            | Self::TransposeOnly
            | Self::TripleSkew
            | Self::DropProperness => adjoint::equation(self),
            Self::Pairing | Self::WrenchAsTwist | Self::WrongMoment | Self::FreeRotationEntry => {
                pairing::equation(self)
            }
            Self::Coadjoint | Self::MinusCoadjoint | Self::CoadjointCoefficient => {
                convention::coadjoint(self)
            }
            Self::Parity | Self::AxialAsPolar => convention::parity(self),
        }
    }

    /// Serialize an offered query and a self-contained singleton bundle.
    /// Replay the two byte strings at the independent verification boundary.
    pub fn write(self) -> Result<WrittenBundle, CanonError> {
        let equation = self.equation();
        let verdict = if matches!(
            self,
            Self::Adjoint | Self::Pairing | Self::Coadjoint | Self::Parity
        ) {
            "accept"
        } else {
            "reject"
        };
        write_kernel_bundle(
            equation.model,
            equation.frames,
            "frob.cert.payload.poly-identity/1",
            verdict,
            |s| equation.statement(s),
            |p| equation.statement(p),
        )
    }
}

/// The query is the offered statement. The proof payload may contain
/// additional witness data. The independent checker binds the two.
pub(super) fn write_kernel_bundle(
    model: &str,
    frames: &str,
    schema: &str,
    expected_verdict: &str,
    statement: impl Fn(&mut Object<'_>) -> Result<(), CanonError>,
    payload: impl Fn(&mut Object<'_>) -> Result<(), CanonError>,
) -> Result<WrittenBundle, CanonError> {
    let query = canonical(|out| {
        out.object(|q| {
            q.str("schema", "frob.kernel.query/1")?;
            q.str("model", model)?;
            q.array("assumptions", |_| Ok(()))?;
            q.member("domain", write_domain)?;
            q.member("policy_class", write_policy)?;
            q.array("quantifiers", |_| Ok(()))?;
            q.object("statement", |s| {
                s.str("schema", schema)?;
                statement(s)
            })
        })
    })?;
    let query_digest = hash_blob(query.as_bytes());
    let policy = hash_blob(canonical(write_policy)?.as_bytes());
    let envelope = |root: &str| {
        canonical(|out| {
            out.object(|b| {
                b.str("schema", "frob.cert/1")?;
                b.object("claim", |claim| {
                    claim.str("kind", "kernel-identity")?;
                    claim.str("class", "Certified")?;
                    claim.str("horizon", "none")?;
                    claim.array("quantifiers", |_| Ok(()))
                })?;
                b.object("query", |q| {
                    q.str("bytes", query.as_str())?;
                    q.str("blake3", &query_digest.to_hex())
                })?;
                b.object("definitions", |d| {
                    d.str("units", "SI")?;
                    d.str("frame", frames)?;
                    d.array("clocks", |_| Ok(()))?;
                    d.array("ports_ordered", |_| Ok(()))
                })?;
                b.array("assumptions", |_| Ok(()))?;
                b.member("domain", write_domain)?;
                b.object("plant", |p| {
                    p.str("model", model)?;
                    p.str("policy_class", &policy.to_hex())
                })?;
                b.object("proof", |p| {
                    p.str("kind", "poly-identity")?;
                    p.int53("version", 1)?;
                    p.array("primitive_equations", |a| {
                        a.push_str("lhs = rhs over Q");
                        Ok(())
                    })?;
                    p.object("payload", &payload)
                })?;
                b.object("checker", |checker| {
                    checker.str("name", "frob-verify")?;
                    checker.str("build", "0.0.1")
                })?;
                b.str("expected_verdict", expected_verdict)?;
                b.object("lineage", |lineage| {
                    lineage.str("merkle_root", root)?;
                    lineage.array("alpha_spend", |_| Ok(()))
                })?;
                b.object("authorization", |auth| {
                    let flags = NoAuthorization::VALUE;
                    auth.bool("execution_authorized", flags.execution_authorized.as_bool())?;
                    auth.bool(
                        "hardware_safety_signoff",
                        flags.hardware_safety_signoff.as_bool(),
                    )?;
                    auth.bool(
                        "sim_to_real_certified",
                        flags.sim_to_real_certified.as_bool(),
                    )
                })
            })
        })
    };
    let merkle_root = hash_blob(envelope("")?.as_bytes());
    let bytes = envelope(&merkle_root.to_hex())?;
    Ok(WrittenBundle {
        bundle_digest: hash_blob(bytes.as_bytes()),
        bundle_bytes: bytes.into_bytes(),
        query_digest,
        query_bytes: query.into_bytes(),
        merkle_root,
    })
}

fn canonical(
    write: impl FnOnce(Value<'_>) -> Result<(), CanonError>,
) -> Result<CanonicalBytes, CanonError> {
    let mut w = CanonWriter::new();
    write(w.value()?)?;
    w.finish()
}

fn write_policy(v: Value<'_>) -> Result<(), CanonError> {
    v.object(|o| {
        o.str("kind", "polynomial-identity")?;
        o.str("randomization", "none")
    })
}

fn write_domain(v: Value<'_>) -> Result<(), CanonError> {
    v.object(|d| {
        d.str("chart", "formal polynomial inputs over Q")?;
        d.object("cell", |c| {
            for key in ["lo", "hi"] {
                c.array(key, |a| {
                    a.push_str("0");
                    a.push_str("1");
                    Ok(())
                })?;
            }
            Ok(())
        })
    })
}

struct Equation {
    model: &'static str,
    frames: &'static str,
    variables: Vec<&'static str>,
    lhs: Expression,
    rhs: Expression,
}

impl Equation {
    fn statement(&self, s: &mut Object<'_>) -> Result<(), CanonError> {
        s.array("variables", |a| {
            for name in &self.variables {
                a.push_str(name);
            }
            Ok(())
        })?;
        s.member("lhs", |v| self.lhs.write(v))?;
        s.member("rhs", |v| self.rhs.write(v))
    }
}

// The fixed formulas below construct nodes in topological order. Every
// edge refers to a child already in this expression's own node array.
type Id = usize;
type Vector = [Id; 3];
type Matrix = [Vector; 3];

enum Node {
    Var(&'static str),
    Integer(i32),
    Neg(Id),
    Sum(Vec<Id>),
    Product(Vec<Id>),
}

impl Node {
    fn write(&self, v: Value<'_>) -> Result<(), CanonError> {
        v.object(|o| match self {
            Self::Var(name) => {
                o.str("op", "var")?;
                o.str("name", name)
            }
            Self::Integer(n) => {
                o.str("op", "const")?;
                o.str("value", &n.to_string())
            }
            Self::Neg(x) => {
                o.str("op", "neg")?;
                o.int53("arg", *x as i64)
            }
            Self::Sum(items) | Self::Product(items) => {
                o.str(
                    "op",
                    if matches!(self, Self::Sum(_)) {
                        "sum"
                    } else {
                        "product"
                    },
                )?;
                o.array("args", |args| {
                    for &item in items {
                        args.push_int53(item as i64)?;
                    }
                    Ok(())
                })
            }
        })
    }
}

struct Expression {
    nodes: Vec<Node>,
    root: Id,
}

impl Expression {
    fn write(&self, v: Value<'_>) -> Result<(), CanonError> {
        v.object(|o| {
            o.array("nodes", |a| {
                for node in &self.nodes {
                    a.push(|v| node.write(v))?;
                }
                Ok(())
            })?;
            o.int53("root", self.root as i64)
        })
    }
}

#[derive(Default)]
struct Dag(Vec<Node>);

impl Dag {
    fn push(&mut self, node: Node) -> Id {
        self.0.push(node);
        self.0.len() - 1
    }
    fn var(&mut self, name: &'static str) -> Id {
        self.push(Node::Var(name))
    }
    fn vector(&mut self, names: [&'static str; 3]) -> Vector {
        names.map(|s| self.var(s))
    }
    fn neg(&mut self, x: Id) -> Id {
        self.push(Node::Neg(x))
    }
    fn sum<const N: usize>(&mut self, xs: [Id; N]) -> Id {
        self.push(Node::Sum(xs.into()))
    }
    fn mul<const N: usize>(&mut self, xs: [Id; N]) -> Id {
        self.push(Node::Product(xs.into()))
    }
    fn plus(&mut self, x: Vector, y: Vector) -> Vector {
        std::array::from_fn(|i| self.sum([x[i], y[i]]))
    }
    fn dot(&mut self, x: Vector, y: Vector) -> Id {
        let terms: Vector = std::array::from_fn(|i| self.mul([x[i], y[i]]));
        self.sum(terms)
    }
    fn cross(&mut self, x: Vector, y: Vector) -> Vector {
        std::array::from_fn(|i| {
            let j = (i + 1) % 3;
            let k = (i + 2) % 3;
            let a = self.mul([x[j], y[k]]);
            let b = self.mul([x[k], y[j]]);
            let minus = self.neg(b);
            self.sum([a, minus])
        })
    }
    fn apply(&mut self, matrix: Matrix, x: Vector) -> Vector {
        matrix.map(|row| self.dot(row, x))
    }
    fn norm(&mut self, q: [Id; 4]) -> Id {
        let squares = q.map(|x| self.mul([x, x]));
        self.sum(squares)
    }

    /// Numerator of R(q) = Q/h, h = q dot q. In particular Q_01 is
    /// 2(xy - sz) for scalar-first q = (s,x,y,z).
    fn rotation(&mut self, q: [Id; 4]) -> Matrix {
        self.rotation_with_skew(q, 2)
    }
    fn rotation_with_skew(&mut self, q: [Id; 4], coefficient: i32) -> Matrix {
        let [s, x, y, z] = q;
        let u = [x, y, z];
        let ss = self.mul([s, s]);
        let uu = self.dot(u, u);
        let minus = self.neg(uu);
        let delta = self.sum([ss, minus]);
        let two = self.push(Node::Integer(2));
        let factor = if coefficient == 2 {
            two
        } else {
            self.push(Node::Integer(coefficient))
        };
        std::array::from_fn(|i| {
            std::array::from_fn(|j| {
                let symmetric = self.mul([two, u[i], u[j]]);
                if i == j {
                    return self.sum([delta, symmetric]);
                }
                let skew = self.mul([factor, s, u[3 - i - j]]);
                let skew = if (i + 1) % 3 == j {
                    self.neg(skew)
                } else {
                    skew
                };
                self.sum([symmetric, skew])
            })
        })
    }

    fn finish(self, root: Id) -> Expression {
        Expression {
            nodes: self.0,
            root,
        }
    }
}
