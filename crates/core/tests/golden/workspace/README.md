# golden/workspace

`node scripts/golden/workspace.mjs`가 지금 TS 구현(`packages/core/dist`, `apps/extension/src/core/attachmentStore.ts`)으로 만든 정답이다. 먼저 `pnpm install --offline --frozen-lockfile && pnpm -r build`.

- 시각: `globalThis.Date`를 고정 시각을 돌려주는 하위 클래스로 바꿔 `Date.now()`와 `new Date()`를 함께 고정한다(`@sinonjs/fake-timers`는 저장소에 없다).
- 경로: `/golden/...`처럼 없는 고정 경로(canonical = 글자 그대로). 이어받기만 `/tmp` 실경로 아래 `agentbridge-golden-takeover/`에서 돈다.
- 가린 칸: `takeover.json`의 `<base>`는 `<baseDir>/<장면 이름>`, `folderMark`의 세 값은 `<dev>`·`<ino>`·`<birthtimeNs>`. UUID·pid는 입력으로 고정해 가릴 칸이 없다.
- `ids.json` — 폴더 이름 45개의 id와 다이제스트. 서리게이트가 잘린 이름은 U+FFFD로 적는다(파일 이름으로 쓸 때와 같다).
- `remotes.json`, `guard.json`, `attachments.json` — 프로젝트 키, 막힌 폴더, 첨부 이름. `guard.json`에서 홈 끝 슬래시(`/Users/golden/`)는 뺐다: TS는 그 입력을 막지 못하고 Rust는 막는다.
- `store-scene.json` — 세션 등록·고치기·지우기·메타 고치기 17단계마다의 workspace.json 글자.
- `rw-cases.json` — 읽고 고쳐 쓴 파일(모르는 칸·순서 보존, 옛 `sessions.json` 흡수).
- `collision.json` — 다이제스트 충돌 거절.
- `takeover.json` — 이어받기 장면 8개의 결과·워크스페이스 파일·트리.
- 후보 둘 장면의 후보 나열 순서는 로그용이라 시험이 정렬해서 비교한다.
