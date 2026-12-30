---
name: meshdesk
description: Work on a mesh (.obj or .blend, with an .obj, .glb, .ply or .blend as the original model) from scripts in steps that can be looked at and taken back - draw it with readable point numbers, compare before and after, name and lock parts, check for bad faces, tidy the edge flow of a quad mesh (comb), change its proportions by named points or put its faces on another model of the same kind (mold), make quads on a sculpt or scan from a written plan of lines and areas or add and remove rows of faces (knit), undo and save. Use when a retopology looks lumpy, kinked or uneven, when a finished model should change a little (one part further to the front, a larger opening) with its faces kept, when a finished topology should be reused on another model of the same kind, when a sculpt or scan needs a retopology from scratch, when a hole has to be closed with quads, when a part needs more or fewer rows or rings, when point ids of a visible place are needed, or when a mesh has to be checked or changed from the command line. Where lines go is not found by itself.
---

# meshdesk

One program for looking at a mesh and changing it. A mesh is opened into a working folder, every command works on that
folder, and the files it came from stay as they are: `save` writes a new one.

```
<this folder>/target/release/meshdesk <command> --work <folder> [options]
```

It is written in Rust. If the executable is missing, or older than the sources, run `cargo build --release` in this
folder. Blender is needed for .blend files alone: `open` and `save` then start it in the background, which takes about
two seconds. It is found through `MESHDESK_BLENDER`, `PATH` or the default install folder. Looking takes a tenth of a
second or two, so look often.
`meshdesk --help` lists the commands, and `--help` after `meshdesk comb`, `mold` or `knit` every option of that
section.

## Commands

| To | Command |
|---|---|
| begin | `open <file.obj>` or `open <file.blend> --object <name>`, or `open --new <name>` from an empty mesh on a model |
| look | `view`, `list`, `check` |
| name parts | `select <name> ...` |
| keep parts as they are | `lock <names>`, `unlock <names>` |
| make faces on a model, or close a gap | `knit plan`, `knit mark`, `knit fill` - read [references/knit.md](references/knit.md) first |
| give a part more or fewer rows of faces | `knit set`, after `knit plan` with a line across them - read the same first |
| put a row of faces around one place only | `knit add`, after `knit plan` with a line where it shall be - read the same first |
| tidy the edge flow | `comb check`, `comb tidy` - read [references/comb.md](references/comb.md) first |
| measure or change the shape | `mold mark`, `mold measure`, `mold move` - read [references/mold.md](references/mold.md) first |
| put the mesh on another model | `mold fit`, after `mold mark` on both - read the same first |
| take back | `undo` |
| finish | `save --out <new file>` |
| tidy many times | `stay` in a terminal of its own keeps the graphics card open, so that `comb tidy` starts sooner |

Commands that change the shape stand behind the name of their section, as in `comb tidy` and `knit fill`.

## Order of work

1. `open`, with `--source` when there is a model that the mesh was made from.
2. `view` the whole mesh, then close up to read point numbers.
3. `select` the parts to work on, and `lock` what must not change.
4. Change one part at a time.
5. After each change `view --compare`, **from the front and from the side**. Not right: `undo`, change what you asked
   for, and try again.
6. `check`, then `save`.

Judge from the images. Counts only point at places to look at.

## Opening

| File | As the mesh | As the `--source` |
|---|---|---|
| `.obj` | yes | yes |
| `.glb`, `.ply` | no | yes |
| `.blend` | yes, with Blender | yes, with Blender |

Any of these may go together, such as an `.obj` with a `.glb` as its source. Take a `.blend` where shape keys, vertex
groups or modifiers have to be kept. Other formats, such as `.fbx`, have to be exported as `.obj` first.

| Option | Meaning |
|---|---|
| `--object <name>[,<name>]` | the mesh to work on. Several objects are opened as one mesh, one after the other, and `save` writes each back into its own. An `.obj` is opened as a whole without it |
| `--new <name>` | instead of `--object`: begin with an empty mesh on the `--source`. `save` makes it a new object of that name in the file that was opened. Without a file it is saved as an `.obj` of its own |
| `--source <file>\|<name>` | the model the mesh was made from: an `.obj`, `.glb` or `.ply` file; objects of a file as `<file>:<name>`, which a `.blend` always needs; or objects of the file that is opened, with commas between several. Give it whenever there is one, as points are kept on it. For `comb` only the largest connected piece of each object counts, so loose parts in the same object attract nothing |
| `--up y\|z` | which axis is up in an `.obj` (`y`) or a `.ply` (`z`). `open` says how it read them |
| `--front -y\|+y\|-x\|+x` | the side that is the front (`-y`), in the axes used here |
| `--mirror auto\|x\|y\|z\|none` | a mirrored mesh is noticed, and changes go to both halves (`auto`) |

- In the folder z is up and the front is `-y`, as in Blender. Files with y up are turned when they are read, and an
  `.obj` is turned back when it is saved, so points that stay where they are keep their coordinates. A model that lies
  on its back in `view` needs the other `--up`.
- With `--new` nothing shows yet whether both halves shall be alike, so say `--mirror x` where they shall. The middle is
  then where the origin of the source is (0 for an `.obj` or a `.ply`); `open` prints it, and how far the source reaches to both
  sides of it. `knit` puts faces in. `view` shows the source as a whole until a selection is named, so the pictures
  stay the same while the mesh grows.
- An object that is one half with a mirror modifier is opened whole. Its points keep their numbers, and those of the
  other half come after them. Joined like this it is saved as a new mesh, without shape keys and vertex groups; open
  it with `--mirror none` to keep the half and all it has.
- A half stays a half, and a note says why, when its modifier mirrors more than once, cuts the mesh (Bisect), or has a
  plane that is turned. Apply such a modifier first.
- A source from another file has to lie where the mesh does. For an `.obj`, `.glb` or `.ply` `open` prints how far it
  and the mesh reach. Where these do not fit, move one of them in a 3D program and export it again.
- A `.glb` is read as its scene shows it, with every node where it stands and skins in the pose they are stored in.
  Files that are compressed (Draco, meshopt) are refused; export them without compression.
- Other modifiers are never applied, nor are those of the source. Both are listed by name.
- Points in a vertex group named `pin` come in locked, under that name.
- A mesh that is linked from another file is refused; open that file.

## Selecting

| Part | How |
|---|---|
| An opening | `select opening --loop a,b`: one edge of its rim, where the surface turns inside |
| An opening whose rim stops at corners | `select slot --loop "a,b;c,d"`: one edge of each part of the rim |
| An area around points | `select spot --around ids --rings 3` |
| A material | `select part --material <name>` |
| One of several objects | `select part --object <name>` |
| Single points | `select dots --points ids` |

`--rings` is how many rows of faces come with a rim or with `--around` (4). With `--loop` the rim points are printed in
order, and the faces on both sides of the rim are selected, one side drawn a little darker. A rim that crosses the
middle of a mesh opened from a half needs an edge of its parts on the other side too.

A name is up to 60 characters in any language, without `, / \ : * ? " < > |` and with no `.` or `-` at the
beginning. Selecting a name again, or dropping it with `--remove`, also drops its lock and the settings kept for it,
and says so.

## Locking

A lock belongs to a selection. No command moves its points or changes the faces between them; one that would have to
changes nothing and tells the names of the locks. Unlock only what the user agrees to have changed.

- A point in two locked selections stays until both are unlocked.
- On a mirrored mesh a selection holds only the side that was picked, but its lock and every change count for both.
- Open borders are not locked, but `comb` leaves them where they are.

## Looking

`view` draws an image and prints its path.

```
view                                    the whole mesh
view --region opening --compare         as opened on the left, now on the right
view --region opening --last            before the last change of the mesh on the left
view --at 412,300 --zoom 5 --labels all close up on what is under that pixel
view --region opening --marks comb      the places that comb reported, in its colors
view --yaw 90 --plain --outline last    only the shape, and where it ended before the last change, in red
```

| Option | Meaning |
|---|---|
| `--yaw`, `--pitch` | go around the mesh by degrees: to the right of the image, and up |
| `--at px,py`, `--center id` | center on a pixel of the same view at zoom 1 (same `--res`), or on a point |
| `--zoom n` | how close |
| `--labels all\|region\|rim\|<numbers>` | point numbers: all, or those of a list such as `412,300`. They never cover each other; one that had to move is tied to its point by a yellow line |
| `--on mesh\|source\|both` | what is drawn; with `both` the source is on the left |
| `--outline opened\|last\|source` | draw over it in red where that shape ends |
| `--plain` | without the lines of the mesh |
| `--marks comb\|mold\|knit\|check` | paint what the last `comb` command or `check` found, the points of `mold`, or the points and lines of the plan of `knit` |
| `--name`, `--res` | name of the image (that of the selection) and its size (900) |

To find a point number, view the whole mesh, read the pixel of the place, and view again with `--at`. Locked points are
small dark blue squares. When faces changed in between, each side has its own faces and point numbers.

`list` tells the selections, which of them are locked, and the settings kept for them.

## Checking

`check` counts bad faces (pressed flat, folded, turned over, running through each other) and bad joins (more than two
faces at an edge, faces that look opposite ways, faces that are not quads, open borders, and on a mirrored mesh whatever
the other half lacks). In brackets is what the mesh had when it was opened. How smoothly lines run is not looked at
here; `comb check` does that.

Edges that run through their own piece are a fault. Those through another piece, one that is not joined to it, are
counted apart: often pieces were put into one another, as a button into cloth.

`check --against source` also tells where the mesh and its source are apart:

| Told as | What it is |
|---|---|
| `bare 1`, `bare 2`, ... | parts of the source that no face covers, the widest first: how much of the source, about how many faces have room there, and where |
| `off 1`, `off 2`, ... | parts of the mesh that are off the source, the furthest first: by how many cells, and the points of the face or edge |

`view --on both --marks check` shows them under the same names, the first in red on the source, the others in teal on
the mesh. They are places to look at and not faults: a part may be left out on purpose, such as the inside of an opening.
With `--region` only what is at that selection is told. After faces were taken out or put in, it shows whether a hole
was left.

## Undo

Every command that changes something is one step: a change of the mesh, a name, a lock or a setting. `undo` takes the
last step back and tells which it was. After it all is exactly as before that step, back to how the mesh was opened.

## Saving

The files that `open` read, that of the mesh and that of its `--source`, are never written over, and another file that
exists only with `--overwrite`. The result is a file of the kind that was opened. In a `.blend` selections become the
color attribute `meshdesk_regions`; an `.obj` has no place for them, and they stay in the folder.

What a `.blend` gets:

| When | What is written |
|---|---|
| Only points moved | those points, and with them every shape key; all else stays as it was |
| Faces changed, or a half was joined | a new mesh with the materials, smooth shading, seams, custom properties, UV maps and edges without a face. A face that is new gets the object and the material that most of the faces beside it have. It has no UV yet, and how many such faces are still to be unwrapped is printed. The modifier of the joined half goes |
| Opened with `--new` | a new object of that name in the first collection of the scene, with its origin where that of the source is and without material and UV. The source stays as it is |

What an `.obj` gets, always with all other objects of the file:

| When | What is written |
|---|---|
| Only points moved | those points, and the normals turned along with the faces around them; UVs, groups, smoothing, names of materials and edges without a face stay as they were |
| Faces changed | the new faces with the materials, groups, smoothing and UVs as above, without normals, which programs then work out by themselves |
| Opened with `--new` | a new object of that name, or a file with that object alone |

An `.obj` names the `.mtl` file that describes its materials. When it is saved into another folder, copy that file along.

What could not go along, such as shape keys and vertex groups, is printed, and so are other objects with the same mesh.

`save` refuses when an `.obj` is not the same file any more, or when in a `.blend` the points, the faces, the place or
the mirror of the object were changed since `open`, and before a new mesh also its seams: it would undo that. Open the
file again in a new folder.

## Several at once

Commands may run on one folder at the same time. Those that change something take turns; those that only look never
wait. A folder from another version of the program is refused; open the file again in a new one.
