# transcript 정답

TS(`packages/core/dist`)의 transcript 리더·`CaptureSession`으로 만든 정답이다. 생성기(scripts/golden)는 지웠다(이력 ed5627d). 이 정답은 동결본이다. 입력은 `apps/extension/test/fixtures/transcript/*.jsonl`이고, 대조는 `crates/core/src/transcript/golden_tests.rs`가 한다.

파일마다 칸:

- `whole` — 한 번에 읽기. 입력(`fixture`, 본문 자리 `content`·`text`·`output`·`arguments`의 문자열을 `stretch`번 되풀이한 `stretched`) × 상세도(`full`·`compact`·`minimal`) × 완료 신호(`turnClosed`). 결과 `turns`·`carry`·`consumed`와 세션 끝 기록 `finalized`
- `split` — `at`번째 레코드에서 끊어 앞을 읽고 그 `carry`로 뒤를 읽은 결과(`first`·`second`), 상세도 `compact`
- `ticks` — 증분 읽기. 줄을 하나씩 더하며 다음 줄의 앞 절반(UTF-16 단위, 개행 없음)까지 쓰고 읽은 뒤의 `turns.jsonl`·`.transcriptCursors.json` 내용(없으면 `null`). 마지막에 세션 끝 기록 뒤의 `turns.jsonl`(`finalizedTurns`)

고정 값: 워크스페이스 id `w1`, 세션 id `s1`, 시각은 `2026-01-02T03:04:05.000Z`로 고정(출력에 실리지 않는다).

가린 칸: 없다(리더 출력에 UUID·pid·시각이 없다).

적지 않은 것: 세션 끝 기록 뒤의 cursor. TS는 꼬리 앞에 두고 Rust는 읽은 끝으로 옮긴다(spec/03 8.1절: cursor는 확정된 턴의 끝에).
