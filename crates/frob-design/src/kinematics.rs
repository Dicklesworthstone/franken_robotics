//! The exact kinematic input to A-01. Joint axes and points use the
//! common home frame. Rotations are sampled by rational half-angle
//! tangents, translations by signed travel in metres.

use frob_core::exact::{Budget, Error as Arithmetic, HOST_BITS, Rational as Q};
use frob_core::json::{Json, Limits, Spanned, admit};
use std::collections::BTreeSet;

pub type Vector = [Q; 3];

// A joint holds a handful of these, and its readers match on slices of them, which a box would prevent.
#[allow(clippy::large_enum_variant)]
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Generator {
    Rotation {
        axis: Vector,
        point: Vector,
        pitch: Q,
    },
    Translation(Vector),
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Joint {
    pub name: String,
    pub parent: String,
    pub child: String,
    pub class: String,
    pub basis: Vec<Generator>,
    pub actuated: usize,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Closure {
    pub name: String,
    pub joint: String,
    pub moving: bool,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Design {
    pub name: String,
    pub root: String,
    pub floating: bool,
    pub synthetic: bool,
    pub joints: Vec<Joint>,
    pub closures: Vec<Closure>,
    /// Additional joint coordinates. The zero pose is always first.
    pub samples: Vec<Vec<Q>>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Error {
    Syntax,
    Version,
    Integer,
    Shape(&'static str),
    Class(String),
    Exact(Arithmetic),
}

impl From<Arithmetic> for Error {
    fn from(value: Arithmetic) -> Self {
        Self::Exact(value)
    }
}

fn fields(v: &Json<'_>, names: &[&str]) -> Result<(), Error> {
    let obj = v.as_object().ok_or(Error::Shape("expected object"))?;
    if obj.iter().any(|m| !names.contains(&m.name.as_str())) {
        return Err(Error::Shape("unknown field in kinematic design"));
    }
    Ok(())
}

fn field<'a, 'b>(v: &'a Json<'b>, name: &'static str) -> Result<&'a Spanned<'b>, Error> {
    v.get(name).ok_or(Error::Shape(name))
}

fn id(v: &Json<'_>, name: &'static str) -> Result<String, Error> {
    let value = field(v, name)?.as_str().ok_or(Error::Shape(name))?;
    if value.is_empty()
        || value.len() > 96
        || !value
            .bytes()
            .all(|c| c.is_ascii_alphanumeric() || c == b'_' || c == b'-')
    {
        return Err(Error::Shape(name));
    }
    Ok(value.into())
}

fn flag(v: &Json<'_>, name: &'static str, default: bool) -> Result<bool, Error> {
    v.get(name)
        .map_or(Ok(default), |x| x.as_bool().ok_or(Error::Shape(name)))
}

fn list<'a, 'b>(v: &'a Json<'b>, name: &'static str) -> Result<&'a [Spanned<'b>], Error> {
    field(v, name)?.as_array().ok_or(Error::Shape(name))
}

fn scalar(v: &Json<'_>, b: &mut Budget) -> Result<Q, Error> {
    match v.as_str() {
        Some(s) if s.bytes().any(|x| x.is_ascii_whitespace()) => {
            Err(Error::Shape("kinematic quantities use SI coefficients"))
        }
        Some(s) => Ok(Q::parse_design(s, b)?),
        None => Ok(Q::from(v.as_int53().map_err(|_| Error::Integer)?)),
    }
}

fn vector(v: &Json<'_>, key: &'static str, b: &mut Budget) -> Result<Vector, Error> {
    let [x, y, z] = list(v, key)? else {
        return Err(Error::Shape(key));
    };
    Ok([scalar(x, b)?, scalar(y, b)?, scalar(z, b)?])
}

fn numbers(v: &Json<'_>, key: &'static str, b: &mut Budget) -> Result<Vec<Q>, Error> {
    v.as_array()
        .ok_or(Error::Shape(key))?
        .iter()
        .map(|x| scalar(x, b))
        .collect()
}

fn screw(v: &Json<'_>, b: &mut Budget) -> Result<Generator, Error> {
    if v.get("translation").is_some() {
        fields(v, &["translation"])?;
        return Ok(Generator::Translation(vector(v, "translation", b)?));
    }
    fields(v, &["axis", "point", "pitch"])?;
    Ok(Generator::Rotation {
        axis: vector(v, "axis", b)?,
        point: vector(v, "point", b)?,
        pitch: scalar(field(v, "pitch")?, b)?,
    })
}

fn unit(k: usize) -> Vector {
    std::array::from_fn(|i| Q::from(i64::from(i == k)))
}

fn joint(v: &Json<'_>, b: &mut Budget) -> Result<Joint, Error> {
    fields(
        v,
        &[
            "name", "parent", "child", "class", "screws", "axis", "pitch", "limits", "actuated",
        ],
    )?;
    let name = id(v, "name")?;
    let class = id(v, "class")?;
    let n = match class.as_str() {
        "fixed" => 0,
        "R" | "P" | "H" => 1,
        "C" => 2,
        "S" | "E" => 3,
        "free" => 6,
        _ => return Err(Error::Class(name)),
    };
    match (n, v.get("limits")) {
        (0, None) => {}
        (1.., Some(x)) if x.as_str() == Some("unbounded") => {}
        _ => {
            return Err(Error::Shape(
                "limits must be unbounded except on fixed joints",
            ));
        }
    }
    let basis = if matches!(n, 0 | 6) {
        if v.get("screws").is_some() || v.get("axis").is_some() || v.get("pitch").is_some() {
            return Err(Error::Shape("fixed and free have implicit bases"));
        }
        (0..n)
            .map(|i| {
                if i < 3 {
                    Generator::Rotation {
                        axis: unit(i),
                        point: unit(3),
                        pitch: Q::from(0),
                    }
                } else {
                    Generator::Translation(unit(i - 3))
                }
            })
            .collect()
    } else if v.get("screws").is_some() {
        if v.get("axis").is_some() || v.get("pitch").is_some() {
            return Err(Error::Shape("axis and screws are exclusive"));
        }
        list(v, "screws")?
            .iter()
            .map(|s| screw(s, b))
            .collect::<Result<Vec<_>, _>>()?
    } else {
        let axis = vector(v, "axis", b)?;
        let pitch = v.get("pitch").map(|q| scalar(q, b)).transpose()?;
        match (class.as_str(), pitch) {
            ("P", None) => vec![Generator::Translation(axis)],
            ("R", None) => vec![Generator::Rotation {
                axis,
                point: unit(3),
                pitch: Q::from(0),
            }],
            ("H", Some(pitch)) => vec![Generator::Rotation {
                axis,
                point: unit(3),
                pitch,
            }],
            _ => return Err(Error::Class(name)),
        }
    };
    let rotating = basis
        .iter()
        .filter(|g| matches!(g, Generator::Rotation { .. }))
        .count();
    let pitched = basis
        .iter()
        .filter(|g| matches!(g, Generator::Rotation{pitch,..} if !pitch.is_zero()))
        .count();
    let expected = match class.as_str() {
        "R" | "H" | "C" | "E" => 1,
        "S" | "free" => 3,
        _ => 0,
    };
    if basis.len() != n || rotating != expected || pitched != usize::from(class == "H") {
        return Err(Error::Class(name));
    }
    let actuated = v
        .get("actuated")
        .map(|a| a.as_int53().map_err(|_| Error::Integer))
        .transpose()?
        .unwrap_or(0);
    let actuated = usize::try_from(actuated).map_err(|_| Error::Shape("actuated"))?;
    if actuated > n {
        return Err(Error::Shape("actuated exceeds joint freedoms"));
    }
    Ok(Joint {
        name,
        parent: id(v, "parent")?,
        child: id(v, "child")?,
        class,
        basis,
        actuated,
    })
}

impl Design {
    /// Admit a closed kinematic projection of a `frob.design/1` file.
    /// Unknown mechanical terms are refused, never discarded.
    pub fn read(bytes: &[u8]) -> Result<Self, Error> {
        let doc = admit(bytes, &Limits::default()).map_err(|_| Error::Syntax)?;
        let root = doc.root();
        fields(
            root,
            &[
                "name",
                "schema",
                "synthetic",
                "root",
                "joints",
                "closures",
                "samples",
            ],
        )?;
        if field(root, "schema")?.as_str() != Some("frob.design/1") {
            return Err(Error::Version);
        }
        let base = field(root, "root")?;
        fields(base, &["body", "floating"])?;
        let mut b = Budget::new(
            "A-01 exact design coordinates",
            "SI, rational half-angle tangents",
            HOST_BITS,
        );
        let raw = list(root, "joints")?;
        if raw.len() > 256
            || list(root, "closures")?.len() > 32
            || list(root, "samples")?.len() > 64
        {
            return Err(Error::Shape("kinematic input limits"));
        }
        let joints = raw
            .iter()
            .map(|j| joint(j, &mut b))
            .collect::<Result<Vec<_>, _>>()?;
        let names: BTreeSet<_> = joints.iter().map(|j| &j.name).collect();
        if names.len() != joints.len() {
            return Err(Error::Shape("duplicate joint"));
        }
        let mut closures = Vec::new();
        for c in list(root, "closures")? {
            fields(c, &["name", "joint", "moving"])?;
            let closure = Closure {
                name: id(c, "name")?,
                joint: id(c, "joint")?,
                moving: flag(c, "moving", true)?,
            };
            if !names.contains(&closure.joint)
                || closures
                    .iter()
                    .any(|x: &Closure| x.name == closure.name || x.joint == closure.joint)
            {
                return Err(Error::Shape("invalid or duplicate closure"));
            }
            closures.push(closure);
        }
        let width: usize = joints.iter().map(|j| j.basis.len()).sum();
        if width > 256 {
            return Err(Error::Shape("too many joint coordinates"));
        }
        let mut samples = Vec::new();
        for v in list(root, "samples")? {
            let sample = numbers(v, "samples", &mut b)?;
            if sample.len() != width || sample.iter().all(Q::is_zero) || samples.contains(&sample) {
                return Err(Error::Shape("wrong coordinate count or repeated pose"));
            }
            samples.push(sample);
        }
        Ok(Self {
            name: id(root, "name")?,
            root: id(base, "body")?,
            floating: flag(base, "floating", false)?,
            synthetic: flag(root, "synthetic", false)?,
            joints,
            closures,
            samples,
        })
    }
}
