//! `cli.run` 분배. 등록된 명령 이름 중 argv 앞부분과 가장 길게 맞는 것으로 찾는다(`agent models set` > `agent models`).
//! 없는 명령은 사용법을 표준 오류에 내고 종료 코드 2다(spec/02 4.1절).

use crate::error::CoreError;
use crate::protocol::methods;
use crate::protocol::{CliRunParams, CliRunResult};
use crate::registry::{CliCtx, Ctx, Registry};

const COMMANDS: &[(&str, &str)] = &[
    ("context", "현재 프로젝트의 압축된 작업 상태"),
    ("turns [--last N]", "최근 대화 원문 (기본 3턴)"),
    (
        "memory global [--full]",
        "전역 기억. 기본은 요약, --full이 전문",
    ),
    ("memory project [--full]", "이 저장소의 프로젝트 기억"),
    ("memory read <이름>", "한 건의 전문"),
    (
        "memory add",
        "새 기억을 쓴다 (--scope global|project --type --name --description --body)",
    ),
    (
        "memory update <이름>",
        "기억을 고친다 (--type --name --description --body 중 바꿀 것만)",
    ),
    ("memory delete <이름>", "기억을 지운다"),
    ("status", "어디에 무엇이 깔려 있는지와 배선 자가 진단"),
    (
        "agent models [--harness]",
        "하니스별로 고를 수 있는 모델과 effort",
    ),
    (
        "agent models set <모델 id>",
        "모델표에 점수·비고를 적는다 (--coding --reasoning --agent --price 입력/출력 --note --tier)",
    ),
    (
        "agent start",
        "서브에이전트를 띄운다 (--title \"...\" --prompt \"...\" [--harness claude,codex,agy] [--model] [--effort] [--isolate])",
    ),
    ("agent list", "띄운 서브의 목록과 상태"),
    (
        "agent check",
        "끝난 서브가 있는지 본다 (--wait면 생길 때까지, --for <초>로 상한 조정)",
    ),
    (
        "agent read <이름>",
        "그 서브의 기록 전문 (--last N으로 자름, --screen이면 지금 화면만)",
    ),
    (
        "agent diff <이름>",
        "그 서브가 실제로 바꾼 것 (--stat이면 요약만)",
    ),
    (
        "agent send <이름>",
        "도는 서브에 지침을 더 보낸다 (--prompt \"...\")",
    ),
    (
        "agent merge <이름>",
        "그 서브의 변경을 원본에 얹는다 (전부 아니면 아무것도)",
    ),
    ("agent stop <이름>", "서브를 끝낸다"),
    (
        "agent close <이름>",
        "서브를 정리한다 (격리였으면 폴더와 브랜치도 지운다)",
    ),
    (
        "agent close --round",
        "라운드를 정리한다 (머지된 하나만 남기고 전부)",
    ),
    ("session new [--harness h]", "새 메인 세션 탭을 연다"),
    (
        "monitor set <키>",
        "모니터 항목을 넣거나 바꾼다 (--json '<항목>')",
    ),
    ("monitor remove <키>", "모니터 항목을 뺀다"),
    ("monitor list", "이 워크스페이스의 모니터 항목"),
];

/// 사용법(끝 개행 없음). `uninstall`은 싣지 않는다.
pub fn usage() -> String {
    let mut lines = vec![
        "agentbridge — AgentBridge 맥락 읽기".to_owned(),
        String::new(),
        "사용법: agentbridge <명령>".to_owned(),
        String::new(),
    ];
    for (name, desc) in COMMANDS {
        let pad = 26usize.saturating_sub(name.encode_utf16().count());
        lines.push(format!("  {name}{}{desc}", " ".repeat(pad)));
    }
    lines.join("\n")
}

/// 사용법을 내는 실패 결과.
pub fn usage_result() -> CliRunResult {
    CliRunResult::err(format!("{}\n", usage()), 2)
}

/// 세션 신원(`AGENTBRIDGE_WS_SESSION`)이 있어야 하는 명령인가: `agent …`, `session new`.
pub fn needs_identity(argv: &[String]) -> bool {
    let w = |i: usize| argv.get(i).map(String::as_str);
    w(0) == Some("agent") || (w(0) == Some("session") && w(1) == Some("new"))
}

/// 세션 id 형식: 비지 않고, 128바이트 이하, 영문·숫자·`-`·`_`·`.`만, `.`·`..`가 아니다(경로 조각으로 쓰인다).
pub fn valid_session_id(id: &str) -> bool {
    !id.is_empty()
        && id.len() <= 128
        && id != "."
        && id != ".."
        && id
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.'))
}

/// `agent check --wait --for <초>`의 기다림 초. `--for`가 없으면 `None`.
/// 1 이상의 정수이고, CLI 시한(초 + 10)을 나타낼 수 있어야 한다. 아니면 인자 오류 문구. CLI 시한과 core 처리기가 함께 쓴다.
pub fn wait_for_secs(argv: &[String]) -> Result<Option<u64>, String> {
    let Some(i) = argv.iter().position(|a| a == "--for") else {
        return Ok(None);
    };
    let bad = || "--for에는 1 이상의 초를 정수로 준다".to_owned();
    let n = argv
        .get(i + 1)
        .and_then(|v| v.parse::<u64>().ok())
        .filter(|n| *n >= 1)
        .ok_or_else(bad)?;
    // 시한(초 + 10)이 Duration·시각 계산에서 넘치지 않는 범위(약 31년).
    if n > 1_000_000_000 {
        return Err(bad());
    }
    Ok(Some(n))
}

fn find(
    core: &crate::core::Core,
    argv: &[String],
) -> Option<(bool, crate::registry::CliFn, usize)> {
    // 등록된 이름 중 argv 앞부분과 가장 길게 맞는 것(`agent models set` > `agent models`).
    let cli = &core.0.handlers.cli;
    let words = argv
        .iter()
        .take_while(|a| !a.is_empty() && !a.contains(' '))
        .count();
    (1..=words).rev().find_map(|n| {
        cli.get(&argv[..n].join(" "))
            .map(|e| (e.mutating, e.f.clone(), n))
    })
}

/// 저장소를 바꾸는 명령인가(읽기 전용 core에서 거절할 것). 모르는 명령은 사용법만 내므로 아니다.
pub(crate) fn is_mutating(core: &crate::core::Core, params: &serde_json::Value) -> bool {
    let argv: Vec<String> = params
        .get("argv")
        .and_then(|a| serde_json::from_value(a.clone()).ok())
        .unwrap_or_default();
    find(core, &argv).is_some_and(|(m, _, _)| m)
}

async fn dispatch(ctx: Ctx, p: CliRunParams) -> Result<CliRunResult, CoreError> {
    let session = ctx
        .conn
        .session
        .clone()
        .ok_or_else(|| CoreError::invalid("세션 신원이 없다"))?;
    let argv = p.argv;
    let Some((_, f, used)) = find(&ctx.core, &argv) else {
        return Ok(usage_result());
    };
    if needs_identity(&argv) && session.session_id.is_none() {
        return Ok(CliRunResult::err(
            "agentbridge: 이 세션의 신원을 알 수 없다\n",
            2,
        ));
    }
    let rest = argv[used..].to_vec();
    Ok(f(
        CliCtx {
            core: ctx.core.clone(),
            session,
            argv,
        },
        rest,
    )
    .await)
}

pub fn register(r: &mut Registry) {
    r.handle::<methods::CliRun, _, _>(dispatch);
}
