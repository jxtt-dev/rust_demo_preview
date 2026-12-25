//! Render meshes (`FRMS` version 5): quantised vertex streams and meshlets.

use crate::bytes::{
    Section, f32_at, floats, i16_at, i64_at, index_at, long_index_at, u8_at, u16_at, u32_at,
};
use crate::error::{GameFilesError, Result};
use crate::matrix::Matrix;
use crate::store::Guid;

const VERSION: u16 = 5;
/// Bytes that [`Header::parse`] reads.
pub(crate) const HEADER_BYTES: u64 = 0x108;
const STREAM_BYTES: usize = 48;
const SUBMESH_BYTES: usize = 56;
const MESHLET_BYTES: usize = 64;
const BONE_BYTES: usize = 64;
/// Most vertices of one mesh.
const MAX_VERTICES: usize = 8_000_000;
/// Level number of a mesh that has no generated levels.
const NO_LEVEL: u8 = 0xff;

/// What a vertex stream holds.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Semantic {
    Position,
    Normal,
    Color,
    Uv0,
    Uv1,
    Weights,
    Bones,
}

impl Semantic {
    fn from_id(id: u8) -> Option<Self> {
        Some(match id {
            0 => Self::Position,
            1 => Self::Normal,
            3 => Self::Color,
            4 => Self::Uv0,
            5 => Self::Uv1,
            12 => Self::Weights,
            13 => Self::Bones,
            _ => return None,
        })
    }
}

/// The fields that choose between the entries of one mesh.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Header {
    /// Unity file id of the mesh.
    pub(crate) file_id: i64,
    pub(crate) vertices: usize,
    /// True for a generated level, which has triangles but no vertices of its own.
    pub(crate) generated: bool,
    /// Detail level: 0 is the original.
    pub(crate) level: u8,
}

impl Header {
    pub(crate) fn parse(data: &[u8]) -> Result<Self> {
        if data.get(..4) != Some(b"FRMS".as_slice()) {
            return Err(GameFilesError::Damaged("a mesh has another type"));
        }
        let version = u16_at(data, 4).unwrap_or_default();
        if version != VERSION {
            return Err(GameFilesError::Unsupported {
                what: "mesh",
                version,
            });
        }
        let fields = || {
            Some(Self {
                file_id: i64_at(data, 0x28)?,
                vertices: index_at(data, 0x30)?,
                generated: u32_at(data, 0x3c)? == 0,
                level: match u8_at(data, 0x44)? {
                    NO_LEVEL => 0,
                    level => level,
                },
            })
        };
        let header = fields().ok_or(GameFilesError::Damaged("a mesh header"))?;
        if header.vertices > MAX_VERTICES {
            return Err(GameFilesError::TooLarge("a mesh"));
        }
        Ok(header)
    }
}

/// One vertex attribute.
pub(crate) struct Stream {
    semantic: Option<Semantic>,
    format: u8,
    components: usize,
    stride: usize,
    offset: usize,
    bias: [f32; 4],
    scale: [f32; 4],
}

/// A mesh file.
pub(crate) struct Mesh {
    data: Vec<u8>,
    pub(crate) header: Header,
    streams: Vec<Stream>,
    submeshes: Section,
    meshlets: Section,
    vertex_list: Section,
    wide_list: bool,
    triangles: Section,
    bones: Section,
}

impl Mesh {
    pub(crate) fn parse(data: Vec<u8>) -> Result<Self> {
        let header = Header::parse(&data)?;
        Self::tables(data, header).ok_or(GameFilesError::Damaged("a mesh table"))
    }

    fn tables(data: Vec<u8>, header: Header) -> Option<Self> {
        let section = |index: usize, size| Section::read(&data, 0x78 + 16 * index, size);
        let table = section(0, STREAM_BYTES)?;
        let mut streams = Vec::with_capacity(table.count.min(32));
        for index in 0..table.count {
            let at = table.record(index, STREAM_BYTES)?;
            let semantic = u8_at(&data, at)?;
            let stream = Stream {
                semantic: Semantic::from_id(semantic),
                format: u8_at(&data, at + 1)?,
                components: usize::from(u8_at(&data, at + 2)?).min(4),
                stride: index_at(&data, at + 4)?,
                offset: long_index_at(&data, at + 8)?,
                bias: floats(&data, at + 16)?,
                scale: floats(&data, at + 32)?,
            };
            let end = header
                .vertices
                .checked_mul(stream.stride)?
                .checked_add(stream.offset)?;
            if !header.generated && end > data.len() {
                return None;
            }
            streams.push(stream);
        }
        let vertex_list = section(3, 2)?;
        let triangles = section(4, 1)?;
        // Large meshes store the vertex list with 32 bits. The table does not say
        // so, but then the next table starts at least four bytes per entry later.
        let wide_list = vertex_list.count > 8
            && triangles
                .start
                .checked_sub(vertex_list.start)
                .is_some_and(|room| room >= 4 * vertex_list.count);
        Some(Self {
            header,
            streams,
            submeshes: section(1, SUBMESH_BYTES)?,
            meshlets: section(2, MESHLET_BYTES)?,
            vertex_list,
            wide_list,
            triangles,
            bones: section(8, BONE_BYTES)?,
            data,
        })
    }

    pub(crate) fn stream(&self, semantic: Semantic) -> Option<&Stream> {
        self.streams
            .iter()
            .find(|stream| stream.semantic == Some(semantic))
    }

    pub(crate) fn submeshes(&self) -> usize {
        self.submeshes.count
    }

    /// Append the triangle corners of one submesh as vertex numbers of the mesh
    /// that stores the vertices.
    pub(crate) fn corners(&self, submesh: usize, out: &mut Vec<u32>) -> Result<()> {
        self.read_corners(submesh, out)
            .ok_or(GameFilesError::Damaged("the triangles of a mesh"))
    }

    fn read_corners(&self, submesh: usize, out: &mut Vec<u32>) -> Option<()> {
        let data = &self.data;
        let at = self.submeshes.record(submesh, SUBMESH_BYTES)?;
        let first = index_at(data, at + 8)?;
        let count = index_at(data, at + 12)?;
        for meshlet in first..first.checked_add(count)? {
            let at = self.meshlets.record(meshlet, MESHLET_BYTES)?;
            let vertices = index_at(data, at + 0x30)?;
            let corners = index_at(data, at + 0x34)?;
            let count = usize::from(u8_at(data, at + 0x3d)?) * 3;
            for corner in corners..corners.checked_add(count)? {
                let local = u8_at(data, self.triangles.record(corner, 1)?)?;
                let entry = vertices.checked_add(usize::from(local))?;
                out.push(if self.wide_list {
                    u32_at(data, self.vertex_list.record(entry, 4)?)?
                } else {
                    u32::from(u16_at(data, self.vertex_list.record(entry, 2)?)?)
                });
            }
        }
        Some(())
    }

    /// One vertex of a stream. Missing components are zero.
    pub(crate) fn read(&self, stream: &Stream, vertex: usize) -> [f32; 4] {
        let mut out = [0.0; 4];
        let at = stream.offset + stream.stride * vertex;
        let data = &self.data;
        for (k, slot) in out.iter_mut().enumerate().take(stream.components) {
            let value = match stream.format {
                0 => f32_at(data, at + 4 * k),
                2 => u8_at(data, at + k).map(|value| f32::from(value) / 255.0),
                4 => u16_at(data, at + 2 * k).map(|value| f32::from(value) / 65535.0),
                8 if stream.semantic == Some(Semantic::Bones) => {
                    u16_at(data, at + 2 * k).map(f32::from)
                }
                8 => u16_at(data, at + 2 * k)
                    .map(|value| f32::from(value) * stream.scale[k] + stream.bias[k]),
                9 => i16_at(data, at + 2 * k).map(|value| (f32::from(value) / 32767.0).max(-1.0)),
                _ => None,
            };
            *slot = value.unwrap_or_default();
        }
        out
    }

    /// A unit vector stored as an octahedron point.
    pub(crate) fn direction(&self, stream: &Stream, vertex: usize) -> [f64; 3] {
        let [x, y, ..] = self.read(stream, vertex).map(f64::from);
        let z = 1.0 - x.abs() - y.abs();
        let (x, y) = if z < 0.0 {
            ((1.0 - y.abs()).copysign(x), (1.0 - x.abs()).copysign(y))
        } else {
            (x, y)
        };
        let length = (x * x + y * y + z * z).sqrt().max(1e-9);
        [x / length, y / length, z / length]
    }

    /// Bone numbers of one vertex.
    pub(crate) fn bone_numbers(&self, stream: &Stream, vertex: usize) -> [usize; 4] {
        std::array::from_fn(|k| {
            u16_at(&self.data, stream.offset + stream.stride * vertex + 2 * k)
                .map_or(usize::MAX, usize::from)
        })
    }

    /// The transforms from the mesh into each bone.
    pub(crate) fn bind_poses(&self) -> Vec<Matrix> {
        (0..self.bones.count)
            .map_while(|bone| {
                let rows: [f32; 12] = floats(&self.data, self.bones.record(bone, BONE_BYTES)?)?;
                let r = rows.map(f64::from);
                Some([
                    r[0], r[4], r[8], 0.0, r[1], r[5], r[9], 0.0, r[2], r[6], r[10], 0.0, r[3],
                    r[7], r[11], 1.0,
                ])
            })
            .collect()
    }
}

/// A primitive that Unity builds in and the game files do not store.
pub(crate) struct Primitive {
    pub(crate) positions: Vec<[f64; 3]>,
    pub(crate) normals: Vec<[f64; 3]>,
    pub(crate) uvs: Vec<[f32; 2]>,
    pub(crate) corners: Vec<u32>,
}

impl Primitive {
    /// Add a grid of `columns` by `rows` cells. `surface` gives the position and
    /// the normal at (u, v).
    fn grid(
        &mut self,
        columns: u16,
        rows: u16,
        surface: impl Fn(f64, f64) -> ([f64; 3], [f64; 3]),
    ) {
        let base = u32::try_from(self.positions.len()).unwrap_or_default();
        for row in 0..=rows {
            for column in 0..=columns {
                let u = f32::from(column) / f32::from(columns);
                let v = f32::from(row) / f32::from(rows);
                let (position, normal) = surface(f64::from(u), f64::from(v));
                self.positions.push(position);
                self.normals.push(normal);
                self.uvs.push([u, v]);
            }
        }
        let width = u32::from(columns) + 1;
        for row in 0..u32::from(rows) {
            for column in 0..u32::from(columns) {
                let at = base + row * width + column;
                for corner in [at, at + width, at + width + 1, at, at + width + 1, at + 1] {
                    self.corners.push(corner);
                }
            }
        }
    }

    /// Unity gives its built-in assets a GUID of zeros and one last digit.
    pub(crate) fn is_builtin(guid: &Guid) -> bool {
        guid[..7] == [0; 7]
    }

    /// The built-in mesh with this Unity file id.
    pub(crate) fn builtin(file_id: i64) -> Option<Self> {
        use std::f64::consts::{PI, TAU};
        /// Segments around round shapes.
        const ROUND: u16 = 24;
        let mut out = Self {
            positions: Vec::new(),
            normals: Vec::new(),
            uvs: Vec::new(),
            corners: Vec::new(),
        };
        match file_id {
            // Quad.
            10210 => out.grid(1, 1, |u, v| ([u - 0.5, v - 0.5, 0.0], [0.0, 0.0, -1.0])),
            // Plane.
            10209 => out.grid(1, 1, |u, v| {
                ([u * 10.0 - 5.0, 0.0, v * 10.0 - 5.0], [0.0, 1.0, 0.0])
            }),
            // Cube.
            10202 => {
                for (axis, side) in (0..3).flat_map(|axis| [(axis, 0.5), (axis, -0.5)]) {
                    out.grid(1, 1, |u, v| {
                        let (mut position, mut normal) = ([0.0; 3], [0.0; 3]);
                        position[axis] = side;
                        normal[axis] = side * 2.0;
                        position[(axis + 1) % 3] = (u - 0.5) * side * -2.0;
                        position[(axis + 2) % 3] = v - 0.5;
                        (position, normal)
                    });
                }
            }
            // Sphere.
            10207 => out.grid(ROUND, 12, |u, v| {
                let (around, up) = (u * TAU, v * PI);
                let normal = [up.sin() * around.cos(), -up.cos(), up.sin() * around.sin()];
                (normal.map(|value| value * 0.5), normal)
            }),
            // Cylinder.
            10206 => {
                out.grid(ROUND, 1, |u, v| {
                    let normal = [(u * TAU).cos(), 0.0, (u * TAU).sin()];
                    ([normal[0] * 0.5, v * 2.0 - 1.0, normal[2] * 0.5], normal)
                });
                for side in [1.0, -1.0] {
                    out.grid(ROUND, 1, |u, v| {
                        let radius = if side > 0.0 { 1.0 - v } else { v } * 0.5;
                        (
                            [(u * TAU).cos() * radius, side, (u * TAU).sin() * radius],
                            [0.0, side, 0.0],
                        )
                    });
                }
            }
            _ => return None,
        }
        Some(out)
    }
}
