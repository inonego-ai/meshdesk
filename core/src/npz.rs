//! Reading and writing .npz and .npy files: arrays stored without compression, and texts beside them.

use std::fs::{self, File};
use std::io::Write;
use std::path::Path;
use std::sync::Arc;

use crate::vec3::V3;

pub struct Array {
    pub shape: Vec<usize>,
    kind: String,
    bytes: Vec<u8>,
}

/// The files in an .npz in the order they were stored: arrays, each still as the bytes of its .npy file, and texts.
/// Copies share the bytes.
#[derive(Default, Clone)]
pub struct Archive(Vec<(String, Arc<Vec<u8>>)>);

fn number(bytes: &[u8], at: usize, size: usize) -> Option<usize> {
    Some(bytes.get(at..at + size)?.iter().rev().fold(0, |sum, &b| sum << 8 | b as usize))
}

impl Archive {
    pub fn read(path: &Path) -> Result<Archive, String> {
        let bytes = fs::read(path).map_err(|e| format!("{}: {e}", path.display()))?;
        Archive::parse(&bytes).ok_or_else(|| format!("{} is not an archive of plain arrays", path.display()))
    }

    fn parse(bytes: &[u8]) -> Option<Archive> {
        let end = (0..bytes.len().saturating_sub(21)).rev().find(|&i| bytes[i..].starts_with(b"PK\x05\x06"))?;
        let mut at = number(bytes, end + 16, 4)?;
        let mut entries = Vec::new();
        for _ in 0..number(bytes, end + 10, 2)? {
            let (stored, size) = (number(bytes, at + 10, 2)? == 0, number(bytes, at + 24, 4)?);
            let name_size = number(bytes, at + 28, 2)?;
            let local = number(bytes, at + 42, 4)?;
            if !bytes.get(at..)?.starts_with(b"PK\x01\x02") || !stored {
                return None;
            }
            let name = String::from_utf8(bytes.get(at + 46..at + 46 + name_size)?.to_vec()).ok()?;
            let start = local + 30 + number(bytes, local + 26, 2)? + number(bytes, local + 28, 2)?;
            entries.push((name, Arc::new(bytes.get(start..start + size)?.to_vec())));
            at += 46 + name_size + number(bytes, at + 30, 2)? + number(bytes, at + 32, 2)?;
        }
        Some(Archive(entries))
    }

    pub fn array(&self, name: &str) -> Option<Array> {
        let file = format!("{name}.npy");
        Array::parse(&self.0.iter().find(|entry| entry.0 == file)?.1)
    }

    /// Take a text file out.
    pub fn take_text(&mut self, file: &str) -> Option<String> {
        let at = self.0.iter().position(|entry| entry.0 == file)?;
        String::from_utf8(Arc::unwrap_or_clone(self.0.remove(at).1)).ok()
    }

    /// Take over every file of another archive.
    pub fn merge(&mut self, other: Archive) {
        for (file, bytes) in other.0 {
            self.put_file(file, bytes);
        }
    }

    pub fn is_empty(&self) -> bool {
        self.0.is_empty()
    }

    pub fn remove(&mut self, name: &str) {
        let file = format!("{name}.npy");
        self.0.retain(|entry| entry.0 != file);
    }

    /// The arrays that the other archive has not or has differently.
    pub fn unlike(&self, other: &Archive) -> Archive {
        Archive(self.0.iter().filter(|entry| !other.0.contains(entry)).cloned().collect())
    }

    /// The names of the arrays that the other archive does not have.
    pub fn unknown_to(&self, other: &Archive) -> Vec<&str> {
        let new = self.0.iter().filter(|entry| other.0.iter().all(|known| known.0 != entry.0));
        new.map(|entry| entry.0.trim_end_matches(".npy")).collect()
    }

    pub fn put(&mut self, name: &str, npy: Vec<u8>) {
        self.put_file(format!("{name}.npy"), Arc::new(npy));
    }

    fn put_file(&mut self, file: String, bytes: Arc<Vec<u8>>) {
        match self.0.iter_mut().find(|entry| entry.0 == file) {
            Some(entry) => entry.1 = bytes,
            None => self.0.push((file, bytes)),
        }
    }

    pub fn write(&self, path: &Path) -> Result<(), String> {
        self.write_with(path, &[])
    }

    /// Write the arrays, and beside them texts under the given names.
    pub fn write_with(&self, path: &Path, texts: &[(&str, &str)]) -> Result<(), String> {
        let arrays = self.0.iter().map(|(name, data)| (name.as_str(), data.as_slice()));
        let texts = texts.iter().map(|(name, text)| (*name, text.as_bytes()));
        let files: Vec<(&str, &[u8])> = arrays.chain(texts).collect();
        let (mut out, mut list) = (Vec::new(), Vec::new());
        for &(name, data) in &files {
            let (start, size) = (out.len() as u32, data.len() as u32);
            let mut common = vec![20, 0, 0, 0, 0, 0, 0, 0, 0x21, 0];    // version, flags, stored, 1980-01-01
            for value in [crc32fast::hash(data), size, size] {
                common.extend(value.to_le_bytes());
            }
            common.extend((name.len() as u16).to_le_bytes());
            common.extend([0, 0]);
            out.extend(b"PK\x03\x04");
            out.extend(&common);
            out.extend(name.as_bytes());
            out.extend(data);
            list.extend(b"PK\x01\x02\x14\x00");
            list.extend(&common);
            list.extend([0; 10]);
            list.extend(start.to_le_bytes());
            list.extend(name.as_bytes());
        }
        let (start, count) = (out.len() as u32, (files.len() as u16).to_le_bytes());
        out.extend(&list);
        out.extend(b"PK\x05\x06\0\0\0\0");
        out.extend(count);
        out.extend(count);
        out.extend((list.len() as u32).to_le_bytes());
        out.extend(start.to_le_bytes());
        out.extend([0, 0]);
        // What the numbers above can count to.
        if out.len() > u32::MAX as usize {
            return Err(format!("{} would be larger than 4 GB, which it cannot be", path.display()));
        }
        replace(path, "new", &out, true)
    }
}

/// Write a file whole or not at all: beside the old one first, with another extension, and then in its place. One that
/// has to `last` is on the disk before it takes that place. What a stopped run left is written over by the next.
pub fn replace(path: &Path, extension: &str, bytes: &[u8], last: bool) -> Result<(), String> {
    let fresh = path.with_extension(extension);
    let write = || {
        let mut file = File::create(&fresh)?;
        file.write_all(bytes)?;
        if last {
            file.sync_all()?;
        }
        drop(file);
        fs::rename(&fresh, path)
    };
    write().map_err(|e| {
        drop(fs::remove_file(&fresh));
        format!("{}: {e}", path.display())
    })
}

impl Array {
    pub fn parse(bytes: &[u8]) -> Option<Array> {
        let start = match bytes.get(6)? {
            1 => 10 + number(bytes, 8, 2)?,
            _ => 12 + number(bytes, 8, 4)?,
        };
        let header = std::str::from_utf8(bytes.get(10..start)?).ok()?;
        if !bytes.starts_with(b"\x93NUMPY") || header.contains("'fortran_order': True") {
            return None;
        }
        let kind = header.split("'descr': '").nth(1)?.split('\'').next()?.to_string();
        let shape = header.split("'shape': (").nth(1)?.split(')').next()?;
        let shape = shape.split(',').filter_map(|part| part.trim().parse().ok()).collect();
        Some(Array { shape, kind, bytes: bytes[start..].to_vec() })
    }

    pub fn floats(&self) -> Option<Vec<f64>> {
        (self.kind == "<f8").then(|| self.bytes.as_chunks().0.iter().map(|&b| f64::from_le_bytes(b)).collect())
    }

    pub fn points(&self) -> Option<Vec<V3>> {
        (self.shape.last() == Some(&3)).then(|| self.floats())?.map(|flat| flat.as_chunks().0.to_vec())
    }

    pub fn integers(&self) -> Option<Vec<i64>> {
        match self.kind.as_str() {
            "<i8" => Some(self.bytes.as_chunks().0.iter().map(|&b| i64::from_le_bytes(b)).collect()),
            "<i4" => Some(self.bytes.as_chunks().0.iter().map(|&b| i32::from_le_bytes(b) as i64).collect()),
            _ => None,
        }
    }
}

/// Points as an .npy file.
pub fn points(points: &[V3]) -> Vec<u8> {
    npy("<f8", &format!("{}, 3", points.len()), points.iter().flatten().flat_map(|x| x.to_le_bytes()))
}

/// Numbers as an .npy file, in rows of the given width.
pub fn integers(values: impl ExactSizeIterator<Item = i64>, width: usize) -> Vec<u8> {
    let shape = if width == 1 { format!("{},", values.len()) } else { format!("{}, {width}", values.len() / width) };
    npy("<i8", &shape, values.flat_map(i64::to_le_bytes))
}

fn npy(kind: &str, shape: &str, data: impl Iterator<Item = u8>) -> Vec<u8> {
    let mut header = format!("{{'descr': '{kind}', 'fortran_order': False, 'shape': ({shape}), }}");
    while (10 + header.len() + 1) % 64 != 0 {
        header.push(' ');
    }
    header.push('\n');
    let mut out = b"\x93NUMPY\x01\x00".to_vec();
    out.extend((header.len() as u16).to_le_bytes());
    out.extend(header.as_bytes());
    out.extend(data);
    out
}
