//! 스킬 다섯의 파일 목록과 본문(spec/04), 에이전트 지시문 본문·전달 인자 생성(spec/05 1절, spec/03 3.9절).

#[cfg_attr(windows, path = "win.rs")]
#[cfg_attr(not(windows), path = "mac.rs")]
mod imp;

use std::path::{Path, PathBuf};
use std::sync::LazyLock;

use regex::Regex;

use crate::error::CoreError;
use crate::fsutil::atomic_write;
use crate::harness::Harness;
use crate::paths::Paths;
use crate::registry::Registry;
use crate::types::Seat;

/// 스킬 파일의 버전 표지 상수.
pub const SKILL_VERSION: &str = "0.13.0";

/// 전역 스킬 폴더 이름(spec/04 1절).
pub const SKILL_DIR_NAME: &str = "ergane-cli";
pub const COORDINATOR_SKILL_DIR_NAME: &str = "ergane-coordinator";
pub const ORCHESTRATION_SKILL_DIR_NAME: &str = "ergane-orchestration";
pub const CLEANUP_SKILL_DIR_NAME: &str = "ergane-memory-cleanup";
pub const GUIDE_SKILL_DIR_NAME: &str = "ergane-guide";

/// 스킬 설치 순서(spec/04 1절): `ergane-cli`를 마지막에 쓴다.
pub const SKILL_INSTALL_ORDER: [&str; 5] = [
    GUIDE_SKILL_DIR_NAME,
    COORDINATOR_SKILL_DIR_NAME,
    ORCHESTRATION_SKILL_DIR_NAME,
    CLEANUP_SKILL_DIR_NAME,
    SKILL_DIR_NAME,
];

/// 스킬 폴더 안의 파일 하나. `path`는 스킬 폴더 기준 상대 경로다.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SkillFile {
    pub path: &'static str,
    pub content: String,
}

macro_rules! skill_files {
    ($dir:literal: $($path:literal),+ $(,)?) => {
        &[$(($path, include_str!(concat!("skills/", $dir, "/", $path)))),+]
    };
}

/// 스킬마다 싣는 파일. `SKILL.md`를 마지막에 둔다 — 설치가 이 순서로 써서, 본문이 아직 없는 파일을 가리키지 않는다.
const CLI_FILES: &[(&str, &str)] = skill_files!("ergane-cli":
    "references/subagents.md",
    "references/memory.md",
    "references/browser.md",
    "references/monitor.md",
    "references/graph.md",
    "SKILL.md",
);
const COORDINATOR_FILES: &[(&str, &str)] = skill_files!("ergane-coordinator":
    "references/thread.md",
    "references/finishing.md",
    "SKILL.md",
);
const ORCHESTRATION_FILES: &[(&str, &str)] = skill_files!("ergane-orchestration":
    "references/model-table.md",
    "references/instruction.md",
    "references/review.md",
    "references/recording.md",
    "SKILL.md",
);
const CLEANUP_FILES: &[(&str, &str)] = skill_files!("ergane-memory-cleanup": "SKILL.md");
const GUIDE_FILES: &[(&str, &str)] = skill_files!("ergane-guide": "SKILL.md");

/// 셸에서 그대로 실행할 CLI 명령 문자열(spec/03 15.5절).
/// 지시문의 실행 줄과 claude 허용 규칙 `Bash(<run> *)`이 이 값을 쓴다.
pub fn render_run_command(cli_path: &Path) -> String {
    imp::run_command(cli_path)
}

/// 셸이 그 명령에서 읽는 첫 낱말. codex 허용 규칙이 이 글로 견준다.
pub fn run_word(cli_path: &Path) -> String {
    imp::run_word(cli_path)
}

/// CLI 경로(`<저장소 루트>/bin/ergane`)에서 장기 기억 폴더 `<저장소 루트>/global`을 계산한다(spec/04 4절).
pub fn global_dir_from_cli_path(cli_path: &Path) -> PathBuf {
    cli_path
        .parent()
        .and_then(Path::parent)
        .unwrap_or_else(|| Path::new(""))
        .join("global")
}

/// 스킬 폴더 이름으로 그 스킬의 파일을 쓰는 순서대로 만든다. 모르는 이름이면 `None`이다.
/// 정리 스킬의 `<globalDir>`와 모든 파일의 `<SKILL_VERSION>`을 치환하고, `coordinator`(설정 `experimental.coordinator`)와 이
/// 운영체제에 맞는 줄만 남긴다(spec/04 1절).
pub fn render_skill_files(
    dir_name: &str,
    cli_path: &Path,
    coordinator: bool,
) -> Option<Vec<SkillFile>> {
    render_skill_files_for(dir_name, cli_path, coordinator, imp::WINDOWS)
}

/// `render_skill_files`의 본체. 어느 운영체제의 글을 만들지도 받는다.
pub fn render_skill_files_for(
    dir_name: &str,
    cli_path: &Path,
    coordinator: bool,
    windows: bool,
) -> Option<Vec<SkillFile>> {
    let files = match dir_name {
        SKILL_DIR_NAME => CLI_FILES,
        COORDINATOR_SKILL_DIR_NAME => COORDINATOR_FILES,
        ORCHESTRATION_SKILL_DIR_NAME => ORCHESTRATION_FILES,
        CLEANUP_SKILL_DIR_NAME => CLEANUP_FILES,
        GUIDE_SKILL_DIR_NAME => GUIDE_FILES,
        _ => return None,
    };
    let render = |raw: &str| {
        let body = pick_lines(raw, coordinator, windows).replace("<SKILL_VERSION>", SKILL_VERSION);
        if dir_name == CLEANUP_SKILL_DIR_NAME {
            let global_dir = global_dir_from_cli_path(cli_path);
            body.replacen(
                "<globalDir>",
                &ergane_platform::path::stored(&global_dir),
                1,
            )
        } else {
            body
        }
    };
    Some(
        files
            .iter()
            .map(|(path, raw)| SkillFile {
                path,
                content: render(raw),
            })
            .collect(),
    )
}

/// `<!-- if coordinator -->` · `<!-- if windows -->`와 그 `not`부터 `<!-- end -->`까지의 줄을 값에 맞는 것만 남긴다. 표시 줄은 싣지
/// 않는다.
fn pick_lines(raw: &str, coordinator: bool, windows: bool) -> String {
    let mut keep = true;
    let mut out = String::with_capacity(raw.len());
    for line in raw.split_inclusive('\n') {
        match line.trim_end() {
            "<!-- if coordinator -->" => keep = coordinator,
            "<!-- if not coordinator -->" => keep = !coordinator,
            "<!-- if windows -->" => keep = windows,
            "<!-- if not windows -->" => keep = !windows,
            "<!-- end -->" => keep = true,
            _ if keep => out.push_str(line),
            _ => {}
        }
    }
    out
}

/// 스킬 폴더 이름으로 `SKILL.md` 본문을 만든다.
pub fn render_skill_md(dir_name: &str, cli_path: &Path, coordinator: bool) -> Option<String> {
    render_skill_files(dir_name, cli_path, coordinator)?
        .pop()
        .map(|f| f.content)
}

/// `SKILL.md` 본문의 마지막 비어 있지 않은 줄에서 버전 주석을 읽는다.
pub fn extract_skill_version(markdown: &str) -> Option<String> {
    static VERSION: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(r"^[0-9]+\.[0-9]+\.[0-9]+(?:-dev\.[0-9]+)?(?:\+dev(?:\.[0-9A-Za-z-]+)*)?$")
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
    pub seat: Seat,
    /// 설정 `experimental.coordinator`. 꺼져 있으면 메인의 글에서 코디네이터 스킬 항목을 뺀다.
    pub coordinator: bool,
    /// 데스크톱 앱이 여는 세션이다. 브라우저 절(spec/05 1.6절)을 붙인다.
    pub desktop: bool,
    /// 이 세션의 CLI 실행 줄(`render_run_command(&cli_path)`).
    pub run: &'a str,
    pub global_index_path: Option<&'a Path>,
    pub project_index_path: Option<&'a Path>,
}

const HEAD: &str = "# Ergane

Ergane carries this project's conversations, working state and long-term
memory across sessions and across agents (claude, codex, agy, opencode, hermes), and runs other
agents as subagents.";

const SKILL_MAIN: &str = "Open the matching skill before you do any of these:

- `ergane-cli`: run an Ergane command, or find out what calls a function and what
  a change would affect
- `ergane-orchestration`: run one plan or body of work across several
  subagents
- `ergane-memory-cleanup`: clean up long-term memory, when the user asks for it
- `ergane-guide`: answer how the Ergane app works, or add a section or a folder
  to its file panel";

/// 메인의 스킬 목록에서 `ergane-orchestration` 앞에 넣는 항목.
const SKILL_COORDINATOR: &str =
    "- `ergane-coordinator`: make this session the project's coordinator, which
  hands each piece of work to its own thread, when the user asks for it
";

const SKILL_SUB: &str =
    "Ergane commands, such as finding earlier conversations, reading a memory and
finding what calls a function or what a change would affect, are in the
`ergane-cli` skill. Open it when you need one.";

/// 오케스트레이터 글에서 `SKILL_SUB` 뒤에 붙는 단락(spec/05 1.5절).
const OPEN_ORCHESTRATION: &str =
    "You run the work you were given with the `ergane-orchestration` skill. Open it
before you start.";

const WRITE_MAIN: &str =
    "- Do not write to this program's own memory feature (for example Claude Code's
  memory directory and MEMORY.md). Whenever that program's instructions tell
  you to save a memory, read `references/memory.md` of the `ergane-cli` skill
  and save it to Ergane memory the way it says.";

const WRITE_SUB: &str = "- This session is a subagent: do not save, change or delete memories, in
  Ergane or in this program's own memory feature. Put anything that
  should be saved, changed or deleted at the end of your report under
  'To remember'; the main session decides.";

const PINNED: &str = "- Entries under `Pinned` are rules the user fixed for every task. Read their
  bodies with `memory read <name>` before your first answer. The description
  in the index does not stand in for the body.";

const BEFORE_ACTION_MAIN: &str =
    "- Before an action such as editing a document, committing, saving a memory or
  starting a subagent, look in the index for memories about that action and
  read them. Read other memories when they bear on the request.";

/// 서브가 하지 않는 기억 저장과 서브에이전트 기동은 들지 않는다.
const BEFORE_ACTION_SUB: &str =
    "- Before an action such as editing a document or committing, look in the index
  for memories about that action and read them. Read other memories when they
  bear on the request.";

const SUBAGENTS_MAIN: &str = "## Subagents

Start a subagent with `agent start` from the `ergane-cli` skill, and read
that skill's `references/subagents.md` before you do. Do not use the subagent tool
built into this program, and do not run another agent program (claude, codex,
agy, opencode, hermes) from the shell. This covers:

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

const SUBAGENTS_ORCHESTRATOR: &str = "## Subagents

This session is an orchestrator: a subagent that another agent session (the
main session) started to run one body of work, and that may start subagents of
its own. Start them with `agent start` from the `ergane-cli` skill, and read
that skill's `references/subagents.md` before you do. Do not use the subagent
tool built into this program, and do not run another agent program from the
shell, even when a skill tells you to. Do not start another orchestrator or a
new main session.";

const BROWSER: &str = "
## Browser

To open, check or operate a web page, use `browser` from the `ergane-cli`
skill, not Chrome or another browser tool, even when a skill names one. Read
that skill's `references/browser.md` first. Use another only when the user
asks for it or `browser` refuses to run here.
";

fn render_index_bullet(global_path: Option<&Path>, project_path: Option<&Path>) -> Option<String> {
    let mut files = Vec::with_capacity(2);
    if let Some(g) = global_path {
        files.push(format!("  - Global: {}", ergane_platform::path::stored(g)));
    }
    if let Some(p) = project_path {
        files.push(format!(
            "  - This project: {}",
            ergane_platform::path::stored(p)
        ));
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
/// 메인·서브·오케스트레이터마다 목차(둘 다 / 전역만 / 프로젝트만 / 둘 다 없음) 네 경우를 다룬다. 오케스트레이터의 글은 서브의 글에서
/// 두 곳만 다르다.
pub fn render_instructions(input: &InstructionsInput<'_>) -> String {
    let is_sub = input.seat != Seat::Main;
    let skill = match input.seat {
        Seat::Main if input.coordinator => {
            let at = "- `ergane-orchestration`";
            SKILL_MAIN.replacen(at, &format!("{SKILL_COORDINATOR}{at}"), 1)
        }
        Seat::Main => SKILL_MAIN.to_owned(),
        Seat::Sub => SKILL_SUB.to_owned(),
        Seat::Orchestrator => format!("{SKILL_SUB}\n\n{OPEN_ORCHESTRATION}"),
    };
    let mut memory_lines = vec![
        "## Memory".to_owned(),
        String::new(),
        if is_sub { WRITE_SUB } else { WRITE_MAIN }.to_owned(),
    ];
    if let Some(bullet) = render_index_bullet(input.global_index_path, input.project_index_path) {
        memory_lines.push(bullet);
    }
    memory_lines.push(PINNED.to_owned());
    memory_lines.push(
        if is_sub {
            BEFORE_ACTION_SUB
        } else {
            BEFORE_ACTION_MAIN
        }
        .to_owned(),
    );

    format!(
        "{HEAD}\n\n{skill}\n\nRun command (put a command from the skill after it):\n\n    {}\n\n{}\n\n{}\n{}",
        input.run,
        memory_lines.join("\n"),
        match input.seat {
            Seat::Main => SUBAGENTS_MAIN,
            Seat::Sub => SUBAGENTS_SUB,
            Seat::Orchestrator => SUBAGENTS_ORCHESTRATOR,
        },
        if input.desktop { BROWSER } else { "" },
    )
}

/// CLI 실행 파일 경로를 `shell::quote`로 인용해 에이전트 지시문을 만든다.
pub fn render_instructions_for_cli(
    seat: Seat,
    coordinator: bool,
    desktop: bool,
    cli_path: &Path,
    global_index_path: Option<&Path>,
    project_index_path: Option<&Path>,
) -> String {
    let run = render_run_command(cli_path);
    render_instructions(&InstructionsInput {
        seat,
        coordinator,
        desktop,
        run: &run,
        global_index_path,
        project_index_path,
    })
}

/// 하니스별 지시문 전달 파일을 쓰고(claude·agy·opencode·hermes) 기동 인자를 돌려준다(spec/05 1.1절). opencode와
/// hermes는 인자가 없고 플러그인이 파일을 읽어 붙인다(spec/03 10.4·10.5절).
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
                ergane_platform::path::stored(&file),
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
            Ok(vec![
                "--add-dir".into(),
                ergane_platform::path::stored(&dir),
            ])
        }
        Harness::Opencode | Harness::Hermes => {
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

    // 잡는 결함: 표지가 없는 스킬 파일이 실려, 다음 설치·제거가 그것을 우리 것으로 알아보지 못한다.
    #[test]
    fn every_skill_file_ends_with_the_version_marker() {
        let cli = Path::new("/Users/x y/ergane/bin/ergane");
        for dir in SKILL_INSTALL_ORDER {
            for file in render_skill_files(dir, cli, true).unwrap() {
                assert_eq!(
                    extract_skill_version(&file.content).as_deref(),
                    Some(SKILL_VERSION),
                    "{dir}/{}",
                    file.path
                );
                assert!(!file.content.contains("uninstall"));
            }
        }
        let cleanup = render_skill_md(CLEANUP_SKILL_DIR_NAME, cli, true).unwrap();
        assert!(cleanup.contains("The memory folder is `/Users/x y/ergane/global`."));

        assert_eq!(
            extract_skill_version("<!-- @ergane-skill-version 0.9.0--> -->"),
            None
        );
        assert_eq!(
            extract_skill_version("<!-- @ergane-skill-version 0.9.0+dev.local -->").as_deref(),
            Some("0.9.0+dev.local")
        );
        assert_eq!(
            extract_skill_version("<!-- @ergane-skill-version 0.9.0-dev.12 -->").as_deref(),
            Some("0.9.0-dev.12")
        );
    }

    #[test]
    fn instructions_cover_main_sub_and_all_four_index_combinations() {
        let cli = Path::new("/Users/a/ergane/bin/ergane");
        let g = Path::new("/Users/a/ergane/global/profiles/default/index.md");
        let p = Path::new("/Users/a/ergane/global/projects/repo-1234/index.md");

        let main_both = render_instructions_for_cli(Seat::Main, true, false, cli, Some(g), Some(p));
        assert!(main_both.contains("The memory index is in these files. Read them"));
        assert!(main_both.contains("  - Global: /Users/a/ergane/global/profiles/default/index.md\n  - This project: /Users/a/ergane/global/projects/repo-1234/index.md"));
        assert!(main_both.contains("Start a subagent with `agent start`"));

        let main_global = render_instructions_for_cli(Seat::Main, true, false, cli, Some(g), None);
        assert!(main_global.contains("The memory index is in this file. Read it"));
        assert!(main_global.contains("read it again whenever its full text is"));
        assert!(main_global.contains("  - Global: "));
        assert!(!main_global.contains("This project:"));

        let sub_project = render_instructions_for_cli(Seat::Sub, true, false, cli, None, Some(p));
        assert!(
            sub_project
                .contains("This session is a subagent: do not save, change or delete memories")
        );
        assert!(sub_project.contains("The memory index is in this file. Read it"));
        assert!(sub_project.contains("  - This project: "));
        assert!(!sub_project.contains("  - Global: "));
        assert!(sub_project.contains("Do not start subagents or new sessions"));

        let sub_none = render_instructions_for_cli(Seat::Sub, true, false, cli, None, None);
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
        let text = render_instructions_for_cli(Seat::Main, true, false, cli, None, None);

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
