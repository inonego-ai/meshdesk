//! What was made before, as the mesh has it now. The folder only keeps which faces each part has and where its points
//! are; the lines between are found again along the border of these faces, so they stay true whatever was moved.

use std::collections::{HashMap, HashSet};

use meshdesk_core::change::{Edit, Lost};
use meshdesk_core::mesh::steps;
use meshdesk_core::session::{Region, Session};
use meshdesk_core::vec3::*;
use serde_json::Value;

use crate::NAME;
use crate::line::{Lines, Pass, Piece, Sides, ends};
use crate::plan::number;

/// What is kept about a part beside its points: for each round of its sides whether the faces are wound along it. No
/// point can have this name.
const ALONG: &str = "wound along";
/// What is kept about a line, to tell it from a selection of the same name.
const LINE: &str = "line of the plan";

#[derive(Default, Clone)]
pub struct Made {
    /// The points that each piece has.
    pub pieces: HashMap<Piece, Vec<usize>>,
    /// The point that each point of the plan is.
    pub seats: HashMap<String, usize>,
}

/// Whether there is a part that was made by that name. A selection of someone else by that name is refused.
pub fn has(session: &Session, part: &str) -> Result<bool, String> {
    if session.region(part).is_err() {
        return Ok(false);
    }
    if session.setting(NAME, part, ALONG).is_null() {
        return Err(format!(
            "there is a selection '{part}' that is not of the plan; drop it or call one of them otherwise"
        ));
    }
    Ok(true)
}

/// Whether a part that was made has this point of the plan, or one across from it on a band.
pub fn has_point(session: &Session, part: &str, name: &str) -> bool {
    let is = |own: &str| own == name || own.strip_prefix(name).is_some_and(|rest| rest.starts_with('.'));
    let settings = session.settings(part).into_iter().filter(|(section, _)| *section == NAME);
    settings.flat_map(|(_, kept)| kept).any(|(own, _)| is(own))
}

/// The points of the mesh that points of the plan are in a part.
pub fn seats(session: &Session, part: &str) -> Vec<usize> {
    let settings = session.settings(part).into_iter().filter(|(section, _)| *section == NAME);
    let names = settings.flat_map(|(_, kept)| kept).map(|(name, _)| name);
    names.filter_map(|name| session.point_setting(NAME, part, name)).flatten().collect()
}

/// The same for a line.
pub fn has_line(session: &Session, line: &str) -> Result<bool, String> {
    match session.region(line) {
        Err(_) => Ok(false),
        Ok(_) if session.setting(NAME, line, LINE) == true => Ok(true),
        Ok(_) => {
            Err(format!("there is a selection '{line}' that is not of the plan; drop it or call one of them otherwise"))
        }
    }
}

/// How many faces all parts have on one half.
pub fn faces(session: &Session) -> usize {
    let made = |name: &String| !session.setting(NAME, name, ALONG).is_null();
    session.regions().iter().filter(|(name, _)| made(name)).map(|(_, region)| region.faces.len()).sum()
}

/// Keep which points a part has.
pub fn keep(edit: &mut Edit, part: &str, seats: &[(String, usize)], along: &[bool]) -> Result<(), String> {
    for (name, v) in seats.iter().filter(|(name, _)| number(name).is_none()) {
        edit.set_point_setting(NAME, part, name, &[*v])?;
    }
    edit.set_setting(NAME, part, ALONG, along.into())
}

pub fn keep_line(edit: &mut Edit, line: &str) -> Result<(), String> {
    edit.set_setting(NAME, line, LINE, true.into())
}

/// Give a selection more points or faces. All that is kept about it stays, and so does its lock.
pub fn grow(edit: &mut Edit, name: &str, region: Region) -> Result<(), String> {
    let before = edit.region(name).ok();
    let region = Region { locked: before.as_ref().is_some_and(|before| before.locked), ..region };
    if before.as_ref() == Some(&region) {
        return Ok(());
    }
    let settings = edit.settings(name).into_iter();
    let kept: Vec<(String, String, Value)> = settings
        .flat_map(|(section, kept)| kept.into_iter().map(move |kept| (section, kept)))
        .map(|(section, (setting, value))| (section.into(), setting.into(), value.clone()))
        .collect();
    // It is all put back right away.
    let _ = edit.set_region(name, Some(&region))?;
    kept.into_iter().try_for_each(|(section, setting, value)| edit.set_setting(&section, name, &setting, value))
}

/// Whether what did not come along is something that knit keeps itself.
pub fn own(lost: &Lost) -> bool {
    matches!(lost, Lost::Setting { section, .. } | Lost::Kept { section, .. } if section == NAME)
}

impl Made {
    /// Take in the pieces around a part that was made.
    pub fn take(&mut self, lines: &mut Lines, part: &str, sides: &Sides) -> Result<(), String> {
        let session = lines.session;
        let next = border(session, &session.region(part)?.faces);
        let along: Vec<bool> = session
            .setting(NAME, part, ALONG)
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(|way| way.as_bool())
            .collect();
        let changed =
            || format!("{part} was made by another plan; make it again with meshdesk knit fill --again {part}");
        let rounds = sides.rounds();
        if along.len() != rounds.len() {
            return Err(changed());
        }
        for (round, along) in rounds.iter().zip(along) {
            let next: HashMap<usize, usize> =
                if along { next.clone() } else { next.iter().map(|(&a, &b)| (b, a)).collect() };
            let seats: Vec<Option<usize>> = round.iter().map(|pass| self.seat(session, part, ends(pass).0)).collect();
            // From one point that is known to the next, and in between to the points that came to the plan since.
            let first = seats.iter().position(Option::is_some).ok_or_else(changed)?;
            let count = round.len();
            let mut from = 0;
            while from < count {
                let long = (1..=count).find(|k| seats[(first + from + k) % count].is_some()).unwrap_or(count);
                let own: Vec<&Pass> = (0..long).map(|k| &round[(first + from + k) % count]).collect();
                let [a, b] = [from, from + long].map(|k| seats[(first + k) % count]);
                let run = a.zip(b).and_then(|(a, b)| way(&next, a, b)).ok_or_else(changed)?;
                self.split(lines, part, &own, &run)?;
                from += long;
            }
        }
        Ok(())
    }

    fn seat(&self, session: &Session, part: &str, name: &str) -> Option<usize> {
        let kept = || session.point_setting(NAME, part, name).and_then(|points| points.first().copied());
        number(name).or_else(kept)
    }

    /// Share a run of points among pieces in a row. The points between them are those nearest to where they were
    /// picked.
    fn split(&mut self, lines: &mut Lines, part: &str, own: &[&Pass], run: &[usize]) -> Result<(), String> {
        let mut from = 0;
        for (k, pass) in own.iter().enumerate() {
            let left = own.len() - 1 - k;
            let to = if left == 0 {
                run.len() - 1
            } else {
                let places = lines.stretch(&pass.0)?.places;
                let at = if pass.1 { places[places.len() - 1] } else { places[0] };
                let far = |k: &usize| distance(lines.session.co[run[*k]], at);
                let name = ends(pass).1;
                let near = (from + 1..run.len() - left).min_by(|a, b| far(a).total_cmp(&far(b)));
                near.ok_or_else(|| format!("{part} has no point left for {name}; make it again with --again {part}"))?
            };
            let mut points = run[from..=to].to_vec();
            self.seats.insert(ends(pass).0.into(), points[0]);
            self.seats.insert(ends(pass).1.into(), points[points.len() - 1]);
            if !pass.1 {
                points.reverse();
            }
            self.pieces.insert(pass.0.clone(), points);
            from = to;
        }
        Ok(())
    }
}

/// For each point on the border of these faces the next one, with the faces to the left.
fn border(session: &Session, faces: &[usize]) -> HashMap<usize, usize> {
    let sides: HashSet<(usize, usize)> = faces.iter().flat_map(|&f| steps(&session.faces[f], true)).collect();
    sides.iter().filter(|(a, b)| !sides.contains(&(*b, *a))).copied().collect()
}

/// From one point to the next until b; all around when they are the same.
fn way(next: &HashMap<usize, usize>, a: usize, b: usize) -> Option<Vec<usize>> {
    let mut run = vec![a];
    loop {
        let to = *next.get(run.last()?)?;
        run.push(to);
        if to == b {
            return Some(run);
        }
        if run.len() > next.len() {
            return None;
        }
    }
}
