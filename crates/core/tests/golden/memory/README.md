# golden/memory

`node scripts/golden/memory.mjs`가 지금 TS 구현(`packages/core/dist`)으로 만든 정답이다. 먼저 `pnpm install --offline --frozen-lockfile && pnpm -r build`.

- 시각: `globalThis.Date`를 고정 시각(`2026-01-02T03:04:05.000Z`)을 돌려주는 하위 클래스로 바꿔 `Date.now()`와 `new Date()`를 함께 고정한다(`@sinonjs/fake-timers`는 저장소에 없다). 백업 폴더 이름은 지역 시각이라 스크립트가 `TZ=UTC`로 돈다(`migrate-20260102-030405`).
- 경로: 장면은 임시 폴더에서 돌고 기억 폴더(`global/`) 아래 상대 경로로 적는다. `workspaces.json`의 저장소 경로는 `<base>`로 가렸다. UUID·pid는 결과에 남지 않는다.
- 목차 정렬: spec/02 3.4절은 절 안을 `name`의 코드 포인트 순으로 정했다. TS는 `localeCompare`(기본 로케일)라 두 순서가 같게 나오는 이름만 고정 사례로 썼다. 갈리는 `émile`, `ñandu`, `日本語-メモ`는 넣지 않았고 Rust 단위 시험(`format::tests::index_sorts_names_by_code_point`)이 따로 본다. 스크립트는 기본 로케일이 en-US가 아니면 `LC_ALL=en_US.UTF-8`로 자기를 다시 띄우고, 남은 목차가 코드 포인트 순인지 확인한다.
- TS 산출물: `AB_TS_ROOT`(이미 빌드된 메인 폴더)를 주면 그 `packages/core/dist`를 읽는다. 출력은 스크립트가 있는 저장소에 쓴다.
- `--scope`가 없을 때의 거절 문구는 spec/02 4.4절이 새로 정했다(TS 문구와 다르다). 그래서 `validate.json`에 그 경우를 넣지 않았다.
- `parse.json` — 기억 파일 머리말 읽기(BOM·CRLF·닫는 줄·줄 끝 글자·metadata 밖 칸).
- `validate.json` — 쓰기 인자 검사의 거절 문구와 다듬은 값(UTF-16 길이 경계, JS `trim`).
- `store-scene.json` — 기억 31개를 쓰고·거절하고·고정하고·고치고·지운 60단계. 단계마다 결과 문구(또는 거절 문구)와 두 목차, 마지막에 `global/` 아래 전부.
- `workspaces.json` — `workspaces.json` 기록 장면 9개(처음, 같은 경로, 사라진 경로, 클론 둘, 깨진 파일, 모양이 다른 파일).
- `migrate-scene.json` — 옛 형식 폴더 이전의 입력·결과·백업 폴더·`global/` 아래 전부, 두 번째 실행 결과.
