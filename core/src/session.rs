//! The working folder that all commands share: the mesh as it is now and where its points were when it was opened,
//! named selections and what is kept about them, named places, marks to draw, how pictures were drawn and the history
//! of changes.
//!
//! A command reads a selection by name, changes the mesh in one of the ways in change.rs (so that locks hold and `undo`
//! works) and, to show where it sees a problem, writes marks that `view` draws without knowing the command.
//!
//! A `Session` is one state of the mesh, read in one go. It never changes and keeps nobody waiting. What changes is an
//! `Edit` (change.rs), which becomes the next state all at once or not at all. Who waits for whom is in folder.rs.

use std::path::PathBuf;

use serde_json::{Value, json};

use crate::camera::Camera;
use crate::folder::{Book, Contents, Entry, Folder};
use crate::mesh::{Edge, Mesh, steps};
use crate::npz::{Archive, integers, points};
use crate::pose::Pose;
use crate::surface::{Spot, Surface, triangles};
use crate::vec3::*;

pub type Color = [u8; 3];

/// The selection made from the vertex group of that name in the file. It starts out locked.
pub const PIN: &str = "pin";
/// Settings hold point numbers as `{"points": [...]}`, so that they can be told from other numbers.
pub(crate) const POINTS: &str = "points";

/// What to paint on one state of the points.
#[derive(Default)]
pub struct Marks {
    pub edges: Vec<(usize, usize, Color)>,
    pub dots: Vec<(usize, Color)>,
    /// Places anywhere, each with the words to write beside it.
    pub places: Vec<(V3, String, Color)>,
    /// Lines from place to place.
    pub lines: Vec<(Vec<V3>, Color)>,
    /// Small dots anywhere, many of which show how far something reaches.
    pub specks: Vec<(V3, Color)>,
}

/// The two surfaces a session has.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Body {
    Mesh,
    Source,
}

impl Body {
    pub fn name(self) -> &'static str {
        match self {
            Body::Mesh => "mesh",
            Body::Source => "source",
        }
    }
}

/// A place that was picked.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Place {
    pub spot: Spot,
    /// Which way one looked when it was picked, or None for a point of the mesh given by its number.
    pub way: Option<V3>,
}

/// How a picture was drawn: the camera, and beside each other from the left what it shows.
pub struct Drawn {
    pub camera: Camera,
    pub panes: Vec<Pane>,
}

pub struct Pane {
    /// Pixels from the left side of the picture.
    pub left: usize,
    pub body: Body,
    /// The `digest` of the points as they were drawn.
    pub of: String,
}

pub struct Mirror {
    pub axis: usize,
    pub origin: f64,
}

impl Mirror {
    pub fn flip(&self, mut p: V3) -> V3 {
        p[self.axis] = 2.0 * self.origin - p[self.axis];
        p
    }

    /// The points that are each other's mirror image, no further from it than the tolerance; one in the middle is its
    /// own. Where several could be, the nearest two are, so that no point is the image of two.
    pub fn twins(&self, co: &[V3], tolerance: f64) -> Vec<Option<usize>> {
        let tolerance = tolerance.max(1e-12);
        let cell = |p: V3| p.map(|x| (x / tolerance).floor() as i64);
        let mut grid = std::collections::HashMap::<_, Vec<usize>>::new();
        co.iter().enumerate().for_each(|(v, &p)| grid.entry(cell(p)).or_default().push(v));
        let mut found = Vec::new();
        for (v, &p) in co.iter().enumerate() {
            let p = self.flip(p);
            let [x, y, z] = cell(p);
            let near = (0..27).filter_map(|i| grid.get(&[x + i % 3 - 1, y + i / 3 % 3 - 1, z + i / 9 - 1])).flatten();
            let near = near.filter(|&&w| w >= v).map(|&w| (distance(p, co[w]), v, w));
            found.extend(near.filter(|found| found.0 <= tolerance));
        }
        found.sort_by(|a, b| a.0.total_cmp(&b.0).then((a.1, a.2).cmp(&(b.1, b.2))));
        let mut twins = vec![None; co.len()];
        for (_, v, w) in found {
            if twins[v].is_none() && twins[w].is_none() {
                (twins[v], twins[w]) = (Some(w), Some(v));
            }
        }
        twins
    }
}

/// What was taken back.
#[must_use]
pub struct Undone {
    pub did: String,
    /// How many steps can still be taken back.
    pub left: usize,
}

/// A named part of the mesh.
#[derive(Default, Clone, PartialEq)]
pub struct Region {
    /// The points along an opening, in order.
    pub rim: Vec<usize>,
    pub closed: bool,
    /// Where the separate lines of a rim meet.
    pub joints: Vec<usize>,
    pub points: Vec<usize>,
    pub faces: Vec<usize>,
    /// Those of the faces that lie on the second side of the rim.
    pub other_side: Vec<usize>,
    /// Whether commands have to leave it as it is.
    pub locked: bool,
}

impl Region {
    pub(crate) fn read(found: &Value) -> Region {
        let flag = |name: &str| found[name].as_bool().unwrap_or(false);
        Region {
            rim: ids(&found["rim"]),
            closed: flag("closed"),
            joints: ids(&found["joints"]),
            points: ids(&found["points"]),
            faces: ids(&found["faces"]),
            other_side: ids(&found["other_side"]),
            locked: flag("locked"),
        }
    }

    pub(crate) fn written(&self) -> Value {
        json!({"rim": self.rim, "closed": self.closed, "joints": self.joints, "points": self.points,
               "faces": self.faces, "other_side": self.other_side, "locked": self.locked})
    }

    pub(crate) fn is_empty(&self) -> bool {
        self.faces.is_empty() && self.points.is_empty() && self.rim.is_empty()
    }

    /// Refuses one with points or faces that the mesh does not have.
    pub(crate) fn fits(&self, mesh: &Mesh) -> Result<(), String> {
        known("point", [&self.rim, &self.joints, &self.points].into_iter().flatten(), mesh.count)?;
        known("face", self.faces.iter().chain(&self.other_side), mesh.faces.len())
    }

    /// All its points: those named, those of the rim and the corners of its faces.
    pub fn covers(&self, mesh: &Mesh) -> Vec<bool> {
        let mut out = vec![false; mesh.count];
        let corners = self.faces.iter().flat_map(|&f| &mesh.faces[f]);
        corners.chain(&self.points).chain(&self.rim).for_each(|&v| out[v] = true);
        out
    }
}

/// The points and triangles of a surface.
pub type Triangles = (Vec<V3>, Vec<[usize; 3]>);

/// The model the mesh was made from.
#[derive(Clone)]
pub struct Source {
    pub co: Vec<V3>,
    pub triangles: Vec<[usize; 3]>,
    /// How many of the triangles, from the first, are the largest connected piece of each object that it was read from.
    /// Points are kept on these; loose pieces attract nothing.
    pub main: usize,
}

impl Source {
    pub fn main(&self) -> &[[usize; 3]] {
        &self.triangles[..self.main]
    }
}

/// What a new session is made from.
pub struct Opened {
    pub co: Vec<V3>,
    pub faces: Vec<Vec<usize>>,
    pub twins: Vec<Option<usize>>,
    pub source: Option<Source>,
    /// Which point and face of the file each one is.
    pub origins: Origins,
    pub pinned: Vec<usize>,
    /// Kept as it is; `mirror` ("x", "y", "z" or null) and `origin` are read by all sections. The entries `regions`,
    /// `kept`, `notes`, `places` and `stood` are made here.
    pub meta: Value,
}

/// Where the points and faces come from, so that `save` can carry over what the file keeps about them.
#[derive(Clone)]
pub struct Origins {
    /// The point of the file, or None for one made since.
    pub points: Vec<Option<usize>>,
    /// Whether it is the mirror image of that point.
    pub images: Vec<bool>,
    /// The face of the file, or None for one made since that is made of none.
    pub faces: Vec<Option<usize>>,
    pub seams: Vec<Edge>,
}

/// One state of the mesh with its names and settings.
pub struct Session {
    pub(crate) folder: Folder,
    /// What led to it.
    pub(crate) book: Book,
    pub(crate) state: Contents,
    pub mesh: Mesh,
    /// The faces wound as they are stored; in `mesh` they are wound alike.
    pub faces: Vec<Vec<usize>>,
    /// Where the points were when the mesh was opened; one made since, where it was put on the shape.
    pub opened: Vec<V3>,
    /// The shape that points are kept on where there is no source: the mesh as it was opened, until a command changes
    /// the shape itself.
    pub shape: Vec<V3>,
    pub co: Vec<V3>,
    pub source: Option<Source>,
    /// How the source was set elsewhere since it was opened.
    pub stood: Pose,
    pub origins: Origins,
    pub mirror: Option<Mirror>,
    /// For each point the one at its mirrored place.
    pub twins: Vec<Option<usize>>,
    /// Points of locked selections, and on a mirrored mesh their twins. No command may change these.
    pub locked: Vec<bool>,
    /// The locked points and those on open borders, with their twins: what a command leaves in place that only evens
    /// out the mesh.
    pub held: Vec<bool>,
}

/// The numbers in a list.
pub fn ids(value: &Value) -> Vec<usize> {
    value.as_array().into_iter().flatten().filter_map(|v| v.as_u64().map(|v| v as usize)).collect()
}

/// Refuses numbers of things, such as points, that are not there.
pub(crate) fn known<'a>(
    thing: &str, numbers: impl IntoIterator<Item = &'a usize>, count: usize,
) -> Result<(), String> {
    match numbers.into_iter().find(|&&number| number >= count) {
        Some(number) => Err(format!("there is no {thing} {number}; the numbers go up to {}", count.saturating_sub(1))),
        None => Ok(()),
    }
}

pub(crate) fn finite(points: &[V3]) -> Result<(), String> {
    match points.iter().position(|point| point.iter().any(|x| !x.is_finite())) {
        Some(v) => Err(format!("point {v} has no place: a coordinate of it is not a number")),
        None => Ok(()),
    }
}

/// Refuses a source that is no surface.
fn whole_source(source: &Source) -> Result<(), String> {
    let Source { co, triangles, main } = source;
    if *main == 0 || *main > triangles.len() {
        return Err("the source has no largest piece".into());
    }
    let sound = finite(co).and_then(|()| known("point", triangles.as_flattened(), co.len()));
    sound.map_err(|e| format!("in the source, {e}"))
}

/// Numbers of points or faces as an array, -1 for none.
pub fn numbers(values: &[Option<usize>]) -> Vec<u8> {
    integers(values.iter().map(|value| value.map_or(-1, |v| v as i64)), 1)
}

fn plain(values: &[usize], width: usize) -> Vec<u8> {
    integers(values.iter().map(|&v| v as i64), width)
}

/// Put the faces and everything that goes by the numbers of points and faces into the arrays.
pub fn put_faces(state: &mut Archive, faces: &[Vec<usize>], twins: &[Option<usize>], origins: &Origins) {
    let ends = faces.iter().scan(0, |end, face| {
        *end += face.len();
        Some(*end)
    });
    state.put("corners", plain(&faces.concat(), 1));
    state.put("ends", plain(&ends.collect::<Vec<_>>(), 1));
    state.put("twins", numbers(twins));
    state.put("points_from", numbers(&origins.points));
    state.put("images", integers(origins.images.iter().map(|&image| image.into()), 1));
    state.put("faces_from", numbers(&origins.faces));
    let seams: Vec<usize> = origins.seams.iter().flat_map(|&(a, b)| [a, b]).collect();
    state.put("seams", plain(&seams, 2));
}

/// The faces that the arrays describe.
pub(crate) fn faces(state: &Archive) -> Option<Vec<Vec<usize>>> {
    let whole = |name: &str| state.array(name)?.integers();
    let (corners, mut start) = (whole("corners")?, 0);
    let face = |end: i64| {
        let face = corners.get(start..end as usize)?;
        start = end as usize;
        Some(face.iter().map(|&v| v as usize).collect())
    };
    whole("ends")?.into_iter().map(face).collect()
}

fn regions(meta: &Value) -> Vec<(String, Region)> {
    let regions = meta["regions"].as_object().into_iter().flatten();
    regions.map(|(name, found)| (name.clone(), Region::read(found))).collect()
}

pub(crate) fn put_regions(meta: &mut Value, regions: Vec<(String, Region)>) {
    meta["regions"] = Value::Object(regions.into_iter().map(|(name, region)| (name, region.written())).collect());
}

impl Session {
    pub fn create(folder: &str, opened: Opened) -> Result<(), String> {
        let mut state = Archive::default();
        for name in ["opened", "shape", "co"] {
            state.put(name, points(&opened.co));
        }
        if let Some(source) = &opened.source {
            state.put("src_co", points(&source.co));
            state.put("src_tri", plain(source.triangles.as_flattened(), 3));
            state.put("src_main", plain(&[source.main], 1));
        }
        put_faces(&mut state, &opened.faces, &opened.twins, &opened.origins);
        let mut meta = opened.meta;
        ["regions", "kept", "notes", "places"].into_iter().for_each(|name| meta[name] = json!({}));
        meta["stood"] = Pose::STILL.written();
        if !opened.pinned.is_empty() {
            let pin = Region { points: opened.pinned, locked: true, ..Region::default() };
            meta["regions"][PIN] = pin.written();
        }
        let session = Session::read(Folder::new(folder), Book::default(), Contents { arrays: state, meta })?;
        session.folder.begin(&session.state)
    }

    /// Refuses a folder that already holds a session.
    pub fn vacant(folder: &str) -> Result<(), String> {
        Folder::new(folder).vacant()
    }

    /// Read the folder to look at it.
    pub fn open(folder: &str) -> Result<Session, String> {
        Session::now(Folder::new(folder))
    }

    /// The state that the folder holds now.
    pub(crate) fn now(folder: Folder) -> Result<Session, String> {
        let (state, book) = folder.read()?;
        Session::read(folder, book, state)
    }

    /// Where it is from (`file`, `parts`), what belongs to its faces (`materials`, and in `face_material` the number
    /// of one for each face of the file) and what else was kept when it was opened.
    pub fn meta(&self) -> &Value {
        &self.state.meta
    }

    /// Take the last thing back that was done to the folder, whatever it was. All is as it was before.
    pub fn undo(folder: &str) -> Result<Undone, String> {
        let (did, left) = Folder::new(folder).undo()?;
        Ok(Undone { did, left })
    }

    /// Take steps back, the last one first. Returns what comes out, and the selections of now in the numbers there.
    fn without<'a>(
        &self, steps: impl Iterator<Item = &'a Entry>,
    ) -> Result<(Contents, Vec<(String, Region)>), String> {
        let (mut state, mut regions) = (self.state.clone(), self.regions());
        for entry in steps {
            let mut step = self.folder.step(entry)?;
            let numbers = step.numbers.take();
            step.take_back(&mut state);
            if let Some(numbers) = numbers {
                let faces = faces(&state.arrays).ok_or("the faces in the history cannot be read")?;
                regions = numbers.back(regions, &Mesh::new(faces, numbers.points.len()));
            }
        }
        Ok((state, regions))
    }

    /// The mesh before the last change of it, with the selections of now, so that the same places can be compared.
    /// None when it was never changed.
    pub fn before(&self) -> Result<Option<Session>, String> {
        let entries = &self.book.entries;
        let Some(last) = entries.iter().rposition(|entry| entry.mesh) else { return Ok(None) };
        let (mut state, regions) = self.without(entries[last..].iter().rev())?;
        put_regions(&mut state.meta, regions);
        Session::read(self.folder.clone(), self.book.until(last), state).map(Some)
    }

    /// The mesh as it was when the file was opened, with the selections of now.
    pub fn first(&self) -> Result<Session, String> {
        // Only steps that changed the numbers matter to the selections, and only they change the faces.
        let (_, regions) = self.without(self.book.entries.iter().rev().filter(|entry| entry.renumbered))?;
        let (mut state, book) = self.folder.opened()?;
        put_regions(&mut state.meta, regions);
        Session::read(self.folder.clone(), book, state)
    }

    /// The session that a state makes up. All that others rely on is looked at here.
    pub(crate) fn read(folder: Folder, book: Book, contents: Contents) -> Result<Session, String> {
        let Contents { arrays: state, meta } = &contents;
        let missing = |name: &str| format!("the session has no usable '{name}'");
        let points = |name: &str| state.array(name).and_then(|a| a.points()).ok_or_else(|| missing(name));
        let integers = |name: &str| state.array(name).and_then(|a| a.integers()).ok_or_else(|| missing(name));
        let whole = |name: &str| -> Result<Vec<usize>, String> {
            Ok(integers(name)?.into_iter().map(|v| v as usize).collect())
        };
        let maybe = |name: &str| -> Result<Vec<Option<usize>>, String> {
            Ok(integers(name)?.into_iter().map(|w| usize::try_from(w).ok()).collect())
        };
        let (opened, shape, co) = (points("opened")?, points("shape")?, points("co")?);
        let faces = faces(state).ok_or_else(|| missing("corners"))?;
        let twins = maybe("twins")?;
        let origins = Origins {
            points: maybe("points_from")?,
            images: integers("images")?.into_iter().map(|image| image != 0).collect(),
            faces: maybe("faces_from")?,
            seams: whole("seams")?.as_chunks().0.iter().map(|&[a, b]| (a, b)).collect(),
        };
        let counts = [opened.len(), shape.len(), twins.len(), origins.points.len(), origins.images.len()];
        if counts.iter().any(|&count| count != co.len())
            || origins.faces.len() != faces.len()
            || faces.iter().flatten().any(|&v| v >= co.len())
            || twins.iter().enumerate().any(|(v, twin)| twin.is_some_and(|w| twins.get(w) != Some(&Some(v))))
        {
            return Err("the arrays of the session do not fit together".into());
        }
        finite(&co)?;
        finite(&shape)?;
        let source = match state.array("src_co") {
            None => None,
            Some(_) => Some(Source {
                co: points("src_co")?,
                triangles: whole("src_tri")?.as_chunks().0.to_vec(),
                main: whole("src_main")?.first().copied().unwrap_or(0),
            }),
        };
        source.as_ref().map_or(Ok(()), whole_source)?;

        let mesh = Mesh::new(faces.clone(), co.len());
        known("point", origins.seams.iter().flat_map(|(a, b)| [a, b]), co.len())?;
        regions(meta).iter().try_for_each(|(_, region)| region.fits(&mesh))?;
        let mirror = meta["mirror"].as_str().and_then(|name| "xyz".find(name)).map(|axis| Mirror {
            axis,
            origin: meta["origin"][axis].as_f64().unwrap_or(0.0),
        });
        for (section, own) in meta["places"].as_object().into_iter().flatten() {
            let counts = [co.len(), source.as_ref().map_or(0, |source| source.co.len())];
            for (body, count) in [Body::Mesh, Body::Source].into_iter().zip(counts) {
                for (name, place) in own[body.name()].as_object().into_iter().flatten() {
                    let place = read_place(place).filter(|place| place.spot.corners.iter().all(|&v| v < count));
                    place.ok_or_else(|| format!("the session has no usable place '{name}' of {section}"))?;
                }
            }
        }
        let stood = Pose::read(&meta["stood"]).ok_or_else(|| missing("stood"))?;
        let none = vec![false; co.len()];
        let mut session = Session {
            folder, book, state: contents, mesh, faces, opened, shape, co, source, stood, origins, mirror, twins,
            locked: none.clone(),
            held: none,
        };
        session.find_held();
        Ok(session)
    }

    /// Find the points that stay from the locks and the open borders.
    pub(crate) fn find_held(&mut self) {
        let mut locked = vec![false; self.mesh.count];
        for (_, region) in self.regions().iter().filter(|(_, region)| region.locked) {
            region.covers(&self.mesh).iter().zip(&mut locked).for_each(|(&covered, locked)| *locked |= covered);
        }
        let held = locked.iter().zip(&self.mesh.boundary).map(|(a, b)| a | b).collect();
        self.locked = self.both(locked);
        self.held = self.both(held);
    }

    /// The points and, on a mirrored mesh, their twins.
    fn both(&self, mut points: Vec<bool>) -> Vec<bool> {
        for (v, twin) in self.twins.iter().enumerate().filter(|_| self.mirror.is_some()) {
            if let Some(w) = *twin
                && (points[v] || points[w])
            {
                points[v] = true;
                points[w] = true;
            }
        }
        points
    }

    /// Where the points of the mesh or of the source are.
    pub fn points_of(&self, body: Body) -> Result<&[V3], String> {
        match body {
            Body::Mesh => Ok(&self.co),
            Body::Source => self.source.as_ref().map(|source| source.co.as_slice()).ok_or_else(|| {
                "there is no source; give one with meshdesk open --source".into()
            }),
        }
    }

    /// For each face the one of the file that it has its object and material from: the one it is made of, or for one
    /// made anew one of those beside it, with the material that the most of them have. What is made anew in a wider
    /// hole gets it row by row from the rim. None where it is joined with none from the file.
    pub fn belongs(&self) -> Vec<Option<usize>> {
        let mut out = self.origins.faces.clone();
        let mut open: Vec<usize> = (0..out.len()).filter(|&f| out[f].is_none()).collect();
        loop {
            let found: Vec<(usize, Option<usize>)> = open.iter().map(|&f| (f, self.beside(f, &out))).collect();
            let before = open.len();
            open = found.iter().filter(|(_, from)| from.is_none()).map(|&(f, _)| f).collect();
            if open.len() == before {
                return out;
            }
            found.into_iter().for_each(|(f, from)| out[f] = from);
        }
    }

    /// The first of what the faces across the edges of this one are from, with the material that is there the most.
    fn beside(&self, f: usize, belongs: &[Option<usize>]) -> Option<usize> {
        let across = steps(&self.mesh.faces[f], true).into_iter().flat_map(|(a, b)| self.mesh.faces_at(a, b));
        let around: Vec<usize> = across.filter_map(|&g| belongs[g]).collect();
        let slot = |from: usize| &self.meta()["face_material"][from];
        let same = |from: usize| around.iter().filter(|&&other| slot(other) == slot(from)).count();
        around.iter().copied().rev().max_by_key(|&from| same(from))
    }

    /// All triangles of the mesh or of the source.
    pub fn triangles_of(&self, body: Body) -> Vec<[usize; 3]> {
        match body {
            Body::Mesh => self.mesh.faces.iter().flat_map(|face| triangles(&self.co, face)).collect(),
            Body::Source => self.source.as_ref().map(|source| source.triangles.clone()).unwrap_or_default(),
        }
    }

    /// Whether the mesh lies on the source, and is not still to be put there: at least half of one of the two is less
    /// than the length of an edge of the mesh away from the other. One may be only a part of what the other shows.
    pub fn on_source(&self) -> Option<bool> {
        let source = self.source.as_ref()?;
        let own: Vec<[usize; 3]> = self.mesh.faces.iter().flat_map(|face| triangles(&self.shape, face)).collect();
        let edges = self.mesh.edges.iter().map(|&(a, b)| distance(self.shape[a], self.shape[b]));
        let size = median(&edges.collect::<Vec<_>>());
        let corners = |triangles: &[[usize; 3]], co: &[V3]| {
            let mut used = triangles.as_flattened().to_vec();
            used.sort_unstable();
            used.dedup();
            used.into_iter().map(|v| co[v]).collect::<Vec<V3>>()
        };
        let near = |places: Vec<V3>, triangles: &[[usize; 3]], co: &[V3]| {
            Surface::new(co, triangles.iter().copied(), size).carries(&places, size)
        };
        Some(
            near(corners(&own, &self.shape), source.main(), &source.co)
                || near(corners(source.main(), &source.co), &own, &self.shape),
        )
    }

    // ------------------------------------------------------------ pictures

    /// Keep an image under a name in the folder, with how it was drawn; returns its path.
    pub fn write_view(&self, name: &str, png: &[u8], drawn: &Drawn) -> Result<PathBuf, String> {
        let panes = drawn.panes.iter().map(|pane| json!({"left": pane.left, "body": pane.body.name(), "of": pane.of}));
        let panes: Vec<_> = panes.collect();
        let note = json!({"camera": drawn.camera.written(), "panes": panes, "picture": named(png)});
        let path = self.folder.put("views", name, "png", png)?;
        self.folder.put("views", name, "json", note.to_string().as_bytes())?;
        Ok(path)
    }

    /// How the picture of that name was drawn.
    pub fn read_view(&self, name: &str) -> Result<Drawn, String> {
        let text = self.folder.text("views", &format!("{name}.json"));
        let text = text.ok_or_else(|| format!("no picture '{name}'; draw it with meshdesk view --name {name}"))?;
        let broken = || format!("how the picture '{name}' was drawn cannot be read; draw it again");
        let note: Value = serde_json::from_str(&text).map_err(|_| broken())?;
        // Two commands may have drawn one of that name at the same time.
        let picture = self.folder.bytes("views", &format!("{name}.png"));
        if picture.is_none_or(|picture| note["picture"] != named(&picture)) {
            return Err(broken());
        }
        let pane = |pane: &Value| {
            let body = if pane["body"] == Body::Source.name() { Body::Source } else { Body::Mesh };
            Some(Pane { left: pane["left"].as_u64()? as usize, body, of: pane["of"].as_str()?.into() })
        };
        let panes = note["panes"].as_array().into_iter().flatten().map(pane).collect::<Option<Vec<_>>>();
        Ok(Drawn { camera: Camera::read(&note["camera"]).ok_or_else(broken)?, panes: panes.ok_or_else(broken)? })
    }

    // ------------------------------------------------------------ places

    /// The places that a section of the program named on the mesh or on the source, in the order they were made.
    pub fn places(&self, section: &str, body: Body) -> Vec<(String, Place)> {
        let places = self.state.meta["places"][section][body.name()].as_object().into_iter().flatten();
        places.filter_map(|(name, place)| Some((name.clone(), read_place(place)?))).collect()
    }

    /// The places of all sections, each with the section and its name there.
    pub(crate) fn all_places(&self, body: Body) -> Vec<(String, String, Place)> {
        let sections = self.state.meta["places"].as_object().into_iter().flatten().map(|(section, _)| section);
        let own = |section: &String| {
            let places = self.places(section, body).into_iter();
            places.map(|(name, place)| (section.clone(), name, place)).collect::<Vec<_>>()
        };
        sections.flat_map(own).collect()
    }

    /// What a section of the program keeps about the whole mesh; null when there is nothing.
    pub fn note(&self, section: &str, name: &str) -> &Value {
        &self.state.meta["notes"][section][name]
    }

    /// The points of a comma separated list of numbers, each of them once.
    pub fn points(&self, text: &str) -> Result<Vec<usize>, String> {
        let one = |part: &str| match part.parse::<usize>() {
            Ok(v) if v < self.mesh.count => Ok(v),
            _ => Err(format!("there is no point {part}")),
        };
        let mut points = Vec::new();
        for part in text.split(',').map(str::trim).filter(|part| !part.is_empty()) {
            let v = one(part)?;
            if !points.contains(&v) {
                points.push(v);
            }
        }
        Ok(points)
    }

    // ------------------------------------------------------------ selections

    /// All selections in the order they were made.
    pub fn regions(&self) -> Vec<(String, Region)> {
        regions(&self.state.meta)
    }

    /// A selection by name.
    pub fn region(&self, name: &str) -> Result<Region, String> {
        let mut regions = self.regions();
        match regions.iter().position(|region| region.0 == name) {
            Some(at) => Ok(regions.swap_remove(at).1),
            None => {
                let known: Vec<_> = regions.into_iter().map(|region| region.0).collect();
                let known = if known.is_empty() { "none".into() } else { known.join(", ") };
                Err(format!("no region '{name}'; selected: {known}"))
            }
        }
    }

    /// The names of the locks that hold any of these points.
    pub fn locks_on(&self, points: impl Fn(usize) -> bool) -> Vec<String> {
        let locks = self.regions().into_iter().filter(|(_, region)| {
            let covered = self.both(region.covers(&self.mesh));
            region.locked && (0..covered.len()).any(|v| covered[v] && points(v))
        });
        locks.map(|(name, _)| name).collect()
    }

    /// What a section of the program keeps about a selection; null when there is nothing.
    pub fn setting(&self, section: &str, region: &str, name: &str) -> &Value {
        &self.state.meta["kept"][section][region][name]
    }

    /// All that is kept about a selection: the sections of the program that keep something, each with names and values.
    pub fn settings(&self, region: &str) -> Vec<(&str, Vec<(&str, &Value)>)> {
        let sections = self.state.meta["kept"].as_object().into_iter().flatten().map(|(section, kept)| {
            let kept = kept[region].as_object().into_iter().flatten();
            (section.as_str(), kept.map(|(name, value)| (name.as_str(), value.get(POINTS).unwrap_or(value))).collect())
        });
        sections.filter(|(_, kept): &(_, Vec<_>)| !kept.is_empty()).collect()
    }

    /// Points that a section of the program keeps about a selection. Their numbers are renewed when the faces change.
    pub fn point_setting(&self, section: &str, region: &str, name: &str) -> Option<Vec<usize>> {
        self.setting(section, region, name).get(POINTS).map(ids)
    }

    // ------------------------------------------------------------ marks

    /// Marks that `meshdesk view --marks <name>` draws, each on the state of the points it was made for.
    pub fn write_marks(&self, name: &str, legend: &str, states: &[(&[V3], Marks)]) -> Result<(), String> {
        let states: Vec<_> = states
            .iter()
            .map(|(co, marks)| {
                let edges: Vec<_> = marks.edges.iter().map(|&(a, b, [r, g, bl])| json!([a, b, r, g, bl])).collect();
                let dots: Vec<_> = marks.dots.iter().map(|&(v, [r, g, b])| json!([v, r, g, b])).collect();
                let places: Vec<_> = marks.places.iter().map(|(at, text, color)| json!([at, text, color])).collect();
                let lines: Vec<_> = marks.lines.iter().map(|(run, color)| json!([run, color])).collect();
                let specks: Vec<_> = marks.specks.iter().map(|(at, color)| json!([at, color])).collect();
                json!({"of": digest(co), "edges": edges, "dots": dots, "places": places, "lines": lines,
                       "specks": specks})
            })
            .collect();
        let marks = json!({"legend": legend, "states": states});
        self.folder.put("marks", name, "json", marks.to_string().as_bytes()).map(drop)
    }

    /// The legend of the marks of that name, and those made for each of the given states of the points, if any.
    pub fn read_marks(&self, name: &str, states: &[&[V3]]) -> Result<(String, Vec<Option<Marks>>), String> {
        let text = self.folder.text("marks", &format!("{name}.json"));
        let text = text.ok_or_else(|| format!("no marks '{name}'; the command that makes them has not run yet"))?;
        let data: Value = serde_json::from_str(&text).map_err(|e| format!("marks of {name}: {e}"))?;
        let rows = |value: &Value| -> Vec<Vec<usize>> { value.as_array().into_iter().flatten().map(ids).collect() };
        let color = |c: &[usize]| [c[0] as u8, c[1] as u8, c[2] as u8];
        let three = |found: &Value| Some([found[0].as_f64()?, found[1].as_f64()?, found[2].as_f64()?]);
        let tint = |found: &Value| ids(found).get(..3).map(color);
        let all = |found: &Value| found.as_array().cloned().unwrap_or_default();
        let place = |found: &Value| Some((three(&found[0])?, found[1].as_str()?.into(), tint(&found[2])?));
        let line = |found: &Value| Some((all(&found[0]).iter().filter_map(three).collect(), tint(&found[1])?));
        let speck = |found: &Value| Some((three(&found[0])?, tint(&found[1])?));
        let read = |state: &Value| {
            let (edges, dots) = (rows(&state["edges"]), rows(&state["dots"]));
            Marks {
                edges: edges.iter().filter(|e| e.len() == 5).map(|e| (e[0], e[1], color(&e[2..]))).collect(),
                dots: dots.iter().filter(|d| d.len() == 4).map(|d| (d[0], color(&d[1..]))).collect(),
                places: all(&state["places"]).iter().filter_map(place).collect(),
                lines: all(&state["lines"]).iter().filter_map(line).collect(),
                specks: all(&state["specks"]).iter().filter_map(speck).collect(),
            }
        };
        let find = |co: &&[V3]| {
            let name = digest(co);
            data["states"].as_array().into_iter().flatten().rfind(|state| state["of"] == name.as_str()).map(read)
        };
        let legend = data["legend"].as_str().unwrap_or_default().to_string();
        Ok((legend, states.iter().map(find).collect()))
    }
}

fn read_place(found: &Value) -> Option<Place> {
    let three = |found: &Value| Some([found[0].as_f64()?, found[1].as_f64()?, found[2].as_f64()?]);
    let spot = Spot { corners: ids(&found["corners"]).try_into().ok()?, parts: three(&found["parts"])? };
    let way = if found["way"].is_null() { None } else { Some(three(&found["way"])?) };
    Some(Place { spot, way })
}

pub(crate) fn written_place(place: &Place) -> Value {
    json!({"corners": place.spot.corners, "parts": place.spot.parts, "way": place.way})
}

/// Names one state of the points, so that marks are only drawn on the shape they were made for, and a picture is only
/// read while it shows what is there.
pub fn digest(co: &[V3]) -> String {
    named(&co.iter().flatten().flat_map(|x| x.to_le_bytes()).collect::<Vec<u8>>())
}

/// Stands for these bytes.
pub fn named(bytes: &[u8]) -> String {
    format!("{:08x}", crc32fast::hash(bytes))
}
