//! The mold: named points on a shape, found by rules that the user gives. Measure by them, change the shape by moving
//! them, and fit a mesh onto another model by them.

mod cloth;
mod curve;
mod cut;
mod dense;
mod find;
mod fit;
mod follow;
mod ground;
mod line;
mod lumps;
mod marked;
mod middle;
mod net;
mod pair;
mod parts;
mod pocket;
mod proud;
mod rim;
mod rows;
mod rules;
mod spread;

use std::collections::HashMap;

use meshdesk_core::args::{Args, Command, Section, WORK};
use meshdesk_core::camera::SIDES;
use meshdesk_core::faces::Worse;
use meshdesk_core::pick::{self, At};
use meshdesk_core::session::{Body, Session};
use meshdesk_core::vec3::*;
use meshdesk_solve::way::toward;

use follow::Told;
use marked::Marked;
use rules::{Course, Rules, Way, way};

/// The name of the section, and of what it keeps in the folder.
const NAME: &str = "mold";

/// Units: how far a place on the mesh that looks the same way as one of the source may be from it.
const REACH: f64 = 0.3;
/// Units: a point that the rules find this far from where it was moved to is told.
const ELSEWHERE: f64 = 0.05;
/// How far off a point may end, of the way it was told to go, before it is told.
const OFF: f64 = 0.1;

const USAGE: &str = "\
usage: meshdesk mold mark    --work <folder> --view <name> --at '<point>=<x>,<y> ...' [--rules <file>] [--drop <names>]
       meshdesk mold measure --work <folder> [--against <file>]
       meshdesk mold move <point> --work <folder> --by <way>=<n>,... | --to <share> | --scale <n>  [--alone]
       meshdesk mold fit     --work <folder>

  mark     say roughly where points are in a picture drawn by meshdesk view; the rules find them exactly
      --rules    the sheet that says how each point is found (remembered)
      --view     the name of the picture; it says whether the points are those of the mesh or of the source
      --at       pixels of the picture; points that are not named stay
                 <line>=<x>,<y>/<x>,<y>/...  a line, through several places
                 <point>=#<number>           a point of the mesh by its number, without a picture
      --front    -y|+y|-x|+x: the side that is the front of the source, where that is not the one of the mesh
      --drop     forget what was picked for these points, lines or rims, on the mesh and on the source: a,b
  measure  distances and shares between the points
      --against  a file with lines '<point> <low> <high>' to compare the shares with
  move     move a point or a rim of the mesh; the rules say what follows, and the surface between goes along smoothly
      --by       units to the front, back, up, down, out (away from the middle) or in: front=0.05,up=-0.03
      --to       the share of the way that measure shows for the point
      --scale    how much larger a rim becomes; what is in it goes along. It may be given together with --by
      --alone    no other point follows, whatever the rules say
  fit      put the mesh on the source by the points and lines that are marked on both";

pub const SECTION: Section = Section {
    name: NAME,
    about: "measure and change a shape by named points",
    usage: USAGE,
    commands: COMMANDS,
    marks: Some(|work| marked::draw_marks(&Session::open(work)?)),
};

const COMMANDS: &[Command] = &[
    Command {
        name: "mark",
        words: &[],
        options: &[WORK, ("--rules", ""), ("--view", ""), ("--at", ""), ("--front", ""), ("--drop", "")],
        switches: &[],
        run: mark,
    },
    Command {
        name: "measure",
        words: &[],
        options: &[WORK, ("--against", "")],
        switches: &[],
        run: measure,
    },
    Command {
        name: "move",
        words: &["point"],
        options: &[WORK, ("--by", ""), ("--to", ""), ("--scale", "")],
        switches: &["--alone"],
        run: move_point,
    },
    Command { name: "fit", words: &[], options: &[WORK], switches: &[], run: fit_on },
];

/// The points and lines of the rules that places are given for.
fn picked(text: &str, rules: &Rules) -> Result<Vec<(String, Vec<At>)>, String> {
    let known: Vec<&str> = rules.picked().collect();
    let takes = |(name, places): &(String, Vec<At>)| -> Result<(), String> {
        let name = name.as_str();
        let line = rules.curve(name).is_some();
        if line && places.len() < 2 {
            return Err(format!("{name} is a line and takes several places: {name}=<x>,<y>/<x>,<y>/..."));
        }
        if !line && places.len() > 1 {
            return Err(format!("{name} is a point and takes one place"));
        }
        let of_rim = rules.curve(name).and_then(|curve| match &curve.course {
            Course::Inner(rim) | Course::Outer(rim) => rules.rim_of(rim),
            _ => None,
        });
        if let Some(rim) = of_rim {
            return Err(format!("{name} goes around {}; pick {} instead", rim.name, rim.ends.join(", ")));
        }
        if !known.contains(&name) && !line {
            return Err(match rules.names().any(|known| known == name) {
                true => format!("{name} is found from other points and need not be picked"),
                false => format!("the rules have no point {name}; to pick are: {}", known.join(", ")),
            });
        }
        Ok(())
    };
    let picked = pick::read(text)?;
    picked.iter().try_for_each(takes)?;
    Ok(picked)
}

fn mark(args: &Args) -> Result<Vec<String>, String> {
    let mut edit = Session::edit(args.need("--work")?)?;
    let mut said = Vec::new();
    if let Some(path) = args.get("--rules") {
        let text = std::fs::read_to_string(path).map_err(|e| format!("{path}: {e}"))?;
        marked::take_rules(&mut edit, text)?;
    }
    if let Some(names) = args.get("--drop") {
        said.extend(marked::drop(&mut edit, names)?);
    }
    let front = args.get("--front").map(|_| args.one_of("--front", &SIDES)).transpose()?;
    // Alone, new rules or a dropped point say enough; a picture or a front says how to read --at.
    let alone = args.has("--rules") || args.has("--drop");
    if args.has("--at") || args.has("--view") || front.is_some() || !alone {
        let picked = picked(args.need("--at")?, &marked::rules(&edit)?)?;
        said.extend(marked::mark(&mut edit, args.get("--view"), front, &picked)?);
    }
    said.extend(marked::waiting(&edit, &marked::rules(&edit)?));
    said.extend(marked::lost(&edit)?);
    edit.commit("mold mark")?;
    said.push("look whether they are where they should be: meshdesk view --marks mold".into());
    Ok(said)
}

/// What a point is compared with: from where to where its share may be.
fn ranges(path: &str) -> Result<HashMap<String, [f64; 2]>, String> {
    let text = std::fs::read_to_string(path).map_err(|e| format!("{path}: {e}"))?;
    let lines = text.lines().map(|line| line.split('#').next().unwrap_or_default());
    let lines = lines.map(|line| line.split_whitespace().collect::<Vec<_>>()).filter(|words| !words.is_empty());
    let range = |words: Vec<&str>| {
        let numbers: Vec<f64> = words[1..].iter().filter_map(|word| word.parse().ok()).collect();
        let range = <[f64; 2]>::try_from(numbers).ok().filter(|_| words.len() == 3);
        let range = range.ok_or_else(|| format!("{path}: '{}' is not <point> <low> <high>", words.join(" ")))?;
        if range[0] > range[1] {
            return Err(format!("{path}: in '{}' the low end is above the high one", words.join(" ")));
        }
        Ok((words[0].to_string(), range))
    };
    lines.map(range).collect()
}

fn measure(args: &Args) -> Result<Vec<String>, String> {
    let session = Session::open(args.need("--work")?)?;
    let ranges = args.get("--against").map(ranges).transpose()?.unwrap_or_default();
    let rules = marked::rules(&session)?;
    let mut said = Vec::new();
    let has = |name: &String| rules.ratios.iter().any(|ratio| ratio.points.contains(name));
    let mut other: Vec<&str> = ranges.keys().filter(|name| !has(name)).map(String::as_str).collect();
    if !other.is_empty() {
        other.sort_unstable();
        said.push(format!("the ranges of {} are not used: the rules have no such ratio", other.join(", ")));
    }
    for body in [Body::Mesh, Body::Source] {
        if let Some(marked) = marked::read(&session, &rules, body)? {
            said.extend(measured(&marked, &rules, &ranges));
        }
    }
    said.extend(marked::waiting(&session, &rules));
    if said.is_empty() {
        said.push("no points are marked yet; pick them with meshdesk mold mark --at".into());
    }
    Ok(said)
}

/// How far along the line from one place to another a third one is, and how far off to the front of it, in units.
fn share(marked: &Marked, from: V3, to: V3, at: V3) -> Option<(f64, f64)> {
    let along = follow::passed(from, to, at)?;
    let off = sub(at, add(from, scale(sub(to, from), along)));
    Some((along, norm(off) * dot(off, marked.form.frame.front).signum() / marked.form.frame.unit))
}

fn measured(marked: &Marked, rules: &Rules, ranges: &HashMap<String, [f64; 2]>) -> Vec<String> {
    let frame = &marked.form.frame;
    let first = |name: &str| marked.finds.places(name, marked.form.co).map(|places| places[0]);
    let mut said = vec![format!("on the {}, in units of {:.*}:", marked.body.name(), decimals(frame.unit), frame.unit)];
    for ratio in &rules.ratios {
        let (Some(from), Some(to)) = (first(&ratio.from), first(&ratio.to)) else {
            said.push(format!("  no shares from {} to {}, as not both are marked", ratio.from, ratio.to));
            continue;
        };
        said.push(format!("  share of the way from {} to {}, and how far before the line", ratio.from, ratio.to));
        for name in &ratio.points {
            let Some(at) = first(name) else {
                said.push(format!("    {name}: not marked"));
                continue;
            };
            let Some((along, off)) = share(marked, from, to, at) else {
                said.push(format!("    {name}: no share, as {} and {} are at the same place", ratio.from, ratio.to));
                continue;
            };
            let compared = ranges.get(name).map_or(String::new(), |[low, high]| match along {
                _ if along < *low => format!("  [{low:.3} to {high:.3}] below by {:.3}", low - along),
                _ if along > *high => format!("  [{low:.3} to {high:.3}] above by {:.3}", along - high),
                _ => format!("  [{low:.3} to {high:.3}] inside"),
            });
            said.push(format!("    {name}: {along:.3}, {off:.3}{compared}"));
        }
    }
    for (name, rings) in &marked.finds.rings {
        let [wide, high] = rings[0].size(marked.form.co).map(|size| size / frame.unit);
        said.push(format!("  {name}: {wide:.3} wide, {high:.3} high"));
    }
    let origin = first(&rules.unit[0]).unwrap_or(ZERO);
    said.push(format!("  front, up and out from {}", rules.unit[0]));
    for (name, spots) in &marked.finds.points {
        let at = marked.at(&spots[0]);
        let to = |way: V3| dot(sub(at, origin), way) / frame.unit;
        let out = if spots.len() > 1 { format!(", {:.3}", frame.side(at) / frame.unit) } else { String::new() };
        said.push(format!("    {name}: {:.3}, {:.3}{out}", to(frame.front), to(frame.up)));
    }
    let lost = marked.finds.lost.iter().map(|lost| &lost.why);
    said.extend(marked.finds.said.iter().chain(lost).map(|said| format!("  {said}")));
    said
}

/// "front=0.05,up=-0.03"
fn by(text: &str) -> Result<Way, String> {
    let mut out = [0.0; 3];
    for part in text.split(',').map(str::trim) {
        let (name, by) = part.split_once('=').ok_or_else(|| format!("--by: '{part}' is not <way>=<units>"))?;
        let by: f64 = by.parse().ok().filter(|by: &f64| by.is_finite()).ok_or_else(|| {
            format!("--by: '{by}' is not a number of units")
        })?;
        let way = way(name).map_err(|why| format!("--by: {why}"))?;
        (0..3).for_each(|k| out[k] += way[k] * by);
    }
    Ok(out)
}

fn move_point(args: &Args) -> Result<Vec<String>, String> {
    let mut edit = Session::edit(args.need("--work")?)?;
    let name = args.need("point")?;
    let shift = args.get("--by").map(by).transpose()?;
    let told = match (shift, args.has("--to"), args.has("--scale")) {
        (Some(by), false, false) => Told::By(by),
        (None, true, false) => {
            let [share] = args.reals("--to")?;
            Told::To(share)
        }
        (by, false, true) => {
            let [size] = args.reals("--scale")?;
            if size <= 0.0 {
                return Err("--scale is a number above 0; 1 leaves the size as it is".into());
            }
            Told::Rim { size, by: by.unwrap_or_default() }
        }
        (_, true, _) => return Err("--to says all; leave --by and --scale out".into()),
        (None, false, false) => return Err("mold move needs --by, --to or --scale".into()),
    };
    let rules = marked::rules(&edit)?;
    let marked = marked::read(&edit, &rules, Body::Mesh)?.ok_or("no points are marked on the mesh yet")?;
    let unit = marked.form.frame.unit;
    let moves = follow::moves(&marked, &rules, name, told, args.has("--alone"))?;
    let spread = spread::spread(&edit, &marked, &rules, &moves)?;
    let to: Vec<V3> = edit.co.iter().zip(&spread.by).map(|(&p, &by)| add(p, by)).collect();
    let went = toward(&edit, &to, &vec![true; to.len()]);
    let of_way = went.said("Take it back with meshdesk undo and move it less, or tidy the mesh there first");
    let co = went.co;
    let by: Vec<V3> = co.iter().zip(&edit.co).map(|(&now, &was)| sub(now, was)).collect();
    let far = by.iter().map(|&by| norm(by)).fold(0.0, f64::max) / unit;
    let count = by.iter().filter(|&&by| norm(by) > 1e-6 * unit).count();

    let mut said: Vec<String> = Vec::new();
    for pull in moves.pulls.iter().filter(|pull| pull.side == 0 && norm(pull.by) > 1e-4 * unit) {
        let frame = &marked.form.frame;
        let [front, up, out] = [frame.front, frame.up, frame.out].map(|way| dot(pull.spot.of(&by), way) / unit);
        said.push(format!("  {}: front {front:.3}, up {up:.3}, out {out:.3}", pull.name));
    }
    let wanted: Vec<(String, V3)> = moves
        .pulls
        .iter()
        .filter(|pull| pull.side == 0 && (pull.name == name || rules.picked().any(|name| name == pull.name)))
        .map(|pull| (pull.name.clone(), pull.spot.of(&co)))
        .collect();
    said.insert(0, format!("moved {count} points, the furthest {far:.3} units; the named ones by:"));
    // What goes along as part of a whole is said to do so.
    let missed = moves.pulls.iter().filter(|pull| {
        let part = pull.spot.corners.iter().any(|&v| spread.carried[v]);
        (pull.name == name || !part) && distance(pull.spot.of(&by), pull.by) > OFF * norm(pull.by).max(ELSEWHERE * unit)
    });
    let mut missed: Vec<String> = missed
        .map(|pull| format!("{} by {:.3}", pull.name, distance(pull.spot.of(&by), pull.by) / unit))
        .collect();
    missed.dedup();
    if !missed.is_empty() {
        said.push(format!("not where they were told to go, in units: {}", missed.join(", ")));
    }
    // Where a lock is in the way, that is the reason for all else.
    said.extend(spread.locks.clone().or_else(|| follow::swell(&marked, &moves, &spread)));
    said.extend(of_way);
    said.extend(moves.said);
    said.extend(spread.said);
    if count == 0 {
        said.push("nothing moved; the mesh is as it was".into());
        return Ok(said);
    }

    let shape = match edit.shape == edit.co {
        true => co.clone(),
        false => spread::carried(&edit, &by, &edit.shape, &edit.mesh.normals(&edit.shape), REACH * unit),
    };
    // What the mesh was made on goes along, so that it still can be kept on it. Another model stays what it is.
    let goes = edit.on_source();
    let source = edit.source.as_ref().map(|source| match goes {
        Some(true) => {
            spread::carried(&edit, &by, &source.co, &normals(&source.co, &source.triangles), REACH * unit)
        }
        _ => source.co.clone(),
    });
    said.extend(goes.map(|goes| match goes {
        true => "the source goes along, as the mesh lies on it".to_string(),
        false => "the source stays as it is, as the mesh does not lie on it".to_string(),
    }));

    edit.reshape(co, shape, source)?;
    // The rules find the points anew on the shape as it is now. Those found from others lie where these say.
    if let Ok(Some(now)) = marked::read(&edit, &rules, Body::Mesh) {
        for (name, wanted) in wanted {
            let Some(spots) = now.finds.point(&name) else { continue };
            let off = distance(now.at(&spots[0]), wanted) / unit;
            if off > ELSEWHERE {
                said.push(format!("{name} is now found {off:.3} units from where it was moved to; look at it"));
            }
        }
    }
    // The shape is as it was asked for even where the rules lose a point.
    said.extend(marked::lost(&edit)?);
    let done = edit.commit(&format!("mold move {name}"))?;
    said.extend(done.worse.iter().map(Worse::to_string));
    said.push("applied. Look at it with: meshdesk view --outline last | take it back with: meshdesk undo".into());
    Ok(said)
}

fn fit_on(args: &Args) -> Result<Vec<String>, String> {
    let mut edit = Session::edit(args.need("--work")?)?;
    let rules = marked::rules(&edit)?;
    let fit::Fitted { mut said, selected } = fit::fit(&mut edit, &rules)?;
    said.extend(marked::lost(&edit)?);
    let done = edit.commit("mold fit")?;
    said.extend(done.worse.iter().map(Worse::to_string));
    if !selected.is_empty() {
        let names = selected.join(",");
        said.push(format!("selected as {names}; before evening out the mesh keep them: meshdesk lock {names}"));
    }
    said.push("applied. Look at it with: meshdesk view --compare | take it back with: meshdesk undo".into());
    Ok(said)
}

/// Where a surface looks at each of its points.
fn normals(co: &[V3], triangles: &[[usize; 3]]) -> Vec<V3> {
    let mut out = vec![ZERO; co.len()];
    for &[a, b, c] in triangles {
        let area = cross(sub(co[b], co[a]), sub(co[c], co[a]));
        [a, b, c].into_iter().for_each(|v| out[v] = add(out[v], area));
    }
    out.into_iter().map(unit).collect()
}
