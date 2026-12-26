# VS Code 익스텐션

VS Code, Antigravity, Cursor에서 사용하는 Ergane

## 화면

| 위치 | 내용 |
|---|---|
| Sessions | 세션 목록과 사용량 |
| Context | 요약, 대화, 장기 메모리 |
| Board | 캐릭터 보드(오른쪽 보조 사이드바) |

세션은 편집기 탭으로 열리므로 IDE의 분할 보기를 그대로 사용할 수 있습니다.

## 세션 생성

Sessions 패널의 **+**나 편집기 오른쪽 위의 Ergane 아이콘을 클릭하고 하니스를 선택합니다. [[Shift]]를 누른 채 탐색기의 파일을 세션에 놓으면 경로가 입력됩니다.

## 명령

명령 팔레트에서 `Ergane` 검색

| 명령 | 동작 |
|---|---|
| Ergane: 하니스를 선택해 새 세션 열기 | 하니스를 선택해 새 세션 열기 |
| Ergane: 세션 선택 | 세션을 찾아 열기 |
| Ergane: 지금 컨텍스트 요약 | 컨텍스트를 바로 요약 |
| Ergane: 컨텍스트 초기화 | 컨텍스트 초기화. 장기 메모리는 유지 |
| Ergane: 보드 열기 | 캐릭터 보드 열기 |
| Ergane: HTML 뷰어로 열기 | 현재 HTML 파일을 뷰어로 열기 |
| Ergane: 설정 열기 | `~/ergane/settings.json` 열기 |

## 익스텐션 설정

| 설정 | 기본값 | 설명 |
|---|---|---|
| `ergane.board.cardSize` | `medium` | 보드 카드 크기. `small`, `medium`, `large` |
| `ergane.session.confirmClose` | `true` | 작업 중인 세션을 닫기 전에 확인 |

나머지 설정은 데스크톱 앱과 함께 쓰는 `~/ergane/settings.json`에 있습니다. 자세한 내용은 [설정](https://ergane.work/docs/ko/settings.md)을 참고하세요.
