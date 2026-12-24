//! 스킬 셋 본문(spec/04)과 에이전트 지시문 본문·전달 인자 생성(spec/05 1절, spec/03 3.9절).

use std::path::{Path, PathBuf};
use std::sync::LazyLock;

use regex::Regex;

use crate::error::CoreError;
use crate::fsutil::atomic_write;
use crate::harness::Harness;
use crate::paths::Paths;
use crate::registry::Registry;
use crate::shell;

/// `ergane-cli` 스킬의 버전 표지 상수.
pub const SKILL_VERSION: &str = "0.11.0";

/// 세 전역 스킬 폴더 이름(spec/04 1절).
pub const SKILL_DIR_NAME: &str = "ergane-cli";
pub const ORCHESTRATION_SKILL_DIR_NAME: &str = "ergane-orchestration";
pub const CLEANUP_SKILL_DIR_NAME: &str = "ergane-memory-cleanup";
/// 0.10.0 이전의 옛 스킬 폴더 이름. 버전 표지가 있을 때만 걷는다.
pub const LEGACY_SKILL_DIR_NAME: &str = crate::legacy::names::FIRST_SKILL_DIR;

/// 스킬 설치 순서(spec/04 1절): 가리킴을 받는 쪽부터 쓰고 `ergane-cli`를 마지막에 쓴다.
pub const SKILL_INSTALL_ORDER: [&str; 3] = [
    ORCHESTRATION_SKILL_DIR_NAME,
    CLEANUP_SKILL_DIR_NAME,
    SKILL_DIR_NAME,
];

const CLI_SKILL_TEMPLATE: &str = include_str!("skill_cli.md");
const ORCHESTRATION_SKILL_TEMPLATE: &str = include_str!("skill_orchestration.md");
const CLEANUP_SKILL_TEMPLATE: &str = include_str!("skill_cleanup.md");

/// 셸에서 그대로 실행할 CLI 명령 문자열(crate의 `shell::quote` 단일 규칙).
/// 스킬 본문의 실행 줄, 지시문의 실행 줄, claude 허용 규칙 `Bash(<run> *)`이 모두 이 값을 쓴다.
pub fn render_run_command(cli_path: &Path) -> String {
    shell::quote(&cli_path.to_string_lossy())
}

/// CLI 경로(`<저장소 루트>/bin/ergane`)에서 장기 기억 폴더 `<저장소 루트>/global`을 계산한다(spec/04 4절).
pub fn global_dir_from_cli_path(cli_path: &Path) -> PathBuf {
    cli_path
        .parent()
        .and_then(Path::parent)
        .unwrap_or_else(|| Path::new(""))
        .join("global")
}

/// `ergane-cli` 스킬 본문(spec/04 2절). `<run>`과 `<SKILL_VERSION>`만 치환한다.
pub fn render_cli_skill(cli_path: &Path) -> String {
    let run = render_run_command(cli_path);
    let (before_run, after_run) = CLI_SKILL_TEMPLATE
        .split_once("<run>")
        .expect("skill_cli.md has <run>");
    let (middle, after_ver) = after_run
        .split_once("<SKILL_VERSION>")
        .expect("skill_cli.md has <SKILL_VERSION>");
    format!("{before_run}{run}{middle}{SKILL_VERSION}{after_ver}")
}

/// `ergane-orchestration` 스킬 본문(spec/04 3절). `<SKILL_VERSION>`을 치환한다.
pub fn render_orchestration_skill() -> String {
    ORCHESTRATION_SKILL_TEMPLATE.replace("<SKILL_VERSION>", SKILL_VERSION)
}

/// `ergane-memory-cleanup` 스킬 본문(spec/04 4절). `<globalDir>`와 `<SKILL_VERSION>`을 치환한다.
pub fn render_cleanup_skill(cli_path: &Path) -> String {
    render_cleanup_skill_with_global_dir(&global_dir_from_cli_path(cli_path))
}

/// 기억 폴더 절대 경로를 직접 받아 `ergane-memory-cleanup` 스킬 본문을 만든다.
pub fn render_cleanup_skill_with_global_dir(global_dir: &Path) -> String {
    let (before, after) = CLEANUP_SKILL_TEMPLATE
        .split_once("<globalDir>")
        .expect("skill_cleanup.md has <globalDir>");
    let after = after.replace("<SKILL_VERSION>", SKILL_VERSION);
    format!("{before}{}{after}", global_dir.to_string_lossy())
}

/// 스킬 폴더 이름으로 본문을 만든다.
pub fn render_skill_by_name(dir_name: &str, cli_path: &Path) -> Option<String> {
    match dir_name {
        SKILL_DIR_NAME => Some(render_cli_skill(cli_path)),
        ORCHESTRATION_SKILL_DIR_NAME => Some(render_orchestration_skill()),
        CLEANUP_SKILL_DIR_NAME => Some(render_cleanup_skill(cli_path)),
        _ => None,
    }
}

/// `SKILL.md` 본문의 마지막 비어 있지 않은 줄에서 버전 주석을 읽는다.
pub fn extract_skill_version(markdown: &str) -> Option<String> {
    static VERSION: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(r"^[0-9]+\.[0-9]+\.[0-9]+(?:\+dev(?:\.[0-9A-Za-z-]+)*)?$")
            .expect("skill version pattern")
    });
    let last = markdown
        .lines()
        .rev()
        .find(|line| !line.trim().is_empty())?;
    let version = last
        .strip_prefix("<!-- @ergane-skill-version ")
        .or_else(|| last.strip_prefix(crate::legacy::names::SKILL_VERSION_PREFIX))?
        .strip_suffix(" -->")?;
    VERSION.is_match(version).then(|| version.to_owned())
}

// ─── 에이전트 지시문 (spec/05 1절) ───

/// 에이전트 지시문 생성 입력(spec/05 1.2~1.5절).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct InstructionsInput<'a> {
    pub is_sub: bool,
    /// 데스크톱 앱이 여는 세션이다. 브라우저 절(spec/05 1.6절)을 붙인다.
    pub desktop: bool,
    /// 이 세션의 CLI 실행 줄(`render_run_command(&cli_path)`).
    pub run: &'a str,
    pub global_index_path: Option<&'a Path>,
    pub project_index_path: Option<&'a Path>,
}

const HEAD: &str = "# Ergane

Ergane carries this project's conversations, working state and long-term
memory across sessions and across agents (claude, codex, agy, opencode), and runs other
agents as subagents.";

const SKILL_MAIN: &str = "To save, change or delete a memory, and to start a subagent, use the
`ergane-cli` skill instead of this program's own memory feature and its
built-in subagent tool. Open that skill before you do either, and follow the
steps and commands it gives. Its other commands, such as finding earlier
conversations, are there too.";

const SKILL_SUB: &str = "Ergane commands, such as finding earlier conversations and reading a
memory, are in the `ergane-cli` skill. Open it when you need one.";

const WRITE_MAIN: &str =
    "- Do not write to this program's own memory feature (for example Claude Code's
  memory directory and MEMORY.md). Whenever that program's instructions tell
  you to save a memory, open the `ergane-cli` skill and save it to
  Ergane memory the way it says.";

const WRITE_SUB: &str = "- This session is a subagent: do not save, change or delete memories, in
  Ergane or in this program's own memory feature. Put anything that
  should be saved, changed or deleted at the end of your report under
  'To remember'; the main session decides.";

const READING: &str = "- Entries under `Pinned` are rules the user fixed for every task. Read their
  bodies with `memory read <name>` before your first answer. The description
  in the index does not stand in for the body.
- Before an action such as editing a document, committing, saving a memory or
  starting a subagent, look in the index for memories about that action and
  read them. Read other memories when they bear on the request.";

const SUBAGENTS_MAIN: &str = "## Subagents

Start a subagent with `agent start` from the `ergane-cli` skill, and open
that skill's `Subagents` section before you do. Do not use the subagent tool
built into this program, and do not run another agent program (claude, codex,
agy, opencode) from the shell. This covers:

- the user asking you to start one. Handing work to another agent or model,
  getting a second opinion, and running several in parallel count too.
- another skill telling you to start a subagent or to run another agent
  program (parallel research in a research skill, an outside review by codex
  in a review skill, for example). Even when that skill says to use the
  built-in tool or to run the program directly, start it with `agent start`.

Only when you split up work on your own, with neither the user nor a skill
asking, may you use the built-in tool.";

const SUBAGENTS_SUB: &str = "## Subagents

This session is a subagent that another agent session (the main session)
started. Do not start subagents or new sessions: do not use the subagent tool
built into this program, and do not run another agent program from the shell,
even when a skill tells you to. If the work needs more hands, say so in your
report; the main session decides whether to start more.";

const BROWSER: &str = "
## Browser

To open, check or operate a web page, use `browser` from the `ergane-cli`
skill, not Chrome or another browser tool, even when a skill names one. Use
another only when the user asks for it or `browser` refuses to run here.
";

fn render_index_bullet(global_path: Option<&Path>, project_path: Option<&Path>) -> Option<String> {
    let mut files = Vec::with_capacity(2);
    if let Some(g) = global_path {
        files.push(format!("  - Global: {}", g.to_string_lossy()));
    }
    if let Some(p) = project_path {
        files.push(format!("  - This project: {}", p.to_string_lossy()));
    }
    if files.is_empty() {
        return None;
    }
    let (where_clause, again_clause) = if files.len() > 1 {
        (
            "is in these files. Read them",
            "read them again whenever their full text is",
        )
    } else {
        (
            "is in this file. Read it",
            "read it again whenever its full text is",
        )
    };
    Some(format!(
        "- The memory index {where_clause} with your file tool before\n  your first answer, and {again_clause} not in\n  your context right now (after the conversation was compacted, for one).\n{}",
        files.join("\n")
    ))
}

/// 에이전트 지시문 전문을 만든다(spec/05 1.3~1.5절).
/// 메인·서브 × 목차(둘 다 / 전역만 / 프로젝트만 / 둘 다 없음) 여덟 조합 모두를 다룬다.
pub fn render_instructions(input: &InstructionsInput<'_>) -> String {
    let mut memory_lines = vec![
        "## Memory".to_owned(),
        String::new(),
        if input.is_sub { WRITE_SUB } else { WRITE_MAIN }.to_owned(),
    ];
    if let Some(bullet) = render_index_bullet(input.global_index_path, input.project_index_path) {
        memory_lines.push(bullet);
    }
    memory_lines.push(READING.to_owned());

    format!(
        "{HEAD}\n\n{}\n\nRun command (put a command from the skill after it):\n\n    {}\n\n{}\n\n{}\n{}",
        if input.is_sub { SKILL_SUB } else { SKILL_MAIN },
        input.run,
        memory_lines.join("\n"),
        if input.is_sub {
            SUBAGENTS_SUB
        } else {
            SUBAGENTS_MAIN
        },
        if input.desktop { BROWSER } else { "" },
    )
}

/// CLI 실행 파일 경로를 `shell::quote`로 인용해 에이전트 지시문을 만든다.
pub fn render_instructions_for_cli(
    is_sub: bool,
    desktop: bool,
    cli_path: &Path,
    global_index_path: Option<&Path>,
    project_index_path: Option<&Path>,
) -> String {
    let run = render_run_command(cli_path);
    render_instructions(&InstructionsInput {
        is_sub,
        desktop,
        run: &run,
        global_index_path,
        project_index_path,
    })
}

/// 하니스별 지시문 전달 파일을 쓰고(claude·agy·opencode) 기동 인자를 돌려준다(spec/05 1.1절). opencode는 인자가 없고
/// 플러그인이 파일을 읽어 붙인다(spec/03 10.4절).
pub fn prepare_instruction_args(
    paths: &Paths,
    harness: Harness,
    workspace_id: &str,
    session_id: &str,
    instructions_text: &str,
) -> Result<Vec<String>, CoreError> {
    match harness {
        Harness::Claude => {
            let file = paths.claude_instructions_md(workspace_id, session_id);
            atomic_write(&file, instructions_text.as_bytes())?;
            Ok(vec![
                "--append-system-prompt-file".into(),
                file.to_string_lossy().into_owned(),
            ])
        }
        Harness::Codex => {
            let json_str = serde_json::to_string(instructions_text)?;
            Ok(vec![
                "-c".into(),
                format!("developer_instructions={json_str}"),
            ])
        }
        Harness::Agy => {
            let file = paths.agy_gemini_md(workspace_id, session_id);
            atomic_write(&file, instructions_text.as_bytes())?;
            let dir = paths.agy_instructions_dir(workspace_id, session_id);
            Ok(vec!["--add-dir".into(), dir.to_string_lossy().into_owned()])
        }
        Harness::Opencode => {
            let file = paths.claude_instructions_md(workspace_id, session_id);
            atomic_write(&file, instructions_text.as_bytes())?;
            Ok(vec![])
        }
    }
}

pub fn register(_r: &mut Registry) {}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cli_skill_quotes_run_with_shell_module_and_embeds_version() {
        let plain = Path::new("/Users/a/ergane/bin/ergane");
        let md = render_cli_skill(plain);
        assert!(md.contains("\n    /Users/a/ergane/bin/ergane <command>\n"));
        assert!(md.ends_with(&format!("<!-- @ergane-skill-version {SKILL_VERSION} -->\n")));
        assert_eq!(extract_skill_version(&md).as_deref(), Some(SKILL_VERSION));
        assert_eq!(
            extract_skill_version("<!-- @ergane-skill-version 0.9.0--> -->"),
            None
        );
        assert_eq!(
            extract_skill_version("<!-- @ergane-skill-version 0.9.0+dev.local -->").as_deref(),
            Some("0.9.0+dev.local")
        );
        assert!(!md.contains("uninstall"));

        let tricky = Path::new("/Users/O'Brien/my dir/ergane/bin/ergane");
        let run = render_run_command(tricky);
        let md_tricky = render_cli_skill(tricky);
        assert_eq!(run, "'/Users/O'\"'\"'Brien/my dir/ergane/bin/ergane'");
        assert!(md_tricky.contains(&format!("\n    {run} <command>\n")));
    }

    #[test]
    fn cleanup_and_orchestration_skills_render_with_version_footer() {
        let cli = Path::new("/Users/x y/ergane/bin/ergane");
        let cleanup = render_cleanup_skill(cli);
        assert!(cleanup.contains("The memory folder is `/Users/x y/ergane/global`."));
        assert!(!cleanup.contains("<globalDir>"));

        let orch = render_orchestration_skill();
        assert!(orch.starts_with("---\nname: ergane-orchestration\n"));
        for body in [&cleanup, &orch] {
            assert!(body.ends_with(&format!("<!-- @ergane-skill-version {SKILL_VERSION} -->\n")));
            assert_eq!(extract_skill_version(body).as_deref(), Some(SKILL_VERSION));
        }
    }

    #[test]
    fn instructions_cover_main_sub_and_all_four_index_combinations() {
        let cli = Path::new("/Users/a/ergane/bin/ergane");
        let g = Path::new("/Users/a/ergane/global/profiles/default/index.md");
        let p = Path::new("/Users/a/ergane/global/projects/repo-1234/index.md");

        let main_both = render_instructions_for_cli(false, false, cli, Some(g), Some(p));
        assert!(main_both.contains("The memory index is in these files. Read them"));
        assert!(main_both.contains("  - Global: /Users/a/ergane/global/profiles/default/index.md\n  - This project: /Users/a/ergane/global/projects/repo-1234/index.md"));
        assert!(main_both.contains("Start a subagent with `agent start`"));

        let main_global = render_instructions_for_cli(false, false, cli, Some(g), None);
        assert!(main_global.contains("The memory index is in this file. Read it"));
        assert!(main_global.contains("read it again whenever its full text is"));
        assert!(main_global.contains("  - Global: "));
        assert!(!main_global.contains("This project:"));

        let sub_project = render_instructions_for_cli(true, false, cli, None, Some(p));
        assert!(
            sub_project
                .contains("This session is a subagent: do not save, change or delete memories")
        );
        assert!(sub_project.contains("The memory index is in this file. Read it"));
        assert!(sub_project.contains("  - This project: "));
        assert!(!sub_project.contains("  - Global: "));
        assert!(sub_project.contains("Do not start subagents or new sessions"));

        let sub_none = render_instructions_for_cli(true, false, cli, None, None);
        assert!(!sub_none.contains("The memory index is in"));
        assert!(sub_none.contains(
            "'To remember'; the main session decides.\n- Entries under `Pinned` are rules"
        ));
    }

    #[test]
    fn prepare_instruction_args_delivers_identical_text_across_harnesses() {
        let tmp = tempfile::tempdir().unwrap();
        let home = crate::paths::HomeEnv::isolated(tmp.path());
        let paths = Paths::new(&home, false);
        let cli = Path::new("/Users/a \"q\" \\b/ergane/bin/ergane");
        let text = render_instructions_for_cli(false, false, cli, None, None);

        let claude_args =
            prepare_instruction_args(&paths, Harness::Claude, "ws-1", "s-1", &text).unwrap();
        assert_eq!(claude_args[0], "--append-system-prompt-file");
        assert_eq!(std::fs::read_to_string(&claude_args[1]).unwrap(), text);

        let codex_args =
            prepare_instruction_args(&paths, Harness::Codex, "ws-1", "s-1", &text).unwrap();
        assert_eq!(codex_args[0], "-c");
        let json_part = codex_args[1]
            .strip_prefix("developer_instructions=")
            .unwrap();
        let decoded: String = serde_json::from_str(json_part).unwrap();
        assert_eq!(decoded, text);

        let agy_args =
            prepare_instruction_args(&paths, Harness::Agy, "ws-1", "s-1", &text).unwrap();
        assert_eq!(agy_args[0], "--add-dir");
        assert_eq!(
            std::fs::read_to_string(Path::new(&agy_args[1]).join("GEMINI.md")).unwrap(),
            text
        );
    }
}
