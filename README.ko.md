<h1 align="center">
  <img src="packages/assets/brand/logo.png" width="250" alt="Ergane 로고" /><br />
  Ergane
</h1>

<p align="center">
  <img alt="version 0.13.0" src="https://img.shields.io/badge/version-0.13.0-orange">
  <a href="LICENSE"><img alt="License: MIT" src="https://img.shields.io/badge/License-MIT-green.svg"></a>
  <img alt="macOS Apple Silicon" src="https://img.shields.io/badge/macOS-Apple%20Silicon-4493F8">
  <a href="https://ergane.work/?lang=ko"><img alt="Website: ergane.work" src="https://img.shields.io/badge/Website-ergane.work-2F4B8F.svg"></a>
</p>

<p align="center"><a href="README.md"><b>English</b></a></p>

<p align="center">
  Claude Code · Codex · Antigravity · OpenCode · Hermes를 단일 작업 공간에서 실행하고 작업 컨텍스트를 공유한다.<br />
  모델을 바꿔도 어디까지 작업했는지 다시 설명하지 않는다.
</p>

<p align="center">
  <a href="https://marketplace.visualstudio.com/items?itemName=h-taek.ergane"><b>Marketplace</b></a> ·
  <a href="https://open-vsx.org/extension/h-taek/ergane"><b>OpenVSX</b></a> ·
  <a href="https://github.com/h-taek/Ergane/releases"><b>Release</b></a>
</p>

<p align="center"><img src="packages/assets/readme/hero.ko.png" alt="Ergane 작업 화면" width="960" /></p>

## 개요

Claude Code, Codex, Antigravity, OpenCode, Hermes를 번갈아 사용하면 모델을 바꿀 때마다 작업 상황을 처음부터 다시 설명해야 한다. Ergane는 이 CLI들을 단일 작업 공간에 탭으로 띄우고 작업 기록을 공유한다. macOS 데스크톱 앱과 IDE 익스텐션에서 사용할 수 있다.

## 기능

세션과 기록, 메모리는 데스크톱 앱과 익스텐션이 함께 사용한다. (데스크톱 앱) 표시가 있는 기능은 데스크톱 앱에서만 된다.

<table>
<tr>
<td width="50%">
<h3>모델을 바꿔도 이어지는 컨텍스트</h3>
<p>요약과 대화 원문, 그리고 알려준 것을 담은 메모리가 한곳에 저장되고, 연결된 모든 에이전트가 함께 사용한다.</p>
</td>
<td width="50%"><img src="packages/assets/readme/feature-context.ko.gif" alt="모델을 바꿔 작업을 잇는 장면" /></td>
</tr>
<tr>
<td width="50%">
<h3>오케스트레이션</h3>
<p>계획을 맡기면 메인 에이전트가 작업을 나누고 서브에이전트마다 알맞은 모델을 고른다. 구현은 각자 격리된 git 워크트리에서 하고, 다른 모델의 검토를 거쳐 합친다.</p>
</td>
<td width="50%"><img src="packages/assets/readme/feature-subagents.ko.gif" alt="계획을 나눠 맡기고 검토를 거쳐 합치는 장면" /></td>
</tr>
<tr>
<td width="50%">
<h3>코드 그래프</h3>
<p>함수를 호출하는 곳과 바꾸면 영향받는 곳을 에이전트가 바로 찾는다. 데스크톱 앱에서는 파일과 함수의 관계를 그래프로도 본다.</p>
</td>
<td width="50%"><img src="packages/assets/readme/feature-graph.ko.gif" alt="코드 그래프에서 파일과 함수의 관계를 보는 장면" /></td>
</tr>
<tr>
<td width="50%">
<h3>캐릭터 보드</h3>
<p>모든 세션을 픽셀 캐릭터 카드로 한곳에 보인다. 캐릭터의 움직임으로 상태를 알 수 있고, 카드를 누르면 그 세션으로 간다.</p>
</td>
<td width="50%"><img src="packages/assets/readme/feature-board.ko.gif" alt="보드에 표시된 열린 창들의 세션 캐릭터 카드" /></td>
</tr>
<tr>
<td width="50%">
<h3>클릭으로 수정 요청</h3>
<p>에이전트가 만든 화면에서 요소를 클릭하고 메모를 붙여 세션으로 보낸다. 데스크톱 앱에서는 개발 중인 웹 화면에서도 된다.</p>
</td>
<td width="50%"><img src="packages/assets/readme/feature-viewer.ko.gif" alt="웹 화면에서 요소를 선택해 수정을 요청하는 장면" /></td>
</tr>
<tr>
<td width="50%">
<h3>SSH 원격 (데스크톱 앱)</h3>
<p>다른 Mac의 프로젝트를 내 프로젝트와 한 목록에서 연다. 연결이 끊겨도 세션은 그 Mac에서 계속 실행된다.</p>
</td>
<td width="50%"><img src="packages/assets/readme/feature-remote.ko.gif" alt="다른 Mac의 프로젝트를 여는 장면" /></td>
</tr>
</table>

### 그 외 기능

- 메모리 관리 — 메모리를 고정하면 새 세션이 해당 메모리부터 확인한다. "기억 정리해"라고 하거나 `ergane-memory-cleanup` 스킬을 실행하면 에이전트가 중복과 오래된 내용을 정리할 계획을 보이고, 승인한 것만 반영한다.
- 개발 도구 (데스크톱 앱) — 편집기와 diff, 터미널, Git·GitHub 패널, 웹 브라우저, 모바일 시뮬레이터 화면을 세션과 나란히 둔다.
- 에이전트의 브라우저 조작 (데스크톱 앱) — 에이전트가 브라우저 탭을 열어 읽고, 누르고, 입력한다. 브라우저 탭의 로그인 상태는 에이전트도 사용한다.
- 모니터 (데스크톱 앱) — 에이전트가 진행률이나 차트를 카드로 띄우고 계속 갱신한다.
- 남은 사용량 표시 — Claude Code·Codex·Antigravity의 남은 사용량과 초기화 시각을 보여 준다.
- 세션 복원 — IDE를 다시 열어도 각 CLI의 재개 기능으로 이전 세션이 이어진다. 같은 세션을 데스크톱 앱과 IDE에서 동시에 열 수 있다.
- 폴더 없는 세션 — 프로젝트 폴더를 고르지 않고 `~/ergane/scratchpad` 경로에 세션을 실행한다.
- 파일 경로 끌어다 놓기 — Shift를 누른 채 파일을 채팅 화면에 놓으면 경로가 `@경로`로 입력창에 들어간다. 탐색기의 파일과 편집기 탭, IDE 바깥의 파일 모두 된다.

## 설치

Apple Silicon Mac이 필요하다. 데스크톱 앱은 macOS 13.3 이상에서 실행된다.

### 지원 에이전트

사용자 환경에 설치된 CLI를 직접 실행한다. 다섯 가지 가운데 하나 이상이 필요하다.

[Claude Code](https://www.claude.com/product/claude-code) · [Codex](https://openai.com/codex) · [Antigravity](https://antigravity.google/product/antigravity-cli) · [OpenCode(2 이상)](https://opencode.ai) · [Hermes Agent](https://hermes-agent.nousresearch.com)

자체 서버나 별도 계정이 없다. 모델 비용은 기존에 사용하던 CLI 구독 범위 안에서만 발생한다. 권한 확인과 도구 승인, 세션 관리는 각 CLI의 방식을 따른다.

### 데스크톱 앱

- 터미널에서 설치

  ```sh
  curl -fsSL https://ergane.work/install.sh | sh
  ```

- 파일로 설치 — [Release](https://github.com/h-taek/Ergane/releases)에서 `ergane-desktop-darwin-arm64-<버전>.dmg`를 받아 설치한다.

### 익스텐션

- 확장 탭에서 설치 — VS Code, Cursor, Antigravity IDE의 확장 탭에서 'Ergane'를 검색해 설치한다. [Marketplace](https://marketplace.visualstudio.com/items?itemName=h-taek.ergane) · [OpenVSX](https://open-vsx.org/extension/h-taek/ergane)
- 파일로 설치 — [Release](https://github.com/h-taek/Ergane/releases)에서 `ergane-darwin-arm64-<버전>.vsix`를 받아 설치한다.

### 시작하기

- 데스크톱 앱 — 앱을 켜고 폴더와 에이전트, 모델을 고른 뒤 첫 지시를 보낸다.
- 익스텐션 — 활동 바의 Ergane 아이콘을 누르고, 세션 패널의 `+`에서 에이전트를 고른다.

## 동작 방식

<p align="center"><img src="packages/assets/readme/architecture.ko.png" alt="데스크톱 앱과 IDE 익스텐션이 core에 연결되고, core가 에이전트 하니스를 실행하며 대화와 메모리를 저장하는 구조" width="800" /></p>

### core 프로세스

Mac마다 하나만 실행되는 백그라운드 프로세스다. 설치된 에이전트 하니스를 터미널에서 그대로 실행하고, 대화와 메모리를 저장한다. 데스크톱 앱과 IDE 익스텐션은 core에 연결된 화면이라 같은 세션을 양쪽에서 함께 볼 수 있다. 화면을 모두 닫으면 실행 중인 세션과 함께 종료되고, 세션은 다음에 이어서 실행할 수 있다.

### ergane CLI

에이전트가 Ergane의 기능을 사용하는 명령이다. 사용법은 함께 설치되는 스킬에 들어 있다.

| 명령 | 하는 일 |
|---|---|
| `ergane context` | 지금까지의 작업 요약 확인 |
| `ergane turns` | 최근 대화 원문 확인 |
| `ergane memory` | 메모리 확인과 저장 |
| `ergane agent` | 서브에이전트 실행, 결과 확인, 변경 합치기 |
| `ergane graph` | 함수를 호출하는 곳과 영향받는 곳 찾기 |
| `ergane browser` | 브라우저 탭 조작 (데스크톱 앱) |

전체 명령과 설정은 [Docs](https://ergane.work/docs?lang=ko)에 있다.

## 데이터와 프라이버시

모든 데이터는 `~/ergane/` 아래에 프로젝트 폴더별로 나누어 저장한다. 저장소에는 Ergane 파일을 쓰지 않는다.

Ergane는 자체 서버를 운영하지 않는다. 사용자의 메시지는 인증된 CLI를 통해 각 CLI의 기존 백엔드(Anthropic · OpenAI · Google)로만 간다. OpenCode와 Hermes는 고른 모델의 공급자로 간다. 다른 CLI가 읽어 간 컨텍스트와 메모리는 그 CLI의 공급자에게도 전달된다. 백그라운드로 실행 중인 작업 요약도 같은 CLI가 처리하며, 결과는 사용자 기기에 저장한다.

이 밖에 남은 사용량 조회(Anthropic · OpenAI · Google), 앱 업데이트와 GitHub 패널·Git 푸시(GitHub), 에이전트의 모델 점수 조회(llm-stats.com) 때 외부와 통신한다. 분석과 원격 측정은 사용하지 않는다. 세션 기록과 턴 로그, 메모리, 터미널 재생 버퍼는 모두 로컬 파일로 남는다.

<details>
<summary>폴더 구조</summary>

```
~/ergane/
├── workspaces/<폴더명>-<해시>/
│   ├── workspace.json      ← 세션과 상태
│   ├── ir.json             ← 지금까지의 요약
│   ├── turns.jsonl         ← 대화 원문
│   ├── archive/            ← 이전 스냅샷
│   ├── sessions/<세션id>/  ← 탭별 재생 버퍼(7일 보관), 훅 신호
│   ├── orchestration/      ← 오케스트레이션 기록(계획마다 하나)
│   └── trees/<이름>/       ← 격리된 서브에이전트 워크트리
├── settings.json           ← 설정
├── logs/core.log           ← core 프로세스 로그
├── attachments/            ← 채팅에 붙여 넣은 파일
├── model-scores.json       ← 모델표(지수·가격·등급)
└── global/
    ├── profiles/default/   ← 전역 메모리 (목차: index.md)
    └── projects/<저장소>/  ← 프로젝트 메모리 (목차: index.md)
```

</details>

<details>
<summary>에이전트 설정에 추가되는 파일</summary>

각 에이전트의 전역 설정 파일에는 훅과 스킬 등록을 위한 전용 블록만 추가되며, 기존 설정은 건드리지 않는다. OpenCode에는 플러그인 파일을, Hermes에는 플러그인 폴더와 그것을 켜는 `config.yaml` 항목을 둔다. 스킬은 `ergane-cli`, `ergane-orchestration`, `ergane-memory-cleanup`, `ergane-guide` 넷이다.

```
~/.claude/settings.json              ~/.claude/skills/ergane-*/
~/.codex/hooks.json, config.toml     ~/.agents/skills/ergane-*/
~/.gemini/config/hooks.json          ~/.gemini/config/skills/ergane-*/
~/.config/opencode/plugins/ergane*   ~/.config/opencode/skills/ergane-*/
~/.hermes/plugins/ergane/   ~/.hermes/skills/ergane-*/   ~/.hermes/config.yaml
```

Codex에는 샌드박스 안의 Codex 세션이 Ergane 명령을 실행할 수 있게 하는 `~/.codex/rules/ergane.rules`도 생긴다. 훅과 스킬은 `ergane uninstall`로 제거할 수 있다.

</details>

## 라이선스

[MIT](LICENSE) © h-taek
