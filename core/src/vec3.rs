//! Points and directions.

pub type V3 = [f64; 3];

pub const ZERO: V3 = [0.0; 3];

pub fn add(a: V3, b: V3) -> V3 {
    [a[0] + b[0], a[1] + b[1], a[2] + b[2]]
}

pub fn sub(a: V3, b: V3) -> V3 {
    [a[0] - b[0], a[1] - b[1], a[2] - b[2]]
}

pub fn scale(a: V3, by: f64) -> V3 {
    [a[0] * by, a[1] * by, a[2] * by]
}

pub fn dot(a: V3, b: V3) -> f64 {
    a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
}

pub fn cross(a: V3, b: V3) -> V3 {
    [a[1] * b[2] - a[2] * b[1], a[2] * b[0] - a[0] * b[2], a[0] * b[1] - a[1] * b[0]]
}

pub fn norm(a: V3) -> f64 {
    dot(a, a).sqrt()
}

pub fn unit(a: V3) -> V3 {
    scale(a, 1.0 / norm(a).max(1e-20))
}

pub fn distance(a: V3, b: V3) -> f64 {
    norm(sub(a, b))
}

/// How far on the way from a to b one is the closest to p, from 0 to 1.
pub fn share_to(p: V3, a: V3, b: V3) -> f64 {
    let way = sub(b, a);
    (dot(sub(p, a), way) / dot(way, way).max(1e-300)).clamp(0.0, 1.0)
}

pub fn median(values: &[f64]) -> f64 {
    let mut sorted = values.to_vec();
    sorted.sort_by(f64::total_cmp);
    let middle = sorted.len() / 2;
    match sorted.len() {
        0 => 0.0,
        n if n % 2 == 1 => sorted[middle],
        _ => (sorted[middle - 1] + sorted[middle]) / 2.0,
    }
}

/// How many decimals show a length with four figures, however small the model is.
pub fn decimals(length: f64) -> usize {
    let first = length.abs().log10().floor();
    if first.is_finite() { (3.0 - first).clamp(4.0, 12.0) as usize } else { 4 }
}
