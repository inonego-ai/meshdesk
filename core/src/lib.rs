//! What the sections of meshdesk share: the working folder, the mesh with its connectivity, faces that are no longer
//! proper, what lies near what, the nearest place on a surface, least squares over the points, the way of points to
//! where they shall be without breaking the mesh, how far along a line its places are, how pictures and models stand
//! in space, and the command line. It knows none of them.

pub mod aim;
pub mod args;
mod balance;
pub mod boxes;
pub mod camera;
pub mod change;
pub mod factor;
pub mod faces;
mod folder;
pub mod length;
pub mod limits;
pub mod line;
pub mod mesh;
pub mod npz;
pub mod pick;
pub mod pose;
mod renumber;
pub mod session;
pub mod shared;
pub mod surface;
pub mod system;
pub mod vec3;
pub mod way;
