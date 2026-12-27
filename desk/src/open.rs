//! The `open` command: a mesh, and the model it was made from, into a new working folder.

use meshdesk_core::args::Args;
use meshdesk_core::boxes::span;
use meshdesk_core::camera::SIDES;
use meshdesk_core::mesh::Mesh;
use meshdesk_core::session::{Mirror, Opened, PIN, Session, Source};
use meshdesk_core::surface::{pieces, triangles};
use meshdesk_core::vec3::*;
use serde_json::{Value, json};

use crate::blend::Wanted;
use crate::file::{Found, Kind, Model, Up, full, model};
use crate::join::{Half, Joined, alone, joined, one_sided};
use crate::{blend, glb, obj, ply};

/// Cells: how far from its mirrored place the twin of a point may be.
const TWIN: f64 = 0.1;

/// Where a source is.
struct From {
    kind: Kind,
    file: String,
    /// None for all that the file has.
    objects: Option<String>,
}

impl From {
    /// A file, objects of a file as `<file>:<names>`, or the names of objects in the file that is opened.
    fn read(text: &str, opened: Option<(Kind, &str)>) -> Result<From, String> {
        if let Some(kind) = Kind::of(text) {
            return match kind {
                Kind::Blend => Err(format!("--source {text} needs the name of an object too: {text}:<name>")),
                _ => Ok(From { kind, file: full(text), objects: None }),
            };
        }
        let low = text.to_ascii_lowercase();
        let within = |kind: Kind| low.find(&format!("{}:", kind.ending())).map(|at| (at + kind.ending().len(), kind));
        let first = [Kind::Blend, Kind::Obj, Kind::Glb].into_iter().filter_map(within).min_by_key(|found| found.0);
        if let Some((at, kind)) = first {
            return Ok(From { kind, file: full(&text[..at]), objects: Some(text[at + 1..].into()) });
        }
        let (kind, file) = opened.ok_or_else(|| format!("--source {text} is no file that can be read: {MODELS}"))?;
        Ok(From { kind, file: file.into(), objects: Some(text.into()) })
    }
}

const MODELS: &str = "an .obj, a .glb, a .ply or <file.blend>:<name>";

/// Read objects into a new working folder.
pub fn open(args: &Args) -> Result<Vec<String>, String> {
    let work = args.need("--work")?;
    let front = args.one_of("--front", &SIDES)?;
    let mirror = args.one_of("--mirror", &["auto", "x", "y", "z", "none"])?;
    let up = args.has("--up").then(|| args.one_of("--up", &["y", "z"])).transpose()?.map(Up::of);
    let new = args.get("--new");
    if new.is_some() && args.has("--object") {
        return Err("--new begins an object that is not there yet; give either --object or --new".into());
    }
    if new.is_some() && !args.has("--source") {
        return Err("--new begins with an empty mesh and needs --source, the model that it is made on".into());
    }
    let file = match args.get("file") {
        None if new.is_some() => None,
        _ => Some(full(args.need("file")?)),
    };
    let kind = match file.as_deref().map(|file| (Kind::of(file), file)) {
        None => None,
        Some((Some(kind @ (Kind::Blend | Kind::Obj)), _)) => Some(kind),
        Some((Some(_), file)) => {
            return Err(format!("{file} can only be a --source; the mesh to work on is in a .blend or an .obj"));
        }
        Some((None, file)) => return Err(format!("{file} is neither a .blend nor an .obj")),
    };
    if kind == Some(Kind::Blend) && new.is_none() {
        args.need("--object")?;
    }
    let object = args.get("--object");
    let from = args.get("--source").map(|text| From::read(text, kind.zip(file.as_deref()))).transpose()?;
    Session::vacant(work)?;

    // The mesh of an .obj has y up unless told otherwise, as most programs write it, and a .ply has z up.
    let up_of = |kind: Kind| up.unwrap_or(if kind == Kind::Ply { Up::Z } else { Up::Y });
    let (mut found, mut source) = (Found::default(), None);
    let in_blend = from.as_ref().filter(|from| from.kind == Kind::Blend);
    if kind == Some(Kind::Blend) || in_blend.is_some() {
        let wanted = new.map(Wanted::New).or(object.map(Wanted::Object));
        let mesh = file.as_deref().filter(|_| kind == Some(Kind::Blend)).zip(wanted);
        let of = |from: &From| (from.file.clone(), from.objects.clone().unwrap_or_default());
        let of = in_blend.map(of);
        let (mesh, model) = blend::open(mesh, of.as_ref().map(|(file, names)| (file.as_str(), names.as_str())))?;
        (found, source) = (mesh.unwrap_or_default(), model);
    }
    if let (Some(Kind::Obj), Some(file)) = (kind, &file) {
        match new {
            Some(name) => obj::vacant(file, name, up_of(Kind::Obj))?,
            None => found = obj::open(file, object, up_of(Kind::Obj))?,
        }
    }
    if let Some(From { kind, file, objects }) = &from {
        let objects = objects.as_deref();
        match kind {
            Kind::Blend => {}
            Kind::Obj => source = Some(model(obj::things(file, up_of(*kind))?, objects)?),
            Kind::Glb => source = Some(model(glb::read(file)?, objects)?),
            Kind::Ply => source = Some(model(ply::read(file, up_of(*kind))?, objects)?),
        }
    }
    let Found { co, faces, seams, mut pinned, parts, origin, notes } = found;
    // What is made from nothing is mirrored where its source is.
    let mut origin = source.as_ref().filter(|_| new.is_some()).map_or(origin, |source| source.origin);
    let not_quads = faces.iter().filter(|face| face.len() != 4).count();

    let name = new.or(object).or(args.get("file")).unwrap_or_default();
    let bare = |name: &str| Err(format!("{name} has no faces"));
    let flat = |co: &[V3], triangles: &[[usize; 3]]| {
        triangles.iter().all(|&[a, b, c]| norm(cross(sub(co[b], co[a]), sub(co[c], co[a]))) == 0.0)
    };
    if faces.is_empty() && new.is_none() {
        return bare(name);
    }
    if new.is_none() && flat(&co, &faces.iter().flat_map(|face| triangles(&co, face)).collect::<Vec<_>>()) {
        return Err(format!("the faces of {name} have no area"));
    }
    let mut said = vec![match new {
        Some(name) => match &file {
            Some(file) => format!("began {name} as an empty mesh; save makes it a new object of {file}"),
            None => format!("began {name} as an empty mesh; save writes it as an .obj"),
        },
        None => format!("opened {name}: {} points, {} faces ({not_quads} not quads)", co.len(), faces.len()),
    }];
    let of_source = |wanted: Kind| from.as_ref().is_some_and(|from| from.kind == wanted);
    let read = |wanted: Kind| kind == Some(wanted) && new.is_none() || of_source(wanted);
    let ups = [Kind::Obj, Kind::Ply].into_iter().filter(|&kind| read(kind));
    let ups: Vec<_> = ups.map(|kind| format!("{} in the {}", up_of(kind).name(), kind.ending())).collect();
    if !ups.is_empty() {
        said.push(format!("up is {}; --up says otherwise", ups.join(" and ")));
    }
    said.extend(notes);
    let mut source_notes = Vec::new();
    let source = match (args.get("--source"), source) {
        (Some(name), Some(Model { co, triangles, ends, notes, .. })) => {
            source_notes = notes;
            let total = triangles.len();
            if total == 0 {
                return bare(name);
            }
            if flat(&co, &triangles) {
                return Err(format!("the faces of {name} have no area"));
            }
            // Those of the largest piece of each object come first.
            let (mut firsts, mut rest, mut others) = (Vec::new(), Vec::new(), 0);
            let starts = std::iter::once(0).chain(ends.iter().copied());
            for own in starts.zip(&ends).map(|(start, &end)| &triangles[start..end]) {
                let piece = pieces(&co, own);
                others += piece.iter().max().copied().unwrap_or(0);
                for (&triangle, piece) in own.iter().zip(piece) {
                    if piece == 0 { firsts.push(triangle) } else { rest.push(triangle) }
                }
            }
            let main = firsts.len();
            let triangles = [firsts, rest].concat();
            let of = if ends.len() > 1 { "the largest piece of each" } else { "its largest piece" };
            said.push(format!("source {name}: points are kept on {of}, {main} of {total} triangles"));
            if others > 0 {
                said.push(format!("  the {others} other pieces are only shown"));
            }
            Some(Source { co, triangles, main })
        }
        _ => {
            said.push("no --source: the shape is not compared with an original model".into());
            None
        }
    };

    let total = |name: &str| parts.iter().filter_map(|part| part[name].as_u64()).sum::<u64>();
    let half = Half { co, faces, seams };
    let found = modifier(&parts, mirror).map(|found| {
        found.and_then(|(plane, merge)| match one_sided(&half.co, &plane, merge) {
            true => Ok((plane, merge)),
            false => Err("the mesh has points on both sides of it".into()),
        })
    });
    let (found, whole, is_joined) = match found {
        Some(Ok((plane, merge))) => {
            let whole = joined(half, &plane, merge);
            said.push(format!(
                "joined with its image across {}: {} points, {} faces; {} flat in the mirror set aside until save",
                &"xyz"[plane.axis..=plane.axis], whole.co.len(), whole.faces.len(), whole.aside.len()
            ));
            let seam = whole.twins.iter().enumerate().filter(|&(v, twin)| *twin == Some(v)).count();
            if merge == 0.0 && seam > 0 {
                said.push(format!("note: the modifier does not merge the seam; here its {seam} points become one"));
            }
            let lost = [("keys", "shape keys"), ("groups", "vertex groups")].into_iter();
            let lost = lost.filter(|&(key, _)| total(key) != 0).map(|(key, what)| format!("{} {what}", total(key)));
            let lost: Vec<_> = lost.collect();
            if !lost.is_empty() {
                said.push(format!(
                    "note: a joined half is saved as a new mesh, without its {}; --mirror none keeps them",
                    lost.join(" and ")
                ));
            }
            origin[plane.axis] = plane.origin;
            (Some(plane.axis), whole, true)
        }
        other => {
            if let Some(Err(why)) = other {
                said.push(format!("note: read without its mirror image, the modifier could not be used: {why}"));
            }
            let usual = median(&Mesh::new(half.faces.clone(), half.co.len()).cell_size(&half.co));
            let (axis, twins) = mirrored(&half.co, mirror, &origin, usual * TWIN);
            let single = twins.iter().filter(|twin| twin.is_none()).count();
            if axis.is_some() && single > 0 {
                said.push(format!("note: {single} points have no twin on the other half, so they change alone"));
            }
            (axis, alone(half, twins), false)
        }
    };
    let Joined { co, faces, twins, origins, aside } = whole;
    let apart = |from: &From| from.kind != Kind::Blend || kind == Some(Kind::Obj);
    if let (true, None, Some(source)) = (from.as_ref().is_some_and(apart), new, &source) {
        let reach = |of: &[usize], co: &[V3]| {
            let (low, high) = span(of, co, 0.0);
            let shown = decimals(distance(low, high));
            let along = |k: usize| format!("{} {:.shown$} to {:.shown$}", &"xyz"[k..=k], low[k], high[k]);
            [0, 1, 2].map(along).join(", ")
        };
        said.push(format!(
            "the source is taken to lie where the mesh does\n  source: {}\n  mesh:   {}",
            reach(source.main().as_flattened(), &source.co), reach(&(0..co.len()).collect::<Vec<_>>(), &co)
        ));
    }
    let axis = found.map(|axis| &"xyz"[axis..=axis]);
    let images: Vec<usize> = pinned.iter().filter_map(|&v| twins[v]).filter(|w| origins.images[*w]).collect();
    pinned.extend(images);
    said.push(format!("mirror: {}", axis.unwrap_or("none")));
    if let (Some(_), Some(source)) = (new, &source) {
        said.push(match found {
            Some(k) => {
                let (low, high) = span(source.main().as_flattened(), &source.co, 0.0);
                let shown = decimals(distance(low, high));
                format!(
                    "  the middle is where {} is {:.shown$}, and the source reaches from {:.shown$} to {:.shown$}",
                    &"xyz"[k..=k], origin[k], low[k], high[k]
                )
            }
            None => "  give --mirror x, y or z where both halves shall be alike; an empty mesh does not show it".into(),
        });
    }
    if axis.is_some_and(|axis| front.ends_with(axis)) {
        said.push(format!("  that is the front mirrored to the back, as --front is {front}; is that the front?"));
    }
    if !pinned.is_empty() {
        let count = pinned.len();
        said.push(format!("locked by the vertex group {PIN}: {count} points; meshdesk unlock {PIN} opens them"));
    }
    let texts = |found: &Value| -> Vec<String> {
        found.as_array().into_iter().flatten().filter_map(Value::as_str).map(String::from).collect()
    };
    let of_all = |name: &str| parts.iter().flat_map(|part| texts(&part[name])).collect::<Vec<_>>();
    let materials = of_all("materials");
    // The slots of one object come after those of the one before.
    let slots = parts.iter().scan(0, |first, part| {
        let start = *first;
        *first += texts(&part["materials"]).len() as u64;
        Some(part["face_material"].as_array().into_iter().flatten().map(move |slot| slot.as_u64().unwrap_or(0) + start))
    });
    let slots: Vec<u64> = slots.flatten().collect();
    let used = |part: &Value| if is_joined { part["mirror"]["name"].clone() } else { Value::Null };
    let modifiers = parts.iter().flat_map(|part| {
        let used = used(part);
        texts(&part["modifiers"]).into_iter().filter(move |name| used != name.as_str())
    });
    let modifiers = modifiers.collect::<Vec<_>>().join(", ");
    if materials.iter().any(|name| !name.is_empty()) {
        said.push(format!("materials: {}", materials.join(", ")));
    }
    if total("wires") != 0 {
        said.push(format!("note: {} edges without a face are not shown; save keeps them", total("wires")));
    }
    if !modifiers.is_empty() {
        said.push(format!("note: modifiers are not applied, only the base mesh is read: {modifiers}"));
    }
    said.extend(source_notes);
    let kept = |part: &Value| {
        json!({"object": part["object"], "points": part["points"], "faces": part["faces"], "prints": part["prints"],
               "modifier": used(part)})
    };
    let meta = json!({
        "file": file, "source_file": from.map(|from| from.file), "new": new,
        "up": (kind != Some(Kind::Blend)).then(|| up_of(Kind::Obj).name()),
        "parts": parts.iter().map(kept).collect::<Vec<_>>(), "front": front, "mirror": axis,
        "origin": origin, "materials": materials,
        "face_material": slots,
        "joined": is_joined.then(|| json!({"aside": aside})),
    });
    Session::create(work, Opened { co, faces, twins, source, origins, pinned, meta })?;
    Ok(said)
}

/// The mirror modifier of the objects: its plane, and how far points may be from their image to become one with it.
/// None without one, or when it is not asked for; an error says why it cannot be used.
fn modifier(parts: &[Value], asked: &str) -> Option<Result<(Mirror, f64), String>> {
    let found = &parts.iter().find(|part| !part["mirror"].is_null())?["mirror"];
    if asked == "none" {
        return None;
    }
    if let Some(why) = parts.iter().find_map(|part| part["mirror"]["unusable"].as_str()) {
        return Some(Err(why.into()));
    }
    let alike = |part: &Value| ["axis", "origin", "merge"].iter().all(|&name| part["mirror"][name] == found[name]);
    if !parts.iter().all(alike) {
        return Some(Err("not all of the objects have the same one".into()));
    }
    let axis = found["axis"].as_u64()? as usize;
    if asked != "auto" && "xyz".find(asked) != Some(axis) {
        return Some(Err(format!("it mirrors across {}, not {asked}", &"xyz"[axis..=axis])));
    }
    Some(Ok((Mirror { axis, origin: found["origin"].as_f64()? }, found["merge"].as_f64()?)))
}

/// The axis the mesh is mirrored across and, for each point, the one at its mirrored place.
fn mirrored(co: &[V3], asked: &str, origin: &[f64], tolerance: f64) -> (Option<usize>, Vec<Option<usize>>) {
    let none = (None, vec![None; co.len()]);
    if asked == "none" {
        return none;
    }
    let twins = |axis: usize| Mirror { axis, origin: origin[axis] }.twins(co, tolerance);
    if let Some(axis) = "xyz".find(asked) {
        return (Some(axis), twins(axis));
    }
    let share = |twins: &[Option<usize>]| {
        // What lies flat in the plane is its own image, which says nothing.
        let two_sided = twins.iter().enumerate().any(|(v, twin)| twin.is_some_and(|w| w != v));
        if two_sided { twins.iter().flatten().count() as f64 / co.len() as f64 } else { 0.0 }
    };
    let found = (0..3).map(|axis| (axis, twins(axis)));
    let best = found.reduce(|best, next| if share(&next.1) > share(&best.1) { next } else { best });
    best.filter(|best| share(&best.1) > 0.9).map_or(none, |(axis, twins)| (Some(axis), twins))
}
