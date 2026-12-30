//! Give lines more or fewer cells. A row of faces crosses lines edge by edge and goes on from quad to quad until it is
//! back where it began or comes to an open border, as it cannot end in between without a triangle. So a line gets a
//! cell more where a whole row is split along its middle, and one less where a whole row is taken out.
//!
//! To follow a change, begin with `Change::meet`: for one line it looks for rows that can go (`widest`) or for one
//! (`narrowest`), makes the mesh with them split (`split`) or without it (`closed`), and puts that in the place of the
//! one there was (`take`).

use std::cmp::Ordering;
use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};

use meshdesk_core::change::{Edit, Rebuilt};
use meshdesk_core::mesh::{Edge, Mesh, key, steps};
use meshdesk_core::session::Session;
use meshdesk_core::vec3::*;
use meshdesk_solve::way::toward;

use crate::check;

/// A line of the mesh whose cells are counted.
pub struct Strand {
    pub name: String,
    pub points: Vec<usize>,
    pub closed: bool,
    /// Whether it is one half of a line around both, whose cells count twice.
    pub half: bool,
}

impl Strand {
    /// From each point to the next.
    pub fn edges(&self) -> Vec<Edge> {
        steps(&self.points, self.closed)
    }

    fn times(&self) -> usize {
        if self.half { 2 } else { 1 }
    }

    pub fn cells(&self) -> usize {
        self.edges().len() * self.times()
    }

    /// How many of its cells are in a row.
    fn crossed(&self, rungs: &[Edge]) -> usize {
        let rungs: HashSet<Edge> = rungs.iter().copied().collect();
        self.edges().iter().filter(|&&(a, b)| rungs.contains(&key(a, b))).count() * self.times()
    }

    /// Go through the points that came between, or that others became.
    fn follow(&mut self, between: &HashMap<Edge, usize>, to: &[Option<usize>]) {
        let mut points = Vec::new();
        for (a, b) in self.edges() {
            points.push(a);
            points.extend(between.get(&key(a, b)));
        }
        if !self.closed {
            points.extend(self.points.last());
        }
        self.points = points.into_iter().filter_map(|v| to.get(v).map_or(Some(v), |to| *to)).collect();
        self.points.dedup();
        if self.closed && self.points.len() > 1 && self.points.first() == self.points.last() {
            self.points.pop();
        }
    }
}

/// How many cells a line shall have.
pub struct Asked {
    pub strand: usize,
    pub cells: usize,
}

/// Rows of faces, each by the edges that it crosses. On a mirrored mesh a row and its image are one.
struct Rows {
    rungs: Vec<Vec<Edge>>,
    of: HashMap<Edge, usize>,
}

impl Rows {
    fn new(session: &Session) -> Rows {
        let bands = session.mesh.bands(&vec![true; session.co.len()]);
        let mut of: HashMap<Edge, usize> = HashMap::new();
        for (k, band) in bands.iter().enumerate() {
            of.extend(band.iter().map(|&(a, b)| (key(a, b), k)));
        }
        let mut first: Vec<usize> = (0..bands.len()).collect();
        let root = |first: &[usize], mut k: usize| {
            while first[k] != k {
                k = first[k];
            }
            k
        };
        for (&(a, b), &k) in &of {
            let image = session.twins[a].zip(session.twins[b]).and_then(|(a, b)| of.get(&key(a, b)));
            if let Some(&image) = image {
                let (one, other) = (root(&first, k), root(&first, image));
                first[one.max(other)] = one.min(other);
            }
        }
        of.values_mut().for_each(|k| *k = root(&first, *k));
        let mut rungs = vec![Vec::new(); bands.len()];
        of.iter().for_each(|(&edge, &k)| rungs[k].push(edge));
        rungs.iter_mut().for_each(|rungs| rungs.sort_unstable());
        Rows { rungs, of }
    }
}

/// The mesh with one row more or fewer.
struct Made {
    mesh: Rebuilt,
    /// The points that came between the ends of edges.
    between: HashMap<Edge, usize>,
    /// Where new points shall go from where they were put.
    goal: Vec<V3>,
    /// The faces that are not as they were.
    touched: Vec<usize>,
}

/// Why rows can not be changed, with how many of them each reason holds for.
#[derive(Default)]
struct Refused(Vec<(String, usize)>);

impl Refused {
    fn add(&mut self, wrong: String) {
        match self.0.iter_mut().find(|why| why.0 == wrong) {
            Some(why) => why.1 += 1,
            None => self.0.push((wrong, 1)),
        }
    }
}

/// What came of all changes.
pub struct Done {
    pub strands: Vec<Strand>,
    /// For each point from before its number now.
    pub numbers: Vec<Option<usize>>,
    /// The faces that are not as they were.
    pub faces: Vec<usize>,
    pub said: Vec<String>,
}

pub struct Change<'a> {
    edit: &'a mut Edit,
    strands: Vec<Strand>,
    asked: Vec<Asked>,
    /// How many faces there were before any row changed.
    opened: usize,
    /// Points that have to go on being points of their own, by their numbers now.
    named: Vec<usize>,
    numbers: Vec<Option<usize>>,
    faces: BTreeSet<usize>,
    said: Vec<String>,
}

/// Give lines as many cells as asked. Points in `named` keep their places, and no two of them become one.
pub fn change(edit: &mut Edit, strands: Vec<Strand>, asked: Vec<Asked>, named: Vec<usize>) -> Result<Done, String> {
    let numbers = (0..edit.co.len()).map(Some).collect();
    let (opened, faces, said) = (edit.faces.len(), BTreeSet::new(), Vec::new());
    let mut change = Change { edit, strands, asked, opened, named, numbers, faces, said };
    (0..change.asked.len()).try_for_each(|k| change.meet(k))?;
    let Change { strands, numbers, faces, said, .. } = change;
    Ok(Done { strands, numbers, faces: faces.into_iter().collect(), said })
}

impl Change<'_> {
    /// Give one line its count, and measure anew after each change.
    fn meet(&mut self, k: usize) -> Result<(), String> {
        let Asked { strand, cells } = self.asked[k];
        while self.strands[strand].cells() != cells {
            let more = self.strands[strand].cells() < cells;
            let made = if more { self.widest(k) } else { self.narrowest(k) };
            self.take(made?)?;
        }
        Ok(())
    }

    /// The mesh with the widest rows that cross the line split. One after the other would be split as long as it is
    /// wider than the halves of those before it, so all of these go together.
    fn widest(&mut self, k: usize) -> Result<Made, String> {
        let Asked { strand, cells } = self.asked[k];
        let session: &Session = self.edit;
        let rows = Rows::new(session);
        let crossed = self.crossed(strand, &rows, |one, other| other.total_cmp(&one));
        self.few_enough(k, self.least(k, &rows, &crossed))?;
        let mut now: Vec<usize> = self.asked.iter().map(|asked| self.strands[asked.strand].cells()).collect();
        let (mut rungs, mut half, mut said) = (Vec::new(), 0.0, Vec::new());
        let mut refused = Refused::default();
        for (row, wide) in crossed {
            if now[k] == cells || wide <= half {
                break;
            }
            let own = &rows.rungs[row];
            match self.fits(own, &now, true).and_then(|then| unlocked(session, own).map(|()| then)) {
                Ok(then) => {
                    now = then;
                    half = f64::max(half, wide / 2.0);
                    rungs.extend_from_slice(own);
                    said.extend(std::mem::take(&mut refused).0);
                }
                Err(wrong) => refused.add(wrong),
            }
        }
        if rungs.is_empty() {
            return Err(self.stuck(k, "most", "split", refused));
        }
        // Each edge that is split goes with one more face, but for those at open borders.
        self.few_enough(k, rungs.len())?;
        let made = split(session, &rungs);
        self.passed_over(strand, "a wider row was not split", said);
        made.map_err(|wrong| format!("nothing was changed: {cells} cells for {} {wrong}", self.strands[strand].name))
    }

    /// The mesh without the narrowest row that crosses the line.
    fn narrowest(&mut self, k: usize) -> Result<Made, String> {
        let strand = self.asked[k].strand;
        let session: &Session = self.edit;
        let rows = Rows::new(session);
        let now: Vec<usize> = self.asked.iter().map(|asked| self.strands[asked.strand].cells()).collect();
        let mut refused = Refused::default();
        for (row, _) in self.crossed(strand, &rows, |one, other| one.total_cmp(&other)) {
            let own = &rows.rungs[row];
            match self.fits(own, &now, false).and_then(|_| closed(session, own, &self.named)) {
                Ok(made) => {
                    self.passed_over(strand, "a narrower row was not taken out", refused.0);
                    return Ok(made);
                }
                Err(wrong) => refused.add(wrong),
            }
        }
        Err(self.stuck(k, "least", "taken out", refused))
    }

    /// The rows that cross a line, each once, with how wide it is where it comes first in that order.
    fn crossed(&self, strand: usize, rows: &Rows, order: impl Fn(f64, f64) -> Ordering) -> Vec<(usize, f64)> {
        let co = &self.edit.co;
        let edges = self.strands[strand].edges().into_iter();
        let mut wide: Vec<(usize, f64)> =
            edges.filter_map(|(a, b)| Some((*rows.of.get(&key(a, b))?, distance(co[a], co[b])))).collect();
        wide.sort_by(|one, other| order(one.1, other.1));
        let mut seen = HashSet::new();
        wide.retain(|(row, _)| seen.insert(*row));
        wide
    }

    /// How many faces it takes at least to give a line its count. Rows do not get shorter by splitting others, so every
    /// cell more takes at least the faces that the shortest one of now has for each cell it gives.
    fn least(&self, k: usize, rows: &Rows, crossed: &[(usize, f64)]) -> usize {
        let Asked { strand, cells } = self.asked[k];
        let strand = &self.strands[strand];
        let mesh = &self.edit.mesh;
        let least = |&(row, _): &(usize, f64)| {
            let faces = rows.rungs[row].iter().map(|&(a, b)| mesh.faces_at(a, b).len()).sum::<usize>() / 2;
            faces as f64 / strand.crossed(&rows.rungs[row]).max(1) as f64
        };
        let least = crossed.iter().map(least).reduce(f64::min).unwrap_or(0.0);
        (least * (cells - strand.cells()) as f64) as usize
    }

    /// Refuses so many faces on top of those that were made so far.
    fn few_enough(&self, k: usize, faces: usize) -> Result<(), String> {
        let Asked { strand, cells } = self.asked[k];
        let made = self.edit.faces.len().saturating_sub(self.opened);
        check::few_enough(made.saturating_add(faces)).map_err(|why| {
            format!("nothing was changed: {cells} cells are too many for {}; {why}", self.strands[strand].name)
        })
    }

    /// Why a line does not get its count.
    fn stuck(&self, k: usize, end: &str, what: &str, refused: Refused) -> String {
        let Asked { strand, cells } = self.asked[k];
        let strand = &self.strands[strand];
        let why: Vec<String> = refused.0.iter().map(|(why, count)| format!("  {count} of them: {why}")).collect();
        format!(
            "nothing was changed: {} can have {} cells at {end}, not {cells}. None of the rows that cross it then can \
             be {what}\n{}",
            strand.name,
            strand.cells(),
            why.join("\n")
        )
    }

    /// Tell why rows did not go that came before others which did.
    fn passed_over(&mut self, strand: usize, what: &str, why: Vec<(String, usize)>) {
        let name = self.strands[strand].name.clone();
        why.into_iter().for_each(|(why, _)| self.say(format!("{name}: {what}, as it {why}")));
    }

    /// How many cells each line that is asked for has when a row goes, where it has so many now. Refuses a row that
    /// ends at a face without four sides, or that takes a line past its count.
    fn fits(&self, rungs: &[Edge], now: &[usize], more: bool) -> Result<Vec<usize>, String> {
        let mesh = &self.edit.mesh;
        for &(a, b) in rungs {
            let faces = mesh.faces_at(a, b);
            if let Some(&f) = faces.iter().find(|&&f| mesh.faces[f].len() != 4) {
                return Err(format!("ends at a face without four sides, beside {}", self.first(&mesh.faces[f])));
            }
            if faces.len() > 2 {
                return Err(format!("comes to an edge of more than two faces, beside {}", self.first(&[a, b])));
            }
        }
        let count = |(&Asked { strand, cells }, &now): (&Asked, &usize)| {
            let strand = &self.strands[strand];
            let crossed = strand.crossed(rungs);
            let then = if more { now + crossed } else { now - crossed };
            match crossed > 0 && if more { then > cells } else { then < cells } {
                true => Err(format!("would bring {} from {now} to {then} cells", strand.name)),
                false => Ok(then),
            }
        };
        self.asked.iter().zip(now).map(count).collect()
    }

    /// Which point one of these was at first, before any row changed.
    fn first(&self, these: &[usize]) -> String {
        let first = self.numbers.iter().position(|now| now.is_some_and(|v| these.contains(&v)));
        first.map_or("a new point".into(), |v| format!("#{v}"))
    }

    /// Say something once.
    fn say(&mut self, said: String) {
        if !self.said.contains(&said) {
            self.said.push(said);
        }
    }

    /// Put the mesh in the place of the one there was.
    fn take(&mut self, made: Made) -> Result<(), String> {
        let Made { mesh, between, goal, touched } = made;
        let now = |v: usize| mesh.points_to[v];
        self.strands.iter_mut().for_each(|strand| strand.follow(&between, &mesh.points_to));
        self.named = self.named.iter().filter_map(|&v| now(v)).collect();
        self.numbers.iter_mut().for_each(|v| *v = v.and_then(now));
        let from = mesh.faces_from.iter().enumerate();
        let kept = from.filter(|(_, from)| from.is_some_and(|f| self.faces.contains(&f))).map(|(f, _)| f);
        self.faces = kept.chain(touched).collect();
        let lost = self.edit.rebuild(mesh)?;
        lost.iter().for_each(|lost| self.say(lost.to_string()));
        if !between.is_empty() {
            let first = self.edit.co.len() - goal.len();
            let to = [&self.edit.co[..first], &goal[..]].concat();
            // Where something is in their way, those beside them give way too.
            let mut moving: Vec<bool> = (0..to.len()).map(|v| v >= first).collect();
            between.keys().for_each(|&(a, b)| (moving[a], moving[b]) = (true, true));
            let twins = self.named.iter().filter_map(|&v| self.edit.twins[v]);
            self.named.iter().copied().chain(twins).for_each(|v| moving[v] = false);
            let went = toward(self.edit, &to, &moving);
            went.said("They stay halfway between the points beside them").into_iter().for_each(|said| self.say(said));
            self.edit.change(went.co)?;
        }
        Ok(())
    }
}

/// Where a curve through the ends of an edge and the points before and after it on the same line is, this share of the
/// way from a to b. `measure` tells how much of the curve an edge takes up by how long it is.
pub fn along(mesh: &Mesh, co: &[V3], (a, b): Edge, share: f64, measure: fn(f64) -> f64) -> V3 {
    let far = |v: usize, w: usize| measure(distance(co[v], co[w]));
    let long = far(a, b);
    if long == 0.0 {
        return co[a];
    }
    let before = after(mesh, b, a).map(|p| (-far(p, a), co[p]));
    let behind = after(mesh, a, b).map(|q| (long + far(b, q), co[q]));
    // One that lies on its end says nothing about the way there.
    let (before, behind) = (before.filter(|before| before.0 < 0.0), behind.filter(|behind| behind.0 > long));
    let through: Vec<(f64, V3)> =
        [before, Some((0.0, co[a])), Some((long, co[b])), behind].into_iter().flatten().collect();
    let weight = |own: f64| {
        let others = through.iter().map(|point| point.0).filter(|&other| other != own);
        others.map(|other| (share * long - other) / (own - other)).product::<f64>()
    };
    through.iter().fold(ZERO, |sum, &(own, place)| add(sum, scale(place, weight(own))))
}

/// The point after b on the line from a, also along an open border as long as that has no corner.
fn after(mesh: &Mesh, a: usize, b: usize) -> Option<usize> {
    if mesh.faces_at(a, b).len() != 1 {
        return mesh.walk(a, b).0.get(2).copied().filter(|&c| c != a);
    }
    let mut onward = mesh.neighbors[b].iter().filter(|&&c| c != a && mesh.faces_at(b, c).len() == 1);
    onward.next().copied().filter(|_| onward.next().is_none() && mesh.neighbors[b].len() == 3)
}

/// Refuses a row with an edge whose ends are both locked, as that cannot be split.
fn unlocked(session: &Session, rungs: &[Edge]) -> Result<(), String> {
    let locked = |v: usize| session.locked[v];
    let held: Vec<usize> = rungs.iter().filter(|&&(a, b)| locked(a) && locked(b)).flat_map(|&(a, b)| [a, b]).collect();
    if held.is_empty() { Ok(()) } else { Err(locks(session, &held)) }
}

/// The mesh with every face of these rows split along the middle of its row. Where two cross, or one itself, into four.
fn split(session: &Session, rungs: &[Edge]) -> Result<Made, String> {
    let mesh = &session.mesh;
    let count = session.co.len();
    let between: HashMap<Edge, usize> = rungs.iter().enumerate().map(|(k, &rung)| (rung, count + k)).collect();
    let mean = |points: &[usize], co: &[V3]| {
        scale(points.iter().fold(ZERO, |sum, &v| add(sum, co[v])), 1.0 / points.len() as f64)
    };
    let mut co = session.co.clone();
    co.extend(rungs.iter().map(|&(a, b)| mean(&[a, b], &session.co)));
    // Halves shall be alike also where the cells beside them are much wider, so it goes by how long the edges are. It
    // takes the roots, as a very short edge beside them would turn the curve too much otherwise.
    let middle = |of: &[V3], rung: Edge| along(mesh, of, rung, 0.5, f64::sqrt);
    let on_curve = |of: &[V3]| -> Vec<V3> { rungs.iter().map(|&rung| middle(of, rung)).collect() };
    let (mut goal, mut shape) = (on_curve(&session.co), on_curve(&session.shape));

    let (mut faces, mut faces_from, mut touched) = (Vec::new(), Vec::new(), Vec::new());
    let mut centers: Vec<(Vec<usize>, usize)> = Vec::new();
    for (f, face) in session.faces.iter().enumerate() {
        let cuts: Vec<Option<usize>> =
            steps(face, true).iter().map(|&(a, b)| between.get(&key(a, b)).copied()).collect();
        let new = match cuts[..] {
            [Some(p), None, Some(q), None] => {
                vec![vec![face[0], p, q, face[3]], vec![p, face[1], face[2], q]]
            }
            [None, Some(p), None, Some(q)] => {
                vec![vec![face[1], p, q, face[0]], vec![p, face[2], face[3], q]]
            }
            [Some(p), Some(q), Some(r), Some(s)] => {
                let center = co.len();
                co.push(mean(face, &session.co));
                // In the middle of the four curves, not of the four corners.
                let inside = |curves: &[V3], of: &[V3]| {
                    let sides = [p, q, r, s].iter().fold(ZERO, |sum, &v| add(sum, curves[v - count]));
                    sub(scale(sides, 0.5), mean(face, of))
                };
                goal.push(inside(&goal, &session.co));
                shape.push(inside(&shape, &session.shape));
                let mut corners = face.clone();
                corners.sort_unstable();
                centers.push((corners, center));
                vec![
                    vec![face[0], p, center, s],
                    vec![face[1], q, center, p],
                    vec![face[2], r, center, q],
                    vec![face[3], s, center, r],
                ]
            }
            _ if cuts.iter().all(Option::is_none) => vec![face.clone()],
            _ => return Err("does not go straight through all of its faces".into()),
        };
        if new.len() > 1 {
            touched.extend(faces.len()..faces.len() + new.len());
        }
        faces_from.extend(new.iter().map(|_| Some(f)));
        faces.extend(new);
    }

    let image = |v: usize| session.twins[v];
    let mut pairs = Vec::new();
    for (&(a, b), &p) in &between {
        let other = image(a).zip(image(b)).and_then(|(a, b)| between.get(&key(a, b)));
        pairs.extend(other.filter(|&&q| p <= q).map(|&q| (p, q)));
    }
    let of_face: HashMap<&[usize], usize> = centers.iter().map(|(corners, center)| (&corners[..], *center)).collect();
    for (corners, center) in &centers {
        let Some(mut other) = corners.iter().map(|&v| image(v)).collect::<Option<Vec<usize>>>() else { continue };
        other.sort_unstable();
        pairs.extend(of_face.get(&other[..]).filter(|&other| center <= other).map(|&other| (*center, other)));
    }
    pairs.sort_unstable();
    let shape = [&session.shape[..], &shape[..]].concat();
    let points_to = (0..count).map(Some).collect();
    let mesh = Rebuilt { co, shape, faces, faces_from, points_to, pairs };
    check::changed(session, &mesh, open(session, rungs))?;
    Ok(Made { mesh, between, goal, touched })
}

/// The mesh without the faces of a row: the two ends of each edge that it crosses become one point. It is halfway,
/// unless one of the ends is named or locked, whose place it takes then.
fn closed(session: &Session, rungs: &[Edge], named: &[usize]) -> Result<Made, String> {
    let count = session.co.len();
    let mut first: Vec<usize> = (0..count).collect();
    let root = |first: &[usize], mut v: usize| {
        while first[v] != v {
            v = first[v];
        }
        v
    };
    for &(a, b) in rungs {
        let (a, b) = (root(&first, a), root(&first, b));
        first[a.max(b)] = a.min(b);
    }
    let mut groups: BTreeMap<usize, Vec<usize>> = BTreeMap::new();
    (0..count).for_each(|v| groups.entry(root(&first, v)).or_default().push(v));

    let named: HashSet<usize> = named.iter().copied().collect();
    let stays: HashSet<usize> = named.iter().flat_map(|&v| [Some(v), session.twins[v]]).flatten().collect();
    let mut points_to = vec![None; count];
    let (mut co, mut shape) = (Vec::new(), Vec::new());
    for group in groups.values() {
        let these = |is: &dyn Fn(usize) -> bool| -> Vec<usize> { group.iter().copied().filter(|&v| is(v)).collect() };
        let (held, called) = (these(&|v| session.locked[v]), these(&|v| named.contains(&v)));
        if group.len() > 1 && held.len() > 1 {
            return Err(locks(session, &held));
        }
        if called.len() > 1 {
            return Err("lies between two points that the plan names".into());
        }
        let own = match (&held[..], &these(&|v| stays.contains(&v))[..]) {
            ([v], _) | ([], [v]) => vec![*v],
            _ => group.clone(),
        };
        let mean =
            |of: &[V3]| scale(own.iter().fold(ZERO, |sum, &v| add(sum, of[v])), 1.0 / own.len() as f64);
        group.iter().for_each(|&v| points_to[v] = Some(co.len()));
        co.push(if let [v] = own[..] { session.co[v] } else { mean(&session.co) });
        shape.push(if let [v] = own[..] { session.shape[v] } else { mean(&session.shape) });
    }

    let crossed: HashSet<Edge> = rungs.iter().copied().collect();
    let (mut faces, mut faces_from, mut touched) = (Vec::new(), Vec::new(), Vec::new());
    for (f, face) in session.faces.iter().enumerate() {
        if steps(face, true).iter().any(|&(a, b)| crossed.contains(&key(a, b))) {
            continue;
        }
        let new: Vec<usize> = face.iter().filter_map(|&v| points_to[v]).collect();
        if new.iter().collect::<HashSet<_>>().len() < face.len() {
            return Err("goes along both sides of a face, which would have no area".into());
        }
        if face.iter().any(|&v| groups[&root(&first, v)].len() > 1) {
            touched.push(faces.len());
        }
        faces.push(new);
        faces_from.push(Some(f));
    }
    let mesh = Rebuilt { co, shape, faces, faces_from, points_to, pairs: Vec::new() };
    check::changed(session, &mesh, -open(session, rungs))?;
    Ok(Made { mesh, between: HashMap::new(), goal: Vec::new(), touched })
}

/// How many of these edges are on an open border.
fn open(session: &Session, rungs: &[Edge]) -> isize {
    rungs.iter().filter(|&&(a, b)| session.mesh.faces_at(a, b).len() == 1).count() as isize
}

/// Which locks hold a row where it is.
fn locks(session: &Session, points: &[usize]) -> String {
    format!("is locked by {}", session.locks_on(|v| points.contains(&v)).join(", "))
}
