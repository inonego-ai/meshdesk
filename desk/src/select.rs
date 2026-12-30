//! Naming parts of the mesh: along a rim, around points or by material.

use std::collections::HashSet;

use meshdesk_core::args::Args;
use meshdesk_core::change::Lost;
use meshdesk_core::mesh::{Edge, Mesh, key, steps};
use meshdesk_core::session::{Color, Region, Session};
use meshdesk_core::vec3::distance;
use serde_json::Value;

const TINTS: [Color; 6] =
    [[228, 156, 120], [150, 190, 130], [130, 170, 215], [205, 160, 210], [215, 200, 120], [130, 195, 195]];
/// The color of a face in no selection.
pub const BARE: Color = [170, 160, 152];
/// Lines of a rim that end this many edges apart still meet.
const REACH: usize = 3;

/// The color of each face in a selection. The second side of a rim is a little darker, so that the sides show. An
/// earlier state has not all selections of `now`, but those that it has get the color that they have now.
pub fn tints(session: &Session, now: &Session) -> Vec<Option<Color>> {
    let mut out = vec![None; session.mesh.faces.len()];
    for ((name, _), color) in now.regions().iter().zip(TINTS.iter().cycle()) {
        let Ok(region) = session.region(name) else { continue };
        region.faces.iter().for_each(|&f| out[f] = Some(*color));
        region.other_side.iter().for_each(|&f| out[f] = Some(color.map(|c| (c as f64 * 0.8) as u8)));
    }
    out
}

fn describe(name: &str, region: &Region) -> String {
    let mut text = format!("{name}: {} faces", region.faces.len());
    if !region.rim.is_empty() {
        let shape = if region.closed { "closed" } else { "open" };
        text += &format!(", rim of {} points ({shape})", region.rim.len());
        if !region.joints.is_empty() {
            text += &format!(", parts meet at {:?}", region.joints);
        }
    } else if region.faces.is_empty() {
        text += &format!(", {} points", region.points.len());
    }
    if region.locked {
        text += " - locked";
    }
    text
}

pub fn list(args: &Args) -> Result<Vec<String>, String> {
    let session = Session::open(args.need("--work")?)?;
    let mut said = Vec::new();
    for (name, region) in session.regions() {
        said.push(describe(&name, &region));
        for (section, kept) in session.settings(&name) {
            let kept: Vec<_> = kept.iter().map(|(what, value)| format!("{what}={value}")).collect();
            said.push(format!("  {section}: {}", kept.join(", ")));
        }
    }
    if said.is_empty() {
        said.push("nothing selected yet".into());
    }
    Ok(said)
}

pub fn lock(args: &Args) -> Result<Vec<String>, String> {
    set_locks(args, true)
}

pub fn unlock(args: &Args) -> Result<Vec<String>, String> {
    set_locks(args, false)
}

fn set_locks(args: &Args, locked: bool) -> Result<Vec<String>, String> {
    let mut session = Session::edit(args.need("--work")?)?;
    let names: Vec<&str> = args.need("names")?.split(',').map(str::trim).filter(|name| !name.is_empty()).collect();
    if names.is_empty() {
        return Err("say which selections, as in a,b".into());
    }
    let regions = names.iter().map(|name| session.region(name)).collect::<Result<Vec<_>, _>>()?;
    let word = if locked { "locked" } else { "unlocked" };
    session.set_locks(&names, locked)?;
    let session = session.commit(&format!("{} {}", if locked { "lock" } else { "unlock" }, names.join(",")))?.session;
    let mut said = Vec::new();
    for (name, region) in names.iter().zip(&regions) {
        let covered = region.covers(&session.mesh);
        let count = covered.iter().filter(|&&covered| covered).count();
        let already = if region.locked == locked { "already " } else { "" };
        said.push(format!("{already}{word} {name}: {count} points"));
        let others = session.locks_on(|v| covered[v]);
        if !locked && !others.is_empty() {
            let still = (0..covered.len()).filter(|&v| covered[v] && session.locked[v]).count();
            said.push(format!("  {still} of them stay locked by {}", others.join(", ")));
        }
    }
    let all = session.locked.iter().filter(|&&locked| locked).count();
    let twins = if session.mirror.is_some() { ", twins included" } else { "" };
    said.push(format!("{all} points are locked in all{twins}"));
    Ok(said)
}

pub fn select(args: &Args) -> Result<Vec<String>, String> {
    let mut session = Session::edit(args.need("--work")?)?;
    let name = args.need("name")?;
    let ways = ["--loop", "--around", "--material", "--object", "--points"];
    let given: Vec<_> = ways.into_iter().filter_map(|way| Some((way, args.get(way)?))).collect();
    if args.has("--remove") {
        if !given.is_empty() {
            return Err("--remove goes with none of --loop, --around, --material, --object and --points".into());
        }
        let lost = session.set_region(name, None)?;
        session.commit(&format!("select {name} --remove"))?;
        return Ok(std::iter::once(format!("removed {name}")).chain(lost.iter().map(Lost::to_string)).collect());
    }
    let &[(way, text)] = given.as_slice() else {
        return Err("say what to select with one of --loop, --around, --material, --object or --points".into());
    };
    if args.has("--rings") && !["--loop", "--around"].contains(&way) {
        return Err(format!("--rings goes with --loop and --around, not with {way}"));
    }
    let (mesh, rows) = (&session.mesh, args.number("--rings")?);
    let mut said = Vec::new();
    let mut region = Region::default();
    let chosen = |faces: &[bool]| -> Vec<usize> { (0..faces.len()).filter(|&f| faces[f]).collect() };
    match way {
        "--loop" => {
            (region.rim, region.closed, region.joints) = rim(&session, text)?;
            let sides = sides(mesh, &region.rim, region.closed);
            let [first, second] = sides.map(|side| mesh.grow(&region.rim, &side, rows));
            region.faces = chosen(&first.iter().zip(&second).map(|(a, b)| a | b).collect::<Vec<_>>());
            region.other_side = chosen(&first.iter().zip(&second).map(|(a, b)| !a & b).collect::<Vec<_>>());
            said.push(format!("rim points in order: {:?}", region.rim));
        }
        "--around" => {
            region.points = session.points(text)?;
            region.faces = chosen(&mesh.grow(&region.points, &vec![true; mesh.faces.len()], rows));
        }
        "--material" => {
            let known = session.meta()["materials"].as_array().into_iter().flatten();
            let known: Vec<_> = known.filter_map(Value::as_str).collect();
            if !known.contains(&text) {
                return Err(format!("no material '{text}'; materials: {}", known.join(", ")));
            }
            // A material may be there more than once.
            let worn = |slot: &Value| slot.as_u64().and_then(|slot| known.get(slot as usize)) == Some(&text);
            let slots = &session.meta()["face_material"];
            // What belongs to no face of the file has the first one.
            let has = |from: Option<usize>| from.map_or(known.first() == Some(&text), |from| worn(&slots[from]));
            let own = session.belongs().into_iter().enumerate();
            region.faces = own.filter(|&(_, from)| has(from)).map(|(f, _)| f).collect();
        }
        "--object" => {
            let parts = session.meta()["parts"].as_array().into_iter().flatten();
            let mut first = 0;
            let ranges = parts.map(|part| {
                let start = first;
                first += part["faces"].as_u64().unwrap_or(0) as usize;
                (part["object"].as_str().unwrap_or_default(), start..first)
            });
            let ranges: Vec<_> = ranges.collect();
            let Some((_, range)) = ranges.iter().find(|range| range.0 == text) else {
                let known: Vec<_> = ranges.iter().map(|range| range.0).collect();
                return Err(format!("no object '{text}' was opened; opened: {}", known.join(", ")));
            };
            let own = session.belongs().into_iter().enumerate();
            region.faces = own.filter(|(_, from)| range.contains(&from.unwrap_or(0))).map(|(f, _)| f).collect();
        }
        _ => {
            region.points = session.points(text)?;
            let inside: HashSet<_> = region.points.iter().collect();
            let whole = |&f: &usize| mesh.faces[f].iter().all(|v| inside.contains(v));
            region.faces = (0..mesh.faces.len()).filter(whole).collect();
        }
    }
    if region.faces.is_empty() && region.points.is_empty() {
        let bare = "--rings 0 takes no faces beside the rim; give 1 or more";
        return Err(if region.rim.is_empty() { "the selection is empty" } else { bare }.into());
    }
    let lost = session.set_region(name, Some(&region))?;
    session.commit(&format!("select {name}"))?;
    said.push(describe(name, &region));
    said.extend(lost.iter().map(Lost::to_string));
    Ok(said)
}

/// The loop around an edge that a line crossing itself forms, from the point where it crosses.
fn own_loop(line: &[usize], closed: bool, edge: Edge) -> Option<Vec<usize>> {
    // Twice around, so that no loop is cut where a closed line starts.
    let around = if closed { line.repeat(2) } else { line.to_vec() };
    let mut loops = Vec::new();
    for (start, v) in around.iter().enumerate() {
        if let Some(count) = around[start + 1..].iter().position(|w| w == v) {
            loops.push(&around[start..=start + 1 + count]);
        }
    }
    let on = |own: &&[usize]| own.windows(2).any(|pair| key(pair[0], pair[1]) == edge);
    let simple = |own: &&[usize]| own[1..].iter().collect::<HashSet<_>>().len() == own.len() - 1;
    let own = loops.into_iter().filter(on).filter(simple).min_by_key(|own| own.len())?;
    Some(own[..own.len() - 1].to_vec())
}

/// The rim through edges written as 'a,b;c,d': its points, whether it closes and where separate lines meet.
/// Each edge gives a whole line; lines that end close to each other are joined.
fn rim(session: &Session, text: &str) -> Result<(Vec<usize>, bool, Vec<usize>), String> {
    let parts: Vec<&str> = text.split(';').collect();
    let mut lines = Vec::new();
    for part in &parts {
        let &[a, b] = session.points(part)?.as_slice() else {
            return Err("--loop takes edges written as two points: 'a,b' or 'a,b;c,d'".into());
        };
        let (line, closed) = session.mesh.line(a, b).ok_or_else(|| format!("{a} and {b} do not share an edge"))?;
        let whole = line.iter().collect::<HashSet<_>>().len() == line.len();
        let own = if whole { closed.then(|| line.clone()) } else { own_loop(&line, closed, key(a, b)) };
        match own {
            Some(_) if parts.len() > 1 => {
                return Err(format!("edge {part} is already a closed loop; give it alone"));
            }
            Some(own) => {
                let joints = if whole { Vec::new() } else { vec![own[0]] };
                return Ok((own, true, joints));
            }
            None if !whole => {
                return Err(format!(
                    "the line through edge {part} crosses itself further on, so it is no rim; use --around for an area"
                ));
            }
            None => {}
        }
        let same = |line: &Vec<usize>| steps(line, false).iter().any(|&(c, d)| key(a, b) == key(c, d));
        if lines.iter().any(same) {
            return Err(format!("edge {part} is on the same part of the rim as one before it; give one of each part"));
        }
        lines.push(line);
    }
    let (mut rim, mut joints) = (lines.remove(0), Vec::new());
    while !lines.is_empty() {
        let end = rim[rim.len() - 1];
        let mut choices = Vec::new();
        for (i, line) in lines.iter().enumerate() {
            for other in [line.clone(), line.iter().rev().copied().collect()] {
                let used: Vec<usize> = rim.iter().chain(&other).copied().collect();
                if let Some(bridge) = bridge(session, end, other[0], &used) {
                    choices.push((i, other, bridge));
                }
            }
        }
        let nearest = choices.into_iter().min_by_key(|choice| choice.2.len());
        let (i, other, bridge) =
            nearest.ok_or_else(|| format!("the lines do not meet; rim so far: {rim:?}, left over: {lines:?}"))?;
        joints.push(middle(end, &bridge, other[0]));
        rim.extend(bridge);
        rim.extend(&other[usize::from(end == other[0])..]);
        lines.remove(i);
    }
    let (start, end) = (rim[0], rim[rim.len() - 1]);
    if start == end {
        rim.pop();
        joints.push(start);
        return Ok((rim, true, joints));
    }
    match bridge(session, end, start, &rim).filter(|_| rim.len() > 2) {
        None => Ok((rim, false, joints)),
        Some(back) => {
            joints.push(middle(end, &back, start));
            rim.extend(back);
            Ok((rim, true, joints))
        }
    }
}

/// The middle point of the way from a over the bridge to b.
fn middle(a: usize, bridge: &[usize], b: usize) -> usize {
    let mut path = vec![a];
    path.extend(bridge);
    if a != b {
        path.push(b);
    }
    path[path.len() / 2]
}

/// The points strictly between a and b on the way with the fewest edges, the shortest of those, or None.
fn bridge(session: &Session, a: usize, b: usize, used: &[usize]) -> Option<Vec<usize>> {
    if a == b {
        return Some(Vec::new());
    }
    let mut paths = vec![(0.0, vec![a])];
    for _ in 0..REACH {
        let (mut longer, mut found) = (Vec::new(), Vec::new());
        for (length, path) in &paths {
            let at = path[path.len() - 1];
            for &w in &session.mesh.neighbors[at] {
                let total = length + distance(session.co[w], session.co[at]);
                if w == b {
                    found.push((total, path[1..].to_vec()));
                } else if !used.contains(&w) && !path.contains(&w) {
                    longer.push((total, [path.as_slice(), &[w]].concat()));
                }
            }
        }
        if !found.is_empty() {
            return found.into_iter().min_by(|a, b| a.0.total_cmp(&b.0)).map(|found| found.1);
        }
        paths = longer;
    }
    None
}

/// The faces on the two sides of a rim. Found from connectivity alone, so it does not matter how the wall behind the
/// rim is folded, from where it is seen or in which order the rim is listed.
fn sides(mesh: &Mesh, rim: &[usize], closed: bool) -> [Vec<bool>; 2] {
    let along = steps(rim, closed);
    let wall: HashSet<Edge> = along.iter().map(|&(a, b)| key(a, b)).collect();
    let mut seeds = [Vec::new(), Vec::new()];
    let mut previous = None;
    for (a, b) in along {
        let mut faces = mesh.faces_at(a, b).to_vec();
        faces.sort_unstable();
        if let Some(previous) = previous {
            let same_side = around(mesh, a, previous, &wall);
            faces.sort_by_key(|f| !same_side.contains(f));
        }
        seeds.iter_mut().zip(&faces).for_each(|(seeds, &face)| seeds.push(face));
        previous = faces.first().copied();
    }
    [flood(mesh, &seeds[0], &seeds[1], &wall), flood(mesh, &seeds[1], &seeds[0], &wall)]
}

/// The faces around a point that are reached from the first one without crossing the wall.
fn around(mesh: &Mesh, v: usize, first: usize, wall: &HashSet<Edge>) -> Vec<usize> {
    let mut found = vec![first];
    let mut next = 0;
    while next < found.len() {
        let spokes = steps(&mesh.faces[found[next]], true).into_iter().filter(|&(a, b)| a == v || b == v);
        for (a, b) in spokes.filter(|&(a, b)| !wall.contains(&key(a, b))) {
            for &g in mesh.faces_at(a, b) {
                if !found.contains(&g) {
                    found.push(g);
                }
            }
        }
        next += 1;
    }
    found
}

/// All faces reached from the seeds without crossing the wall or entering the seeds of the other side.
fn flood(mesh: &Mesh, seeds: &[usize], other: &[usize], wall: &HashSet<Edge>) -> Vec<bool> {
    let mut seen = vec![false; mesh.faces.len()];
    seeds.iter().for_each(|&f| seen[f] = true);
    let mut todo = seeds.to_vec();
    while let Some(f) = todo.pop() {
        for (a, b) in steps(&mesh.faces[f], true).into_iter().filter(|&(a, b)| !wall.contains(&key(a, b))) {
            for &g in mesh.faces_at(a, b) {
                if !seen[g] && !other.contains(&g) {
                    seen[g] = true;
                    todo.push(g);
                }
            }
        }
    }
    seen
}
