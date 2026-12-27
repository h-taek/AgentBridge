//! Hermes 화면마다 지금 보는 대화(`~/ergane/hermes-tabs/<Ergane 세션 id>`, spec/03 10.5절).
//!
//! 화면이 `/new`나 `/resume`으로 대화를 바꾸면 화면 쪽이 이 파일을 고친다. 클래식은 플러그인이 쓰고, TUI는 자기 임시
//! 파일에 쓰므로 그 파일로 가는 심링크를 둔다.

use std::path::{Path, PathBuf};
use std::time::Duration;

use serde_json::{Value, json};
use tokio::process::Command;

use crate::fsutil::atomic_write;
use crate::paths::HomeEnv;
use crate::proc;

const TUI_FILE_ENV: &str = "HERMES_TUI_ACTIVE_SESSION_FILE=";
const PS_LIMIT: Duration = Duration::from_secs(5);
/// TUI가 뜨기를 기다리는 간격들. 클래식 화면에는 이 변수가 없어 끝까지 찾지 못한다.
const LOOKS: [Duration; 7] = [
    Duration::from_millis(300),
    Duration::from_millis(300),
    Duration::from_millis(600),
    Duration::from_millis(1200),
    Duration::from_millis(2400),
    Duration::from_millis(4800),
    Duration::from_millis(9600),
];

/// 화면을 띄우기 전에 처음 볼 대화를 적는다.
pub(crate) fn open(home: &HomeEnv, session: &str, conversation: &str) -> std::io::Result<()> {
    let dir = home.hermes_tabs_dir();
    std::fs::create_dir_all(&dir)?;
    // 앞 화면이 남긴 심링크를 따라가 쓰지 않는다.
    close(home, session);
    let body = json!({ "session_id": conversation }).to_string();
    atomic_write(&dir.join(session), body.as_bytes())
}

pub(crate) fn close(home: &HomeEnv, session: &str) {
    let _ = std::fs::remove_file(home.hermes_tabs_dir().join(session));
}

/// 화면이 TUI면 TUI가 쓰는 파일로 잇는다. `pid`는 화면 프로세스다.
pub(crate) async fn follow_tui(home: &HomeEnv, session: &str, pid: u32, ended: impl Fn() -> bool) {
    let link = home.hermes_tabs_dir().join(session);
    for wait in LOOKS {
        tokio::time::sleep(wait).await;
        if ended() {
            return;
        }
        let Some(file) = tui_file(pid).await else {
            continue;
        };
        let draft = link.with_file_name(format!(".{session}.link"));
        let _ = std::fs::remove_file(&draft);
        let linked =
            std::os::unix::fs::symlink(&file, &draft).and_then(|()| std::fs::rename(&draft, &link));
        if let Err(e) = linked {
            tracing::warn!(session, "Hermes TUI의 대화 파일을 잇지 못했다: {e}");
        }
        // 찾는 사이 끝났으면 `close`가 이미 지나갔다.
        if ended() {
            close(home, session);
        }
        return;
    }
}

/// `pid` 아래 프로세스의 환경에서 TUI의 대화 파일을 찾는다.
async fn tui_file(pid: u32) -> Option<PathBuf> {
    let ps = async |args: &[&str]| {
        let mut command = Command::new("ps");
        command.args(args);
        let out = proc::capture(&mut command, PS_LIMIT).await.ok()?;
        Some(String::from_utf8_lossy(&out.stdout).into_owned())
    };
    let table = ps(&["-axo", "pid=,ppid="]).await?;
    let pairs: Vec<(u32, u32)> = table
        .lines()
        .filter_map(|line| {
            let mut ids = line.split_whitespace().map(|n| n.parse().ok());
            Some((ids.next()??, ids.next()??))
        })
        .collect();
    let mut family = vec![pid];
    let mut at = 0;
    while let Some(parent) = family.get(at).copied() {
        family.extend(pairs.iter().filter(|p| p.1 == parent).map(|p| p.0));
        at += 1;
    }
    let ids: Vec<String> = family.iter().map(u32::to_string).collect();
    let shown = ps(&["eww", "-o", "command=", "-p", &ids.join(",")]).await?;
    shown
        .split_whitespace()
        .find_map(|word| word.strip_prefix(TUI_FILE_ENV))
        .map(PathBuf::from)
}

/// 이 대화를 지금 보는 세션. 여럿이면 대화를 만든 세션(`maker`), 그것도 아니면 가장 최근에 옮겨 온 세션이다.
pub fn viewer(home: &HomeEnv, conversation: &str, maker: Option<&str>) -> Option<String> {
    let mut viewers: Vec<_> = std::fs::read_dir(home.hermes_tabs_dir())
        .ok()?
        .flatten()
        .filter_map(|entry| {
            let name = entry.file_name().into_string().ok()?;
            let path = entry.path();
            (shown(&path)? == conversation).then(|| {
                (
                    std::fs::metadata(&path).and_then(|m| m.modified()).ok(),
                    name,
                )
            })
        })
        .collect();
    viewers.sort();
    match viewers.iter().find(|v| Some(v.1.as_str()) == maker) {
        Some(made) => Some(made.1.clone()),
        None => viewers.pop().map(|v| v.1),
    }
}

/// TUI는 파일을 비운 뒤 다시 쓴다. 그 사이에 읽었으면 한 번 더 읽는다.
fn shown(path: &Path) -> Option<String> {
    let read = || {
        let body: Value = serde_json::from_slice(&std::fs::read(path).ok()?).ok()?;
        body["session_id"].as_str().map(str::to_owned)
    };
    read().or_else(|| {
        std::thread::sleep(Duration::from_millis(20));
        read()
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    // 잡는 결함: 화면에서 `/resume`으로 옮긴 대화의 CLI 호출이 다른 탭의 것으로 처리된다.
    // 기대값 출처: spec/03 10.5절.
    #[test]
    fn the_maker_wins_then_the_latest_viewer() {
        let dir = tempfile::tempdir().unwrap();
        let home = HomeEnv::isolated(dir.path());
        for name in ["maker", "early", "late", "other"] {
            let chat = if name == "other" { "elsewhere" } else { "chat" };
            open(&home, name, chat).unwrap();
        }
        let early = std::fs::File::open(home.hermes_tabs_dir().join("early")).unwrap();
        early.set_modified(std::time::UNIX_EPOCH).unwrap();
        let late = std::fs::File::open(home.hermes_tabs_dir().join("late")).unwrap();
        late.set_modified(std::time::SystemTime::now() + Duration::from_secs(9))
            .unwrap();
        let of = |chat, maker| viewer(&home, chat, maker);
        assert_eq!(of("chat", Some("maker")).as_deref(), Some("maker"));
        assert_eq!(of("chat", Some("closed")).as_deref(), Some("late"));
        assert_eq!(of("unseen", Some("maker")), None);
    }
}
