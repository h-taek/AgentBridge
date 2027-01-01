//! 탭 웹뷰의 격리 공간 스크립트와 메시지 통로.

use serde_json::Value;
use tokio::sync::oneshot;

use super::super::View;
use crate::browser::world::World;
use crate::error::{AppError, AppResult, UNAVAILABLE};

pub fn install(
    _view: View,
    _page: Option<String>,
    _agent: Option<String>,
    _sink: Box<dyn Fn(Value) + Send + Sync>,
) {
}

pub fn remove(_view: View) {}

pub fn remove_dialog_script(_view: View) {}

pub fn call(
    _view: View,
    _world: World,
    _body: String,
    _args: Value,
    tx: oneshot::Sender<AppResult<Value>>,
) {
    let _ = tx.send(Err(AppError::new(
        UNAVAILABLE,
        "아직 스크립트를 돌리지 못한다",
    )));
}
