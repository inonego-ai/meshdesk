//! Reading and writing .obj files. The whole file is read, and all that is not worked on is written as it was: other
//! objects, UVs, normals, groups and the names of materials.

use std::collections::{BTreeMap, HashMap, HashSet};
use std::fmt::Write;
use std::fs;
use std::path::Path;
use std::rc::Rc;

use meshdesk_core::npz;
use meshdesk_core::session::{Session, named as print_of};
use meshdesk_core::surface::triangles;
use meshdesk_core::vec3::*;
use serde_json::{Value, json};

use crate::file::{Found, Thing, Up, cut, named, stem};
use crate::save::Saved;

#[derive(Clone, Copy)]
struct Corner {
    point: usize,
    uv: Option<usize>,
    normal: Option<usize>,
}

#[derive(Clone)]
struct Face {
    corners: Vec<Corner>,
    material: Rc<str>,
    group: Rc<str>,
    smooth: Rc<str>,
}

impl Face {
    fn points(&self) -> Vec<usize> {
        self.corners.iter().map(|corner| corner.point).collect()
    }

    fn flat(&self) -> bool {
        matches!(&*self.smooth, "off" | "0")
    }
}

#[derive(Default)]
struct Object {
    /// None for what comes before the first name.
    name: Option<String>,
    faces: Vec<Face>,
    lines: Vec<Vec<usize>>,
    /// The points in it that nothing uses.
    loose: Vec<usize>,
}

impl Object {
    fn points(&self) -> impl Iterator<Item = usize> {
        let of_faces = self.faces.iter().flat_map(|face| face.corners.iter().map(|corner| corner.point));
        of_faces.chain(self.lines.iter().flatten().copied()).chain(self.loose.iter().copied())
    }
}

#[derive(Default)]
struct File {
    /// Stands for the bytes of the file.
    print: String,
    points: Vec<V3>,
    /// What is behind the numbers of each point, such as a color.
    tails: Vec<String>,
    uvs: Vec<String>,
    normals: Vec<V3>,
    objects: Vec<Object>,
    /// The files that describe the materials.
    libraries: Vec<String>,
    /// Lines of kinds that are not known here, by their first word.
    unknown: BTreeMap<String, usize>,
    /// Faces with less than three points.
    thin: usize,
    /// Whether some of the text is in another encoding.
    odd_text: bool,
}

/// The number that a word of a face or line stands for: from 1 on, or back from the last one.
fn number(word: &str, count: usize) -> Option<usize> {
    match word.parse::<i64>().ok()? {
        0 => None,
        n if n > 0 => Some(n as usize - 1),
        n => count.checked_sub(n.unsigned_abs() as usize),
    }
}

fn numbers(text: &str) -> Option<(V3, &str)> {
    let (mut out, mut rest) = (ZERO, text);
    for x in &mut out {
        let (word, later) = rest.split_once(char::is_whitespace).unwrap_or((rest, ""));
        *x = word.parse().ok().filter(|x: &f64| x.is_finite())?;
        rest = later.trim_start();
    }
    Some((out, rest))
}

impl File {
    fn read(path: &str, up: Up) -> Result<File, String> {
        let bytes = fs::read(path).map_err(|e| format!("{path}: {e}"))?;
        let mut file = File::parse(&bytes, up).map_err(|why| format!("{path}: {why}"))?;
        file.print = print_of(&bytes);
        Ok(file)
    }

    fn parse(bytes: &[u8], up: Up) -> Result<File, String> {
        let text = String::from_utf8_lossy(bytes);
        let mut out = File { odd_text: matches!(text, std::borrow::Cow::Owned(_)), ..File::default() };
        out.objects.push(Object::default());
        // In which object each point stands.
        let mut stands = Vec::new();
        let (mut now, [mut material, mut group, mut smooth]) = (0, [""; 3].map(Rc::<str>::from));
        let mut lines = text.trim_start_matches('\u{feff}').lines().enumerate();
        while let Some((at, line)) = lines.next() {
            let mut line = line.trim().to_string();
            while line.ends_with('\\') {
                line.pop();
                line += lines.next().map_or("", |next| next.1).trim_end();
            }
            let (word, rest) = line.split_once(char::is_whitespace).unwrap_or((&line, ""));
            let rest = rest.trim();
            let odd = || format!("line {} cannot be read: {line}", at + 1);
            let words = || rest.split('#').next().unwrap_or_default().split_whitespace();
            match word {
                "v" => {
                    let (place, tail) = numbers(rest).ok_or_else(odd)?;
                    out.points.push(up.read(place));
                    out.tails.push(tail.into());
                    stands.push(now);
                }
                "vt" => out.uvs.push(rest.into()),
                "vn" => out.normals.push(up.read(numbers(rest).ok_or_else(odd)?.0)),
                "f" => {
                    let counts = [out.points.len(), out.uvs.len(), out.normals.len()];
                    let corner = |word: &str| -> Option<Corner> {
                        let mut parts = word.split('/');
                        let mut next = |k: usize| match parts.next().unwrap_or_default() {
                            "" => Some(None),
                            word => number(word, counts[k]).map(Some),
                        };
                        Some(Corner { point: next(0)??, uv: next(1)?, normal: next(2)? })
                    };
                    let mut corners: Vec<Corner> = words().map(corner).collect::<Option<_>>().ok_or_else(odd)?;
                    corners.dedup_by_key(|corner| corner.point);
                    while corners.len() > 1 && corners[0].point == corners[corners.len() - 1].point {
                        corners.pop();
                    }
                    match corners.len() {
                        0..3 => out.thin += 1,
                        _ => {
                            let [material, group, smooth] = [&material, &group, &smooth].map(Rc::clone);
                            out.objects[now].faces.push(Face { corners, material, group, smooth });
                        }
                    }
                }
                "l" => {
                    let count = out.points.len();
                    let point = |word: &str| number(word.split('/').next()?, count);
                    let line = words().map(point).collect::<Option<_>>().ok_or_else(odd)?;
                    out.objects[now].lines.push(line);
                }
                "o" => {
                    let known = out.objects.iter().position(|object| object.name.as_deref() == Some(rest));
                    now = known.unwrap_or(out.objects.len());
                    if known.is_none() {
                        out.objects.push(Object { name: Some(rest.into()), ..Object::default() });
                    }
                }
                "usemtl" => material = rest.into(),
                "g" => group = rest.into(),
                "s" => smooth = rest.into(),
                "mtllib" => out.libraries.push(rest.into()),
                "" => {}
                _ if word.starts_with('#') => {}
                _ => *out.unknown.entry(word.into()).or_default() += 1,
            }
        }
        out.look_over(&stands)?;
        Ok(out)
    }

    /// Check that all numbers stand for something, and give the points that nothing uses to the object they stand in.
    fn look_over(&mut self, stands: &[usize]) -> Result<(), String> {
        let mut used = vec![false; self.points.len()];
        let missing = |what: &str| format!("a face or a line has a {what} that is not there");
        for v in self.objects.iter().flat_map(Object::points) {
            *used.get_mut(v).ok_or_else(|| missing("point"))? = true;
        }
        let corners = || self.objects.iter().flat_map(|object| &object.faces).flat_map(|face| &face.corners);
        if corners().any(|corner| corner.uv.is_some_and(|uv| uv >= self.uvs.len())) {
            return Err(missing("UV"));
        }
        if corners().any(|corner| corner.normal.is_some_and(|normal| normal >= self.normals.len())) {
            return Err(missing("normal"));
        }
        for v in (0..used.len()).filter(|&v| !used[v]) {
            self.objects[stands[v]].loose.push(v);
        }
        self.objects.retain(|object| object.points().next().is_some());
        Ok(())
    }

    /// What the objects are called; one without a name as the file.
    fn names(&self, path: &str) -> Vec<String> {
        let taken = |name: &str| self.objects.iter().any(|object| object.name.as_deref() == Some(name));
        let own = stem(path);
        let own = if taken(&own) { format!("{own} (no name)") } else { own };
        self.objects.iter().map(|object| object.name.clone().unwrap_or_else(|| own.clone())).collect()
    }

    /// The objects with these names, or all.
    fn chosen(&self, asked: Option<&str>, path: &str) -> Result<Vec<usize>, String> {
        asked.map_or(Ok((0..self.objects.len()).collect()), |asked| named(asked, &self.names(path)))
    }

    /// The points of these objects by their numbers in the file.
    fn points_of(&self, chosen: &[usize]) -> Vec<usize> {
        let mut has = vec![false; self.points.len()];
        chosen.iter().flat_map(|&k| self.objects[k].points()).for_each(|v| has[v] = true);
        (0..has.len()).filter(|&v| has[v]).collect()
    }

    /// Turn the normals along with the faces, from where the points were to where they are now. The faces that have the
    /// same normal at a point turn it together, so that what is smooth and what is sharp stays so.
    fn turn_normals(&mut self, before: &[V3]) {
        // How a face looks at each of its corners, by how wide it is there, as normals are usually made.
        let looks_at = |co: &[V3], points: &[usize]| {
            let way = |&[a, b, c]: &[usize; 3]| cross(sub(co[b], co[a]), sub(co[c], co[a]));
            let look = unit(triangles(co, points).iter().map(way).fold(ZERO, add));
            let count = points.len();
            let wide = |k: usize| {
                let to = |other: usize| unit(sub(co[points[other % count]], co[points[k]]));
                dot(to(k + 1), to(k + count - 1)).clamp(-1.0, 1.0).acos()
            };
            (0..count).map(|k| scale(look, wide(k))).collect::<Vec<_>>()
        };
        let faces = || self.objects.iter().flat_map(|object| &object.faces).enumerate();
        // Alone where the face is flat.
        let fan = |f: usize, face: &Face, corner: &Corner| {
            let normal = self.normals[corner.normal?].map(f64::to_bits);
            Some((corner.point, normal, face.flat().then_some(f)))
        };
        let mut looks = HashMap::new();
        for (f, face) in faces().filter(|(_, face)| face.corners.iter().any(|corner| corner.normal.is_some())) {
            let points = face.points();
            let (old, new) = (looks_at(before, &points), looks_at(&self.points, &points));
            for ((corner, old), new) in face.corners.iter().zip(old).zip(new) {
                if let Some(fan) = fan(f, face, corner) {
                    let sum = looks.entry(fan).or_insert((ZERO, ZERO));
                    *sum = (add(sum.0, old), add(sum.1, new));
                }
            }
        }
        let (mut normals, mut known, mut now) = (Vec::new(), HashMap::new(), Vec::new());
        for (f, face) in faces() {
            for corner in &face.corners {
                now.push(fan(f, face, corner).map(|fan| {
                    let (old, new) = looks[&fan];
                    let normal = fan.1.map(f64::from_bits);
                    let turned = if old == new { normal } else { turned(normal, unit(old), unit(new)) };
                    *known.entry(turned.map(f64::to_bits)).or_insert_with(|| {
                        normals.push(turned);
                        normals.len() - 1
                    })
                }));
            }
        }
        let corners = self.objects.iter_mut().flat_map(|object| &mut object.faces).flat_map(|face| &mut face.corners);
        corners.zip(now).for_each(|(corner, normal)| corner.normal = normal);
        self.normals = normals;
    }

    /// The text of the file. Every object comes with those of its points, UVs and normals that none before it has.
    fn written(&self, up: Up) -> String {
        let mut out = String::from("# meshdesk\n");
        self.libraries.iter().for_each(|library| line(&mut out, &["mtllib", library]));
        let mut points = Placed::new(self.points.len());
        let (mut uvs, mut normals) = (Placed::new(self.uvs.len()), Placed::new(self.normals.len()));
        let (mut material, mut group, mut smooth) = ("", "", "");
        let three = |p: V3| up.written(p).map(|x| (x + 0.0).to_string()).join(" ");
        for object in &self.objects {
            if let Some(name) = &object.name {
                line(&mut out, &["o", name]);
            }
            let corners = || object.faces.iter().flat_map(|face| &face.corners);
            points.place(object.points(), |v| line(&mut out, &["v", &three(self.points[v]), &self.tails[v]]));
            uvs.place(corners().filter_map(|corner| corner.uv), |k| line(&mut out, &["vt", &self.uvs[k]]));
            normals.place(corners().filter_map(|corner| corner.normal), |k| {
                line(&mut out, &["vn", &three(self.normals[k])]);
            });
            for face in &object.faces {
                // What was not said before the first of them can only be said by another word later.
                for (word, now, said, none) in [
                    ("usemtl", &face.material, &mut material, "None"), ("g", &face.group, &mut group, "default"),
                    ("s", &face.smooth, &mut smooth, "off"),
                ] {
                    if **now != **said {
                        line(&mut out, &[word, if now.is_empty() { none } else { now }]);
                        *said = now;
                    }
                }
                out += "f";
                for corner in &face.corners {
                    let _ = write!(out, " {}", points.at[corner.point]);
                    let _ = match (corner.uv.map(|k| uvs.at[k]), corner.normal.map(|k| normals.at[k])) {
                        (Some(uv), Some(normal)) => write!(out, "/{uv}/{normal}"),
                        (Some(uv), None) => write!(out, "/{uv}"),
                        (None, Some(normal)) => write!(out, "//{normal}"),
                        (None, None) => Ok(()),
                    };
                }
                out.push('\n');
            }
            for run in &object.lines {
                let run: Vec<String> = run.iter().map(|&v| points.at[v].to_string()).collect();
                line(&mut out, &["l", &run.join(" ")]);
            }
        }
        out
    }
}

fn line(out: &mut String, words: &[&str]) {
    *out += words.join(" ").trim_end();
    out.push('\n');
}

/// The numbers that things get in a file as they are written, from 1 on; 0 for one that is not there yet.
struct Placed {
    at: Vec<usize>,
    count: usize,
}

impl Placed {
    fn new(count: usize) -> Placed {
        Placed { at: vec![0; count], count: 0 }
    }

    /// Write those that are not there yet, in the order they had.
    fn place(&mut self, things: impl Iterator<Item = usize>, mut write: impl FnMut(usize)) {
        let mut new: Vec<usize> = things.filter(|&k| self.at[k] == 0).collect();
        new.sort_unstable();
        new.dedup();
        for k in new {
            self.count += 1;
            self.at[k] = self.count;
            write(k);
        }
    }
}

/// A direction turned the way that one unit vector has to go the shortest to the other.
fn turned(p: V3, from: V3, to: V3) -> V3 {
    let (axis, cos) = (cross(from, to), dot(from, to));
    if cos < -1.0 + 1e-12 {
        return scale(p, -1.0);
    }
    add(add(scale(p, cos), cross(axis, p)), scale(axis, dot(axis, p) / (1.0 + cos)))
}

/// Read objects to work on, or all of them.
pub fn open(path: &str, asked: Option<&str>, up: Up) -> Result<Found, String> {
    let file = File::read(path, up)?;
    let (chosen, names) = (file.chosen(asked, path)?, file.names(path));
    let points = file.points_of(&chosen);
    let mut at = vec![0; file.points.len()];
    points.iter().enumerate().for_each(|(number, &v)| at[v] = number);
    let mut out = Found { co: points.iter().map(|&v| file.points[v]).collect(), ..Found::default() };
    for &k in &chosen {
        let object = &file.objects[k];
        out.faces.extend(object.faces.iter().map(|face| face.points().iter().map(|&v| at[v]).collect::<Vec<_>>()));
        let mut materials: Vec<&str> = Vec::new();
        let slots = object.faces.iter().map(|face| {
            let known = materials.iter().position(|name| **name == *face.material);
            known.unwrap_or_else(|| {
                materials.push(&face.material);
                materials.len() - 1
            })
        });
        let slots: Vec<usize> = slots.collect();
        out.parts.push(json!({
            "object": names[k], "faces": object.faces.len(), "prints": file.print, "materials": materials,
            "face_material": slots, "wires": segments(&object.lines),
        }));
    }
    if file.odd_text {
        out.notes.push("note: some names in it are not in UTF-8; save writes them with other characters".into());
    }
    if file.thin > 0 {
        out.notes.push(format!("note: {} faces with less than three points are left out, also by save", file.thin));
    }
    if !file.unknown.is_empty() {
        let unknown: Vec<_> = file.unknown.iter().map(|(word, count)| format!("{word} ({count})")).collect();
        out.notes.push(format!("note: lines that are not known here are left out by save: {}", unknown.join(", ")));
    }
    Ok(out)
}

fn segments(lines: &[Vec<usize>]) -> usize {
    lines.iter().map(|line| line.len().saturating_sub(1)).sum()
}

/// Refuses a name that an object of the file has.
pub fn vacant(path: &str, name: &str, up: Up) -> Result<(), String> {
    match File::read(path, up)?.names(path).iter().any(|known| known == name) {
        true => Err(format!("there already is an object {name} in {path}; --object opens it")),
        false => Ok(()),
    }
}

/// Read all objects to look at them.
pub fn things(path: &str, up: Up) -> Result<Vec<Thing>, String> {
    let file = File::read(path, up)?;
    let mut at = vec![0; file.points.len()];
    let mut thing = |(object, name): (&Object, String)| {
        let mut points: Vec<usize> = object.points().collect();
        points.sort_unstable();
        points.dedup();
        points.iter().enumerate().for_each(|(number, &v)| at[v] = number);
        let cuts = object.faces.iter().flat_map(|face| cut(&file.points, &face.points()));
        let triangles = cuts.map(|triangle| triangle.map(|v| at[v])).collect();
        Thing { name, co: points.iter().map(|&v| file.points[v]).collect(), triangles, origin: ZERO }
    };
    Ok(file.objects.iter().zip(file.names(path)).map(&mut thing).collect())
}

/// Write the mesh of the session, with its points at `co`, and all else that the file holds.
pub fn save(session: &Session, co: Vec<V3>, anew: bool, out: &str) -> Result<Saved, String> {
    let meta = session.meta();
    let up = Up::of(meta["up"].as_str().unwrap_or_default());
    let path = meta["file"].as_str();
    let parts: Vec<&Value> = meta["parts"].as_array().into_iter().flatten().collect();
    let mut file = path.map_or_else(|| Ok(File::default()), |path| File::read(path, up))?;
    let names = path.map(|path| file.names(path)).unwrap_or_default();
    if parts.iter().any(|part| part["prints"] != file.print.as_str()) {
        return Err(format!(
            "{} changed since it was opened, and saving would undo that; open it again in a new folder",
            path.unwrap_or_default()
        ));
    }
    let own = parts.iter().filter_map(|part| names.iter().position(|name| part["object"] == name.as_str()));
    let own: Vec<usize> = own.collect();
    let mut saved = match meta["new"].as_str() {
        Some(name) if names.iter().any(|known| known == name) => {
            return Err(format!("there already is an object {name} in {}", path.unwrap_or_default()));
        }
        Some(name) => {
            add_object(&mut file, name, &names, session, co);
            Saved::default()
        }
        None if anew => replace(&mut file, &own, session, co),
        None => shift(&mut file, &own, &co, &names),
    };
    (saved.points, saved.faces) = (session.co.len(), session.faces.len());
    npz::replace(Path::new(out), "obj.new", file.written(up).as_bytes(), true)?;
    if !session.regions().is_empty() {
        saved.notes.push("the selections stay in the working folder: an .obj has no place for them".into());
    }
    let folder = |path: &str| Path::new(path).parent().map(Path::to_path_buf);
    if !file.libraries.is_empty() && path.is_some_and(|path| folder(path) != folder(out)) {
        let libraries = file.libraries.join(", ");
        saved.notes.push(format!("note: its materials are looked for beside it; copy {libraries} there"));
    }
    Ok(saved)
}

/// Only the points went elsewhere.
fn shift(file: &mut File, own: &[usize], co: &[V3], names: &[String]) -> Saved {
    let (points, before) = (file.points_of(own), file.points.clone());
    points.iter().zip(co).for_each(|(&v, &p)| file.points[v] = p);
    file.turn_normals(&before);
    let went = |v: usize| before[v] != file.points[v];
    let others = (0..names.len()).filter(|k| !own.contains(k) && file.objects[*k].points().any(went));
    let others: Vec<&str> = others.map(|k| names[k].as_str()).collect();
    let mut saved = Saved { moved: Some(points.iter().filter(|&&v| went(v)).count()), ..Saved::default() };
    if !others.is_empty() {
        let others = others.join(", ");
        saved.notes.push(format!("note: these objects have points in common with it, so they changed too: {others}"));
    }
    saved
}

/// Put an object in that has nothing from any other. It comes first, where no material is said yet.
fn add_object(file: &mut File, name: &str, names: &[String], session: &Session, co: Vec<V3>) {
    file.objects.iter_mut().zip(names).for_each(|(object, name)| object.name = Some(name.clone()));
    let first = file.points.len();
    file.tails.resize(first + co.len(), String::new());
    file.points.extend(co);
    let corner = |&v: &usize| Corner { point: first + v, uv: None, normal: None };
    let face = |face: &Vec<usize>| {
        let [material, group, smooth] = ["", "", "1"].map(Rc::from);
        Face { corners: face.iter().map(corner).collect(), material, group, smooth }
    };
    let faces = session.faces.iter().map(face).collect();
    file.objects.insert(0, Object { name: Some(name.into()), faces, ..Object::default() });
}

/// Give the objects the faces there are now, with all that still belongs to them.
fn replace(file: &mut File, own: &[usize], session: &Session, co: Vec<V3>) -> Saved {
    let (origins, points) = (&session.origins, file.points_of(own));
    let first = file.points.len();
    // The new points come after all of the file, which only what is not worked on uses still.
    let from: Vec<Option<usize>> = origins.points.iter().map(|from| from.map(|v| points[v])).collect();
    let now = from.iter().enumerate().filter_map(|(v, from)| Some(((*from)?, first + v)));
    let now: HashMap<usize, usize> = now.collect();
    let mut saved = Saved::default();
    let tails = points.iter().any(|&v| !file.tails[v].is_empty());
    if tails {
        saved.left.push("what stands behind the numbers of points, such as colors".into());
    }
    file.tails.resize(first + co.len(), String::new());
    file.points.extend(co);

    let mut old: Vec<(usize, Face)> = Vec::new();
    for &k in own {
        old.extend(file.objects[k].faces.drain(..).map(|face| (k, face)));
    }
    if old.iter().any(|(_, face)| face.corners.iter().any(|corner| corner.normal.is_some())) {
        saved.left.push("normals".into());
    }
    let has_uvs = old.iter().any(|(_, face)| face.corners.iter().any(|corner| corner.uv.is_some()));
    for ((face, belongs), made_of) in session.faces.iter().zip(session.belongs()).zip(&origins.faces) {
        // One that belongs to none has the first material and is smooth.
        let (object, mut worn) = old[belongs.unwrap_or(0)].clone();
        if belongs.is_none() {
            worn.smooth = "1".into();
        }
        // The UVs go along where all corners are of the face it is made of.
        let uv = |v: usize| {
            let corners = &old[(*made_of)?].1.corners;
            corners.iter().find(|corner| Some(corner.point) == from[v]).map(|corner| corner.uv)
        };
        let uvs: Option<Vec<Option<usize>>> = face.iter().map(|&v| uv(v)).collect();
        saved.bare += usize::from(has_uvs && uvs.is_none());
        let uvs = uvs.unwrap_or_else(|| vec![None; face.len()]);
        worn.corners = face.iter().zip(uvs).map(|(&v, uv)| Corner { point: first + v, uv, normal: None }).collect();
        file.objects[object].faces.push(worn);
    }
    let mut lost = 0;
    for &k in own {
        let object = &mut file.objects[k];
        // Faces without a material can only come before the first one that has one.
        object.faces.sort_by_key(|face| !face.material.is_empty());
        let (mut lines, before) = (Vec::new(), segments(&object.lines));
        for line in &object.lines {
            let runs = line.split(|v| !now.contains_key(v)).filter(|run| run.len() > 1);
            lines.extend(runs.map(|run| run.iter().map(|v| now[v]).collect::<Vec<_>>()));
        }
        lost += before - segments(&lines);
        object.lines = lines;
        object.loose = object.loose.iter().filter_map(|v| now.get(v).copied()).collect();
    }
    if lost > 0 {
        saved.left.push(format!("{lost} edges without a face"));
    }
    // Points that have lost all their faces are still there.
    let used: HashSet<usize> = own.iter().flat_map(|&k| file.objects[k].points()).collect();
    let alone = (first..file.points.len()).filter(|v| !used.contains(v));
    file.objects[own[0]].loose.extend(alone);
    saved
}
