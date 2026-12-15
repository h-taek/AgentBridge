# golden/workspace

`node scripts/golden/workspace.mjs`(pnpm을 못 쓰면 `AB_TS_ROOT=<이미 빌드된 폴더>`)가 지금 TS 구현(`packages/core/dist`, `apps/extension/src/core/attachmentStore.ts`)으로 만든 정답이다. 먼저 `pnpm install --offline --frozen-lockfile && pnpm -r build`.

- 시각: `globalThis.Date`를 고정 시각을 돌려주는 하위 클래스로 바꿔 `Date.now()`와 `new Date()`를 함께 고정한다(`@sinonjs/fake-timers`는 저장소에 없다).
- 경로: `/golden/...`처럼 없는 고정 경로(canonical = 글자 그대로). 이어받기만 실행마다 새 `/tmp` 실경로 임시 폴더에서 돈다.
- 가린 칸: `takeover.json`의 `<base>`는 장면 폴더, `<id:old|new|other>`는 그 폴더의 워크스페이스 id, `<key:...>`는 프로젝트 기억 키(경로로 정해져 실행마다 다르다), `folderMark`의 세 값은 `<dev>`·`<ino>`·`<birthtimeNs>`. 목록(`tree`·`projects`·후보)은 바꾼 뒤 정렬하고 `workspaceJsons`는 키 순으로 적는다. UUID·pid는 입력으로 고정해 가릴 칸이 없다.
- `ids.json` — 폴더 이름 45개의 id와 다이제스트. 서리게이트가 잘린 이름은 U+FFFD로 적는다(파일 이름으로 쓸 때와 같다).
- `remotes.json`(한글로 끝나는 origin 포함), `guard.json`, `attachments.json` — 프로젝트 키, 막힌 폴더, 첨부 이름. `guard.json`에서 홈 끝 슬래시(`/Users/golden/`)는 뺐다: TS는 그 입력을 막지 못하고 Rust는 막는다.
- `store-scene.json` — 세션 등록·고치기·지우기·메타 고치기 17단계마다의 workspace.json 글자.
- `rw-cases.json` — 읽고 고쳐 쓴 파일(모르는 칸·순서 보존, 옛 `sessions.json` 흡수).
- `collision.json` — 다이제스트 충돌 거절.
- `takeover.json` — 이어받기 장면 8개의 결과·워크스페이스 파일·트리.
