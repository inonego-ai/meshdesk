//! A small software renderer, so that views need no GPU and no Blender.

use std::collections::{HashMap, HashSet};

use meshdesk_core::camera::Camera;
use meshdesk_core::mesh::{Edge, face_area, key};
use meshdesk_core::session::{Color, Marks};
use meshdesk_core::vec3::*;

use crate::select::BARE;

const BACKGROUND: Color = [61, 61, 61];
const EDGE: Color = [25, 25, 25];
const RIM: Color = [70, 150, 255];
/// Points that no command may change.
const LOCK: Color = [25, 45, 150];
const POINT: Color = [255, 110, 0];
const LEADER: Color = [255, 225, 60];
const PAPER: Color = [235, 235, 235];
const INK: Color = [10, 10, 10];
/// The outline of another shape over the one that is drawn.
const OUTLINE: Color = [255, 60, 60];
/// Letters as 3 by 5 dots, row by row from the top, the first dot in the highest bit. Capitals stand for small ones.
const LETTERS: [(char, u16); 42] = [
    ('0', 0b111101101101111), ('1', 0b010110010010111), ('2', 0b111001111100111), ('3', 0b111001111001111),
    ('4', 0b101101111001001), ('5', 0b111100111001111), ('6', 0b111100111101111), ('7', 0b111001001001001),
    ('8', 0b111101111101111), ('9', 0b111101111001111), ('A', 0b010101111101101), ('B', 0b110101110101110),
    ('C', 0b011100100100011), ('D', 0b110101101101110), ('E', 0b111100110100111), ('F', 0b111100110100100),
    ('G', 0b011100101101011), ('H', 0b101101111101101), ('I', 0b111010010010111), ('J', 0b001001001101010),
    ('K', 0b101101110101101), ('L', 0b100100100100111), ('M', 0b101111111101101), ('N', 0b110101101101101),
    ('O', 0b010101101101010), ('P', 0b110101110100100), ('Q', 0b010101101110011), ('R', 0b110101110101101),
    ('S', 0b011100010001110), ('T', 0b111010010010010), ('U', 0b101101101101111), ('V', 0b101101101101010),
    ('W', 0b101101111111101), ('X', 0b101101010101101), ('Y', 0b101101010010010), ('Z', 0b111001010100111),
    ('_', 0b000000000000111), ('-', 0b000000111000000), ('.', 0b000000000000010), (' ', 0), ('?', 0b111001010000010),
    ('#', 0b101111101111101),
];
/// Where the words of a point may go: directions in degrees, tried at each distance in pixels.
const TURNS: [f64; 16] = [
    0.0, -45.0, 45.0, -90.0, 90.0, -135.0, 135.0, 180.0, -22.0, 22.0, -68.0, 68.0, -112.0, 112.0, -158.0, 158.0,
];
const GAPS: [f64; 6] = [4.0, 10.0, 18.0, 28.0, 40.0, 54.0];

/// What is drawn of one state of the mesh, or of the source.
#[derive(Default)]
pub struct Scene<'a> {
    pub faces: Vec<&'a [usize]>,
    /// The color of each face; without any, all are bare.
    pub tints: Vec<Option<Color>>,
    pub edges: &'a [Edge],
    pub rims: HashSet<Edge>,
    pub locked: &'a [bool],
    pub labels: Vec<usize>,
    /// A shape to draw the outline of over it all: its points and faces.
    pub outline: Option<(&'a [V3], Vec<&'a [usize]>)>,
}

/// Pixels between images that are side by side.
pub const GAP: usize = 8;

pub struct Image {
    pub width: usize,
    pub height: usize,
    pixels: Vec<Color>,
}

impl Image {
    fn new(width: usize, height: usize, color: Color) -> Image {
        Image { width, height, pixels: vec![color; width * height] }
    }

    /// A filled rectangle; what lies outside the image is cut off.
    fn fill(&mut self, left: i64, top: i64, width: i64, height: i64, color: Color) {
        let within = |at: i64, size: usize| at.clamp(0, size as i64) as usize;
        for y in within(top, self.height)..within(top + height, self.height) {
            let row = y * self.width;
            self.pixels[row + within(left, self.width)..row + within(left + width, self.width)].fill(color);
        }
    }

    /// The images side by side with a gap between them.
    pub fn beside(images: &[Image]) -> Image {
        let width = images.iter().map(|image| image.width + GAP).sum::<usize>() - GAP;
        let mut out = Image::new(width, images[0].height, [20, 20, 20]);
        let mut left = 0;
        for image in images {
            for (y, row) in image.pixels.chunks(image.width).enumerate() {
                out.pixels[y * width + left..][..image.width].copy_from_slice(row);
            }
            left += image.width + GAP;
        }
        out
    }

    pub fn png(&self) -> Result<Vec<u8>, String> {
        let told = |e: png::EncodingError| format!("the image: {e}");
        let mut out = Vec::new();
        let mut encoder = png::Encoder::new(&mut out, self.width as u32, self.height as u32);
        encoder.set_color(png::ColorType::Rgb);
        encoder.set_compression(png::Compression::Fast);
        let mut writer = encoder.write_header().map_err(told)?;
        writer.write_image_data(self.pixels.as_flattened()).map_err(told)?;
        writer.finish().map_err(told)?;
        Ok(out)
    }
}

/// The straight way from a to b in steps of at most one pixel, both ends included, without what lies outside of an
/// image `size` pixels wide and high.
fn trace(a: V3, b: V3, size: usize) -> impl Iterator<Item = V3> {
    let count = (b[0] - a[0]).abs().max((b[1] - a[1]).abs()) as usize + 1;
    let (mut first, mut last) = (0.0f64, 1.0f64);
    for axis in 0..2 {
        let (from, way) = (a[axis], b[axis] - a[axis]);
        let (one, other) = ((-1.0 - from) / way, (size as f64 + 1.0 - from) / way);
        // Along an axis it does not move on, it is inside all the way or not at all.
        if way != 0.0 {
            (first, last) = (first.max(one.min(other)), last.min(one.max(other)));
        } else if from < -1.0 || from > size as f64 + 1.0 {
            last = -1.0;
        }
    }
    let start = (first * count as f64) as usize;
    let end = if first > last { start } else { ((last * count as f64).ceil() as usize).min(count) + 1 };
    (start..end).map(move |i| if i == count { b } else { add(a, scale(sub(b, a), i as f64 / count as f64)) })
}

/// How near each pixel of a square image shows a shape.
fn depths(faces: &[&[usize]], at: &[V3], res: usize) -> Vec<f64> {
    let mut image = Image::new(res, res, BACKGROUND);
    let mut depth = vec![f64::NEG_INFINITY; res * res];
    for face in faces {
        fan(face).for_each(|corners| triangle(&mut image, &mut depth, corners.map(|v| at[v]), BARE));
    }
    depth
}

/// The triangles that a face is drawn as.
fn fan(face: &[usize]) -> impl Iterator<Item = [usize; 3]> {
    (1..face.len().saturating_sub(1)).map(|k| [face[0], face[k], face[k + 1]])
}

/// Paint the pixels where a shape ends in front of what is behind it by more than `step`.
fn trim(image: &mut Image, depth: &[f64], step: f64) {
    let res = image.width;
    for (y, x) in (1..res - 1).flat_map(|y| (1..res - 1).map(move |x| (y, x))) {
        let i = y * res + x;
        if [i - 1, i + 1, i - res, i + res].iter().any(|&j| depth[i] > depth[j] + step) {
            image.pixels[i] = OUTLINE;
        }
    }
}

/// A picture, and what could not be written into it.
pub struct Drawing {
    pub image: Image,
    /// How many of the words found no free place.
    pub missed: usize,
    /// How many of the points to label are behind something or outside the picture.
    pub hidden: usize,
}

/// The shape from one side.
pub fn draw(scene: &Scene, co: &[V3], camera: &Camera, marks: Option<&Marks>) -> Drawing {
    let res = camera.res;
    let mut image = Image::new(res, res, BACKGROUND);
    let mut depth = vec![f64::NEG_INFINITY; res * res];
    let at: Vec<V3> = co.iter().map(|&p| camera.project(p)).collect();
    let light = unit(add(camera.to, sub(scale(camera.up, 0.5), scale(camera.right, 0.4))));
    for (f, &face) in scene.faces.iter().enumerate() {
        let shade = 0.45 + 0.55 * dot(unit(face_area(co, face)), light).max(0.0);
        let tint = scene.tints.get(f).copied().flatten().unwrap_or(BARE);
        let color = tint.map(|c| (c as f64 * shade) as u8);
        fan(face).for_each(|corners| triangle(&mut image, &mut depth, corners.map(|v| at[v]), color));
    }

    let slack = camera.size * 0.012;
    // Inside by the given number of pixels, and not behind a face.
    let seen = |p: V3, border: f64| {
        let inside = |x: f64| x >= border - 1.0 && x < res as f64 - border;
        inside(p[0]) && inside(p[1]) && p[2] >= depth[p[1] as usize * res + p[0] as usize] - slack
    };
    let painted: HashMap<Edge, Color> =
        marks.into_iter().flat_map(|marks| &marks.edges).map(|&(a, b, color)| (key(a, b), color)).collect();
    for &(a, b) in scene.edges {
        let (color, width) = match painted.get(&(a, b)) {
            Some(&color) => (color, 2),
            None if scene.rims.contains(&(a, b)) => (RIM, 2),
            None => (EDGE, 1),
        };
        for p in trace(at[a], at[b], res).filter(|&p| seen(p, 1.0)) {
            image.fill(p[0] as i64, p[1] as i64, width, width, color);
        }
    }
    for v in (0..scene.locked.len()).filter(|&v| scene.locked[v] && seen(at[v], 4.0)) {
        image.fill(at[v][0] as i64 - 2, at[v][1] as i64 - 2, 5, 5, LOCK);
    }
    for &(v, color) in marks.into_iter().flat_map(|marks| &marks.dots) {
        if seen(at[v], 6.0) {
            image.fill(at[v][0] as i64 - 4, at[v][1] as i64 - 4, 9, 9, color);
        }
    }
    if let Some((co, faces)) = &scene.outline {
        let at: Vec<V3> = co.iter().map(|&p| camera.project(p)).collect();
        trim(&mut image, &depths(faces, &at, res), 0.03 * camera.size);
    }
    for (run, color) in marks.into_iter().flat_map(|marks| &marks.lines) {
        let run: Vec<V3> = run.iter().map(|&p| camera.project(p)).collect();
        for p in run.windows(2).flat_map(|pair| trace(pair[0], pair[1], res)).filter(|&p| seen(p, 2.0)) {
            image.fill(p[0] as i64, p[1] as i64, 2, 2, *color);
        }
    }
    for (at, color) in marks.into_iter().flat_map(|marks| &marks.specks) {
        let p = camera.project(*at);
        if seen(p, 3.0) {
            image.fill(p[0] as i64 - 1, p[1] as i64 - 1, 3, 3, *color);
        }
    }
    let numbers = scene.labels.iter().map(|&v| (v.to_string(), at[v], POINT));
    let places = marks.into_iter().flat_map(|marks| &marks.places);
    let places = places.map(|(at, text, color)| (text.clone(), camera.project(*at), *color));
    let words: Vec<_> = places.chain(numbers).filter(|(_, p, _)| seen(*p, 3.0)).collect();
    let missed = write(&mut image, &words);
    let hidden = scene.labels.iter().filter(|&&v| !seen(at[v], 3.0)).count();
    Drawing { image, missed, hidden }
}

fn triangle(image: &mut Image, depth: &mut [f64], [p, q, r]: [V3; 3], color: Color) {
    let area = (q[1] - r[1]) * (p[0] - r[0]) + (r[0] - q[0]) * (p[1] - r[1]);
    if area.abs() < 1e-9 {
        return;
    }
    let range = |axis: usize, size: usize| {
        let (low, high) = (p[axis].min(q[axis]).min(r[axis]), p[axis].max(q[axis]).max(r[axis]));
        low.max(0.0) as usize..((high + 2.0).max(0.0) as usize).min(size)
    };
    for y in range(1, image.height) {
        for x in range(0, image.width) {
            let (dx, dy) = (x as f64 + 0.5 - r[0], y as f64 + 0.5 - r[1]);
            let a = ((q[1] - r[1]) * dx + (r[0] - q[0]) * dy) / area;
            let b = ((r[1] - p[1]) * dx + (p[0] - r[0]) * dy) / area;
            let c = 1.0 - a - b;
            let (near, i) = (a * p[2] + b * q[2] + c * r[2], y * image.width + x);
            if a.min(b).min(c) >= -1e-6 && near > depth[i] {
                depth[i] = near;
                image.pixels[i] = color;
            }
        }
    }
}

/// The dots of a letter; those of a question mark for one that there are none of.
fn letter(wanted: char) -> u16 {
    let found = |wanted: char| LETTERS.iter().find(|letter| letter.0 == wanted).map(|letter| letter.1);
    found(wanted.to_ascii_uppercase()).or(found('?')).unwrap_or(0)
}

/// Whether all of a text can be written into a picture.
pub fn writable(text: &str) -> bool {
    text.chars().all(|c| LETTERS.iter().any(|letter| letter.0 == c.to_ascii_uppercase()))
}

struct Label {
    text: String,
    point: V3,
    left: i64,
    top: i64,
    far: bool,
}

const TALL: i64 = 12;
/// Pixels: points nearer than this crowd each other. The most crowded gets its words first.
const NEAR: f64 = 40.0;

fn wide(text: &str) -> i64 {
    8 * text.chars().count() as i64 + 1
}

/// Put the words of every point where they cover no others and no point; those that had to go far get a line to their
/// point. Returns how many found no place.
fn write(image: &mut Image, points: &[(String, V3, Color)]) -> usize {
    let res = image.width as i64;
    let mut taken = Image::new(image.width, image.height, [0; 3]);
    points.iter().for_each(|(_, p, _)| taken.fill(p[0] as i64 - 2, p[1] as i64 - 2, 5, 5, [1; 3]));
    // The points sorted into squares, so that those near one are found without going through all.
    let square = |p: V3| [0, 1].map(|k| (p[k] / NEAR) as usize);
    let mut squares: HashMap<[usize; 2], Vec<V3>> = HashMap::new();
    points.iter().for_each(|&(_, p, _)| squares.entry(square(p)).or_default().push(p));
    let crowd = |p: V3| {
        let [x, y] = square(p);
        let around = (x.saturating_sub(1)..=x + 1).flat_map(|x| (y.saturating_sub(1)..=y + 1).map(move |y| [x, y]));
        let near = around.filter_map(|square| squares.get(&square)).flatten();
        near.filter(|q| (p[0] - q[0]).hypot(p[1] - q[1]) < NEAR).count()
    };
    let named = points.iter().filter(|(text, ..)| !text.is_empty());
    let mut order: Vec<_> = named.map(|(text, p, _)| (crowd(*p), text, *p)).collect();
    order.sort_by_key(|&(crowd, ..)| std::cmp::Reverse(crowd));
    let mut placed = Vec::new();
    for &(_, text, point) in &order {
        let (w, h) = (wide(text), TALL);
        let free = |left: i64, top: i64| {
            let row = |y: i64| &taken.pixels[(y * res + left) as usize..=(y * res + left + w) as usize];
            let inside = left >= 0 && left + w < res && top >= 0 && top + h < res;
            inside && (top..=top + h).all(|y| row(y).iter().all(|c| c[0] == 0))
        };
        let place = |gap: f64, turn: f64| {
            let (dy, dx) = turn.to_radians().sin_cos();
            let x = point[0] + dx * (gap + w as f64 / 2.0 * dx.abs());
            let y = point[1] + dy * (gap + h as f64 / 2.0 * dy.abs());
            ((x - w as f64 / 2.0) as i64, (y - h as f64 / 2.0) as i64)
        };
        let places = GAPS.iter().flat_map(|&gap| TURNS.iter().map(move |&turn| (gap, place(gap, turn))));
        let found = places.into_iter().find(|&(_, (left, top))| free(left, top));
        if let Some((gap, (left, top))) = found {
            taken.fill(left, top, w + 1, h + 1, [1; 3]);
            placed.push(Label { text: text.clone(), point, left, top, far: gap > GAPS[0] });
        }
    }
    for label in placed.iter().filter(|label| label.far) {
        let x = label.point[0].clamp(label.left as f64, (label.left + wide(&label.text) - 1) as f64);
        let y = label.point[1].clamp(label.top as f64, (label.top + TALL - 1) as f64);
        trace(label.point, [x, y, 0.0], image.width).for_each(|p| image.fill(p[0] as i64, p[1] as i64, 1, 1, LEADER));
    }
    points.iter().for_each(|(_, p, color)| image.fill(p[0] as i64 - 2, p[1] as i64 - 2, 5, 5, *color));
    for label in &placed {
        image.fill(label.left, label.top, wide(&label.text), TALL, PAPER);
        for (i, letter) in label.text.chars().map(letter).enumerate() {
            for dot in (0..15).filter(|dot| letter >> (14 - dot) & 1 == 1) {
                let (x, y) = (label.left + 1 + 8 * i as i64 + 2 * (dot % 3), label.top + 1 + 2 * (dot / 3));
                image.fill(x, y, 2, 2, INK);
            }
        }
    }
    points.len() - placed.len()
}
