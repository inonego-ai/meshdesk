//! Least squares over the ways of points: sums of points that shall come to something, set up and solved.

use crate::factor::{Factor, Order};
use crate::session::Session;
use crate::vec3::*;

/// A matrix, row by row.
pub type M3 = [V3; 3];

pub const ALL: M3 = [[1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]];

pub fn times(m: &M3, v: V3) -> V3 {
    m.map(|row| dot(row, v))
}

pub fn scaled(m: &M3, by: f64) -> M3 {
    m.map(|row| scale(row, by))
}

fn plus(a: &M3, b: &M3) -> M3 {
    [0, 1, 2].map(|k| add(a[k], b[k]))
}

pub fn matmul(a: &M3, b: &M3) -> M3 {
    a.map(|row| [0, 1, 2].map(|k| (0..3).map(|l| row[l] * b[l][k]).sum()))
}

pub fn transposed(m: &M3) -> M3 {
    [0, 1, 2].map(|k| m.map(|row| row[k]))
}

/// The matrix that leaves of a vector its part along the unit vector n, or with `across` the part across it.
pub fn part(n: V3, across: bool) -> M3 {
    let along = n.map(|x| scale(n, x));
    if across { [0, 1, 2].map(|k| sub(ALL[k], along[k])) } else { along }
}

/// How the place of a point follows from an unknown way.
#[derive(Clone, Copy)]
pub struct Seat {
    pub row: usize,
    /// Which way it goes with x, y and z: the other way for the mirror image of a point.
    pub turn: V3,
    /// Whether the way is that of another point, whose mirror image this one is.
    pub image: bool,
}

/// The unknowns are the ways of the free points from where they are, one row each. A point and its mirror image share
/// a row, so both halves come out alike.
pub struct System {
    /// Where each point starts from.
    pub from: Vec<V3>,
    /// For the points that move.
    pub seat: Vec<Option<Seat>>,
    /// The point each row belongs to.
    pub points: Vec<usize>,
    /// Whether another point is the mirror image of this one.
    pub paired: Vec<bool>,
    /// The directions in which each row can go: all, or those in the mirror plane.
    pub open: Vec<M3>,
    /// For each row: (column, block).
    blocks: Vec<Vec<(usize, M3)>>,
    pub right: Vec<V3>,
    /// What it costs where all points stay.
    level: f64,
}

impl System {
    pub fn new(session: &Session, free: &[usize]) -> System {
        System::starting(session, &session.co, free)
    }

    /// The same with the points at other places.
    pub fn starting(session: &Session, co: &[V3], free: &[usize]) -> System {
        let mut from = co.to_vec();
        let mut seat = vec![None; from.len()];
        let mut is_free = vec![false; from.len()];
        free.iter().for_each(|&v| is_free[v] = true);
        let (mut points, mut paired, mut open) = (Vec::new(), Vec::new(), Vec::new());
        for &v in free {
            let row = points.len();
            let mut directions = ALL;
            let twin = session.mirror.as_ref().and_then(|mirror| Some((mirror, session.twins[v]?)));
            if let Some((mirror, w)) = twin.filter(|&(_, w)| is_free[w]) {
                let axis = mirror.axis;
                if w == v {
                    from[v][axis] = mirror.origin;
                    directions[axis] = ZERO;
                } else if seat[v].is_some() {
                    continue;
                } else {
                    from[v] = scale(add(from[v], mirror.flip(from[w])), 0.5);
                    from[w] = mirror.flip(from[v]);
                    let mut turn = [1.0; 3];
                    turn[axis] = -1.0;
                    seat[w] = Some(Seat { row, turn, image: true });
                }
            }
            seat[v] = Some(Seat { row, turn: [1.0; 3], image: false });
            points.push(v);
            paired.push(twin.is_some_and(|(_, w)| w != v && is_free[w]));
            open.push(directions);
        }
        let n = points.len();
        System { from, seat, points, paired, open, blocks: vec![Vec::new(); n], right: vec![ZERO; n], level: 0.0 }
    }

    /// What the sum of the points times their coefficients comes to when the free ones stay and each other one goes
    /// `by` its own way. Where all do that, nothing is bent.
    pub fn still(&self, by: &[V3], points: &[usize], coefficients: &[f64]) -> V3 {
        points.iter().zip(coefficients).fold(ZERO, |sum, (&v, &c)| {
            let moved = if self.seat[v].is_some() { ZERO } else { by[v] };
            add(sum, scale(sub(self.from[v], moved), c))
        })
    }

    /// The sum of the points times their coefficients shall be `rest`, as far as the matrix looks at it.
    pub fn relate(&mut self, points: &[usize], coefficients: &[f64], matrix: &M3, rest: V3) {
        let given = points.iter().zip(coefficients).fold(rest, |rest, (&v, &c)| sub(rest, scale(self.from[v], c)));
        let pulled = times(matrix, given);
        self.level += 0.5 * dot(given, pulled);
        let inside = points.iter().zip(coefficients).filter_map(|(&v, &c)| {
            let seat = self.seat[v]?;
            Some((seat.row, scale(seat.turn, c)))
        });
        let inside: Vec<(usize, V3)> = inside.collect();
        for &(i, a) in &inside {
            // Nothing pulls a row to where it cannot go.
            self.right[i] = add(self.right[i], times(&self.open[i], [0, 1, 2].map(|k| a[k] * pulled[k])));
            for &(j, b) in &inside {
                let block = [0, 1, 2].map(|k| [0, 1, 2].map(|l| a[k] * matrix[k][l] * b[l]));
                match self.blocks[i].iter_mut().find(|entry| entry.0 == j) {
                    Some(entry) => entry.1 = plus(&entry.1, &block),
                    None => self.blocks[i].push((j, block)),
                }
            }
        }
    }

    pub fn apply(&self, x: &[V3]) -> Vec<V3> {
        let row = |row: &Vec<(usize, M3)>| row.iter().fold(ZERO, |sum, (j, block)| add(sum, times(block, x[*j])));
        self.blocks.iter().map(row).collect()
    }

    /// How far the sums are from what they shall come to; less is better.
    pub fn cost(&self, x: &[V3]) -> f64 {
        let pushed = self.apply(x);
        let rows = (0..x.len()).map(|i| dot(x[i], sub(scale(pushed[i], 0.5), self.right[i])));
        self.level + rows.sum::<f64>()
    }

    /// Where the points are when the rows went the ways x.
    pub fn places(&self, x: &[V3]) -> Vec<V3> {
        let place = |(&from, seat): (&V3, &Option<Seat>)| match seat {
            Some(seat) => add(from, [0, 1, 2].map(|k| seat.turn[k] * x[seat.row][k])),
            None => from,
        };
        self.from.iter().zip(&self.seat).map(place).collect()
    }

    /// The order in which the rows are best taken out. It stays the same whatever is added to them.
    pub fn order(&self) -> Order {
        let near = |row: &Vec<(usize, M3)>| row.iter().map(|entry| entry.0).collect();
        Order::new(&self.blocks.iter().map(near).collect::<Vec<_>>())
    }

    /// The system with `more` added to each row's own block and rows that go only in their `open` directions, taken
    /// apart.
    pub fn factored<'a>(&self, more: &[M3], open: &[M3], order: &'a Order) -> Result<Factor<'a>, String> {
        let row = |(i, row): (usize, &Vec<(usize, M3)>)| {
            let block = |&(j, block): &(usize, M3)| {
                if i != j {
                    return (j, matmul(&matmul(&open[i], &block), &open[j]));
                }
                let own = matmul(&matmul(&open[i], &plus(&block, &more[i])), &open[i]);
                // A direction in which the row cannot go has nothing to do with the rest. What stands there is about as
                // large as that, so that neither gets lost beside the other.
                let size = (0..3).map(|k| own[k][k]).fold(0.0, f64::max);
                let size = if size > 0.0 { size } else { 1.0 };
                (j, [0, 1, 2].map(|k| add(own[k], scale(sub(ALL[k], open[i][k]), size))))
            };
            row.iter().map(block).collect()
        };
        Factor::new(order, &self.blocks.iter().enumerate().map(row).collect::<Vec<_>>())
    }
}
