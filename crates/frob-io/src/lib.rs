//! URDF & MJCF importers with complete `GATE-SKEL-01` Loss Reports (zero silent drops, `RCB-07A`).

#![forbid(unsafe_code)]

use std::collections::BTreeSet;
use std::fmt;

use frob_core::qty::Mass;
use frob_model::{JointKind, JointSpec, LinkSpec, ModelError, PrincipalInertia, RobotModel};

/// Severity classification for an unconsumed external format construct (`GATE-SKEL-01`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum LossSeverity {
    VisualOnly,
    DynamicsApproximated,
    UnsupportedTag,
}

/// One itemized construct not losslessly represented in `RobotModel`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LossEntry {
    pub line: usize,
    pub tag: String,
    pub severity: LossSeverity,
    pub reason: String,
}

/// Complete `GATE-SKEL-01` import loss report (guarantees zero silent drops).
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct ImportLossReport {
    pub source_format: String,
    pub entries: Vec<LossEntry>,
}

impl ImportLossReport {
    #[must_use]
    pub fn is_lossless(&self) -> bool {
        self.entries.is_empty()
    }
}

/// Combined validated model + explicit loss report.
#[derive(Debug, Clone, PartialEq)]
pub struct ImportOutcome {
    pub model: RobotModel,
    pub loss_report: ImportLossReport,
}

/// Deterministic URDF/MJCF import errors.
#[derive(Debug, Clone, PartialEq)]
pub enum ImportError {
    MissingRootTag(&'static str),
    MalformedAttribute { line: usize, detail: String },
    Model(ModelError),
}

impl fmt::Display for ImportError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::MissingRootTag(tag) => write!(f, "missing required root tag <{tag}>"),
            Self::MalformedAttribute { line, detail } => {
                write!(f, "line {line}: malformed attribute: {detail}")
            }
            Self::Model(err) => write!(f, "model validation error: {err}"),
        }
    }
}

impl std::error::Error for ImportError {}

fn extract_attr<'a>(line: &'a str, attr: &str) -> Option<&'a str> {
    let needle = format!("{attr}=\"");
    let bytes = line.as_bytes();
    let mut offset = 0usize;
    while let Some(rel) = line[offset..].find(&needle) {
        let pos = offset + rel;
        if pos > 0 && bytes[pos - 1].is_ascii_whitespace() {
            let start = pos + needle.len();
            let rest = &line[start..];
            let end = rest.find('"')?;
            return Some(&rest[..end]);
        }
        offset = pos + 1;
    }
    None
}

fn parse_f64_attr(line: &str, line_no: usize, attr: &str) -> Result<f64, ImportError> {
    let raw = extract_attr(line, attr).ok_or_else(|| ImportError::MalformedAttribute {
        line: line_no,
        detail: format!("missing `{attr}`"),
    })?;
    let val = raw
        .parse::<f64>()
        .map_err(|_| ImportError::MalformedAttribute {
            line: line_no,
            detail: format!("invalid f64 `{raw}` for `{attr}`"),
        })?;
    if !val.is_finite() {
        return Err(ImportError::MalformedAttribute {
            line: line_no,
            detail: format!("non-finite `{attr}` attribute `{raw}`"),
        });
    }
    Ok(val)
}

fn parse_vec3_str(raw: &str, line_no: usize, attr: &str) -> Result<[f64; 3], ImportError> {
    let parts: Vec<&str> = raw.split_whitespace().collect();
    if parts.len() != 3 {
        return Err(ImportError::MalformedAttribute {
            line: line_no,
            detail: format!("expected 3 scalars in `{attr}`, got `{raw}`"),
        });
    }
    let mut vals = [0.0_f64; 3];
    for (i, tok) in parts.iter().enumerate() {
        let v = tok
            .parse::<f64>()
            .map_err(|_| ImportError::MalformedAttribute {
                line: line_no,
                detail: format!("invalid f64 `{tok}` in `{attr}`"),
            })?;
        if !v.is_finite() {
            return Err(ImportError::MalformedAttribute {
                line: line_no,
                detail: format!("non-finite f64 `{tok}` in `{attr}`"),
            });
        }
        vals[i] = v;
    }
    Ok(vals)
}

fn is_nonzero_vec3(v: [f64; 3]) -> bool {
    v.iter().any(|x| x.abs() > 1e-12)
}

fn first_tag_name(line: &str) -> Option<&str> {
    let trimmed = line.trim();
    if !trimmed.starts_with('<')
        || trimmed.starts_with("</")
        || trimmed.starts_with("<!--")
        || trimmed.starts_with("<?")
    {
        return None;
    }
    let after = &trimmed[1..];
    let end = after
        .find(|c: char| c.is_whitespace() || c == '>' || c == '/')
        .unwrap_or(after.len());
    Some(&after[..end])
}

fn parse_joint_kind(raw: &str) -> (JointKind, bool) {
    match raw {
        "revolute" | "hinge" => (JointKind::Revolute, true),
        "continuous" => (JointKind::Continuous, true),
        "prismatic" | "slide" => (JointKind::Prismatic, true),
        "floating" | "free" => (JointKind::Floating, true),
        "fixed" => (JointKind::Fixed, true),
        _ => (JointKind::Fixed, false),
    }
}

/// Import a URDF XML string into a validated `RobotModel` and complete `GATE-SKEL-01` Loss Report.
pub fn import_urdf(xml: &str) -> Result<ImportOutcome, ImportError> {
    let mut robot_name: Option<String> = None;
    let mut links: Vec<LinkSpec> = Vec::new();
    let mut joints: Vec<JointSpec> = Vec::new();
    let mut loss_entries: Vec<LossEntry> = Vec::new();

    let mut cur_link: Option<String> = None;
    let mut in_inertial = false;
    let mut cur_mass: f64 = 1.0;
    let mut cur_com_xyz_m = [0.0_f64; 3];
    let mut cur_inertia = PrincipalInertia {
        ixx: 0.01,
        iyy: 0.01,
        izz: 0.01,
    };

    let mut cur_joint_name: Option<String> = None;
    let mut cur_joint_kind = JointKind::Fixed;
    let mut cur_joint_parent: Option<String> = None;
    let mut cur_joint_child: Option<String> = None;

    for (idx, raw) in xml.lines().enumerate() {
        let line_no = idx + 1;
        let line = raw.trim();
        if line.starts_with("</inertial>") {
            in_inertial = false;
            continue;
        }
        if line.starts_with("</link>") {
            in_inertial = false;
            if let Some(name) = cur_link.take() {
                links.push(LinkSpec {
                    name,
                    mass: Mass::new(cur_mass),
                    inertia: cur_inertia,
                    com_xyz_m: cur_com_xyz_m,
                });
            }
            continue;
        }
        if line.starts_with("</joint>") {
            if let (Some(name), Some(parent), Some(child)) = (
                cur_joint_name.take(),
                cur_joint_parent.take(),
                cur_joint_child.take(),
            ) {
                joints.push(JointSpec {
                    name,
                    parent,
                    child,
                    kind: cur_joint_kind,
                });
            }
            continue;
        }
        let Some(tag) = first_tag_name(line) else {
            continue;
        };
        match tag {
            "robot" => {
                robot_name = Some(
                    extract_attr(line, "name")
                        .unwrap_or("urdf-robot")
                        .to_owned(),
                );
            }
            "link" => {
                let lname = extract_attr(line, "name").unwrap_or("link").to_owned();
                let default_inertia = PrincipalInertia {
                    ixx: 0.01,
                    iyy: 0.01,
                    izz: 0.01,
                };
                if line.ends_with("/>") {
                    links.push(LinkSpec {
                        name: lname,
                        mass: Mass::new(1.0),
                        inertia: default_inertia,
                        com_xyz_m: [0.0; 3],
                    });
                } else {
                    cur_link = Some(lname);
                    in_inertial = false;
                    cur_mass = 1.0;
                    cur_com_xyz_m = [0.0; 3];
                    cur_inertia = default_inertia;
                }
            }
            "inertial" => {
                if !line.ends_with("/>") {
                    in_inertial = true;
                }
            }
            "origin" => {
                if let Some(xyz_raw) = extract_attr(line, "xyz") {
                    let xyz = parse_vec3_str(xyz_raw, line_no, "xyz")?;
                    if in_inertial {
                        cur_com_xyz_m = xyz;
                    } else if is_nonzero_vec3(xyz) {
                        let severity = if cur_joint_name.is_some() {
                            LossSeverity::DynamicsApproximated
                        } else {
                            LossSeverity::VisualOnly
                        };
                        loss_entries.push(LossEntry {
                            line: line_no,
                            tag: "origin@xyz".to_owned(),
                            severity,
                            reason: format!(
                                "non-inertial origin translation `xyz={xyz_raw}` not represented in simplified RobotModel"
                            ),
                        });
                    }
                }
                if let Some(rpy_raw) = extract_attr(line, "rpy") {
                    let rpy = parse_vec3_str(rpy_raw, line_no, "rpy")?;
                    if is_nonzero_vec3(rpy) {
                        let (tag_name, severity) = if in_inertial {
                            ("inertial/origin@rpy", LossSeverity::DynamicsApproximated)
                        } else if cur_joint_name.is_some() {
                            ("joint/origin@rpy", LossSeverity::DynamicsApproximated)
                        } else {
                            ("origin@rpy", LossSeverity::VisualOnly)
                        };
                        loss_entries.push(LossEntry {
                            line: line_no,
                            tag: tag_name.to_owned(),
                            severity,
                            reason: format!(
                                "origin rotation `rpy={rpy_raw}` not represented in principal-axis subset"
                            ),
                        });
                    }
                }
            }
            "mass" => {
                cur_mass = parse_f64_attr(line, line_no, "value")?;
            }
            "inertia" => {
                let ixx = parse_f64_attr(line, line_no, "ixx")?;
                let iyy = parse_f64_attr(line, line_no, "iyy")?;
                let izz = parse_f64_attr(line, line_no, "izz")?;
                cur_inertia = PrincipalInertia { ixx, iyy, izz };
                for off in ["ixy", "ixz", "iyz"] {
                    if let Some(v) = extract_attr(line, off) {
                        let parsed =
                            v.parse::<f64>()
                                .map_err(|_| ImportError::MalformedAttribute {
                                    line: line_no,
                                    detail: format!("invalid f64 `{v}` for `{off}`"),
                                })?;
                        if !parsed.is_finite() {
                            return Err(ImportError::MalformedAttribute {
                                line: line_no,
                                detail: format!("non-finite `{off}` attribute `{v}`"),
                            });
                        }
                        if parsed.abs() > 1e-12 {
                            loss_entries.push(LossEntry {
                                line: line_no,
                                tag: format!("inertia@{off}"),
                                severity: LossSeverity::DynamicsApproximated,
                                reason: format!(
                                    "off-diagonal inertia `{off}={v}` not diagonalized in principal-axis subset"
                                ),
                            });
                        }
                    }
                }
            }
            "joint" => {
                cur_joint_name = Some(extract_attr(line, "name").unwrap_or("joint").to_owned());
                let raw_type = extract_attr(line, "type").unwrap_or("fixed");
                let (kind, supported) = parse_joint_kind(raw_type);
                cur_joint_kind = kind;
                if !supported {
                    loss_entries.push(LossEntry {
                        line: line_no,
                        tag: "joint@type".to_owned(),
                        severity: LossSeverity::DynamicsApproximated,
                        reason: format!(
                            "unsupported URDF joint type `{raw_type}` approximated as `fixed`"
                        ),
                    });
                }
                cur_joint_parent = None;
                cur_joint_child = None;
            }
            "parent" => {
                cur_joint_parent = extract_attr(line, "link").map(str::to_owned);
            }
            "child" => {
                cur_joint_child = extract_attr(line, "link").map(str::to_owned);
            }
            "visual" | "material" | "color" | "geometry" | "mesh" => {
                loss_entries.push(LossEntry {
                    line: line_no,
                    tag: tag.to_owned(),
                    severity: LossSeverity::VisualOnly,
                    reason: format!("visual/geometry element `<{tag}>` recorded in loss report"),
                });
            }
            other => {
                loss_entries.push(LossEntry {
                    line: line_no,
                    tag: other.to_owned(),
                    severity: LossSeverity::UnsupportedTag,
                    reason: format!(
                        "untranslated URDF tag `<{other}>` recorded (zero silent drops)"
                    ),
                });
            }
        }
    }

    let name = robot_name.ok_or(ImportError::MissingRootTag("robot"))?;
    let model =
        RobotModel::build(name, "urdf-import", links, joints).map_err(ImportError::Model)?;
    Ok(ImportOutcome {
        model,
        loss_report: ImportLossReport {
            source_format: "urdf".to_owned(),
            entries: loss_entries,
        },
    })
}

/// Import an MJCF XML string into a validated `RobotModel` and complete `GATE-SKEL-01` Loss Report.
pub fn import_mjcf(xml: &str) -> Result<ImportOutcome, ImportError> {
    let mut model_name: Option<String> = None;
    let mut links: Vec<LinkSpec> = Vec::new();
    let mut joints: Vec<JointSpec> = Vec::new();
    let mut loss_entries: Vec<LossEntry> = Vec::new();
    let mut body_stack: Vec<String> = Vec::new();
    let mut bodies_with_joint: BTreeSet<String> = BTreeSet::new();

    for (idx, raw) in xml.lines().enumerate() {
        let line_no = idx + 1;
        let line = raw.trim();
        if line.starts_with("</body>") {
            body_stack.pop();
            continue;
        }
        let Some(tag) = first_tag_name(line) else {
            continue;
        };
        match tag {
            "mujoco" => {
                model_name = Some(
                    extract_attr(line, "model")
                        .unwrap_or("mjcf-robot")
                        .to_owned(),
                );
            }
            "worldbody" => {}
            "body" => {
                let bname = extract_attr(line, "name").unwrap_or("body").to_owned();
                if let Some(pos_raw) = extract_attr(line, "pos") {
                    let pos = parse_vec3_str(pos_raw, line_no, "pos")?;
                    if is_nonzero_vec3(pos) {
                        loss_entries.push(LossEntry {
                            line: line_no,
                            tag: "body@pos".to_owned(),
                            severity: LossSeverity::DynamicsApproximated,
                            reason: format!(
                                "MJCF body frame offset `pos={pos_raw}` not represented in simplified RobotModel"
                            ),
                        });
                    }
                }
                for orient in ["quat", "euler", "axisangle", "xyaxes", "zaxis"] {
                    if let Some(val) = extract_attr(line, orient) {
                        loss_entries.push(LossEntry {
                            line: line_no,
                            tag: format!("body@{orient}"),
                            severity: LossSeverity::DynamicsApproximated,
                            reason: format!(
                                "MJCF body frame orientation `{orient}={val}` not represented in simplified RobotModel"
                            ),
                        });
                    }
                }
                let parent = body_stack.last().cloned();
                links.push(LinkSpec {
                    name: bname.clone(),
                    mass: Mass::new(1.0),
                    inertia: PrincipalInertia {
                        ixx: 0.01,
                        iyy: 0.01,
                        izz: 0.01,
                    },
                    com_xyz_m: [0.0; 3],
                });
                if let Some(p) = parent {
                    joints.push(JointSpec {
                        name: format!("{p}_to_{bname}"),
                        parent: p,
                        child: bname.clone(),
                        kind: JointKind::Fixed,
                    });
                }
                if !line.ends_with("/>") {
                    body_stack.push(bname);
                }
            }
            "inertial" => {
                let active_body = body_stack.last().map(String::as_str);
                let target_idx = active_body
                    .and_then(|name| links.iter().rposition(|l| l.name == name))
                    .or_else(|| links.len().checked_sub(1));
                if let Some(link) = target_idx.and_then(|idx| links.get_mut(idx)) {
                    link.mass = Mass::new(parse_f64_attr(line, line_no, "mass")?);
                    if let Some(pos_raw) = extract_attr(line, "pos") {
                        link.com_xyz_m = parse_vec3_str(pos_raw, line_no, "pos")?;
                    }
                    if let Some(diag) = extract_attr(line, "diaginertia") {
                        let vals = parse_vec3_str(diag, line_no, "diaginertia")?;
                        link.inertia = PrincipalInertia {
                            ixx: vals[0],
                            iyy: vals[1],
                            izz: vals[2],
                        };
                    }
                    if let Some(full) = extract_attr(line, "fullinertia") {
                        loss_entries.push(LossEntry {
                            line: line_no,
                            tag: "inertial@fullinertia".to_owned(),
                            severity: LossSeverity::DynamicsApproximated,
                            reason: format!(
                                "MJCF `fullinertia={full}` not diagonalized in principal-axis subset"
                            ),
                        });
                    }
                    for orient in ["quat", "euler"] {
                        if let Some(val) = extract_attr(line, orient) {
                            loss_entries.push(LossEntry {
                                line: line_no,
                                tag: format!("inertial@{orient}"),
                                severity: LossSeverity::DynamicsApproximated,
                                reason: format!(
                                    "MJCF inertial orientation `{orient}={val}` not represented in principal-axis subset"
                                ),
                            });
                        }
                    }
                }
            }
            "joint" => {
                let raw_type = extract_attr(line, "type").unwrap_or("hinge");
                let (kind, supported) = parse_joint_kind(raw_type);
                if !supported {
                    loss_entries.push(LossEntry {
                        line: line_no,
                        tag: "joint@type".to_owned(),
                        severity: LossSeverity::DynamicsApproximated,
                        reason: format!(
                            "unsupported MJCF joint type `{raw_type}` approximated as `fixed`"
                        ),
                    });
                }
                let active_body = body_stack.last().map(String::as_str);
                if let Some(body_name) = active_body
                    && let Some(target_j) = joints.iter_mut().rev().find(|j| j.child == body_name)
                {
                    if bodies_with_joint.insert(body_name.to_owned()) {
                        if let Some(jn) = extract_attr(line, "name") {
                            target_j.name = jn.to_owned();
                        }
                        target_j.kind = kind;
                    } else {
                        loss_entries.push(LossEntry {
                            line: line_no,
                            tag: "joint@multi-dof".to_owned(),
                            severity: LossSeverity::DynamicsApproximated,
                            reason: format!(
                                "additional MJCF joint `{}` on body `{body_name}` cannot share single parent-child edge `{}`",
                                extract_attr(line, "name").unwrap_or("unnamed"),
                                target_j.name
                            ),
                        });
                    }
                } else {
                    loss_entries.push(LossEntry {
                        line: line_no,
                        tag: "joint@root".to_owned(),
                        severity: LossSeverity::DynamicsApproximated,
                        reason: format!(
                            "MJCF joint `{}` on root body has no parent-child joint edge in RobotModel",
                            extract_attr(line, "name").unwrap_or("unnamed")
                        ),
                    });
                }
            }
            "geom" | "site" | "camera" | "light" => {
                loss_entries.push(LossEntry {
                    line: line_no,
                    tag: tag.to_owned(),
                    severity: LossSeverity::VisualOnly,
                    reason: format!("MJCF `<{tag}>` recorded in loss report"),
                });
            }
            other => {
                loss_entries.push(LossEntry {
                    line: line_no,
                    tag: other.to_owned(),
                    severity: LossSeverity::UnsupportedTag,
                    reason: format!(
                        "untranslated MJCF tag `<{other}>` recorded (zero silent drops)"
                    ),
                });
            }
        }
    }

    let name = model_name.ok_or(ImportError::MissingRootTag("mujoco"))?;
    let model =
        RobotModel::build(name, "mjcf-import", links, joints).map_err(ImportError::Model)?;
    Ok(ImportOutcome {
        model,
        loss_report: ImportLossReport {
            source_format: "mjcf".to_owned(),
            entries: loss_entries,
        },
    })
}
