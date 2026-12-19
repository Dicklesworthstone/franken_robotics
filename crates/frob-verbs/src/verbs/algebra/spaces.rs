//! Decode the same channel spaces on the CLI and MCP surfaces. A design
//! always uses the computed group and the layout's own channel ordering.

use super::Tree;
use frob_algebra::{
    SignedPermOp,
    blocks::Presentation,
    group::{
        context::ObsGroup,
        quad::{Cohort, observations},
    },
    irreps::{Error, Group, MAX_CHANNELS, MAX_GENERATORS, Result, Space},
};

fn invalid(message: &str) -> Error {
    Error::Invalid(message.to_owned())
}

fn array(value: &Tree) -> Result<&[Tree]> {
    value
        .as_array()
        .ok_or_else(|| invalid("expected a JSON array"))
}

fn coordinate<T: TryFrom<i64>>(value: &Tree) -> Result<T> {
    value
        .as_int53()
        .and_then(|n| n.try_into().ok())
        .ok_or_else(|| invalid("generator coordinate is not an integer in range"))
}

fn generators(value: &Tree) -> Result<Vec<SignedPermOp>> {
    // CLI structured arguments arrive as text. JSON requests can carry
    // the array directly. Neither form reads a file named by the caller.
    let parsed;
    let value = if let Some(raw) = value.as_str() {
        parsed = Tree::parse(raw.as_bytes()).map_err(|_| invalid("malformed generator JSON"))?;
        &parsed
    } else {
        value
    };
    let ops = array(value)?;
    if !(1..=MAX_GENERATORS).contains(&ops.len()) {
        return Err(invalid("wrong number of generators"));
    }
    ops.iter()
        .map(|op| {
            if op.as_object().is_none_or(|fields| fields.len() != 2) {
                return Err(invalid("each generator must contain images and signs"));
            }
            let images = array(
                op.get("images")
                    .or_else(|| op.get("perm"))
                    .ok_or_else(|| invalid("missing generator images"))?,
            )?;
            let signs = array(
                op.get("signs")
                    .ok_or_else(|| invalid("missing generator signs"))?,
            )?;
            if signs.len() != images.len() || images.is_empty() {
                return Err(invalid("empty or inconsistent generator dimensions"));
            }
            if images.len() > MAX_CHANNELS {
                return Err(Error::Budget {
                    expression: "signed channel index",
                    bits: (images.len() - 1).bit_width(),
                    limit: (MAX_CHANNELS - 1).bit_width(),
                });
            }
            Ok(SignedPermOp::new(
                images.iter().map(coordinate).collect::<Result<_>>()?,
                signs.iter().map(coordinate).collect::<Result<_>>()?,
            )?)
        })
        .collect()
}

fn family(raw: &str) -> Result<Presentation> {
    if raw == "S4" {
        return Ok(Presentation::Symmetric4);
    }
    let base = raw.strip_suffix("xC2").unwrap_or(raw);
    let double = raw != base;
    let (letter, n) = base
        .split_at_checked(1)
        .ok_or_else(|| invalid("expected a C or D family"))?;
    if n.starts_with('0') || !n.bytes().all(|x| x.is_ascii_digit()) {
        return Err(invalid("expected a positive rotation order"));
    }
    let n = n.parse().map_err(|_| invalid("invalid rotation order"))?;
    Ok(match (letter, double) {
        ("C", false) => Presentation::Cyclic(n),
        ("D", false) => Presentation::Dihedral(n),
        ("C", true) => Presentation::CyclicTimesC2(n),
        ("D", true) => Presentation::DihedralTimesC2(n),
        _ => {
            return Err(invalid(
                "supported families are Cn, Dn, CnxC2, DnxC2 and S4",
            ));
        }
    })
}

pub(super) struct Source {
    pub group: Group,
    pub kind: &'static str,
    pub design: Option<Cohort>,
    pub model: Option<String>,
    observations: Option<Vec<SignedPermOp>>,
    joints: Vec<SignedPermOp>,
    actions: Vec<SignedPermOp>,
}

impl Source {
    pub fn resolve(args: &Tree) -> Result<Self> {
        let named = |key: &str| args.get(key).and_then(Tree::as_str);
        let supplied = ["family", "generators", "design"]
            .iter()
            .filter(|key| args.get(key).is_some())
            .count();
        if supplied != 1 {
            return Err(invalid("choose exactly one group source"));
        }
        if let Some(name) = named("design") {
            let cohort =
                Cohort::named(name).ok_or_else(|| invalid("unknown planar quadruped design"))?;
            let mechanical = match (named("task"), named("group")) {
                (None, None | Some("mech")) | (Some("flat-velocity"), Some("mech")) => true,
                (Some("flat-velocity"), None | Some("obs")) => false,
                _ => return Err(invalid("an observed design needs the flat-velocity task")),
            };
            return Self::bound(cohort, mechanical);
        }
        if args.get("task").is_some() || args.get("group").is_some() {
            return Err(invalid("task and group require a design"));
        }
        let (group, kind) = if let Some(spec) = named("family") {
            (Group::family(family(spec)?)?, "family")
        } else {
            let raw = args
                .get("generators")
                .ok_or_else(|| invalid("missing signed generators"))?;
            (Group::generated(&generators(raw)?)?, "declared")
        };
        Ok(Self {
            group,
            kind,
            design: None,
            model: None,
            observations: None,
            joints: vec![],
            actions: vec![],
        })
    }

    fn bound(cohort: Cohort, mechanical: bool) -> Result<Self> {
        let obs = observations(cohort)?;
        let mech = obs.mechanical();
        let (group, inputs, actions, ids) = if mechanical {
            let group = mechanical_regular(&obs)?;
            let ids = mech.elements().elements();
            // Only return mechanical actions. Sensor channels have no
            // guaranteed meaning under the larger mechanical group.
            let motors = group
                .elements()
                .iter()
                .map(|x| Ok(mech.coordinate_images(ids[x.perm[0]])?.1.clone()))
                .collect::<Result<_>>()?;
            (group, None, motors, ids)
        } else {
            let (group, inputs, actions) = Group::observations(&obs)?;
            (group, Some(inputs), actions, obs.elements().elements())
        };
        let joints: Vec<_> = group
            .elements()
            .iter()
            .map(|x| Ok(mech.coordinate_images(ids[x.perm[0]])?.0.clone()))
            .collect::<Result<_>>()?;
        group.validate_action(&joints)?;
        group.validate_action(&actions)?;
        Ok(Self {
            group,
            kind: if mechanical { "mech" } else { "obs" },
            design: Some(cohort),
            model: Some(obs.key().model.as_str().into()),
            observations: inputs,
            joints,
            actions,
        })
    }

    pub fn channels(&self, args: &Tree, side: &str) -> Result<Vec<SignedPermOp>> {
        let pair = args.get("rep");
        if pair.is_some() && (args.get("in").is_some() || args.get("out").is_some()) {
            return Err(invalid("choose rep or in and out"));
        }
        if args.get("in").is_some() != args.get("out").is_some() {
            return Err(invalid("both in and out are required for separate spaces"));
        }
        let default = match (self.kind, side) {
            ("obs", "in") => "observations",
            ("mech", "in") => "joint-positions",
            ("obs" | "mech", _) => "actions",
            _ => "natural",
        };
        let name = match pair.or_else(|| args.get(side)) {
            Some(v) if v.as_str().is_none_or(|s| s.trim_start().starts_with('[')) => {
                return self.group.extend(&generators(v)?);
            }
            Some(v) => v
                .as_str()
                .ok_or_else(|| invalid("expected a channel space"))?,
            None => default,
        };
        if self.design.is_some() {
            match name {
                "joint-positions" | "joint-velocities" => return Ok(self.joints.clone()),
                "actions" => return Ok(self.actions.clone()),
                _ => {}
            }
        }
        if let Some(inputs) = &self.observations {
            let range = match name {
                "observations" => return Ok(inputs.clone()),
                "command" => Some(0..3),
                "body" => Some(3..6),
                "gravity" => Some(6..8),
                "traction" => Some(8..10),
                "stance" => Some(10..14),
                "range" => Some(14..15),
                _ => None,
            };
            if let Some(range) = range {
                return inputs
                    .iter()
                    .map(|x| {
                        let indices = x
                            .perm
                            .get(range.clone())
                            .ok_or(Error::Inconsistent("observation shape"))?;
                        if !indices.iter().all(|i| range.contains(i)) {
                            return Err(invalid("observation term is not invariant"));
                        }
                        SignedPermOp::new(
                            indices.iter().map(|i| i - range.start).collect(),
                            x.signs[range.clone()].to_vec(),
                        )
                        .map_err(Error::from)
                    })
                    .collect();
            }
        }
        name.parse::<Space>()?.resolve(&self.group)
    }
}

// Work in the discovered subgroup and keep its parent IDs separate from
// local column indices. Left multiplication is faithful even if a joint
// representation has a kernel.
fn mechanical_regular(obs: &ObsGroup) -> Result<Group> {
    let subgroup = obs.mechanical().elements();
    let ids = subgroup.elements();
    let mut gens = vec![];
    for &g in ids {
        if g == 0 && ids.len() > 1 {
            continue;
        }
        let perm = ids
            .iter()
            .map(|&h| {
                let k = subgroup.compose(g, h)?;
                ids.iter()
                    .position(|&i| i == k)
                    .ok_or(Error::Inconsistent("open mechanical action"))
            })
            .collect::<Result<_>>()?;
        gens.push(SignedPermOp::new(perm, vec![1; ids.len()])?);
    }
    let group = Group::generated(&gens)?;
    if group.order() != ids.len() {
        return Err(Error::Inconsistent("lost mechanical element"));
    }
    Ok(group)
}
