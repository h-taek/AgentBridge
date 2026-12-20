//! 읽기·기억·진단 명령(`context`·`turns`·`memory …`·`status`). 분배는 `crate::cli_dispatch`가 한다.
//!
//! 출력 문구는 spec/02 4.3~4.5절이고 지금 TS(`agentCli/`)와 같다(예외는 `tests/golden/cli/README.md`).
//! 각 명령은 본문 렌더 함수(`render_*`)와 core를 부르는 얇은 처리기로 나뉜다.

pub mod args;
pub mod memory_cmd;
pub mod read;
pub mod screens;
pub mod status;

#[cfg(test)]
mod golden_tests;
#[cfg(test)]
pub(crate) mod tests;

use crate::registry::Registry;

pub fn register(r: &mut Registry) {
    r.cli_read("context", read::cmd_context);
    r.cli_read("turns", read::cmd_turns);
    r.cli_read("memory global", memory_cmd::cmd_global);
    r.cli_read("memory project", memory_cmd::cmd_project);
    // 읽은 기록(`memory-reads.jsonl`)은 읽기 전용 core에서는 남기지 않는다(`memory::read_for_cli`가 가른다).
    r.cli_read("memory read", memory_cmd::cmd_read);
    r.cli("memory add", memory_cmd::cmd_add);
    r.cli("memory update", memory_cmd::cmd_update);
    r.cli("memory delete", memory_cmd::cmd_delete);
    r.cli_read("status", status::cmd_status);
}
