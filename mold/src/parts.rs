//! Which points of a surface belong to a part that the rules name.

use std::collections::{BTreeMap, HashSet};

use meshdesk_core::session::{Region, Session};
use meshdesk_core::shared::shared;
use meshdesk_core::vec3::*;
use serde_json::Value;

use crate::NAME;
use crate::follow::Opening;
use crate::marked::Marked;
use crate::net::{Net, span};
use crate::rules::Whole;

/// Units: how deep behind an opening what is in it goes along, and how much further than its edge.
pub const INSIDE: (f64, f64) = (0.56, 0.025);
/// Units: how far around and how deep behind a part, seen from the front, hidden things belong to it, and how far they
/// lie behind what hides them at least.
const HIDDEN: (f64, f64, f64) = (0.4, 0.95, 0.04);

/// Seen from the front of an opening: whether a place is on its inside, with the edge as much larger or wider.
pub struct Seen<'a> {
    opening: &'a Opening,
    edge: Vec<[f64; 2]>,
    level: f64,
}

impl Seen<'_> {
    pub fn new(opening: &Opening) -> Seen<'_> {
        let ring = &opening.ring;
        let flat = |p: &V3| ring.across.map(|way| dot(way, sub(*p, opening.center)));
        let level = median(&ring.points.iter().map(|&p| dot(p, ring.seen)).collect::<Vec<_>>());
        Seen { opening, edge: ring.points.iter().map(flat).collect(), level }
    }

    pub fn flat(&self, p: V3) -> [f64; 2] {
        self.opening.ring.across.map(|way| dot(way, sub(p, self.opening.center)))
    }

    /// How deep behind the edge.
    pub fn deep(&self, p: V3) -> f64 {
        self.level - dot(p, self.opening.ring.seen)
    }

    pub fn inside(&self, p: V3, larger: f64, wider: f64) -> bool {
        let [x, y] = self.flat(p);
        let edge = |k: usize| {
            let [a, b] = self.edge[k % self.edge.len()];
            let by = larger + wider / a.hypot(b).max(1e-12);
            [a * by, b * by]
        };
        let crossed = (0..self.edge.len()).filter(|&k| {
            let ([ax, ay], [bx, by]) = (edge(k), edge(k + 1));
            (ay > y) != (by > y) && x < ax + (bx - ax) * (y - ay) / (by - ay)
        });
        crossed.count() % 2 == 1
    }

    pub fn wide(&self) -> f64 {
        let of = |k: usize| self.edge.iter().map(|p| p[k].abs()).fold(0.0, f64::max);
        of(0).max(of(1))
    }
}

/// What is kept about a selection that was made here from the rules, and not by the user.
pub const FOUND: &str = "found by the rules";

/// The selection of that name that the user made. It takes the place of what the rules find.
pub fn chosen(session: &Session, name: &str) -> Option<Region> {
    session.region(name).ok().filter(|_| session.setting(NAME, name, FOUND) != &Value::Bool(true))
}

/// The points of such a selection, each place once.
pub fn selected(session: &Session, net: &Net, name: &str) -> Option<Vec<usize>> {
    let region = chosen(session, name)?;
    let covered = region.covers(&session.mesh);
    let mut these: Vec<usize> = (0..covered.len()).filter(|&v| covered[v]).map(|v| net.first[v]).collect();
    these.sort_unstable();
    these.dedup();
    Some(these)
}

/// What is in an opening: the surface inside of its edge, and loose pieces that lie in it.
pub fn within(
    co: &[V3],
    view: &Seen,
    unit: f64,
    used: &[usize],
    loose: &BTreeMap<usize, Vec<usize>>,
    bent: &dyn Fn(usize) -> bool,
) -> Vec<usize> {
    let (deep, wider) = (INSIDE.0 * unit, INSIDE.1 * unit);
    let inside = |v: &usize| bent(*v) && view.deep(co[*v]) < deep && view.inside(co[*v], 1.0, wider);
    let mut out: Vec<usize> = used.iter().copied().filter(inside).collect();
    for piece in loose.values() {
        // What lies on the edge may have its middle a little outside.
        let flat = |k: usize| {
            let values = piece.iter().map(|&v| view.flat(co[v])[k]);
            values.fold((f64::MAX, f64::MIN), |(low, high), x| (low.min(x), high.max(x)))
        };
        let depth = piece.iter().map(|&v| view.deep(co[v]).abs()).fold(f64::MAX, f64::min);
        let ((left, right), (low, high)) = (flat(0), flat(1));
        let middle = {
            let ways = view.opening.ring.across;
            let at = add(scale(ways[0], (left + right) / 2.0), scale(ways[1], (low + high) / 2.0));
            add(view.opening.center, at)
        };
        if view.inside(middle, 1.4, 0.0) && (right - left).max(high - low) < 3.0 * view.wide() && depth < deep {
            out.extend(piece);
        }
    }
    out
}

/// The places that say where a part is, for each side on which there is one: what it goes with is there twice then.
pub fn spans(marked: &Marked, whole: &Whole) -> Vec<Vec<V3>> {
    let places = |name: &String| marked.finds.places(name, marked.form.co).unwrap_or_default();
    let sides = places(&whole.with).len().max(1);
    let own = |side: usize| {
        let of = |name: &String| {
            let places = places(name);
            if sides > 1 && places.len() > 1 { vec![places[side]] } else { places }
        };
        whole.span.iter().flat_map(of).collect()
    };
    (0..sides).map(own).collect()
}

/// A part between some places, seen from the front, with all that hides behind it and hangs on it.
pub fn behind(
    co: &[V3],
    marked: &Marked,
    net: &Net,
    corners: &[V3],
    used: &[usize],
    loose: &BTreeMap<usize, Vec<usize>>,
    bent: &dyn Fn(usize) -> bool,
) -> Vec<usize> {
    let frame = &marked.form.frame;
    let unit = frame.unit;
    let flat = |p: V3| [dot(p, frame.out), dot(p, frame.up), dot(p, frame.front)];
    let (low, high) = span(corners.iter().map(|&p| flat(p)));
    let off = |p: V3| {
        let p = flat(p);
        let out = |k: usize| (low[k] - p[k]).max(p[k] - high[k]);
        (out(0).max(out(1)) / unit, (low[2] - p[2]) / unit)
    };
    let (around, deep, back) = HIDDEN;
    let near = |v: usize| {
        let (off, behind) = off(co[v]);
        off < around && behind < deep
    };
    let shown = |v: usize| off(co[v]).0 < 0.006;
    let candidates: Vec<usize> = used.iter().copied().filter(|&v| near(v)).collect();
    let belongs = shared(&candidates, 256, |&v, out| {
        let before = marked.form.surface.seen(add(co[v], scale(frame.front, 1e3 * unit)), scale(frame.front, -1.0));
        let hidden = before.is_some_and(|hit| dot(sub(hit.place, co[v]), frame.front) > back * unit);
        if shown(v) || hidden {
            out.push(v);
        }
    });
    let own: Vec<usize> = belongs.iter().copied().filter(|&v| bent(v)).collect();
    // What hides but does not hang on it, such as the other side of the model, stays out.
    let groups = net.groups(&own).into_iter().filter(|group| group.iter().any(|&v| shown(v)));
    let mut out: Vec<usize> = groups.flatten().collect();
    let all: HashSet<usize> = belongs.into_iter().collect();
    for piece in loose.values().filter(|piece| piece.iter().all(|v| all.contains(v))) {
        out.extend(piece);
    }
    out
}
