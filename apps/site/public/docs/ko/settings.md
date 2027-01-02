# 설정

[[⌘]][[,]], [[Ctrl]][[,]] 또는 왼쪽 패널 아래의 톱니바퀴 아이콘

## 일반

| 설정 | 기본값 | 설명 |
|---|---|---|
| 언어 | 시스템 설정 | 한국어, English |
| 창 복원 | 켬 | 마지막 프로젝트와 탭 복원 |
| 닫기 전에 확인 | 켬 | 작업 중인 세션을 닫기 전에 확인 |
| 자동 업데이트 | 켬 | 새 버전을 자동으로 확인하고 설치. 바로 확인하려면 **업데이트 확인** |
| 터미널 | 기본 셸, 하드웨어 가속 켬 | 셸, 하드웨어 가속 |

화면 배율은 [[⌘]][[=]] / [[⌘]][[-]], [[Ctrl]][[=]] / [[Ctrl]][[-]]로 조절하고 [[⌘]][[0]], [[Ctrl]][[0]]으로 초기화합니다. 기본값은 90%입니다.

## 에이전트

하니스별 설치 경로, 로그인 상태, 훅과 스킬 설치 상태

**실행 인자**에는 CLI 실행 옵션을 추가합니다. 새로 여는 세션부터 적용됩니다. 모델, 세션 ID, 작업 폴더처럼 Ergane가 관리하는 옵션은 무시됩니다.

## 모델

[오케스트레이션](https://ergane.work/docs/ko/orchestration.md)과 요약에서 모델을 선택할 때 사용하는 등급. 같은 모델도 하니스마다 다르게 설정 가능

## 컨텍스트

| 설정 | 키 | 기본값 |
|---|---|---|
| 요약 하니스 | `refine.policy` | `active` |
| 우선순위 | `refine.priorityOrder` | `agy`, `codex`, `claude`, `opencode`, `hermes` |
| 고정 하니스 | `refine.fixedCli` | `agy` |
| 요약 모델 | `refine.model` | `light` |
| 보관할 스냅샷 수 | `memory.maxArchiveSnapshots` | `15` (5~100) |
| 응답 저장 길이 | `turns.assistantDetail` | `compact` (5,000자) |

## 코드 그래프

[코드 그래프](https://ergane.work/docs/ko/graph.md) 켜기와 끄기. 설정 키는 `codeGraph.enabled`, 기본값은 켬

## 사용량

하니스별 요금제, 남은 사용량, 초기화까지 남은 시간. 왼쪽 패널 아래에서도 확인 가능(5분마다 갱신). OpenCode와 Hermes는 표시하지 않음

## 모양

새 세션 화면의 눈 내리기 효과, 창의 투명 효과와 투명도, 코드 그래프 스타일

| 설정 | 기본값 | 설명 |
|---|---|---|
| 고정폭 글꼴 | SF Mono(macOS), Cascadia Mono(Windows) | 터미널, 편집기, diff에 적용 |
| 터미널 | 12px, 줄 높이 1.1 | 글꼴 크기, 줄 높이 |
| 편집기 | 12px, 줄 높이 1.5 | 글꼴 크기, 줄 높이 |
| Markdown 미리보기 | 13px, 줄 높이 1.5 | 글꼴 크기, 줄 높이 |

## 진단

앱과 백그라운드 프로그램의 버전, 가동 시간, 로그 폴더, 웹 인스펙터 허용(기본값 끔)

## 설정 파일

에이전트와 컨텍스트 설정은 `~/ergane/settings.json`에 저장되고 VS Code 익스텐션과 함께 사용합니다.

```json
{
  "refine.policy": "priority",
  "refine.priorityOrder": ["agy", "codex", "claude", "opencode", "hermes"],
  "memory.maxArchiveSnapshots": 30
}
```
