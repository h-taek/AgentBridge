//! 설정 파일 통합 시험(spec/03 9절): 깨진 파일, patch의 모르는 키 보존, migrate, 편집기 수정 반영.

mod common;

use std::time::Duration;

use common::{TestCore, kind};
use serde_json::{Value, json};

fn read(t: &TestCore) -> String {
    std::fs::read_to_string(t.core.paths().settings_json()).unwrap()
}

/// 설정 파일을 미리 두고 core를 띄운다.
async fn start_with_file(body: &str) -> TestCore {
    let home = tempfile::Builder::new()
        .prefix("ab")
        .tempdir_in(ergane_platform::testing::short_tmp())
        .unwrap();
    let root = home.path().join("ergane");
    std::fs::create_dir_all(&root).unwrap();
    std::fs::write(root.join("settings.json"), body).unwrap();
    let core = ergane_core::Core::start_in_process(home.path(), false)
        .await
        .unwrap();
    TestCore { home, core }
}

// 잡는 결함: 깨진 파일에서 기본값을 쓰지 않거나, 알리지 않거나, `set`이 깨진 파일을 덮어 사용자 내용을 잃는다.
#[tokio::test]
async fn broken_file_uses_defaults_notifies_and_rejects_set() {
    let broken = "{ \"refine.policy\": \"off\", ";
    let t = start_with_file(broken).await;
    let mut h = t.host().await;
    let notice = h
        .next_event_named("notice", Duration::from_secs(5))
        .await
        .expect("settings-invalid 알림");
    assert_eq!(notice["params"]["kind"], "settings-invalid");

    let got = h.request("settings.get", json!({})).await.unwrap();
    assert_eq!(got["values"]["refine.policy"], "active");
    assert_eq!(got["errors"].as_array().unwrap().len(), 1);

    let e = h
        .request(
            "settings.set",
            json!({ "patch": { "refine.policy": "priority" } }),
        )
        .await
        .unwrap_err();
    assert_eq!(kind(&e), "invalid");
    assert_eq!(read(&t), broken, "깨진 파일을 덮어쓰면 안 된다");
}

// 잡는 결함: `set`이 파일을 통째로 다시 써 사용자가 둔 모르는 키를 지운다.
#[tokio::test]
async fn set_preserves_unknown_keys() {
    let t = start_with_file(r#"{"x.mine": {"a": 1}, "refine.policy": "off"}"#).await;
    let mut h = t.host().await;
    h.request(
        "settings.set",
        json!({ "patch": { "turns.assistantDetail": "full" } }),
    )
    .await
    .unwrap();
    let file: Value = serde_json::from_str(&read(&t)).unwrap();
    assert_eq!(file["x.mine"], json!({ "a": 1 }));
    assert_eq!(file["refine.policy"], "off");
    assert_eq!(file["turns.assistantDetail"], "full");
    // 범위 밖 값은 거절하고 쓰지 않는다.
    let e = h
        .request(
            "settings.set",
            json!({ "patch": { "memory.maxArchiveSnapshots": 101 } }),
        )
        .await
        .unwrap_err();
    assert_eq!(kind(&e), "invalid");
    assert!(!read(&t).contains("maxArchiveSnapshots"));
}

// 잡는 결함: 익스텐션의 옛 설정 이전이 이미 있는 파일을 덮는다.
#[tokio::test]
async fn migrate_only_when_file_missing() {
    let t = TestCore::start().await;
    let mut h = t.host().await;
    let r = h
        .request(
            "settings.migrate",
            json!({ "values": { "refine.policy": "fixed" } }),
        )
        .await
        .unwrap();
    assert_eq!(r["written"], true);
    let before = read(&t);
    let r = h
        .request(
            "settings.migrate",
            json!({ "values": { "refine.policy": "off" } }),
        )
        .await
        .unwrap();
    assert_eq!(r["written"], false);
    assert_eq!(read(&t), before);
}

// 잡는 결함: 편집기로 고친 설정이 core에 반영되지 않는다(감시가 파일만 보다 rename 저장을 놓치는 경우 포함).
#[tokio::test]
async fn editor_change_is_picked_up() {
    let t = TestCore::start().await;
    let mut h = t.host().await;
    let tmp = t.core.paths().root().join("settings.json.editor");
    std::fs::write(&tmp, r#"{"refine.policy": "priority"}"#).unwrap();
    std::fs::rename(&tmp, t.core.paths().settings_json()).unwrap();
    h.next_event_named("settings.changed", Duration::from_secs(10))
        .await
        .expect("settings.changed");
    let got = h.request("settings.get", json!({})).await.unwrap();
    assert_eq!(got["values"]["refine.policy"], "priority");
}

// 잡는 결함(검토 12): migrate가 값 검증을 건너뛰어 범위 밖 값을 파일에 쓴다.
#[tokio::test]
async fn migrate_validates_values() {
    let t = TestCore::start().await;
    let mut h = t.host().await;
    let e = h
        .request(
            "settings.migrate",
            json!({ "values": { "memory.maxArchiveSnapshots": 1000 } }),
        )
        .await
        .unwrap_err();
    assert_eq!(kind(&e), "invalid");
    assert!(!t.core.paths().settings_json().exists());
}

// 잡는 결함(spec/03 9절): JSON으로는 읽히는 파일에 틀린 값이 있을 때 알림이 가지 않거나, 틀린 키 하나 때문에 멀쩡한 키까지
// 기본값으로 돌아가거나, `set`이 파일을 거절한다(깨진 파일이 아니므로 쓸 수 있어야 한다).
#[tokio::test]
async fn wrong_value_in_a_valid_file_notifies_and_only_that_key_falls_back() {
    let t = start_with_file(
        r#"{"refine.policy": "sometimes", "turns.assistantDetail": "full", "x.mine": 1}"#,
    )
    .await;
    let mut h = t.host().await;
    let notice = h
        .next_event_named("notice", Duration::from_secs(5))
        .await
        .expect("settings-invalid 알림");
    assert_eq!(notice["params"]["kind"], "settings-invalid");

    let got = h.request("settings.get", json!({})).await.unwrap();
    assert_eq!(got["values"]["refine.policy"], "active", "틀린 키는 기본값");
    assert_eq!(
        got["values"]["turns.assistantDetail"], "full",
        "멀쩡한 키는 그대로"
    );
    let errors = got["errors"].as_array().unwrap();
    assert_eq!(errors.len(), 1);
    assert!(errors[0].to_string().contains("refine.policy"));

    h.request(
        "settings.set",
        json!({ "patch": { "memory.maxArchiveSnapshots": 7 } }),
    )
    .await
    .expect("틀린 값만 있는 파일에는 쓸 수 있다");
    assert!(read(&t).contains("x.mine"), "모르는 키는 그대로");
}
