//! 데스크톱 앱에서만 쓰이는 명령(`monitor …`, `browser …`)의 판정(spec/02 4.1절).
//!
//! 호출한 세션에 붙은 화면과 그 종류로 가른다. 데스크톱이 없으면 거절하고, 익스텐션과 함께 붙어 있으면 받되 안내를
//! 덧붙인다.

use crate::cli::args::reject;
use crate::core::Core;
use crate::protocol::{App, CliRunResult};
use crate::registry::SessionIdentity;

/// 판정을 통과하면 성공 출력 뒤에 붙일 안내(없으면 빈 글)를, 아니면 거절 결과를 준다.
/// `feature`는 조사까지 붙인 기능 이름(`모니터는`, `브라우저 조작은`)이다.
pub(crate) fn desktop_only(
    core: &Core,
    session: &SessionIdentity,
    feature: &str,
) -> Result<String, CliRunResult> {
    let Some(sid) = session.session_id.as_deref() else {
        return Err(reject("이 세션의 신원을 알 수 없다"));
    };
    let mut desktop = false;
    let mut extensions: Vec<&'static str> = Vec::new();
    for host in core.viewer_lookup().viewers(sid) {
        let name = match core.host(&host).and_then(|h| h.app) {
            Some(App::Desktop) => {
                desktop = true;
                continue;
            }
            Some(App::Vscode) => "VS Code",
            Some(App::Antigravity) => "Antigravity",
            Some(App::Cursor) => "Cursor",
            None => continue,
        };
        if !extensions.contains(&name) {
            extensions.push(name);
        }
    }
    let apps = extensions.join(" · ");
    match (desktop, extensions.is_empty()) {
        (true, true) => Ok(String::new()),
        (true, false) => Ok(format!(
            "이 세션은 {apps}의 AgentBridge 익스텐션에서도 열려 있다. {feature} AgentBridge 데스크톱 앱에서만 보인다.\n"
        )),
        (false, false) => Err(reject(format!(
            "이 세션은 {apps}의 AgentBridge 익스텐션에서 돌고 있다. {feature} AgentBridge 데스크톱 앱에서만 된다."
        ))),
        (false, true) => Err(reject(format!(
            "이 세션을 보고 있는 화면이 없다. {feature} AgentBridge 데스크톱 앱에서만 된다."
        ))),
    }
}
