# git·서브 정답

TS 구현(`packages/core/dist/agent/*`)으로 만든 정답이다. 생성기(scripts/golden)는 지웠다(이력 ed5627d). 이 정답은 동결본이다. 시각·UUID·pid를 쓰지 않아 가린 칸이 없다.

| 파일 | TS 함수 | Rust 대조 시험 |
|---|---|---|
| `names.json`, `issue.json` | `BRIDGE_NAMES`, `issueBridgeName` | `subagents::names::tests::names_match_golden` |
| `preamble.json` | `buildIsolationPreamble` | `git::tests::preamble_matches_golden` |
| `receipts.json` | `renderReceipt` | `subagents::cleanup::tests::receipt_matches_golden` |
| `merge.json` | `renderMerge` | `git::tests::render_merge_matches_golden` |
| `truncate.json` | `truncatePatch` | `git::tests::truncate_matches_golden` |
| `round.json` | `planRoundCleanup` | `subagents::cleanup::tests::round_plan_matches_golden` |
