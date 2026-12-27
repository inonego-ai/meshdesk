//! Where someone says that things are: pixels of a picture, or points of the mesh by their numbers.

use crate::session::{Body, Drawn, Pane, Session, digest};
use crate::vec3::*;

/// Where one thing is said to be.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum At {
    Pixel([f64; 2]),
    Point(usize),
}

/// From where one looks at a picked place, and which way.
pub type Sight = (V3, V3);

/// Read "name=x,y name=#12 name=x,y/x,y/x,y": names with one or more places each. Which names there are is up to who
/// asked for them.
pub fn read(text: &str) -> Result<Vec<(String, Vec<At>)>, String> {
    let one = |word: &str| {
        let (name, at) = word.split_once('=').ok_or_else(|| format!("--at: '{word}' is not <name>=<x>,<y>"))?;
        let place = |at: &str| match at.strip_prefix('#') {
            Some(point) => point.parse().ok().map(At::Point),
            None => {
                let number = |part: &str| part.trim().parse().ok().filter(|x: &f64| x.is_finite());
                let numbers: Option<Vec<f64>> = at.split(',').map(number).collect();
                numbers.and_then(|numbers| numbers.try_into().ok()).map(At::Pixel)
            }
        };
        let places: Option<Vec<At>> = at.split('/').map(place).collect();
        let places = places.ok_or_else(|| {
            format!("--at: '{word}' is neither a pixel, <name>=<x>,<y>, nor a point of the mesh, <name>=#<number>")
        })?;
        Ok((name.to_string(), places))
    };
    text.split_whitespace().map(one).collect()
}

/// Which surface was picked on, and for each pixel the line of sight. `view` is the picture that the pixels are of.
pub fn sights(session: &Session, view: Option<&str>, places: &[At]) -> Result<(Body, Vec<Option<Sight>>), String> {
    let drawn = match (view, places.iter().any(|at| matches!(at, At::Pixel(_)))) {
        (_, false) => None,
        (Some(view), true) => Some((view, session.read_view(view)?)),
        (None, true) => return Err("--view has to name the picture that the pixels are of".into()),
    };
    let one = |at: &At| match (*at, &drawn) {
        (At::Pixel(pixel), Some((view, drawn))) => {
            followed(session, view, drawn, pixel).map(|(body, sight)| (body, Some(sight)))
        }
        (At::Point(v), _) if v >= session.co.len() => Err(format!("there is no point {v} on the mesh")),
        _ => Ok((Body::Mesh, None)),
    };
    let (bodies, sights): (Vec<Body>, _) = places.iter().map(one).collect::<Result<Vec<_>, _>>()?.into_iter().unzip();
    match bodies.first() {
        None => Err("--at needs at least one place: name=x,y".into()),
        Some(&body) if bodies.iter().all(|other| *other == body) => Ok((body, sights)),
        _ => Err("some of the places are on the mesh and some on the source; mark one after the other".into()),
    }
}

/// What a pixel of a picture shows: the surface, and the line of sight from a place in front of all of it. Refuses a
/// picture of points that are no longer where they were drawn.
fn followed(session: &Session, view: &str, drawn: &Drawn, [x, y]: [f64; 2]) -> Result<(Body, Sight), String> {
    let Drawn { camera, panes } = drawn;
    let res = camera.res as f64;
    let inside = |pane: &&Pane| (0.0..res).contains(&(x - pane.left as f64)) && (0.0..res).contains(&y);
    let pane = panes.iter().find(inside).ok_or_else(|| format!("{x},{y} is outside of the picture '{view}'"))?;
    let points = session.points_of(pane.body).ok().filter(|points| digest(points) == pane.of);
    let points = points.ok_or_else(|| {
        format!("at {x},{y} the picture '{view}' does not show the {} as it is now; draw it again", pane.body.name())
    })?;
    let front = points.iter().map(|&p| dot(p, camera.to)).fold(f64::MIN, f64::max);
    let place = camera.place([x - pane.left as f64, y]);
    let before = front - dot(place, camera.to) + camera.size;
    Ok((pane.body, (add(place, scale(camera.to, before)), scale(camera.to, -1.0))))
}
