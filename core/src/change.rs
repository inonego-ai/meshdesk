//! The ways to change the mesh. Each of them leaves locked selections alone and carries moves of points to the other
//! half of a mirrored mesh.
//!
//! | Way | In | Out |
//! |---|---|---|
//! | `change` | a place for every point | nothing |
//! | `reshape` | the same, and the shape and source that points are kept on | nothing |
//! | `rebuild` | `Rebuilt` | what is lost |
//! | `stand` | how to set the source elsewhere | nothing |
//! | `set_place` | a name of a section, and where it is or that it goes | nothing |
//! | `set_region` | a selection for a name, or none | what is lost with the one before |
//! | `set_locks`, `set_setting`, `set_point_setting`, `set_note` | names and values | nothing |
//!
//! Named places on the mesh go along: they stay where they are while points only slide (`change`) or faces are made
//! anew (`rebuild`), and go with the surface when its shape changes (`reshape`).
//!
//! They all work on an `Edit` in memory. `commit` writes what came of them as one step, which one `undo` takes back,
//! and tells which faults there are more of than before all of them. What faces are like in between does not matter.
//! Until then the folder is as it was, whatever fails. What cannot be done is an error and changes nothing in the
//! `Edit` either. What was done, but with a loss, is told; a selection that only became smaller is not, as it holds
//! what is left of it.

use std::collections::{BTreeSet, HashSet};
use std::fmt::{Display, Formatter, Result as Written};
use std::ops::Deref;

use serde_json::{Value, json};

use crate::faces::{Faults, Joints, Worse, paired, turned};
use crate::folder::{Contents, Folder, Hold, Step, usable};
use crate::matrix::times;
use crate::mesh::{Edge, Mesh, key, steps};
use crate::npz::points;
use crate::pose::Pose;
use crate::renumber::{Numbers, Renumbering};
use crate::session::{Body, Mirror, Origins, POINTS, Place, Region, Session};
use crate::session::{finite, ids, known, put_faces, put_regions, written_place};
use crate::surface::Surface;
use crate::vec3::*;

/// Points closer than this are at the same place.
const SAME: f64 = 1e-9;

/// A mesh with other faces. Points and faces that stay need not keep their numbers.
pub struct Rebuilt {
    pub co: Vec<V3>,
    /// Where each point is on the shape that points are kept on.
    pub shape: Vec<V3>,
    pub faces: Vec<Vec<usize>>,
    /// For each face the one from before that it was made of; it belongs to the same selections. None for one made
    /// where there was none; it belongs to no selection.
    pub faces_from: Vec<Option<usize>>,
    /// For each point from before its number now, or None when it is gone.
    pub points_to: Vec<Option<usize>>,
    /// On a mirrored mesh, which of the points made anew are each other's image; one in the middle is its own. Points
    /// from before keep their twins and are not named here.
    pub pairs: Vec<(usize, usize)>,
}

/// What came of a step that was written.
pub struct Committed {
    /// The state it came to.
    pub session: Session,
    /// Faults there are more of than before. Each prints as one line.
    pub worse: Vec<Worse>,
}

/// Something that did not come along. Prints as one line.
pub enum Lost {
    /// A selection of which no point and no face is left. What was kept about it went with it.
    Name { name: String },
    /// The lock of a selection that was replaced or dropped.
    Lock { name: String },
    /// The rim of a selection no longer holds together; its points are still selected.
    Rim { name: String },
    /// Some of the points that a section of the program kept about a selection.
    Kept { section: String, region: String, name: String, count: usize },
    /// What a section of the program kept about a selection that was replaced or dropped.
    Setting { section: String, region: String, name: String },
    /// Edges that were marked as seams.
    Seams { count: usize },
    /// A named place of a section whose surface is gone.
    Place { section: String, name: String },
}

impl Display for Lost {
    fn fmt(&self, to: &mut Formatter) -> Written {
        match self {
            Lost::Name { name } => write!(to, "lost: the name {name}: none of its points and faces are left"),
            Lost::Lock { name } => write!(to, "lost: the lock of {name}"),
            Lost::Rim { name } => write!(to, "lost: the rim of {name} no longer holds together; select it again"),
            Lost::Kept { section, region, name, count } => {
                write!(to, "lost: {count} of the points that {section} kept as {name} of {region}")
            }
            Lost::Setting { section, region, name } => write!(to, "lost: what {section} kept as {name} of {region}"),
            Lost::Seams { count } => write!(to, "lost: {count} seam edges"),
            Lost::Place { section, name } => {
                write!(to, "lost: the place {name} of {section}: there is no face near it any more")
            }
        }
    }
}

/// Points of one half carried to the other: where both of a pair moved they meet in the middle.
fn mirrored(
    mirror: &Mirror,
    twins: &[Option<usize>],
    locked: &[bool],
    moved: impl Fn(usize) -> bool,
    co: &[V3],
) -> Vec<V3> {
    let mut out = co.to_vec();
    for v in (0..co.len()).filter(|&v| moved(v)) {
        match twins[v] {
            Some(w) if locked[w] => {}
            Some(w) if moved(w) => out[v] = scale(add(co[v], mirror.flip(co[w])), 0.5),
            Some(w) => out[w] = mirror.flip(co[v]),
            None => {}
        }
    }
    out
}

/// A named place of the mesh while its faces change.
struct Station {
    section: String,
    name: String,
    /// Where it is, and where the mesh looks there.
    at: V3,
    normal: V3,
    way: Option<V3>,
}

/// Whether a point is no longer where it was.
fn away(from: &[V3], co: &[V3], v: usize) -> bool {
    distance(co[v], from[v]) > SAME
}

/// A state on its way to the next one. The folder is held for it, so others that want to change something wait.
pub struct Edit {
    session: Session,
    /// As it was read.
    read: Contents,
    /// Where the points were then, if they moved.
    before: Option<Vec<V3>>,
    /// The mesh there was then and how the numbers changed since, if it is another one.
    other: Option<(Mesh, Numbers)>,
    hold: Hold,
}

impl Deref for Edit {
    type Target = Session;

    fn deref(&self) -> &Session {
        &self.session
    }
}

impl Session {
    /// Read the folder to change it, after whoever changes it now.
    pub fn edit(folder: &str) -> Result<Edit, String> {
        let folder = Folder::new(folder);
        let hold = folder.hold()?;
        let session = Session::now(folder)?;
        Ok(Edit { read: session.state.clone(), session, before: None, other: None, hold })
    }

    /// Carry the moves of points to the other half of a mirrored mesh. A locked twin stays where it is.
    pub fn mirrored(&self, co: Vec<V3>) -> Vec<V3> {
        match &self.mirror {
            Some(mirror) => mirrored(mirror, &self.twins, &self.locked, |v| away(&self.co, &co, v), &co),
            None => co,
        }
    }

    /// The same, but points that are already where they belong keep their place to the last digit.
    fn evened(
        &self,
        twins: &[Option<usize>],
        locked: &[bool],
        moved: impl Fn(usize) -> bool,
        co: &[V3],
    ) -> Vec<V3> {
        let Some(mirror) = &self.mirror else { return co.to_vec() };
        let even = mirrored(mirror, twins, locked, moved, co);
        co.iter().zip(even).map(|(&at, even)| if distance(at, even) > SAME { even } else { at }).collect()
    }

    fn refuse_locked(&self, touched: impl Fn(usize) -> bool) -> Result<(), String> {
        let points: Vec<usize> = (0..self.co.len()).filter(|&v| self.locked[v] && touched(v)).collect();
        if points.is_empty() {
            return Ok(());
        }
        let names = self.locks_on(|v| self.locked[v] && touched(v)).join(", ");
        let shown = &points[..points.len().min(8)];
        Err(format!(
            "nothing was changed: it would change {} points locked by {names}, such as {shown:?}; \
             meshdesk unlock opens them",
            points.len()
        ))
    }

    /// The points as they will be, moved ones on both halves and locked ones exactly where they were.
    fn moved(&self, co: Vec<V3>) -> Result<Vec<V3>, String> {
        if co.len() != self.co.len() {
            return Err(format!("the mesh has {} points, but {} were given", self.co.len(), co.len()));
        }
        finite(&co)?;
        self.refuse_locked(|v| away(&self.co, &co, v))?;
        let mut co = self.evened(&self.twins, &self.locked, |v| away(&self.co, &co, v), &co);
        (0..co.len()).filter(|&v| self.locked[v]).for_each(|v| co[v] = self.co[v]);
        Ok(co)
    }

    /// Refuses to touch what is locked: its points keep their place, and the edges and faces between them stay. Where
    /// there was no face between them, one may be made.
    fn keeps_locked(
        &self,
        faces: &[Vec<usize>],
        points_from: &[Option<usize>],
        to: &Renumbering,
        co: &[V3],
    ) -> Result<(), String> {
        let moved = |v: usize| to.points[v].is_none_or(|w| distance(co[w], self.co[v]) > SAME);
        let mut touched: Vec<bool> = (0..self.co.len()).map(|v| self.locked[v] && moved(v)).collect();
        for &(a, b) in self.mesh.edges.iter().filter(|&&(a, b)| self.locked[a] && self.locked[b]) {
            let stays = |(a, b): (usize, usize)| !to.mesh.faces_at(a, b).is_empty();
            if !to.points[a].zip(to.points[b]).is_some_and(stays) {
                (touched[a], touched[b]) = (true, true);
            }
        }
        // Faces with all corners locked, by the numbers from before.
        let locked = |face: &Vec<usize>| face.iter().all(|&v| self.locked[v]);
        let before = self.faces.iter().filter(|face| locked(face));
        let before: HashSet<Vec<usize>> = before.map(|face| turned(face)).collect();
        let now = faces.iter().filter_map(|face| face.iter().map(|&w| points_from[w]).collect::<Option<Vec<usize>>>());
        let now: HashSet<Vec<usize>> = now.filter(locked).map(|face| turned(&face)).collect();
        before.difference(&now).flatten().for_each(|&v| touched[v] = true);
        self.refuse_locked(|v| touched[v])
    }

    /// Refuses faces that are not joined as those of a surface are, except where they already were not.
    fn keeps_joined(&self, faces: &[Vec<usize>], to: &Renumbering) -> Result<(), String> {
        let (old, new) = (Joints::new(&self.faces), Joints::new(faces));
        let runs = |edges: &[Edge]| -> HashSet<Edge> {
            let runs = edges.iter().filter_map(|&(a, b)| to.run(&[a, b], false));
            runs.flat_map(|run| steps(&run, false)).map(|(a, b)| key(a, b)).collect()
        };
        let (crowded, against) = (runs(&old.crowded), runs(&old.against));
        if let Some(edge) = new.crowded.iter().find(|edge| !crowded.contains(edge)) {
            return Err(format!("nothing was changed: the edge {edge:?} would have more than two faces"));
        }
        if let Some(edge) = new.against.iter().find(|edge| !crowded.contains(edge) && !against.contains(edge)) {
            return Err(format!("nothing was changed: the two faces at the edge {edge:?} would look opposite ways"));
        }
        let loose = |mesh: &Mesh, v: usize| mesh.faces_of[v].is_empty();
        let old = (0..self.co.len()).filter(|&v| loose(&self.mesh, v));
        let old: HashSet<usize> = old.filter_map(|v| to.points[v]).collect();
        match (0..to.mesh.count).find(|w| loose(to.mesh, *w) && !old.contains(w)) {
            Some(point) => Err(format!("nothing was changed: the point {point} would have no face")),
            None => Ok(()),
        }
    }

    /// Refuses faces that no longer are the same on both halves of a mirrored mesh. Faces cannot be carried over as
    /// moves of points are: only the caller knows which of them belong to one change. Where the halves differed before,
    /// they may go on to differ.
    fn keeps_even(
        &self, faces: &[Vec<usize>], from: &[Option<usize>], twins: &[Option<usize>],
    ) -> Result<(), String> {
        if self.mirror.is_none() {
            return Ok(());
        }
        let (before, after) = (paired(&self.faces, &self.twins), paired(faces, twins));
        let lost: Vec<usize> = (0..faces.len()).filter(|&f| from[f].is_some_and(|f| before[f]) && !after[f]).collect();
        let Some(face) = lost.first().map(|&f| &faces[f]) else { return Ok(()) };
        Err(format!(
            "nothing was changed: {} faces, such as {face:?}, would have no twin on the other half; change both halves \
             alike",
            lost.len()
        ))
    }

    /// Pairs that stay whole stay pairs, and those that the caller made come to them.
    fn new_twins(
        &self,
        from: &[Option<usize>],
        to: &[Option<usize>],
        pairs: &[(usize, usize)],
    ) -> Result<Vec<Option<usize>>, String> {
        if self.mirror.is_none() {
            return Ok(vec![None; from.len()]);
        }
        let kept = |v: usize| to[self.twins[v]?];
        let mut twins: Vec<Option<usize>> = from.iter().map(|from| from.and_then(kept)).collect();
        // Both of a pair have to see each other.
        let seen = twins.clone();
        twins.iter_mut().enumerate().for_each(|(v, twin)| *twin = twin.filter(|&w| seen[w] == Some(v)));
        for &(a, b) in pairs {
            if from[a].is_some() || from[b].is_some() || twins[a].is_some() || twins[b].is_some() {
                return Err(format!("nothing was changed: {a} and {b} cannot be a new pair; one is not new"));
            }
            (twins[a], twins[b]) = (Some(b), Some(a));
        }
        Ok(twins)
    }
}

impl Edit {
    /// Write what was changed as one step; `did` says in words what it was. Nothing is written when all is as it was.
    pub fn commit(self, did: &str) -> Result<Committed, String> {
        let worse = self.worse();
        let Edit { mut session, read, other, hold, .. } = self;
        if let Some(step) = Step::between(&read, &session.state, other.map(|(_, numbers)| numbers)) {
            session.book = session.folder.advance(&hold, &session.state, &session.book, did, step)?;
        }
        Ok(Committed { session, worse })
    }

    /// The faults there are more of than when the mesh was read.
    fn worse(&self) -> Vec<Worse> {
        let Some(co) = &self.before else { return Vec::new() };
        let faults = |mesh: &Mesh, co: &[V3]| Faults::new(mesh, co, &vec![true; mesh.count]);
        let now = faults(&self.mesh, &self.co);
        let Some((mesh, numbers)) = &self.other else { return now.risen(&faults(&self.mesh, co), Some) };
        let mut worse = now.risen(&faults(mesh, co), |v| numbers.points[v]);
        let odd = |faces: &[Vec<usize>]| faces.iter().filter(|face| face.len() != 4).count();
        worse.extend(Worse::than("faces that are not quads", odd(&mesh.faces), odd(&self.faces), String::new()));
        worse
    }

    // ------------------------------------------------------------ the mesh

    fn place(&mut self, co: Vec<V3>) {
        self.session.state.arrays.put("co", points(&co));
        let before = std::mem::replace(&mut self.session.co, co);
        self.before.get_or_insert(before);
    }

    /// Where the named places of the mesh are.
    fn stations(&self) -> Vec<Station> {
        let station = |(section, name, Place { spot, way }): (String, String, Place)| {
            Station { section, name, at: spot.of(&self.co), normal: spot.normal(&self.co), way }
        };
        self.all_places(Body::Mesh).into_iter().map(station).collect()
    }

    /// Where a section keeps its places on one of the surfaces.
    fn places_of(&mut self, section: &str, body: Body) -> &mut Value {
        &mut self.session.state.meta["places"][section][body.name()]
    }

    /// Put named places back on the mesh as it is now, each no further from where it was than `reach`. Returns those
    /// that find no face there; they go.
    fn settle(&mut self, stations: Vec<Station>, reach: f64) -> Vec<Lost> {
        if self.faces.is_empty() {
            return stations.into_iter().map(|Station { section, name, .. }| Lost::Place { section, name }).collect();
        }
        if stations.is_empty() {
            return Vec::new();
        }
        let cell = median(&self.mesh.cell_size(&self.co));
        let surface = Surface::new(&self.co, self.triangles_of(Body::Mesh).into_iter(), 2.0 * cell);
        let mut lost = Vec::new();
        for Station { section, name, at, normal, way } in stations {
            let hit = surface.hit(at, normal);
            let places = self.places_of(&section, Body::Mesh);
            if hit.distance <= reach * cell {
                places[&name] = written_place(&Place { spot: hit.spot, way });
            } else {
                drop(places.as_object_mut().and_then(|places| places.shift_remove(&name)));
                lost.push(Lost::Place { section, name });
            }
        }
        lost
    }

    /// Move points.
    pub fn change(&mut self, co: Vec<V3>) -> Result<(), String> {
        let co = self.moved(co)?;
        let stations = self.stations();
        self.place(co);
        // The shape stays, and a place is always on a face, so the nearest one will do and none is lost.
        self.settle(stations, f64::INFINITY);
        Ok(())
    }

    /// Set the source elsewhere as it is. How far it went since it was opened is kept, so that `save` can bring what
    /// was made from it to where it stood.
    pub fn stand(&mut self, pose: &Pose) -> Result<(), String> {
        let source = self.points_of(Body::Source)?;
        let co: Vec<V3> = source.iter().map(|&p| pose.at(p)).collect();
        finite(&co)?;
        self.put_source(co);
        // Who looked at it from one side did so from the same side of it.
        for (section, name, place) in self.all_places(Body::Source) {
            let way = place.way.map(|way| times(&pose.turn, way));
            self.places_of(&section, Body::Source)[&name] = written_place(&Place { way, ..place });
        }
        self.session.stood = self.stood.then(pose);
        self.session.state.meta["stood"] = self.stood.written();
        Ok(())
    }

    fn put_source(&mut self, co: Vec<V3>) {
        self.session.state.arrays.put("src_co", points(&co));
        if let Some(source) = &mut self.session.source {
            source.co = co;
        }
    }

    /// Move points together with the shape and the source that they are kept on, given where the points of these are
    /// now. A mesh with a source has to get it.
    pub fn reshape(&mut self, co: Vec<V3>, shape: Vec<V3>, source: Option<Vec<V3>>) -> Result<(), String> {
        if shape.len() != self.co.len() {
            return Err(format!("the mesh has {} points, but the shape {}", self.co.len(), shape.len()));
        }
        let counts = [self.source.as_ref().map(|source| source.co.len()), source.as_ref().map(Vec::len)];
        if counts[0] != counts[1] {
            return Err("the points of the source that were given are not those that the mesh is kept on".into());
        }
        finite(&shape)?;
        source.as_ref().map_or(Ok(()), |source| finite(source))?;
        let co = self.moved(co)?;
        let shape = self.evened(&self.twins, &vec![false; shape.len()], |v| away(&self.shape, &shape, v), &shape);
        self.session.state.arrays.put("shape", points(&shape));
        self.session.shape = shape;
        if let Some(source) = source {
            self.put_source(source);
        }
        self.place(co);
        Ok(())
    }

    /// Put other faces in the place of all. Selections, seams and what is kept about them get the new numbers.
    pub fn rebuild(&mut self, new: Rebuilt) -> Result<Vec<Lost>, String> {
        let Rebuilt { co, shape, faces, faces_from, points_to, pairs } = new;
        let count = co.len();
        if [shape.len(), points_to.len(), faces_from.len()] != [count, self.co.len(), faces.len()] {
            return Err("the numbers of the new points and faces do not fit together".into());
        }
        known("point", points_to.iter().flatten().chain(faces.iter().flatten()), count)?;
        known("point", pairs.iter().flat_map(|(a, b)| [a, b]), count)?;
        known("face", faces_from.iter().flatten(), self.faces.len())?;
        finite(&co)?;
        finite(&shape)?;
        let bent = |face: &&Vec<usize>| face.len() < 3 || face.iter().collect::<HashSet<_>>().len() < face.len();
        if let Some(face) = faces.iter().find(bent) {
            return Err(format!("nothing was changed: {face:?} would not be a face"));
        }

        let mesh = Mesh::new(faces.clone(), count);
        let mut becomes = vec![Vec::new(); self.faces.len()];
        faces_from.iter().enumerate().filter_map(|(f, from)| Some((f, (*from)?))).for_each(|(f, from)| {
            becomes[from].push(f);
        });
        let to = Renumbering::new(&points_to, becomes, &mesh);
        let mut points_from = vec![None; count];
        for (v, to) in points_to.iter().enumerate().rev() {
            // Of points that became one, a locked one gives it its place.
            if let Some(w) = *to
                && !points_from[w].is_some_and(|other: usize| self.locked[other] && !self.locked[v])
            {
                points_from[w] = Some(v);
            }
        }
        self.keeps_locked(&faces, &points_from, &to, &co)?;
        self.keeps_joined(&faces, &to)?;
        let twins = self.new_twins(&points_from, &points_to, &pairs)?;
        self.keeps_even(&faces, &faces_from, &twins)?;

        // Points made anew count as moved, wherever they are.
        let moved = |old: &[V3], new: &[V3], w: usize| points_from[w].is_none_or(|v| distance(new[w], old[v]) > SAME);
        let locked: Vec<bool> = points_from.iter().map(|from| from.is_some_and(|v| self.locked[v])).collect();
        let mut co = self.evened(&twins, &locked, |w| moved(&self.co, &co, w), &co);
        let shape = self.evened(&twins, &vec![false; count], |w| moved(&self.shape, &shape, w), &shape);
        for (w, from) in points_from.iter().enumerate().filter(|&(w, _)| locked[w]) {
            co[w] = from.map_or(co[w], |v| self.co[v]);
        }
        let opened: Vec<V3> = (0..count).map(|w| points_from[w].map_or(shape[w], |v| self.opened[v])).collect();

        let mut meta = self.state.meta.clone();
        let mut lost = self.renumber(&mut meta, &to);

        let (mut seams, mut cut) = (BTreeSet::<Edge>::new(), 0);
        for &(a, b) in &self.origins.seams {
            match to.run(&[a, b], false) {
                Some(run) => seams.extend(steps(&run, false).into_iter().map(|(a, b)| key(a, b))),
                // An edge that shrank to a point takes its seam along.
                None if points_to[a].is_some() && points_to[a] == points_to[b] => {}
                None => cut += 1,
            }
        }
        if cut > 0 {
            lost.push(Lost::Seams { count: cut });
        }
        let origins = Origins {
            points: points_from.iter().map(|from| from.and_then(|v| self.origins.points[v])).collect(),
            images: points_from.iter().map(|from| from.is_some_and(|v| self.origins.images[v])).collect(),
            faces: faces_from.iter().map(|&f| self.origins.faces[f?]).collect(),
            seams: seams.into_iter().collect(),
        };

        let mut arrays = self.state.arrays.clone();
        for (name, array) in [("opened", &opened), ("shape", &shape), ("co", &co)] {
            arrays.put(name, points(array));
        }
        put_faces(&mut arrays, &faces, &twins, &origins);
        let stations = self.stations();
        for places in meta["places"].as_object_mut().into_iter().flatten().filter_map(|(_, own)| own.as_object_mut()) {
            places.shift_remove(Body::Mesh.name());
        }
        let next = Session::read(self.folder.clone(), self.book.clone(), Contents { arrays, meta })?;
        let before = std::mem::replace(&mut self.session, next);
        lost.extend(self.settle(stations, 1.0));
        self.before.get_or_insert(before.co);
        let numbers = Numbers { points: points_to, faces: faces_from, count };
        self.other = Some(match self.other.take() {
            Some((mesh, earlier)) => (mesh, earlier.then(numbers)),
            None => (before.mesh, numbers),
        });
        Ok(lost)
    }

    /// Give every selection and all that is kept about it the new numbers.
    fn renumber(&self, meta: &mut Value, to: &Renumbering) -> Vec<Lost> {
        let (mut named, mut lost) = (Vec::new(), Vec::new());
        for (name, region) in self.regions() {
            let (region, broken) = to.region(&region);
            if region.is_empty() {
                lost.push(Lost::Name { name });
                continue;
            }
            if broken {
                lost.push(Lost::Rim { name: name.clone() });
            }
            named.push((name, region));
        }
        for (section, kept) in meta["kept"].as_object_mut().into_iter().flatten() {
            let Some(kept) = kept.as_object_mut() else { continue };
            kept.retain(|region, _| named.iter().any(|(name, _)| name == region));
            for (region, settings) in kept {
                for (name, value) in settings.as_object_mut().into_iter().flatten() {
                    let Some(points) = value.get(POINTS).map(ids) else { continue };
                    let count = points.iter().filter(|&&v| to.points[v].is_none()).count();
                    *value = json!({POINTS: to.points(&points)});
                    if count > 0 {
                        let [section, region, name] = [section, region, name].map(String::clone);
                        lost.push(Lost::Kept { section, region, name, count });
                    }
                }
            }
        }
        put_regions(meta, named);
        lost
    }

    // ------------------------------------------------------------ names and settings

    /// Name a place on the mesh or on the source, or drop the name. Each section of the program has names of its own.
    pub fn set_place(&mut self, section: &str, body: Body, name: &str, place: Option<Place>) -> Result<(), String> {
        usable(name)?;
        let count = self.points_of(body)?.len();
        let places = self.places_of(section, body);
        match place {
            Some(place) => {
                known("point", &place.spot.corners, count)?;
                finite(&[place.spot.parts, place.way.unwrap_or(ZERO)])?;
                places[name] = written_place(&place);
            }
            None => drop(places.as_object_mut().and_then(|places| places.shift_remove(name))),
        }
        Ok(())
    }

    /// Keep something about the whole mesh.
    pub fn set_note(&mut self, section: &str, name: &str, value: Value) {
        self.session.state.meta["notes"][section][name] = value;
    }

    /// Name a selection, or drop the name. What was kept about an earlier one of that name goes, and so does its
    /// lock.
    pub fn set_region(&mut self, name: &str, region: Option<&Region>) -> Result<Vec<Lost>, String> {
        usable(name)?;
        match region {
            None => drop(self.region(name)?),
            Some(region) => region.fits(&self.mesh)?,
        }
        let mut lost = Vec::new();
        if self.region(name).is_ok_and(|before| before.locked) && !region.is_some_and(|region| region.locked) {
            lost.push(Lost::Lock { name: name.into() });
        }
        let meta = &mut self.session.state.meta;
        for (section, kept) in meta["kept"].as_object_mut().into_iter().flatten() {
            let settings = kept.as_object_mut().and_then(|kept| kept.shift_remove(name));
            let settings = settings.iter().filter_map(Value::as_object).flatten();
            lost.extend(settings.filter(|(_, value)| **value != false).map(|(setting, _)| {
                Lost::Setting { section: section.clone(), region: name.into(), name: setting.clone() }
            }));
        }
        if let Some(regions) = meta["regions"].as_object_mut() {
            match region {
                Some(region) => drop(regions.insert(name.into(), region.written())),
                None => drop(regions.shift_remove(name)),
            }
        }
        self.session.find_held();
        Ok(lost)
    }

    /// Lock selections or open them again.
    pub fn set_locks(&mut self, names: &[&str], locked: bool) -> Result<(), String> {
        names.iter().try_for_each(|name| self.region(name).map(drop))?;
        for name in names {
            self.session.state.meta["regions"][name]["locked"] = locked.into();
        }
        self.session.find_held();
        Ok(())
    }

    /// Keep something about a selection.
    pub fn set_setting(&mut self, section: &str, region: &str, name: &str, value: Value) -> Result<(), String> {
        self.region(region)?;
        self.session.state.meta["kept"][section][region][name] = value;
        Ok(())
    }

    /// Keep points about a selection. Their numbers are renewed when the faces change.
    pub fn set_point_setting(
        &mut self, section: &str, region: &str, name: &str, points: &[usize],
    ) -> Result<(), String> {
        known("point", points, self.mesh.count)?;
        self.set_setting(section, region, name, json!({POINTS: points}))
    }
}
