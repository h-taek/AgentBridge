//! 이 제품의 옛 이름 AgentBridge가 남긴 것을 알아보는 상수(spec/03 12.3절). 옛 이름은 여기에만 둔다.

/// 옛 저장 루트 `~/agentbridge`.
pub const ROOT: &str = "agentbridge";
/// 더 옛 저장 루트 `~/.agentbridge`. 프로젝트 폴더에 만들던 첨부 폴더 이름이기도 하다.
pub const DOT_ROOT: &str = ".agentbridge";

pub const TOML_MARKERS: [(&str, &str); 2] = [
    ("# AgentBridge BEGIN", "# AgentBridge END"),
    ("# AgentBridge:start", "# AgentBridge:end"),
];
pub const MANAGED_FLAG: &str = "_agentbridge_managed";
pub const AGY_GROUP: &str = "agentbridge-memory";
pub const CODEX_RULES_FILE: &str = "agentbridge.rules";

/// claude 훅 커맨드에 들어 있으면 옛 우리 훅이다.
pub const HOOK_COMMAND_PARTS: [&str; 3] = [
    "agentbridge-memory.js",
    "agentbridge hook",
    "agentbridge' hook",
];
/// claude 허용 규칙 `Bash(<경로> *)`의 경로 끝.
pub const CLI_PATH_ENDS: [&str; 3] = [
    "/agentbridge/bin/agentbridge.js",
    "/agentbridge/dev-bin/agentbridge.js",
    "/agentbridge/bin/agentbridge",
];

/// 첫 판의 스킬 폴더. 본문 끝에 버전 표지가 있을 때만 우리 것이다.
pub const FIRST_SKILL_DIR: &str = "agentbridge";
pub const CLI_SKILL_DIR: &str = "agentbridge-cli";
/// 표지 줄이 없던 판이 있어 앞머리 `name:`으로도 알아본다.
pub const UNMARKED_SKILL_DIRS: [&str; 2] =
    ["agentbridge-orchestration", "agentbridge-memory-cleanup"];
/// 옛 이름의 스킬 폴더 전부.
pub const SKILL_DIRS: [&str; 4] = [
    FIRST_SKILL_DIR,
    CLI_SKILL_DIR,
    UNMARKED_SKILL_DIRS[0],
    UNMARKED_SKILL_DIRS[1],
];
pub const SKILL_VERSION_PREFIX: &str = "<!-- @agentbridge-skill-version ";

pub const BRANCH_PREFIX: &str = "agentbridge/";
pub const CONTEXT_TAG: &str = "<agentbridge-context";
