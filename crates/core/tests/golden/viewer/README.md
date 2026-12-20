# 뷰어 정답 (golden)

TS 뷰어 기준 정답이다. 생성기(scripts/golden)는 지웠다(이력 ed5627d). 이 정답은 동결본이다.

- `stamp.json`: 줄 도장 입력과 TS `stampLines` 출력.
- `resolve.json`: 요청 경로 판정(`resolveServePath`)과 내보낸 페이지 판정(`resolveServedPage`) 결과. `root`는 `/ws`.
- `serve.json`: 고정 트리(`files`, 바깥 폴더 `outside`, 심볼릭 링크 `links`)를 임시 폴더에 만든 뒤 서버에 보낸 요청과 응답.

가린 칸:
- 서버 출처 `http://127.0.0.1:<port>`는 `<origin>`으로 가린다. 본문의 `data-ab-origin`과 `viewer.open` 결과 출처가 여기에 든다. TS와 Rust 시험 모두 출처를 `http://127.0.0.1:0`으로 주고, 실제 서버 출처는 응답에서 가린다.
- 본문은 HTML 200 응답에서만 싣는다. 그 밖은 길이(`bodyBytes`)만 싣는다. 짚기 스크립트 본문은 `PICKER_JS`와 직접 비교하고, 길이(`bodyBytes`)는 현재 빌드 산출물 길이에 맞춘다(TS와 다른 곳은 아래 예외 참조).

빼 둔 케이스:
- Host 헤더가 없는 요청. Node HTTP 파서가 400으로 먼저 끊어 뷰어 판정과 무관하므로 정답에서 뺐다. Rust 쪽은 Host가 없으면 403인 것을 `viewer.rs`의 Host 판정 흐름으로만 본다.

## 예외 (TS와 다른 곳)

- `picker-js`의 `bodyBytes`: 짚기 스크립트(`packages/ui/src/picker`)가 부모 창·출처·mode·scroll 형태를 검사하도록 바뀌어 TS 산출물과 길이가 다르다. Rust 빌드는 격리 공간 방식의 메시지 통로·요소 ref·초점 메시지를 더한다. 배치 5 검토 지적.
