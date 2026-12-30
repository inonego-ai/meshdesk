//! Matrices of three by three.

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

pub fn plus(a: &M3, b: &M3) -> M3 {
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
