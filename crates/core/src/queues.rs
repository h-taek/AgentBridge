//! 쓰기 줄(spec/03 6.4절). 대상별로 한 번에 하나씩 쓰게 줄을 세운다.
//!
//! 잡는 순서: 세션 줄 → 워크스페이스 줄 → (기억 | 모델표 | 설정 줄).
//! - 세션 줄을 쥔 채 워크스페이스 줄을 잡을 수 있고, 그 반대는 안 된다.
//! - 기억·모델표·설정 줄은 앞의 줄을 쥔 채로 잡을 수 있다. 셋 중 하나를 쥔 동안에는 다른 줄을 잡지 않는다.
//! - 같은 종류의 줄 둘(세션 둘, 워크스페이스 둘)을 겹쳐 잡지 않는다. 쥔 줄을 다시 잡는 것도 위반이다.
//!
//! 순서를 어기면 잠그지 않고 `failed`를 돌려준다(개발·배포 빌드 모두).
//!
//! 검사는 같은 작업(task) 안의 중첩만 본다. 그래서:
//! - 줄 안에서 새 작업을 띄워 그 완료를 기다리면 안 된다. 꼭 그래야 하면 `LockCtx::current()`를 넘기고 새 작업을
//!   `ctx.scope(fut)`로 감싼다. 그러면 그 작업이 쥔 줄을 다시 잡으려 할 때 위반으로 거절된다.
//! - 줄을 놓은 뒤에 시작할 일(기다리지 않는 일)은 그냥 띄운다. 쥔 줄을 물려받지 않는다.
//! - 한 작업 안에서 `join!` 등으로 줄 둘을 동시에 잡지 않는다(서로의 점유를 보지 못한다).

use std::cell::RefCell;
use std::collections::HashMap;
use std::future::Future;
use std::sync::{Arc, Mutex};

use crate::error::CoreError;

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
enum Rank {
    Session = 0,
    Workspace = 1,
    Leaf = 2,
}

#[derive(Debug, Clone, PartialEq, Eq, Hash)]
enum Key {
    Session(String),
    Workspace(String),
    Memory,
    ModelScores,
    Settings,
}

impl Key {
    fn rank(&self) -> Rank {
        match self {
            Key::Session(_) => Rank::Session,
            Key::Workspace(_) => Rank::Workspace,
            Key::Memory | Key::ModelScores | Key::Settings => Rank::Leaf,
        }
    }
}

tokio::task_local! {
    static HELD: RefCell<Vec<Key>>;
}

#[derive(Default)]
pub struct Queues {
    lanes: Mutex<HashMap<Key, Arc<tokio::sync::Mutex<()>>>>,
}

/// 줄 하나. `run`에 넘긴 일을 그 줄에서 차례로 한다.
#[derive(Clone)]
pub struct Lane {
    key: Key,
    lock: Arc<tokio::sync::Mutex<()>>,
}

impl Queues {
    pub fn new() -> Self {
        Self::default()
    }

    fn lane(&self, key: Key) -> Lane {
        let mut lanes = self.lanes.lock().expect("queues lock");
        let lock = lanes.entry(key.clone()).or_default().clone();
        Lane { key, lock }
    }

    /// 워크스페이스 줄: `workspace.json`·`ir.json`·`turns.jsonl`·스냅샷·cursor.
    pub fn workspace(&self, workspace_id: &str) -> Lane {
        self.lane(Key::Workspace(workspace_id.to_owned()))
    }

    /// 세션 줄: 세션 하나의 create·open·detach·focus·delete.
    pub fn session(&self, session_id: &str) -> Lane {
        self.lane(Key::Session(session_id.to_owned()))
    }

    /// 기억 줄: `global/` 아래 전부.
    pub fn memory(&self) -> Lane {
        self.lane(Key::Memory)
    }

    /// 모델표 줄: `model-scores.json`.
    pub fn model_scores(&self) -> Lane {
        self.lane(Key::ModelScores)
    }

    /// 설정 줄: `settings.json`.
    pub fn settings(&self) -> Lane {
        self.lane(Key::Settings)
    }
}

impl Lane {
    /// 줄을 잡고 `f`가 만든 일을 끝까지 한 뒤 놓는다. 순서를 어기면 잡지 않고 `failed`.
    pub async fn run<F, Fut, T>(&self, f: F) -> Result<T, CoreError>
    where
        F: FnOnce() -> Fut,
        Fut: Future<Output = T>,
    {
        let mut held = LockCtx::current().held;
        if let Some(bad) = held.iter().find(|k| k.rank() >= self.key.rank()) {
            let msg = format!(
                "쓰기 줄 순서 위반: {:?}을 쥔 채 {:?}을 잡으려 했다",
                bad, self.key
            );
            tracing::error!("{msg}");
            return Err(CoreError::failed(msg));
        }
        held.push(self.key.clone());
        let lock = self.lock.clone();
        Ok(HELD
            .scope(RefCell::new(held), async move {
                let _guard = lock.lock().await;
                f().await
            })
            .await)
    }
}

/// 지금 작업이 쥔 줄. 줄 안에서 띄운 작업의 완료를 기다려야 할 때 그 작업에 넘긴다.
#[derive(Debug, Clone, Default)]
pub struct LockCtx {
    held: Vec<Key>,
}

impl LockCtx {
    pub fn current() -> LockCtx {
        LockCtx {
            held: HELD.try_with(|h| h.borrow().clone()).unwrap_or_default(),
        }
    }

    /// `fut`를 이 문맥(쥔 줄)을 물려받은 채로 돌린다.
    pub async fn scope<T>(self, fut: impl Future<Output = T>) -> T {
        HELD.scope(RefCell::new(self.held), fut).await
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    // 잡는 결함(검토 8): 순서 위반·같은 줄 재획득에서 잠금을 기다려 교착하거나, 띄운 작업이 쥔 줄을 모른다.
    #[tokio::test]
    async fn lock_order_is_refused() {
        let q = Arc::new(Queues::new());
        // 허용: 세션 → 워크스페이스 → 기억.
        let q2 = q.clone();
        let ok = q
            .session("s1")
            .run(|| async move {
                let q3 = q2.clone();
                q2.workspace("w1")
                    .run(|| async move { q3.memory().run(|| async {}).await })
                    .await
            })
            .await;
        assert!(matches!(ok, Ok(Ok(Ok(())))));

        // 금지: 워크스페이스 → 세션, 기억 → 설정, 같은 세션 줄 다시.
        let q2 = q.clone();
        let r = q
            .workspace("w1")
            .run(|| async move { q2.session("s1").run(|| async {}).await })
            .await
            .unwrap();
        assert!(r.is_err());
        let q2 = q.clone();
        let r = q
            .memory()
            .run(|| async move { q2.settings().run(|| async {}).await })
            .await
            .unwrap();
        assert!(r.is_err());
        let q2 = q.clone();
        let r = q
            .session("s1")
            .run(|| async move { q2.session("s1").run(|| async {}).await })
            .await
            .unwrap();
        assert!(r.is_err(), "쥔 줄을 다시 잡으면 위반이다");

        // 줄 안에서 띄운 작업이 문맥을 물려받으면 같은 줄 재획득을 거절한다.
        let q2 = q.clone();
        let r = q
            .workspace("w1")
            .run(|| async move {
                let ctx = LockCtx::current();
                let q3 = q2.clone();
                tokio::spawn(ctx.scope(async move { q3.workspace("w1").run(|| async {}).await }))
                    .await
                    .unwrap()
            })
            .await
            .unwrap();
        assert!(r.is_err());
    }
}
