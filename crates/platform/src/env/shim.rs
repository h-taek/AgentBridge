//! npm과 pnpm이 만드는 `.cmd` 껍데기 읽기. 껍데기를 그대로 띄우면 cmd가 인자를 다시 풀어 `&`에서 잘리고 여러 줄 글이 사라진다.

/// 껍데기가 부르는 것. 경로의 `%dp0%`는 껍데기가 든 폴더로 바꿔 두었다.
#[derive(Debug, PartialEq, Eq)]
pub struct Call {
    /// 실행 파일. `None`이면 node다.
    pub exe: Option<String>,
    /// 사용자의 인자 앞에 붙는 인자.
    pub lead: Vec<String>,
}

/// 사용자의 인자(`%*`)를 넘기는 마지막 줄을 읽는다. 그 줄은 `"<실행 파일>" %*`이거나 `"<node>" [인자…] "<js>" %*`다. 모르는 모양이면
/// `None`이다.
pub fn read(text: &str, dir: &str) -> Option<Call> {
    let line = text
        .lines()
        .rev()
        .find(|l| l.trim_end().ends_with("%*"))?
        .trim_end()
        .strip_suffix("%*")?;
    // npm은 창 제목을 되돌리는 명령을 `&`로 앞에 잇는다.
    let line = line.rsplit(" & ").next()?.trim_start();
    let mut words = words(line.trim_start_matches('@'))
        .into_iter()
        .map(|w| w.replace("%~dp0", "%dp0%").replace("%dp0%", dir));
    let program = words.next()?;
    let lead: Vec<String> = words.collect();
    let lower = program.to_ascii_lowercase();
    let is_node = lower == "%_prog%" || lower == "node" || lower.ends_with("\\node.exe");
    let known = |w: &String| !w.contains('%');
    if is_node && !lead.is_empty() && lead.iter().all(known) {
        return Some(Call { exe: None, lead });
    }
    (lower.ends_with(".exe") && known(&program) && lead.iter().all(known)).then_some(Call {
        exe: Some(program),
        lead,
    })
}

/// 공백으로 나눈 낱말. 큰따옴표 안의 공백은 낱말의 것이다.
fn words(line: &str) -> Vec<String> {
    let (mut all, mut word, mut quoted) = (Vec::new(), String::new(), false);
    for c in line.chars() {
        match c {
            '"' => quoted = !quoted,
            c if c.is_whitespace() && !quoted => all.push(std::mem::take(&mut word)),
            c => word.push(c),
        }
    }
    all.push(word);
    all.retain(|w| !w.is_empty());
    all
}

#[cfg(test)]
mod tests {
    use super::*;

    // 잡는 결함: npm으로 깐 하니스를 껍데기째 띄워 여러 줄 지시가 사라진다. 껍데기의 글은 npm이 만든 실제 파일이다.
    #[test]
    fn npm_shims_resolve_to_what_they_run() {
        let to_js = r#"@ECHO off
GOTO start
:find_dp0
SET dp0=%~dp0
EXIT /b
:start
SETLOCAL
CALL :find_dp0

IF EXIST "%dp0%\node.exe" (
  SET "_prog=%dp0%\node.exe"
) ELSE (
  SET "_prog=node"
  SET PATHEXT=%PATHEXT:;.JS;=;%
)

endLocal & goto #_undefined_# 2>NUL || title %COMSPEC% & "%_prog%"  "%dp0%\..\@openai\codex\bin\codex.js" %*
"#;
        let to_exe = r#"@ECHO off
GOTO start
:find_dp0
SET dp0=%~dp0
EXIT /b
:start
SETLOCAL
CALL :find_dp0
"%dp0%\..\@anthropic-ai\claude-code\bin\claude.exe"   %*
"#;
        let dir = r"C:\한 글\.bin";
        assert_eq!(
            read(&to_js.replace('\n', "\r\n"), dir),
            Some(Call {
                exe: None,
                lead: vec![format!(r"{dir}\..\@openai\codex\bin\codex.js")],
            })
        );
        assert_eq!(
            read(to_exe, dir),
            Some(Call {
                exe: Some(format!(
                    r"{dir}\..\@anthropic-ai\claude-code\bin\claude.exe"
                )),
                lead: vec![],
            })
        );
    }
}
