//! The comb: tidy the edge flow of an existing quad mesh. Points move; faces are never added or removed.

mod area;
mod curve;
mod lines;
mod outline;
mod reference;
mod report;
mod solve;

use area::Area;
use meshdesk_core::args::{Args, Command, Section, WORK};
use meshdesk_core::change::Edit;
use meshdesk_core::faces::{CROSSED, LAPPED, Worse};
use meshdesk_core::mesh::steps;
use meshdesk_core::session::{Marks, Region, Session};
use meshdesk_core::vec3::*;
use meshdesk_solve::aim::Reached;
use meshdesk_solve::card::trouble;
use meshdesk_solve::stay::note;
use report::{KINDS, LEGEND, Report};

/// The name of the section, and of what it keeps in the folder.
const NAME: &str = "comb";

const USAGE: &str = "usage: meshdesk comb check --work <folder> [--region <name>] [--top <n>]
       meshdesk comb tidy  --work <folder> --region <name> [--processor]

  --work       working folder made by meshdesk open
  --region     a selection made with meshdesk select; check looks at the whole mesh without one
  --breaks     points where lines may turn, such as corners: 12,34 (remembered per region)
  --loose      selections that are not from the source model, so not held on it: a,b (remembered; '' for none)
  --margin     rows beyond the selection that move with it (4)
  --top        places listed per value (8)
  --processor  leave the graphics card out of it";

pub const SECTION: Section =
    Section { name: NAME, about: "tidy the edge flow of a quad mesh", usage: USAGE, commands: COMMANDS, marks: None };

const COMMANDS: &[Command] = &[
    Command {
        name: "check",
        words: &[],
        options: &[WORK, ("--region", ""), ("--breaks", ""), ("--loose", ""), ("--margin", "4"), ("--top", "8")],
        switches: &[],
        run: check,
    },
    Command {
        name: "tidy",
        words: &[],
        options: &[WORK, ("--region", ""), ("--breaks", ""), ("--loose", ""), ("--margin", "4")],
        switches: &["--processor"],
        run: tidy,
    },
];

/// Keep the breaks and loose selections that are given for the next time.
fn keep(edit: &mut Edit, args: &Args) -> Result<(), String> {
    if let Some(text) = args.get("--loose") {
        let names: Vec<&str> = text.split(',').map(str::trim).filter(|name| !name.is_empty()).collect();
        names.iter().try_for_each(|name| edit.region(name).map(drop))?;
        for (name, _) in edit.regions() {
            let named = names.contains(&name.as_str());
            if named != (edit.setting(NAME, &name, "loose") == true) {
                edit.set_setting(NAME, &name, "loose", named.into())?;
            }
        }
    }
    if let (Some(text), Some(name)) = (args.get("--breaks"), args.get("--region")) {
        edit.set_point_setting(NAME, name, "breaks", &edit.points(text)?)?;
    }
    Ok(())
}

/// The area that the options name, with what is kept about it.
fn area<'a>(session: &'a Session, args: &Args) -> Result<Area<'a>, String> {
    let margin = args.number("--margin")?;
    let kept = |(name, _): &(String, Region)| session.setting(NAME, name, "loose") == true;
    let loose: Vec<Region> = session.regions().into_iter().filter(kept).map(|(_, region)| region).collect();
    let Some(name) = args.get("--region") else {
        // There is no name to keep them for.
        let breaks = args.get("--breaks").map(|text| session.points(text)).transpose()?;
        return Area::new(session, None, &breaks.unwrap_or_default(), &loose, margin);
    };
    let region = session.region(name)?;
    Area::new(session, Some(&region), &kept_breaks(session, name, &region), &loose, margin)
}

/// The breaks given for a region before, or else the points where the lines of its rim meet.
fn kept_breaks(session: &Session, name: &str, region: &Region) -> Vec<usize> {
    session.point_setting(NAME, name, "breaks").unwrap_or_else(|| region.joints.clone())
}

fn check(args: &Args) -> Result<Vec<String>, String> {
    let work = args.need("--work")?;
    if args.get("--breaks").is_none() && args.get("--loose").is_none() {
        return looked(&Session::open(work)?, args);
    }
    let mut edit = Session::edit(work)?;
    keep(&mut edit, args)?;
    let said = looked(&edit, args)?;
    edit.commit("comb check, what to keep")?;
    Ok(said)
}

/// What there is to say about the mesh as it is; marks show the places.
fn looked(session: &Session, args: &Args) -> Result<Vec<String>, String> {
    let (area, top) = (&area(session, args)?, args.number("--top")?);
    let mut said = Vec::new();
    let (now, then) = (Report::new(area, &session.co), Report::new(area, &session.opened));
    let looked_at = area.moving.iter().filter(|&&moving| moving).count();
    said.push(format!("{looked_at} points looked at, margin rows included (as opened in brackets)"));
    for kind in KINDS {
        said.push(format!("{}: {} [{}]", kind.name(), now.off(kind).len(), then.off(kind).len()));
        for off in now.off(kind).iter().take(top) {
            let points: Vec<_> = off.points.iter().map(usize::to_string).collect();
            said.push(format!("  {}: {:.0}", points.join("-"), off.amount));
        }
    }
    let listed = &now.turned[..now.turned.len().min(top)];
    said.push(format!("points that turn back: {} [{}] {listed:?}", now.turned.len(), then.turned.len()));
    let (a, b) = (&now.faults, &then.faults);
    said.push(format!("faces pressed flat: {} [{}]", a.flat.len(), b.flat.len()));
    said.extend(a.flat.iter().take(top).map(|corner| format!("  at point {}: {:.0}", corner.at, corner.angle)));
    said.push(format!("faces folded: {} [{}]", a.folded.len(), b.folded.len()));
    said.extend(a.folded.iter().take(top).map(|fold| format!("  {:?}: {:.0}", fold.quad, fold.degrees())));
    let over = &a.over[..a.over.len().min(top)];
    said.push(format!("faces turned over: {} [{}] {over:?}", a.over.len(), b.over.len()));
    for (what, now, then) in [(CROSSED, &a.crossed, &b.crossed), (LAPPED, &a.lapped, &b.lapped)] {
        said.push(format!("{what}: {} [{}] {:?}", now.len(), then.len(), &now[..now.len().min(top)]));
    }
    if let (Some(now), Some(then)) = (now.shortest, then.shortest) {
        said.push(format!("shortest edge, of the usual: {now:.2} [{then:.2}]"));
    }
    let ((point, cells), (point_then, cells_then)) = (now.farthest, then.farthest);
    said.push(format!(
        "farthest from its shape, in cells: {cells:.2} at point {point} [{cells_then:.2} at {point_then}]"
    ));
    session.write_marks(NAME, LEGEND, &[(&session.opened, then.marks()), (&session.co, now.marks())])?;
    said.extend(now.advice());
    said.push("numbers only point at places; look at them with meshdesk view --marks comb".into());
    Ok(said)
}

fn tidy(args: &Args) -> Result<Vec<String>, String> {
    let mut edit = Session::edit(args.need("--work")?)?;
    let name = args.need("--region")?;
    keep(&mut edit, args)?;
    let Solved { co, mut said, marks } = solved(&area(&edit, args)?, !args.has("--processor"))?;
    let moved = co != edit.co;
    edit.change(co)?;
    let [opened, now] = marks;
    edit.write_marks(NAME, LEGEND, &[(&edit.opened, opened), (&edit.co, now)])?;
    // Last, so that an error always means that nothing was changed.
    let done = edit.commit(&format!("comb tidy {name}"))?;
    if !moved {
        said.push("nothing moved; the mesh is as it was".into());
        return Ok(said);
    }
    // The report is about the region, this about all that moved with it, such as the other half.
    said.extend(done.worse.iter().map(|worse| format!("in the whole mesh, {worse}")));
    said.push(format!(
        "applied. Compare with: meshdesk view --region {name} --compare | take it back with: meshdesk undo"
    ));
    Ok(said)
}

/// What tidying an area came to.
struct Solved {
    co: Vec<V3>,
    said: Vec<String>,
    /// For the mesh as it was opened, and as it is with the new points.
    marks: [Marks; 2],
}

/// The new points of an area and what changed. With `card` the graphics card finds them, where there is one.
fn solved(area: &Area, card: bool) -> Result<Solved, String> {
    let mut said = Vec::new();
    let session = area.session;
    let free = area.free();
    if free.is_empty() {
        let locks = session.locks_on(|v| area.goes(v) && session.locked[v]);
        let why = match locks.is_empty() {
            true => "all are on open borders or breaks, or have no face".into(),
            false => format!("it is locked by {}; meshdesk unlock opens it", locks.join(", ")),
        };
        return Err(format!("no point in this region is free to move: {why}"));
    }
    let Reached { co, stuck, short, card } = solve::tidy(area, &free, card)
        .map_err(|why| format!("{why}. Nothing was changed; tidy a smaller region"))?;

    let (old, new) = (Report::new(area, &session.co), Report::new(area, &co));
    let cells = (0..co.len()).map(|v| distance(co[v], session.co[v]) / area.size[v]);
    let moved: Vec<f64> = cells.filter(|&cells| cells > 1e-7).collect();
    let mean = moved.iter().fold(0.0, |sum, cells| sum + cells) / moved.len().max(1) as f64;
    let most = moved.iter().copied().fold(0.0, f64::max);
    said.push(format!("moved {} points: mean {mean:.2}, max {most:.2} cells", moved.len()));
    said.push(format!("solved on: {}", card.as_deref().unwrap_or("the processor")));
    if let Some(why) = trouble() {
        said.push(format!("the graphics card did not go on: {why}"));
    }
    said.extend(note().map(str::to_string));
    if !stuck.is_empty() {
        let listed = &stuck[..stuck.len().min(12)];
        said.push(format!("points that could not go on, or something there would break: {} {listed:?}", stuck.len()));
    }
    if short {
        let why = "so many parts are in each other's way here that to go on takes more than 1 GB";
        said.push(format!("ended early: {why}. A smaller region goes further"));
    }
    let mut worse = Vec::new();
    for kind in KINDS {
        let (before, after) = (old.off(kind).len(), new.off(kind).len());
        said.push(format!("{}: {before} -> {after}", kind.name()));
        if after > before {
            worse.push(format!("worse: {}, points {:?}", kind.name(), new.worst(kind, 6)));
        }
    }
    said.push(format!("points that turn back: {} -> {}", old.turned.len(), new.turned.len()));
    if new.turned.len() > old.turned.len() {
        worse.push(format!("worse: points that turn back {:?}", &new.turned[..new.turned.len().min(6)]));
    }
    let (a, b) = (&old.faults, &new.faults);
    said.push(format!("faces pressed flat: {} -> {}", a.flat.len(), b.flat.len()));
    said.push(format!("faces folded: {} -> {}", a.folded.len(), b.folded.len()));
    said.push(format!("faces turned over: {} -> {}", a.over.len(), b.over.len()));
    said.push(format!("{CROSSED}: {} -> {}", a.crossed.len(), b.crossed.len()));
    said.push(format!("{LAPPED}: {} -> {}", a.lapped.len(), b.lapped.len()));
    worse.extend(b.risen(a, Some).iter().map(Worse::to_string));
    if let (Some(old), Some(new)) = (old.shortest, new.shortest) {
        said.push(format!("shortest edge, of the usual: {old:.2} -> {new:.2}"));
        if new < old * 0.9 {
            worse.push("worse: shortest edge".into());
        }
    }
    let (point, far) = new.farthest;
    said.push(format!("farthest from its shape, in cells: {:.2} -> {far:.2} (point {point})", old.farthest.1));
    if far > old.farthest.1 + 0.1 {
        worse.push(format!("worse: distance from the shape at point {point}"));
    }
    if let Some(change) = rim_change(area, &co) {
        said.push(format!("overall rim shape changed by {change:.2} cells"));
    }
    let marks = [Report::new(area, &session.opened).marks(), new.marks()];
    said.extend(worse);
    said.extend(old.advice());
    Ok(Solved { co, said, marks })
}

/// How far the curve of the rim moved, in cells: measured from line to line, not from point to point.
fn rim_change(area: &Area, co: &[V3]) -> Option<f64> {
    let samples = |co: &[V3], points: &[usize], closed: bool| -> Vec<V3> {
        let line: Vec<V3> = points.iter().map(|&v| co[v]).collect();
        let between = |(a, b)| (0..12).map(move |k| add(a, scale(sub(b, a), k as f64 / 11.0)));
        steps(&outline::through(&line, closed), closed).into_iter().flat_map(between).collect()
    };
    let far = |from: &[V3], to: &[V3]| {
        let nearest = |&p: &V3| to.iter().map(|&q| distance(p, q)).fold(f64::MAX, f64::min);
        from.iter().map(nearest).fold(0.0, f64::max)
    };
    let pieces = area.rim_pieces();
    let change = |piece: &lines::Run<usize>| {
        let old = samples(&area.session.co, &piece.items, piece.closed);
        let new = samples(co, &piece.items, piece.closed);
        let cells: Vec<f64> = piece.items.iter().map(|&v| area.size[v]).collect();
        far(&old, &new).max(far(&new, &old)) / median(&cells)
    };
    pieces.iter().filter(|piece| piece.items.len() >= 4).map(change).reduce(f64::max)
}
