//! Looking at the mesh from one side. A picture is kept with the camera it was drawn by, so that a pixel of it can be
//! followed back to the place it shows.

use serde_json::{Value, json};

use crate::vec3::*;

/// Looking along straight lines onto a square, `size` from its center to its border.
#[derive(Clone, Copy)]
pub struct Camera {
    pub right: V3,
    pub up: V3,
    /// Toward the viewer.
    pub to: V3,
    pub center: V3,
    pub size: f64,
    pub res: usize,
}

/// The sides of a model that can be its front.
pub const SIDES: [&str; 4] = ["-y", "+y", "-x", "+x"];

/// The side that is the front ("-y", "+x", ...) as a direction.
pub fn facing(front: &str) -> V3 {
    let sign = if front.starts_with('+') { 1.0 } else { -1.0 };
    if front.ends_with('x') { [sign, 0.0, 0.0] } else { [0.0, sign, 0.0] }
}

impl Camera {
    /// Looking at the front, turned by degrees.
    pub fn new(front: &str, yaw: f64, pitch: f64, res: usize) -> Camera {
        let [x, y, _] = facing(front);
        let ((sin, cos), (sin_up, cos_up)) = (yaw.to_radians().sin_cos(), pitch.to_radians().sin_cos());
        let level = [cos * x - sin * y, sin * x + cos * y, 0.0];
        let right = unit(cross([0.0, 0.0, 1.0], level));
        let up = cross(level, right);
        let to = add(scale(level, cos_up), scale(up, sin_up));
        Camera { right, up: sub(scale(up, cos_up), scale(level, sin_up)), to, center: ZERO, size: 1.0, res }
    }

    /// Pixels from the left and from the top, and nearness.
    pub fn project(&self, p: V3) -> V3 {
        let (p, half) = (sub(p, self.center), self.res as f64 / 2.0);
        let per = half / self.size;
        [half + dot(p, self.right) * per, half - dot(p, self.up) * per, dot(p, self.to)]
    }

    /// The place in the plane through the center that a pixel shows; what lies behind and before it is along `to`.
    pub fn place(&self, [x, y]: [f64; 2]) -> V3 {
        let (half, per) = (self.res as f64 / 2.0, self.size / (self.res as f64 / 2.0));
        add(self.center, add(scale(self.right, (x - half) * per), scale(self.up, (half - y) * per)))
    }

    /// How wide a pixel is.
    pub fn pixel(&self) -> f64 {
        2.0 * self.size / self.res as f64
    }

    pub(crate) fn read(found: &Value) -> Option<Camera> {
        let way = |name: &str| Some([0, 1, 2].map(|k| found[name][k].as_f64()).map(|x| x.unwrap_or(f64::NAN)));
        let way = |name: &str| way(name).filter(|way| way.iter().all(|x| x.is_finite()));
        Some(Camera {
            right: way("right")?,
            up: way("up")?,
            to: way("to")?,
            center: way("center")?,
            size: found["size"].as_f64()?,
            res: found["res"].as_u64()? as usize,
        })
    }

    pub(crate) fn written(&self) -> Value {
        json!({"right": self.right, "up": self.up, "to": self.to, "center": self.center, "size": self.size,
               "res": self.res})
    }
}
