//! What the sections of meshdesk share: the working folder, the mesh with its connectivity, faces that are no longer
//! proper, what lies near what, the nearest place on a surface, how far along a line its places are, how pictures and
//! models stand in space, and the command line. It knows none of them.

pub mod args;
pub mod boxes;
pub mod camera;
pub mod change;
pub mod faces;
mod folder;
pub mod length;
pub mod line;
pub mod matrix;
pub mod mesh;
pub mod npz;
pub mod pick;
pub mod pose;
mod renumber;
pub mod session;
pub mod shared;
pub mod surface;
pub mod vec3;
