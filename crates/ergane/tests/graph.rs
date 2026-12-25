//! `ergane graph`: 진짜 색인 프로세스로 끝까지(spec/02 4.16절).

mod common;

use std::path::Path;
use std::process::{Child, Stdio};
use std::time::{Duration, Instant};

struct Serve(Child);

impl Drop for Serve {
    fn drop(&mut self) {
        // 도는 색인도 함께 끝나게 정상 종료시킨다.
        unsafe { libc::kill(self.0.id() as i32, libc::SIGTERM) };
        let _ = self.0.wait();
    }
}

// 잡는 결함: 격리 서브가 자기 worktree가 아니라 원본 폴더의 코드로 답을 받는다. 메인이 서브의 코드로 답을 받는다.
#[test]
fn an_isolated_sub_asks_about_its_own_worktree() {
    let home = common::temp_home();
    let h = home.path();
    let exe = common::install_into(h);
    let (repo, ws) = (h.join("repo"), h.join("ergane/workspaces/repo-1a2b"));
    let tree = ws.join("trees/sub-1");
    let write = |dir: &Path, text: &str| {
        std::fs::create_dir_all(dir).unwrap();
        std::fs::write(dir.join("a.py"), text).unwrap();
    };
    write(
        &repo,
        "def low():\n    pass\n\ndef main_only():\n    low()\n",
    );
    write(
        &tree,
        "def low():\n    pass\n\ndef sub_only():\n    low()\n",
    );
    let at = "2026-12-26T00:00:00.000Z";
    let session = |id: &str| serde_json::json!({ "sessionId": id, "model": "claude", "modelSessionId": null, "createdAt": at, "kind": "cli" });
    let mut sub = session("sub");
    sub["parentSessionId"] = "main".into();
    sub["agentName"] = "sub-1".into();
    let doc = serde_json::json!({
        "workspaceId": "repo-1a2b", "title": "repo", "createdAt": at, "updatedAt": at,
        "workspacePath": repo, "sessions": [session("main"), sub],
    });
    std::fs::write(ws.join("workspace.json"), doc.to_string()).unwrap();

    let _core = Serve(
        common::command_at(&exe, h)
            .arg("serve")
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .unwrap(),
    );
    let deadline = Instant::now() + Duration::from_secs(5);
    while !h.join("ergane/core.json").exists() {
        assert!(Instant::now() < deadline, "core가 5초 안에 떠야 한다");
        std::thread::sleep(Duration::from_millis(20));
    }
    let callers = |session: &str| {
        let out = common::command_at(&exe, h)
            .args(["graph", "callers", "low"])
            .env("ERGANE_WS_DIR", &ws)
            .env("ERGANE_WS_SESSION", session)
            .output()
            .unwrap();
        (
            out.status.code(),
            String::from_utf8_lossy(&[out.stdout, out.stderr].concat()).into_owned(),
        )
    };
    let main = (Some(0), "a.py:5  function main_only\n".to_owned());
    assert_eq!(callers("main"), main);
    assert_eq!(
        callers("sub"),
        (Some(0), "a.py:5  function sub_only\n".to_owned())
    );
    assert_eq!(callers("main"), main);
}
