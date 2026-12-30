//! The kinds of files that meshes are read from and written to, and what is taken from all of them alike.
//!
//! In a working folder z is up, as in Blender. A file with y up is turned when it is read, and back when it is written.

use std::path::{Path, absolute};

use meshdesk_core::mesh::Edge;
use meshdesk_core::vec3::*;
use serde_json::Value;

#[derive(Clone, Copy, PartialEq)]
pub enum Kind {
    Blend,
    Obj,
    Glb,
    Ply,
}

impl Kind {
    /// All of them with how their names end.
    pub const ALL: [(Kind, &str); 4] =
        [(Kind::Blend, ".blend"), (Kind::Obj, ".obj"), (Kind::Glb, ".glb"), (Kind::Ply, ".ply")];

    pub fn of(path: &str) -> Option<Kind> {
        let path = path.to_ascii_lowercase();
        Kind::ALL.iter().find(|(_, ending)| path.ends_with(ending)).map(|kind| kind.0)
    }

    pub fn ending(self) -> &'static str {
        Kind::ALL.iter().find(|(kind, _)| *kind == self).map_or("", |kind| kind.1)
    }
}

/// Which way is up in a file.
#[derive(Clone, Copy, PartialEq)]
pub enum Up {
    Y,
    Z,
}

impl Up {
    pub fn of(name: &str) -> Up {
        if name == "y" { Up::Y } else { Up::Z }
    }

    pub fn name(self) -> &'static str {
        if self == Up::Y { "y" } else { "z" }
    }

    /// A place or a direction of the file as it is here.
    pub fn read(self, p: V3) -> V3 {
        if self == Up::Y { [p[0], -p[2], p[1]] } else { p }
    }

    /// The way back.
    pub fn written(self, p: V3) -> V3 {
        if self == Up::Y { [p[0], p[2], -p[1]] } else { p }
    }
}

/// The mesh to work on, as its file has it. Nothing for one that begins empty.
#[derive(Default)]
pub struct Found {
    pub co: Vec<V3>,
    pub faces: Vec<Vec<usize>>,
    pub seams: Vec<Edge>,
    /// The points that come in locked.
    pub pinned: Vec<usize>,
    /// What there is to know of each object, whose points and faces come one after the other.
    pub parts: Vec<Value>,
    pub origin: V3,
    pub notes: Vec<String>,
}

/// The model the mesh was made from.
#[derive(Default)]
pub struct Model {
    pub co: Vec<V3>,
    pub triangles: Vec<[usize; 3]>,
    /// Where the triangles of each object end.
    pub ends: Vec<usize>,
    /// Where the first object stands.
    pub origin: V3,
    pub notes: Vec<String>,
}

/// An object of a file that is only looked at.
pub struct Thing {
    pub name: String,
    pub co: Vec<V3>,
    pub triangles: Vec<[usize; 3]>,
    pub origin: V3,
}

/// The things with these names as one model, or all that have faces.
pub fn model(things: Vec<Thing>, asked: Option<&str>) -> Result<Model, String> {
    let names: Vec<String> = things.iter().map(|thing| thing.name.clone()).collect();
    let chosen = match asked {
        Some(asked) => named(asked, &names)?,
        None => (0..things.len()).filter(|&k| !things[k].triangles.is_empty()).collect(),
    };
    let mut out = Model { origin: chosen.first().map_or(ZERO, |&k| things[k].origin), ..Model::default() };
    for thing in chosen.into_iter().map(|k| &things[k]) {
        let first = out.co.len();
        out.co.extend(&thing.co);
        out.triangles.extend(thing.triangles.iter().map(|triangle| triangle.map(|v| v + first)));
        out.ends.push(out.triangles.len());
    }
    Ok(out)
}

/// Where the names in a list with commas between them stand among those of a file; a name may have commas itself.
pub fn named(asked: &str, names: &[String]) -> Result<Vec<usize>, String> {
    let at = |name: &str| names.iter().position(|known| known == name);
    if let Some(whole) = at(asked) {
        return Ok(vec![whole]);
    }
    let mut out = Vec::new();
    for name in asked.split(',').map(str::trim).filter(|name| !name.is_empty()) {
        let found = at(name).ok_or_else(|| format!("no object '{name}'; objects in the file: {}", names.join(", ")))?;
        if !out.contains(&found) {
            out.push(found);
        }
    }
    match out.is_empty() {
        true => Err(format!("no object '{asked}'; objects in the file: {}", names.join(", "))),
        false => Ok(out),
    }
}

/// A face as triangles, cut as Blender does it, so that a file and the same file imported there are one surface: from
/// the first corner, but a quad that would fold like that the other way.
pub fn cut(co: &[V3], face: &[usize]) -> Vec<[usize; 3]> {
    if let &[a, b, c, d] = face {
        let [ab, ac, ad] = [b, c, d].map(|v| sub(co[v], co[a]));
        if dot(cross(ab, ac), cross(ac, ad)) < 0.0 {
            return vec![[a, b, d], [b, c, d]];
        }
    }
    (1..face.len().saturating_sub(1)).map(|i| [face[0], face[i], face[i + 1]]).collect()
}

pub fn full(path: &str) -> String {
    absolute(path).map_or_else(|_| path.into(), |path| path.to_string_lossy().into_owned())
}

/// The name of a file without its folder and ending, for an object that has none.
pub fn stem(path: &str) -> String {
    Path::new(path).file_stem().map_or_else(String::new, |stem| stem.to_string_lossy().into_owned())
}
