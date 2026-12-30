<p align="right">
  <a href="README.md">English</a> · <a href="README.ko.md">한국어</a> · <a href="README.ja.md">日本語</a> · <b>简体中文</b>
</p>

<h1 align="center">meshdesk</h1>

<p align="center">
  <b>在命令行中逐步查看和修改网格的工具</b><br>
  整理布线走向，用命名点调整形状，在扫描模型上生成四边面。每一步都可以对比，也可以撤销。
</p>

<p align="center">
  <a href="LICENSE"><img src="https://img.shields.io/badge/license-MIT-blue.svg" alt="许可证：MIT"></a>
  <img src="https://img.shields.io/badge/version-0.1.0-6366f1.svg" alt="版本 0.1.0">
  <img src="https://img.shields.io/badge/rust-2024_edition-orange.svg?logo=rust" alt="Rust 2024 版次">
  <img src="https://img.shields.io/badge/files-OBJ_%7C_GLB_%7C_PLY_%7C_.blend-0f766e.svg" alt="文件：OBJ、GLB、PLY、.blend">
  <a href="#配合-ai-智能体使用"><img src="https://img.shields.io/badge/agent-skill-8A2BE2.svg" alt="智能体技能"></a>
</p>

<p align="center">
  <img src="docs/images/comb.png" alt="左边是布线凌乱的水壶，右边是整理后的同一组四边面" width="80%">
</p>

## meshdesk 是什么？

meshdesk 把 `.obj` 或 `.blend` 中的网格打开到一个工作文件夹。所有命令都在这个文件夹上运行，原文件保持不变，由 `save` 写出新文件。它是一个没有窗口的独立程序，因此适合脚本和 AI 智能体使用。

- **看得见每一步**：`view` 绘制带顶点编号的网格，并把修改前后并排显示。
- **随时撤销**：每次修改对应一次 `undo`。
- **保护完成的部分**：用 `select` 给部分命名，再用 `lock` 锁定，任何命令都不会移动它。
- **找出坏面**：`check` 会列出被压扁、折叠、翻转或互相穿插的面。
- **只做一半**：自动识别对称网格，并让两侧保持一致。

## 修改网格的三种方式

### comb：整理布线

移动四边面网格的顶点，让线条流畅，同时让顶点留在源模型的表面上。它不会增加或删除面。有显卡时用显卡计算，没有时用 CPU 计算。最上方的图片就是运行一次 `comb tidy` 的结果。

### mold：用命名点调整形状

移动一个命名点，周围的表面会随之移动。它还可以把做好的拓扑贴合到同类的另一个模型上。

<p align="center">
  <img src="docs/images/mold.png" alt="一个水壶，以及壶嘴向前上方拉出后的同一个水壶" width="80%">
</p>

### knit：按图样生成四边面

在图样中写下需要哪些点、线和区域，再在源模型的图片上标出这些点，knit 就会用四边面填满各个区域。它还可以补上缺口，以及增加或减少面的行数。

<p align="center">
  <img src="docs/images/knit.png" alt="标在水壶扫描模型上的图样，以及由此生成的 1,008 个四边面" width="80%">
</p>

## 安装

需要 [Rust](https://rustup.rs/) 最新稳定版。

```bash
cargo install --git https://github.com/inonego-ai/meshdesk
```

meshdesk 在 Windows 上开发和使用，尚未在其他系统上测试。显卡通过 Vulkan 使用，因此在 macOS 上全部由 CPU 计算。

[Blender](https://www.blender.org/download/) 5.2 是可选的。只有使用 `.blend` 文件时才需要，由 `open` 和 `save` 在后台运行。程序依次通过环境变量 `MESHDESK_BLENDER`、`PATH`，以及 Windows 和 macOS 的默认安装文件夹查找它。

## 快速开始

整理由模型 `scan.glb` 制作的重拓扑网格 `retopo.obj`：

```bash
meshdesk open retopo.obj --source scan.glb --work w
meshdesk view --work w

meshdesk select all --around 0 --rings 999 --work w
meshdesk comb tidy --region all --work w
meshdesk view --region all --compare --work w

meshdesk check --work w
meshdesk save --out retopo_tidy.obj --work w
```

`view` 会输出所绘图片的路径。如果对结果不满意，请运行 `meshdesk undo --work w`。

`all` 会选中与 0 号顶点相连的所有面。如果网格有开口，请先整理开口，并指定线条应当转折的顶点，方法见 [comb.md](references/comb.md)。

## 文件

| 文件 | 要修改的网格 | 源模型（`--source`） |
|---|---|---|
| `.obj` | 可以 | 可以 |
| `.glb` | | 可以 |
| `.ply` | | 可以 |
| `.blend`（需要 Blender） | 可以 | 可以 |

- `.obj` 会保留四边形面、UV、法线、组、材质名称以及文件中的其他对象。它不能保存形态键和顶点组，需要这些时请使用 `.blend`。
- 如果还没有要修改的网格，可以用 `meshdesk open --new Low --source scan.glb --work w` 从空网格开始，再用 `knit` 生成面。
- 使用 `.blend` 时要写出对象名称：`meshdesk open model.blend --object Retopo --source Scan --work w`
- `.fbx` 等其他格式请先另存为 `.obj`。

## 配合 AI 智能体使用

这个仓库本身也是一个技能：[SKILL.md](SKILL.md) 会告诉智能体何时以及如何使用每个命令。把它克隆到智能体的技能文件夹，并在那里构建。以 Claude Code 为例：

```bash
git clone https://github.com/inonego-ai/meshdesk "$HOME/.claude/skills/meshdesk"
cd "$HOME/.claude/skills/meshdesk"
cargo build --release
```

使用 Codex 时，请把文件夹换成 `$HOME/.agents/skills/meshdesk`。

## 命令

| 命令 | 作用 |
|---|---|
| `open` | 把网格及其源模型读入工作文件夹 |
| `view` | 绘制网格并输出图片路径 |
| `select`、`list` | 给网格的部分命名，列出名称 |
| `lock`、`unlock` | 保持某些部分不变，解除锁定 |
| `check` | 统计坏面和错误的连接，找出网格与源模型分离的位置 |
| `comb check`、`comb tidy` | 找出并整理不均匀的布线 |
| `mold mark`、`mold measure`、`mold move`、`mold fit` | 给点命名，测量，调整形状，贴合到另一个模型 |
| `knit plan`、`knit mark`、`knit fill` | 按图样生成面 |
| `knit set`、`knit add` | 改变行数，沿一条线增加一行 |
| `undo` | 撤销上一步 |
| `save` | 写出新的 `.obj` 或 `.blend` |
| `stay` | 让显卡保持打开，使 `comb tidy` 更快开始 |

`meshdesk --help` 列出所有选项，`meshdesk comb --help`、`mold --help` 和 `knit --help` 列出各部分的选项。

## 文档

文档为英文。

| 文档 | 内容 |
|---|---|
| [SKILL.md](SKILL.md) | 工作顺序、打开、选择、查看、保存 |
| [comb.md](references/comb.md) | 整理布线 |
| [mold.md](references/mold.md) | 调整形状，贴合到另一个模型 |
| [knit.md](references/knit.md) | 生成面，改变行数 |

## 须知

- meshdesk 不决定布线该往哪里走。这由你或你的智能体决定，结果要看图片判断。
- 如果布局本身有问题，例如极点落在线条中间，`comb` 无法修复。请先修改面。
- 如果只移动了顶点，`save` 会保留所有内容。面发生变化时，它会提示哪些内容无法保留：`.obj` 是法线，`.blend` 是形态键和顶点组。

## 许可证

[MIT](LICENSE)
