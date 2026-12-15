//! `cli.run` 분배. argv 첫 낱말 둘(`agent start`)로 먼저 찾고, 없으면 첫 낱말 하나(`context`)로 찾는다.
//! 없는 명령은 사용법을 표준 오류에 내고 종료 코드 2다(spec/02 4.1절).

use crate::error::CoreError;
use crate::protocol::methods;
use crate::protocol::{CliRunParams, CliRunResult};
use crate::registry::{CliCtx, Ctx, Registry};

const COMMANDS: &[(&str, &str)] = &[
    ("context", "현재 프로젝트의 압축된 작업 상태"),
    ("turns [--last N]", "최근 대화 원문 (기본 3턴)"),
    ("memory global [--full]", "전역 기억. 기본은 요약, --full이 전문"),
    ("memory project [--full]", "이 저장소의 프로젝트 기억"),
    ("memory read <이름>", "한 건의 전문"),
    ("memory add", "새 기억을 쓴다 (--scope global|project --type --name --description --body)"),
    ("memory update <이름>", "기억을 고친다 (--type --name --description --body 중 바꿀 것만)"),
    ("memory delete <이름>", "기억을 지운다"),
    ("status", "어디에 무엇이 깔려 있는지와 배선 자가 진단"),
    ("agent models [--harness]", "하니스별로 고를 수 있는 모델과 effort"),
    (
        "agent models set <모델 id>",
        "모델표에 점수·비고를 적는다 (--coding --reasoning --agent --price 입력/출력 --note --tier)",
    ),
    (
        "agent start",
        "서브에이전트를 띄운다 (--title \"...\" --prompt \"...\" [--harness claude,codex,agy] [--model] [--effort] [--isolate])",
    ),
    ("agent list", "띄운 서브의 목록과 상태"),
    ("agent check", "끝난 서브가 있는지 본다 (--wait면 생길 때까지, --for <초>로 상한 조정)"),
    ("agent read <이름>", "그 서브의 기록 전문 (--last N으로 자름, --screen이면 지금 화면만)"),
    ("agent diff <이름>", "그 서브가 실제로 바꾼 것 (--stat이면 요약만)"),
    ("agent send <이름>", "도는 서브에 지침을 더 보낸다 (--prompt \"...\")"),
    ("agent merge <이름>", "그 서브의 변경을 원본에 얹는다 (전부 아니면 아무것도)"),
    ("agent stop <이름>", "서브를 끝낸다"),
    ("agent close <이름>", "서브를 정리한다 (격리였으면 폴더와 브랜치도 지운다)"),
    ("agent close --round", "라운드를 정리한다 (머지된 하나만 남기고 전부)"),
    ("session new [--harness h]", "새 메인 세션 탭을 연다"),
    ("monitor set <키>", "모니터 항목을 넣거나 바꾼다 (--json '<항목>')"),
    ("monitor remove <키>", "모니터 항목을 뺀다"),
    ("monitor list", "이 워크스페이스의 모니터 항목"),
];

/// 사용법(끝 개행 없음). `uninstall`은 싣지 않는다.
pub fn usage() -> String {
    let mut lines = vec!["agentbridge — AgentBridge 맥락 읽기".to_owned(), String::new(), "사용법: agentbridge <명령>".to_owned(), String::new()];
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

async fn dispatch(ctx: Ctx, p: CliRunParams) -> Result<CliRunResult, CoreError> {
    let session = ctx.conn.session.clone().ok_or_else(|| CoreError::invalid("세션 신원이 없다"))?;
    let argv = p.argv;
    if argv.is_empty() {
        return Ok(usage_result());
    }
    let cli = &ctx.core.0.handlers.cli;
    let found = argv
        .get(..2)
        .and_then(|two| cli.get(&two.join(" ")).map(|f| (f.clone(), 2)))
        .or_else(|| cli.get(&argv[0]).map(|f| (f.clone(), 1)));
    let Some((f, used)) = found else {
        return Ok(usage_result());
    };
    let rest = argv[used..].to_vec();
    Ok(f(CliCtx { core: ctx.core.clone(), session, argv }, rest).await)
}

pub fn register(r: &mut Registry) {
    r.handle::<methods::CliRun, _, _>(dispatch);
}
