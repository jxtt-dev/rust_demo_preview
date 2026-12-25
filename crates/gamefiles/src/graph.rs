//! Prefab files (`FCAB` version 3): a Unity object graph that keeps the names of
//! its serialized fields.

use std::collections::HashMap;

use crate::bytes::{Section, Strings, array, f32_at, i64_at, index_at, u16_at, u32_at};
use crate::error::{GameFilesError, Result};
use crate::store::Guid;

const VERSION: u16 = 3;
const OBJECT_BYTES: usize = 64;
const NODE_BYTES: usize = 12;
const LINK_BYTES: usize = 16;
/// Whole numbers above this one lose digits in single precision.
const LARGEST_EXACT: f32 = 16_777_216.0;
/// Most objects accepted. The largest prefab has about 60,000.
const MAX_OBJECTS: usize = 2_000_000;

/// An asset outside the file: its GUID and the Unity file id inside it.
pub(crate) type AssetRef = (Guid, i64);

/// One value of the graph.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) enum Value {
    /// A structure: first child node and number of children.
    Map(usize, usize),
    /// A list: first child node and number of children.
    List(usize, usize),
    Number(f64),
    /// A whole number that is too large for [`Value::Number`].
    Long(i64),
    /// Index of a text.
    Text(usize),
    /// An asset outside this file.
    Asset(AssetRef),
    /// Index of an object in this file.
    Object(usize),
    /// No value, or a value that is not valid.
    Null,
}

/// A range of the link table.
#[derive(Debug, Clone, Copy)]
struct Links {
    first: usize,
    count: usize,
}

/// One Unity object.
struct Object {
    class: usize,
    /// The game object of a component.
    owner: Option<usize>,
    /// The parent of a game object.
    parent: Option<usize>,
    components: Links,
    first_node: usize,
    nodes: usize,
}

/// A parsed prefab file.
pub(crate) struct Graph<'a> {
    data: &'a [u8],
    objects: Vec<Object>,
    links: Section,
    nodes: Section,
    keys: Section,
    strings: Strings,
    assets: Section,
    guids: Section,
    ids: HashMap<&'a str, u32>,
}

impl<'a> Graph<'a> {
    /// Parse the file and check every table against its length.
    pub(crate) fn parse(data: &'a [u8]) -> Result<Self> {
        if data.get(..4) != Some(b"FCAB".as_slice()) {
            return Err(GameFilesError::Damaged("a prefab has another type"));
        }
        let version = u16_at(data, 4).unwrap_or_default();
        if version != VERSION {
            return Err(GameFilesError::Unsupported {
                what: "prefab",
                version,
            });
        }
        Self::tables(data).ok_or(GameFilesError::Damaged("a prefab table"))
    }

    fn tables(data: &'a [u8]) -> Option<Self> {
        let section = |index: usize, size| Section::read(data, 0x18 + 16 * index, size);
        let objects = section(0, OBJECT_BYTES)?;
        if objects.count > MAX_OBJECTS {
            return None;
        }
        let object_index = |at| {
            let index = index_at(data, at)?;
            Some((index < objects.count).then_some(index))
        };
        let parsed = (0..objects.count)
            .map(|index| {
                let at = objects.record(index, OBJECT_BYTES)?;
                Some(Object {
                    class: index_at(data, at + 20)?,
                    owner: object_index(at + 28)?,
                    parent: object_index(at + 32)?,
                    components: Links {
                        first: index_at(data, at + 36)?,
                        count: index_at(data, at + 40)?,
                    },
                    first_node: index_at(data, at + 52)?,
                    nodes: index_at(data, at + 56)?,
                })
            })
            .collect::<Option<Vec<_>>>()?;
        let strings = Strings::read(data, 0x18 + 16 * 4)?;
        let mut ids = HashMap::with_capacity(strings.len());
        for index in 0..strings.len() {
            ids.entry(strings.get(data, index))
                .or_insert(u32::try_from(index).ok()?);
        }
        Some(Self {
            data,
            objects: parsed,
            links: section(1, 4)?,
            nodes: section(2, NODE_BYTES)?,
            keys: section(3, 4)?,
            strings,
            assets: section(6, LINK_BYTES)?,
            guids: section(7, 16)?,
            ids,
        })
    }

    /// Number of objects.
    pub(crate) fn len(&self) -> usize {
        self.objects.len()
    }

    /// Unity class name of an object.
    pub(crate) fn class(&self, object: usize) -> &'a str {
        self.objects
            .get(object)
            .map_or("", |object| self.strings.get(self.data, object.class))
    }

    /// The game object that a component belongs to.
    pub(crate) fn owner(&self, object: usize) -> Option<usize> {
        self.objects.get(object)?.owner
    }

    /// The parent of a game object.
    pub(crate) fn parent(&self, object: usize) -> Option<usize> {
        self.objects.get(object)?.parent
    }

    /// The components of a game object.
    pub(crate) fn components(&self, object: usize) -> impl Iterator<Item = usize> + '_ {
        let links = self.objects.get(object).map(|object| object.components);
        links.into_iter().flat_map(move |links| {
            (0..links.count.min(self.links.count)).filter_map(move |index| {
                let at = self.links.record(links.first.checked_add(index)?, 4)?;
                index_at(self.data, at).filter(|index| *index < self.objects.len())
            })
        })
    }

    /// The first component of a game object with this class.
    pub(crate) fn component(&self, object: usize, class: &str) -> Option<usize> {
        self.components(object)
            .find(|component| self.class(*component) == class)
    }

    pub(crate) fn text(&self, index: usize) -> &'a str {
        self.strings.get(self.data, index)
    }

    fn node(&self, index: usize) -> Value {
        self.read_node(index).unwrap_or(Value::Null)
    }

    fn read_node(&self, index: usize) -> Option<Value> {
        let at = self.nodes.record(index, NODE_BYTES)?;
        let head = self.data.get(at..at + 2)?;
        let a = index_at(self.data, at + 4)?;
        let b = index_at(self.data, at + 8)?;
        Some(match (head[0], head[1]) {
            (1, 1) => Value::Number(f64::from(u32_at(self.data, at + 8)?.cast_signed())),
            (1, 3 | 4) => {
                let number = f32_at(self.data, at + 8)?;
                // The exact digits are kept as text.
                match (number.abs() > LARGEST_EXACT).then(|| self.text(a).parse()) {
                    Some(Ok(long)) => Value::Long(long),
                    _ => Value::Number(f64::from(number)),
                }
            }
            (1, _) => Value::Text(a),
            (2, _) => Value::Map(a, b),
            (3, _) => Value::List(a, b),
            (4, _) => {
                let link = self.assets.record(a, LINK_BYTES)?;
                let guid = self.guids.record(index_at(self.data, link + 8)?, 16)?;
                Value::Asset((array(self.data, guid)?, i64_at(self.data, link)?))
            }
            (5, _) if a < self.objects.len() => Value::Object(a),
            _ => Value::Null,
        })
    }

    fn child(&self, first: usize, count: usize, key: &str) -> Value {
        let Some(id) = self.ids.get(key) else {
            return Value::Null;
        };
        (0..count.min(self.keys.count))
            .map_while(|index| {
                let node = first.checked_add(index)?;
                Some((node, u32_at(self.data, self.keys.record(node, 4)?)?))
            })
            .find(|(_, key)| key == id)
            .map_or(Value::Null, |(node, _)| self.node(node))
    }

    /// A serialized field of an object.
    pub(crate) fn field(&self, object: usize, key: &str) -> Value {
        self.objects.get(object).map_or(Value::Null, |object| {
            self.child(object.first_node, object.nodes, key)
        })
    }

    /// A member of a structure.
    pub(crate) fn member(&self, value: Value, key: &str) -> Value {
        match value {
            Value::Map(first, count) => self.child(first, count, key),
            _ => Value::Null,
        }
    }

    /// The items of a list.
    pub(crate) fn list(&self, value: Value) -> impl Iterator<Item = Value> + '_ {
        let (first, count) = match value {
            Value::List(first, count) => (first, count.min(self.nodes.count)),
            _ => (0, 0),
        };
        (0..count).map(move |index| self.node(first.saturating_add(index)))
    }

    /// A number, or `default` when the value is not one.
    pub(crate) fn number(&self, value: Value, default: f64) -> f64 {
        match value {
            Value::Number(number) => number,
            Value::Text(index) => self.text(index).parse().unwrap_or(default),
            _ => default,
        }
    }

    /// A number field that is a switch.
    pub(crate) fn switch(&self, object: usize, key: &str) -> bool {
        self.number(self.field(object, key), 1.0) != 0.0
    }

    /// A vector with the members x, y, z, w.
    pub(crate) fn vector<const N: usize>(&self, value: Value, default: [f64; N]) -> [f64; N] {
        let mut out = default;
        for (slot, name) in out.iter_mut().zip(["x", "y", "z", "w"]) {
            *slot = self.number(self.member(value, name), *slot);
        }
        out
    }
}
