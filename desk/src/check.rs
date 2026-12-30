//! The `check` command: faces that lost their form and edges that are not joined well, beside those of the mesh as it
//! was opened, and with `--against source` where the mesh and its source are apart. How evenly lines run is not looked
//! at here.

use meshdesk_core::args::Args;
use meshdesk_core::faces::{self, Faults, Joints, paired};
use meshdesk_core::mesh::{Edge, steps};
use meshdesk_core::session::{Body, Color, Marks, Session};

use crate::against::{self, Against};

const FLAT: Color = [255, 140, 30];
const FOLDED: Color = [60, 200, 60];
const OVER: Color = [0, 0, 0];
const CROSSED: Color = [255, 255, 255];
const LAPPED: Color = [130, 130, 130];
const CROWDED: Color = [255, 40, 40];
const AGAINST: Color = [255, 60, 255];
const ODD: Color = [150, 70, 255];
const OPEN: Color = [60, 220, 220];
const ALONE: Color = [255, 225, 60];
const LEGEND: &str = "orange dot: pressed flat | green edge: around a folded face | black edge: around a face turned \
                      over | white edge: runs through its own piece | gray edge: runs through another piece | red \
                      edge: more than two faces | magenta edge: its faces look opposite ways | purple dot: face \
                      that is not a quad | cyan edge: open border | yellow dot: no twin, or at a face without one";

/// All that was found in one state of the mesh.
struct Found {
    faults: Faults,
    joints: Joints,
    /// Faces that are not quads.
    odd: Vec<Vec<usize>>,
    /// Points without a twin on a mirrored mesh.
    alone: Vec<usize>,
    /// Faces that the other half does not have.
    uneven: Vec<Vec<usize>>,
}

impl Found {
    /// Only what touches the selection, if one is named; a state without that name has nothing to show.
    fn new(session: &Session, name: Option<&str>) -> Found {
        let these = match name {
            Some(name) => session.region(name).unwrap_or_default().covers(&session.mesh),
            None => vec![true; session.mesh.count],
        };
        let edge = |edges: Vec<Edge>| edges.into_iter().filter(|&(a, b)| these[a] && these[b]).collect();
        let Joints { open, crowded, against } = Joints::new(&session.faces);
        let odd = session.faces.iter().filter(|face| face.len() != 4 && face.iter().any(|&v| these[v]));
        let alone = |&v: &usize| session.mirror.is_some() && these[v] && session.twins[v].is_none();
        let pairs = match session.mirror {
            Some(_) => paired(&session.faces, &session.twins),
            None => vec![true; session.faces.len()],
        };
        let uneven = session.faces.iter().zip(pairs).filter(|(face, pair)| !pair && face.iter().any(|&v| these[v]));
        Found {
            faults: Faults::new(&session.mesh, &session.co, &these),
            joints: Joints { open: edge(open), crowded: edge(crowded), against: edge(against) },
            odd: odd.cloned().collect(),
            alone: (0..session.mesh.count).filter(alone).collect(),
            uneven: uneven.map(|(face, _)| face.clone()).collect(),
        }
    }

    /// Its marks over those there are already.
    fn marks(&self, mut out: Marks) -> Marks {
        let mut edges = |edges: &[Edge], color| out.edges.extend(edges.iter().map(|&(a, b)| (a, b, color)));
        edges(&self.joints.open, OPEN);
        self.faults.folded.iter().for_each(|fold| edges(&steps(&fold.quad, true), FOLDED));
        self.faults.over.iter().for_each(|face| edges(&steps(face, true), OVER));
        edges(&self.faults.lapped, LAPPED);
        edges(&self.faults.crossed, CROSSED);
        edges(&self.joints.against, AGAINST);
        edges(&self.joints.crowded, CROWDED);
        out.dots.extend(self.uneven.iter().flatten().map(|&v| (v, ALONE)));
        out.dots.extend(self.alone.iter().map(|&v| (v, ALONE)));
        out.dots.extend(self.odd.iter().flatten().map(|&v| (v, ODD)));
        out.dots.extend(self.faults.flat.iter().map(|corner| (corner.at, FLAT)));
        out
    }
}

pub fn check(args: &Args) -> Result<Vec<String>, String> {
    let session = Session::open(args.need("--work")?)?;
    let (name, top): (_, usize) = (args.get("--region"), args.number("--top")?);
    if let Some(name) = name {
        session.region(name)?;
    }
    // The only thing to compare with is the source.
    let against = args.get("--against").map(|_| args.one_of("--against", &["source"])).transpose()?;
    let first = session.first()?;
    let (now, then) = (Found::new(&session, name), Found::new(&first, name));
    let mut said = vec!["found now, and in brackets in the mesh as it was opened".to_string()];
    let mut tell = |what: &str, new: usize, old: usize, places: Vec<String>| {
        said.push(format!("{what}: {new} [{old}]"));
        said.extend(places.into_iter().map(|place| format!("  {place}")));
    };
    let edges = |edges: &[Edge]| -> Vec<String> {
        edges.iter().take(top).map(|(a, b)| format!("{a}-{b}")).collect()
    };
    let listed = |faces: &[Vec<usize>]| -> Vec<String> {
        let written = |face: &Vec<usize>| face.iter().map(usize::to_string).collect::<Vec<_>>().join("-");
        faces.iter().take(top).map(written).collect()
    };
    let (a, b) = (&now.faults, &then.faults);
    let corners = a.flat.iter().take(top).map(|corner| format!("at point {}: {:.0}", corner.at, corner.angle));
    tell("faces pressed flat", a.flat.len(), b.flat.len(), corners.collect());
    let folds = a.folded.iter().take(top).map(|fold| {
        let [p, q, r, s] = fold.quad;
        format!("{p}-{q}-{r}-{s}: {:.0}", fold.degrees())
    });
    tell("faces folded", a.folded.len(), b.folded.len(), folds.collect());
    tell("faces turned over", a.over.len(), b.over.len(), listed(&a.over));
    tell(faces::CROSSED, a.crossed.len(), b.crossed.len(), edges(&a.crossed));
    tell(faces::LAPPED, a.lapped.len(), b.lapped.len(), edges(&a.lapped));
    let (a, b) = (&now.joints, &then.joints);
    tell("edges with more than two faces", a.crowded.len(), b.crowded.len(), edges(&a.crowded));
    tell("edges whose faces look opposite ways", a.against.len(), b.against.len(), edges(&a.against));
    tell("faces that are not quads", now.odd.len(), then.odd.len(), listed(&now.odd));
    // An opening is not a fault, so its edges are only counted.
    tell("edges on an open border", a.open.len(), b.open.len(), Vec::new());
    if session.mirror.is_some() {
        let points = now.alone.iter().take(top).map(|v| format!("point {v}")).collect();
        tell("points without a twin", now.alone.len(), then.alone.len(), points);
        tell("faces without a twin", now.uneven.len(), then.uneven.len(), listed(&now.uneven));
    }
    let aside = session.meta()["joined"]["aside"].as_array().map_or(0, Vec::len);
    if aside > 0 {
        said.push(format!("not in this are {aside} faces flat in the mirror, set aside until save puts them back"));
    }
    let then = then.marks(Marks::default());
    if against.is_some() {
        let these = name.map(|name| session.region(name).map(|region| region.covers(&session.mesh))).transpose()?;
        let found = Against::new(&session, these.as_deref())?;
        said.extend(found.said(top));
        let [source, mesh] = found.marks(top);
        let on_source = (session.points_of(Body::Source)?, source);
        let states = [(first.co.as_slice(), then), (&session.co, now.marks(mesh)), on_source];
        session.write_marks("check", &format!("{LEGEND} | {}", against::LEGEND), &states)?;
        said.push("look at the places with meshdesk view --marks check, and --on source or both".into());
        return Ok(said);
    }
    session.write_marks("check", LEGEND, &[(&first.co, then), (&session.co, now.marks(Marks::default()))])?;
    said.push("look at the places with meshdesk view --marks check".into());
    Ok(said)
}
