//! The `save` command: the result goes to a new file of the kind that was opened.

use std::collections::{BTreeMap, HashMap};
use std::fs;

use meshdesk_core::args::Args;
use meshdesk_core::camera::{SIDES, facing};
use meshdesk_core::pose::Pose;
use meshdesk_core::session::{Session, ids};
use meshdesk_core::surface::{pieces, triangles};
use meshdesk_core::system::{ALL, times};
use meshdesk_core::vec3::*;
use serde_json::Value;

use crate::file::{Kind, full};
use crate::{blend, obj};

/// How often points are brought along with those beside them, for the ones further in to settle too.
const ROUNDS: usize = 100;

/// What was written.
#[derive(Default)]
pub struct Saved {
    /// How many points went elsewhere, where only that was changed.
    pub moved: Option<usize>,
    pub points: usize,
    pub faces: usize,
    /// How many new faces have no UV.
    pub bare: usize,
    /// What the old mesh had and the new one has not.
    pub left: Vec<String>,
    pub notes: Vec<String>,
}

pub fn save(args: &Args) -> Result<Vec<String>, String> {
    let session = Session::open(args.need("--work")?)?;
    if session.faces.is_empty() {
        return Err("the mesh has no faces, so there is nothing to save".into());
    }
    let (meta, out) = (session.meta(), full(args.need("--out")?));
    // What was begun without a file is written as one that needs no other program.
    let kind = meta["file"].as_str().and_then(Kind::of).unwrap_or(Kind::Obj);
    // No file of a session has these endings, so none can be written over.
    if Kind::of(&out) != Some(kind) {
        return Err(format!("--out has to end in {}", kind.ending()));
    }
    if let Ok(to) = fs::canonicalize(&out) {
        let read_from = [meta["file"].as_str(), meta["source_file"].as_str()];
        if read_from.into_iter().flatten().any(|from| fs::canonicalize(from).is_ok_and(|from| from == to)) {
            return Err("a file that the session was opened from is never overwritten; choose another name".into());
        }
        if !args.has("--overwrite") {
            return Err(format!("{out} exists; add --overwrite or choose another name"));
        }
    }
    // What was made from a source that was set elsewhere goes to where that one stood.
    let stood = session.stood != Pose::STILL;
    let back = session.stood.back();
    let mut co = session.co.clone();
    bring(&session, &mut co);
    if stood {
        co.iter_mut().for_each(|p| *p = back.at(*p));
    }
    let new = meta["new"].as_str();
    let anew = new.is_some() || !meta["joined"].is_null() || session.first()?.faces != session.faces;
    let saved = match kind {
        Kind::Blend => blend::save(&session, &co, stood.then_some(&back), anew, &out)?,
        _ => obj::save(&session, co, anew, &out)?,
    };
    let count = format!("{} points, {} faces", saved.points, saved.faces);
    let mut said = vec![match (new, saved.moved) {
        (Some(name), _) => format!("saved {out} with the new object {name}: {count}"),
        (None, Some(moved)) => format!("saved {out} ({moved} points moved)"),
        (None, None) => format!("saved {out} as a new mesh: {count}"),
    }];
    if stood {
        said.push("the mesh is put where the source stood when it was opened".into());
        let front = meta["front"].as_str().unwrap_or(SIDES[0]);
        let now = times(&back.turn, facing(front));
        let nearest = SIDES.into_iter().max_by(|a, b| dot(facing(a), now).total_cmp(&dot(facing(b), now)));
        if let Some(nearest) = nearest.filter(|&side| side != front) {
            said.push(format!("  its front is {nearest} there; say so to open it again: --front {nearest}"));
        }
    }
    if new.is_some() {
        said.push("it has no material and no UV map yet".into());
    }
    if saved.bare > 0 {
        said.push(format!("note: {} new faces have no UV yet and are still to be unwrapped", saved.bare));
    }
    if !saved.left.is_empty() {
        said.push(format!("not carried over from the old mesh: {}", saved.left.join(", ")));
    }
    said.extend(saved.notes);
    Ok(said)
}

/// The points that only faces set aside are on, which no command moves: each piece of such faces goes along with its
/// other points, larger and turned as they are, and evenly between them.
fn bring(session: &Session, co: &mut [V3]) {
    let (now, opened) = (still_there(session), &session.opened);
    let aside = session.meta()["joined"]["aside"].as_array().into_iter().flatten();
    let corners = |face: &Value| ids(&face[1]).iter().map(|v| now.get(v).copied()).collect::<Option<Vec<_>>>();
    let cut: Vec<[usize; 3]> = aside.filter_map(corners).flat_map(|face| triangles(opened, &face)).collect();
    let mut beside: BTreeMap<usize, BTreeMap<usize, Vec<usize>>> = BTreeMap::new();
    for (corners, piece) in cut.iter().zip(pieces(opened, &cut)) {
        for k in 0..3 {
            let near = [corners[(k + 1) % 3], corners[(k + 2) % 3]];
            beside.entry(piece).or_default().entry(corners[k]).or_default().extend(near);
        }
    }
    let within = session.mirror.as_ref().map(|mirror| (ALL[mirror.axis], mirror.origin));
    for near in beside.values() {
        let (lone, others): (Vec<usize>, Vec<usize>) = near.keys().partition(|v| session.mesh.faces_of[**v].is_empty());
        if others.iter().all(|&v| co[v] == opened[v]) {
            continue;
        }
        let at = |places: &[V3]| others.iter().map(|&v| places[v]).collect::<Vec<V3>>();
        let pose = Pose::onto(&at(opened), &at(co), within);
        let mut off: HashMap<usize, V3> = others.iter().map(|&v| (v, sub(co[v], pose.at(opened[v])))).collect();
        off.extend(lone.iter().map(|&v| (v, ZERO)));
        // With some in a row it takes a few rounds.
        for _ in 0..ROUNDS {
            for &v in &lone {
                let sum = near[&v].iter().fold(ZERO, |sum, w| add(sum, off[w]));
                off.insert(v, scale(sum, 1.0 / near[&v].len() as f64));
            }
        }
        lone.iter().for_each(|&v| co[v] = add(pose.at(opened[v]), off[&v]));
    }
}

/// The points of the file that the mesh still has, by their numbers there.
pub fn still_there(session: &Session) -> HashMap<usize, usize> {
    let origins = &session.origins;
    let own = (0..session.co.len()).filter(|&v| !origins.images[v]);
    own.filter_map(|v| Some((origins.points[v]?, v))).collect()
}
