//! SSH 원격 연결(spec/02 6.12절, spec/03 14.1절).
//!
//! - `server`: 다른 기기의 앱이 이 기기의 명령을 부르는 문(`desktop.sock`).
//! - `wire`: 그 규약과 부르는 쪽.
//! - `identity`: 이 앱의 `clientId`.

pub mod identity;
pub mod server;
pub mod wire;

use std::path::PathBuf;

use tauri::{AppHandle, Manager, Runtime};

use crate::error::{AppError, AppResult};

pub fn random_hex(n: usize) -> String {
    use std::io::Read;
    let mut buf = vec![0u8; n];
    if let Ok(mut f) = std::fs::File::open("/dev/urandom") {
        let _ = f.read_exact(&mut buf);
    }
    buf.iter().map(|b| format!("{b:02x}")).collect()
}

/// 앱을 만들 때 한 번 부른다. `service::init` 뒤에 부른다.
pub fn init<R: Runtime>(app: &AppHandle<R>) -> AppResult<()> {
    let data_dir = app
        .path()
        .data_dir()
        .map_err(|e| AppError::new(crate::error::IO, e.to_string()))?;
    let me = wire::Hello {
        version: app.package_info().version.to_string(),
        client_id: identity::load(&crate::app_store::default_root(&data_dir)),
    };
    let (Some(link), Some(client)) = (
        app.try_state::<crate::core_link::CoreLink>(),
        app.try_state::<crate::service::Client>(),
    ) else {
        return Ok(());
    };
    let root = link.root().to_path_buf();
    let home = root_home(&root);
    let hub = server::Hub::new(me, Some(root.join("settings.json")), client.mobile.shared());
    app.manage(hub.clone());
    tauri::async_runtime::spawn(async move {
        if let Err(e) = hub.open(&root, &home).await {
            tracing::warn!("desktop.sock을 열지 못했다: {e}");
        }
    });
    Ok(())
}

/// 원격 폴더 고르기가 시작하는 홈. 저장 루트가 아니라 사용자의 홈이다.
fn root_home(root: &std::path::Path) -> PathBuf {
    std::env::var_os("HOME").map_or_else(|| root.to_path_buf(), PathBuf::from)
}

/// 앱이 끝날 때 한 번 부른다.
pub fn on_exit<R: Runtime>(app: &AppHandle<R>) {
    if let Some(hub) = app.try_state::<std::sync::Arc<server::Hub>>() {
        hub.close();
    }
}
