//! Reading the points and triangles of a .glb file, with every node where it stands. All else in it, such as materials
//! and textures, is passed over.

use std::array::from_fn;
use std::borrow::Cow;
use std::fs;

use gltf::accessor::{DataType, Item, Iter};
use gltf::binary::{Error as Broken, Glb};
use gltf::buffer::Source;
use gltf::json::validation::{Error as Fault, Validate};
use gltf::json::{Path, Root};
use gltf::mesh::Mode;
use gltf::{Accessor, Document, Primitive, Semantic, Skin};
use meshdesk_core::matrix::{ALL, M3, matmul, scaled, times, transposed};
use meshdesk_core::vec3::*;

use crate::file::{Thing, Up};

/// Turned and sized first, then moved.
type Way = (M3, V3);

const STILL: Way = (ALL, ZERO);

/// The meshes that the scene shows, one thing for each node that has one.
pub fn read(path: &str) -> Result<Vec<Thing>, String> {
    let bytes = fs::read(path).map_err(|e| format!("{path}: {e}"))?;
    parse(&bytes).map_err(|why| format!("{path}: {why}"))
}

fn parse(bytes: &[u8]) -> Result<Vec<Thing>, String> {
    let file = File::open(bytes)?;
    let (places, shown) = file.places()?;
    let mut out = Vec::new();
    for (number, node) in file.said.nodes().enumerate().filter(|&(number, _)| shown[number]) {
        let Some(mesh) = node.mesh() else { continue };
        let joints = node.skin().map(|skin| file.joints(&skin, &places)).transpose()?;
        let (mut co, mut triangles) = (Vec::new(), Vec::new());
        for part in mesh.primitives() {
            file.part(&part, places[number], joints.as_deref(), &mut co, &mut triangles)?;
        }
        let name = node.name().or(mesh.name()).map_or_else(|| format!("node {number}"), String::from);
        co.iter_mut().for_each(|p| *p = Up::Y.read(*p));
        out.push(Thing { name, co, triangles, origin: Up::Y.read(places[number].1) });
    }
    Ok(out)
}

fn then(first: Way, next: Way) -> Way {
    (matmul(&next.0, &first.0), add(times(&next.0, first.1), next.1))
}

/// Four columns of four numbers, as they are in the file.
fn way(columns: [[f64; 4]; 4]) -> Way {
    let [x, y, z, shift] = columns.map(|[a, b, c, _]| [a, b, c]);
    (transposed(&[x, y, z]), shift)
}

/// Whether a fault keeps the meshes from being read.
fn matters(at: &str, fault: Fault) -> bool {
    let used = ["accessors", "bufferViews", "buffers", "meshes", "nodes", "scene", "skins"];
    match fault {
        Fault::IndexOutOfBounds | Fault::Oversize => used.iter().any(|part| at.starts_with(part)),
        Fault::Invalid => at.starts_with("accessors") || at.ends_with(".mode"),
        // What is missing is told where it is needed, and of what goes beyond the format most is not about the shape.
        Fault::Missing | Fault::Unsupported => false,
    }
}

/// One row of a table of numbers.
#[derive(Clone, Copy)]
#[repr(transparent)]
struct Row<T, const N: usize>([T; N]);

impl<T: Item + Copy, const N: usize> Item for Row<T, N> {
    fn from_slice(slice: &[u8]) -> Self {
        Row(from_fn(|k| T::from_slice(&slice[k * size_of::<T>()..])))
    }

    fn zero() -> Self {
        Row([T::zero(); N])
    }
}

struct File<'a> {
    said: Document,
    binary: Cow<'a, [u8]>,
}

impl File<'_> {
    fn open(bytes: &[u8]) -> Result<File<'_>, String> {
        let file = Glb::from_slice(bytes).map_err(|e| match e {
            gltf::Error::Binary(Broken::Magic(_)) => "it is not a .glb file".into(),
            gltf::Error::Binary(Broken::Version(_)) => "only version 2 of the format is read".into(),
            gltf::Error::Binary(Broken::Io(_) | Broken::Length { .. } | Broken::ChunkLength { .. }) => {
                "it ends too early".into()
            }
            other => other.to_string(),
        })?;
        let said =
            Root::from_slice(&file.json).map_err(|e| format!("what it says about itself cannot be read: {e}"))?;
        let mut first = None;
        said.validate(&said, Path::new, &mut |at, fault| {
            let at = at();
            if first.is_none() && matters(at.as_str(), fault) {
                first = Some(format!("it is broken at {at}: {fault}"));
            }
        });
        match first {
            Some(why) => Err(why),
            None => Ok(File {
                said: Document::from_json_without_validation(said),
                binary: file.bin.unwrap_or_default(),
            }),
        }
    }

    /// Where every node stands, and whether the scene shows it.
    fn places(&self) -> Result<(Vec<Way>, Vec<bool>), String> {
        let nodes: Vec<_> = self.said.nodes().collect();
        let mut top = vec![true; nodes.len()];
        nodes.iter().flat_map(|node| node.children()).for_each(|child| top[child.index()] = false);
        let scene = self.said.default_scene().or_else(|| self.said.scenes().next());
        let roots = scene.map(|scene| scene.nodes().map(|node| node.index()).collect::<Vec<_>>());
        let of_scene = |number: usize| roots.as_ref().is_none_or(|roots| roots.contains(&number));
        let (mut places, mut shown) = (vec![STILL; nodes.len()], vec![false; nodes.len()]);
        let mut open: Vec<_> = (0..nodes.len()).filter(|&k| top[k]).map(|k| (k, STILL, false)).collect();
        let mut seen = vec![false; nodes.len()];
        while let Some((number, above, visible)) = open.pop() {
            if std::mem::replace(&mut seen[number], true) {
                return Err(format!("it is broken at nodes[{number}]: it hangs on more than one other"));
            }
            let own = nodes[number].transform().matrix().map(|column| column.map(f64::from));
            places[number] = then(way(own), above);
            shown[number] = visible || of_scene(number);
            open.extend(nodes[number].children().map(|child| (child.index(), places[number], shown[number])));
        }
        Ok((places, shown))
    }

    /// The way of what follows each joint of a skin.
    fn joints(&self, skin: &Skin, places: &[Way]) -> Result<Vec<Way>, String> {
        let back = skin.inverse_bind_matrices().map(|table| self.numbers::<16>(table)).transpose()?;
        let back = back.unwrap_or_default();
        let bound = |k: usize| back.get(k).map_or(STILL, |row| way(from_fn(|c| from_fn(|r| row[4 * c + r]))));
        Ok(skin.joints().enumerate().map(|(k, joint)| then(bound(k), places[joint.index()])).collect())
    }

    /// Add what one part of a mesh holds.
    fn part(
        &self, part: &Primitive, place: Way, joints: Option<&[Way]>, co: &mut Vec<V3>, triangles: &mut Vec<[usize; 3]>,
    ) -> Result<(), String> {
        let mode = part.mode();
        if !matches!(mode, Mode::Triangles | Mode::TriangleStrip | Mode::TriangleFan) {
            return Ok(());
        }
        if part.extension_value("KHR_draco_mesh_compression").is_some() {
            return Err("its meshes are compressed (Draco), which is not read; export it without compression".into());
        }
        let own = part.get(&Semantic::Positions).ok_or("a mesh in it has no points")?;
        let own: Vec<V3> = self.numbers(own)?;
        let corners: Vec<usize> = match part.indices() {
            None => (0..own.len()).collect(),
            Some(table) => self.numbers(table)?.into_iter().map(|[v]| v as usize).collect(),
        };
        if corners.iter().any(|&v| v >= own.len()) {
            return Err("a face has a point that is not there".into());
        }
        let ways = match joints {
            // What follows joints does not go with its own node.
            Some(joints) => self.carried(part, joints, own.len())?,
            None => vec![place; own.len()],
        };
        let first = co.len();
        co.extend(own.iter().zip(&ways).map(|(&p, (turn, shift))| add(times(turn, p), *shift)));
        let found: Vec<[usize; 3]> = match mode {
            Mode::Triangles => corners.as_chunks().0.to_vec(),
            // In a strip every second one is wound the other way.
            Mode::TriangleStrip => {
                corners.windows(3).enumerate().map(|(k, w)| [w[k % 2], w[1 - k % 2], w[2]]).collect()
            }
            _ => corners.windows(2).skip(1).map(|w| [corners[0], w[0], w[1]]).collect(),
        };
        let found = found.into_iter().filter(|[a, b, c]| a != b && b != c && c != a);
        triangles.extend(found.map(|[a, b, c]| {
            let [x, y, z] = ways[a].0;
            // A way that mirrors turns faces over.
            let face = if dot(x, cross(y, z)) < 0.0 { [a, c, b] } else { [a, b, c] };
            face.map(|v| v + first)
        }));
        Ok(())
    }

    /// The way of each point that follows joints, by how much it follows which.
    fn carried(&self, part: &Primitive, joints: &[Way], count: usize) -> Result<Vec<Way>, String> {
        let mut out = vec![([ZERO; 3], ZERO); count];
        let mut whole = vec![0.0; count];
        for set in 0.. {
            let (which, much) = (part.get(&Semantic::Joints(set)), part.get(&Semantic::Weights(set)));
            let (Some(which), Some(much)) = (which, much) else { break };
            let (which, much) = (self.numbers::<4>(which)?, self.numbers::<4>(much)?);
            let (which, much) = (which.as_flattened(), much.as_flattened());
            for (k, (&joint, &much)) in which.iter().zip(much).enumerate().filter(|(_, (_, much))| **much > 0.0) {
                let way = joints.get(joint as usize).ok_or("a point follows a joint that is not there")?;
                let sum = out.get_mut(k / 4).ok_or("a mesh has weights for more points than it has")?;
                let turn = scaled(&way.0, much);
                *sum = ([0, 1, 2].map(|k| add(sum.0[k], turn[k])), add(sum.1, scale(way.1, much)));
                whole[k / 4] += much;
            }
        }
        let even = |(way, whole): (Way, f64)| match whole > 0.0 {
            true => (scaled(&way.0, 1.0 / whole), scale(way.1, 1.0 / whole)),
            false => STILL,
        };
        Ok(out.into_iter().zip(whole).map(even).collect())
    }

    /// The numbers of a table that has `N` in each row.
    fn numbers<const N: usize>(&self, table: Accessor) -> Result<Vec<[f64; N]>, String> {
        // What stands for 1 where numbers are parts of a whole.
        match table.data_type() {
            DataType::I8 => self.rows::<i8, N>(table, 127.0),
            DataType::U8 => self.rows::<u8, N>(table, 255.0),
            DataType::I16 => self.rows::<i16, N>(table, 32767.0),
            DataType::U16 => self.rows::<u16, N>(table, 65535.0),
            DataType::U32 => self.rows::<u32, N>(table, 1.0),
            DataType::F32 => self.rows::<f32, N>(table, 1.0),
        }
    }

    fn rows<T: Item + Copy + Into<f64>, const N: usize>(
        &self, table: Accessor, full: f64,
    ) -> Result<Vec<[f64; N]>, String> {
        let broken = || "a table of numbers in it cannot be read".to_string();
        let (count, normalized) = (table.count(), table.normalized());
        if table.dimensions().multiplicity() != N {
            return Err(broken());
        }
        let sparse = table.sparse().map(|own| [own.indices().view(), own.values().view()]);
        let packed = ["EXT_meshopt_compression", "KHR_meshopt_compression"];
        for view in table.view().into_iter().chain(sparse.into_iter().flatten()) {
            if packed.iter().any(|name| view.extension_value(name).is_some()) {
                let why = "its meshes are compressed (meshopt), which is not read; export it without compression";
                return Err(why.into());
            }
            if !matches!(view.buffer().source(), Source::Bin) {
                return Err("its numbers are in another file; export it as one .glb".into());
            }
        }
        if count == 0 {
            return Ok(Vec::new());
        }
        let rows = Iter::<Row<T, N>>::new(table, |_| Some(&*self.binary)).ok_or_else(broken)?;
        let number = |number: T| match normalized {
            true => (number.into() / full).max(-1.0),
            false => number.into(),
        };
        let rows: Vec<[f64; N]> = rows.map(|row| row.0.map(number)).collect();
        if rows.len() == count { Ok(rows) } else { Err(broken()) }
    }
}
