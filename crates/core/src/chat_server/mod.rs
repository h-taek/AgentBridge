//! 대화가 화면이 아니라 서버에 있는 하니스(opencode · hermes)의 대화 다루기. 턴 기록 · 이름 · 삭제 · 중단이 하니스를 가리지
//! 않고 이것을 쓴다(spec/03 7.7·7.8·8.1절).
//!
//! 없는 대화는 `ErrorKind::NotFound`다.

mod hermes_rows;

use std::path::PathBuf;
use std::time::Duration;

use serde_json::Value;

use crate::adapter::{HarnessLocator, hermes, opencode};
use crate::core::Core;
use crate::error::{CoreError, ErrorKind};
use crate::harness::Harness;
use crate::hermes_gateway::{self, Gateway};
use crate::opencode_server::{self, ModelRef, Records, Server};
use crate::types::SessionMeta;

pub(crate) use hermes_rows::failure as hermes_failure;

/// 끝낼 때 중단 요청의 시한.
const INTERRUPT_LIMIT: Duration = Duration::from_secs(2);

pub(crate) enum ChatServer {
    Opencode(Server),
    Hermes(Box<Gateway>),
}

/// 대화가 있는 서버를 가리키는 값. hermes는 프로필마다 gateway가 다르다.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct ServerKey {
    pub harness: Harness,
    /// 세션을 만들 때의 Hermes 홈. 없으면 지금 쓰는 홈이다.
    pub hermes_home: Option<PathBuf>,
}

impl ServerKey {
    /// 서버를 쓰는 하니스의 세션이 아니면 `None`.
    pub fn of(meta: &SessionMeta) -> Option<ServerKey> {
        Some(ServerKey {
            harness: meta.model.filter(|h| h.uses_server())?,
            hermes_home: meta.hermes_home.as_ref().map(PathBuf::from),
        })
    }

    fn home(&self, core: &Core) -> PathBuf {
        self.hermes_home
            .clone()
            .unwrap_or_else(|| core.home().hermes_dir())
    }

    /// 떠 있는 서버에 붙는다. 켜지 않는다.
    pub async fn connected(&self, core: &Core) -> Option<ChatServer> {
        match self.harness {
            Harness::Hermes => hermes_gateway::connected(&self.home(core))
                .await
                .map(|g| ChatServer::Hermes(Box::new(g))),
            _ => opencode_server::connected(core.home())
                .await
                .map(ChatServer::Opencode),
        }
    }

    /// 떠 있지 않으면 켠다.
    pub async fn attach(
        &self,
        core: &Core,
        locator: &dyn HarnessLocator,
    ) -> Result<ChatServer, CoreError> {
        match self.harness {
            Harness::Hermes => hermes::attach(core, locator, self.hermes_home.as_deref())
                .await
                .map(|g| ChatServer::Hermes(Box::new(g))),
            _ => opencode::attach(core, locator)
                .await
                .map(ChatServer::Opencode),
        }
    }
}

/// 도는 턴을 멈춘다. 화면을 닫아도 서버에서는 턴이 계속 돌기 때문이다. 서버가 떠 있지 않으면 아무것도 하지 않는다.
pub(crate) async fn interrupt(core: &Core, key: &ServerKey, id: &str) {
    let harness = key.harness;
    let work = async {
        match key.connected(core).await {
            Some(mut server) => server.interrupt(id).await,
            None => Ok(()),
        }
    };
    match tokio::time::timeout(INTERRUPT_LIMIT, work).await {
        Ok(Ok(())) => {}
        Ok(Err(e)) if e.kind == ErrorKind::NotFound => {}
        Ok(Err(e)) => tracing::warn!(%harness, "턴을 멈추지 못했다({id}): {e}"),
        Err(_) => tracing::warn!(%harness, "턴 중단이 시한을 넘겼다({id})"),
    }
}

/// 띄우지 못한 새 세션의 대화를 지운다.
pub(crate) async fn discard(core: &Core, key: &ServerKey, id: &str) {
    if let Some(mut server) = key.connected(core).await
        && let Err(e) = server.delete(id).await
        && e.kind != ErrorKind::NotFound
    {
        tracing::warn!(harness = %key.harness, "띄우지 못한 대화를 지우지 못했다({id}): {e}");
    }
}

impl ChatServer {
    pub fn harness(&self) -> Harness {
        match self {
            ChatServer::Opencode(_) => Harness::Opencode,
            ChatServer::Hermes(_) => Harness::Hermes,
        }
    }

    /// 글을 보낸다. hermes는 결과를 물을 번호를 준다.
    pub async fn prompt(&mut self, id: &str, text: &str) -> Result<Option<String>, CoreError> {
        match self {
            ChatServer::Opencode(s) => s.prompt(id, text, &[]).await.map(|()| None),
            ChatServer::Hermes(g) => g.prompt(id, text).await.map(Some),
        }
    }

    /// 보낸 글의 턴이 끝났으면 그 대화의 끝난 턴들. `sent`는 `prompt`가 준 값이다.
    pub async fn answer(
        &mut self,
        id: &str,
        sent: Option<&str>,
    ) -> Result<Option<Vec<Value>>, CoreError> {
        // 받아들인 글이 돌기 전에는 쉬는 대화와 구별되지 않아 기록만으로 알 수 없다.
        if let (ChatServer::Hermes(g), Some(sent)) = (&mut *self, sent)
            && g.receipt(id, sent).await?["status"] != "terminal"
        {
            return Ok(None);
        }
        let read = self.records(id, None).await?;
        Ok(Some(read.done).filter(|rows| !rows.is_empty()))
    }

    /// 이 대화가 마지막으로 쓴 모델과 추론 강도.
    pub async fn last_model(&mut self, id: &str) -> Result<Option<ModelRef>, CoreError> {
        let g = match self {
            ChatServer::Opencode(s) => return s.last_model(id).await,
            ChatServer::Hermes(g) => g,
        };
        let info = g.info(id).await?["info"].take();
        let filled = |key: &str| {
            let value = info[key].as_str().filter(|v| !v.is_empty());
            value.map(str::to_owned)
        };
        Ok(filled("provider")
            .zip(filled("model"))
            .map(|(provider, id)| ModelRef {
                provider,
                id,
                variant: filled("reasoning_effort"),
            }))
    }

    /// 하니스가 저장한 이름. 이름이 없으면 `None`이다.
    pub async fn title(&mut self, id: &str) -> Result<Option<String>, CoreError> {
        let info = match self {
            ChatServer::Opencode(s) => s.info(id).await?,
            ChatServer::Hermes(g) => g.info(id).await?["info"].take(),
        };
        Ok(info["title"]
            .as_str()
            .filter(|t| !t.trim().is_empty())
            .map(str::to_owned))
    }

    pub async fn exists(&mut self, id: &str) -> Result<bool, CoreError> {
        let found = match self {
            ChatServer::Opencode(s) => s.info(id).await,
            ChatServer::Hermes(g) => g.info(id).await,
        };
        match found {
            Ok(_) => Ok(true),
            Err(e) if e.kind == ErrorKind::NotFound => Ok(false),
            Err(e) => Err(e),
        }
    }

    pub async fn rename(&mut self, id: &str, title: &str) -> Result<(), CoreError> {
        match self {
            ChatServer::Opencode(s) => s.rename(id, title).await,
            ChatServer::Hermes(g) => g.rename(id, title).await,
        }
    }

    pub async fn delete(&mut self, id: &str) -> Result<(), CoreError> {
        match self {
            ChatServer::Opencode(s) => s.delete(id).await,
            ChatServer::Hermes(g) => g.delete(id).await,
        }
    }

    pub async fn interrupt(&mut self, id: &str) -> Result<(), CoreError> {
        match self {
            ChatServer::Opencode(s) => s.interrupt(id).await,
            ChatServer::Hermes(g) => g.interrupt(id).await,
        }
    }

    /// `cursor` 뒤(없으면 처음부터)의 기록. 줄의 모양은 opencode의 것이다.
    pub async fn records(&mut self, id: &str, cursor: Option<&str>) -> Result<Records, CoreError> {
        match self {
            ChatServer::Opencode(s) => s.records(id, cursor).await,
            ChatServer::Hermes(g) => {
                let before = g.info(id).await?;
                let chat = g.export(id).await?;
                // 읽기 전에 도는 턴이 없었고 읽을 때까지 새 턴이 시작되지 않았으면 마지막 턴까지 끝난 기록이다.
                let settled = before["running"] == false
                    && before["execution_generation"] == chat["runtime_generation"];
                let rows: &[Value] = chat["messages"].as_array().map_or(&[], Vec::as_slice);
                Ok(hermes_rows::records(rows, cursor, settled))
            }
        }
    }
}
