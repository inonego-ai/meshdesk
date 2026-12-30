//! The knit: make faces on a source from a plan, give lines of a mesh more or fewer cells, and put rows of faces in
//! along lines. The user says where lines go and which areas lie between them; how many cells everything gets and where
//! the points are is worked out here.

mod change;
mod check;
mod count;
mod fill;
mod ground;
mod line;
mod made;
mod mark;
mod plan;
mod rows;
mod sheet;
mod walk;
mod whole;
mod widen;

use std::collections::{HashMap, HashSet};

use meshdesk_core::args::{Args, Command, Section, WORK};
use meshdesk_core::change::{Edit, Lost};
use meshdesk_core::faces::Worse;
use meshdesk_core::pick;
use meshdesk_core::session::{Body, Region, Session};
use meshdesk_core::vec3::*;
use serde_json::json;

use count::{Counts, Found};
use fill::{Placed, Weave, Woven};
use ground::Ground;
use line::Pick;
use plan::{Course, Line, Part, Plan, Shape};

/// The name of the section, of what it keeps in the folder and of the selection of all faces it made.
const NAME: &str = "knit";

const USAGE: &str = "\
usage: meshdesk knit plan --work <folder> [--from <file>]
       meshdesk knit mark --work <folder> --view <name> --at '<name>=<x>,<y> ...'
       meshdesk knit fill --work <folder> [--again <names>]
       meshdesk knit set <line>=<n> ... --work <folder>
       meshdesk knit add <line> ... --work <folder>

  plan     tell what the plan holds, how many cells everything gets and what is still to mark
      --from     read the plan from this file, in place of the one before
  mark     say where points of the plan are in a picture of the source drawn by meshdesk view
      --view     the name of the picture
      --at       pixels of the picture; what is not named stays
                 <point>=<x>,<y>             a point
                 <line>=<x>,<y>/<x>,<y>      a line that is cut: two places with the part to cut between them
  fill     make the faces of all parts that have none yet and whose points are marked
      --again    make these parts anew; for a point or a line, all parts that use it: a,b
  set      give lines of the plan that have faces another number of cells; rows of faces are split or taken out for it
  add      put a row of faces in along lines of the plan that have faces beside them; a line may turn, and comes back to
           where it began or ends at open borders. The new faces belong to what those on its left belong to";

pub const SECTION: Section = Section {
    name: NAME,
    about: "make faces on a source from a plan, give lines more or fewer cells, and put rows of faces in along lines",
    usage: USAGE,
    commands: COMMANDS,
    marks: Some(mark::draw_marks),
};

const COMMANDS: &[Command] = &[
    Command { name: "plan", words: &[], options: &[WORK, ("--from", "")], switches: &[], run: tell },
    Command {
        name: "mark",
        words: &[],
        options: &[WORK, ("--view", ""), ("--at", "")],
        switches: &[],
        run: mark_places,
    },
    Command { name: "fill", words: &[], options: &[WORK, ("--again", "")], switches: &[], run: fill },
    Command { name: "set", words: &[change::CELLS], options: &[WORK], switches: &[], run: change::set },
    Command { name: "add", words: &[change::ALONG], options: &[WORK], switches: &[], run: change::add },
];

/// How often the faces are counted at most to find how wide cells have to be, and which share of them may be off.
const COUNTED: usize = 12;
const NEAR: f64 = 0.03;
/// How often the lines are laid for that; how they lie depends a little on how wide the cells are.
const LAID: usize = 2;

type Picks = HashMap<String, Vec<Pick>>;

/// The plan that the folder holds.
fn kept_plan(session: &Session) -> Result<Plan, String> {
    let text = session.note(NAME, "plan").as_str();
    Plan::read(text.ok_or("there is no plan yet; begin with meshdesk knit plan --from <file>")?)
}

fn list(names: &[&str]) -> String {
    names.join(", ")
}

// ------------------------------------------------------------ the size of a cell

/// How wide cells were when parts of this plan were first made. None when it asks for another number of faces since.
fn kept_cell(session: &Session, plan: &Plan) -> Option<f64> {
    let kept = session.note(NAME, "cell");
    kept["size"].as_f64().filter(|_| kept["faces"].as_u64().map(|faces| faces as usize) == plan.faces)
}

/// How wide cells are: as kept from when they were first made, or so that the parts of the plan get the faces that it
/// asks for.
fn cell(session: &Session, plan: &Plan, ground: &Ground, picks: &Picks) -> Result<f64, String> {
    if let Some(size) = kept_cell(session, plan) {
        return Ok(size);
    }
    let Some(faces) = plan.faces else {
        let beside: Vec<usize> = plan.of_mesh().into_iter().filter(|&v| v < session.co.len()).collect();
        if beside.is_empty() {
            return Err(
                "the plan does not say how many faces all of it shall have; add a row such as: faces 3000".into()
            );
        }
        let sizes = session.mesh.cell_size(&session.co);
        return Ok(median(&beside.into_iter().map(|v| sizes[v]).collect::<Vec<_>>()));
    };
    check::few_enough(faces)?;
    // Not by the area of the source: it may have an inside, or parts that the plan leaves out.
    let first = (ground.area() / faces as f64).sqrt();
    let everything: Vec<String> = plan.parts.iter().map(|part| part.name.clone()).collect();
    let area = Weave::new(session, plan, ground, picks, first, &everything)?.area()?;
    if area == 0.0 {
        return Ok(first);
    }
    // Sides across from each other share their count, so wide places get fewer cells than their area asks for and
    // narrow ones more. Which way that goes shows when everything is counted.
    let mut cell = (area / faces as f64).sqrt();
    for _ in 0..LAID {
        let mut weave = Weave::new(session, plan, ground, picks, cell, &everything)?;
        cell = nearest_cell(&mut weave, faces as f64 / halves(session) as f64)?;
    }
    Ok(cell)
}

/// How wide cells are when there are as near to so many faces as can be, with the lines as they are laid.
fn nearest_cell(weave: &mut Weave, faces: f64) -> Result<f64, String> {
    let (mut cell, mut best) = (weave.lines.cell, (f64::MAX, weave.lines.cell, 0));
    // Cells that are known to be too small and too large.
    let (mut small, mut large) = (0.0f64, f64::MAX);
    // Where each piece is one cell already, wider ones do not make fewer. What shall be finer is so against cells that
    // there can be.
    let widest = weave.longest()?;
    for _ in 0..COUNTED {
        cell = cell.min(widest);
        weave.lines.cell = cell;
        let counts = Counts::new(&mut weave.lines, &weave.parts, &weave.made.pieces)?;
        let mut count = counts.least(&weave.parts);
        // What is far too many anyway takes long to count.
        if check::few_enough(count).is_ok() {
            let Ok(found) = counts.found() else { break };
            count = count::faces(&weave.sizes(&found)?);
        }
        let share = count as f64 / faces;
        let off = share.ln().abs();
        if off < best.0 {
            best = (off, cell, count);
        }
        if off < NEAR || (share > 1.0 && cell == widest) {
            break;
        }
        if share > 1.0 { small = small.max(cell) } else { large = large.min(cell) }
        let next = cell * share.sqrt();
        // The number of faces goes in steps, so the next guess may lie outside of what is known.
        cell = if small < next && next < large { next } else { (small * large).sqrt() };
    }
    // Counts that the plan gives stay, however wide the cells are.
    check::few_enough(best.2.saturating_mul(halves(weave.lines.session)))?;
    Ok(best.1)
}

/// Both halves count.
fn halves(session: &Session) -> usize {
    if session.mirror.is_some() { 2 } else { 1 }
}

// ------------------------------------------------------------ plan

fn tell(args: &Args) -> Result<Vec<String>, String> {
    let work = args.need("--work")?;
    let Some(path) = args.get("--from") else { return told(&Session::open(work)?) };
    let text = std::fs::read_to_string(path).map_err(|e| format!("{path}: {e}"))?;
    Plan::read(&text).map_err(|e| format!("{path}: {e}"))?;
    let mut edit = Session::edit(work)?;
    edit.set_note(NAME, "plan", text.into());
    let said = told(&edit);
    // The plan is as it was written, so it is kept also when it does not work out yet.
    edit.commit("knit plan")?;
    said.map_err(|e| format!("the plan was read, but does not work out: {e}"))
}

/// The plan as it is: what is made, what can be and what is still to mark.
fn told(session: &Session) -> Result<Vec<String>, String> {
    let plan = kept_plan(session)?;
    let picks = mark::picks(session, &plan)?;
    let mut said = Vec::new();
    for Line { name, course, .. } in &plan.lines {
        if let Course::Mesh { points, closed } = course {
            said.push(match line::on_mesh(session, points, *closed) {
                Ok(points) => format!("  line {name}: {} cells of the mesh", points.len() - usize::from(!closed)),
                Err(why) => format!("  line {name}: {why}"),
            });
        }
    }
    if plan.parts.is_empty() && plan.picked().next().is_none() {
        return Ok(said);
    }
    let of_mesh = std::mem::take(&mut said);
    let ground = Ground::new(session, mark::side(session, &plan, &picks))?;
    let cell = cell(session, &plan, &ground, &picks)?;
    let mut weave = Weave::new(session, &plan, &ground, &picks, cell, &[])?;
    let counts = weave.counts()?;
    let found = counts.found();
    let (halves, digits) = (halves(session), decimals(cell));
    let sizes = match &found {
        Ok(found) => Some(weave.sizes(found)?),
        Err(_) => None,
    };
    let now: usize = made(&weave).into_iter().map(|k| faces_of(session, &weave, k)).sum();
    let all = sizes.as_ref().map(|sizes| {
        let one = |k: usize| match weave.parts[k].made {
            true => faces_of(session, &weave, k),
            false => sizes[k].0 * sizes[k].1 * halves,
        };
        (0..sizes.len()).map(one).sum::<usize>()
    });
    let mut first = format!("{now} faces are made");
    if let Some(all) = all {
        first += &format!(", {all} when all that is marked is filled");
    }
    first += &plan.faces.map_or(String::new(), |faces| format!("; the plan asks for {faces}"));
    said.push(format!("{first}. Cells are about {cell:.digits$} wide"));
    for part in &plan.parts {
        let kind = if matches!(part.shape, Shape::Region { .. }) { "region" } else { "band" };
        let Some(k) = weave.parts.iter().position(|laid| laid.part.name == part.name) else {
            let missing = missing(&plan, part, &picks).unwrap_or_default();
            said.push(format!("  {kind} {}: still to mark: {}", part.name, missing.join(", ")));
            continue;
        };
        let made = weave.parts[k].made;
        let there = faces_of(session, &weave, k);
        let size = match sizes.as_ref().map(|sizes| sizes[k]) {
            // A row that turns inside of it leaves no rows and columns to tell.
            Some((across, rows)) if made && across * rows * halves != there => format!("{there} faces, "),
            Some((across, rows)) => format!("{across} x {rows} cells, "),
            None => String::new(),
        };
        said.push(format!("  {kind} {}: {size}{}", part.name, if made { "made" } else { "not made yet" }));
    }
    said.extend(of_mesh);
    if let Ok(found) = &found {
        for line in plan.lines.iter().filter(|line| !matches!(line.course, Course::Mesh { .. })) {
            let Ok(pieces) = weave.lines.pieces(&line.name) else { continue };
            if let Some(cells) = pieces.iter().map(|piece| found.get(piece)).sum::<Option<usize>>() {
                // First what `count` stands for, which `set` takes too.
                let cells = match (weave.lines.halved(&line.name)?, &line.course) {
                    (true, Course::Cut) => format!("{} cells around both halves", cells * 2),
                    (true, _) => format!("{cells} cells, {} around both halves", cells * 2),
                    (false, _) => format!("{cells} cells"),
                };
                said.push(format!("  line {}: {cells}", line.name));
            }
        }
        said.extend(spread_out(&mut weave, found)?);
    }
    said.append(&mut weave.lines.said);
    let unused = |name: &&str| !picks.contains_key(*name);
    let missing: Vec<&str> = plan.picked().filter(unused).collect();
    if !missing.is_empty() {
        said.push(format!("still to mark: {}", list(&missing)));
    }
    if let Err(wrong) = found {
        said.push(stuck(session, &weave, &counts, &wrong));
    }
    Ok(said)
}

/// The parts that have faces that stay.
fn made(weave: &Weave) -> Vec<usize> {
    (0..weave.parts.len()).filter(|&k| weave.parts[k].made).collect()
}

/// How many faces a part has, on both halves.
fn faces_of(session: &Session, weave: &Weave, k: usize) -> usize {
    session.region(&weave.parts[k].part.name).map_or(0, |region| region.faces.len()) * halves(session)
}

fn stuck(session: &Session, weave: &Weave, counts: &count::Counts, wrong: &[usize]) -> String {
    let made: Vec<(usize, usize)> = made(weave).into_iter().map(|k| (k, faces_of(session, weave, k))).collect();
    let again = |&k: &usize| !weave.parts[k].made && session.region(&weave.parts[k].part.name).is_ok();
    let again: Vec<usize> = (0..weave.parts.len()).filter(again).collect();
    counts.stuck(wrong, &weave.parts, &made, &again, |name| locked(session, name))
}

/// Whether a part has faces that are locked, so that it is not made again.
fn locked(session: &Session, part: &str) -> bool {
    session.region(part).is_ok_and(|region| region.locked)
}

/// Which parts get more cells because others are finer.
fn spread_out(weave: &mut Weave, found: &Found) -> Result<Option<String>, String> {
    let finer =
        |weave: &Weave, k: usize| matches!(weave.parts[k].part.shape, Shape::Region { finer, .. } if finer > 1.0);
    let open = |weave: &Weave| (0..weave.parts.len()).filter(|&k| finer(weave, k) && !weave.parts[k].made).count();
    if open(weave) == 0 {
        return Ok(None);
    }
    let Ok(even) = weave.counts()?.even() else { return Ok(None) };
    let (with, without) = (weave.sizes(found)?, weave.sizes(&even)?);
    let grown: Vec<String> = (0..with.len())
        .filter(|&k| !finer(weave, k) && with[k].0 * with[k].1 > without[k].0 * without[k].1)
        .map(|k| {
            format!(
                "{} ({} faces instead of {})",
                weave.parts[k].part.name,
                with[k].0 * with[k].1,
                without[k].0 * without[k].1
            )
        })
        .collect();
    Ok((!grown.is_empty()).then(|| {
        format!("lines go on beyond what is finer, so these also get more cells, on one half: {}", grown.join(", "))
    }))
}

// ------------------------------------------------------------ mark

fn mark_places(args: &Args) -> Result<Vec<String>, String> {
    let mut edit = Session::edit(args.need("--work")?)?;
    let plan = kept_plan(&edit)?;
    let said = mark::mark(&mut edit, &plan, args.get("--view"), &pick::read(args.need("--at")?)?)?;
    edit.commit("knit mark")?;
    Ok(said)
}

// ------------------------------------------------------------ fill

/// A line of the plan as far as it is made, by the numbers that `Woven` has for its points.
struct MadeLine {
    name: String,
    points: Vec<usize>,
    /// Whether that is all of it.
    whole: bool,
    closed: bool,
    sharp: Vec<usize>,
}

/// What a fill makes, before anything is changed.
struct Filled {
    woven: Woven,
    placed: Placed,
    /// The parts that get their faces, and their points of the plan.
    parts: Vec<(String, Vec<(String, usize)>)>,
    lines: Vec<MadeLine>,
    cell: f64,
    side: f64,
}

fn fill(args: &Args) -> Result<Vec<String>, String> {
    let mut edit = Session::edit(args.need("--work")?)?;
    let plan = kept_plan(&edit)?;
    let picks = mark::picks(&edit, &plan)?;
    let mut again = Vec::new();
    for name in args.get("--again").unwrap_or_default().split(',').map(str::trim).filter(|name| !name.is_empty()) {
        again.extend(mark::users(&edit, &plan, name)?);
    }
    let locked: Vec<&str> = again.iter().map(String::as_str).filter(|name| locked(&edit, name)).collect();
    if !locked.is_empty() {
        let locked = list(&locked);
        return Err(format!(
            "nothing was changed: {locked} would be made again, but are locked; meshdesk unlock opens them"
        ));
    }
    let waits = |name: &str, missing: Vec<String>| format!("{name} waits for {}", missing.join(", "));
    let mut waits: Vec<String> =
        plan.parts.iter().filter_map(|part| Some(waits(&part.name, missing(&plan, part, &picks)?))).collect();
    if let (Some(faces), None, false) = (plan.faces, kept_cell(&edit, &plan), waits.is_empty()) {
        waits.push(format!(
            "cells are as wide as {faces} faces need for what is marked by now; what waits comes on top"
        ));
    }
    let Some(filled) = filled(&edit, &plan, &picks, &again)? else {
        return Ok(
            [vec!["there is nothing to fill: every part whose points are marked is made".into()], waits].concat()
        );
    };
    let mut said = keep(&mut edit, &plan, &again, filled)?;
    said.extend(edit.commit("knit fill")?.worse.iter().map(Worse::to_string));
    Ok([said, waits].concat())
}

/// What still has to be marked for a part; None when nothing is missing.
fn missing(plan: &Plan, part: &Part, picks: &Picks) -> Option<Vec<String>> {
    let missing = plan.needs(part).into_iter().filter(|name| !picks.contains_key(*name));
    Some(missing.map(String::from).collect()).filter(|missing: &Vec<String>| !missing.is_empty())
}

/// Make what can be made; None when there is nothing.
fn filled(session: &Session, plan: &Plan, picks: &Picks, again: &[String]) -> Result<Option<Filled>, String> {
    let side = mark::side(session, plan, picks);
    let ground = Ground::new(session, side)?;
    let cell = cell(session, plan, &ground, picks)?;
    let mut weave = Weave::new(session, plan, &ground, picks, cell, again)?;
    if weave.parts.iter().all(|laid| laid.made) {
        return Ok(None);
    }
    let counts = weave.counts()?;
    let found = counts.found().map_err(|wrong| stuck(session, &weave, &counts, &wrong))?;
    let woven = weave.faces(&found)?;
    let placed = woven.placed(session, &weave.leaving())?;
    check::look(session, &weave.parts, &woven, &placed.mesh)?;
    let mut lines = Vec::new();
    for name in plan.all_lines() {
        // Lines that wait for places have nothing that is made.
        let Ok(pieces) = weave.lines.pieces(&name) else { continue };
        let (points, whole) = woven.line(&pieces);
        if !points.is_empty() {
            made::has_line(session, &name)?;
            let closed = weave.lines.lay(&name)?.closed;
            let sharp = plan.sharp(&name).iter().filter_map(|name| woven.made.seats.get(name).copied()).collect();
            lines.push(MadeLine { name, points, whole, closed, sharp });
        }
    }
    let part = |(k, _): &(usize, _)| (weave.parts[*k].part.name.clone(), weave.seats(*k, &woven.made));
    let parts = woven.faces.iter().map(part).collect();
    Ok(Some(Filled { parts, lines, cell, side, woven, placed }))
}

/// Put what was made into the mesh, with the names of all parts and lines, and tell about it.
fn keep(edit: &mut Edit, plan: &Plan, again: &[String], filled: Filled) -> Result<Vec<String>, String> {
    let Filled { woven, placed: Placed { mesh, faces, numbers }, parts, lines, cell, side } = filled;
    let mut lost = Vec::new();
    // What is made again goes with all that is kept about it, before its faces do.
    for name in again {
        if edit.region(name).is_ok() {
            lost.extend(edit.set_region(name, None)?.iter().filter(|lost| !made::own(lost)).map(ToString::to_string));
        }
    }
    let same = mesh.points_to.iter().enumerate().take_while(|(v, to)| **to == Some(*v)).count();
    let moved = mesh.points_to[same..].iter().any(Option::is_some);
    let text = edit.note(NAME, "plan").as_str().unwrap_or_default();
    let (text, gone) = plan::renumbered(text, &mesh.points_to);
    // These get their names back below, with all that belongs to them; only what others keep about one can be lost.
    let others = |name: &str| edit.settings(name).iter().any(|(section, _)| *section != NAME);
    let back = lines.iter().map(|line| line.name.clone()).chain([NAME.into()]);
    let bare: Vec<String> = back.filter(|name| !others(name)).collect();
    let mut unnamed = edit.rebuild(mesh)?;
    unnamed.retain(|lost| match lost {
        Lost::Name { name } => !bare.contains(name),
        Lost::Rim { name } => !lines.iter().any(|line| line.name == *name),
        _ => true,
    });
    edit.set_note(NAME, "plan", text.into());
    edit.set_note(NAME, "cell", json!({"size": cell, "faces": plan.faces}));
    edit.set_note(NAME, "side", side.into());

    let mut all = edit.region(NAME).unwrap_or_default();
    let number = |v: &usize| numbers[*v];
    for (((name, seats), faces), along) in parts.iter().zip(&faces).zip(&woven.along) {
        let region = Region { faces: faces.clone(), ..Region::default() };
        lost.extend(edit.set_region(name, Some(&region))?.iter().map(ToString::to_string));
        let seats: Vec<(String, usize)> =
            seats.iter().filter_map(|(name, v)| Some((name.clone(), number(v)?))).collect();
        made::keep(edit, name, &seats, along)?;
        all.faces.extend(faces);
    }
    all.faces.sort_unstable();
    for line in lines {
        let points: Vec<usize> = line.points.iter().filter_map(number).collect();
        let joints: Vec<usize> = line.sharp.iter().filter_map(number).collect();
        let mut region = Region { joints, closed: line.whole && line.closed, ..Region::default() };
        match line.whole {
            true if line.closed => region.rim = points[..points.len() - 1].to_vec(),
            true => region.rim = points,
            false => region.points = once(points),
        }
        made::grow(edit, &line.name, region)?;
        made::keep_line(edit, &line.name)?;
    }
    made::grow(edit, NAME, all)?;
    let made = made::faces(edit) * halves(edit);

    let new = faces.iter().map(Vec::len).sum::<usize>() * halves(edit);
    let names: Vec<&str> = parts.iter().map(|part| part.0.as_str()).collect();
    let digits = decimals(cell);
    let asked = plan.faces.map_or(String::new(), |faces| format!("; the plan asks for {faces}"));
    let source = edit.source.as_ref().map(|_| edit.triangles_of(Body::Source).len());
    let source = source.map_or(String::new(), |count| format!("; the source has {count} triangles"));
    let mut said = vec![
        format!("filled {}: {new} faces, about {cell:.digits$} wide", list(&names)),
        format!("{made} faces are made by now{asked}{source}"),
    ];
    said.extend(woven.said);
    if moved {
        said.push(format!("points from {same} on have other numbers now"));
    }
    if gone > 0 {
        said.push(format!("{gone} points that the plan names by number are gone; give the plan again"));
    }
    said.extend(lost);
    said.extend(unnamed.iter().map(Lost::to_string));
    Ok(said)
}

fn once(points: Vec<usize>) -> Vec<usize> {
    let mut seen = HashSet::new();
    points.into_iter().filter(|&v| seen.insert(v)).collect()
}
