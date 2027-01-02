# ergane 명령

에이전트가 Ergane의 기능을 사용할 때 실행하는 명령

> note: Ergane에서 연 세션에서만 동작합니다. 직접 실행하려면 전체 경로를 사용하세요(macOS: `~/ergane/bin/ergane`, Windows: `~/ergane/bin/ergane.exe`).

## 컨텍스트와 메모리

| 명령 | 동작 |
|---|---|
| `ergane context` | 프로젝트 요약 읽기 |
| `ergane turns --last <N>` | 최근 대화 원문 읽기. 기본 3턴 |
| `ergane memory global` | 전역 메모리 목록 |
| `ergane memory project` | 프로젝트 메모리 목록 |
| `ergane memory read <이름>` | 메모리 본문 읽기 |
| `ergane memory add` | 메모리 저장 |
| `ergane memory update <이름>` | 메모리 수정 |
| `ergane memory delete <이름>` | 메모리 삭제 |

## 서브에이전트

| 명령 | 동작 |
|---|---|
| `ergane agent models` | 모델, 등급, 남은 사용량 확인 |
| `ergane agent start` | 서브에이전트 실행 |
| `ergane agent list` | 목록과 상태 |
| `ergane agent check --wait` | 서브에이전트가 완료되거나 실패할 때까지 대기 |
| `ergane agent read <이름>` | 대화 기록 읽기 |
| `ergane agent diff <이름>` | 변경 사항 보기 |
| `ergane agent send <이름>` | 추가 지시. 종료한 서브에이전트는 다시 열고 전달 |
| `ergane agent merge <이름>` | 변경 사항 병합 |
| `ergane agent stop <이름>` | 종료. 기록과 워크트리는 유지 |
| `ergane agent close <이름>` | 종료하고 기록, 워크트리, 브랜치 삭제 |

`agent start`의 주요 옵션입니다.

| 옵션 | 설명 |
|---|---|
| `--title`, `--prompt` | 제목과 프롬프트. 필수 |
| `--harness` | `claude`(기본값), `codex`, `agy`, `opencode`, `hermes`. 쉼표로 여러 개 지정 |
| `--model`, `--effort` | 모델과 추론 강도 |
| `--isolate` | 격리 워크트리에서 실행 |

## 코드 그래프

`<대상>`은 파일 경로, 함수 이름, `<파일 경로>:<함수 이름>` 중 하나입니다.

| 명령 | 동작 |
|---|---|
| `ergane graph query <낱말>` | 이름으로 파일과 함수 찾기 |
| `ergane graph node <대상>` | 위치와 바로 이어진 관계 |
| `ergane graph callers <대상>` | 대상을 호출하는 곳 |
| `ergane graph callees <대상>` | 대상이 호출하는 것 |
| `ergane graph impact <대상>` | 대상을 바꾸면 영향받는 곳 |
| `ergane graph explore <대상> <대상>` | 대상 사이의 호출 경로 |
| `ergane graph files [<폴더>]` | 색인된 파일 목록 |
| `ergane graph affected <파일>` | 파일 변경에 영향받는 테스트 |

## 데스크톱 앱 전용

| 명령 | 동작 |
|---|---|
| `ergane browser <동작>` | 브라우저 탭 열기, 읽기, 조작 |
| `ergane monitor set` / `watch` | 모니터 카드 추가와 자동 갱신 |

## 진단과 제거

| 명령 | 동작 |
|---|---|
| `ergane status` | 훅, 스킬, 연결 상태 확인 |
| `ergane uninstall` | CLI 설정에 추가한 항목 제거 |
