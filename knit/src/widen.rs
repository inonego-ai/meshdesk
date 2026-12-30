//! Put a row of faces in along a line of the mesh. The mesh is cut open there and every edge of the line becomes a
//! face. The line may turn, and so the row does not have to go on to the end of the mesh as those do that cross a line
//! edge by edge: it goes around and comes back, or turns to an open border. Where it turns, three edges meet inside of
//! the turn and five outside.
//!
//! The line parts what lies around each of its points into sectors, and each sector gets a point of its own.
//! `Cut::new` finds these, `Cut::mesh` makes the mesh with them, and `widen` puts that in the place of the one there
//! was.

use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::f64::consts::PI;

use meshdesk_core::change::{Edit, Rebuilt};
use meshdesk_core::faces::images;
use meshdesk_core::mesh::{Edge, key, steps};
use meshdesk_core::session::Session;
use meshdesk_core::vec3::*;
use meshdesk_solve::way::toward;

use crate::check;
use crate::rows::{Strand, along};

/// How far the points go into the cells beside the line. The new cells are twice as wide as this, and as wide as what
/// is left of those beside them.
const SHARE: f64 = 1.0 / 3.0;
/// Which part of their way new points start at, so that no face is without an area.
const START: f64 = 0.1;

/// What lies around a point of the line between two edges of the line, or between one and an open border.
struct Sector {
    /// The point of the line.
    of: usize,
    /// The number that its own point gets.
    point: usize,
    faces: Vec<usize>,
    /// The other ends of the edges inside of it.
    inside: Vec<usize>,
    /// The same for those on an open border.
    border: Vec<usize>,
    /// How many edges of the line have it on their right, less those that have it on their left.
    right: isize,
}

/// Where the mesh is cut open.
struct Cut<'a> {
    session: &'a Session,
    /// The image of each face on the other half.
    images: Vec<Option<usize>>,
    /// Every edge of the line and of its image, with the faces to the left and right of it.
    edges: BTreeMap<Edge, [usize; 2]>,
    sectors: Vec<Sector>,
    /// The sector that a face is in at a point.
    at: HashMap<(usize, usize), usize>,
    /// The sector that each one is the image of, where the line goes along both halves.
    image: Vec<Option<usize>>,
}

/// What came of it.
pub struct Widened {
    /// The faces that are not as they were.
    pub faces: Vec<usize>,
    /// The poles that came where the row turns, with how many edges meet there.
    pub turns: Vec<(usize, usize)>,
    pub said: Vec<String>,
}

/// Put a row of faces in along a line, and along its image on a mirrored mesh. Points of the mesh keep their numbers.
/// The new faces belong to what those on the left of the line belong to.
pub fn widen(edit: &mut Edit, line: &Strand) -> Result<Widened, String> {
    let wrong = |why: String| format!("nothing was changed: {} {why}", line.name);
    let cut = Cut::new(edit, line).map_err(wrong)?;
    let (mesh, goal) = cut.mesh().map_err(wrong)?;
    let turned = |sector: &&Sector| !edit.mesh.boundary[sector.of] && cut.turns(sector.of);
    let was = |v: usize| edit.mesh.neighbors[v].len();
    let turned: Vec<(usize, usize)> =
        cut.sectors.iter().filter(turned).map(|sector| (sector.point, was(sector.of))).collect();
    let mut faces: BTreeSet<usize> = cut.sectors.iter().flat_map(|sector| sector.faces.iter().copied()).collect();
    faces.extend(edit.faces.len()..mesh.faces.len());

    let mut said: Vec<String> = edit.rebuild(mesh)?.iter().map(ToString::to_string).collect();
    let (mut to, mut moving) = (edit.co.clone(), vec![false; edit.co.len()]);
    for (v, place) in goal {
        (to[v], moving[v]) = (place, true);
    }
    let went = toward(edit, &to, &moving);
    said.extend(went.said("The new faces are narrower there"));
    edit.change(went.co)?;
    let now = turned.into_iter().map(|(v, was)| (v, was, edit.mesh.neighbors[v].len()));
    let turns = now.filter(|&(_, was, now)| now != 4 && now != was).map(|(v, _, now)| (v, now)).collect();
    Ok(Widened { faces: faces.into_iter().collect(), turns, said })
}

impl Cut<'_> {
    /// What the line parts, or why there can be no row along it.
    fn new<'a>(session: &'a Session, line: &Strand) -> Result<Cut<'a>, String> {
        let mesh = &session.mesh;
        let images = images(&session.faces, &session.twins);
        let edges = edges(session, line, &images)?;
        let mut around: BTreeMap<usize, usize> = BTreeMap::new();
        edges.keys().flat_map(|&(a, b)| [a, b]).for_each(|v| *around.entry(v).or_default() += 1);
        let held: Vec<usize> = around.keys().copied().filter(|&v| session.locked[v]).collect();
        if !held.is_empty() {
            return Err(format!("is locked by {}", session.locks_on(|v| held.contains(&v)).join(", ")));
        }
        // What holds for a point of the line holds for its twin.
        for &v in &line.points {
            match (mesh.boundary[v], around[&v]) {
                (false, 2 | 4) | (true, 1 | 2) => {}
                (false, 1) => {
                    return Err(format!(
                        "ends at #{v} inside the mesh, where a row cannot end without a triangle; let it come back to \
                         where it began, or turn to an open border"
                    ));
                }
                (_, count) => {
                    return Err(format!("comes to #{v} from {count} sides, which leaves no place for faces of four"));
                }
            }
        }

        let both = edges.keys().any(|&edge| image(session, edge).is_some());
        let mut cut = Cut { session, images, edges, sectors: Vec::new(), at: HashMap::new(), image: Vec::new() };
        around.keys().for_each(|&v| cut.part(v));
        let other = |sector: &Sector| match both {
            true => cut.at.get(&(session.twins[sector.of]?, cut.images[sector.faces[0]]?)).copied(),
            false => None,
        };
        cut.image = cut.sectors.iter().map(other).collect();
        if both && cut.image.iter().any(Option::is_none) {
            return Err("goes along faces that are not the same on both halves".into());
        }
        cut.number()?;
        Ok(cut)
    }

    /// Find the sectors around a point.
    fn part(&mut self, v: usize) {
        let mesh = &self.session.mesh;
        for &first in &mesh.faces_of[v] {
            if self.at.contains_key(&(v, first)) {
                continue;
            }
            let own = self.sectors.len();
            let mut sector =
                Sector { of: v, point: v, faces: vec![first], inside: Vec::new(), border: Vec::new(), right: 0 };
            self.at.insert((v, first), own);
            let mut next = 0;
            while let Some(&f) = sector.faces.get(next) {
                next += 1;
                for (a, b) in steps(&mesh.faces[f], true).into_iter().filter(|&(a, b)| a == v || b == v) {
                    if let Some([left, right]) = self.edges.get(&key(a, b)) {
                        sector.right += isize::from(f == *right) - isize::from(f == *left);
                        continue;
                    }
                    let (w, faces) = (a + b - v, mesh.faces_at(a, b));
                    let ends = if faces.len() == 1 { &mut sector.border } else { &mut sector.inside };
                    if !ends.contains(&w) {
                        ends.push(w);
                    }
                    for &g in faces.iter().filter(|&&g| g != f) {
                        if self.at.insert((v, g), own).is_none() {
                            sector.faces.push(g);
                        }
                    }
                }
            }
            self.sectors.push(sector);
        }
    }

    /// Say which sector goes on with the point that was there. It is the one on the right, so that borders of
    /// selections go on along the points they had, on the far side of the new faces for one that these belong to.
    fn number(&mut self) -> Result<(), String> {
        let mut of: BTreeMap<usize, Vec<usize>> = BTreeMap::new();
        self.sectors.iter().enumerate().for_each(|(k, sector)| of.entry(sector.of).or_default().push(k));
        let mut stays: BTreeSet<usize> = BTreeSet::new();
        for (&v, own) in &of {
            if own.iter().any(|k| stays.contains(k)) {
                continue;
            }
            // A point in the middle has to stay there.
            let middle = own.iter().any(|&k| self.image[k].is_some_and(|other| self.sectors[other].of == v));
            let may = own.iter().copied().filter(|&k| !middle || self.image[k] == Some(k));
            let first = may.max_by_key(|&k| (self.sectors[k].right, std::cmp::Reverse(k)));
            let first = first.ok_or_else(|| format!("goes along the middle at #{v}"))?;
            stays.extend([Some(first), self.image[first]].into_iter().flatten());
        }
        let count = self.session.co.len();
        let new = (0..self.sectors.len()).filter(|k| !stays.contains(k));
        new.enumerate().for_each(|(n, k)| self.sectors[k].point = count + n);
        Ok(())
    }

    /// The number of the point that a face has now in the place of one.
    fn point(&self, v: usize, face: usize) -> usize {
        self.at.get(&(v, face)).map_or(v, |&k| self.sectors[k].point)
    }

    /// Whether the line does not go straight on at a point.
    fn turns(&self, v: usize) -> bool {
        let mesh = &self.session.mesh;
        let ahead: Vec<usize> =
            mesh.neighbors[v].iter().copied().filter(|&w| self.edges.contains_key(&key(v, w))).collect();
        !ahead.iter().all(|&w| mesh.walk(w, v).0.get(2).is_some_and(|next| ahead.contains(next)))
    }

    /// The mesh with the new faces, and where the points of the line shall go.
    fn mesh(&self) -> Result<(Rebuilt, Vec<(usize, V3)>), String> {
        let session = self.session;
        let count = session.co.len();
        let one = |f: usize| session.faces[f].iter().map(|&v| self.point(v, f)).collect();
        let mut faces: Vec<Vec<usize>> = (0..session.faces.len()).map(one).collect();
        let mut faces_from: Vec<Option<usize>> = (0..faces.len()).map(Some).collect();
        // Where four edges of the line meet, their new faces leave one open in between, here step by step.
        let mut crossings: BTreeMap<usize, (usize, HashMap<usize, usize>)> = BTreeMap::new();
        for (&(a, b), &[left, right]) in &self.edges {
            let (a, b) = if steps(&session.faces[left], true).contains(&(a, b)) { (a, b) } else { (b, a) };
            let [al, ar, bl, br] = [(a, left), (a, right), (b, left), (b, right)].map(|(v, f)| self.point(v, f));
            faces.push(vec![bl, al, ar, br]);
            faces_from.push(Some(left));
            for (v, from, to) in [(a, ar, al), (b, bl, br)] {
                crossings.entry(v).or_insert_with(|| (left, HashMap::new())).1.insert(from, to);
            }
        }
        let crossed = |(v, (_, around)): &(&usize, &(usize, HashMap<usize, usize>))| {
            around.len() == 4 && !session.mesh.boundary[**v]
        };
        for (v, (left, around)) in crossings.iter().filter(crossed) {
            let first = self.point(*v, *left);
            let next = |p: &usize| around.get(p).copied().filter(|&p| p != first);
            faces.push(std::iter::successors(Some(first), next).take(4).collect());
            // On the other half it belongs to the image of the same face.
            let twin = session.twins[*v].filter(|twin| twin < v);
            let twin = twin.and_then(|twin| self.images[crossings.get(&twin)?.0]);
            faces_from.push(Some(twin.unwrap_or(*left)));
        }

        let goal: Vec<(usize, V3)> =
            self.sectors.iter().map(|sector| (sector.point, self.place(sector, &session.co))).collect();
        let (mut co, mut shape) = (session.co.clone(), session.shape.clone());
        for (sector, &(point, place)) in self.sectors.iter().zip(&goal).filter(|(_, goal)| goal.0 >= count) {
            // Sectors are numbered in this order.
            debug_assert_eq!(point, co.len());
            let at = session.co[sector.of];
            co.push(add(at, scale(sub(place, at), START)));
            shape.push(self.place(sector, &session.shape));
        }
        let image = |(k, sector): (usize, &Sector)| {
            let other = self.sectors[self.image[k]?].point;
            Some((sector.point, other)).filter(|(p, q)| *p >= count && p <= q)
        };
        let pairs = self.sectors.iter().enumerate().filter_map(image).collect();
        let mesh = Rebuilt { co, shape, faces, faces_from, points_to: (0..count).map(Some).collect(), pairs };
        let ends = |v: &usize| session.mesh.boundary[*v];
        let open = self.edges.keys().flat_map(|&(a, b)| [a, b]).filter(ends).count();
        let may: Vec<usize> =
            self.sectors.iter().filter(|sector| self.turns(sector.of)).map(|sector| sector.point).collect();
        check::widened(session, &mesh, open as isize, &may)?;
        Ok((mesh, goal))
    }

    /// Where the point of a sector goes: away from the line on both sides alike, so a turn of it stays as sharp as it
    /// is; along an open border it stays on that.
    fn place(&self, sector: &Sector, of: &[V3]) -> V3 {
        let mesh = &self.session.mesh;
        let at = of[sector.of];
        // Each edge counts as one, so wide cells go over into narrow ones evenly.
        let way = |&w: &usize| sub(along(mesh, of, (sector.of, w), SHARE, |_| 1.0), at);
        if let [w] = sector.border[..] {
            return add(at, way(&w));
        }
        if mesh.boundary[sector.of] {
            return at;
        }
        if sector.inside.is_empty() {
            let face = &mesh.faces[sector.faces[0]];
            let across: Vec<usize> =
                face.iter().copied().filter(|&w| !mesh.neighbors[sector.of].contains(&w) && w != sector.of).collect();
            let across = if across.is_empty() { face } else { &across };
            let mean = across.iter().fold(ZERO, |sum, &w| add(sum, scale(of[w], 1.0 / across.len() as f64)));
            return add(at, scale(sub(mean, at), SHARE));
        }
        let sum = sector.inside.iter().map(way).fold(ZERO, add);
        // As if the edges went out evenly: how long their sum is, and how long the way has to be to come as far from
        // both edges of the line as one straight across does.
        let turn = PI / mesh.neighbors[sector.of].len() as f64;
        let edges = sector.inside.len() as f64;
        let (sum_long, long) = ((edges * turn).sin() / turn.sin(), 1.0 / ((edges + 1.0) * turn).sin());
        add(at, scale(sum, long / sum_long))
    }
}

/// The edges of the line and of its image, with the faces to the left and right of each.
fn edges(session: &Session, line: &Strand, images: &[Option<usize>]) -> Result<BTreeMap<Edge, [usize; 2]>, String> {
    let mesh = &session.mesh;
    let (mut edges, mut own, mut alone) = (BTreeMap::new(), BTreeSet::new(), 0);
    for (a, b) in line.edges() {
        let &[one, other] = mesh.faces_at(a, b) else {
            return Err(match mesh.faces_at(a, b).len() {
                1 => format!("goes along the open border from #{a} to #{b}, with no face on the other side of it"),
                count => format!("goes along the edge from #{a} to #{b}, which has {count} faces"),
            });
        };
        if !own.insert(key(a, b)) {
            return Err(format!("goes twice along the edge from #{a} to #{b}"));
        }
        let sides = if steps(&mesh.faces[one], true).contains(&(a, b)) { [one, other] } else { [other, one] };
        edges.entry(key(a, b)).or_insert(sides);
        match image(session, (a, b)).zip(images[one].zip(images[other])) {
            Some((edge, _)) if edge == key(a, b) && session.twins[a] == Some(a) => {
                return Err(format!(
                    "goes along the middle from #{a} to #{b}, and a row there would leave no line in the middle; take \
                     a line beside it"
                ));
            }
            Some((edge, faces)) => {
                let faces = if sides[0] == one { [faces.0, faces.1] } else { [faces.1, faces.0] };
                edges.entry(edge).or_insert(faces);
            }
            None => alone += 1,
        }
    }
    if session.mirror.is_some() && alone > 0 && alone < own.len() {
        return Err("goes along faces that are only in part the same on both halves".into());
    }
    Ok(edges)
}

/// The image of an edge on the other half of a mirrored mesh.
fn image(session: &Session, (a, b): Edge) -> Option<Edge> {
    let edge = key(session.twins[a]?, session.twins[b]?);
    Some(edge).filter(|&(a, b)| !session.mesh.faces_at(a, b).is_empty())
}
