//! The forces with which limits push a system off its solution, just as hard as it takes to keep them.

use std::collections::BTreeMap;
use std::sync::atomic::{AtomicUsize, Ordering::Relaxed};

use crate::factor::{Factor, Half};
use meshdesk_core::matrix::{M3, times};
use meshdesk_core::shared::shared;
use meshdesk_core::vec3::*;

use crate::limits::Name;

/// How often limits that are missed join those that push, and the forces are balanced anew, at most. While others still
/// join, a balance need not be exact, so each round only goes on from the last one. Where this is not enough, the next
/// turn goes on from the same forces.
const ROUNDS: usize = 10;
/// How often a round goes through the forces one by one at most before it changes them all together.
const SWEEPS: usize = 3;
/// How many steps they take together.
const STEPS: usize = 20;
/// The part of a force that still counts.
const TELLS: f64 = 1e-6;
/// Of what the forces were off before they are changed together, what may stay.
const ENOUGH: f64 = 1e-6;
/// Cells: how exactly the limits are kept.
const EXACT: f64 = 1e-4;
/// What a force does to another limit counts from this part of what it does to its own.
const FAINT: f64 = 1e-9;
/// Bytes: how much may be kept about how the limits that push move each other: 1 GB.
const MOST: usize = 1 << 30;

/// A limit over the rows of a system: the sum of the rows, each along its direction, must be at least `least`.
pub struct Bound {
    pub name: Name,
    pub rows: Vec<(usize, V3)>,
    pub least: f64,
    /// The most force it may use.
    pub most: f64,
    pub cell: f64,
}

impl Bound {
    fn along(&self, x: &[V3]) -> f64 {
        self.rows.iter().map(|&(row, way)| dot(x[row], way)).sum()
    }

    fn short(&self, x: &[V3]) -> f64 {
        self.least - self.along(x)
    }

    fn missed(&self, x: &[V3]) -> bool {
        self.short(x) > EXACT * self.cell
    }
}

/// Another limit that pushes, by its number, and how far a force moves it.
type Other = (u32, f32);

/// A limit that pushes.
struct Push<'a> {
    /// Its number among all limits.
    at: usize,
    bound: &'a Bound,
    /// Its force of one unit, for how far that moves the others.
    half: Half,
    /// How far one unit of its force moves the limit itself; 0 for one that cannot be moved.
    gives: f64,
    /// What it does to all that push, itself too, which is the same the other way round. Not kept where many push.
    others: Vec<Other>,
    force: f64,
}

impl Push<'_> {
    /// Bytes: what is kept about how it moves others.
    fn room(&self) -> usize {
        self.half.room() + self.others.len() * size_of::<Other>()
    }
}

/// Where forces on limits move the rows.
fn moved<'a>(factor: &Factor, open: &[M3], forces: impl Iterator<Item = (&'a Bound, f64)>) -> Vec<V3> {
    let mut right = vec![ZERO; open.len()];
    for (bound, force) in forces {
        bound.rows.iter().for_each(|&(row, way)| right[row] = add(right[row], scale(times(&open[row], way), force)));
    }
    factor.solve(&right)
}

fn go(x: &mut [V3], by: Vec<V3>) {
    x.iter_mut().zip(by).for_each(|(x, by)| *x = add(*x, by));
}

/// The solution x of a system, moved until it keeps the limits. A row can only go in its `open` directions, and
/// `hold` is how firmly the system holds a point one cell off. `forces` is what each limit pushed with last time, and
/// is what it pushes with afterwards.
pub fn balanced(
    mut x: Vec<V3>,
    factor: &Factor,
    open: &[M3],
    hold: f64,
    bounds: &[Bound],
    forces: &mut BTreeMap<Name, f64>,
) -> Result<Vec<V3>, String> {
    // The limits that push are few. Those that pushed last time come first; then whichever is missed joins them,
    // until none is.
    let mut pushing: Vec<Push> = Vec::new();
    let mut joined = vec![false; bounds.len()];
    let mut joining: Vec<usize> = (0..bounds.len()).filter(|&i| forces.contains_key(&bounds[i].name)).collect();
    let kept = AtomicUsize::new(0);
    // Whether more push than the rows have ways to go. What each does to every other then says less than where it moves
    // the rows, and takes more room and time.
    let mut many = false;
    let mut settled = true;
    for _ in 0..ROUNDS {
        if joining.is_empty() {
            joining = (0..bounds.len()).filter(|&i| !joined[i] && bounds[i].missed(&x)).collect();
        }
        if joining.is_empty() && settled {
            break;
        }
        let first = pushing.len();
        let count = pushing.len() + joining.len();
        let full = || match kept.load(Relaxed) > MOST {
            true => Err(format!(
                "{count} corners and near parts are in each other's way here; to solve that takes more than {} GB",
                MOST >> 30
            )),
            false => Ok(()),
        };
        let halves = shared(&joining, 8, |&i, out| {
            if full().is_err() {
                return;
            }
            let push = bounds[i].rows.iter().map(|&(row, way)| (row, times(&open[row], way)));
            let half = factor.half(push);
            kept.fetch_add(half.room(), Relaxed);
            out.push(half);
        });
        full()?;
        for (i, half) in joining.drain(..).zip(halves) {
            joined[i] = true;
            pushing.push(Push { at: i, bound: &bounds[i], half, gives: 0.0, others: Vec::new(), force: 0.0 });
        }
        if !many && count > 3 * open.len() {
            many = true;
            pushing.iter_mut().for_each(|push| push.others = Vec::new());
        }
        // What a force does fades with the distance, so each limit has to do only with those around it.
        let fresh: Vec<usize> = (first..pushing.len()).collect();
        let met = shared(&fresh, 8, |&i, out| {
            let Push { bound, half, .. } = &pushing[i];
            if full().is_err() {
                return;
            }
            let own = half.spread(open.len());
            let gives = half.product(&own);
            if gives <= 1e-12 * bound.cell.powi(2) / hold {
                return out.push((0.0, Vec::new()));
            }
            if many {
                return out.push((gives, Vec::new()));
            }
            let others = pushing[..=i].iter().enumerate().filter_map(|(k, other)| {
                let far = other.half.product(&own);
                (far.abs() > FAINT * gives).then_some((k as u32, far as f32))
            });
            let others: Vec<Other> = others.collect();
            kept.fetch_add(2 * others.len() * size_of::<Other>(), Relaxed);
            out.push((gives, others));
        });
        full()?;
        for (i, (gives, others)) in fresh.into_iter().zip(met) {
            for &(other, far) in others.iter().filter(|other| other.0 as usize != i) {
                pushing[other as usize].others.push((i as u32, far));
            }
            let push = &mut pushing[i];
            push.gives = gives;
            push.others.splice(0..0, others);
            if gives > 0.0 {
                push.force = forces.get(&push.bound.name).copied().unwrap_or(0.0).min(push.bound.most);
            }
        }
        go(&mut x, moved(factor, open, pushing[first..].iter().map(|push| (push.bound, push.force))));
        let before: Vec<f64> = pushing.iter().map(|push| push.force).collect();
        settled = settle(&mut pushing, &x, factor, open, many);
        let changes = pushing.iter().zip(before).map(|(push, before)| (push.bound, push.force - before));
        go(&mut x, moved(factor, open, changes));
        rest(&mut pushing, &mut joined);
        kept.store(pushing.iter().map(Push::room).sum(), Relaxed);
    }
    let pushes = pushing.iter().filter(|push| push.force > 0.0);
    *forces = pushes.map(|push| (push.bound.name, push.force)).collect();
    Ok(x)
}

/// Lets go of the limits that do not have to push now; one that is missed later joins again.
fn rest(pushing: &mut Vec<Push>, joined: &mut [bool]) {
    let mut kept = 0;
    let number = |push: &Push| {
        let stays = push.force > 0.0 || push.gives == 0.0;
        joined[push.at] = stays;
        kept += stays as u32;
        stays.then(|| kept - 1)
    };
    let numbers: Vec<Option<u32>> = pushing.iter().map(number).collect();
    pushing.retain(|push| joined[push.at]);
    for push in pushing {
        push.others.retain_mut(|other| numbers[other.0 as usize].map(|now| other.0 = now).is_some());
    }
}

/// Balances the forces, so that each limit gets what it needs and none more than that. Whether they are balanced; if
/// not, they are nearer to it than before.
fn settle(pushing: &mut [Push], x: &[V3], factor: &Factor, open: &[M3], many: bool) -> bool {
    let mut short: Vec<f64> = pushing.iter().map(|push| push.bound.short(x)).collect();
    // What forces do to all that push comes from what each does to the others, or by solving anew for all of them at
    // once, which is less where many limits have to do with few points.
    let met: usize = pushing.iter().map(|push| push.others.len()).sum();
    let anew = many || factor.steps() < met;
    let does = |pushing: &[Push], forces: &[f64]| -> Vec<f64> {
        let forces = pushing.iter().zip(forces).filter(|(_, force)| **force != 0.0);
        if anew {
            let x = moved(factor, open, forces.map(|(push, &force)| (push.bound, force)));
            return pushing.iter().map(|push| push.bound.along(&x)).collect();
        }
        let mut done = vec![0.0; pushing.len()];
        for (push, force) in forces {
            push.others.iter().for_each(|&(other, far)| done[other as usize] += far as f64 * force);
        }
        done
    };
    let settled = (0..SWEEPS).any(|_| sweep(pushing, &mut short, many.then_some(open.len())) < 0.1);
    if !settled {
        together(pushing, &mut short, does);
    }
    settled
}

/// Goes through the forces, giving each what its limit still needs or can spare. How far that moved a limit at most,
/// as a part of how exactly they are kept. Where many push, `rows` is how many rows there are, and what the forces
/// have done so far is told by those.
fn sweep(pushing: &mut [Push], short: &mut [f64], rows: Option<usize>) -> f64 {
    let mut off = 0.0f64;
    let mut done = rows.map(|rows| vec![ZERO; rows]);
    for (i, push) in pushing.iter_mut().enumerate().filter(|(_, push)| push.gives > 0.0) {
        let short_now = short[i] - done.as_ref().map_or(0.0, |done| push.half.product(done));
        let next = (push.force + short_now / push.gives).clamp(0.0, push.bound.most);
        let by = next - push.force;
        if by != 0.0 {
            push.force = next;
            // A large force cannot be told more exactly than the numbers hold.
            let least = (EXACT * push.bound.cell / push.gives).max(TELLS * push.force);
            off = off.max(by.abs() / least);
            match &mut done {
                Some(done) => push.half.add_to(done, by),
                None => push.others.iter().for_each(|&(other, far)| short[other as usize] -= far as f64 * by),
            }
        }
    }
    if let Some(done) = done {
        pushing.iter().zip(short).for_each(|(push, short)| *short -= push.half.product(&done));
    }
    off
}

/// Changes all forces that are between nothing and their most at once, towards where their limits are just kept
/// (conjugate gradients). One that comes to nothing or to its most on the way stays there, and the others go on. One
/// by one they get there slowly where many limits have to do with the same points. `does` tells how far forces move
/// each limit.
fn together(pushing: &mut [Push], short: &mut [f64], does: impl Fn(&[Push], &[f64]) -> Vec<f64>) {
    let dot = |a: &[f64], b: &[f64]| a.iter().zip(b).map(|(a, b)| a * b).sum::<f64>();
    let mut free: Vec<bool> =
        pushing.iter().map(|push| push.gives > 0.0 && push.force > 0.0 && push.force < push.bound.most).collect();
    let eased = |pushing: &[Push], short: &[f64], free: &[bool]| -> Vec<f64> {
        let each = pushing.iter().zip(short).zip(free);
        each.map(|((push, short), free)| if *free { short / push.gives } else { 0.0 }).collect()
    };
    let mut way = eased(pushing, short, &free);
    let mut size = dot(short, &way);
    let enough = size * ENOUGH;
    for _ in 0..STEPS {
        let moved = does(pushing, &way);
        let bends = dot(&way, &moved);
        if size <= enough || bends <= 0.0 {
            break;
        }
        let room = |(push, &way): (&Push, &f64)| match way {
            way if way < 0.0 => push.force / -way,
            way if way > 0.0 => (push.bound.most - push.force) / way,
            _ => f64::MAX,
        };
        let first = pushing.iter().zip(&way).map(room).fold(f64::MAX, f64::min);
        let far = (size / bends).min(first);
        for (i, push) in pushing.iter_mut().enumerate().filter(|(i, _)| way[*i] != 0.0) {
            push.force = (push.force + far * way[i]).clamp(0.0, push.bound.most);
        }
        short.iter_mut().zip(&moved).for_each(|(short, moved)| *short -= far * moved);
        let stopped = far == first;
        if stopped {
            for ((push, free), way) in pushing.iter_mut().zip(&mut free).zip(&way).filter(|((_, free), _)| **free) {
                // The numbers may leave a trace between a force and where it came to.
                if push.force <= -1e-12 * far * way {
                    push.force = 0.0;
                } else if push.force >= (1.0 - 1e-12) * push.bound.most {
                    push.force = push.bound.most;
                }
                *free = push.force > 0.0 && push.force < push.bound.most;
            }
        }
        let next = eased(pushing, short, &free);
        let before = std::mem::replace(&mut size, dot(short, &next));
        let on = if stopped { 0.0 } else { size / before };
        way.iter_mut().zip(next).for_each(|(way, next)| *way = next + on * *way);
    }
}
