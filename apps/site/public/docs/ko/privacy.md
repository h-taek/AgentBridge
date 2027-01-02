# 데이터와 개인정보

계정과 서버 없이 이 컴퓨터에 저장되는 작업 데이터

## 저장 위치

| 위치 | 내용 |
|---|---|
| `~/ergane/workspaces` | 프로젝트별 대화, 요약, 스냅샷, 코드 그래프 색인, 격리 워크트리 |
| `~/ergane/global` | 메모리 |
| `~/ergane/attachments` | 첨부 파일 |
| `~/ergane/settings.json` | 설정 |
| `~/Library/Application Support/com.h-taek.ergane`(macOS), `%APPDATA%\com.h-taek.ergane`(Windows) | 데스크톱 앱 설정과 창 상태 |

대화와 메모리는 암호화되지 않은 파일로 저장됩니다.

## 외부로 전송되는 데이터

| 대상 | 시점 |
|---|---|
| 각 CLI의 모델 제공사 | 세션, 서브에이전트, 요약을 실행할 때 |
| Anthropic, OpenAI, Google | 남은 사용량을 조회할 때 |
| GitHub | 앱 업데이트, GitHub 패널, Git 푸시 |
| llm-stats.com | 에이전트가 모델 점수를 가져올 때 |

> note: 다른 하니스가 컨텍스트나 메모리를 읽으면 그 내용은 해당 하니스의 모델 제공사로 전송됩니다.

## 자동으로 삭제되는 데이터

- 첨부 파일: 30일 뒤
- 세션의 터미널 출력 기록: 마지막 사용 7일 뒤(대화는 유지, 세션 재개 가능)
- 스냅샷: 보관 개수를 넘으면 오래된 것부터

## CLI 설정에 추가하는 항목

대화를 저장하고 에이전트가 `ergane` 명령을 사용할 수 있도록 각 CLI의 전역 설정에 훅과 스킬을 추가합니다. 프로젝트 폴더에는 파일을 추가하지 않습니다.

| 하니스 | 위치 |
|---|---|
| Claude Code | `~/.claude/settings.json`, `~/.claude/skills` |
| Codex | `~/.codex`, `~/.agents/skills` |
| Antigravity | `~/.gemini/config` |
| OpenCode | `~/.config/opencode/plugins`, `~/.config/opencode/skills` |
| Hermes | `~/.hermes/plugins/ergane`, `~/.hermes/skills`, `~/.hermes/config.yaml` (Windows는 `%LOCALAPPDATA%\hermes` 아래) |

## 완전 제거

1. Ergane 앱을 종료하고 열려 있는 IDE 창 모두 닫기
2. 터미널에서 `~/ergane/bin/ergane uninstall` 실행(Windows는 `~/ergane/bin/ergane.exe uninstall`). CLI 설정에 추가한 항목 제거
3. 앱과 익스텐션 삭제
4. 대화와 메모리까지 삭제하려면 `~/ergane` 폴더 삭제
