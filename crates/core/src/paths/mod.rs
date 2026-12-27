//! 저장 루트 `~/ergane`(개발 빌드는 `~/ergane/dev`)와 그 아래 경로(spec/03 6.2절),
//! 옛 루트 `~/.agentbridge`, 하니스 폴더 위치.
//!
//! 모든 경로는 `HOME`(과 codex의 `CODEX_HOME`, claude의 `CLAUDE_CONFIG_DIR`)에서 계산한다.

use std::path::{Component, Path, PathBuf};

use crate::error::CoreError;
use crate::harness::Harness;
use crate::registry::Registry;

/// 경로 계산의 입력. 시험은 `isolated`로 환경 변수와 무관하게 만든다.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HomeEnv {
    pub home: PathBuf,
    pub codex_home: Option<PathBuf>,
    pub claude_config_dir: Option<PathBuf>,
}

impl HomeEnv {
    /// 프로세스 환경에서 읽는다. `HOME`이 없으면 실패한다.
    pub fn from_env() -> Result<HomeEnv, CoreError> {
        let home = std::env::var_os("HOME")
            .filter(|v| !v.is_empty())
            .map(PathBuf::from)
            .ok_or_else(|| CoreError::failed("HOME이 없다"))?;
        let nonempty = |k: &str| {
            std::env::var_os(k)
                .filter(|v| !v.is_empty())
                .map(PathBuf::from)
        };
        Ok(HomeEnv {
            home,
            codex_home: nonempty("CODEX_HOME"),
            claude_config_dir: nonempty("CLAUDE_CONFIG_DIR"),
        })
    }

    /// `HOME`만 주고 하니스 폴더 덮어쓰기는 없는 환경.
    pub fn isolated(home: &Path) -> HomeEnv {
        HomeEnv {
            home: home.to_path_buf(),
            codex_home: None,
            claude_config_dir: None,
        }
    }

    pub fn claude_dir(&self) -> PathBuf {
        self.claude_config_dir
            .clone()
            .unwrap_or_else(|| self.home.join(".claude"))
    }

    pub fn codex_dir(&self) -> PathBuf {
        self.codex_home
            .clone()
            .unwrap_or_else(|| self.home.join(".codex"))
    }

    pub fn gemini_dir(&self) -> PathBuf {
        self.home.join(".gemini")
    }

    /// Ergane가 플러그인을 설치한 Hermes 홈들(`~/ergane/hermes-homes`, 줄마다 하나). 마지막 줄이 지금 쓰는 프로필이다.
    pub fn hermes_homes_file(&self) -> PathBuf {
        self.installed_root().join("hermes-homes")
    }

    pub fn hermes_homes(&self) -> Vec<PathBuf> {
        std::fs::read_to_string(self.hermes_homes_file())
            .unwrap_or_default()
            .lines()
            .filter(|l| !l.is_empty())
            .map(PathBuf::from)
            .collect()
    }

    /// 지금 쓰는 Hermes 홈. 아직 설치한 적이 없으면 `~/.hermes`다.
    pub fn hermes_dir(&self) -> PathBuf {
        self.hermes_homes()
            .pop()
            .unwrap_or_else(|| self.home.join(".hermes"))
    }

    /// Hermes 화면이 지금 보는 대화를 적은 파일들(`~/ergane/hermes-tabs/<Ergane 세션 id>`, spec/03 10.5절).
    pub fn hermes_tabs_dir(&self) -> PathBuf {
        self.installed_root().join("hermes-tabs")
    }

    /// opencode의 전역 설정 폴더 `~/.config/opencode`.
    pub fn opencode_dir(&self) -> PathBuf {
        self.home.join(".config/opencode")
    }

    /// opencode 대화가 어느 세션의 지시문을 쓰는지 적은 파일들(`~/ergane/opencode-tabs/<대화 id>`). 전역 플러그인이 읽어
    /// 개발 core도 같은 자리를 쓴다.
    pub fn opencode_tabs_dir(&self) -> PathBuf {
        self.installed_root().join("opencode-tabs")
    }

    /// opencode의 서버 등록 파일이 있는 `~/.local/state/opencode`.
    pub fn opencode_state_dir(&self) -> PathBuf {
        self.home.join(".local/state/opencode")
    }

    /// codex 스킬 폴더의 부모 `~/.agents`.
    pub fn agents_dir(&self) -> PathBuf {
        self.home.join(".agents")
    }

    /// 설치본 저장 루트 `~/ergane`.
    pub fn installed_root(&self) -> PathBuf {
        self.home.join("ergane")
    }

    /// 개발 빌드 저장 루트 `~/ergane/dev`.
    pub fn dev_root(&self) -> PathBuf {
        self.installed_root().join("dev")
    }

    /// 옛 루트 `~/.agentbridge`.
    pub fn legacy_root(&self) -> PathBuf {
        self.home.join(crate::legacy::names::DOT_ROOT)
    }

    /// 설치본 실행 파일 `~/ergane/bin/ergane`. 전역 훅·스킬·허용 규칙이 가리킨다(개발 core도 같다).
    pub fn installed_exe(&self) -> PathBuf {
        self.installed_root().join("bin").join("ergane")
    }
}

/// 한 저장 루트 아래의 경로들.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Paths {
    root: PathBuf,
    dev: bool,
}

impl Paths {
    pub fn new(home: &HomeEnv, dev: bool) -> Paths {
        let root = if dev {
            home.dev_root()
        } else {
            home.installed_root()
        };
        Paths { root, dev }
    }

    /// `ERGANE_WS_DIR`에서 루트와 워크스페이스 id를 얻는다. 모양이 `<루트>/workspaces/<id>`이고
    /// 루트가 설치본·개발 루트 중 하나일 때만 받는다.
    pub fn from_ws_dir(home: &HomeEnv, ws_dir: &Path) -> Option<(Paths, String)> {
        let id = single_component(ws_dir.file_name().map(Path::new)?)?;
        let workspaces = ws_dir.parent()?;
        if workspaces.file_name()? != "workspaces" {
            return None;
        }
        let root = workspaces.parent()?;
        // 양쪽을 실경로로 맞춘다(macOS `/tmp` → `/private/tmp`). 없는 경로면 글자 그대로 비교한다.
        let norm = |p: &Path| {
            std::fs::canonicalize(p).unwrap_or_else(|_| p.components().collect::<PathBuf>())
        };
        let root = norm(root);
        let dev = if root == norm(&home.installed_root()) {
            false
        } else if root == norm(&home.dev_root()) {
            true
        } else {
            return None;
        };
        Some((Paths::new(home, dev), id))
    }

    pub fn root(&self) -> &Path {
        &self.root
    }
    pub fn is_dev(&self) -> bool {
        self.dev
    }

    pub fn core_sock(&self) -> PathBuf {
        self.root.join("core.sock")
    }
    pub fn core_lock(&self) -> PathBuf {
        self.root.join("core.lock")
    }
    pub fn core_json(&self) -> PathBuf {
        self.root.join("core.json")
    }
    pub fn settings_json(&self) -> PathBuf {
        self.root.join("settings.json")
    }
    pub fn logs_dir(&self) -> PathBuf {
        self.root.join("logs")
    }
    pub fn core_log(&self) -> PathBuf {
        self.logs_dir().join("core.log")
    }
    pub fn attachments_dir(&self) -> PathBuf {
        self.root.join("attachments")
    }
    pub fn trash_dir(&self) -> PathBuf {
        self.root.join("trash")
    }
    pub fn trash_session_dir(&self, session_id: &str) -> PathBuf {
        self.trash_dir().join(session_id)
    }
    pub fn trash_delete_json(&self, session_id: &str) -> PathBuf {
        self.trash_session_dir(session_id).join("delete.json")
    }
    pub fn cli_homes_dir(&self) -> PathBuf {
        self.root.join("cli-homes")
    }
    /// 요약용 격리 HOME 박스(agy·codex).
    pub fn cli_home(&self, harness: Harness) -> PathBuf {
        self.cli_homes_dir().join(harness.as_str())
    }
    pub fn model_scores_json(&self) -> PathBuf {
        self.root.join("model-scores.json")
    }
    /// '폴더 없음' 워크스페이스의 폴더(spec/02 2.9절).
    pub fn scratchpad_dir(&self) -> PathBuf {
        self.root.join("scratchpad")
    }
    /// 화면 종류별로 업데이트 안내를 마지막으로 판정한 버전(spec/02 2.10절).
    pub fn whats_new_json(&self) -> PathBuf {
        self.root.join("whats-new.json")
    }
    /// 그 버전 안내 문서를 푼 폴더.
    /// `whats-new/<제품>/<버전>/`(제품은 `extension` · `desktop`).
    pub fn whats_new_version_dir(&self, product: &str, version: &str) -> PathBuf {
        self.root.join("whats-new").join(product).join(version)
    }

    // ─── 장기 기억 ───
    pub fn global_dir(&self) -> PathBuf {
        self.root.join("global")
    }
    pub fn profile_dir(&self) -> PathBuf {
        self.global_dir().join("profiles").join("default")
    }
    pub fn profile_docs_dir(&self) -> PathBuf {
        self.profile_dir().join("docs")
    }
    pub fn profile_index(&self) -> PathBuf {
        self.profile_dir().join("index.md")
    }
    pub fn profile_json(&self) -> PathBuf {
        self.profile_dir().join("profile.json")
    }
    pub fn projects_dir(&self) -> PathBuf {
        self.global_dir().join("projects")
    }
    pub fn project_dir(&self, key: &str) -> PathBuf {
        self.projects_dir().join(key)
    }
    pub fn project_docs_dir(&self, key: &str) -> PathBuf {
        self.project_dir(key).join("docs")
    }
    pub fn project_index(&self, key: &str) -> PathBuf {
        self.project_dir(key).join("index.md")
    }
    pub fn project_profile_json(&self, key: &str) -> PathBuf {
        self.project_dir(key).join("profile.json")
    }
    pub fn project_workspaces_json(&self, key: &str) -> PathBuf {
        self.project_dir(key).join("workspaces.json")
    }
    pub fn backups_dir(&self) -> PathBuf {
        self.global_dir().join("backups")
    }
    /// `backups/migrate-<시각>/`.
    pub fn migrate_backup_dir(&self, stamp: &str) -> PathBuf {
        self.backups_dir().join(format!("migrate-{stamp}"))
    }
    pub fn memory_reads_jsonl(&self) -> PathBuf {
        self.global_dir().join("memory-reads.jsonl")
    }

    // ─── 워크스페이스 ───
    pub fn workspaces_dir(&self) -> PathBuf {
        self.root.join("workspaces")
    }
    pub fn workspace_dir(&self, workspace_id: &str) -> PathBuf {
        self.workspaces_dir().join(workspace_id)
    }
    pub fn workspace_json(&self, workspace_id: &str) -> PathBuf {
        self.workspace_dir(workspace_id).join("workspace.json")
    }
    pub fn ir_json(&self, workspace_id: &str) -> PathBuf {
        self.workspace_dir(workspace_id).join("ir.json")
    }
    pub fn turns_jsonl(&self, workspace_id: &str) -> PathBuf {
        self.workspace_dir(workspace_id).join("turns.jsonl")
    }
    pub fn archive_dir(&self, workspace_id: &str) -> PathBuf {
        self.workspace_dir(workspace_id).join("archive")
    }
    pub fn transcript_cursors(&self, workspace_id: &str) -> PathBuf {
        self.workspace_dir(workspace_id)
            .join(".transcriptCursors.json")
    }
    pub fn monitors_json(&self, workspace_id: &str) -> PathBuf {
        self.workspace_dir(workspace_id).join("monitors.json")
    }
    pub fn compaction_json(&self, workspace_id: &str) -> PathBuf {
        self.workspace_dir(workspace_id).join("compaction.json")
    }
    pub fn trees_dir(&self, workspace_id: &str) -> PathBuf {
        self.workspace_dir(workspace_id).join("trees")
    }
    pub fn tree_dir(&self, workspace_id: &str, name: &str) -> PathBuf {
        self.trees_dir(workspace_id).join(name)
    }
    /// 코드 색인. 격리 서브의 것은 `name`이 있다.
    pub fn code_graph_db(&self, workspace_id: &str, name: Option<&str>) -> PathBuf {
        self.workspace_dir(workspace_id)
            .join("code-graph")
            .join(format!("{}.sqlite", name.unwrap_or("main")))
    }
    pub fn orchestration_dir(&self, workspace_id: &str) -> PathBuf {
        self.workspace_dir(workspace_id).join("orchestration")
    }

    // ─── 세션 ───
    pub fn sessions_dir(&self, workspace_id: &str) -> PathBuf {
        self.workspace_dir(workspace_id).join("sessions")
    }
    /// 이 세션이 있는 워크스페이스. 하나로 정해지지 않으면 `None`이다. `session_id`는 경로 조각으로 쓸 수 있는 값이어야 한다.
    pub fn workspace_of_session(&self, session_id: &str) -> Option<String> {
        let mut found = std::fs::read_dir(self.workspaces_dir())
            .ok()?
            .flatten()
            .filter_map(|e| e.file_name().into_string().ok())
            .filter(|ws| !ws.starts_with('.') && self.session_dir(ws, session_id).is_dir());
        found.next().filter(|_| found.next().is_none())
    }
    pub fn session_dir(&self, workspace_id: &str, session_id: &str) -> PathBuf {
        self.sessions_dir(workspace_id).join(session_id)
    }
    pub fn replay_log(&self, workspace_id: &str, session_id: &str) -> PathBuf {
        self.session_dir(workspace_id, session_id)
            .join("replay.log")
    }
    pub fn replay_size_json(&self, workspace_id: &str, session_id: &str) -> PathBuf {
        self.session_dir(workspace_id, session_id)
            .join("replay-size.json")
    }
    pub fn turn_start_json(&self, workspace_id: &str, session_id: &str) -> PathBuf {
        self.session_dir(workspace_id, session_id)
            .join("turn-start.json")
    }
    pub fn turn_signal_json(&self, workspace_id: &str, session_id: &str) -> PathBuf {
        self.session_dir(workspace_id, session_id)
            .join("turn-signal.json")
    }
    pub fn hook_error_json(&self, workspace_id: &str, session_id: &str) -> PathBuf {
        self.session_dir(workspace_id, session_id)
            .join("hook-error.json")
    }
    pub fn report_read_json(&self, workspace_id: &str, session_id: &str) -> PathBuf {
        self.session_dir(workspace_id, session_id)
            .join("report-read.json")
    }
    /// 서브 세션의 턴 기록.
    pub fn session_turns_jsonl(&self, workspace_id: &str, session_id: &str) -> PathBuf {
        self.session_dir(workspace_id, session_id)
            .join("turns.jsonl")
    }
    pub fn session_transcript_cursors(&self, workspace_id: &str, session_id: &str) -> PathBuf {
        self.session_dir(workspace_id, session_id)
            .join(".transcriptCursors.json")
    }
    /// claude 지시문 파일.
    pub fn claude_instructions_md(&self, workspace_id: &str, session_id: &str) -> PathBuf {
        self.session_dir(workspace_id, session_id)
            .join("ergane-instructions.md")
    }
    /// agy 지시문 폴더(`--add-dir`로 넘긴다).
    pub fn agy_instructions_dir(&self, workspace_id: &str, session_id: &str) -> PathBuf {
        self.session_dir(workspace_id, session_id).join("agy")
    }
    pub fn agy_gemini_md(&self, workspace_id: &str, session_id: &str) -> PathBuf {
        self.agy_instructions_dir(workspace_id, session_id)
            .join("GEMINI.md")
    }
}

/// 경로 조각 하나(`.`·`..`·구분자 없음)만 받는다.
fn single_component(p: &Path) -> Option<String> {
    let mut comps = p.components();
    match (comps.next(), comps.next()) {
        (Some(Component::Normal(c)), None) => c.to_str().map(str::to_owned),
        _ => None,
    }
}

pub fn register(_r: &mut Registry) {}

#[cfg(test)]
mod tests {
    use super::*;

    // 잡는 결함: CLI·훅이 저장소 루트 밖이나 `workspaces/<id>` 모양이 아닌 폴더를 받아 엉뚱한 소켓에 붙는다(spec/03 4절).
    #[test]
    fn ws_dir_must_be_workspace_under_a_root() {
        let home = HomeEnv::isolated(Path::new("/h"));
        let (p, id) =
            Paths::from_ws_dir(&home, Path::new("/h/ergane/workspaces/app-1a2b")).unwrap();
        assert_eq!((p.is_dev(), id.as_str()), (false, "app-1a2b"));
        assert_eq!(p.core_sock(), Path::new("/h/ergane/core.sock"));
        let (p, _) =
            Paths::from_ws_dir(&home, Path::new("/h/ergane/dev/workspaces/app-1a2b")).unwrap();
        assert_eq!(p.core_sock(), Path::new("/h/ergane/dev/core.sock"));
        assert!(Paths::from_ws_dir(&home, Path::new("/elsewhere/ergane/workspaces/x")).is_none());
        assert!(Paths::from_ws_dir(&home, Path::new("/h/ergane/workspaces/x/sessions")).is_none());
        assert!(Paths::from_ws_dir(&home, Path::new("/h/ergane/workspaces/..")).is_none());
    }
}
