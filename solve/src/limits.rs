//! The limits points keep on their way: no face turned over among those around it, no two parts of the mesh through
//! each other, no corner of a face too wide, and no quad folded. The first two always hold; the others give way where
//! they would take too much.

use std::collections::BTreeMap;
use std::sync::atomic::{AtomicUsize, Ordering::Relaxed};

use meshdesk_core::boxes::{Boxes, span};
use meshdesk_core::faces::{Among, BENT, FLAT, Fold, Parts, Through, halves, quads};
use meshdesk_core::mesh::{Edge, Mesh, face_area, key, steps};
use meshdesk_core::shared::shared;
use meshdesk_core::vec3::*;

/// Degrees: the widest a corner of a face may be, a little inside what counts as pressed flat.
const WIDE: f64 = FLAT - 1.0;
/// Degrees: the furthest a quad may be folded, a little inside what counts as folded.
const FOLDED: f64 = BENT - 1.0;
/// Degrees: how much less than it may a face looks away from those around it, where it is not further away already.
pub const LESS: f64 = 1.0;
/// Cells: how far a point may be pushed off its place at most to open a corner or a fold. Where the form itself is flat
/// or folded, it opens only so far.
pub const PUSH: f64 = 2.0;
/// How much a line that points slide along comes before the rest: they leave it only where a limit is in the way.
pub const FIRM: f64 = 100.0;
/// Cells: the same to pull out what runs through each other, which comes before such lines, open corners and folds.
const PULL: f64 = 8.0 * FIRM;
/// Cells: how near two parts of the mesh may come. Parts nearer than twice this may close half of what is between them.
pub const GAP: f64 = 0.05;
/// Cells: parts nearer than this are kept from each other from the start; others join when they would meet.
pub const NEAR: f64 = 0.3;

/// How many limits there may be at once: 1 GB of them, each with four points and kept a second time to be solved.
const MOST: usize = (1 << 30) / (2 * (size_of::<Limit>() + 4 * size_of::<(usize, V3)>()));

/// Names a limit from one round to the next.
pub type Name = (u8, [usize; 4]);

/// The sum of the points, each along its direction, must be at least `least`.
pub struct Limit {
    pub name: Name,
    pub points: Vec<(usize, V3)>,
    pub least: f64,
    /// The most force it may use, in cells off the place; none for a limit that always holds.
    pub most: Option<f64>,
    pub cell: f64,
}

impl Limit {
    /// How far the places miss the limit.
    pub fn short(&self, co: &[V3]) -> f64 {
        (self.least - self.points.iter().map(|&(v, way)| dot(co[v], way)).sum::<f64>()).max(0.0)
    }
}

/// Two limits for every corner of every quad with a point among `these`: how far it is from being too wide and from
/// turning over, as the arc its neighbors go. Sides that were short when the mesh was opened make a short arc.
pub fn corners(mesh: &Mesh, co: &[V3], opened: &[V3], size: &[f64], these: &[bool]) -> Vec<Limit> {
    let mut out = Vec::new();
    for (f, face) in mesh.faces.iter().enumerate() {
        let &[p, q, r, s] = face.as_slice() else { continue };
        if !face.iter().any(|&v| these[v]) {
            continue;
        }
        let (one, two) = (sub(co[r], co[p]), sub(co[s], co[q]));
        let whole = cross(one, two);
        let normal = unit(whole);
        for i in 0..4 {
            let [at, after, before] = [0, 1, 3].map(|k| face[(i + k) % 4]);
            let (ahead, back) = (sub(co[after], co[at]), sub(co[before], co[at]));
            let turned = cross(ahead, back);
            let (sine, cosine) = (dot(normal, turned), dot(ahead, back));
            let angle = sine.atan2(cosine);
            // A corner turned over is one wider than half a turn, up to where it is rather one closed too far.
            let angle = if angle < -std::f64::consts::FRAC_PI_2 { angle + std::f64::consts::TAU } else { angle };
            let cell = size[at];
            // How the angle changes with each point: over both its sides, and over the way the face looks.
            let sides = [after, before].map(|v| distance(opened[v], opened[at]));
            let arc = (sides[0] * sides[1] / (sides[0] + sides[1]).max(1e-12 * cell)).clamp(1e-3 * cell, cell / 2.0);
            let by = arc / (sine * sine + cosine * cosine).max(1e-18 * cell.powi(4));
            let side = |over: V3, other: V3| scale(sub(scale(over, cosine), scale(other, sine)), by);
            let (to_after, to_before) = (side(cross(back, normal), back), side(cross(normal, ahead), ahead));
            let lean = scale(sub(turned, scale(normal, sine)), cosine * by / norm(whole).max(1e-9 * cell * cell));
            let (first, second) = (cross(two, lean), cross(lean, one));
            let ways = [
                (after, to_after),
                (before, to_before),
                (at, scale(add(to_after, to_before), -1.0)),
                (r, first),
                (p, scale(first, -1.0)),
                (s, second),
                (q, scale(second, -1.0)),
            ];
            let mut points = [p, q, r, s].map(|v| (v, ZERO));
            for (v, way) in ways {
                points.iter_mut().filter(|part| part.0 == v).for_each(|part| part.1 = sub(part.1, way));
            }
            let now: f64 = points.iter().map(|&(v, way)| dot(co[v], way)).sum();
            let least = now + (angle - WIDE.to_radians()) * arc;
            let most = Some(PUSH);
            let other = points.map(|(v, way)| (v, scale(way, -1.0)));
            out.push(Limit { name: (0, [f, i, 0, 0]), points: points.to_vec(), least, most, cell });
            out.push(Limit { name: (0, [f, i, 1, 0]), points: other.to_vec(), least: -now - angle * arc, most, cell });
        }
    }
    out
}

/// A limit for every quad with a point among `these`: how far it is from being folded, as the arc its halves go.
/// Halves that were narrow when the mesh was opened make a short arc. In a `tangle`, where faces run through each
/// other, it is not known which way a quad would open.
pub fn folds(
    mesh: &Mesh,
    co: &[V3],
    opened: &[V3],
    size: &[f64],
    these: &[bool],
    tangle: &[bool],
) -> Vec<Limit> {
    let limit = |(f, quad): (usize, [usize; 4])| {
        let cell = quad.iter().map(|&v| size[v]).fold(f64::MAX, f64::min);
        let [p, q, r, s] = quad;
        let narrow = [[p, q, r, s], [q, r, s, p]].map(|quad| {
            let Fold { along, halves, .. } = Fold::over(opened, quad);
            let [one, two] = halves.map(|half| norm(half) / norm(along).max(1e-9 * cell));
            one * two / (one + two).max(1e-12 * cell)
        });
        let arc = narrow.into_iter().fold(cell / 2.0, f64::min).max(1e-3 * cell);
        let Fold { quad: [a, b, c, d], along, halves, angle } = Fold::of(co, quad);
        // How the fold opens with each point: with the corners off the diagonal, and with its ends by their share.
        let long = norm(along).max(1e-9 * cell);
        let open = |half: V3| scale(half, -angle.signum() * arc * long / dot(half, half).max(1e-18 * cell.powi(4)));
        let [to_b, to_d] = halves.map(open);
        let [at_b, at_d] = [b, d].map(|v| dot(sub(co[v], co[a]), along) / long.powi(2));
        let to_a = add(scale(to_b, at_b - 1.0), scale(to_d, at_d - 1.0));
        let to_c = add(scale(to_b, -at_b), scale(to_d, -at_d));
        let points = vec![(a, to_a), (b, to_b), (c, to_c), (d, to_d)];
        let now: f64 = points.iter().map(|&(v, way)| dot(co[v], way)).sum();
        let least = now + (angle.abs() - FOLDED.to_radians()) * arc;
        Limit { name: (4, [f, 0, 0, 0]), points, least, most: Some(PUSH), cell }
    };
    quads(mesh, these).filter(|(_, quad)| !quad.iter().all(|&v| tangle[v])).map(limit).collect()
}

/// A limit for every face among others: how far it is from turning over, as the arc its corners go. `most` is how many
/// degrees it may look away from those around it.
pub fn turns(mesh: &Mesh, among: &[Among], most: &[f64], co: &[V3], size: &[f64]) -> Vec<Limit> {
    let limit = |(among, &most): (&Among, &f64)| {
        let own = &mesh.faces[among.face];
        let cell = own.iter().map(|&v| size[v]).fold(f64::MAX, f64::min);
        let arc = cell / 2.0;
        let around = among.around(mesh, co);
        let (look, there) = (unit(face_area(co, own)), unit(around));
        let (sine, cosine) = (norm(cross(look, there)).max(1e-3), dot(look, there));
        // How far a face turns back when a point of it goes a way, where `back` is the way its normal has to go.
        let mut points = Vec::new();
        let mut turn = |face: &[usize], back: V3| {
            let area = face_area(co, face);
            let back = scale(back, arc / (sine * norm(area).max(1e-6 * cell * cell)));
            let back = sub(back, scale(unit(area), dot(back, unit(area))));
            for i in 0..face.len() {
                let [after, before] = [1, face.len() - 1].map(|k| co[face[(i + k) % face.len()]]);
                points.push((face[i], cross(sub(after, before), back)));
            }
        };
        turn(own, sub(there, scale(look, cosine)));
        let back = scale(sub(look, scale(there, cosine)), 1.0 / norm(around).max(1e-3));
        among.beside.iter().for_each(|&f| turn(&mesh.faces[f], back));
        let now: f64 = points.iter().map(|&(v, way)| dot(co[v], way)).sum();
        let least = now + (among.away(mesh, co) - most).to_radians() * arc;
        Limit { name: (3, [among.face, 0, 0, 0]), points, least, most: None, cell }
    };
    among.iter().zip(most).map(limit).collect()
}

/// The shares of the corners in the place on a triangle nearest to a point.
fn on_triangle([a, b, c]: [V3; 3], p: V3) -> [f64; 3] {
    let (ab, ac, ap) = (sub(b, a), sub(c, a), sub(p, a));
    let (aa, bb, m) = (dot(ab, ab), dot(ac, ac), dot(ab, ac));
    let (u, v) = (dot(ab, ap), dot(ac, ap));
    let whole = aa * bb - m * m;
    if whole > 1e-12 * aa * bb {
        let (s, t) = ((u * bb - v * m) / whole, (v * aa - u * m) / whole);
        if s >= 0.0 && t >= 0.0 && s + t <= 1.0 {
            return [1.0 - s - t, s, t];
        }
    }
    let side = |p0: V3, p1: V3| {
        let s = share_to(p, p0, p1);
        (s, distance(p, add(p0, scale(sub(p1, p0), s))))
    };
    let (ab, bc, ca) = (side(a, b), side(b, c), side(c, a));
    if ab.1 <= bc.1 && ab.1 <= ca.1 {
        [1.0 - ab.0, ab.0, 0.0]
    } else if bc.1 <= ca.1 {
        [0.0, 1.0 - bc.0, bc.0]
    } else {
        [ca.0, 0.0, 1.0 - ca.0]
    }
}

/// How far along each of two edges the places are where they are nearest.
fn on_edges([p, q]: [V3; 2], [r, s]: [V3; 2]) -> (f64, f64) {
    let (one, two, from) = (sub(q, p), sub(s, r), sub(p, r));
    let (a, e, f) = (dot(one, one).max(1e-24), dot(two, two).max(1e-24), dot(two, from));
    let (b, c) = (dot(one, two), dot(one, from));
    let whole = a * e - b * b;
    let mut t = if whole > 1e-12 * a * e { ((b * f - c * e) / whole).clamp(0.0, 1.0) } else { 0.5 };
    let mut u = (b * t + f) / e;
    if !(0.0..=1.0).contains(&u) {
        u = u.clamp(0.0, 1.0);
        t = ((b * u - c) / a).clamp(0.0, 1.0);
    }
    (t, u)
}

/// What of which points makes a way: the sum of the points times their shares.
type Shares = [(usize, f64); 4];

/// The way that they make.
fn way(shares: &Shares, co: &[V3]) -> V3 {
    shares.iter().fold(ZERO, |sum, &(v, share)| add(sum, scale(co[v], share)))
}

/// The least that one of the points has.
fn least(shares: &Shares, of: &[f64]) -> f64 {
    shares.iter().map(|&(v, _)| of[v]).fold(f64::MAX, f64::min)
}

/// From a triangle to a point.
fn over(co: &[V3], v: usize, three: [usize; 3]) -> Shares {
    let on = on_triangle(three.map(|w| co[w]), co[v]);
    [(v, 1.0), (three[0], -on[0]), (three[1], -on[1]), (three[2], -on[2])]
}

/// From one edge to another.
fn beside(co: &[V3], (a, b): Edge, (c, d): Edge) -> Shares {
    let (t, u) = on_edges([co[a], co[b]], [co[c], co[d]]);
    [(a, 1.0 - t), (b, t), (c, u - 1.0), (d, -u)]
}

/// The limit for two parts, unless they are further apart than the `reach` of one of their points.
fn gap(
    name: Name,
    shares: &dyn Fn(&[V3]) -> Shares,
    co: &[V3],
    opened: &[V3],
    size: &[f64],
    reach: Option<&[f64]>,
) -> Option<Limit> {
    let now = shares(co);
    let apart = way(&now, co);
    let far = norm(apart);
    let cell = least(&now, size);
    if reach.is_some_and(|reach| far > least(&now, reach)) || far < 1e-9 * cell {
        return None;
    }
    let before = norm(way(&shares(opened), opened));
    let points = now.map(|(v, share)| (v, scale(apart, share / far))).to_vec();
    Some(Limit { name, points, least: (GAP * cell).min(before / 2.0).min(far), most: None, cell })
}

/// A limit for every edge that runs through a face: how far it is from being out again. That is with one of its ends
/// back through the face, past a side of the face where the surface does not go on, or over the ridge of a quad that is
/// not flat; whichever takes those of the points that are `moving` the least way. What is the same way for several
/// edges is one limit.
pub fn tangles(mesh: &Mesh, co: &[V3], size: &[f64], moving: &[bool], through: &Through) -> Vec<Limit> {
    let takes = |shares: &Shares| {
        let own = shares.iter().filter(|(v, _)| moving[*v]).map(|(_, share)| share * share).sum::<f64>();
        norm(way(shares, co)) / own.sqrt()
    };
    // Whether an edge that goes past a side of a face would run through the face behind that side.
    let goes_on = |f: usize, (c, d): Edge, out: V3| {
        let into = |g: usize| mesh.faces[g].iter().map(|&v| dot(out, sub(co[v], co[c]))).sum::<f64>();
        mesh.faces_at(c, d).iter().any(|&g| g != f && into(g) > 0.0)
    };
    let limit = |&((a, b), f): &(Edge, usize)| {
        let face = &mesh.faces[f];
        let ends = [a, b].into_iter().filter(|v| !face.contains(v));
        let halved = |v| halves(face).enumerate().map(move |(i, three)| ((5, [v, f, i, 0]), over(co, v, three)));
        let back = ends.flat_map(halved);
        let other = |(c, d): Edge| ![a, b].iter().any(|&v| v == c || v == d);
        let sides = steps(face, true).into_iter().filter(|&side| other(side));
        // The two edges have one name, whichever of them runs through a face of the other.
        let named = |side: Edge| {
            let (one, two) = ((a, b).min(side), (a, b).max(side));
            ((6, [one.0, one.1, two.0, two.1]), beside(co, (a, b), side))
        };
        let past = sides.map(|(c, d)| (key(c, d), named(key(c, d))));
        let past = past.filter(|(side, (_, shares))| !goes_on(f, *side, scale(way(shares, co), -1.0)));
        // A quad that is not flat is highest along a diagonal, and an edge may only cut through that ridge.
        let quad: Option<[usize; 4]> = face.as_slice().try_into().ok();
        let ridges = quad.into_iter().flat_map(|[a, b, c, d]| [((a, c), [b, d]), ((b, d), [a, c])]);
        let over = ridges.filter(|(ridge, _)| other(*ridge)).map(|((c, d), others)| (c, others, named(key(c, d))));
        let over = over.filter(|(c, others, (_, shares))| {
            let into = way(shares, co);
            others.iter().all(|&v| dot(into, sub(co[v], co[*c])) >= 0.0)
        });
        let ways = back.chain(past.map(|past| past.1)).chain(over.map(|over| over.2));
        let ways = ways.filter(|(_, shares)| takes(shares).is_finite());
        let (name, shares) = ways.min_by(|one, two| takes(&one.1).total_cmp(&takes(&two.1)))?;
        let far = norm(way(&shares, co));
        let cell = least(&shares, size);
        // One that only just runs through is on no side yet that it could be told from.
        let out = scale(way(&shares, co), -1.0 / far);
        let points = shares.map(|(v, share)| (v, scale(out, share))).to_vec();
        let limit = Limit { name, points, least: GAP * cell, most: Some(PULL), cell };
        (far > 1e-9 * cell).then_some((name, limit))
    };
    through.iter().filter_map(limit).collect::<BTreeMap<_, _>>().into_values().collect()
}

/// An error where there are more limits than there is room for.
fn room(count: usize) -> Result<(), String> {
    if count <= MOST {
        return Ok(());
    }
    Err(format!(
        "parts of the mesh are near each other in more than {MOST} places here; to keep them apart takes more than \
         1 GB"
    ))
}

/// Adds the limits for edges and faces that would run through each other, however far apart they are now.
pub fn met(
    out: &mut Vec<Limit>,
    mesh: &Mesh,
    co: &[V3],
    opened: &[V3],
    size: &[f64],
    through: &[(Edge, usize)],
) -> Result<(), String> {
    for &((a, b), f) in through {
        room(out.len())?;
        let face = &mesh.faces[f];
        for v in [a, b].into_iter().filter(|v| !face.contains(v)) {
            for (i, three) in halves(face).enumerate() {
                out.extend(gap((1, [v, f, i, 0]), &|co| over(co, v, three), co, opened, size, None));
            }
        }
        for (i, &c) in face.iter().enumerate() {
            for (c, d) in face[i + 1..].iter().map(|&d| key(c, d)) {
                if ![a, b].iter().any(|v| [c, d].contains(v)) {
                    let name = (2, [a, b, c, d]);
                    out.extend(gap(name, &|co| beside(co, (a, b), (c, d)), co, opened, size, None));
                }
            }
        }
    }
    room(out.len())
}

/// Adds a limit for every two parts of the mesh that are near each other and share no point: a point and a triangle, or
/// two edges. Within a `tangle`, where parts run through each other already, they are on no side worth keeping.
/// `opened` is how the mesh was before, and `near` how many of their own cells apart they are at most, though never
/// more than two rows: where cells are long and thin, many rows of the same surface would be other parts too.
pub fn gaps(
    out: &mut Vec<Limit>,
    parts: &Parts,
    co: &[V3],
    opened: &[V3],
    size: &[f64],
    tangle: &[bool],
    near: f64,
) -> Result<(), String> {
    let Parts { mesh, these, faces, points, edges } = parts;
    let mut reach = vec![0.0; mesh.count];
    for &v in points {
        let next = mesh.neighbors[v].iter().map(|&w| distance(opened[v], opened[w])).fold(f64::MAX, f64::min);
        reach[v] = (near * size[v]).min(2.0 * next);
    }
    // Counted while they are found, as long and thin cells can have far more of them than there is room for.
    let count = AtomicUsize::new(out.len());
    let limit = |name: Name, shares: &dyn Fn(&[V3]) -> Shares| {
        let found = if count.load(Relaxed) > MOST { None } else { gap(name, shares, co, opened, size, Some(&reach)) };
        count.fetch_add(found.is_some() as usize, Relaxed);
        found
    };
    let boxes = Boxes::new(faces.iter().map(|&f| span(&mesh.faces[f], co, 0.0)));
    let of_point = |&v: &usize, out: &mut Vec<Limit>| {
        for f in boxes.beside(span(&[v], co, reach[v])).into_iter().map(|i| faces[i]) {
            let face = &mesh.faces[f];
            let tangled = tangle[v] && face.iter().all(|&w| tangle[w]);
            if tangled || face.contains(&v) || !(these[v] || face.iter().any(|&w| these[w])) {
                continue;
            }
            for (i, three) in halves(face).enumerate() {
                out.extend(limit((1, [v, f, i, 0]), &|co| over(co, v, three)));
            }
        }
    };
    out.append(&mut shared(points, 100, of_point));
    room(count.load(Relaxed))?;
    // A bent quad can be touched along its diagonals too.
    let quads = faces.iter().map(|&f| &mesh.faces[f]).filter(|face| face.len() == 4);
    let diagonals = quads.flat_map(|face| [key(face[0], face[2]), key(face[1], face[3])]);
    let all: Vec<Edge> = edges.iter().copied().chain(diagonals).collect();
    let boxes = Boxes::new(all.iter().map(|&(a, b)| span(&[a, b], co, 0.0)));
    let of_edge = |&e: &usize, out: &mut Vec<Limit>| {
        let (a, b) = all[e];
        for other in boxes.beside(span(&[a, b], co, reach[a].min(reach[b]))).into_iter().filter(|&other| other > e) {
            let (c, d) = all[other];
            let ours = [a, b, c, d].iter().any(|&v| these[v]);
            let tangled = [a, b, c, d].iter().all(|&v| tangle[v]);
            if !ours || tangled || a == c || a == d || b == c || b == d {
                continue;
            }
            out.extend(limit((2, [a, b, c, d]), &|co| beside(co, (a, b), (c, d))));
        }
    };
    out.append(&mut shared(&(0..edges.len()).collect::<Vec<_>>(), 100, of_edge));
    room(count.load(Relaxed))
}
