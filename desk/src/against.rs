//! What `check --against source` finds: where the source is not covered by the mesh, and where the mesh is off the
//! source. None of it is a fault by itself, as parts of a source may be left out on purpose, so it is only told.

use std::collections::HashMap;

use meshdesk_core::boxes::{Boxes, span};
use meshdesk_core::mesh::face_area;
use meshdesk_core::session::{Body, Color, Marks, Session};
use meshdesk_core::shared::shared;
use meshdesk_core::surface::{BEYOND, Joined, Spot, Surface, areas, samples};
use meshdesk_core::vec3::*;

const BARE: Color = [230, 60, 40];
const OFF: Color = [0, 120, 110];
pub const LEGEND: &str = "red on the source: covered by no face | teal on the mesh: off the source";
/// Cells: how near a face has to be to cover a place of the source.
const COVERED: f64 = 0.5;
/// Cells: how far from the source a place of the mesh is told.
const AWAY: f64 = 0.1;
/// How many places are looked at in the room of one cell there, how many at most, and how many where there is no cell
/// yet.
const DENSE: f64 = 16.0;
const MOST: usize = 200_000;
const FEW: usize = 4_000;
/// Places up to this many times as far from each other as they lie are of one part.
const LINKED: f64 = 2.0;

/// A place of the source that no face covers.
#[derive(Clone, Copy)]
struct Bare {
    at: V3,
    normal: V3,
    /// How much of the area of the source it stands for, and how far apart the places lie there.
    area: f64,
    apart: f64,
}

/// A place of the mesh that is off the source.
#[derive(Clone)]
struct Off {
    at: V3,
    /// Cells.
    far: f64,
    /// The corners of the face, or the ends of the edge, that it is in the middle of.
    of: Vec<usize>,
}

/// Parts of the source that are not covered, the widest first, and parts of the mesh that are off it, the furthest
/// first.
pub struct Against {
    bare: Vec<Vec<Bare>>,
    off: Vec<Vec<Off>>,
    /// The area of the source, and how many cells a place of it stands for where there are any.
    area: f64,
    cells: Option<f64>,
}

impl Against {
    /// With `these` only what is at those points of the mesh, or nearer to them than to others.
    pub fn new(session: &Session, these: Option<&[bool]>) -> Result<Against, String> {
        let co = session.points_of(Body::Source)?;
        let triangles = session.triangles_of(Body::Source);
        let sizes = session.mesh.cell_size(&session.co);
        let own = session.triangles_of(Body::Mesh);
        let most = sizes.iter().copied().fold(0.0, f64::max);
        let new = own.is_empty();
        let mesh = Surface::new(&session.co, own.iter().copied(), most);
        let joined = Joined::new(&session.co, own, median(&sizes));

        let area: Vec<f64> = areas(co, &triangles).iter().map(|twice| twice / 2.0).collect();
        // The places lie as close as the cells there are small, so that no missing face falls between them.
        let own_cells = |k: &usize, out: &mut Vec<f64>| {
            let middle = scale(triangles[*k].iter().fold(ZERO, |sum, &v| add(sum, co[v])), 1.0 / 3.0);
            let cell = cell_at(&sizes, &mesh.hit(middle, ZERO).spot.corners);
            out.push(area[*k] / (cell * cell));
        };
        let shares = if new { area.clone() } else { shared(&(0..triangles.len()).collect::<Vec<_>>(), 500, own_cells) };
        let whole: f64 = shares.iter().sum();
        let count = if new { FEW } else { ((DENSE * whole).ceil() as usize).clamp(FEW, MOST) };
        let places = spread(&triangles, &shares, &area, count);
        let look = |(spot, area): &(Spot, f64), out: &mut Vec<Bare>| {
            let (at, normal) = (spot.of(co), spot.normal(co));
            let of = |corners: [usize; 3]| these.is_none_or(|these| corners.iter().any(|&v| these[v]));
            let covered = mesh.alike(at, normal).is_some_and(|hit| {
                let cell = cell_at(&sizes, &hit.spot.corners);
                hit.distance <= COVERED * cell && joined.past(at, &hit) <= BEYOND * cell
            });
            if !covered && (new || of(mesh.hit(at, normal).spot.corners)) {
                out.push(Bare { at, normal, area: *area, apart: LINKED * area.sqrt() });
            }
        };
        let bare = shared(&places, 500, look);
        // Two places are near where the boxes halfway to the next ones touch.
        let around = |bare: &Bare| {
            let half = bare.apart / 2.0;
            (bare.at.map(|x| x - half), bare.at.map(|x| x + half))
        };
        let boxes = Boxes::new(bare.iter().map(around));
        let near = |k: usize| {
            let own = &bare[k];
            let one = |&other: &usize| {
                let other = &bare[other];
                // The two sides of a thin part are not one.
                distance(own.at, other.at) <= (own.apart + other.apart) / 2.0 && dot(own.normal, other.normal) > 0.0
            };
            boxes.beside(around(own)).into_iter().filter(one).collect()
        };
        let mut bare = parts(&bare, near);
        bare.sort_by(|a, b| area_of(b).total_cmp(&area_of(a)));

        let source = Surface::new(co, triangles.iter().copied(), most);
        let normals = session.mesh.normals(&session.co);
        let faces = session.mesh.faces.iter().map(|face| (face.clone(), face_area(&session.co, face)));
        let edges = session.mesh.edges.iter().map(|&(a, b)| (vec![a, b], add(normals[a], normals[b])));
        let middles: Vec<(Vec<usize>, V3)> = faces.chain(edges).collect();
        let look = |(of, normal): &(Vec<usize>, V3), out: &mut Vec<Off>| {
            if these.is_some_and(|these| !of.iter().any(|&v| these[v])) {
                return;
            }
            let sum = of.iter().fold(ZERO, |sum, &v| add(sum, session.co[v]));
            let at = scale(sum, 1.0 / of.len() as f64);
            let far = source.hit(at, unit(*normal)).distance / cell_at(&sizes, of);
            if far > AWAY {
                out.push(Off { at, far, of: of.clone() });
            }
        };
        let off = shared(&middles, 500, look);
        let mut at: HashMap<usize, Vec<usize>> = HashMap::new();
        off.iter().enumerate().for_each(|(k, off)| off.of.iter().for_each(|&v| at.entry(v).or_default().push(k)));
        let mut off = parts(&off, |k| off[k].of.iter().flat_map(|v| &at[v]).copied().collect());
        off.iter_mut().for_each(|part| part.sort_by(|a, b| b.far.total_cmp(&a.far)));
        off.sort_by(|a, b| b[0].far.total_cmp(&a[0].far));
        Ok(Against { bare, off, area: area.iter().sum(), cells: (!new).then_some(whole / count as f64) })
    }

    /// What was found, with no more than so many parts of each kind.
    pub fn said(&self, top: usize) -> Vec<String> {
        let shown = |at: V3, size: f64| {
            let shown = decimals(size);
            at.map(|x| format!("{x:.shown$}")).join(", ")
        };
        let count = |all: usize| if all == 1 { "1 part".to_string() } else { format!("{all} parts") };
        let whole = self.bare.iter().fold(0.0, |sum, part| sum + area_of(part));
        let percent = |area: f64| 100.0 * area / self.area;
        let said = format!("source that no face covers: {:.1}% of it, in {}", percent(whole), count(self.bare.len()));
        let mut said = vec![said];
        for (k, part) in self.bare.iter().take(top).enumerate() {
            let places: Vec<V3> = part.iter().map(|bare| bare.at).collect();
            let (low, high) = span(&(0..places.len()).collect::<Vec<_>>(), &places, 0.0);
            let cells = self.cells.map_or(String::new(), |cells| {
                format!(", the room of {:.1} faces", cells * part.len() as f64)
            });
            let at = shown(amid(part), distance(low, high));
            said.push(format!("  bare {}: {:.2}%{cells}, at {at}", k + 1, percent(area_of(part))));
        }
        said.push(format!("mesh off the source by more than {AWAY} cells: in {}", count(self.off.len())));
        for (k, part) in self.off.iter().take(top).enumerate() {
            let Off { far, of, .. } = &part[0];
            let of = of.iter().map(usize::to_string).collect::<Vec<_>>().join("-");
            said.push(format!("  off {}: {far:.2} cells at {of}", k + 1));
        }
        said
    }

    /// The parts of the source to paint, and those of the mesh; the first ones with the names they are told by.
    pub fn marks(&self, top: usize) -> [Marks; 2] {
        let (mut source, mut mesh) = (Marks::default(), Marks::default());
        for (k, part) in self.bare.iter().enumerate() {
            source.specks.extend(part.iter().map(|bare| (bare.at, BARE)));
            if k < top {
                source.places.push((amid(part), format!("bare {}", k + 1), BARE));
            }
        }
        for (k, part) in self.off.iter().enumerate() {
            for Off { at, of, .. } in part {
                match of[..] {
                    [a, b] => mesh.edges.push((a, b, OFF)),
                    _ => mesh.specks.push((*at, OFF)),
                }
            }
            if k < top {
                mesh.places.push((part[0].at, format!("off {}", k + 1), OFF));
            }
        }
        [source, mesh]
    }
}

/// The things in parts, each of which holds all that are near to one of its own.
fn parts<T: Clone>(all: &[T], near: impl Fn(usize) -> Vec<usize>) -> Vec<Vec<T>> {
    let (mut seen, mut out) = (vec![false; all.len()], Vec::new());
    for first in 0..all.len() {
        if std::mem::replace(&mut seen[first], true) {
            continue;
        }
        let (mut part, mut next) = (vec![first], 0);
        while next < part.len() {
            for k in near(part[next]) {
                if !std::mem::replace(&mut seen[k], true) {
                    part.push(k);
                }
            }
            next += 1;
        }
        out.push(part.into_iter().map(|k| all[k].clone()).collect());
    }
    out
}

/// The mean size of the cells at some points.
fn cell_at(sizes: &[f64], corners: &[usize]) -> f64 {
    corners.iter().map(|&v| sizes[v]).sum::<f64>() / corners.len() as f64
}

/// Places on triangles by their shares, each with how much of the area it stands for.
fn spread(triangles: &[[usize; 3]], shares: &[f64], area: &[f64], count: usize) -> Vec<(Spot, f64)> {
    let worth = area.iter().zip(shares).map(|(area, share)| area / share);
    let of: HashMap<[usize; 3], f64> = triangles.iter().copied().zip(worth).collect();
    let each = shares.iter().sum::<f64>() / count as f64;
    samples(triangles, shares, count).into_iter().map(|spot| (spot, each * of[&spot.corners])).collect()
}

fn area_of(part: &[Bare]) -> f64 {
    part.iter().map(|bare| bare.area).sum()
}

/// The place of a part that is the nearest to its middle.
fn amid(part: &[Bare]) -> V3 {
    let middle = scale(part.iter().fold(ZERO, |sum, bare| add(sum, bare.at)), 1.0 / part.len() as f64);
    let off = |bare: &&Bare| distance(bare.at, middle);
    part.iter().min_by(|a, b| off(a).total_cmp(&off(b))).map_or(middle, |bare| bare.at)
}
