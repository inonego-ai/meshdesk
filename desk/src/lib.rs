//! The desk: open a mesh, look at it, name and lock parts of it, check its faces, take changes back and save. It
//! changes no shape itself.

mod against;
mod blend;
mod check;
mod draw;
mod file;
mod glb;
mod join;
mod obj;
mod open;
mod ply;
mod save;
mod select;
mod view;

use meshdesk_core::args::{Args, Command, Section, WORK};
use meshdesk_core::session::{Session, Undone};
use meshdesk_solve::stay::{end, stay};

const USAGE: &str = "usage: meshdesk <command> --work <folder> [options]

  open <file>                         read a mesh from an .obj or a .blend into the working folder
      --object <name>                 the object, or several (a,b); an .obj is read as a whole without it
      --new <name>                    instead of --object: begin with an empty mesh, a new object of that name; needs
                                      no file, and is then saved as an .obj
      --source <file>|<name>          the model the mesh was made from: an .obj, .glb or .ply, objects in a file
                                      (<file>:<name>), or in the one that is opened (<name>)
      --up y|z                        which axis is up in an .obj (y) or a .ply (z)
      --front -y|+y|-x|+x             side that is the front once z is up (-y)
      --mirror auto|x|y|z|none        (auto); with none a half stays a half
  select <name>                       name a selection, with one of
      --loop a,b                      an edge of a rim; if the rim stops at corners, one per part: 'a,b;c,d'
      --around <ids>                  the faces around these points
      --material <name>               the faces with this material
      --object <name>                 the faces of one of several objects
      --points <ids>                  just these points
      --rings <n>                     rows of faces beside the rim or around the points (4)
      --remove                        drop the name instead
  list                                the selections, which are locked, and the settings kept for them
  lock <names>                        let no command change these selections: a,b
  unlock <names>                      open them again
  view                                draw the mesh and print the path of the image
      --region <name>                 look at this selection
      --yaw, --pitch <degrees>        turn the view
      --zoom <n>, --center <id>       close up on a point
      --at <px,py>                    close up on what is under this pixel of the same view at zoom 1
      --labels all|region|rim|<ids>   point numbers
      --compare                       as opened on the left, now on the right
      --last                          the same with the mesh as it was before the last change
      --on mesh|source|both           what to draw (mesh); with both the source is left of the mesh
      --outline opened|last|source    draw over it in red where that shape ends
      --plain                         without the lines of the mesh
      --marks <name>                  paint what was found by check, or by the section of that name
      --name <name>, --res <pixels>   name of the image and its size (900)
  check                               count bad faces and edges, now and as opened
      --region <name>                 only in this selection
      --top <n>                       places listed per value (8)
      --against source                also where no face covers the source, and where the mesh is off it
  undo                                take back the last thing that was done, whatever it was
  save --out <new file>               write the result, as a file of the kind that was opened
      --overwrite                     replace the file when it exists
  stay                                keep the graphics card open for comb tidy, which then starts sooner, until 30
                                      minutes went by without any; takes no --work
      --end                           end the one that stays";

pub const SECTION: Section = Section {
    name: "",
    about: "open a mesh, look at it, name and lock parts of it, undo and save",
    marks: None,
    usage: USAGE,
    commands: COMMANDS,
};

const COMMANDS: &[Command] = &[
    Command {
        name: "open",
        words: &["file"],
        options: &[
            WORK, ("--object", ""), ("--new", ""), ("--source", ""), ("--front", "-y"), ("--mirror", "auto"),
            ("--up", ""),
        ],
        switches: &[],
        run: open::open,
    },
    Command {
        name: "select",
        words: &["name"],
        options: &[
            WORK, ("--loop", ""), ("--around", ""), ("--material", ""), ("--object", ""), ("--points", ""),
            ("--rings", "4"),
        ],
        switches: &["--remove"],
        run: select::select,
    },
    Command { name: "list", words: &[], options: &[WORK], switches: &[], run: select::list },
    Command { name: "lock", words: &["names"], options: &[WORK], switches: &[], run: select::lock },
    Command { name: "unlock", words: &["names"], options: &[WORK], switches: &[], run: select::unlock },
    Command {
        name: "view",
        words: &[],
        options: &[
            WORK, ("--region", ""), ("--yaw", "0"), ("--pitch", "0"), ("--zoom", "1"), ("--center", ""), ("--at", ""),
            ("--labels", ""), ("--marks", ""), ("--name", ""), ("--res", "900"),
            ("--on", "mesh"), ("--outline", ""),
        ],
        switches: &["--compare", "--last", "--plain"],
        run: view::view,
    },
    Command {
        name: "check",
        words: &[],
        options: &[WORK, ("--region", ""), ("--top", "8"), ("--against", "")],
        switches: &[],
        run: check::check,
    },
    Command { name: "stay", words: &[], options: &[], switches: &["--end"], run: keep },
    Command { name: "undo", words: &[], options: &[WORK], switches: &[], run: undo },
    Command {
        name: "save",
        words: &[],
        options: &[WORK, ("--out", "")],
        switches: &["--overwrite"],
        run: save::save,
    },
];

fn keep(args: &Args) -> Result<Vec<String>, String> {
    if args.has("--end") {
        return Ok(vec![end()?]);
    }
    let begun = |card: &str| println!("{card} is kept open; meshdesk stay --end ends it");
    Ok(vec![stay(begun)?])
}

fn undo(args: &Args) -> Result<Vec<String>, String> {
    let Undone { did, left } = Session::undo(args.need("--work")?)?;
    Ok(vec![format!("undone: {did}; {left} earlier {} left", if left == 1 { "step" } else { "steps" })])
}
