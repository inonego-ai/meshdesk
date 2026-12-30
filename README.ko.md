<p align="right">
  <a href="README.md">English</a> · <b>한국어</b> · <a href="README.ja.md">日本語</a> · <a href="README.zh-CN.md">简体中文</a>
</p>

<h1 align="center">meshdesk</h1>

<p align="center">
  <b>메쉬를 명령줄에서 한 단계씩 보고 고치는 도구</b><br>
  면 흐름을 다듬고, 이름 붙인 점으로 모양을 바꾸고, 스캔 위에 사각 면을 짭니다. 모든 단계는 비교하고 되돌릴 수 있습니다.
</p>

<p align="center">
  <a href="LICENSE"><img src="https://img.shields.io/badge/license-MIT-blue.svg" alt="라이선스: MIT"></a>
  <img src="https://img.shields.io/badge/version-0.1.0-6366f1.svg" alt="버전 0.1.0">
  <img src="https://img.shields.io/badge/rust-2024_edition-orange.svg?logo=rust" alt="Rust 2024 에디션">
  <img src="https://img.shields.io/badge/files-OBJ_%7C_GLB_%7C_PLY_%7C_.blend-0f766e.svg" alt="파일: OBJ, GLB, PLY, .blend">
  <a href="#ai-에이전트와-함께-쓰기"><img src="https://img.shields.io/badge/agent-skill-8A2BE2.svg" alt="에이전트 스킬"></a>
</p>

<p align="center">
  <img src="docs/images/comb.png" alt="왼쪽은 면이 고르지 않은 물병, 오른쪽은 같은 면을 다듬은 물병" width="80%">
</p>

## meshdesk란?

meshdesk는 `.obj`나 `.blend`의 메쉬를 작업 폴더로 엽니다. 모든 명령은 이 폴더에서 이루어지고, 원래 파일은 그대로 둔 채 `save`가 새 파일을 씁니다. 창이 없는 프로그램 하나라서 스크립트나 AI 에이전트로 쓰기 좋습니다.

- **눈으로 확인**: `view`가 메쉬를 점 번호와 함께 그리고, 바꾸기 전과 후를 나란히 보여 줍니다.
- **언제든 되돌리기**: 변경 하나가 `undo` 한 번입니다.
- **끝난 곳 지키기**: `select`로 부분에 이름을 붙이고 `lock`으로 잠그면 어떤 명령도 그곳을 움직이지 않습니다.
- **나쁜 면 찾기**: `check`가 눌리거나, 접히거나, 뒤집히거나, 서로 뚫고 지나가는 면을 알려 줍니다.
- **반쪽만 작업**: 좌우 대칭 메쉬를 알아보고 양쪽을 똑같이 유지합니다.

## 메쉬를 바꾸는 세 가지 방법

### comb: 면 흐름 다듬기

사각 면으로 된 메쉬의 점을 옮겨 선이 매끄럽게 이어지게 합니다. 점은 원본 모델의 표면 위에 머물고, 면은 늘거나 줄지 않습니다. 그래픽 카드가 있으면 그래픽 카드로, 없으면 CPU로 계산합니다. 맨 위 그림이 `comb tidy`를 한 번 돌린 결과입니다.

### mold: 이름 붙인 점으로 모양 바꾸기

이름 붙인 점을 옮기면 주변 표면이 따라옵니다. 완성된 토폴로지를 같은 종류의 다른 모델에 입힐 수도 있습니다.

<p align="center">
  <img src="docs/images/mold.png" alt="물병, 그리고 주둥이를 앞과 위로 당긴 같은 물병" width="80%">
</p>

### knit: 도안대로 사각 면 짜기

어떤 점과 선과 구역을 둘지 도안에 적고, 원본 모델을 그린 그림에 점을 찍습니다. knit이 구역을 사각 면으로 채웁니다. 빈틈을 메우거나 면의 줄을 늘리고 줄일 수도 있습니다.

<p align="center">
  <img src="docs/images/knit.png" alt="물병 스캔에 찍은 도안과, 그 도안으로 짠 사각 면 1,008개" width="80%">
</p>

## 설치

[Rust](https://rustup.rs/) 최신 안정 버전이 필요합니다.

```bash
cargo install --git https://github.com/inonego-ai/meshdesk
```

meshdesk는 Windows에서 개발하고 사용합니다. 다른 운영체제에서는 시험하지 않았습니다. 그래픽 카드는 Vulkan으로 쓰므로 macOS에서는 모두 CPU로 계산합니다.

[Blender](https://www.blender.org/download/) 5.2는 선택입니다. `.blend` 파일을 쓸 때만 필요하고, `open`과 `save`가 백그라운드로 실행합니다. 환경 변수 `MESHDESK_BLENDER`, `PATH`, Windows와 macOS의 기본 설치 폴더 순서로 찾습니다.

## 빠른 시작

`scan.glb` 모델로 만든 리토폴로지 `retopo.obj`를 다듬습니다.

```bash
meshdesk open retopo.obj --source scan.glb --work w
meshdesk view --work w

meshdesk select all --around 0 --rings 999 --work w
meshdesk comb tidy --region all --work w
meshdesk view --region all --compare --work w

meshdesk check --work w
meshdesk save --out retopo_tidy.obj --work w
```

`view`는 그린 그림의 경로를 출력합니다. 결과가 마음에 들지 않으면 `meshdesk undo --work w`를 실행하세요.

`all`은 0번 점과 이어진 모든 면을 고릅니다. 구멍이 있는 메쉬는 구멍부터 다듬고, 선이 꺾여야 하는 점을 알려 주세요. 방법은 [comb.md](references/comb.md)에 있습니다.

## 파일

| 파일 | 고칠 메쉬 | 메쉬의 원본 모델 (`--source`) |
|---|---|---|
| `.obj` | 가능 | 가능 |
| `.glb` | | 가능 |
| `.ply` | | 가능 |
| `.blend` (Blender 필요) | 가능 | 가능 |

- `.obj`는 사각 면, UV, 노멀, 그룹, 재질 이름과 그 안의 다른 오브젝트를 그대로 유지합니다. 셰이프 키와 버텍스 그룹은 담지 못하니, 이것이 필요하면 `.blend`를 쓰세요.
- 고칠 메쉬가 아직 없다면 `meshdesk open --new Low --source scan.glb --work w`로 빈 메쉬에서 시작해 `knit`으로 채웁니다.
- `.blend`는 오브젝트 이름을 적습니다: `meshdesk open model.blend --object Retopo --source Scan --work w`
- `.fbx` 같은 다른 형식은 먼저 `.obj`로 저장하세요.

## AI 에이전트와 함께 쓰기

이 저장소는 그대로 스킬이기도 합니다. [SKILL.md](SKILL.md)가 에이전트에게 각 명령을 언제 어떻게 쓰는지 알려 줍니다. 에이전트의 스킬 폴더에 클론하고 그 자리에서 빌드하세요. Claude Code에서는 이렇게 합니다.

```bash
git clone https://github.com/inonego-ai/meshdesk "$HOME/.claude/skills/meshdesk"
cd "$HOME/.claude/skills/meshdesk"
cargo build --release
```

Codex에서는 폴더를 `$HOME/.agents/skills/meshdesk`로 바꾸면 됩니다.

## 명령

| 명령 | 하는 일 |
|---|---|
| `open` | 메쉬와 그 원본 모델을 작업 폴더로 읽기 |
| `view` | 메쉬를 그리고 그림의 경로 출력 |
| `select`, `list` | 부분에 이름 붙이기, 이름 목록 보기 |
| `lock`, `unlock` | 부분을 그대로 유지하기, 다시 풀기 |
| `check` | 나쁜 면과 잘못 이어진 곳 세기, 메쉬와 원본이 떨어진 곳 찾기 |
| `comb check`, `comb tidy` | 고르지 않은 면 흐름 찾기, 고르게 하기 |
| `mold mark`, `mold measure`, `mold move`, `mold fit` | 점에 이름 붙이기, 재기, 모양 바꾸기, 다른 모델에 입히기 |
| `knit plan`, `knit mark`, `knit fill` | 도안대로 면 만들기 |
| `knit set`, `knit add` | 줄 수 바꾸기, 선을 따라 한 줄 넣기 |
| `undo` | 마지막 단계 되돌리기 |
| `save` | 새 `.obj`나 `.blend` 쓰기 |
| `stay` | 그래픽 카드를 켜 두어 `comb tidy`가 더 빨리 시작되게 하기 |

모든 옵션은 `meshdesk --help`로, 각 구역의 옵션은 `meshdesk comb --help`, `mold --help`, `knit --help`로 볼 수 있습니다.

## 문서

문서는 영어로 되어 있습니다.

| 문서 | 내용 |
|---|---|
| [SKILL.md](SKILL.md) | 작업 순서, 열기, 고르기, 보기, 저장 |
| [comb.md](references/comb.md) | 면 흐름 다듬기 |
| [mold.md](references/mold.md) | 모양 바꾸기, 다른 모델에 입히기 |
| [knit.md](references/knit.md) | 면 만들기, 줄 바꾸기 |

## 알아 둘 점

- 선이 어디로 가야 하는지는 meshdesk가 정하지 않습니다. 사용자나 에이전트가 정하고, 결과는 그림을 보고 판단합니다.
- 선 한가운데에 폴이 있는 것처럼 배치 자체가 잘못된 메쉬는 `comb`으로 고칠 수 없습니다. 면부터 바꾸세요.
- 점만 움직였다면 `save`는 모두 그대로 유지합니다. 면이 바뀌면 따라가지 못한 것을 알려 줍니다. `.obj`에서는 노멀이고, `.blend`에서는 셰이프 키와 버텍스 그룹입니다.

## 라이선스

[MIT](LICENSE)
