//! The `view` command: what to look at, from where, and what to write on it.

use meshdesk_core::args::Args;
use meshdesk_core::camera::Camera;
use meshdesk_core::mesh::{key, steps};
use meshdesk_core::session::{Body, Drawn, Pane, Session, digest};
use meshdesk_core::vec3::*;

use crate::draw::{GAP, Image, Scene, draw, writable};
use crate::select::tints;

pub fn view(args: &Args) -> Result<Vec<String>, String> {
    let session = Session::open(args.need("--work")?)?;
    let res = args.number("--res")?;
    if !(64..=8192).contains(&res) {
        return Err("--res is a number of pixels from 64 to 8192".into());
    }
    let on = args.one_of("--on", &["mesh", "source", "both"])?;
    if on == "source" && (args.has("--compare") || args.has("--last")) {
        return Err("--compare and --last are for the mesh; add --on both to see the source beside it".into());
    }
    let front = session.meta()["front"].as_str().unwrap_or("-y");
    let ([yaw], [pitch]) = (args.reals("--yaw")?, args.reals("--pitch")?);
    let mut camera = Camera::new(front, yaw, pitch, res);
    // A mesh that is made from nothing on its source is looked at as that is, so that one can see where it will be and
    // the pictures of both show the same while it grows.
    let new = !session.meta()["new"].is_null();
    match (on, args.get("--region")) {
        (on, None) if on == "source" || new => {
            let co = session.points_of(Body::Source)?;
            let mut used = vec![false; co.len()];
            session.triangles_of(Body::Source).as_flattened().iter().for_each(|&v| used[v] = true);
            let shown: Vec<usize> = (0..co.len()).filter(|&v| used[v]).collect();
            aim(&mut camera, &session, Frame { shape: co, now: co, shown: &shown }, args)?;
        }
        (_, region) => {
            let shown = shown(&session, region)?;
            aim(&mut camera, &session, Frame { shape: &session.shape, now: &session.co, shown: &shown }, args)?;
        }
    }

    // Each state is drawn with its own faces.
    let mut states = Vec::new();
    if args.has("--compare") {
        states.push(session.first()?);
    }
    if args.has("--last") {
        states.push(session.before()?.ok_or("nothing was changed yet")?);
    }
    states.push(session);
    let session = &states[states.len() - 1];
    let outline = match args.get("--outline") {
        None => None,
        Some(_) => Some(match args.one_of("--outline", &["opened", "last", "source"])? {
            "source" => (session.points_of(Body::Source)?.to_vec(), corners(session)),
            state => {
                let state = if state == "last" { session.before()? } else { Some(session.first()?) };
                let state = state.ok_or("nothing was changed yet")?;
                (state.co, state.mesh.faces)
            }
        }),
    };
    let from_source = if on == "mesh" { Vec::new() } else { corners(session) };

    let mut shown: Vec<(Body, &Session)> = states.iter().map(|state| (Body::Mesh, state)).collect();
    match on {
        "both" => shown.insert(shown.len() - 1, (Body::Source, session)),
        "source" => shown = vec![(Body::Source, session)],
        _ => {}
    }
    let places = shown.iter().map(|(body, state)| state.points_of(*body)).collect::<Result<Vec<&[V3]>, _>>()?;
    let drawn = args.get("--marks").map(|name| args.draw_marks(name)).transpose()?.flatten();
    let marks = args.get("--marks").map(|name| session.read_marks(name, &places)).transpose()?;
    let (mut images, mut missed, mut hidden) = (Vec::new(), 0, 0);
    for (i, (body, state)) in shown.iter().enumerate() {
        let mut scene = Scene::default();
        if *body == Body::Mesh {
            let rims = state.regions().into_iter().filter(|(_, region)| !region.rim.is_empty());
            let rims = rims.flat_map(|(_, region)| steps(&region.rim, region.closed)).map(|(a, b)| key(a, b));
            scene.faces = slices(&state.mesh.faces);
            scene.tints = tints(state, session);
            scene.labels = labels(state, session, args)?;
            if !args.has("--plain") {
                (scene.edges, scene.rims, scene.locked) = (&state.mesh.edges, rims.collect(), &state.locked);
            }
        } else {
            scene.faces = slices(&from_source);
        }
        if i + 1 == shown.len() {
            scene.outline = outline.as_ref().map(|(co, faces)| (co.as_slice(), slices(faces)));
        }
        let marks = marks.as_ref().and_then(|marks| marks.1[i].as_ref());
        let drawing = draw(&scene, places[i], &camera, marks);
        images.push(drawing.image);
        missed += drawing.missed;
        hidden = drawing.hidden;
    }

    let name = args.get("--name").or(args.get("--region")).unwrap_or("view");
    let pane = |(i, (body, _)): (usize, &(Body, &Session))| {
        Pane { left: i * (camera.res + GAP), body: *body, of: digest(places[i]) }
    };
    let panes = shown.iter().enumerate().map(pane).collect();
    let path = session.write_view(name, &Image::beside(&images).png()?, &Drawn { camera, panes })?;
    let mut said = vec![path.display().to_string()];
    if missed > 0 {
        said.push(format!("{missed} point numbers or names had no free place; zoom in or raise --res"));
    }
    // Of all the points of a part some are always at the back, but one that was named was meant to be seen.
    let named = args.get("--labels").is_some_and(|labels| !["all", "region", "rim"].contains(&labels));
    if named && hidden > 0 {
        said.push(format!("{hidden} of the points to label are behind something or outside the picture"));
    }
    if on == "source" && args.has("--labels") {
        said.push("numbers are only written on the mesh, not on the source".into());
    }
    let renumbered = states.iter().any(|state| state.faces != session.faces);
    if renumbered && args.get("--labels").is_some() {
        said.push("the faces changed in between: each side has its own point numbers".into());
    }
    if let Some((legend, found)) = marks {
        said.push(legend);
        let last = shown.len() - 1;
        let bare = |i: usize| found[i].is_none();
        if let Some(drawn) = drawn {
            said.extend(drawn);
            if (0..=last).all(bare) {
                said.push("nothing is marked yet on what the picture shows".into());
            }
        } else if (0..=last).all(bare) {
            let why = "if points moved since they were made, run the command that makes them again";
            said.push(format!("none of these marks is for what the picture shows; {why}"));
        } else if (0..=last).any(|i| bare(i) && shown[i].1.faces == session.faces) {
            said.push("the side without marks is not one that they were made for".into());
        }
        let names = found.iter().flatten().flat_map(|marks| &marks.places).map(|place| place.1.as_str());
        let odd: std::collections::BTreeSet<&str> = names.filter(|name| !writable(name)).collect();
        if !odd.is_empty() {
            let odd: Vec<_> = odd.into_iter().collect();
            said.push(format!("the picture has only plain letters, so ? stands in: {}", odd.join(", ")));
        }
    }
    Ok(said)
}

/// The faces of the source.
fn corners(session: &Session) -> Vec<Vec<usize>> {
    session.triangles_of(Body::Source).iter().map(|triangle| triangle.to_vec()).collect()
}

fn slices(faces: &[Vec<usize>]) -> Vec<&[usize]> {
    faces.iter().map(Vec::as_slice).collect()
}

/// The points of a selection, or all.
fn shown(session: &Session, region: Option<&str>) -> Result<Vec<usize>, String> {
    let Some(name) = region else { return Ok((0..session.mesh.count).collect()) };
    let covered = session.region(name)?.covers(&session.mesh);
    Ok((0..covered.len()).filter(|&v| covered[v]).collect())
}

/// The points to write numbers at. Numbers given one by one are those of `now`.
fn labels(session: &Session, now: &Session, args: &Args) -> Result<Vec<usize>, String> {
    let name = args.get("--region");
    // A selection made since the faces changed may have nothing to stand on before.
    let known = name.is_none_or(|name| session.region(name).is_ok());
    match args.get("--labels") {
        None => Ok(Vec::new()),
        Some("region") if name.is_none() => Err("--labels region needs --region".into()),
        Some("all" | "region") => if known { shown(session, name) } else { Ok(Vec::new()) },
        Some("rim") => {
            let rim = |session: &Session| name.and_then(|name| session.region(name).ok()).map(|region| region.rim);
            match rim(now).filter(|rim| !rim.is_empty()) {
                Some(_) => Ok(rim(session).unwrap_or_default()),
                None => Err("--labels rim needs --region with a rim".into()),
            }
        }
        Some(ids) => {
            let ids = now.points(ids)?;
            Ok(if session.faces == now.faces { ids } else { Vec::new() })
        }
    }
}

/// What the camera is pointed at.
struct Frame<'a> {
    /// The points as they are kept on: the frame stays the same while they move.
    shape: &'a [V3],
    now: &'a [V3],
    shown: &'a [usize],
}

/// Point the camera at the shown points, or closer at one of them.
fn aim(camera: &mut Camera, session: &Session, frame: Frame, args: &Args) -> Result<(), String> {
    let Frame { shape, now, shown } = frame;
    let span = |along: &dyn Fn(V3) -> f64| {
        let values = shown.iter().map(|&v| along(shape[v]));
        values.fold((f64::MAX, f64::MIN), |(low, high), x| (low.min(x), high.max(x)))
    };
    camera.center = [0, 1, 2].map(|axis| {
        let (low, high) = span(&|p| p[axis]);
        (low + high) / 2.0
    });
    let extent = |direction: V3| {
        let (low, high) = span(&|p| dot(p, direction));
        high - low
    };
    // A single point has no extent of its own.
    let cell = median(&session.mesh.cell_size(&session.shape));
    camera.size = (extent(camera.right).max(extent(camera.up)) * 0.6).max(cell);

    if let Some(text) = args.get("--center") {
        let &[v] = session.points(text)?.as_slice() else { return Err("--center takes one point".into()) };
        camera.center = session.co[v];
    }
    if args.has("--at") {
        let [x, y] = args.reals("--at")?;
        if ![x, y].iter().all(|at| (0.0..camera.res as f64).contains(at)) {
            return Err(format!(
                "--at is outside of the image, which is {} pixels wide and high; in a comparison each side is one",
                camera.res
            ));
        }
        let places = shown.iter().map(|&v| (v, camera.project(now[v])));
        let off: Vec<_> = places.map(|(v, p)| ((p[0] - x).hypot(p[1] - y), p[2], v)).collect();
        // Of the points around the pixel the one in front, or else the closest.
        let around = off.iter().filter(|off| off.0 < camera.res as f64 * 0.02);
        let front = around.max_by(|a, b| a.1.total_cmp(&b.1));
        let found = front.or_else(|| off.iter().min_by(|a, b| a.0.total_cmp(&b.0)));
        camera.center = now[found.ok_or("nothing to look at")?.2];
    }
    let [zoom] = args.reals("--zoom")?;
    if !(1e-3..=1e6).contains(&zoom) {
        return Err("--zoom is a number from 0.001 to 1000000".into());
    }
    camera.size /= zoom;
    Ok(())
}
