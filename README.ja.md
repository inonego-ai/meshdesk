<p align="right">
  <a href="README.md">English</a> · <a href="README.ko.md">한국어</a> · <b>日本語</b> · <a href="README.zh-CN.md">简体中文</a>
</p>

<h1 align="center">meshdesk</h1>

<p align="center">
  <b>メッシュをコマンドラインから一手ずつ確認し、編集するツール</b><br>
  エッジフローを整え、名前を付けた点で形を変え、スキャンの上に四角形の面を作ります。どの手順も比較でき、元に戻せます。
</p>

<p align="center">
  <a href="LICENSE"><img src="https://img.shields.io/badge/license-MIT-blue.svg" alt="ライセンス: MIT"></a>
  <img src="https://img.shields.io/badge/version-0.1.0-6366f1.svg" alt="バージョン 0.1.0">
  <img src="https://img.shields.io/badge/rust-2024_edition-orange.svg?logo=rust" alt="Rust 2024 エディション">
  <img src="https://img.shields.io/badge/files-OBJ_%7C_GLB_%7C_PLY_%7C_.blend-0f766e.svg" alt="ファイル: OBJ、GLB、PLY、.blend">
  <a href="#ai-エージェントで使う"><img src="https://img.shields.io/badge/agent-skill-8A2BE2.svg" alt="エージェントスキル"></a>
</p>

<p align="center">
  <img src="docs/images/comb.png" alt="左は面が不揃いな水差し、右は同じ面を整えた水差し" width="80%">
</p>

## meshdesk とは

meshdesk は `.obj` や `.blend` のメッシュを作業フォルダーに開きます。すべてのコマンドはこのフォルダーに対して動き、元のファイルはそのままで、`save` が新しいファイルを書き出します。ウィンドウのない単体のプログラムなので、スクリプトや AI エージェントからの利用に向いています。

- **目で確かめる**: `view` がメッシュを頂点番号付きで描き、変更前と変更後を並べて表示します。
- **いつでも戻せる**: 変更一つにつき `undo` 一回で戻ります。
- **仕上げた部分を守る**: `select` で名前を付けて `lock` すれば、どのコマンドもその部分を動かしません。
- **悪い面を見つける**: `check` がつぶれた面、折れた面、裏返った面、互いに突き抜けた面を知らせます。
- **片側だけの作業**: 左右対称のメッシュを見分け、両側を同じ形に保ちます。

## メッシュを変える三つの方法

### comb: エッジフローを整える

四角形メッシュの頂点を動かし、線が滑らかに流れるようにします。頂点は元のモデルの表面に留まり、面が増えたり減ったりすることはありません。計算はグラフィックカードがあればそこで、なければ CPU で行います。一番上の画像は `comb tidy` を一度実行した結果です。

### mold: 名前を付けた点で形を変える

名前を付けた点を動かすと、周りの表面がついてきます。完成したトポロジーを、同じ種類の別のモデルに合わせることもできます。

<p align="center">
  <img src="docs/images/mold.png" alt="水差しと、注ぎ口を前と上に引き出した同じ水差し" width="80%">
</p>

### knit: 設計図から四角形の面を作る

どんな点、線、領域を置くかを設計図に書き、元のモデルを描いた画像の上で点の位置を示します。knit が領域を四角形の面で埋めます。隙間をふさいだり、面の列を増減したりすることもできます。

<p align="center">
  <img src="docs/images/knit.png" alt="水差しのスキャンに印を付けた設計図と、そこから作った 1,008 枚の四角形の面" width="80%">
</p>

## インストール

[Rust](https://rustup.rs/) の最新安定版が必要です。

```bash
cargo install --git https://github.com/inonego-ai/meshdesk
```

meshdesk は Windows で開発し、使用しています。ほかの OS では動作を確認していません。グラフィックカードは Vulkan 経由で使うため、macOS ではすべて CPU で計算します。

[Blender](https://www.blender.org/download/) 5.2 は任意です。`.blend` ファイルを使うときだけ必要で、`open` と `save` がバックグラウンドで起動します。環境変数 `MESHDESK_BLENDER`、`PATH`、Windows と macOS の既定のインストール先の順に探します。

## クイックスタート

モデル `scan.glb` から作ったリトポロジー `retopo.obj` を整えます。

```bash
meshdesk open retopo.obj --source scan.glb --work w
meshdesk view --work w

meshdesk select all --around 0 --rings 999 --work w
meshdesk comb tidy --region all --work w
meshdesk view --region all --compare --work w

meshdesk check --work w
meshdesk save --out retopo_tidy.obj --work w
```

`view` は描いた画像のパスを表示します。結果が気に入らなければ `meshdesk undo --work w` を実行してください。

`all` は頂点 0 につながるすべての面を選びます。開口部のあるメッシュでは、先に開口部を整え、線が曲がるべき頂点を指定してください。方法は [comb.md](references/comb.md) にあります。

## ファイル

| ファイル | 編集するメッシュ | 元のモデル (`--source`) |
|---|---|---|
| `.obj` | 可 | 可 |
| `.glb` | | 可 |
| `.ply` | | 可 |
| `.blend` (Blender が必要) | 可 | 可 |

- `.obj` では、四角形の面、UV、法線、グループ、マテリアル名と、ファイル内のほかのオブジェクトをそのまま保ちます。シェイプキーと頂点グループは入れられないので、必要なときは `.blend` を使ってください。
- 編集するメッシュがまだなければ、`meshdesk open --new Low --source scan.glb --work w` で空のメッシュから始め、`knit` で面を作ります。
- `.blend` ではオブジェクト名を指定します: `meshdesk open model.blend --object Retopo --source Scan --work w`
- `.fbx` などほかの形式は、先に `.obj` で保存してください。

## AI エージェントで使う

このリポジトリはそのままスキルとしても使えます。[SKILL.md](SKILL.md) が、各コマンドをいつどう使うかをエージェントに伝えます。エージェントのスキルフォルダーにクローンし、その場でビルドしてください。Claude Code の場合:

```bash
git clone https://github.com/inonego-ai/meshdesk "$HOME/.claude/skills/meshdesk"
cd "$HOME/.claude/skills/meshdesk"
cargo build --release
```

Codex の場合は、フォルダーを `$HOME/.agents/skills/meshdesk` に置き換えてください。

## コマンド

| コマンド | 内容 |
|---|---|
| `open` | メッシュと元のモデルを作業フォルダーに読み込む |
| `view` | メッシュを描き、画像のパスを表示する |
| `select`、`list` | 部分に名前を付ける、名前の一覧を見る |
| `lock`、`unlock` | 部分をそのまま保つ、解除する |
| `check` | 悪い面とつながりを数え、メッシュと元のモデルが離れている場所を探す |
| `comb check`、`comb tidy` | 不揃いなエッジフローを見つける、整える |
| `mold mark`、`mold measure`、`mold move`、`mold fit` | 点に名前を付ける、測る、形を変える、別のモデルに合わせる |
| `knit plan`、`knit mark`、`knit fill` | 設計図から面を作る |
| `knit set`、`knit add` | 列の数を変える、線に沿って一列加える |
| `undo` | 直前の手順を元に戻す |
| `save` | 新しい `.obj` または `.blend` を書き出す |
| `stay` | グラフィックカードを開いたままにし、`comb tidy` の開始を早くする |

すべてのオプションは `meshdesk --help` で、各セクションのオプションは `meshdesk comb --help`、`mold --help`、`knit --help` で確認できます。

## ドキュメント

ドキュメントは英語です。

| ドキュメント | 内容 |
|---|---|
| [SKILL.md](SKILL.md) | 作業の順序、開く、選択、表示、保存 |
| [comb.md](references/comb.md) | エッジフローを整える |
| [mold.md](references/mold.md) | 形を変える、別のモデルに合わせる |
| [knit.md](references/knit.md) | 面を作る、列を変える |

## 知っておくこと

- エッジをどこに通すかは meshdesk では決まりません。利用者かエージェントが決め、結果は画像を見て判断します。
- 線の途中に極があるなど、配置そのものが崩れたメッシュは `comb` では直せません。先に面を変えてください。
- 頂点を動かしただけなら、`save` はすべてをそのまま残します。面が変わったときは、引き継げなかったものを知らせます。`.obj` では法線、`.blend` ではシェイプキーと頂点グループです。

## ライセンス

[MIT](LICENSE)
