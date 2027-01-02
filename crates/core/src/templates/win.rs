use std::path::Path;

/// 스킬에서 윈도우의 줄을 싣는가.
pub const WINDOWS: bool = true;

/// 에이전트의 셸이 PowerShell이거나 Git Bash다. 따옴표로 감싸면 PowerShell이 글로 읽고, 앞에 `&`를 붙이면 허용 규칙과 맞지 않는다.
/// 두 셸 모두 `~`를 홈으로 읽어, 홈의 이름에 공백이 있어도 따옴표가 필요 없다.
pub fn run_command(cli: &Path) -> String {
    const INSTALLED: &str = "/ergane/bin/ergane.exe";
    let cli = ergane_platform::path::stored(cli);
    if cli.ends_with(INSTALLED) {
        format!("~{INSTALLED}")
    } else {
        cli
    }
}

pub fn run_word(cli: &Path) -> String {
    run_command(cli)
}
