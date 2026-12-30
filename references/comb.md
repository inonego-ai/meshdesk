# comb: tidying the edge flow

`comb` moves the points of an existing quad mesh so that its lines run smoothly: it smooths the outlines of openings,
evens out bends, cell sizes and the width of narrow bands, and opens faces that are pressed flat or folded. It never
adds or removes a face.

```
meshdesk comb check --work <folder> [--region <name>] [--top <n>]
meshdesk comb tidy  --work <folder> --region <name> [--processor]
```

## What it has to be told

The program sees points and faces, not what they stand for. Three things only you can know:

| What | How | If it is wrong |
|---|---|---|
| **Outlines**: the rims of openings | `select <name> --loop ...`, then tidy that selection | a rim that was not picked is tidied like any other line, not as one smooth curve |
| **Breaks**: points where lines are meant to turn, such as the corners of an opening | `--breaks 12,34` | a missing one is rounded off; one too many makes a corner |
| **Loose parts**: parts that were not made after the source, such as an inside added by hand | select them, then `--loose <name>,<name>` | a missing one is pulled onto the nearest surface of the source, which also takes much longer. `comb check` tells how many points are far from the source |

- Breaks are remembered per selection, loose parts for the whole mesh. Give them with `comb check` first: when they are
  given with `comb tidy`, `undo` takes them back together with the change.
- Without any breaks, the points where the parts of a rim meet are taken. Breaks do not move, and on a mirrored mesh
  one point of a pair is enough.
- Rows beyond the selection move too (`--margin`). Give every break that they reach, also one that belongs to a
  neighboring selection.
- Loose parts are tidied like the rest, only not held on the source. Where the source has the same part in the same
  form, do not name it. If in doubt, tidy both ways from the same start (`undo` in between) and compare the images.

## Order of work

1. Select each opening, and each part that is not from the source.
2. `comb check`, and look at the places it marked.
3. Tidy one opening at a time. Compare from the front and from the side, and close up at the breaks.
4. Tidy the areas between, or the whole mesh at once. This comes after the openings, whose outlines are smoothed only
   when they are picked.

Tidy a selection once. Repeated runs keep sliding points a little further from where they were.

For a model with two openings that have an inside added by hand. Letters stand for point numbers of your mesh; read
them with `view --labels`:

```
meshdesk open retopo.obj --source scan.glb --work w
meshdesk view --work w
meshdesk select opening --loop a,b --work w
meshdesk select slot --loop "c,d;e,f" --work w
meshdesk select opening_inside --material <name> --work w
meshdesk select slot_inside --material <name> --work w

meshdesk comb check --region opening --breaks g,h --loose opening_inside,slot_inside --work w
meshdesk view --region opening --marks comb --work w
meshdesk comb tidy --region opening --work w
meshdesk view --region opening --compare --work w
meshdesk view --region opening --compare --yaw 40 --name side --work w

meshdesk comb tidy --region slot --work w

meshdesk select all --around 0 --rings 999 --work w
meshdesk comb tidy --region all --breaks g,h,i --work w
meshdesk save --out retopo_tidy.obj --work w
```

`all` takes everything connected to point 0. It has breaks of its own, so give it those of all openings.

## Options

| Option | Default | Effect |
|---|---|---|
| `--region` | needed by `tidy` | the selection to work on; `check` takes the whole mesh without one |
| `--breaks` | where parts of the rim meet | points where lines may turn |
| `--loose` | none | selections that are not held on the source; `""` clears them |
| `--margin` | 4 | rows beyond the selection that move with it |
| `--top` | 8 | places that `check` lists per value |
| `--processor` | off | `tidy` leaves the graphics card out of it |

## Graphics card

`tidy` finds the way of the points on the graphics card where there is one, and the processor goes the rest of the way
around what is still broken after that. Without a card, or where it does not go on, the processor does all of it, and
so it does on a Mac, as the card is used through Vulkan. Both keep to the same limits and come to much the same, but not
point for point. The report says which it was.

To open the card takes about half a second each time, and longer the first time. That is more than a small selection
takes to tidy. To tidy many times, keep the card open in a terminal of its own:

```
meshdesk stay
meshdesk stay --end
```

`tidy` finds it by itself, and what comes out is the same as without. It ends by itself after 30 minutes without
anything to do. For a single small selection `--processor` is the quickest.

## What `tidy` keeps

All points of the selection and its margin are solved at once: the smoothest flow within limits. Where not all can be
had, the upper row comes first.

| Kept | How |
|---|---|
| Nothing runs through | no piece of the mesh comes to run through itself, and none gets into another that it was not in before |
| No face turns over | none looks over 90 degrees away from where the faces around it look, unless it did before |
| Outlines | the picked rim, and a folded line right beside it, stay on a smooth curve through their points and slide along it; points far off the curve count for little |
| Open faces | corners of faces are pushed below 150 degrees, and folds of quads below 90, but not by spoiling an outline |
| Flow | every four points in a row on every line change evenly; narrow bands keep an even width |

- Waves shorter than 8 cells go. What changes slowly stays.
- A point is held on the surface of the source and slides along it. A loose one stays among its neighbors. Without a
  source, or while the mesh does not lie on it yet, the shape of the mesh itself takes its place, as it was opened or
  as a command that changes shapes left it. `check` and `tidy` say so when the source is left out.
- A fold of 30 degrees or more that is no outline keeps its place; its points slide along it.
- No flow runs on across a break, a fold or a line leaving a break.
- Locked points and open borders stay, and the points around them are tidied. So a locked selection is not refused as
  long as a point of its margin is free. Both halves of a mirrored mesh come out alike.
- Where going on would break one of the first two, only the points there go less far, or stay. All others go on.
- What is broken from the start, where a piece runs through itself or faces are turned over or folded, is first laid
  anew between the points around it, further around each time that does not help. It is tidied from there if no edge
  then runs through its own piece, and from where it was if some still do. What is broken after that is laid anew and
  tidied again. Patches that reach more than four rows in from what is whole, or that hang on too little of it, are not
  laid anew, as nothing says what form they had. Where such a one stays broken, `undo` to where the mesh was still
  whole, and put right there what broke it.
- Pieces that lie in one another stay so, as that is mostly meant.
- The result is always applied. Judge it, and use `undo`. When `tidy` refuses, nothing is kept, not even the breaks.

## Reading the report

`check` prints now and, in brackets, as opened. `tidy` prints before and after.

| Line | Meaning |
|---|---|
| `sideways bend over 20 deg` | a line turns off the flow of its bends |
| `cell length`, `band width over 12% uneven` | a cell differs from the ones before and after it |
| `face direction over 10 deg off` | a face looks off the flow of its band |
| `points that turn back` | a line turns back on itself; right at a rim that is often the form |
| `faces pressed flat` | a corner of a face is over 150 degrees wide, or the face has a side or an area of nothing |
| `faces folded` | a quad is folded over 90 degrees along the diagonal it is folded less over |
| `faces turned over` | a face looks the other way than the faces around it |
| `edges through their own piece` | a piece of the mesh runs through itself; only touching a rim or a point does not count |
| `edges through another piece` | pieces that are not joined lie in one another; no fault where they were put there |
| `shortest edge` | points squeezed together |
| `farthest from its shape` | in cells; a large rise means that a shape was lost |
| `overall rim shape changed by` | in cells, from curve to curve |
| `solved on` | the graphics card that found the way, or the processor |
| `the graphics card did not go on` | why it was given up; the processor went on without it |
| `meshdesk stay is on, but of another build` | it was not used; end it with `meshdesk stay --end` |
| `meshdesk stay had something else to do` | after a minute of waiting the command opened the card by itself; the result is the same |
| `points that could not go on` | they stayed, or something there would break; look at what is in their way |
| `ended early` | to go on takes too much memory; what was done so far is kept. Tidy smaller regions |
| `points are more than 2 cells past where the source ends` | the source does not have that part, so it is held on the shape of the mesh |
| `points are more than 2 cells from the source they are held on` | a few do not matter; a whole part may be missing from the source, so name it with `--loose` |
| `the mesh does not lie on the source yet` | it is held on its own shape; put it on the source first if it shall look like it |
| `nothing moved` | the mesh is as it was |
| `worse:` | what got worse, with the point numbers to look at where there are any |

## Limits

- An edge shallower than 30 degrees that is meant to be there is smoothed away unless its points are breaks.
- Where the form itself is flat, as at the corners of a closed opening, some faces stay pressed flat.
- Folds of quads are not opened where faces ran through each other from the start; which way to open them is not known.
- A crease that folds inwards is neither counted nor opened, and one that was there before may stay. Look for it.
- A piece that runs through itself in a hundred places or more, as after points were set in wrong places, hardly gets
  better. Correct what brought that about instead.
- A part squeezed to a fraction of its size takes long, and points may end up far away or faces pressed flat.
- A piece that ran through itself from the start mostly comes apart, but some of it may stay so, more often where the
  mesh has triangles.
- A form that is crushed, or a wide area pushed as a whole, gets smooth but does not return to where it was.
- A broken layout (a pole in the middle of a line, rows that do not match) is not repaired by moving points.
- An even mesh of 10,000 points takes about a second, one of 50,000 three, and one of 100,000 six. On the processor
  alone it is one, six and twenty, and 50,000 points take 1.5 GB. It takes longer where many faces are pressed flat,
  lie close to each other or run through each other, as with cells many times longer than wide. Where these are many
  thousands it would take too much memory, so it ends early or is refused. Tidy it in parts.
- Other objects are not seen, so check for yourself that nothing touches them.
