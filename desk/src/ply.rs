//! Reading the points and faces of a .ply file, as text or binary. All else in it, such as colors, is passed over.

use std::fs;

use meshdesk_core::session::Triangles;

use crate::file::{Thing, Up, cut, stem};

/// How the numbers are written.
#[derive(Clone, Copy)]
enum Form {
    Text,
    Little,
    Big,
}

#[derive(Clone, Copy)]
enum Kind {
    Signed(usize),
    Whole(usize),
    Real(usize),
}

struct Property {
    name: String,
    kind: Kind,
    /// For a list, what its length is written as.
    list: Option<Kind>,
}

struct Element {
    name: String,
    count: usize,
    properties: Vec<Property>,
}

/// What the file holds, as one object.
pub fn read(path: &str, up: Up) -> Result<Vec<Thing>, String> {
    let bytes = fs::read(path).map_err(|e| format!("{path}: {e}"))?;
    let (co, triangles) = parse(&bytes, up).map_err(|why| format!("{path}: {why}"))?;
    Ok(vec![Thing { name: stem(path), co, triangles, origin: [0.0; 3] }])
}

fn parse(bytes: &[u8], up: Up) -> Result<Triangles, String> {
    let mut rest = Rest { bytes, form: Form::Text };
    let elements = header(&mut rest)?;
    let (mut co, mut faces) = (Vec::new(), Vec::new());
    for Element { name, count, properties } in &elements {
        let at = |wanted: &str| properties.iter().position(|property| property.name == wanted);
        let single = |wanted: &str| at(wanted).filter(|&k| properties[k].list.is_none());
        let (points, corners) = match name.as_str() {
            "vertex" => match [single("x"), single("y"), single("z")] {
                [Some(x), Some(y), Some(z)] => (Some([x, y, z]), None),
                _ => return Err("its points have no x, y and z".into()),
            },
            "face" => match at("vertex_indices").or_else(|| at("vertex_index")) {
                Some(corners) if properties[corners].list.is_some() => (None, Some(corners)),
                _ => return Err("its faces have no list of points".into()),
            },
            _ => (None, None),
        };
        // What has no properties takes no room.
        for number in 0..if properties.is_empty() { 0 } else { *count } {
            let row = properties.iter().map(|property| rest.values(property)).collect::<Option<Vec<_>>>();
            let row = row.ok_or_else(|| format!("it cannot be read from {name} {number} of {count} on"))?;
            if let Some(places) = points {
                co.push(up.read(places.map(|k| row[k][0])));
            }
            if let Some(corners) = corners {
                faces.push(row[corners].clone());
            }
        }
    }
    let mut out = Vec::new();
    for (number, face) in faces.iter().enumerate() {
        let known = |&v: &f64| (v >= 0.0 && v < co.len() as f64 && v.fract() == 0.0).then_some(v as usize);
        let face: Option<Vec<usize>> = face.iter().map(known).collect();
        let face = face.ok_or_else(|| format!("face {number} has a point that is not there"))?;
        out.extend(cut(&co, &face));
    }
    Ok((co, out))
}

/// Read what the file says about itself; the numbers are left.
fn header(rest: &mut Rest) -> Result<Vec<Element>, String> {
    if rest.line().as_deref() != Some("ply") {
        return Err("it is not a .ply file".into());
    }
    let (mut form, mut elements) = (None, Vec::<Element>::new());
    loop {
        let line = rest.line().ok_or("its header has no end")?;
        let odd = || format!("its header has a line that is not known: {line}");
        match line.split_whitespace().collect::<Vec<_>>()[..] {
            [] | ["comment" | "obj_info", ..] => {}
            ["format", name, _] => {
                form = match name {
                    "ascii" => Some(Form::Text),
                    "binary_little_endian" => Some(Form::Little),
                    "binary_big_endian" => Some(Form::Big),
                    _ => return Err(odd()),
                }
            }
            ["element", name, count] => {
                let count = count.parse().map_err(|_| odd())?;
                elements.push(Element { name: name.into(), count, properties: Vec::new() });
            }
            ["property", ref what @ .., name] => {
                let (kind, list) = match what {
                    ["list", length, kind] => (kind_of(kind), Some(kind_of(length).ok_or_else(odd)?)),
                    [kind] => (kind_of(kind), None),
                    _ => return Err(odd()),
                };
                let property = Property { name: name.into(), kind: kind.ok_or_else(odd)?, list };
                elements.last_mut().ok_or_else(odd)?.properties.push(property);
            }
            ["end_header"] => break,
            _ => return Err(odd()),
        }
    }
    rest.form = form.ok_or("its header does not tell the format")?;
    Ok(elements)
}

fn kind_of(name: &str) -> Option<Kind> {
    Some(match name {
        "char" | "int8" => Kind::Signed(1),
        "short" | "int16" => Kind::Signed(2),
        "int" | "int32" => Kind::Signed(4),
        "uchar" | "uint8" => Kind::Whole(1),
        "ushort" | "uint16" => Kind::Whole(2),
        "uint" | "uint32" => Kind::Whole(4),
        "float" | "float32" => Kind::Real(4),
        "double" | "float64" => Kind::Real(8),
        _ => return None,
    })
}

/// What is not read yet.
struct Rest<'a> {
    bytes: &'a [u8],
    form: Form,
}

impl Rest<'_> {
    fn line(&mut self) -> Option<String> {
        let end = self.bytes.iter().position(|&b| b == b'\n')?;
        let line = String::from_utf8_lossy(&self.bytes[..end]).trim_end().to_string();
        self.bytes = &self.bytes[end + 1..];
        Some(line)
    }

    fn values(&mut self, property: &Property) -> Option<Vec<f64>> {
        let count = match property.list {
            Some(kind) => self.number(kind)? as usize,
            None => 1,
        };
        (0..count).map(|_| self.number(property.kind)).collect()
    }

    fn number(&mut self, kind: Kind) -> Option<f64> {
        if let Form::Text = self.form {
            let word = self.bytes.trim_ascii_start();
            let end = word.iter().position(u8::is_ascii_whitespace).unwrap_or(word.len());
            self.bytes = &word[end..];
            return std::str::from_utf8(&word[..end]).ok()?.parse().ok();
        }
        let (Kind::Signed(size) | Kind::Whole(size) | Kind::Real(size)) = kind;
        let (now, later) = self.bytes.split_at_checked(size)?;
        self.bytes = later;
        let add = |sum: u64, b: &u8| sum << 8 | u64::from(*b);
        let bits = match self.form {
            Form::Big => now.iter().fold(0, add),
            _ => now.iter().rev().fold(0, add),
        };
        let unused = 64 - 8 * size as u32;
        Some(match kind {
            Kind::Signed(_) => ((bits << unused) as i64 >> unused) as f64,
            Kind::Whole(_) => bits as f64,
            Kind::Real(4) => f32::from_bits(bits as u32).into(),
            Kind::Real(_) => f64::from_bits(bits),
        })
    }
}
