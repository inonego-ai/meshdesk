//! Making a mesh whole that the file holds as one half with a mirror modifier.
//!
//! The points of the file keep their numbers and the images come after them. Faces that lie flat in the plane of the
//! mirror would be there twice at one place, so they are set aside; `save` puts them back.

use meshdesk_core::mesh::Edge;
use meshdesk_core::session::{Mirror, Origins};
use meshdesk_core::vec3::V3;

/// One half as the file has it.
pub struct Half {
    pub co: Vec<V3>,
    pub faces: Vec<Vec<usize>>,
    pub seams: Vec<Edge>,
}

pub struct Joined {
    pub co: Vec<V3>,
    pub faces: Vec<Vec<usize>>,
    pub twins: Vec<Option<usize>>,
    pub origins: Origins,
    /// The faces that were set aside: the number in the file and the corners.
    pub aside: Vec<(usize, Vec<usize>)>,
}

/// The half as it is.
pub fn alone(half: Half, twins: Vec<Option<usize>>) -> Joined {
    let origins = Origins {
        points: (0..half.co.len()).map(Some).collect(),
        images: vec![false; half.co.len()],
        faces: (0..half.faces.len()).map(Some).collect(),
        seams: half.seams,
    };
    Joined { co: half.co, faces: half.faces, twins, origins, aside: Vec::new() }
}

/// How far a point is in front of the plane; a point that becomes one with its image is on it.
fn off(p: &V3, mirror: &Mirror, merge: f64) -> f64 {
    let off = p[mirror.axis] - mirror.origin;
    if 2.0 * off.abs() <= merge { 0.0 } else { off }
}

/// Whether all points are on one side of the mirror.
pub fn one_sided(co: &[V3], mirror: &Mirror, merge: f64) -> bool {
    let on_side = |sign: f64| co.iter().any(|p| off(p, mirror, merge) * sign > 0.0);
    !(on_side(1.0) && on_side(-1.0))
}

/// The half and its image. Points whose image is no further away than `merge` become one with it, on the plane.
pub fn joined(half: Half, mirror: &Mirror, merge: f64) -> Joined {
    let Half { mut co, faces, mut seams } = half;
    let count = co.len();
    let middle: Vec<bool> = co.iter().map(|p| off(p, mirror, merge) == 0.0).collect();
    let mut points: Vec<Option<usize>> = (0..count).map(Some).collect();
    let mut image: Vec<usize> = (0..count).collect();
    for v in 0..count {
        if middle[v] {
            co[v][mirror.axis] = mirror.origin;
        } else {
            image[v] = co.len();
            co.push(mirror.flip(co[v]));
            points.push(Some(v));
        }
    }
    let mut twins = vec![None; co.len()];
    for (v, &w) in image.iter().enumerate() {
        (twins[v], twins[w]) = (Some(w), Some(v));
    }

    let (aside, kept): (Vec<usize>, Vec<usize>) = (0..faces.len()).partition(|&f| faces[f].iter().all(|&v| middle[v]));
    let images = kept.iter().map(|&f| faces[f].iter().rev().map(|&v| image[v]).collect());
    let whole = kept.iter().map(|&f| faces[f].clone()).chain(images).collect();
    let aside = aside.into_iter().map(|f| (f, faces[f].clone())).collect();
    let both = seams.iter().map(|&(a, b)| (image[a], image[b])).filter(|edge| !seams.contains(edge));
    seams.extend(both.collect::<Vec<_>>());
    let origins = Origins {
        points,
        images: (0..co.len()).map(|v| v >= count).collect(),
        faces: kept.iter().chain(&kept).copied().map(Some).collect(),
        seams,
    };
    Joined { co, faces: whole, twins, origins, aside }
}
