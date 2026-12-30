//! The way of points to where they shall be, within limits that keep faces open and the parts of the mesh apart.
//!
//! What they shall come to is one system (`Aim`). The limits turn with the faces, so it is solved turn by turn until
//! nothing is gained any more (`Within::reach`). Where the way to the next places would still break something, the
//! points there go only a part of it while all others go on.
//!
//! What comes first where not all can be had: that nothing runs through anything or turns over, then the lines that
//! points slide along, then that no corner is pressed flat and no quad folded, then the rest.

use std::collections::{BTreeMap, BTreeSet};

use crate::balance::{Bound, balanced};
use crate::factor::{Factor, Order};
use crate::limits::{GAP, LESS, Limit, NEAR, Name, PUSH, corners, folds, gaps, met, tangles, turns};
use crate::system::System;
use meshdesk_core::faces::{Among, OVER, Parts, Through};
use meshdesk_core::matrix::{M3, part, scaled, times};
use meshdesk_core::mesh::{Edge, steps};
use meshdesk_core::session::Session;
use meshdesk_core::vec3::*;

/// For a row that cannot go anywhere.
pub const STAY: M3 = [ZERO; 3];

/// How often the limits are looked at anew at most until all is as near as it gets.
pub const TURNS: usize = 60;
/// Cells: a turn that moves no point further than this is the last.
const STILL: f64 = 1e-2;
/// The part of all that was gained so far that a turn has to gain for another one to follow.
const GAIN: f64 = 3e-4;
/// How many turns pulling out may go on without less running through each other. Where it helps, it takes few.
const WAIT: usize = 8;
/// One in how many a turn of pulling out has to take apart. A mesh that is too crumpled for that stays so.
const APART: usize = 50;
/// How often parts that would meet join the limits in one turn, and faces that would turn over are held firmer.
const JOINS: usize = 5;
/// Degrees: how much further than allowed a face may turn, for what the numbers are off by.
const SLACK: f64 = 1e-6;
/// How often the way of points that would break something is halved before they stay where they are.
const PARTS: usize = 3;
/// How often the way to an aim is halved where all of it would make something worse.
const HALVES: i32 = 10;

/// The place on a line nearest to a point, and the way the line goes there.
fn on_line(line: &[V3], closed: bool, point: V3) -> (V3, V3) {
    let pieces = steps(line, closed).into_iter().map(|(a, b)| {
        let way = sub(b, a);
        (add(a, scale(way, share_to(point, a, b))), unit(way))
    });
    pieces.min_by(|a, b| distance(a.0, point).total_cmp(&distance(b.0, point))).unwrap_or((point, ZERO))
}

/// A line that points slide along.
pub struct Rail {
    pub line: Vec<V3>,
    pub closed: bool,
}

/// For the row of each point that slides along a line: which line, and how much it is held there.
pub type OnRails = Vec<Option<(usize, f64)>>;

/// What the points shall come to: all that stays the same from turn to turn.
pub struct Aim {
    /// How much a cell off its place counts for a point, against which limits push.
    hold: f64,
    system: System,
    order: Order,
    rails: Vec<Rail>,
    on: OnRails,
}

impl Aim {
    pub fn new(system: System, hold: f64, rails: Vec<Rail>, on: OnRails) -> Aim {
        let order = system.order();
        Aim { hold, system, order, rails, on }
    }

    /// How far the places are from what they shall be and from the limits that may give way, together; less is better.
    fn cost(&self, x: &[V3], co: &[V3], limits: &[Limit]) -> f64 {
        let off_rail = |i: usize| {
            let (way, _, weight) = self.to_rail(i, x[i])?;
            Some(0.5 * weight * dot(way, way))
        };
        let off_rails: f64 = (0..x.len()).filter_map(off_rail).sum();
        self.system.cost(x) + off_rails + self.missed(co, limits)
    }

    /// What it costs that the limits which may give way are not kept.
    fn missed(&self, co: &[V3], limits: &[Limit]) -> f64 {
        let force = |limit: &Limit| limit.most.map_or(0.0, |cells| cells * self.hold / limit.cell);
        limits.iter().map(|limit| limit.short(co) * force(limit)).sum()
    }

    /// The way from a row's point to its line, the way the line goes there, and how much the point is held on it.
    fn to_rail(&self, i: usize, x: V3) -> Option<(V3, V3, f64)> {
        let (rail, weight) = self.on[i]?;
        let at = add(self.system.from[self.system.points[i]], x);
        let (place, along) = on_line(&self.rails[rail].line, self.rails[rail].closed, at);
        Some((sub(place, at), along, weight))
    }

    /// The system as it is seen from the ways `now`, with the rows that `stay` left there.
    fn turn(&self, now: &[V3], stay: &[bool]) -> Result<Turn<'_>, String> {
        let system = &self.system;
        let open: Vec<M3> = system.open.iter().zip(stay).map(|(&open, &stay)| if stay { STAY } else { open }).collect();
        let left = system.right.iter().zip(system.apply(now));
        let mut right: Vec<V3> = left.map(|(&all, done)| sub(all, done)).collect();
        let mut more = vec![[ZERO; 3]; now.len()];
        for i in 0..now.len() {
            if let Some((way, along, weight)) = self.to_rail(i, now[i]) {
                more[i] = scaled(&part(along, true), weight);
                right[i] = add(right[i], times(&more[i], way));
            }
            right[i] = times(&open[i], right[i]);
        }
        let factor = system.factored(&more, &open, &self.order)?;
        Ok(Turn { aim: self, now: now.to_vec(), on: factor.solve(&right), open, factor })
    }

    /// A limit over how the rows go on from `now` instead of the points; none for one that is the mirror image of
    /// another.
    fn bound(&self, limit: &Limit, now: &[V3]) -> Option<Bound> {
        let system = &self.system;
        let (mut least, mut here, mut across) = (limit.least, false, false);
        let rows = limit.points.iter().map(|&(v, way)| {
            least -= dot(system.from[v], way);
            let Some(seat) = system.seat[v] else { return (0, ZERO) };
            across |= seat.image;
            here |= !seat.image && system.paired[seat.row];
            let way = [0, 1, 2].map(|k| seat.turn[k] * way[k]);
            least -= dot(now[seat.row], way);
            (seat.row, way)
        });
        let rows = rows.collect();
        if across && !here {
            return None;
        }
        // One on this half alone stands for its image too.
        let both = if here && !across { 2.0 } else { 1.0 };
        // What is not kept where the way begins may not be to be had at all, so it does not push for all it is worth.
        let most = limit.most.or((least > 1e-9 * limit.cell).then_some(PUSH));
        let most = most.map_or(f64::MAX, |cells| both * cells * self.hold / limit.cell);
        Some(Bound { name: limit.name, rows, least, most, cell: limit.cell })
    }
}

/// One step from the ways `now`, to be solved within limits.
struct Turn<'a> {
    aim: &'a Aim,
    now: Vec<V3>,
    /// How each row would go on without limits, and the directions in which it can.
    on: Vec<V3>,
    open: Vec<M3>,
    factor: Factor<'a>,
}

impl Turn<'_> {
    /// Where the rows go within the limits. `forces` is what each limit pushed with last time, and is what it pushes
    /// with afterwards.
    fn within(&self, limits: &[Limit], forces: &mut BTreeMap<Name, f64>) -> Result<Vec<V3>, String> {
        let bounds: Vec<Bound> = limits.iter().filter_map(|limit| self.aim.bound(limit, &self.now)).collect();
        let on = balanced(self.on.clone(), &self.factor, &self.open, self.aim.hold, &bounds, forces)?;
        Ok(self.now.iter().zip(on).map(|(&now, on)| add(now, on)).collect())
    }
}

/// How far a mesh is on its way.
struct State {
    /// The ways of the rows, and the places of all points that come of them.
    x: Vec<V3>,
    co: Vec<V3>,
    through: Through,
    /// The limits that may give way: corners, folds and what is pulled out.
    soft: Vec<Limit>,
    cost: f64,
}

impl State {
    /// Whether this is nearer to the aim than another: with less that runs through each other, whatever that costs
    /// the rest, or for less.
    fn better(&self, than: &State) -> bool {
        self.through.len() < than.through.len() || self.cost < than.cost
    }
}

/// Where the points came to.
pub struct Reached {
    pub co: Vec<V3>,
    /// The points that would have broken something had they gone on with the others.
    pub stuck: Vec<usize>,
    /// Whether it ended early, as another turn would have taken too much memory.
    pub short: bool,
}

/// What the points are kept within on their way.
pub struct Within<'a> {
    pub session: &'a Session,
    pub size: &'a [f64],
    /// The points whose faces are looked at.
    pub moving: &'a [bool],
    /// How the mesh was before: nothing has to be further from breaking than it was there.
    pub opened: &'a [V3],
    /// Whether what was wrong before is put right on the way: corners pressed flat and folded quads open, and what runs
    /// through each other is pulled out.
    pub shapes: bool,
    /// How often the limits are looked at anew at most.
    pub turns: usize,
}

impl Within<'_> {
    /// Where the points come to from where the aim starts.
    ///
    /// They go turn by turn, and never into places where parts of the mesh run through each other, or faces turned
    /// over, that did not before.
    pub fn reach(&self, to: &Aim) -> Result<Reached, String> {
        let Within { session, size, moving, opened, .. } = *self;
        let mesh = &session.mesh;
        let parts = Parts::new(mesh, moving);
        let among = Among::all(mesh, moving);
        let most: Vec<f64> = among.iter().map(|among| among.away(mesh, opened).max(OVER)).collect();
        // The faces turned further than they may be, and by how much.
        let over = |co: &[V3]| -> Vec<(usize, f64)> {
            let further = among.iter().zip(&most).map(|(among, most)| among.away(mesh, co) - most).enumerate();
            further.filter(|&(_, further)| further > SLACK).collect()
        };
        // The images of points are held apart where the points themselves are.
        let image = |v: usize| to.system.seat[v].is_some_and(|seat| seat.image);
        let ours: Vec<bool> = (0..mesh.count).map(|v| moving[v] && !image(v)).collect();
        let half = Parts::new(mesh, &ours);

        let through = parts.through(opened)?;
        let tangled = parts.around(&through);
        let state = |x: Vec<V3>, co: Vec<V3>, through: Through, pull: bool| {
            let mut soft = Vec::new();
            if self.shapes {
                soft.extend(corners(mesh, &co, opened, size, moving));
                soft.extend(folds(mesh, &co, opened, size, moving, &tangled));
            }
            if pull {
                soft.extend(tangles(mesh, &co, size, moving, &through));
            }
            let cost = to.cost(&x, &co, &soft);
            State { x, co, through, soft, cost }
        };
        let places = |x: &[V3]| session.mirrored(to.system.places(x));
        let x = vec![ZERO; to.system.points.len()];
        let co = to.system.places(&x);
        let mut now = state(x, co, through, false);
        // Where the least runs through each other: how much, and the places.
        let mut best = (now.through.len(), now.co.clone());
        let mut forces = BTreeMap::new();
        // How often the way of each row was halved in a turn.
        let mut halved = vec![0; now.x.len()];
        // One turn. None where it leads nowhere, and an error where it takes too much memory.
        let mut go_on = |now: &mut State, near: f64, pull: bool| -> Result<Option<State>, String> {
            // A tangle may shift while it comes apart, but not grow or spread. On its way out a part may run through
            // more of what is there.
            let tangle = parts.around(&now.through);
            let within =
                |&((a, b), f): &(Edge, usize)| mesh.faces[f].iter().chain([&a, &b]).all(|&v| tangle[v]);
            let fine = |through: &Through| (pull || through.len() <= now.through.len()) && through.iter().all(within);
            let mut limits = std::mem::take(&mut now.soft);
            gaps(&mut limits, &half, &now.co, opened, size, &tangle, near)?;
            // How far each face may turn in this turn.
            let allowed = |(among, most): (&Among, &f64)| (most - LESS).max(among.away(mesh, &now.co));
            let mut allowed: Vec<f64> = among.iter().zip(&most).map(allowed).collect();
            let first_turn = limits.len();
            limits.extend(turns(mesh, &among, &allowed, &now.co, size));
            halved.fill(0);
            let mut turn = to.turn(&now.x, &vec![false; halved.len()])?;
            let mut aim = turn.within(&limits, &mut forces)?;
            // What would still meet on the way there joins the limits, and faces that would turn over are held firmer.
            // Where that is not enough, the points there go only a part of their way.
            let mut seen = now.through.clone();
            let mut joins = 0;
            loop {
                let co = places(&aim);
                let (ahead, over) = (parts.through(&co)?, over(&co));
                if fine(&ahead) && over.is_empty() {
                    break;
                }
                let fresh: Vec<(Edge, usize)> = ahead.difference(&seen).copied().collect();
                if joins < JOINS && !(fresh.is_empty() && over.is_empty()) {
                    joins += 1;
                    met(&mut limits, mesh, &now.co, opened, size, &fresh)?;
                    seen.extend(fresh);
                    over.iter().for_each(|&(k, further)| allowed[k] -= further + LESS);
                    let firmer = turns(mesh, &among, &allowed, &now.co, size);
                    firmer.into_iter().enumerate().for_each(|(k, limit)| limits[first_turn + k] = limit);
                } else {
                    let row = |&v: &usize| to.system.seat[v].map(|seat| seat.row);
                    let going = |f: usize| mesh.faces[f].iter().filter_map(row).any(|row| halved[row] < PARTS);
                    let mut wrong = Vec::new();
                    for among in over.iter().map(|&(k, _)| &among[k]) {
                        // Those around it only where the face itself stays where it is already.
                        let faces = if going(among.face) { &[among.face] } else { among.beside.as_slice() };
                        wrong.extend(faces.iter().flat_map(|&f| &mesh.faces[f]));
                    }
                    for ((a, b), f) in ahead.difference(&now.through) {
                        wrong.extend(mesh.faces[*f].iter().chain([a, b]));
                    }
                    let rows = wrong.into_iter().filter_map(row).filter(|&row| halved[row] < PARTS);
                    let rows: BTreeSet<usize> = rows.collect();
                    if rows.is_empty() {
                        break;
                    }
                    let mut from = now.x.clone();
                    for i in 0..from.len() {
                        if rows.contains(&i) {
                            halved[i] += 1;
                        }
                        let share = match halved[i] {
                            0 | PARTS => 0.0,
                            _ if rows.contains(&i) => 0.5,
                            _ => 1.0,
                        };
                        from[i] = add(from[i], scale(sub(aim[i], from[i]), share));
                    }
                    turn = to.turn(&from, &halved.iter().map(|&halved| halved > 0).collect::<Vec<_>>())?;
                }
                aim = turn.within(&limits, &mut forces)?;
            }

            // As far towards the aim as nothing gets worse.
            let step = |halved: i32| -> Result<Option<State>, String> {
                let share = 0.5f64.powi(halved);
                let x: Vec<V3> = now.x.iter().zip(&aim).map(|(&a, &b)| add(a, scale(sub(b, a), share))).collect();
                let co = places(&x);
                let through = parts.through(&co)?;
                if !fine(&through) || !over(&co).is_empty() {
                    return Ok(None);
                }
                Ok(Some(state(x, co, through, pull)).filter(|next| next.better(now)))
            };
            (0..HALVES).map(step).find_map(Result::transpose).transpose()
        };
        let (mut turned, mut short) = (false, false);
        // Most of what runs through each other comes apart on the way to a smoother place, and to the right side. Only
        // what is left then is pulled out, the shortest way.
        for pull in [false, true] {
            if pull {
                if !self.shapes || short || now.through.is_empty() {
                    break;
                }
                now = state(now.x, now.co, now.through, pull);
            }
            let start = now.cost;
            let mut near = NEAR;
            let mut waited = 0;
            for _ in 0..self.turns {
                let missed = to.missed(&now.co, &now.soft);
                let next = match go_on(&mut now, near, pull) {
                    // What it came to so far is worth more than nothing.
                    Err(_) if turned => {
                        short = true;
                        break;
                    }
                    next => next?,
                };
                let Some(next) = next else {
                    break;
                };
                waited = if next.through.len() < best.0 { 0 } else { waited + 1 };
                if next.through.len() <= best.0 {
                    best = (next.through.len(), next.co.clone());
                }
                let (before, after) = (now.through.len(), next.through.len());
                let crumpled = pull && before.saturating_sub(after) < before / APART;
                let cells = |i: usize| distance(next.x[i], now.x[i]) / size[to.system.points[i]];
                let moved = (0..now.x.len()).map(cells).fold(0.0, f64::max);
                // What came apart is worth another turn, whatever it cost.
                let gained = if after < before { f64::MAX } else { now.cost - next.cost };
                // Where it went past limits, as they turn on the way, the next one makes that good.
                let past = to.missed(&next.co, &next.soft) > missed;
                now = next;
                turned = true;
                // The next turn will hardly go further than this one did; what it meets beyond that still joins.
                near = (2.0 * moved + 4.0 * GAP).min(NEAR);
                if moved < STILL || !past && gained < GAIN * (start - now.cost) || pull && waited == WAIT || crumpled {
                    break;
                }
            }
        }
        let stuck = |&v: &usize| to.system.seat[v].is_some_and(|seat| halved[seat.row] == PARTS);
        Ok(Reached { stuck: (0..mesh.count).filter(stuck).collect(), co: best.1, short })
    }
}
