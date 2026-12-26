# 설정

[[⌘]][[,]] 또는 왼쪽 패널 아래의 톱니바퀴 아이콘

## 일반

| 설정 | 기본값 | 설명 |
|---|---|---|
| 언어 | 시스템 설정 | 한국어, English |
| 창 복원 | 켬 | 마지막 프로젝트와 탭 복원 |
| 닫기 전에 확인 | 켬 | 작업 중인 세션을 닫기 전에 확인 |
| 고정폭 글꼴 | SF Mono | 터미널, 편집기, diff에 적용 |
| 터미널 | 12px, 줄 높이 1.1 | 셸, 글꼴 크기, 줄 높이, 하드웨어 가속 |
| 편집기 | 12px, 줄 높이 1.5 | 글꼴 크기, 줄 높이 |

화면 배율은 [[⌘]][[=]], [[⌘]][[-]]로 조절하고 [[⌘]][[0]]으로 초기화합니다. 기본값은 90%입니다.

## 에이전트

하니스별 설치 경로, 로그인 상태, 훅과 스킬 설치 상태

**실행 인자**에는 CLI 실행 옵션을 추가합니다. 새로 여는 세션부터 적용됩니다. 모델, 세션 ID, 작업 폴더처럼 Ergane가 관리하는 옵션은 무시됩니다.

## 모델

[오케스트레이션](https://ergane.work/docs/ko/orchestration.md)에서 모델을 선택할 때 사용하는 모델별 등급

## 컨텍스트

| 설정 | 키 | 기본값 |
|---|---|---|
| 요약 하니스 | `refine.policy` | `active` |
| 우선순위 | `refine.priorityOrder` | `agy`, `codex`, `claude` |
| 고정 하니스 | `refine.fixedCli` | `agy` |
| 보관할 스냅샷 수 | `memory.maxArchiveSnapshots` | `15` (5~100) |
| 응답 저장 길이 | `turns.assistantDetail` | `compact` (5,000자) |

## 사용량

하니스별 요금제, 남은 사용량, 초기화까지 남은 시간. 왼쪽 패널 아래에서도 확인 가능(5분마다 갱신)

## 모양

새 세션 화면의 눈 내리기 효과, 창의 투명 효과와 투명도

## 설정 파일

에이전트와 컨텍스트 설정은 `~/ergane/settings.json`에 저장되고 VS Code 익스텐션과 함께 사용합니다.

```json
{
  "refine.policy": "priority",
  "refine.priorityOrder": ["agy", "codex", "claude"],
  "memory.maxArchiveSnapshots": 30
}
```
