//! core 인스턴스별 훅 상태(`HookIssue`), `hooks.changed` 발행,
//! `hook-failed`·`codex-hooks-trust` 알림과 설치 직렬화 잠금(spec/03 5.5·10.2절).

use std::collections::{BTreeMap, HashMap};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, LazyLock, Mutex};

use crate::core::{Core, NewNotice, WeakCore};
use crate::harness::Harness;
use crate::protocol::{Event, NoticeButton, NoticeKind, Text, notice_action_id};
use crate::types::{HookIssue, HookIssueKind};

const CODEX_HOOKS_TRUST_KEY: &str = "codex-hooks-trust";
pub const CODEX_HOOKS_TRUST_MESSAGE: &str =
    "Codex 터미널에서 `/hooks`를 입력하고 신뢰를 승인하면 세션 상태와 기록이 이어집니다.";

fn issue_order(kind: HookIssueKind) -> u8 {
    match kind {
        HookIssueKind::Install => 0,
        HookIssueKind::Runtime => 1,
    }
}

/// 종류, 로그의 국문, 화면의 문구.
type Issue = (HookIssueKind, String, Text);

#[derive(Default)]
pub(crate) struct CoreInstallState {
    /// 전역 설정 파일(훅·스킬·규칙) 설치·수리를 직렬화한다. `Queues`와 독립이라 어느 줄에서든 부를 수 있다.
    pub install_lock: tokio::sync::Mutex<()>,
    issues: Mutex<BTreeMap<(Harness, u8), Issue>>,
    codex_trust_notified: AtomicBool,
}

type CoreStateEntry = (WeakCore, Arc<CoreInstallState>);
type CoreStateMap = HashMap<usize, CoreStateEntry>;

static STATES: LazyLock<Mutex<CoreStateMap>> = LazyLock::new(|| Mutex::new(HashMap::new()));

pub(crate) fn state_for(core: &Core) -> Arc<CoreInstallState> {
    let key = Arc::as_ptr(&core.0) as usize;
    let mut map = STATES.lock().expect("install state map");
    map.retain(|_, (w, _)| w.upgrade().is_some());
    if let Some((w, s)) = map.get(&key)
        && w.upgrade().is_some()
    {
        return s.clone();
    }
    let s = Arc::new(CoreInstallState::default());
    map.insert(key, (core.downgrade(), s.clone()));
    s
}

pub(crate) fn drop_state_for(core: &Core) {
    let key = Arc::as_ptr(&core.0) as usize;
    STATES.lock().expect("install state map").remove(&key);
}

fn hook_failed_standing_key(harness: Harness) -> String {
    format!("hook-failed:{harness}")
}

/// 화면이 보일 문장. 이유는 실패한 오류의 문구를 안에 넣고, 문구가 없으면 로그를 보라고 한다.
fn issue_text(harness: Harness, kind: HookIssueKind, cause: Option<Text>) -> Text {
    let mut args = BTreeMap::from([("reason".to_owned(), "@hook.see-log".to_owned())]);
    if let Some(cause) = cause {
        args.extend(cause.args);
        args.insert("reason".to_owned(), format!("@{}", cause.code));
    }
    args.insert("harness".to_owned(), harness.to_string());
    Text {
        code: match kind {
            HookIssueKind::Install => "hook.install-failed",
            HookIssueKind::Runtime => "hook.run-failed",
        }
        .to_owned(),
        args,
    }
}

fn build_hook_failed_notice(
    harness: Harness,
    kind: HookIssueKind,
    reason: &str,
    text: Text,
) -> NewNotice {
    let stage = match kind {
        HookIssueKind::Install => "설치",
        HookIssueKind::Runtime => "실행",
    };
    NewNotice {
        kind: NoticeKind::HookFailed,
        harness: Some(harness),
        message: format!("{harness} 훅 {stage}에 실패했다: {reason}"),
        text,
        actions: vec![NoticeButton {
            id: notice_action_id::REINSTALL.into(),
            label: "다시 설치".into(),
        }],
    }
}

fn sync_hook_failed_notice(core: &Core, state: &CoreInstallState, harness: Harness) {
    let active = {
        let issues = state.issues.lock().expect("hook issues");
        issues
            .get(&(harness, issue_order(HookIssueKind::Install)))
            .or_else(|| issues.get(&(harness, issue_order(HookIssueKind::Runtime))))
            .cloned()
    };
    let key = hook_failed_standing_key(harness);
    match active {
        Some((kind, reason, text)) => {
            core.set_standing_notice(
                &key,
                Some(build_hook_failed_notice(harness, kind, &reason, text)),
            );
        }
        None => {
            core.set_standing_notice(&key, None);
        }
    }
}

/// 훅 문제를 기록만 한다(이벤트·알림 없음). 기록이 바뀌었으면 `true`.
pub(crate) fn set_issue_quiet(
    core: &Core,
    harness: Harness,
    kind: HookIssueKind,
    reason: String,
    cause: Option<Text>,
) -> bool {
    let text = issue_text(harness, kind, cause);
    let state = state_for(core);
    let mut issues = state.issues.lock().expect("hook issues");
    let prev = issues.insert((harness, issue_order(kind)), (kind, reason.clone(), text));
    prev.as_ref().map(|(_, r, _)| r.as_str()) != Some(reason.as_str())
}

/// 훅 문제 기록 하나를 지우기만 한다. 지운 것이 있으면 `true`.
pub(crate) fn remove_issue_quiet(core: &Core, harness: Harness, kind: HookIssueKind) -> bool {
    state_for(core)
        .issues
        .lock()
        .expect("hook issues")
        .remove(&(harness, issue_order(kind)))
        .is_some()
}

/// 하니스의 모든 훅 문제 기록(`Install`·`Runtime`)을 지우기만 한다. 지운 것이 있으면 `true`.
pub(crate) fn remove_all_issues_quiet(core: &Core, harness: Harness) -> bool {
    let state = state_for(core);
    let mut issues = state.issues.lock().expect("hook issues");
    let a = issues
        .remove(&(harness, issue_order(HookIssueKind::Install)))
        .is_some();
    let b = issues
        .remove(&(harness, issue_order(HookIssueKind::Runtime)))
        .is_some();
    a || b
}

pub(crate) fn emit_hooks_changed(core: &Core) {
    core.emit_all(Event::HooksChanged);
}

/// 기록 상태에 맞춰 `hook-failed` standing 알림을 올리거나 내린다.
pub(crate) fn sync_hook_failed_notice_for(core: &Core, harness: Harness) {
    let state = state_for(core);
    sync_hook_failed_notice(core, &state, harness);
}

/// 훅 설치·실행 실패를 기록하고, 상태가 바뀌었으면 `hooks.changed`를, 그리고 `hook-failed` 알림을 보낸다.
pub fn record_hook_issue(
    core: &Core,
    harness: Harness,
    kind: HookIssueKind,
    reason: impl Into<String>,
) {
    if set_issue_quiet(core, harness, kind, reason.into(), None) {
        emit_hooks_changed(core);
    }
    sync_hook_failed_notice_for(core, harness);
}

/// 해당 하니스·종류의 훅 실패 기록을 지운다. 바뀌었으면 `hooks.changed`를 보내고 알림도 갱신한다.
pub fn clear_hook_issue(core: &Core, harness: Harness, kind: HookIssueKind) {
    if remove_issue_quiet(core, harness, kind) {
        emit_hooks_changed(core);
        sync_hook_failed_notice_for(core, harness);
    }
}

/// 해당 하니스의 모든 훅 실패(`Install`·`Runtime`)를 지운다(`install.repair` 성공 시).
pub fn clear_all_hook_issues_for_harness(core: &Core, harness: Harness) {
    if remove_all_issues_quiet(core, harness) {
        emit_hooks_changed(core);
    }
    core.set_standing_notice(&hook_failed_standing_key(harness), None);
}

/// 현재 보관 중인 훅 문제 전체(`install.status`·`context.get`용).
pub fn hook_issues(core: &Core) -> Vec<HookIssue> {
    let state = state_for(core);
    let issues = state.issues.lock().expect("hook issues");
    issues
        .iter()
        .map(|(&(harness, _), (kind, reason, text))| HookIssue {
            harness,
            kind: *kind,
            reason: reason.clone(),
            text: Some(text.clone()),
        })
        .collect()
}

/// codex 훅 신뢰 안내 알림을 이 core 수명 동안 최대 한 번 보낸다(spec/03 5.5절).
/// 보냈으면 `true`를 돌려준다.
pub fn emit_codex_hooks_trust_once(core: &Core) -> bool {
    let state = state_for(core);
    if state.codex_trust_notified.swap(true, Ordering::SeqCst) {
        return false;
    }
    core.set_standing_notice(
        CODEX_HOOKS_TRUST_KEY,
        Some(NewNotice {
            kind: NoticeKind::CodexHooksTrust,
            harness: Some(Harness::Codex),
            message: CODEX_HOOKS_TRUST_MESSAGE.into(),
            text: Text::new("codex.trust-hooks", []),
            actions: vec![NoticeButton {
                id: notice_action_id::MUTE.into(),
                label: "다시 보지 않기".into(),
            }],
        }),
    );
    true
}

/// 화면이 `codex-hooks-trust`의 '다시 보지 않기'를 눌렀을 때 standing 알림을 내린다.
pub(crate) fn mute_codex_hooks_trust(core: &Core) {
    state_for(core)
        .codex_trust_notified
        .store(true, Ordering::SeqCst);
    core.set_standing_notice(CODEX_HOOKS_TRUST_KEY, None);
}
