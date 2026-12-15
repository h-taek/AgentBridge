//! 쓰기 줄(spec/03 6.4절). 대상별로 한 번에 하나씩 쓰게 줄을 세운다.
//!
//! 잡는 순서: 세션 줄 → 워크스페이스 줄 → (기억 | 모델표 | 설정 줄).
//! - 세션 줄을 쥔 채 워크스페이스 줄을 잡을 수 있고, 그 반대는 안 된다.
//! - 기억·모델표·설정 줄은 앞의 줄을 쥔 채로 잡을 수 있다. 셋 중 하나를 쥔 동안에는 다른 줄을 잡지 않는다.
//! - 같은 종류의 줄 둘(세션 둘, 워크스페이스 둘)을 겹쳐 잡지 않는다.
//!
//! 순서를 어기면 개발 빌드(시험)에서는 패닉으로, 배포 빌드에서는 로그로 알린다.
//! 검사는 같은 작업(task) 안에서 겹쳐 잡은 것만 본다.

use std::cell::RefCell;
use std::collections::HashMap;
use std::future::Future;
use std::sync::{Arc, Mutex};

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
    /// 줄을 잡고 `f`가 만든 일을 끝까지 한 뒤 놓는다.
    pub async fn run<F, Fut, T>(&self, f: F) -> T
    where
        F: FnOnce() -> Fut,
        Fut: Future<Output = T>,
    {
        let mut held = HELD.try_with(|h| h.borrow().clone()).unwrap_or_default();
        if let Some(bad) = held.iter().find(|k| k.rank() >= self.key.rank()) {
            let msg = format!("쓰기 줄 순서 위반: {:?}을 쥔 채 {:?}을 잡으려 했다", bad, self.key);
            if cfg!(debug_assertions) {
                panic!("{msg}");
            }
            tracing::error!("{msg}");
        }
        held.push(self.key.clone());
        let lock = self.lock.clone();
        HELD.scope(RefCell::new(held), async move {
            let _guard = lock.lock().await;
            f().await
        })
        .await
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    // 잡는 결함: 순서 검사가 빠지거나 방향이 뒤집히면 교착할 수 있는 코드가 시험을 통과한다.
    #[tokio::test]
    async fn lock_order_is_checked() {
        let q = Arc::new(Queues::new());
        // 허용: 세션 → 워크스페이스 → 기억.
        let q2 = q.clone();
        q.session("s1")
            .run(|| async move {
                let q3 = q2.clone();
                q2.workspace("w1").run(|| async move { q3.memory().run(|| async {}).await }).await
            })
            .await;

        // 금지: 워크스페이스 → 세션.
        let q4 = q.clone();
        let r = tokio::spawn(async move {
            let q5 = q4.clone();
            q4.workspace("w1").run(|| async move { q5.session("s1").run(|| async {}).await }).await
        })
        .await;
        assert!(r.is_err(), "워크스페이스 줄을 쥔 채 세션 줄을 잡으면 패닉해야 한다");

        // 금지: 기억 줄을 쥔 채 설정 줄.
        let q6 = q.clone();
        let r = tokio::spawn(async move {
            let q7 = q6.clone();
            q6.memory().run(|| async move { q7.settings().run(|| async {}).await }).await
        })
        .await;
        assert!(r.is_err(), "기억 줄을 쥔 채 다른 줄을 잡으면 패닉해야 한다");
    }
}
