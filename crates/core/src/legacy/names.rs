//! 이 제품의 옛 이름 AgentBridge가 남긴 것을 알아보는 상수(spec/03 12.3절). 옛 이름은 여기에만 둔다.

/// 옛 저장 루트 `~/agentbridge`.
pub const ROOT: &str = "agentbridge";

pub const TOML_MARKER_START: &str = "# AgentBridge BEGIN";
pub const TOML_MARKER_END: &str = "# AgentBridge END";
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

pub const CLI_SKILL_DIR: &str = "agentbridge-cli";
/// 표지 줄이 없던 판이 있어 앞머리 `name:`으로도 알아본다.
pub const UNMARKED_SKILL_DIRS: [&str; 2] =
    ["agentbridge-orchestration", "agentbridge-memory-cleanup"];
/// 옛 이름의 스킬 폴더 전부.
pub const SKILL_DIRS: [&str; 3] = [
    CLI_SKILL_DIR,
    UNMARKED_SKILL_DIRS[0],
    UNMARKED_SKILL_DIRS[1],
];
pub const SKILL_VERSION_PREFIX: &str = "<!-- @agentbridge-skill-version ";

pub const BRANCH_PREFIX: &str = "agentbridge/";
pub const CONTEXT_TAG: &str = "<agentbridge-context";
