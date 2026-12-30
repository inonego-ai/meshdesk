<p align="right">
  <b>English</b> · <a href="README.ko.md">한국어</a> · <a href="README.ja.md">日本語</a> · <a href="README.zh-CN.md">简体中文</a>
</p>

<h1 align="center">meshdesk</h1>

<p align="center">
  <b>Look at a mesh and change it from the command line, one step at a time.</b><br>
  Tidy the edge flow, reshape by named points, and build quads on a scan. Every step can be compared and undone.
</p>

<p align="center">
  <a href="LICENSE"><img src="https://img.shields.io/badge/license-MIT-blue.svg" alt="License: MIT"></a>
  <img src="https://img.shields.io/badge/version-0.1.0-6366f1.svg" alt="Version 0.1.0">
  <img src="https://img.shields.io/badge/rust-2024_edition-orange.svg?logo=rust" alt="Rust 2024 edition">
  <img src="https://img.shields.io/badge/files-OBJ_%7C_GLB_%7C_PLY_%7C_.blend-0f766e.svg" alt="Files: OBJ, GLB, PLY and .blend">
  <a href="#use-it-with-an-ai-agent"><img src="https://img.shields.io/badge/agent-skill-8A2BE2.svg" alt="Agent skill"></a>
</p>

<p align="center">
  <img src="docs/images/comb.png" alt="A jug with uneven quads on the left, the same quads tidied on the right" width="80%">
</p>

## What is meshdesk?

meshdesk opens a mesh from an `.obj` or a `.blend` into a working folder. Every command works on that folder, and your files stay as they are: `save` writes a new one. It is a single program without a window, so it fits scripts and AI agents.

- **See what you do**: `view` draws the mesh with readable point numbers, and before and after side by side.
- **Take anything back**: each change is one step for `undo`.
- **Protect what is done**: name a part with `select`, and `lock` it so that no command moves it.
- **Find bad faces**: `check` lists faces that are pressed flat, folded, turned over or running through each other.
- **Work on one half**: a mirrored mesh is noticed, and both halves stay alike.

## Three ways to change a mesh

### comb: tidy the edge flow

Moves the points of a quad mesh so that its lines run smoothly, and keeps them on the surface of the source. It never adds or removes a face. It calculates on the graphics card if there is one, otherwise on the processor. The picture at the top shows one `comb tidy`.

### mold: reshape by named points

Moves a named point, and the surface around it follows. It also fits a finished topology onto another model of the same kind.

<p align="center">
  <img src="docs/images/mold.png" alt="A jug, and the same jug with its spout pulled forward and up" width="80%">
</p>

### knit: make quads from a plan

You write down which points, lines and areas there shall be, and mark the points in pictures of the source. knit fills the areas with quads. It also closes gaps, and adds or removes rows of faces.

<p align="center">
  <img src="docs/images/knit.png" alt="A plan marked on a scan of a jug, and the 1,008 quads made from it" width="80%">
</p>

## Installation

You need [Rust](https://rustup.rs/), a current stable version.

```bash
cargo install --git https://github.com/inonego-ai/meshdesk
```

meshdesk is developed and used on Windows; other systems are untested. The graphics card is used through Vulkan, so on macOS the processor does all the calculating.

[Blender](https://www.blender.org/download/) 5.2 is optional. Only `.blend` files need it: `open` and `save` then run it in the background. It is found through the environment variable `MESHDESK_BLENDER`, on the `PATH`, or in its default install folder on Windows and macOS.

## Quick start

Tidy `retopo.obj`, a retopology made from the model `scan.glb`:

```bash
meshdesk open retopo.obj --source scan.glb --work w
meshdesk view --work w

meshdesk select all --around 0 --rings 999 --work w
meshdesk comb tidy --region all --work w
meshdesk view --region all --compare --work w

meshdesk check --work w
meshdesk save --out retopo_tidy.obj --work w
```

`view` prints the path of the image it drew. If you do not like what you see, run `meshdesk undo --work w`.

`all` selects everything connected to point 0. On a mesh with openings, tidy these first and name the points where lines are meant to turn, as [comb.md](references/comb.md) explains.

## Files

| File | Mesh to work on | Model it was made from (`--source`) |
|---|---|---|
| `.obj` | yes | yes |
| `.glb` | | yes |
| `.ply` | | yes |
| `.blend`, with Blender | yes | yes |

- An `.obj` keeps its quads, UVs, normals, groups and the names of its materials, and all other objects in it. It has no shape keys and vertex groups; use a `.blend` where these matter.
- Without a mesh to begin with, `meshdesk open --new Low --source scan.glb --work w` starts from an empty one, for `knit` to fill.
- In a `.blend` you name the objects: `meshdesk open model.blend --object Retopo --source Scan --work w`.
- Save other formats, such as `.fbx`, as `.obj` first.

## Use it with an AI agent

The repository is also a skill: [SKILL.md](SKILL.md) tells an agent when and how to use each command. Clone it into the skills folder of your agent and build it there. For Claude Code:

```bash
git clone https://github.com/inonego-ai/meshdesk "$HOME/.claude/skills/meshdesk"
cd "$HOME/.claude/skills/meshdesk"
cargo build --release
```

For Codex, use `$HOME/.agents/skills/meshdesk` instead.

## Commands

| Command | What it does |
|---|---|
| `open` | read a mesh, and the model it was made from, into a working folder |
| `view` | draw the mesh and print the path of the image |
| `select`, `list` | name parts of the mesh, and list them |
| `lock`, `unlock` | keep parts as they are, and free them again |
| `check` | count bad faces and joins, and find where mesh and source are apart |
| `comb check`, `comb tidy` | find and even out uneven edge flow |
| `mold mark`, `mold measure`, `mold move`, `mold fit` | name points, measure, reshape, fit onto another model |
| `knit plan`, `knit mark`, `knit fill` | make faces from a plan |
| `knit set`, `knit add` | give a part more or fewer rows, or add a row along a line |
| `undo` | take the last step back |
| `save` | write a new `.obj` or `.blend` |
| `stay` | keep the graphics card open, so that `comb tidy` starts sooner |

`meshdesk --help` lists all options, and `meshdesk comb --help`, `mold --help` and `knit --help` those of each section.

## Documentation

| Document | About |
|---|---|
| [SKILL.md](SKILL.md) | order of work, opening, selecting, viewing, saving |
| [comb.md](references/comb.md) | tidying the edge flow |
| [mold.md](references/mold.md) | reshaping, and fitting onto another model |
| [knit.md](references/knit.md) | making faces, and changing rows |

## Good to know

- meshdesk does not decide where edges go. You or your agent do, and judge the result from the images.
- `comb` cannot repair a broken layout, such as a pole in the middle of a line. Change the faces first.
- When only points moved, `save` keeps everything. When faces have changed, it says what could not go along: the normals of an `.obj`, or the shape keys and vertex groups of a `.blend`.

## License

[MIT](LICENSE)
