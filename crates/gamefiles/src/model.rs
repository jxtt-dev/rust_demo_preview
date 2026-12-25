//! Turns a prefab into one model file for the viewer.
//!
//! Every visible mesh is moved into the frame of the prefab and merged with the
//! others that use the same material, so the viewer draws one part per material
//! and does no geometry work. Unity is left-handed: x is mirrored on the way out.
//!
//! The file, little endian: magic, version, length of the JSON text, zero word,
//! the JSON text padded with spaces to four bytes, then the vertex and index data.
//! Offsets in the text count from the start of that data.

use std::collections::HashMap;
use std::sync::Arc;

use serde::Serialize;

use crate::GameAssets;
use crate::chain::{self, Level};
use crate::error::{GameFilesError, Result};
use crate::graph::{AssetRef, Graph};
use crate::material::{Look, Mode};
use crate::matrix::{self, Matrix};
use crate::mesh::{HEADER_BYTES, Header, Mesh, Primitive, Semantic};
use crate::scene::{Renderer, renderers};
use crate::seen;
use crate::store::{Entry, Guid, Kind};

/// Magic of the model files.
const OUTPUT_MAGIC: [u8; 4] = *b"RDPM";
const OUTPUT_VERSION: u32 = 1;
/// Distance from the original surface that each detail level may have, in metres.
/// One millimetre covers one pixel at a distance of about one metre.
const LEVEL_ERRORS: [f64; 5] = [0.001, 0.005, 0.02, 0.08, 0.32];
/// A level with more than this share of the finer level's triangles is left out.
const WORTHWHILE: f64 = 0.8;
/// Vertices of one model above which the first level is made coarser.
const VERTEX_GOAL: usize = 400_000;
/// Vertices that no model may exceed.
const MAX_VERTICES: usize = 4_000_000;
/// Most visible meshes in one prefab.
const MAX_RENDERERS: usize = 50_000;
/// Loaded mesh data above which a prefab is refused.
const MAX_MESH_BYTES: usize = 1024 * 1024 * 1024;

/// A model file and what it holds.
#[derive(Debug)]
pub struct Model {
    /// The file for the viewer.
    pub bytes: Vec<u8>,
    /// Number of parts: one draw call each.
    pub parts: usize,
    /// Number of vertices.
    pub vertices: usize,
    /// Detail levels, finest first.
    pub levels: Vec<Detail>,
    /// Smallest corner in metres.
    pub min: [f64; 3],
    /// Largest corner in metres.
    pub max: [f64; 3],
    /// Meshes that the prefab names but the game files lack.
    pub missing_meshes: usize,
    /// Names of the textures that the model uses.
    pub textures: Vec<String>,
    /// Problems that left a part out.
    pub notes: Vec<String>,
}

/// One detail level of a model.
#[derive(Debug, Clone, Copy, Serialize)]
pub struct Detail {
    /// Largest distance from the original surface, in metres.
    pub error: f64,
    /// Number of triangles.
    pub triangles: usize,
    /// Triangles by the notes of the game, which name the level in the table of
    /// measured errors.
    #[serde(skip)]
    pub noted: usize,
}

#[derive(Serialize)]
struct Document<'a> {
    min: [f32; 3],
    max: [f32; 3],
    levels: &'a [Detail],
    materials: Vec<&'a Look>,
    parts: Vec<PartRecord>,
}

#[derive(Serialize)]
struct PartRecord {
    material: usize,
    vertices: usize,
    /// Three floats per vertex.
    position: usize,
    /// Four signed 16-bit numbers per vertex, the last one unused.
    normal: usize,
    /// Two floats per vertex.
    uv: usize,
    #[serde(skip_serializing_if = "Option::is_none")]
    uv1: Option<usize>,
    /// Four bytes per vertex.
    #[serde(skip_serializing_if = "Option::is_none")]
    color: Option<usize>,
    /// Four bytes per vertex: where the layers of the material show.
    #[serde(skip_serializing_if = "Option::is_none")]
    paint: Option<usize>,
    index: usize,
    /// True for 32-bit indices, false for 16-bit ones.
    wide: bool,
    /// First index and number of indices of each detail level.
    levels: Vec<[usize; 2]>,
}

/// Geometry that shares one material.
#[derive(Default)]
struct Part {
    positions: Vec<[f32; 3]>,
    normals: Vec<[i16; 4]>,
    uvs: Vec<[f32; 2]>,
    uv1: Vec<[f32; 2]>,
    colors: Vec<[u8; 4]>,
    paints: Vec<[u8; 4]>,
    /// Triangle corners of each detail level.
    levels: Vec<Vec<u32>>,
}

/// Round to single precision for the graphics card.
#[expect(
    clippy::cast_possible_truncation,
    reason = "vertex data has single precision"
)]
fn narrow(value: f64) -> f32 {
    value as f32
}

/// A unit vector component as a signed 16-bit number.
#[expect(
    clippy::cast_possible_truncation,
    reason = "a unit vector component times 32767 fits"
)]
fn unit_to_i16(value: f64) -> i16 {
    (value.clamp(-1.0, 1.0) * 32767.0).round() as i16
}

/// A value from zero to one as a byte.
#[expect(
    clippy::cast_possible_truncation,
    clippy::cast_sign_loss,
    reason = "the value is clamped to the range of a byte"
)]
fn unit_to_u8(value: f32) -> u8 {
    (value.clamp(0.0, 1.0) * 255.0).round() as u8
}

/// One vertex in the frame of its mesh.
struct Vertex {
    position: [f64; 3],
    normal: [f64; 3],
    uv: [f32; 2],
    uv1: [f32; 2],
    color: [u8; 4],
}

/// Where vertices and triangles come from.
#[derive(Clone)]
enum Source {
    Mesh {
        vertices: Arc<Mesh>,
        triangles: Arc<Mesh>,
    },
    Primitive(Arc<Primitive>),
}

impl Source {
    fn submeshes(&self) -> usize {
        match self {
            Self::Mesh { triangles, .. } => triangles.submeshes(),
            Self::Primitive(_) => 1,
        }
    }

    fn vertices(&self) -> usize {
        match self {
            Self::Mesh { vertices, .. } => vertices.header.vertices,
            Self::Primitive(shape) => shape.positions.len(),
        }
    }

    /// Equal for sources that number the same vertices.
    fn vertices_key(&self) -> *const () {
        match self {
            Self::Mesh { vertices, .. } => Arc::as_ptr(vertices).cast(),
            Self::Primitive(shape) => Arc::as_ptr(shape).cast(),
        }
    }

    /// Equal for sources with the same triangles.
    fn triangles_key(&self) -> *const () {
        match self {
            Self::Mesh { triangles, .. } => Arc::as_ptr(triangles).cast(),
            Self::Primitive(shape) => Arc::as_ptr(shape).cast(),
        }
    }

    /// Triangle corners of a submesh. Empty when a reduced mesh dropped it.
    fn corners(&self, submesh: usize) -> Result<Vec<u32>> {
        let mut corners = Vec::new();
        match self {
            Self::Primitive(shape) => corners.clone_from(&shape.corners),
            Self::Mesh { triangles, .. } if submesh < triangles.submeshes() => {
                triangles.corners(submesh, &mut corners)?;
            }
            Self::Mesh { .. } => {}
        }
        Ok(corners)
    }

    fn vertex(&self, index: usize) -> Vertex {
        match self {
            Self::Primitive(shape) => Vertex {
                position: shape.positions[index],
                normal: shape.normals[index],
                uv: shape.uvs[index],
                uv1: [0.0; 2],
                color: [255; 4],
            },
            Self::Mesh { vertices: mesh, .. } => {
                let read = |semantic| mesh.stream(semantic).map(|stream| mesh.read(stream, index));
                let pair = |semantic| read(semantic).map_or([0.0; 2], |[u, v, ..]| [u, v]);
                let [x, y, z, _] = read(Semantic::Position).unwrap_or_default().map(f64::from);
                Vertex {
                    position: [x, y, z],
                    normal: mesh
                        .stream(Semantic::Normal)
                        .map_or([0.0, 1.0, 0.0], |stream| mesh.direction(stream, index)),
                    uv: pair(Semantic::Uv0),
                    uv1: pair(Semantic::Uv1),
                    color: read(Semantic::Color).map_or([255; 4], |color| color.map(unit_to_u8)),
                }
            }
        }
    }
}

/// The mesh of one detail level and the material of each submesh.
#[derive(Clone)]
struct Stage {
    source: Source,
    materials: Vec<Option<Guid>>,
}

/// A submesh and what it is painted with.
struct Slot {
    /// Position in the list of materials.
    index: usize,
    submesh: usize,
    material: Guid,
    look: Arc<Look>,
}

/// Per-vertex transforms of a rigged mesh.
struct Skin<'a> {
    mesh: &'a Mesh,
    /// Bone transform times bind pose.
    bones: Vec<Matrix>,
}

impl<'a> Skin<'a> {
    fn new(mesh: &'a Mesh, bones: &[Matrix]) -> Option<Self> {
        mesh.stream(Semantic::Weights)?;
        mesh.stream(Semantic::Bones)?;
        let poses = mesh.bind_poses();
        (!bones.is_empty() && !poses.is_empty()).then(|| Self {
            mesh,
            bones: bones
                .iter()
                .zip(&poses)
                .map(|(bone, pose)| matrix::multiply(bone, pose))
                .collect(),
        })
    }

    fn transform(&self, vertex: usize) -> Option<Matrix> {
        let weights = self.mesh.read(self.mesh.stream(Semantic::Weights)?, vertex);
        let bones = self
            .mesh
            .bone_numbers(self.mesh.stream(Semantic::Bones)?, vertex);
        let mut total = 0.0;
        let mut out = [0.0; 16];
        for (weight, bone) in weights.into_iter().map(f64::from).zip(bones) {
            if weight <= 0.0 {
                continue;
            }
            let Some(bone) = self.bones.get(bone) else {
                continue;
            };
            total += weight;
            for (out, value) in out.iter_mut().zip(bone) {
                *out += value * weight;
            }
        }
        if total <= 0.0 {
            return None;
        }
        // Rounded weights do not add up to one exactly.
        Some(out.map(|value| value / total))
    }
}

/// Number of a vertex that a part does not hold yet.
const UNUSED: u32 = u32::MAX;

impl Part {
    /// Add the vertices that `corners` of a mesh use, and return the corners as
    /// vertex numbers of this part. `numbers` remembers the vertices of the mesh.
    fn add(
        &mut self,
        source: &Source,
        corners: &[u32],
        numbers: &mut [u32],
        place: impl Fn(usize) -> Matrix,
        look: &Look,
    ) -> Result<Vec<u32>> {
        const DAMAGED: GameFilesError = GameFilesError::Damaged("the triangles of a mesh");
        let wants_uv1 = look
            .layers
            .iter()
            .any(|layer| layer.mask_second || layer.map_second);
        let first = self.positions.len();
        let mut out = Vec::with_capacity(corners.len());
        for corner in corners {
            let vertex = usize::try_from(*corner).unwrap_or(usize::MAX);
            let number = numbers.get_mut(vertex).ok_or(DAMAGED)?;
            if *number == UNUSED {
                *number = u32::try_from(self.positions.len()).map_err(|_| DAMAGED)?;
                let own = source.vertex(vertex);
                let transform = place(vertex);
                let [x, y, z] = matrix::point(&transform, own.position);
                self.positions.push([-x, y, z].map(narrow));
                let columns = matrix::normal_matrix(&transform);
                let [x, y, z]: [f64; 3] = std::array::from_fn(|k| {
                    (0..3).map(|c| columns[c][k] * own.normal[c]).sum::<f64>()
                });
                let length = (x * x + y * y + z * z).sqrt().max(1e-30);
                self.normals
                    .push([-x / length, y / length, z / length, 0.0].map(unit_to_i16));
                self.uvs.push(own.uv);
                if wants_uv1 {
                    self.uv1.push(own.uv1);
                }
                if look.vertex_colors {
                    let (tint, fade) = look.vertex_parts;
                    self.colors.push(std::array::from_fn(|channel| {
                        let used = if channel < 3 { tint } else { fade };
                        if used { own.color[channel] } else { 255 }
                    }));
                }
                if !look.layers.is_empty() {
                    self.paints.push(own.color);
                }
            }
            out.push(*number);
        }
        // Mirroring x turns every triangle around; a mirrored object turns it back.
        let mirrored = corners
            .first()
            .and_then(|corner| usize::try_from(*corner).ok())
            .is_some_and(|vertex| matrix::determinant(&place(vertex)) < 0.0);
        if !mirrored {
            for triangle in out.as_chunks_mut::<3>().0 {
                triangle.swap(1, 2);
            }
        }
        if first < self.positions.len() && self.points_inwards(&out) {
            for normal in &mut self.normals[first..] {
                *normal = normal.map(|value| -value);
            }
        }
        Ok(out)
    }

    /// True when nearly the whole surface of these triangles has normals that point
    /// away from its visible side. A few meshes of the game are like that, and would
    /// be lit from below.
    fn points_inwards(&self, corners: &[u32]) -> bool {
        const NEARLY_ALL: f64 = 0.95;
        let (mut inwards, mut total) = (0.0, 0.0);
        let point = |corner: u32| self.positions[corner as usize].map(f64::from);
        for &[a, b, c] in corners.as_chunks::<3>().0 {
            let [origin, second, third] = [a, b, c].map(point);
            let edge = |to: [f64; 3]| std::array::from_fn(|k| to[k] - origin[k]);
            let face = matrix::cross(edge(second), edge(third));
            let area = face.iter().map(|v| v * v).sum::<f64>().sqrt();
            let along: f64 = [a, b, c]
                .iter()
                .flat_map(|corner| self.normals[*corner as usize].iter().zip(face))
                .map(|(normal, face)| f64::from(*normal) * face)
                .sum();
            total += area;
            if along < 0.0 {
                inwards += area;
            }
        }
        inwards > NEARLY_ALL * total
    }

    /// Append the data to the file and describe it.
    fn write(&self, material: usize, data: &mut Vec<u8>) -> PartRecord {
        fn put<const N: usize>(data: &mut Vec<u8>, items: impl Iterator<Item = [u8; N]>) -> usize {
            while !data.len().is_multiple_of(4) {
                data.push(0);
            }
            let at = data.len();
            data.extend(items.flatten());
            at
        }
        let wide = self.positions.len() > usize::from(u16::MAX);
        let position = put(
            data,
            self.positions.iter().flatten().map(|v| v.to_le_bytes()),
        );
        let normal = put(data, self.normals.iter().flatten().map(|v| v.to_le_bytes()));
        let uv = put(data, self.uvs.iter().flatten().map(|v| v.to_le_bytes()));
        let uv1 = (!self.uv1.is_empty())
            .then(|| put(data, self.uv1.iter().flatten().map(|v| v.to_le_bytes())));
        let color = (!self.colors.is_empty()).then(|| put(data, self.colors.iter().copied()));
        let paint = (!self.paints.is_empty()).then(|| put(data, self.paints.iter().copied()));
        let mut levels: Vec<[usize; 2]> = Vec::new();
        let mut corners: Vec<u32> = Vec::new();
        for (number, level) in self.levels.iter().enumerate() {
            // Equal levels share their indices.
            if number > 0 && *level == self.levels[number - 1] {
                levels.extend(levels.last().copied());
                continue;
            }
            levels.push([corners.len(), level.len()]);
            corners.extend_from_slice(level);
        }
        let index = if wide {
            put(data, corners.iter().map(|v| v.to_le_bytes()))
        } else {
            let short = |v: &u32| u16::try_from(*v).unwrap_or_default().to_le_bytes();
            put(data, corners.iter().map(short))
        };
        PartRecord {
            material,
            vertices: self.positions.len(),
            position,
            normal,
            uv,
            uv1,
            color,
            paint,
            index,
            wide,
            levels,
        }
    }
}

/// A renderer and the meshes it uses at each detail level.
struct Planned<'a> {
    renderer: &'a Renderer,
    /// Levels from the game, or none for a mesh that has a single level.
    chain: Vec<Level>,
    scale: f64,
}

impl Planned<'_> {
    /// The materials of a coarser mesh, with those exchanged that the renderer
    /// itself exchanges: the chain belongs to the mesh in its usual colours.
    fn repainted(&self, materials: &[Option<Guid>]) -> Vec<Option<Guid>> {
        let usual = self.chain.first().map_or(&[][..], |own| &own.materials);
        materials
            .iter()
            .map(|material| {
                let slot = usual.iter().position(|usual| usual == material);
                let own = slot.and_then(|slot| self.renderer.materials.get(slot));
                *own.unwrap_or(material)
            })
            .collect()
    }

    /// The level to use when the surface may move by `error` metres.
    fn level(&self, error: f64) -> Option<&Level> {
        chain::within(&self.chain, error / self.scale)
    }
}

/// Every mesh of one GUID that belongs to the same file id.
type Headers = Arc<Vec<(Header, Entry)>>;

/// Builds one model.
struct Builder<'a> {
    game: &'a GameAssets,
    headers: HashMap<Guid, Headers>,
    meshes: HashMap<(AssetRef, u8), Option<Arc<Mesh>>>,
    mesh_bytes: usize,
    missing: usize,
    notes: Vec<String>,
}

impl<'a> Builder<'a> {
    fn new(game: &'a GameAssets) -> Self {
        Self {
            game,
            headers: HashMap::new(),
            meshes: HashMap::new(),
            mesh_bytes: 0,
            missing: 0,
            notes: Vec::new(),
        }
    }

    fn headers(&mut self, guid: &Guid) -> Result<Headers> {
        if let Some(known) = self.headers.get(guid) {
            return Ok(Arc::clone(known));
        }
        let store = &self.game.store;
        let mut found = Vec::new();
        for entry in store.find(guid)? {
            if entry.kind == Some(Kind::Mesh) {
                let header = Header::parse(&store.read_part(&entry, 0, HEADER_BYTES)?)?;
                found.push((header, entry));
            }
        }
        let found = Arc::new(found);
        self.headers.insert(*guid, Arc::clone(&found));
        Ok(found)
    }

    /// Load a mesh or one of its reductions. `None` when the game lacks it.
    fn mesh(&mut self, id: &AssetRef, reduction: u8) -> Result<Option<Arc<Mesh>>> {
        if let Some(known) = self.meshes.get(&(*id, reduction)) {
            return Ok(known.clone());
        }
        let headers = self.headers(&id.0)?;
        let entry = headers
            .iter()
            .filter(|(header, _)| {
                header.file_id == id.1
                    && header.generated == (reduction > 0)
                    && (reduction == 0 || header.level == reduction)
            })
            .min_by_key(|(header, _)| header.level)
            .map(|(_, entry)| entry);
        let mesh = match entry {
            None => None,
            Some(entry) => {
                let bytes = usize::try_from(entry.size).unwrap_or(usize::MAX);
                self.mesh_bytes = self.mesh_bytes.saturating_add(bytes);
                if self.mesh_bytes > MAX_MESH_BYTES {
                    return Err(GameFilesError::TooLarge("the meshes of a prefab"));
                }
                Some(Arc::new(Mesh::parse(self.game.store.read(entry)?)?))
            }
        };
        self.meshes.insert((*id, reduction), mesh.clone());
        Ok(mesh)
    }

    /// The chain of a renderer. A renderer without a usable one keeps its mesh.
    fn plan<'r>(&self, renderer: &'r Renderer) -> Result<Planned<'r>> {
        let entry = renderer.chain.and_then(|id| self.game.chains.get(&id));
        let chain = match entry {
            // The reduced meshes of a rigged one could need other bones.
            Some(entry) if renderer.bones.is_empty() => chain::parse(&self.game.store.read(entry)?)
                .filter(|levels| {
                    levels
                        .first()
                        .is_some_and(|first| first.mesh == renderer.mesh)
                })
                .unwrap_or_default(),
            _ => Vec::new(),
        };
        Ok(Planned {
            renderer,
            chain,
            scale: matrix::largest_scale(&renderer.transform).max(1e-6),
        })
    }

    /// The meshes of a renderer at each of the given errors, finest first.
    fn sources(&mut self, planned: &Planned<'_>, errors: &[f64]) -> Result<Option<Vec<Stage>>> {
        let own = planned.renderer.mesh;
        let materials = &planned.renderer.materials;
        if Primitive::is_builtin(&own.0)
            && let Some(shape) = Primitive::builtin(own.1)
        {
            let stage = Stage {
                source: Source::Primitive(Arc::new(shape)),
                materials: materials.clone(),
            };
            return Ok(Some(vec![stage; errors.len()]));
        }
        let mut stages: Vec<Stage> = Vec::with_capacity(errors.len());
        for error in errors {
            let level = planned.level(*error);
            let (id, reduction) = level.map_or((own, 0), |level| (level.mesh, level.reduction));
            let found = self.mesh(&id, 0)?.zip(self.mesh(&id, reduction)?);
            let stage = match (found, stages.last()) {
                (Some((vertices, triangles)), _) => Stage {
                    source: Source::Mesh {
                        vertices,
                        triangles,
                    },
                    // The renderer itself knows the materials of its own mesh best.
                    materials: match level {
                        Some(level) if id != own => planned.repainted(&level.materials),
                        _ => materials.clone(),
                    },
                },
                // Without the reduced mesh the finer one stays.
                (None, Some(finer)) => finer.clone(),
                (None, None) => match self.mesh(&own, 0)? {
                    Some(mesh) => Stage {
                        source: Source::Mesh {
                            vertices: Arc::clone(&mesh),
                            triangles: mesh,
                        },
                        materials: materials.clone(),
                    },
                    None => return Ok(None),
                },
            };
            stages.push(stage);
        }
        Ok(Some(stages))
    }

    /// Merge the renderers into parts by material, in order of first use.
    fn parts(&mut self, planned: &[Planned<'_>], errors: &[f64]) -> Result<Vec<(Arc<Look>, Part)>> {
        let mut parts = Parts::default();
        for item in planned {
            if let Err(error) = self.add(item, errors, &mut parts) {
                // One damaged mesh must not take the rest of the model with it.
                // An unknown format would repeat for every mesh, so it ends the model.
                if !matches!(error, GameFilesError::Damaged(_)) {
                    return Err(error);
                }
                self.notes.push(format!("{}: {error}", item.renderer.name));
            }
        }
        parts.list.retain(|(_, part)| !part.positions.is_empty());
        Ok(parts.list)
    }

    fn add(&mut self, planned: &Planned<'_>, errors: &[f64], parts: &mut Parts) -> Result<()> {
        let renderer = planned.renderer;
        let Some(stages) = self.sources(planned, errors)? else {
            self.missing += 1;
            self.notes
                .push(format!("{}: mesh is missing", renderer.name));
            return Ok(());
        };
        let skin = match &stages[0].source {
            Source::Mesh { vertices, .. } => Skin::new(vertices, &renderer.bones),
            Source::Primitive(_) => None,
        };
        let place = |vertex: usize| {
            skin.as_ref()
                .and_then(|skin| skin.transform(vertex))
                .unwrap_or(renderer.transform)
        };
        // Vertices that each part already holds, by the mesh they come from.
        let mut numbers: HashMap<(usize, *const ()), Vec<u32>> = HashMap::new();
        let mut before: Option<&Stage> = None;
        // Slot, part, and triangles of the level before.
        let mut painted: Vec<(usize, usize, Vec<u32>)> = Vec::new();
        for (level, stage) in stages.iter().enumerate() {
            let source = &stage.source;
            if before.is_none_or(|before| before.source.triangles_key() != source.triangles_key()) {
                let same_mesh = before
                    .is_some_and(|before| before.source.vertices_key() == source.vertices_key());
                let mut now = Vec::new();
                for Slot {
                    index: slot,
                    submesh,
                    material,
                    look,
                } in self.slots(stage)?
                {
                    let part = parts.of(&material, &look);
                    let corners = source.corners(submesh)?;
                    if corners.is_empty() {
                        // A reduced mesh drops a submesh that became too small. The
                        // finer triangles stay then, so no part disappears.
                        let finer = painted.iter().find(|entry| same_mesh && entry.0 == slot);
                        now.extend(finer.cloned());
                        continue;
                    }
                    let numbers = numbers
                        .entry((part, source.vertices_key()))
                        .or_insert_with(|| vec![UNUSED; source.vertices()]);
                    let part_data = &mut parts.list[part].1;
                    let corners = part_data.add(source, &corners, numbers, place, &look)?;
                    now.push((slot, part, corners));
                }
                painted = now;
            }
            before = Some(stage);
            for (_, part, corners) in &painted {
                let levels = &mut parts.list[*part].1.levels;
                if levels.len() < stages.len() {
                    levels.resize_with(stages.len(), Vec::new);
                }
                levels[level].extend_from_slice(corners);
            }
        }
        Ok(())
    }

    /// What the materials of a mesh paint.
    fn slots(&self, stage: &Stage) -> Result<Vec<Slot>> {
        let mut slots = Vec::new();
        let Some(last) = stage.source.submeshes().checked_sub(1) else {
            return Ok(slots);
        };
        let mut painted = false;
        for (slot, material) in stage.materials.iter().enumerate() {
            // An empty slot draws nothing.
            let Some(material) = material else { continue };
            let Some(look) = self.game.look(material)? else {
                continue;
            };
            // A slot past the last submesh paints that submesh once more. That is
            // visible for a see-through layer, or when the material below only
            // adds relief and was left out.
            if slot > last && painted && look.mode != Mode::Blend {
                continue;
            }
            painted |= slot >= last;
            slots.push(Slot {
                index: slot,
                submesh: slot.min(last),
                material: *material,
                look,
            });
        }
        Ok(slots)
    }
}

/// Parts by material, in order of first use.
#[derive(Default)]
struct Parts {
    list: Vec<(Arc<Look>, Part)>,
    by_material: HashMap<Guid, usize>,
}

impl Parts {
    fn of(&mut self, material: &Guid, look: &Arc<Look>) -> usize {
        *self.by_material.entry(*material).or_insert_with(|| {
            self.list.push((Arc::clone(look), Part::default()));
            self.list.len() - 1
        })
    }
}

/// A detail level of a whole model.
struct ModelLevel {
    /// Error that the mesh of each renderer may have by the game's own measure.
    allowed: f64,
    /// Error by what one sees, in metres.
    seen: f64,
    triangles: usize,
}

/// The levels worth having: each saves triangles over the one before and looks
/// like the original from some distance on.
fn levels(planned: &[Planned<'_>], coarseness: f64, path: &str) -> Vec<ModelLevel> {
    let at = |error: f64| {
        planned
            .iter()
            .filter_map(move |item| item.level(error).zip(Some(item)))
    };
    let mut kept: Vec<(f64, usize)> = Vec::new();
    for error in LEVEL_ERRORS {
        let error = error * coarseness;
        let triangles: usize = at(error).map(|(level, _)| level.triangles).sum();
        #[expect(clippy::cast_precision_loss, reason = "a rough comparison")]
        let saves = |(_, finer): &(f64, usize)| (triangles as f64) < *finer as f64 * WORTHWHILE;
        if kept.last().is_none_or(saves) {
            kept.push((error, triangles));
        }
    }
    let measured = seen::errors(path, kept.iter().map(|(_, triangles)| *triangles));
    let mut finer: f64 = 0.0;
    kept.iter()
        .enumerate()
        .filter_map(|(number, (allowed, triangles))| {
            // What the chosen meshes really deviate, which is less than allowed.
            let own = at(*allowed).map(|(level, item)| level.error * item.scale);
            let own = own.fold(0.0, f64::max);
            let seen = match &measured {
                _ if number == 0 => own,
                Some(measured) => (*measured.get(number - 1)?)?,
                None => own * seen::UNMEASURED,
            };
            finer = finer.max(seen);
            Some(ModelLevel {
                allowed: *allowed,
                seen: finer,
                triangles: *triangles,
            })
        })
        .collect()
}

/// True when at least one mesh of a prefab exists and has a visible material.
pub(crate) fn draws(game: &GameAssets, prefab: &Entry) -> Result<bool> {
    let data = game.store.read(prefab)?;
    let mut builder = Builder::new(game);
    for renderer in renderers(&Graph::parse(&data)?) {
        let mut visible = false;
        for material in renderer.materials.iter().flatten() {
            visible |= game.look(material)?.is_some();
        }
        let (guid, file) = &renderer.mesh;
        if visible
            && (Primitive::is_builtin(guid)
                || (builder.headers(guid)?.iter()).any(|(header, _)| header.file_id == *file))
        {
            return Ok(true);
        }
    }
    Ok(false)
}

/// Build the model of one prefab without the levels finer than number `finest`.
///
/// `path` finds the measured errors of the levels.
pub(crate) fn build(game: &GameAssets, path: &str, prefab: &Entry, finest: usize) -> Result<Model> {
    let data = game.store.read(prefab)?;
    let renderers = renderers(&Graph::parse(&data)?);
    if renderers.is_empty() {
        return Err(GameFilesError::Empty);
    }
    if renderers.len() > MAX_RENDERERS {
        return Err(GameFilesError::TooLarge("a prefab"));
    }
    let mut coarseness = 1.0;
    loop {
        let mut builder = Builder::new(game);
        let planned = renderers
            .iter()
            .map(|renderer| builder.plan(renderer))
            .collect::<Result<Vec<_>>>()?;
        let levels = levels(&planned, coarseness, path);
        let levels = &levels[finest.min(levels.len() - 1)..];
        let allowed: Vec<f64> = levels.iter().map(|level| level.allowed).collect();
        let parts = builder.parts(&planned, &allowed)?;
        let vertices: usize = parts.iter().map(|(_, part)| part.positions.len()).sum();
        if parts.is_empty() {
            return Err(GameFilesError::Empty);
        }
        // Huge models start over with a coarser first level.
        if vertices > VERTEX_GOAL && coarseness < 64.0 {
            coarseness *= 4.0;
            continue;
        }
        if vertices > MAX_VERTICES {
            return Err(GameFilesError::TooLarge("a model"));
        }
        return Ok(finish(&parts, vertices, levels, builder));
    }
}

fn bounds(parts: &[(Arc<Look>, Part)]) -> ([f64; 3], [f64; 3]) {
    let (mut min, mut max) = ([f64::INFINITY; 3], [f64::NEG_INFINITY; 3]);
    for (_, part) in parts {
        // Reduced meshes can stick out a little; the finest one sets the size.
        for corner in part.levels.iter().take(1).flatten() {
            let position = usize::try_from(*corner).map_or([0.0; 3], |at| part.positions[at]);
            for k in 0..3 {
                min[k] = min[k].min(f64::from(position[k]));
                max[k] = max[k].max(f64::from(position[k]));
            }
        }
    }
    (min, max)
}

fn finish(
    parts: &[(Arc<Look>, Part)],
    vertices: usize,
    levels: &[ModelLevel],
    builder: Builder<'_>,
) -> Model {
    let mut data = Vec::new();
    let records: Vec<PartRecord> = parts
        .iter()
        .enumerate()
        .map(|(index, (_, part))| part.write(index, &mut data))
        .collect();
    let levels: Vec<Detail> = levels
        .iter()
        .enumerate()
        .map(|(number, level)| Detail {
            error: level.seen,
            triangles: records.iter().map(|part| part.levels[number][1] / 3).sum(),
            noted: level.triangles,
        })
        .collect();
    let (min, max) = bounds(parts);
    let document = Document {
        min: min.map(narrow),
        max: max.map(narrow),
        levels: &levels,
        materials: parts.iter().map(|(look, _)| look.as_ref()).collect(),
        parts: records,
    };
    let mut text = serde_json::to_vec(&document).expect("plain data always serializes");
    while !text.len().is_multiple_of(4) {
        text.push(b' ');
    }
    let mut bytes = Vec::with_capacity(16 + text.len() + data.len());
    bytes.extend(OUTPUT_MAGIC);
    bytes.extend(OUTPUT_VERSION.to_le_bytes());
    bytes.extend(u32::try_from(text.len()).unwrap_or(u32::MAX).to_le_bytes());
    bytes.extend([0; 4]);
    bytes.extend(text);
    bytes.extend(data);
    let mut textures: Vec<String> = parts
        .iter()
        .flat_map(|(look, _)| look.textures().map(|texture| texture.id.clone()))
        .collect();
    textures.sort_unstable();
    textures.dedup();
    Model {
        bytes,
        parts: parts.len(),
        vertices,
        levels,
        min,
        max,
        missing_meshes: builder.missing,
        textures,
        notes: builder.notes,
    }
}
