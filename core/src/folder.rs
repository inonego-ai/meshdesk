//! The files of a working folder, and who may touch them when. No other module opens them.
//!
//! | File | Written |
//! |---|---|
//! | `state.npz` | as a whole, in the place of the one before |
//! | `opened.npz` | once, the first state |
//! | `history/<number>.npz` | once. What a state counts among its steps never changes and is never removed |
//! | `edit.lock` | never; the system locks it for the one who changes the folder |
//! | `marks/`, `views/` | as a whole. They belong to no state; marks name the points they were made for |
//!
//! Several commands may run on one folder at the same time. Who changes something holds `edit.lock` from reading the
//! state until the new one is written, so no change is made on a state that was replaced meanwhile, and others that
//! want to change something wait. Who only looks waits for nothing and keeps nobody waiting: the state is read in one
//! go, and the steps it counts stay as they are.
//!
//! A command can be stopped at any moment. A step is written before the state that counts it, and both are on the disk
//! before they take their names. So the folder holds either the state before or the one after. A step that no state
//! came to count is written over by the next one.

use std::fs::{self, File, TryLockError};
use std::io::ErrorKind;
use std::path::{Path, PathBuf};

use serde_json::{Map, Value, json};

use crate::npz::{Archive, replace};
use crate::renumber::Numbers;

/// How the files are laid out; a folder from before a change of it is refused.
const LAYOUT: u64 = 9;
/// The most characters in a name, so that any system can have a file of that name.
const LONGEST: usize = 60;
const LOCK: &str = "edit.lock";
const STATE: &str = "state.npz";
const OPENED: &str = "opened.npz";
/// The texts in the state, beside the arrays: names and settings, and the steps that led to it.
const META: &str = "meta.json";
const BOOK: &str = "steps.json";
/// The text in a step.
const NOTES: &str = "notes.json";

/// One thing that was done.
#[derive(Clone)]
pub(crate) struct Entry {
    number: usize,
    /// What it was, in words.
    pub did: String,
    /// Whether it changed points or faces, not only names and settings.
    pub mesh: bool,
    /// Whether it changed the numbers of points and faces.
    pub renumbered: bool,
}

/// All that was done and not taken back.
#[derive(Clone, Default)]
pub(crate) struct Book {
    pub entries: Vec<Entry>,
    /// The number of the next step. It never goes back, so no number is used twice.
    next: usize,
}

impl Book {
    fn read(text: &str) -> Option<Book> {
        let book: Value = serde_json::from_str(text).ok().filter(|book: &Value| book["layout"] == LAYOUT)?;
        let number = |value: &Value| value.as_u64().map(|number| number as usize);
        let entry = |entry: &Value| {
            Some(Entry {
                number: number(&entry["number"])?,
                did: entry["did"].as_str()?.to_string(),
                mesh: entry["mesh"].as_bool()?,
                renumbered: entry["renumbered"].as_bool()?,
            })
        };
        let entries = book["steps"].as_array()?.iter().map(entry).collect::<Option<_>>()?;
        Some(Book { entries, next: number(&book["next"])? })
    }

    fn written(&self) -> String {
        let entry = |entry: &Entry| {
            json!({"number": entry.number, "did": entry.did, "mesh": entry.mesh, "renumbered": entry.renumbered})
        };
        let steps: Vec<Value> = self.entries.iter().map(entry).collect();
        json!({"layout": LAYOUT, "next": self.next, "steps": steps}).to_string()
    }

    /// As it was when only the first of its steps were done.
    pub fn until(&self, count: usize) -> Book {
        Book { entries: self.entries[..count].to_vec(), next: self.next }
    }
}

/// All that a state is made of.
#[derive(Clone)]
pub(crate) struct Contents {
    pub arrays: Archive,
    /// Names, settings and where the mesh is from. It always has the same entries.
    pub meta: Value,
}

/// All that leads from a state back to the one before.
pub(crate) struct Step {
    /// The arrays that were different, and the names of those that were not there.
    arrays: Archive,
    added: Vec<String>,
    /// The entries of the names and settings that were different.
    meta: Map<String, Value>,
    /// How the numbers of points and faces changed, if they did.
    pub numbers: Option<Numbers>,
}

impl Step {
    /// The step between two states; None when they are the same.
    pub fn between(before: &Contents, after: &Contents, numbers: Option<Numbers>) -> Option<Step> {
        let entries = before.meta.as_object().into_iter().flatten();
        let meta: Map<_, _> = entries.filter(|(name, value)| after.meta[name] != **value).map(own).collect();
        let arrays = before.arrays.unlike(&after.arrays);
        let added: Vec<String> = after.arrays.unknown_to(&before.arrays).into_iter().map(String::from).collect();
        // Other faces are another numbering, even where every number is still in use.
        let numbers = numbers.filter(|numbers| !arrays.is_empty() || !numbers.same());
        let step = Step { arrays, added, meta, numbers };
        (step.mesh() || !step.meta.is_empty()).then_some(step)
    }

    fn mesh(&self) -> bool {
        !self.arrays.is_empty() || !self.added.is_empty() || self.numbers.is_some()
    }

    /// Make of the state after the step the one before it, exactly as it was.
    pub fn take_back(self, state: &mut Contents) {
        self.added.iter().for_each(|name| state.arrays.remove(name));
        state.arrays.merge(self.arrays);
        for (name, value) in self.meta {
            state.meta[name] = value;
        }
    }
}

fn own((name, value): (&String, &Value)) -> (String, Value) {
    (name.clone(), value.clone())
}

/// Refuses what cannot be both the name of a selection and that of a file. Names are given with commas between them.
pub(crate) fn usable(name: &str) -> Result<(), String> {
    let taken = |c: char| c.is_control() || ",/\\:*?\"<>|".contains(c);
    let long = name.chars().count() > LONGEST;
    match long || name.trim() != name || name.is_empty() || name.starts_with(['.', '-']) || name.contains(taken) {
        true => Err(format!(
            "'{name}' cannot be a name; it can have up to {LONGEST} characters, but none of , / \\ : * ? \" < > | \
             and no . or - at the beginning"
        )),
        false => Ok(()),
    }
}

/// The right to change the folder, until it is dropped or the program ends in whatever way.
pub(crate) struct Hold {
    _lock: File,
}

#[derive(Clone)]
pub(crate) struct Folder(PathBuf);

fn told(path: &Path) -> impl Fn(std::io::Error) -> String {
    move |e| format!("{}: {e}", path.display())
}

impl Folder {
    pub fn new(path: &str) -> Folder {
        Folder(std::path::absolute(path).unwrap_or_else(|_| path.into()))
    }

    /// Refuses a folder that already holds a session.
    pub fn vacant(&self) -> Result<(), String> {
        match self.0.join(STATE).exists() {
            true => Err(format!("{} already holds a session; use another folder", self.0.display())),
            false => Ok(()),
        }
    }

    /// Why there is no file of a session at this path.
    fn missing(&self, path: &Path) -> String {
        match self.vacant() {
            Ok(()) => format!("no session in {}; run meshdesk open first", self.0.display()),
            Err(_) => format!("{} is missing; open the file again in a new folder", path.display()),
        }
    }

    /// Begin a session.
    pub fn begin(&self, state: &Contents) -> Result<(), String> {
        self.vacant()?;
        fs::create_dir_all(&self.0).map_err(told(&self.0))?;
        let lock = self.0.join(LOCK);
        File::options().create(true).truncate(false).write(true).open(&lock).map_err(told(&lock))?;
        let hold = self.hold()?;
        // Another command may have begun one here in the meantime.
        self.vacant()?;
        self.write(&hold, OPENED, state, &Book::default())?;
        self.write(&hold, STATE, state, &Book::default())
    }

    /// Have the folder for changing it, after whoever has it now.
    pub fn hold(&self) -> Result<Hold, String> {
        let path = self.0.join(LOCK);
        let file = File::options().write(true).open(&path).map_err(|e| match e.kind() {
            ErrorKind::NotFound => self.missing(&path),
            _ => told(&path)(e),
        })?;
        match file.try_lock() {
            Ok(()) => return Ok(Hold { _lock: file }),
            Err(TryLockError::Error(e)) => return Err(told(&path)(e)),
            Err(TryLockError::WouldBlock) => {}
        }
        eprintln!("another command is changing {}; waiting for it", self.0.display());
        file.lock().map_err(told(&path))?;
        Ok(Hold { _lock: file })
    }

    /// The state there is now.
    pub fn read(&self) -> Result<(Contents, Book), String> {
        self.read_state(STATE)
    }

    /// The state that everything began with.
    pub fn opened(&self) -> Result<(Contents, Book), String> {
        self.read_state(OPENED)
    }

    fn read_state(&self, name: &str) -> Result<(Contents, Book), String> {
        let path = self.0.join(name);
        if !path.exists() {
            return Err(self.missing(&path));
        }
        let mut arrays = Archive::read(&path)?;
        let book = arrays.take_text(BOOK).and_then(|text| Book::read(&text)).ok_or_else(|| {
            format!("{} is from another version; open the file again in a new folder", self.0.display())
        })?;
        let meta = arrays.take_text(META).and_then(|text| serde_json::from_str(&text).ok());
        let meta = meta.ok_or_else(|| format!("{} has no usable {META}", path.display()))?;
        Ok((Contents { arrays, meta }, book))
    }

    fn write(&self, _: &Hold, name: &str, state: &Contents, book: &Book) -> Result<(), String> {
        state.arrays.write_with(&self.0.join(name), &[(META, &state.meta.to_string()), (BOOK, &book.written())])
    }

    fn step_path(&self, number: usize) -> PathBuf {
        self.0.join("history").join(format!("{number:04}.npz"))
    }

    pub fn step(&self, entry: &Entry) -> Result<Step, String> {
        let path = self.step_path(entry.number);
        let mut arrays = Archive::read(&path)?;
        let broken = || format!("{} has no usable {NOTES}", path.display());
        let notes = arrays.take_text(NOTES).and_then(|notes| serde_json::from_str::<Value>(&notes).ok());
        let mut notes = notes.ok_or_else(broken)?;
        let names = notes["added"].as_array().ok_or_else(broken)?.iter();
        let added = names.filter_map(Value::as_str).map(String::from).collect();
        let numbers = match notes["numbers"].take() {
            Value::Null => None,
            numbers => Some(Numbers::read(&numbers).ok_or_else(broken)?),
        };
        let Value::Object(meta) = notes["meta"].take() else { return Err(broken()) };
        Ok(Step { arrays, added, meta, numbers })
    }

    /// Put a state in the place of the one before, with the step that leads back.
    pub fn advance(&self, hold: &Hold, state: &Contents, book: &Book, did: &str, step: Step) -> Result<Book, String> {
        let (path, mesh, renumbered) = (self.step_path(book.next), step.mesh(), step.numbers.is_some());
        let numbers = step.numbers.as_ref().map(Numbers::written);
        let notes = json!({"added": step.added, "meta": step.meta, "numbers": numbers});
        fs::create_dir_all(self.0.join("history")).map_err(told(&path))?;
        step.arrays.write_with(&path, &[(NOTES, &notes.to_string())])?;
        let mut book = book.clone();
        book.entries.push(Entry { number: book.next, did: did.into(), mesh, renumbered });
        book.next += 1;
        self.write(hold, STATE, state, &book)?;
        Ok(book)
    }

    /// Put back the state from before the last step. Returns what is taken back and how many steps are left.
    pub fn undo(&self) -> Result<(String, usize), String> {
        let hold = self.hold()?;
        let (mut state, mut book) = self.read()?;
        let last = book.entries.pop().ok_or("nothing to undo")?;
        self.step(&last)?.take_back(&mut state);
        self.write(&hold, STATE, &state, &book)?;
        Ok((last.did, book.entries.len()))
    }

    /// Put a file into `marks` or `views`; returns its path.
    pub fn put(&self, place: &str, name: &str, extension: &str, bytes: &[u8]) -> Result<PathBuf, String> {
        usable(name)?;
        let place = self.0.join(place);
        fs::create_dir_all(&place).map_err(told(&place))?;
        let path = place.join(format!("{name}.{extension}"));
        // No lock keeps others from writing the same one now.
        replace(&path, &format!("new{}", std::process::id()), bytes, false)?;
        Ok(path)
    }

    /// A file from `marks` or `views`, if it is there.
    pub fn bytes(&self, place: &str, name: &str) -> Option<Vec<u8>> {
        fs::read(self.0.join(place).join(name)).ok()
    }

    /// A text from there.
    pub fn text(&self, place: &str, name: &str) -> Option<String> {
        self.bytes(place, name).and_then(|bytes| String::from_utf8(bytes).ok())
    }
}
