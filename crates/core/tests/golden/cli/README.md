# golden/cli

`node scripts/golden/cli.mjs`가 지금 TS 구현(`packages/core/dist/agentCli`)으로 만든 정답이다. 먼저 `pnpm install --offline --frozen-lockfile && pnpm -r build`. pnpm을 못 쓰면 `AB_TS_ROOT`(이미 빌드된 메인 폴더)를 준다.

- `scenes.json` — 입력. 장면마다 임시 저장소(`agentbridge/` 아래 상대 경로 → 파일 내용). `workspaces/ws-golden/` 의 `workspace.json`·`ir.json`·`turns.jsonl`·`archive/` 스냅샷과 기억 폴더(`global/…`)다. 프로젝트 기억 폴더 이름(`projectKey`)은 TS가 정한 값이고 Rust 시험이 같은 키를 내는지 따로 본다.
- `expected.json` — 출력. 장면 × 명령(`argv`)마다 표준 출력(끝 개행 포함)·표준 오류·종료 코드, 장면 끝의 `memory-reads.jsonl`.
- 시각: `globalThis.Date`를 고정 시각(`2026-01-02T03:04:05.000Z`, `fixedAt`)을 돌려주는 하위 클래스로 바꿔 `Date.now()`와 `new Date()`를 함께 고정한다. 읽기 기록의 `at`이 이 값이다. Rust의 `memory read`는 실제 시각을 쓰므로 시험이 `at`만 빼고 줄을 대조하고(`read_commands_match_ts_golden`), 시각을 고정해 쓰는 함수(`store::append_read_log`)의 바이트를 따로 대조한다(`read_log_line_bytes_match_ts_with_fixed_time`).
- 가린 칸 없음. UUID·pid는 출력에 나오지 않는다.
- 장면: `full`(요약 + 압축 뒤 턴 3개 + 스냅샷 턴 4개 + 기억), `no-pending`(빈 절 문구), `empty`, `snapshot-only`, `no-project-side`(프로젝트 기억 자리를 정하지 못함).
- 기억 이름은 코드 포인트 순과 TS `localeCompare` 순이 같게 나오는 것만 쓴다(기억 golden과 같은 규칙).

## 예외 (TS와 다른 곳)

| 장면 · 명령 | TS | Rust | 근거 |
|---|---|---|---|
| `snapshot-only` · `context` | `저장된 작업 상태가 없다. 아직 압축된 맥락이 쌓이지 않았다.` | 최신 스냅샷의 요약을 같은 형식으로 낸다 | 작업 지시 '`context`의 IR은 `compaction::get_context`(irSource 포함)로', spec/03 5.3절 `context.get`('IR이 없으면 최신 스냅샷의 IR') |

| 모든 장면 · `turns --last`(값 없음) | `agentbridge: --last에는 1 이상의 정수가 온다` | `agentbridge: --last에 값이 없다` | spec/02 4.1절 '값이 필요한 옵션에 값이 없거나 다음이 `--`로 시작하면 `<옵션>에 값이 없다`' |

이 표의 명령은 `expected.json`에 TS 값이 그대로 있고, 시험(`golden_tests::exception`)이 Rust의 출력이 표의 Rust 칸을 만족하는지 따로 본다.

## golden에 넣지 않은 것 (spec이 새로 정했거나 TS에 없는 것)

- `status` — spec/02 4.5절이 항목을 새로 정했다(core 줄, 허용 규칙 절; TS의 `### 호스트` 왕복 절·런타임·훅 헬퍼 줄은 없다). 경로·pid가 실행 환경 값이라 Rust 시험(`cli::tests::status_lists_every_section_for_all_three_harnesses`)이 구조로 본다.
- `memory add|update|delete` — 문구·검사는 기억 모듈 golden(`golden/memory`)이 TS와 대조했고, 이 작업은 인자 전달과 종료 코드만 Rust 시험으로 본다. `--scope`가 없을 때의 문구는 spec/02 4.4절이 새로 정했다.
- `monitor`·`search.query` — TS 구현이 없다(spec/02 6.4·6.9절이 새로 정했다).
