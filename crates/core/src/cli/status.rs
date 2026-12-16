//! `status` — 어디에 무엇이 깔려 있는지와 배선 자가 진단(spec/02 4.5절).
//!
//! CLI가 core에 요청을 보내 답을 받았다는 사실이 호스트 왕복 확인이다. 그래서 TS의 `### 호스트` 절은 두지 않고, 대신 core
//! 줄(버전·pid·붙은 화면 수)을 싣는다.

use crate::core::Core;
use crate::protocol::{CliRunResult, InstallItem, InstallStatusResult};
use crate::registry::CliCtx;

fn items(out: &mut Vec<String>, list: &[InstallItem], with_version: bool) {
    for i in list {
        let state = match (i.installed, with_version) {
            (false, _) => "안 깔림".to_owned(),
            (true, true) => format!("깔림 {}", i.version.as_deref().unwrap_or("알 수 없음")),
            (true, false) => "깔림".to_owned(),
        };
        out.push(format!("- {:<7}{}  {state}", i.harness.as_str(), i.path));
    }
}

/// 본문. `core_line`은 core의 버전·pid·화면 수.
pub fn render_status(ws_dir: &str, core_line: &str, st: &InstallStatusResult) -> String {
    let mut lines = vec![
        "## AgentBridge 배선".to_owned(),
        String::new(),
        format!("워크스페이스  {ws_dir}"),
        format!(
            "CLI           {}  {}",
            st.cli_path,
            st.cli_version.as_deref().unwrap_or("없음")
        ),
        format!("core          {core_line}"),
        String::new(),
        "### 훅".into(),
    ];
    items(&mut lines, &st.hooks, false);
    lines.push(String::new());
    lines.push("### 스킬".into());
    items(&mut lines, &st.skills, true);
    lines.push(String::new());
    lines.push("### 허용 규칙".into());
    items(&mut lines, &st.allow_rules, false);
    lines.join("\n")
}

pub fn core_line(core: &Core) -> String {
    format!(
        "{}  pid {}  붙은 화면 {}개",
        core.version(),
        std::process::id(),
        core.host_count()
    )
}

pub(crate) async fn cmd_status(ctx: CliCtx, _args: Vec<String>) -> CliRunResult {
    match crate::install::status_snapshot(&ctx.core).await {
        Ok(st) => CliRunResult::ok(format!(
            "{}\n",
            render_status(
                &ctx.session.workspace_dir.to_string_lossy(),
                &core_line(&ctx.core),
                &st
            )
        )),
        Err(e) => crate::cli::args::fail(&e),
    }
}
