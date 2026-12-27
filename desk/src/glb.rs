//! Reading the points and triangles of a .glb file, with every node where it stands. All else in it, such as materials
//! and textures, is passed over.

use std::fs;

use meshdesk_core::system::{ALL, M3, matmul, scaled, times, transposed};
use meshdesk_core::vec3::*;
use serde_json::Value;

use crate::file::{Thing, Up};

const MAGIC: u32 = 0x4654_6C67;
const JSON: u32 = 0x4E4F_534A;
const BINARY: u32 = 0x004E_4942;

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
    let nodes = list(&file.said["nodes"]);
    let (places, shown) = file.places(nodes);
    let mut out = Vec::new();
    for (number, node) in nodes.iter().enumerate().filter(|&(number, _)| shown[number]) {
        let Some(mesh) = file.item("meshes", &node["mesh"]) else { continue };
        let joints = file.item("skins", &node["skin"]).map(|skin| file.joints(skin, &places)).transpose()?;
        let (mut co, mut triangles) = (Vec::new(), Vec::new());
        for part in list(&mesh["primitives"]) {
            file.part(part, places[number], joints.as_deref(), &mut co, &mut triangles)?;
        }
        let name = node["name"].as_str().or(mesh["name"].as_str());
        let name = name.map_or_else(|| format!("node {number}"), String::from);
        co.iter_mut().for_each(|p| *p = Up::Y.read(*p));
        out.push(Thing { name, co, triangles, origin: Up::Y.read(places[number].1) });
    }
    Ok(out)
}

fn list(value: &Value) -> &[Value] {
    value.as_array().map_or(&[], Vec::as_slice)
}

fn index(value: &Value) -> Option<usize> {
    value.as_u64().map(|number| number as usize)
}

fn then(first: Way, next: Way) -> Way {
    (matmul(&next.0, &first.0), add(times(&next.0, first.1), next.1))
}

/// Four columns of four numbers, one after the other, as they are in the file.
fn way(columns: &[f64]) -> Option<Way> {
    let column = |k: usize| Some([*columns.get(4 * k)?, *columns.get(4 * k + 1)?, *columns.get(4 * k + 2)?]);
    Some((transposed(&[column(0)?, column(1)?, column(2)?]), column(3)?))
}

/// Where a node is within the one above it.
fn own_way(node: &Value) -> Way {
    let numbers = |name: &str| list(&node[name]).iter().filter_map(Value::as_f64).collect::<Vec<_>>();
    if let Some(way) = way(&numbers("matrix")) {
        return way;
    }
    let three = |name: &str, usual: V3| numbers(name).try_into().unwrap_or(usual);
    let [x, y, z, w] = numbers("rotation").try_into().unwrap_or([0.0, 0.0, 0.0, 1.0]);
    let turn = [
        [1.0 - 2.0 * (y * y + z * z), 2.0 * (x * y - w * z), 2.0 * (x * z + w * y)],
        [2.0 * (x * y + w * z), 1.0 - 2.0 * (x * x + z * z), 2.0 * (y * z - w * x)],
        [2.0 * (x * z - w * y), 2.0 * (y * z + w * x), 1.0 - 2.0 * (x * x + y * y)],
    ];
    let size = three("scale", [1.0; 3]);
    (turn.map(|row| [0, 1, 2].map(|k| row[k] * size[k])), three("translation", ZERO))
}

struct File<'a> {
    said: Value,
    binary: &'a [u8],
}

impl File<'_> {
    fn open(bytes: &[u8]) -> Result<File<'_>, String> {
        let word = |at: usize| Some(u32::from_le_bytes(*bytes.get(at..)?.first_chunk()?));
        if word(0) != Some(MAGIC) {
            return Err("it is not a .glb file".into());
        }
        if word(4) != Some(2) {
            return Err("only version 2 of the format is read".into());
        }
        let (mut said, mut binary, mut at) = (None, &bytes[..0], 12);
        while let (Some(size), Some(kind)) = (word(at), word(at + 4)) {
            let data = bytes.get(at + 8..at + 8 + size as usize).ok_or("it ends too early")?;
            match kind {
                JSON => said = serde_json::from_slice(data).ok(),
                BINARY => binary = data,
                _ => {}
            }
            at += 8 + size as usize;
        }
        Ok(File { said: said.ok_or("what it says about itself cannot be read")?, binary })
    }

    fn item(&self, kind: &str, number: &Value) -> Option<&Value> {
        self.said[kind].get(index(number)?)
    }

    /// Where every node stands, and whether the scene shows it.
    fn places(&self, nodes: &[Value]) -> (Vec<Way>, Vec<bool>) {
        let below = |node: &Value| list(&node["children"]).iter().filter_map(index).collect::<Vec<_>>();
        let mut top = vec![true; nodes.len()];
        nodes.iter().flat_map(below).filter(|&child| child < nodes.len()).for_each(|child| top[child] = false);
        let scene = self.item("scenes", &self.said["scene"]).or(self.said["scenes"].get(0));
        let roots = scene.map(|scene| list(&scene["nodes"]).iter().filter_map(index).collect::<Vec<_>>());
        let of_scene = |number: usize| roots.as_ref().is_none_or(|roots| roots.contains(&number));
        let (mut places, mut shown) = (vec![STILL; nodes.len()], vec![false; nodes.len()]);
        let mut open: Vec<_> = (0..nodes.len()).filter(|&k| top[k]).map(|k| (k, STILL, false)).collect();
        while let Some((number, above, visible)) = open.pop() {
            places[number] = then(own_way(&nodes[number]), above);
            shown[number] = visible || of_scene(number);
            let known = below(&nodes[number]).into_iter().filter(|&child| child < nodes.len());
            open.extend(known.map(|child| (child, places[number], shown[number])));
        }
        (places, shown)
    }

    /// The way of what follows each joint of a skin.
    fn joints(&self, skin: &Value, places: &[Way]) -> Result<Vec<Way>, String> {
        let back = match skin["inverseBindMatrices"].is_null() {
            true => Vec::new(),
            false => self.numbers(&skin["inverseBindMatrices"], 16)?,
        };
        let joints = list(&skin["joints"]).iter().enumerate().map(|(k, joint)| {
            let bound = back.get(16 * k..16 * k + 16).and_then(way).unwrap_or(STILL);
            index(joint).and_then(|joint| places.get(joint)).map(|&place| then(bound, place))
        });
        joints.collect::<Option<_>>().ok_or_else(|| "a skin has a joint that is not there".into())
    }

    /// Add what one part of a mesh holds.
    fn part(
        &self, part: &Value, place: Way, joints: Option<&[Way]>, co: &mut Vec<V3>, triangles: &mut Vec<[usize; 3]>,
    ) -> Result<(), String> {
        let mode = part["mode"].as_u64().unwrap_or(4);
        // The others are dots and lines.
        if !(4..=6).contains(&mode) {
            return Ok(());
        }
        if !part["extensions"]["KHR_draco_mesh_compression"].is_null() {
            return Err("its meshes are compressed (Draco), which is not read; export it without compression".into());
        }
        let own: Vec<V3> = self.numbers(&part["attributes"]["POSITION"], 3)?.as_chunks().0.to_vec();
        let corners: Vec<usize> = match part["indices"].is_null() {
            true => (0..own.len()).collect(),
            false => self.numbers(&part["indices"], 1)?.into_iter().map(|v| v as usize).collect(),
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
            4 => corners.as_chunks().0.to_vec(),
            // In a strip every second one is wound the other way.
            5 => corners.windows(3).enumerate().map(|(k, w)| [w[k % 2], w[1 - k % 2], w[2]]).collect(),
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
    fn carried(&self, part: &Value, joints: &[Way], count: usize) -> Result<Vec<Way>, String> {
        let mut out = vec![([ZERO; 3], ZERO); count];
        let mut whole = vec![0.0; count];
        for set in 0.. {
            let (which, much) = (format!("JOINTS_{set}"), format!("WEIGHTS_{set}"));
            let of = &part["attributes"];
            if of[&which].is_null() || of[&much].is_null() {
                break;
            }
            let (which, much) = (self.numbers(&of[&which], 4)?, self.numbers(&of[&much], 4)?);
            for (k, (&joint, &much)) in which.iter().zip(&much).enumerate().filter(|(_, (_, much))| **much > 0.0) {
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

    /// The numbers of a table that has `width` in each row.
    fn numbers(&self, accessor: &Value, width: usize) -> Result<Vec<f64>, String> {
        let broken = || "a table of numbers in it cannot be read".to_string();
        let table = self.item("accessors", accessor).ok_or_else(broken)?;
        if !table["sparse"].is_null() {
            return Err("a table of numbers in it is stored sparsely, which is not read".into());
        }
        let (kind, count) = (table["componentType"].as_u64(), index(&table["count"]).ok_or_else(broken)?);
        let columns = match table["type"].as_str() {
            Some("SCALAR") => 1,
            Some("VEC3") => 3,
            Some("VEC4") => 4,
            Some("MAT4") => 16,
            _ => 0,
        };
        // How long one number is, and what stands for 1 where they are parts of a whole.
        let (size, full) = match kind {
            Some(5120) => (1, 127.0),
            Some(5121) => (1, 255.0),
            Some(5122) => (2, 32767.0),
            Some(5123) => (2, 65535.0),
            Some(5125) => (4, 1.0),
            Some(5126) => (4, 1.0),
            _ => return Err(broken()),
        };
        if columns != width {
            return Err(broken());
        }
        let view = self.item("bufferViews", &table["bufferView"]).ok_or_else(broken)?;
        let packed = ["EXT_meshopt_compression", "KHR_meshopt_compression"];
        if packed.iter().any(|name| !view["extensions"][name].is_null()) {
            return Err("its meshes are compressed (meshopt), which is not read; export it without compression".into());
        }
        if self.item("buffers", &view["buffer"]).is_none_or(|buffer| !buffer["uri"].is_null()) {
            return Err("its numbers are in another file; export it as one .glb".into());
        }
        let start = index(&view["byteOffset"]).unwrap_or(0) + index(&table["byteOffset"]).unwrap_or(0);
        let step = index(&view["byteStride"]).unwrap_or(size * width);
        let part = if table["normalized"].as_bool() == Some(true) { full } else { 1.0 };
        let one = |at: usize| -> Option<f64> {
            let bytes = self.binary.get(at..at + size)?;
            let number = match (kind, bytes) {
                (Some(5120), &[a]) => f64::from(a as i8),
                (Some(5121), &[a]) => f64::from(a),
                (Some(5122), &[a, b]) => f64::from(i16::from_le_bytes([a, b])),
                (Some(5123), &[a, b]) => f64::from(u16::from_le_bytes([a, b])),
                (Some(5125), &[a, b, c, d]) => f64::from(u32::from_le_bytes([a, b, c, d])),
                (_, &[a, b, c, d]) => f64::from(f32::from_le_bytes([a, b, c, d])),
                _ => return None,
            };
            Some((number / part).max(if part > 1.0 { -1.0 } else { f64::MIN }))
        };
        // A table that says it is longer than the file is not worth the room.
        if count.saturating_mul(size) > self.binary.len() {
            return Err(broken());
        }
        let all = (0..count).flat_map(|row| (0..width).map(move |k| start + row * step + k * size));
        all.map(one).collect::<Option<_>>().ok_or_else(broken)
    }
}
