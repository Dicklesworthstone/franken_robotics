//! XML admission for a portable design. Resolve includes before hashing.
//! Fixed world shapes are kept for a standalone run and excluded when the
//! caller supplies a different world. No filesystem access in the airlock.
mod contacts;
pub use contacts::Inspection;

use super::batch::Draw;
use super::{
    ImportNote, RefereeScene, SceneOptions, apply_profile, convert_keyframes, scale_friction,
    scale_pair_friction,
};
use fs_io::mjcf::parse_mjcf_str;
use fs_io::mjcf_writer::write_mjcf_str;
use fs_io::quarantine::import_mesh;
use fs_io::urdf::{UrdfDocument, UrdfGeometry, parse_urdf_str};
use fs_io::xml::{XmlElement, parse_xml_str};
use fs_mbd_material::robot_import::{RobotImportOptions, TriangleMeshData};
use fs_query::hull::{ConvexHull, DEFAULT_COPLANAR_ANGLE_TOL_RAD};
use fs_runtime::robotics_import::{LoadedRoboticsScene, RoboticsImportOptions};
use std::collections::{BTreeMap, BTreeSet};
use std::fmt::Write as _;
use std::path::{Component, Path};

const BYTE_LIMIT: usize = 4 * 1024 * 1024;

#[derive(Debug, Clone)]
pub struct Source {
    pub text: String,
    pub format: &'static str,
    pub meshes: BTreeSet<String>,
    pub fixed: Vec<String>,
    robot_only: Option<String>,
    urdf: Option<Box<UrdfDocument>>,
}

fn path(base: &str, name: &str) -> Result<String, String> {
    let file = Path::new(base).join(name);
    if name.is_empty()
        || file
            .components()
            .any(|c| !matches!(c, Component::Normal(_) | Component::CurDir))
    {
        return Err(format!("expected a relative asset path, found {name}"));
    }
    Ok(file
        .components()
        .collect::<std::path::PathBuf>()
        .to_string_lossy()
        .into_owned())
}

fn escape(value: &str) -> String {
    value
        .replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
}

fn emit(node: &XmlElement, text: &mut String) {
    let _ = write!(text, "<{}", node.name);
    for a in &node.attributes {
        let _ = write!(text, r#" {}="{}""#, a.name, escape(&a.value));
    }
    if node.children.is_empty() && node.text.is_empty() {
        text.push_str("/>");
        return;
    }
    text.push('>');
    if !node.text.trim().is_empty() {
        text.push_str(&escape(&node.text));
    }
    for child in &node.children {
        emit(child, text);
    }
    let _ = write!(text, "</{}>", node.name);
}

struct Includes<F> {
    read: F,
    bytes: usize,
    count: usize,
    active: BTreeSet<String>,
}

impl<F: FnMut(&str) -> Result<Option<String>, String>> Includes<F> {
    fn include(&mut self, base: &str, raw: &str) -> Result<(String, String), String> {
        // Match fs-io's lookup order. Only an absent relative file permits
        // a second lookup. Never hide a refused path or an unreadable file.
        let name = path("", raw)?;
        if !base.is_empty() {
            let local = path(base, &name)?;
            if let Some(bytes) = (self.read)(&local)? {
                return Ok((local, bytes));
            }
        }
        let bytes = (self.read)(&name)?.ok_or_else(|| format!("missing include {name}"))?;
        Ok((name, bytes))
    }

    fn expand(&mut self, node: &mut XmlElement, base: &str, depth: usize) -> Result<(), String> {
        if depth > 96 {
            return Err("XML include depth exceeds 96".into());
        }
        for mut child in std::mem::take(&mut node.children) {
            if child.name != "include" {
                self.expand(&mut child, base, depth + 1)?;
                node.children.push(child);
                continue;
            }
            let file = child.attr("file").ok_or("include needs a file")?;
            if self.count >= 128 {
                return Err(format!("too many includes at {file}"));
            }
            let (name, bytes) = self.include(base, file)?;
            if !self.active.insert(name.clone()) {
                return Err(format!("cyclic include {name}"));
            }
            self.count += 1;
            self.bytes = self.bytes.saturating_add(bytes.len());
            if self.bytes > BYTE_LIMIT {
                return Err(format!("expanded source too large at {name}"));
            }
            let mut other = parse_xml_str(&bytes)
                .map_err(|e| format!("{name}: {e}"))?
                .root;
            if other.children.is_empty() {
                return Err(format!("empty include {name}"));
            }
            let dir = name.rsplit_once('/').map_or("", |(dir, _)| dir);
            self.expand(&mut other, dir, depth + 1)?;
            self.active.remove(&name);
            node.children.extend(other.children);
        }
        Ok(())
    }
}

// A joint moves all its descendants. A fixture welded to the world need not
// be a top-level geom. Preserve transforms on ancestors of moving bodies.
fn separate(node: &mut XmlElement, fixed: &mut Vec<String>) -> bool {
    if node
        .children
        .iter()
        .any(|c| matches!(c.name.as_str(), "joint" | "freejoint"))
    {
        return true;
    }
    let mut moving = false;
    node.children.retain_mut(|child| match child.name.as_str() {
        "geom" | "plane" => {
            let label = child
                .attr("name")
                .or_else(|| child.attr("type"))
                .unwrap_or("unnamed");
            fixed.push(format!(
                "world shape {label} excluded when a world is supplied"
            ));
            false
        }
        "body" => {
            let keep = separate(child, fixed);
            moving |= keep;
            keep
        }
        _ => true,
    });
    moving
}

impl Source {
    pub fn resolve(
        xml: &str,
        read: impl FnMut(&str) -> Result<Option<String>, String>,
    ) -> Result<Self, String> {
        if xml.len() > BYTE_LIMIT {
            return Err("robot XML exceeds 4 MiB".into());
        }
        let mut root = parse_xml_str(xml).map_err(|e| e.to_string())?.root;
        let format = match root.name.as_str() {
            "mujoco" => "mjcf",
            "robot" => "urdf",
            _ => return Err("expected an MJCF mujoco or URDF robot root".into()),
        };
        let mut resolver = Includes {
            read,
            bytes: xml.len(),
            count: 0,
            active: BTreeSet::new(),
        };
        resolver.expand(&mut root, "", 0)?;
        let text = if resolver.count == 0 {
            xml.to_owned()
        } else {
            let mut expanded = String::new();
            emit(&root, &mut expanded);
            if expanded.len() > BYTE_LIMIT {
                return Err("expanded XML exceeds 4 MiB".into());
            }
            expanded
        };
        // Use the same resolved names for the blob table and the engine.
        // URDF nests its compiler under <mujoco> and may bind one file at
        // different scales under distinct engine names.
        if format == "urdf" {
            let doc = parse_urdf_str(&text).map_err(|e| e.to_string())?;
            if doc.meshes.len() > 128 {
                return Err("more than 128 mesh assets".into());
            }
            return Ok(Self {
                text,
                format,
                meshes: doc.meshes.iter().map(|m| m.canonical_key.clone()).collect(),
                fixed: Vec::new(),
                robot_only: None,
                urdf: Some(Box::new(doc)),
            });
        }
        // fs-io merges compiler attributes across blocks, applies mesh
        // defaults and resolves meshdir, assetdir and strippath together.
        let doc = parse_mjcf_str(&text).map_err(|e| e.to_string())?;
        let meshes: BTreeSet<_> = doc
            .assets
            .meshes
            .into_iter()
            .filter_map(|mesh| mesh.resolved_path)
            .map(|file| path("", &file.to_string_lossy()))
            .collect::<Result<_, _>>()?;
        if meshes.len() > 128 {
            return Err("more than 128 mesh files".into());
        }
        let mut fixed = Vec::new();
        for child in &mut root.children {
            if child.name == "worldbody" {
                separate(child, &mut fixed);
            }
        }
        let robot_only = (!fixed.is_empty()).then(|| {
            let mut out = String::new();
            emit(&root, &mut out);
            out
        });
        Ok(Self {
            text,
            format,
            meshes,
            fixed,
            robot_only,
            urdf: None,
        })
    }

    pub fn xml(&self, world_supplied: bool) -> &str {
        if world_supplied {
            self.robot_only.as_deref().unwrap_or(&self.text)
        } else {
            &self.text
        }
    }

    pub fn load(
        &self,
        world_supplied: bool,
        assets: &BTreeMap<String, Vec<u8>>,
        options: &SceneOptions,
    ) -> Result<RefereeScene, String> {
        self.load_inner(world_supplied, assets, options, None)
    }

    /// Apply a world draw to the same resolved document and retained meshes as a solo load.
    pub fn load_draw(
        &self,
        world_supplied: bool,
        assets: &BTreeMap<String, Vec<u8>>,
        options: &SceneOptions,
        draw: Draw,
    ) -> Result<RefereeScene, String> {
        self.load_inner(world_supplied, assets, options, Some(draw))
    }

    fn load_inner(
        &self,
        world_supplied: bool,
        assets: &BTreeMap<String, Vec<u8>>,
        options: &SceneOptions,
        draw: Option<Draw>,
    ) -> Result<RefereeScene, String> {
        let xml = self.xml(world_supplied);
        for mesh in &self.meshes {
            if !assets.contains_key(mesh) {
                return Err(format!("missing mesh {mesh}"));
            }
        }
        if let Some(doc) = &self.urdf {
            let scene = load_urdf(doc, options, assets)?;
            return match draw {
                Some(draw) => draw.scale_urdf(scene).map_err(|e| e.to_string()),
                None => Ok(scene),
            };
        }
        if self.meshes.is_empty() {
            return match draw {
                Some(draw) => draw.load(xml, true, options),
                None => RefereeScene::from_mjcf(xml, options),
            }
            .map_err(|e| e.to_string());
        }
        // Match from_mjcf's profile override and floating-base keyframe
        // conversion even when the mesh-aware loader takes a source string.
        let mut doc = parse_mjcf_str(xml).map_err(|e| e.to_string())?;
        let file_step = doc.option.timestep_s;
        let mut notes = Vec::new();
        apply_profile(&mut doc.option, &options.profile, &mut notes).map_err(|e| e.to_string())?;
        let friction = draw.map_or(1.0, Draw::friction_scale);
        let overridden = scale_pair_friction(&mut doc, friction);
        let source = write_mjcf_str(&doc).map_err(|e| e.to_string())?;
        let mut scene = LoadedRoboticsScene::from_mjcf_with_virtual_assets(
            &source,
            "",
            &BTreeMap::new(),
            assets,
        )
        .map_err(|e| e.to_string())?;
        convert_keyframes(&mut scene, &doc.keyframes).map_err(|e| e.to_string())?;
        if !overridden {
            scale_friction(&mut scene, friction).map_err(|e| e.to_string())?;
        }
        let scene = RefereeScene::finish(scene, &options.profile, file_step, notes)
            .map_err(|e| e.to_string())?;
        match draw {
            Some(draw) => draw.scale_mass(scene).map_err(|e| e.to_string()),
            None => Ok(scene),
        }
    }
}

fn load_urdf(
    doc: &UrdfDocument,
    options: &SceneOptions,
    assets: &BTreeMap<String, Vec<u8>>,
) -> Result<RefereeScene, String> {
    let mut import = RobotImportOptions::default();
    let mut colliders = RoboticsImportOptions::default();
    let mut notes = Vec::new();
    let collisions: BTreeSet<_> = doc
        .links
        .iter()
        .flat_map(|link| &link.collisions)
        .filter_map(|g| match &g.geometry {
            UrdfGeometry::Mesh { mesh_id, .. } => Some(*mesh_id),
            _ => None,
        })
        .collect();
    for mesh in &doc.meshes {
        let path = &mesh.canonical_key;
        let bytes = assets
            .get(path)
            .ok_or_else(|| format!("missing mesh {path}"))?;
        let extension = path.rsplit('.').next().unwrap_or("").to_ascii_lowercase();
        let format = match extension.as_str() {
            "obj" => "obj",
            "stl" => "stl",
            "ply" => "ply",
            _ => return Err(format!("unsupported mesh {path}: expected OBJ, STL or PLY")),
        };
        let parsed = import_mesh(bytes, format).map_err(|e| format!("mesh {path}: {e}"))?;
        if parsed.raw.positions.is_empty() || parsed.raw.triangles.is_empty() {
            return Err(format!("mesh {path} has no triangles"));
        }
        for defect in &parsed.defects {
            notes.push(ImportNote {
                kind: "mesh-import",
                item: path.clone(),
                detail: format!("{} occurrences of {}", defect.count, defect.class),
            });
        }
        let data = TriangleMeshData {
            vertices: parsed
                .raw
                .positions
                .iter()
                .map(|p| [p.x, p.y, p.z])
                .collect(),
            triangles: parsed.raw.triangles,
        };
        if collisions.contains(&mesh.id) {
            // The inertia calculation applies URDF scale itself. Collision
            // support needs scaled vertices, still in the file's local frame.
            let [sx, sy, sz] = mesh.scale;
            let points: Vec<_> = data
                .vertices
                .iter()
                .map(|&[x, y, z]| [sx * x, sy * y, sz * z])
                .collect();
            let hull =
                ConvexHull::from_points_capped(&points, None, DEFAULT_COPLANAR_ANGLE_TOL_RAD)
                    .map_err(|e| format!("mesh {path}: convex hull failed: {e:?}"))?;
            colliders.hull_geoms.insert(mesh.name.clone(), hull.into());
            notes.push(ImportNote {
                kind: "mesh-collision",
                item: path.clone(),
                detail: "using the convex hull for contact".into(),
            });
        }
        import.meshes.insert(mesh.name.clone(), data);
    }
    let mut scene =
        RefereeScene::from_urdf_doc(doc, options, import, &colliders).map_err(|e| e.to_string())?;
    scene.notes.extend(notes);
    Ok(scene)
}
