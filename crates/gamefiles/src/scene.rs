//! Which meshes of a prefab the game draws at close range, and where.

use std::collections::HashMap;

use crate::graph::{AssetRef, Graph, Value};
use crate::matrix::{IDENTITY, Matrix, compose, multiply};
use crate::store::Guid;

/// Deepest object hierarchy that is followed.
const MAX_DEPTH: usize = 256;
/// Unity's `ShadowCastingMode.ShadowsOnly`.
const SHADOWS_ONLY: f64 = 3.0;

/// Renderers that game code switches on only while something happens: the discs
/// that stand in for a spinning rotor, and the plane that marks where snow falls.
/// The prefab has them on, but the object at rest does not show them.
fn shown_only_in_motion(name: &str) -> bool {
    let name = name.to_ascii_lowercase();
    name.contains("rotor_blur") || name.contains("propellors_spin") || name == "snow_area"
}

/// Position and rotation of the moving parts of an armoured ladder hatch that is
/// closed. The prefab of the square hatch has them so, but the triangular one, with
/// the same skeleton, is stored wide open and closed by game code.
fn closed_hatch(bone: &str) -> Option<([f64; 3], [f64; 4])> {
    match bone {
        "upperHatch" => Some(([0.799, 0.182, 0.004], [0.5, -0.5, 0.5, 0.5])),
        "lowerHatch" => Some(([0.801, -0.293, 0.001], [-0.5, -0.5, -0.5, 0.5])),
        "ladderMid" => Some(([0.0, -0.4, 0.216], [0.0, 0.0, 0.0, 1.0])),
        "ladderEnd" => Some(([0.001, -0.828, 0.088], [1.0, 0.0, 0.0, 0.0])),
        _ => None,
    }
}

/// One visible mesh.
pub(crate) struct Renderer {
    pub(crate) name: String,
    pub(crate) mesh: AssetRef,
    /// Material of each submesh. `None` for an empty slot.
    pub(crate) materials: Vec<Option<Guid>>,
    /// Number of the chain with the renderer's detail levels.
    pub(crate) chain: Option<i64>,
    /// Transform into the frame of the prefab, in Unity's coordinates.
    pub(crate) transform: Matrix,
    /// Bone transforms of a rigged mesh, in the same frame.
    pub(crate) bones: Vec<Matrix>,
}

/// Detail levels by renderer, and meshes that a detail switcher holds instead of
/// the renderer's own mesh filter.
#[derive(Default)]
struct Levels {
    of: HashMap<usize, usize>,
    meshes: HashMap<usize, AssetRef>,
}

impl Levels {
    fn read(graph: &Graph<'_>) -> Self {
        let mut levels = Self::default();
        for object in 0..graph.len() {
            match graph.class(object) {
                "LODGroup" => {
                    for (level, state) in graph.list(graph.field(object, "m_LODs")).enumerate() {
                        for item in graph.list(graph.member(state, "renderers")) {
                            let renderer = match item {
                                Value::Map(..) => graph.member(item, "renderer"),
                                other => other,
                            };
                            levels.note(renderer, level);
                        }
                    }
                }
                "MonoBehaviour" => {
                    for (level, state) in graph.list(graph.field(object, "States")).enumerate() {
                        levels.note(graph.member(state, "renderer"), level);
                        if level == 0
                            && let Value::Asset(mesh) = graph.member(state, "mesh")
                            && let Some(renderer) = graph
                                .owner(object)
                                .and_then(|owner| graph.component(owner, "MeshRenderer"))
                        {
                            levels.meshes.insert(renderer, mesh);
                        }
                    }
                }
                _ => {}
            }
        }
        levels
    }

    fn note(&mut self, renderer: Value, level: usize) {
        if let Value::Object(renderer) = renderer {
            self.of.entry(renderer).or_insert(level);
        }
    }

    fn is_first(&self, renderer: usize) -> bool {
        self.of.get(&renderer).is_none_or(|level| *level == 0)
    }
}

fn name<'g>(graph: &'g Graph<'_>, object: usize) -> &'g str {
    match graph.field(object, "m_Name") {
        Value::Text(index) => graph.text(index),
        _ => "",
    }
}

/// Placement of game objects, computed on demand.
struct Placement<'g, 'a> {
    graph: &'g Graph<'a>,
    /// Transform and "active in the hierarchy" by game object.
    known: HashMap<usize, (Matrix, bool)>,
}

impl Placement<'_, '_> {
    fn of(&mut self, object: usize) -> (Matrix, bool) {
        let mut chain = vec![object];
        let mut placed = (IDENTITY, true);
        while let Some(&last) = chain.last() {
            if let Some(&known) = self.known.get(&last) {
                placed = known;
                chain.pop();
                break;
            }
            match self.graph.parent(last) {
                Some(parent) if chain.len() < MAX_DEPTH => chain.push(parent),
                _ => break,
            }
        }
        for object in chain.into_iter().rev() {
            placed = self.below(&placed, object);
            self.known.insert(object, placed);
        }
        placed
    }

    fn below(&self, parent: &(Matrix, bool), object: usize) -> (Matrix, bool) {
        let graph = self.graph;
        let transform = graph
            .component(object, "Transform")
            .or_else(|| graph.component(object, "RectTransform"));
        let read = |key, default: [f64; 3]| {
            transform.map_or(default, |t| graph.vector(graph.field(t, key), default))
        };
        let scale = read("m_LocalScale", [1.0; 3]);
        if graph.parent(object).is_none() {
            // The game replaces the position and rotation of a prefab's root
            // with those of the entity, and shows the root always.
            return (compose([0.0; 3], [0.0, 0.0, 0.0, 1.0], scale), true);
        }
        let unturned = [0.0, 0.0, 0.0, 1.0];
        let rotation = transform.map_or(unturned, |t| {
            graph.vector(graph.field(t, "m_LocalRotation"), unturned)
        });
        let (position, rotation) = closed_hatch(name(graph, object))
            .unwrap_or_else(|| (read("m_LocalPosition", [0.0; 3]), rotation));
        let local = compose(position, rotation, scale);
        (
            multiply(&parent.0, &local),
            parent.1 && graph.switch(object, "m_IsActive"),
        )
    }
}

/// Every mesh that is visible at the closest distance: active, enabled, on the
/// first detail level, and not there for its shadow only.
pub(crate) fn renderers(graph: &Graph<'_>) -> Vec<Renderer> {
    let levels = Levels::read(graph);
    let mut placement = Placement {
        graph,
        known: HashMap::new(),
    };
    let mut found = Vec::new();
    for object in 0..graph.len() {
        let rigged = match graph.class(object) {
            "MeshRenderer" => false,
            "SkinnedMeshRenderer" => true,
            _ => continue,
        };
        // Some first-person models hold renderers that lost their game object.
        let Some(owner) = graph.owner(object) else {
            continue;
        };
        if !graph.switch(object, "m_Enabled")
            || graph.number(graph.field(object, "m_CastShadows"), 1.0) == SHADOWS_ONLY
            || !levels.is_first(object)
        {
            continue;
        }
        let name = name(graph, owner);
        if shown_only_in_motion(name) {
            continue;
        }
        let (transform, active) = placement.of(owner);
        if !active {
            continue;
        }
        let own = if rigged {
            graph.field(object, "m_Mesh")
        } else {
            graph
                .component(owner, "MeshFilter")
                .map_or(Value::Null, |filter| graph.field(filter, "m_Mesh"))
        };
        let held = levels.meshes.get(&object);
        let ((Value::Asset(mesh), _) | (_, Some(&mesh))) = (own, held) else {
            continue;
        };
        let materials = graph
            .list(graph.field(object, "m_Materials"))
            .map(|item| match item {
                Value::Asset((guid, _)) => Some(guid),
                _ => None,
            })
            .collect();
        let mut bones = Vec::new();
        if rigged {
            for bone in graph.list(graph.field(object, "m_Bones")) {
                let bone = match bone {
                    Value::Object(bone) => graph.owner(bone),
                    _ => None,
                };
                bones.push(bone.map_or(transform, |bone| placement.of(bone).0));
            }
        }
        found.push(Renderer {
            name: name.to_owned(),
            mesh,
            materials,
            chain: match graph.field(object, "m_LodChain") {
                Value::Long(number) => Some(number),
                _ => None,
            },
            transform,
            bones,
        });
    }
    found
}
