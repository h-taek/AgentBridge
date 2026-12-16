# install golden

생성기(scripts/golden)는 지웠다(이력 ed5627d). 이 정답은 동결본이다.

- 고정 시각: `1765843200000` (`2025-12-16T00:00:00.000Z`, Node 내장 fake timer로 `Date` 전체 고정)
- 고정 경로: `/fixed/home`, `/fixed/trees/*` 등 존재하지 않는 합성 절대 경로
- 가린 칸: 없음 (원자 쓰기 임시 파일 `<파일>.<pid>.<ms>.tmp`는 rename 뒤 남지 않는다)
- 파일 구성:
  - `pure.json`: TS `filterLaunchArgs`, `buildAgentBridgeInstructions`(메인·서브 × 목차 4조합 × 경로 2종), `renderOrchestrationSkillMarkdown`, `renderCleanupSkillMarkdown` 순수 출력
  - `fs_effects.json`: TS `trustWorkspace`, `trustFolder`, `installCodexHooks`(`config.toml` 5경우와 깨진 JSON 백업), `cleanupLegacyHooks`(남의 항목 보존과 빈 껍데기 삭제)가 디스크에 남긴 실제 파일 바이트
  - `spec_blocks.json`: `docs/spec/04_skills.md`와 `docs/spec/05_agent_instructions.md`에서 추출한 원문 코드 블록
- spec/03·04 변경으로 TS 0.12.2와 의도적으로 달라진 자리(이 항목들은 `spec_blocks.json` 및 명세 시험으로 대조):
  - 훅 커맨드: Electron + `agentbridge-memory.js` 대신 단일 바이너리 `if [ -x <CLI> ]; then <CLI> hook --agent <h> --event <e>; fi`(spec/03 10.1절)
  - `agentbridge-cli` 스킬: 단일 바이너리 `<run>` 및 `monitor` 명령·절 추가(spec/04 2절)
  - codex 허용 규칙: `~/.codex/rules/agentbridge.rules` 추가(spec/03 12.2절)
  - `uninstall`: claude `permissions.allow`, codex `config.toml` 마커 블록, codex 규칙 파일까지 제거(spec/03 12.2절)
- 묶음 B에서 추가된 TS 차이:
  - orchestration·cleanup 스킬은 TS 본문 끝에 spec/04의 버전 주석이 추가된다. `pure.json`은 TS 원본을 두고, `spec_blocks.json`은 갱신된 명세 원문을 담는다.
  - codex 관리 블록은 파일 앞(최상위 키가 있으면 그 뒤)에 둔다. `preserveUserSection`·`migrateLegacyMarker`의 TS 정답은 후미 배치를 기록하며, Rust 시험은 새 위치를 별도 기대값으로 확인한다. 이전 블록 안에 Codex가 쓴 사용자 테이블 복구도 Rust 단위 시험에서 확인한다.
