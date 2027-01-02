# 설치

데스크톱 앱과 VS Code 익스텐션 설치 방법

## 요구 사항

- macOS 13.3 이상의 Apple Silicon Mac 또는 Windows 11 x64 PC
- 아래 CLI 중 하나 이상

| 하니스 | 명령 | 로그인 |
|---|---|---|
| Claude Code | `claude` | 처음 실행할 때 로그인 |
| Codex | `codex` | 처음 실행할 때 로그인 |
| Antigravity | `agy` | `agy /auth` |
| OpenCode 2 이상 | `opencode` | OpenCode에서 모델 제공사나 로컬 모델 연결 |
| Hermes | `hermes` | `hermes model`로 모델 제공사나 로컬 모델 연결 |

> note: CLI는 Ergane에 포함되지 않습니다. 먼저 설치한 뒤 터미널에서 실행해 로그인하세요.

## 데스크톱 앱

### macOS

터미널에서 실행:

```
curl -fsSL https://ergane.work/install.sh | sh
```

또는 직접 다운로드:

1. [GitHub Releases](https://github.com/h-taek/Ergane/releases)에서 `ergane-desktop-darwin-arm64-<버전>.dmg` 다운로드
2. 파일을 열어 Ergane 설치
3. Ergane 실행

### Windows

PowerShell에서 실행:

```
irm https://ergane.work/install.ps1 | iex
```

또는 [GitHub Releases](https://github.com/h-taek/Ergane/releases)에서 `ergane-desktop-windows-x64-<버전>-setup.exe`를 내려받아 설치합니다. Windows의 PC 보호 창이 표시되면 **추가 정보 > 실행**을 선택하세요.

새 버전은 자동으로 설치되며, 앱을 다시 시작하면 적용됩니다. 자동 업데이트는 **설정 > 일반**에서 끌 수 있습니다.

## VS Code 익스텐션

확장 보기에서 **Ergane**를 검색해 설치합니다. VS Code 1.106 이상, Antigravity, Cursor에서 사용할 수 있습니다.

- [Visual Studio Marketplace](https://marketplace.visualstudio.com/items?itemName=h-taek.ergane)
- [Open VSX](https://open-vsx.org/extension/h-taek/ergane)

자세한 사용법은 [VS Code 익스텐션](https://ergane.work/docs/ko/vscode.md)을 참고하세요.

## AgentBridge에서 전환

Ergane는 AgentBridge의 새 이름입니다. 처음 실행하면 세션, 대화 기록, 메모리, 설정을 `~/agentbridge`에서 `~/ergane`으로 이전합니다.

> note: AgentBridge가 실행 중이면 이전이 진행되지 않습니다. AgentBridge 익스텐션을 업데이트하거나 제거한 뒤 열려 있는 IDE 창을 모두 다시 불러오세요.
