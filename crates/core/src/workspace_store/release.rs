//! 워크스페이스를 지우기 전에 그것을 연 다른 화면이 저장하고 닫게 한다(spec/02 6.1절). core는 화면에 요청을 보내지 않으므로
//! `workspace.release` 알림으로 시키고 `workspace.released` 요청으로 답을 받는다(`browser.command`와 같은 왕복).
//!
//! 저장(`save`)을 모든 화면이 마친 뒤에야 닫기(`close`)를 시킨다. 한 화면이라도 저장하지 못하면 아무 화면도 닫지 않는다.

use std::collections::{HashMap, HashSet};
use std::sync::{Arc, Mutex};

use tokio::sync::oneshot;
use tokio::time::Instant;

use crate::core::{Core, HostId};
use crate::error::CoreError;
use crate::protocol::{Event, ReleasePhase, WorkspaceReleaseParams, WorkspaceReleasedParams};

/// 답을 기다리는 요청: 요청 id → (시킨 화면, 저장하지 못한 것의 이름을 받을 곳).
#[derive(Clone, Default)]
pub struct Releases(Arc<Mutex<HashMap<String, Waiting>>>);

type Waiting = (HostId, oneshot::Sender<Vec<String>>);

/// 부른 화면 말고 그 워크스페이스를 연 화면.
fn others(core: &Core, ws: &str, caller: Option<&str>) -> Vec<HostId> {
    core.workspace_hosts(ws)
        .into_iter()
        .filter(|h| Some(h.as_str()) != caller)
        .collect()
}

fn event(request_id: String, ws: &str, phase: ReleasePhase) -> Event {
    Event::WorkspaceRelease(WorkspaceReleaseParams {
        request_id,
        workspace_id: ws.to_owned(),
        phase,
    })
}

impl Releases {
    /// 시킨 화면이 보낸 답만 받는다.
    pub(super) fn answer(&self, host: &str, p: WorkspaceReleasedParams) {
        let mut waiting = self.0.lock().expect("releases");
        if waiting.get(&p.request_id).is_some_and(|(h, _)| h == host)
            && let Some((_, tx)) = waiting.remove(&p.request_id)
        {
            let _ = tx.send(p.unsaved);
        }
    }

    /// 끊긴 화면은 더 기다리지 않는다.
    pub(super) fn drop_host(&self, host: &str) {
        self.0
            .lock()
            .expect("releases")
            .retain(|_, (h, _)| h != host);
    }

    /// 다른 화면이 저장하고 닫게 한다. 그동안 새로 붙어 이 워크스페이스를 알린 화면도 닫게 한다.
    pub(super) async fn release(
        &self,
        core: &Core,
        ws: &str,
        caller: Option<&str>,
    ) -> Result<(), CoreError> {
        self.ask(core, ws, others(core, ws, caller), ReleasePhase::Save)
            .await?;
        let mut asked = HashSet::new();
        loop {
            let mut hosts = others(core, ws, caller);
            hosts.retain(|h| !asked.contains(h));
            if hosts.is_empty() {
                return Ok(());
            }
            asked.extend(hosts.iter().cloned());
            self.ask(core, ws, hosts, ReleasePhase::Close).await?;
        }
    }

    /// 지운 뒤에도 이 워크스페이스를 알리고 있는 화면에 닫으라고 알린다. 답은 기다리지 않는다.
    pub(super) fn tell_gone(&self, core: &Core, ws: &str, caller: Option<&str>) {
        for host in others(core, ws, caller) {
            let id = uuid::Uuid::new_v4().to_string();
            core.emit_to(&host, event(id, ws, ReleasePhase::Close));
        }
    }

    /// 화면들에 한 단계를 시키고 답을 모은다. 화면마다가 아니라 전체가 `release_limit` 안이다.
    async fn ask(
        &self,
        core: &Core,
        ws: &str,
        hosts: Vec<HostId>,
        phase: ReleasePhase,
    ) -> Result<(), CoreError> {
        let mut sent = vec![];
        for host in hosts {
            let id = uuid::Uuid::new_v4().to_string();
            let (tx, rx) = oneshot::channel();
            let alive = core.if_host_alive(&host, || {
                self.0
                    .lock()
                    .expect("releases")
                    .insert(id.clone(), (host.clone(), tx));
            });
            if alive.is_some() && core.emit_to(&host, event(id.clone(), ws, phase)) {
                sent.push((host, id, rx));
            }
        }
        let deadline = Instant::now() + core.release_limit();
        let mut unsaved = vec![];
        let mut silent = false;
        for (host, id, rx) in sent {
            match tokio::time::timeout_at(deadline, rx).await {
                Ok(Ok(names)) => unsaved.extend(names),
                // 그사이 연결이 끊겼다.
                Ok(Err(_)) => {}
                Err(_) => {
                    self.0.lock().expect("releases").remove(&id);
                    // 원격 화면은 네트워크가 끊겨도 연결이 오래 남는다. 그 화면의 수정은 그 화면에 있고 지우는 것은 프로젝트
                    // 폴더가 아니라, 다시 붙을 때 저장하고 닫는다. 이 기기의 화면이 답하지 않으면 지우지 않는다.
                    silent |= core.host(&host).is_some_and(|h| !h.remote);
                }
            }
        }
        if !unsaved.is_empty() {
            return Err(
                CoreError::busy("다른 화면에 저장하지 못한 수정이 있다").with_text(
                    "workspace.unsaved-elsewhere",
                    [("names", unsaved.join(", "))],
                ),
            );
        }
        // 닫기 단계의 화면은 저장을 이미 마쳤다(나중에 온 알림을 받아 닫는다).
        if silent && phase == ReleasePhase::Save {
            return Err(CoreError::busy("다른 화면이 답하지 않는다")
                .with_text("workspace.screen-silent", []));
        }
        Ok(())
    }
}
