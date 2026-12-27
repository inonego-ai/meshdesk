//! Selections and point numbers in the numbers of a mesh with other faces.

use std::collections::{BTreeSet, HashSet, VecDeque};

use serde_json::{Value, json};

use crate::mesh::{Mesh, steps};
use crate::session::Region;

/// How the numbers of points and faces changed.
pub(crate) struct Numbers {
    /// For each point from before its number after, or None when it is gone.
    pub points: Vec<Option<usize>>,
    /// For each face after the one from before that it was made of, or None for one made anew.
    pub faces: Vec<Option<usize>>,
    /// How many points there are after.
    pub count: usize,
}

impl Numbers {
    pub fn read(found: &Value) -> Option<Numbers> {
        let maybe = |name: &str| -> Option<Vec<Option<usize>>> {
            Some(found[name].as_array()?.iter().map(|v| v.as_u64().map(|v| v as usize)).collect())
        };
        Some(Numbers { points: maybe("points")?, faces: maybe("faces")?, count: found["count"].as_u64()? as usize })
    }

    pub fn written(&self) -> Value {
        json!({"points": self.points, "faces": self.faces, "count": self.count})
    }

    /// Whether all kept their numbers.
    pub fn same(&self) -> bool {
        let points = self.points.iter().enumerate().all(|(v, w)| *w == Some(v));
        points && self.points.len() == self.count && self.faces.iter().enumerate().all(|(f, from)| *from == Some(f))
    }

    /// This change and then the next one, as one.
    pub fn then(self, next: Numbers) -> Numbers {
        Numbers {
            points: self.points.into_iter().map(|v| next.points[v?]).collect(),
            faces: next.faces.into_iter().map(|f| self.faces[f?]).collect(),
            count: next.count,
        }
    }

    /// Selections made after the change in the numbers of the mesh before it, to look at the same places there. One
    /// that has nothing there is left out.
    pub fn back(&self, regions: Vec<(String, Region)>, before: &Mesh) -> Vec<(String, Region)> {
        let mut points = vec![None; self.count];
        for (v, w) in self.points.iter().enumerate() {
            if let Some(w) = *w {
                points[w] = points[w].or(Some(v));
            }
        }
        let faces = self.faces.iter().map(|f| f.iter().copied().collect()).collect();
        let to = Renumbering::new(&points, faces, before);
        let regions = regions.into_iter().map(|(name, region)| (name, to.region(&region).0));
        regions.filter(|(_, region)| !region.is_empty()).collect()
    }
}

/// From one numbering of points and faces to another.
pub(crate) struct Renumbering<'a> {
    pub points: &'a [Option<usize>],
    /// The faces that each face becomes.
    faces: Vec<Vec<usize>>,
    /// The mesh with the new numbers.
    pub mesh: &'a Mesh,
    /// Its points that have no number in the other one.
    fresh: Vec<bool>,
}

impl<'a> Renumbering<'a> {
    pub fn new(points: &'a [Option<usize>], faces: Vec<Vec<usize>>, mesh: &'a Mesh) -> Renumbering<'a> {
        let mut fresh = vec![true; mesh.count];
        points.iter().flatten().for_each(|&v| fresh[v] = false);
        Renumbering { points, faces, mesh, fresh }
    }

    pub fn points(&self, old: &[usize]) -> Vec<usize> {
        let mut seen = HashSet::new();
        let found = old.iter().filter_map(|&v| *self.points.get(v)?);
        found.filter(|&v| seen.insert(v)).collect()
    }

    fn faces(&self, old: &[usize]) -> Vec<usize> {
        let found: BTreeSet<usize> = old.iter().filter_map(|&f| self.faces.get(f)).flatten().copied().collect();
        found.into_iter().collect()
    }

    /// The points strictly between a and b: none along an edge, or else the shortest way over fresh points.
    fn between(&self, a: usize, b: usize) -> Option<Vec<usize>> {
        let mut before = vec![None; self.mesh.count];
        let mut todo = VecDeque::from([a]);
        while let Some(v) = todo.pop_front() {
            for &w in &self.mesh.neighbors[v] {
                if w == b {
                    let mut way: Vec<usize> = std::iter::successors(Some(v), |&v| before[v]).collect();
                    way.pop();
                    way.reverse();
                    return Some(way);
                }
                if self.fresh[w] && before[w].is_none() && w != a {
                    before[w] = Some(v);
                    todo.push_back(w);
                }
            }
        }
        None
    }

    /// A run of points along edges, or None where it no longer holds together.
    pub fn run(&self, old: &[usize], closed: bool) -> Option<Vec<usize>> {
        let kept = self.points(old);
        if kept.len() < 2 {
            return None;
        }
        let mut out = Vec::new();
        for (a, b) in steps(&kept, closed) {
            out.push(a);
            out.extend(self.between(a, b)?);
        }
        if !closed {
            out.extend(kept.last());
        }
        Some(out)
    }

    /// A selection in the new numbers, and whether its rim was lost.
    pub fn region(&self, old: &Region) -> (Region, bool) {
        let rim = if old.rim.is_empty() { Some(Vec::new()) } else { self.run(&old.rim, old.closed) };
        let lost = rim.is_none();
        let (joints, points) = (self.points(&old.joints), self.points(&old.points));
        let new = Region {
            closed: old.closed && !lost,
            joints: if lost { Vec::new() } else { joints },
            // The points of a lost rim are still part of the selection.
            points: if lost { self.points(&[old.points.as_slice(), &old.rim].concat()) } else { points },
            rim: rim.unwrap_or_default(),
            faces: self.faces(&old.faces),
            other_side: self.faces(&old.other_side),
            locked: old.locked,
        };
        (new, lost)
    }
}
