//! Reading objects from a .blend and writing the result. Only this starts Blender, on the script blend.py.

use std::fs;
use std::io::ErrorKind;
use std::path::PathBuf;
use std::process::Command;

use meshdesk_core::matrix::scaled;
use meshdesk_core::npz::{Archive, integers, points};
use meshdesk_core::pose::Pose;
use meshdesk_core::session::{Origins, Session, ids, numbers, put_faces};
use meshdesk_core::vec3::*;
use serde_json::{Value, json};

use crate::file::{Found, Model};
use crate::save::{Saved, still_there};
use crate::select::{BARE, tints};

const SCRIPT: &str = include_str!("blend.py");
const BLENDER: &str = "MESHDESK_BLENDER";

/// What to work on: an object of the file, or the name of one that there shall be.
pub enum Wanted<'a> {
    Object(&'a str),
    New(&'a str),
}

/// Read the mesh from one file and the source from the same or another one, whichever is asked for.
pub fn open(
    mesh: Option<(&str, Wanted)>, source: Option<(&str, &str)>,
) -> Result<(Option<Found>, Option<Model>), String> {
    let (object, new) = match &mesh {
        Some((_, Wanted::Object(name))) => (Some(name), None),
        Some((_, Wanted::New(name))) => (None, Some(name)),
        None => (None, None),
    };
    let request = json!({
        "do": "open", "blend": mesh.as_ref().map(|mesh| mesh.0), "object": object, "new": new,
        "source": source.map(|source| source.1), "source_blend": source.map(|source| source.0),
    });
    let desk = Desk::new()?;
    let reply = desk.ask(&request)?;
    let arrays = Archive::read(&desk.0.join("mesh.npz"))?;
    let missing = |name: &str| format!("Blender gave no '{name}'");
    let floats = |name: &str| arrays.array(name).and_then(|a| a.points()).ok_or_else(|| missing(name));
    let whole = |name: &str| -> Result<Vec<usize>, String> {
        let values = arrays.array(name).and_then(|a| a.integers()).ok_or_else(|| missing(name))?;
        Ok(values.into_iter().map(|v| v as usize).collect())
    };
    let origin = [0, 1, 2].map(|axis| reply["origin"][axis].as_f64().unwrap_or(0.0));
    let found = || -> Result<Found, String> {
        let (co, corners, ends) = (floats("co")?, whole("corners")?, whole("ends")?);
        let starts = std::iter::once(0).chain(ends.iter().copied());
        let faces = starts.zip(&ends).map(|(start, &end)| corners[start..end].to_vec()).collect();
        let seams = whole("seams")?.as_chunks().0.iter().map(|&[a, b]| (a, b)).collect();
        let parts = reply["parts"].as_array().cloned().unwrap_or_default();
        Ok(Found { co, faces, seams, pinned: whole("fixed")?, parts, origin, notes: Vec::new() })
    };
    let model = || -> Result<Model, String> {
        let modifiers = reply["source_modifiers"].as_array().into_iter().flatten().filter_map(Value::as_str);
        let modifiers = modifiers.collect::<Vec<_>>().join(", ");
        let note = format!(
            "note: the source is read without its modifiers, so apply those that shape it: {modifiers}"
        );
        Ok(Model {
            co: floats("src_co")?,
            triangles: whole("src_tri")?.as_chunks().0.to_vec(),
            ends: whole("src_ends")?,
            origin,
            notes: if modifiers.is_empty() { Vec::new() } else { vec![note] },
        })
    };
    Ok((mesh.is_some().then(found).transpose()?, source.is_some().then(model).transpose()?))
}

/// Write the mesh of the session, with its points at `co`, and its selections to a new .blend. `back` is how the whole
/// was set to where the source stood, where that was needed.
pub fn save(session: &Session, co: &[V3], back: Option<&Pose>, anew: bool, out: &str) -> Result<Saved, String> {
    let desk = Desk::new()?;
    let mut arrays = Archive::default();
    arrays.put("co", points(co));
    let mut colors = tints(session, session);
    let new = &session.meta()["new"];
    let way = match (new.is_null(), anew) {
        (false, _) => "add",
        (true, true) => "replace",
        (true, false) => "save",
    };
    let mut saved = Saved::default();
    if anew {
        let (back, lost) = put_whole(&mut arrays, session);
        if lost > 0 {
            saved.notes.push(format!("{lost} faces set aside when it was opened are left out: their points are gone"));
        }
        colors.resize(colors.len() + back, None);
    }
    if colors.iter().any(Option::is_some) {
        let colors: Vec<_> = colors.into_iter().flat_map(|tint| tint.unwrap_or(BARE)).collect();
        arrays.put("colors", integers(colors.into_iter().map(i64::from), 3));
    }
    arrays.write(&desk.0.join("mesh.npz"))?;
    let request = json!({
        "do": way, "blend": session.meta()["file"], "parts": session.meta()["parts"], "out": out, "new": new,
        "origin": session.meta()["origin"], "way": back.map(|back| scaled(&back.turn, back.size)),
    });
    let reply = desk.ask(&request)?;
    let count = |name: &str| reply[name].as_u64().map(|count| count as usize);
    let listed = |name: &str| -> Vec<String> {
        reply[name].as_array().into_iter().flatten().filter_map(Value::as_str).map(String::from).collect()
    };
    let sharing = listed("sharing").join(", ");
    if !sharing.is_empty() {
        saved.notes.push(match anew {
            true => format!("note: these objects had the same mesh and keep the old one: {sharing}"),
            false => format!("note: these objects have the same mesh, so they changed too: {sharing}"),
        });
    }
    Ok(Saved {
        moved: count("moved"), points: count("points").unwrap_or(0), faces: count("faces").unwrap_or(0),
        bare: count("bare").unwrap_or(0), left: listed("left"), ..saved
    })
}

/// Put in all that makes up a new mesh, with the faces that were set aside at the end. Returns how many of those are
/// back, and how many are lost with their points.
fn put_whole(arrays: &mut Archive, session: &Session) -> (usize, usize) {
    let origins = &session.origins;
    let now = still_there(session);
    let (mut faces, mut from, mut belongs) = (session.faces.clone(), origins.faces.clone(), session.belongs());
    let mut lost = 0;
    for face in session.meta()["joined"]["aside"].as_array().into_iter().flatten() {
        let corners = ids(&face[1]).iter().map(|v| now.get(v).copied()).collect();
        match (face[0].as_u64(), corners) {
            (Some(number), Some(corners)) => {
                faces.push(corners);
                from.push(Some(number as usize));
                belongs.push(Some(number as usize));
            }
            _ => lost += 1,
        }
    }
    let back = faces.len() - session.faces.len();
    put_faces(arrays, &faces, &session.twins, &Origins { faces: from, ..origins.clone() });
    arrays.put("belongs", numbers(&belongs));
    (back, lost)
}

/// A temporary folder for one exchange with Blender, removed at the end.
struct Desk(PathBuf);

impl Desk {
    /// A folder that was not there before, so that nothing of another run is in it.
    fn new() -> Result<Desk, String> {
        let mut number = 0;
        loop {
            let folder = std::env::temp_dir().join(format!("meshdesk-{}-{number}", std::process::id()));
            match fs::create_dir(&folder) {
                Ok(()) => return Ok(Desk(folder)),
                Err(e) if e.kind() == ErrorKind::AlreadyExists => number += 1,
                Err(e) => return Err(format!("{}: {e}", folder.display())),
            }
        }
    }

    /// Run blend.py on a request and return its reply.
    fn ask(&self, request: &Value) -> Result<Value, String> {
        let script = self.0.join("blend.py");
        for (path, text) in [(&script, SCRIPT), (&self.0.join("request.json"), &request.to_string())] {
            fs::write(path, text).map_err(|e| format!("{}: {e}", path.display()))?;
        }
        let blender = find_blender()?;
        let done = Command::new(&blender)
            .args(["-b", "--factory-startup", "--python-exit-code", "1", "--python"])
            .arg(&script)
            .arg("--")
            .arg(&self.0)
            .output()
            .map_err(|e| format!("{}: {e}", blender.display()))?;
        let reply = fs::read_to_string(self.0.join("reply.json")).ok();
        let Some(reply) = reply.and_then(|text| serde_json::from_str::<Value>(&text).ok()) else {
            let printed = [done.stdout, done.stderr].concat();
            let printed = String::from_utf8_lossy(&printed);
            let lines: Vec<_> = printed.lines().collect();
            return Err(format!("Blender failed:\n{}", lines[lines.len().saturating_sub(25)..].join("\n")));
        };
        match reply["refused"].as_str() {
            Some(refusal) => Err(refusal.into()),
            None => Ok(reply),
        }
    }
}

impl Drop for Desk {
    fn drop(&mut self) {
        drop(fs::remove_dir_all(&self.0));
    }
}

/// The Blender named by MESHDESK_BLENDER, the one on the PATH, or the newest in the default install folder.
fn find_blender() -> Result<PathBuf, String> {
    if let Some(named) = std::env::var_os(BLENDER).map(PathBuf::from) {
        return if named.is_file() { Ok(named) } else { Err(format!("{BLENDER}: no file {}", named.display())) };
    }
    let program = format!("blender{}", std::env::consts::EXE_SUFFIX);
    let path = std::env::var_os("PATH").unwrap_or_default();
    if let Some(found) = std::env::split_paths(&path).map(|folder| folder.join(&program)).find(|file| file.is_file()) {
        return Ok(found);
    }
    let places = [
        (r"C:\Program Files\Blender Foundation", "blender.exe"),
        ("/Applications", "Contents/MacOS/Blender"),
    ];
    let mut found = Vec::new();
    for (place, inside) in places {
        for folder in fs::read_dir(place).into_iter().flatten().flatten().map(|entry| entry.path()) {
            let name = folder.file_name().unwrap_or_default().to_string_lossy().into_owned();
            let version: Vec<u32> = name.split(|c: char| !c.is_ascii_digit()).filter_map(|n| n.parse().ok()).collect();
            let file = folder.join(inside);
            if name.starts_with("Blender") && file.is_file() {
                found.push((version, file));
            }
        }
    }
    let newest = found.into_iter().max().map(|newest| newest.1);
    newest.ok_or_else(|| {
        format!("a .blend needs Blender, which was not found; set {BLENDER} to the executable, or use an .obj")
    })
}
