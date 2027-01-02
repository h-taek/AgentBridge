//! `ergane relay`: SSH 원격의 중계(spec/03 14.1절). 규약은 `ergane_shared::relay`에 있다. 표준 출력에는 규약의 것만 쓴다.

use std::io;
use std::path::{Path, PathBuf};
use std::time::Duration;

use ergane_core::VERSION;
use ergane_core::paths::{HomeEnv, Paths};
use ergane_platform::ipc::{self, Endpoint};
use ergane_shared::relay::{self, App, BoxPipe, Door, Hello, To, UNSUPPORTED};
use tokio::net::TcpStream;
use tokio::time::{sleep, timeout};

#[cfg_attr(windows, path = "relay/win.rs")]
#[cfg_attr(not(windows), path = "relay/mac.rs")]
mod imp;

/// 띄운 앱이 문을 열 때까지 기다리는 시간.
const LAUNCH_LIMIT: Duration = Duration::from_secs(30);
/// 루프백은 듣는 쪽이 있으면 바로 붙는다. Windows는 없는 포트를 거절하는 데 2초가 걸린다.
const LOOPBACK_LIMIT: Duration = Duration::from_millis(300);

pub fn run(args: &[String]) -> i32 {
    let dev = match args {
        [] => false,
        [a] if a == "--dev" => true,
        _ => {
            eprintln!("ergane: relay가 모르는 인자다: {}", args.join(" "));
            return 2;
        }
    };
    let home = match HomeEnv::from_env() {
        Ok(h) => h,
        Err(e) => {
            eprintln!("ergane: {e}");
            return 1;
        }
    };
    let here = Here {
        paths: Paths::new(&home, dev),
        dev,
    };
    let rt = tokio::runtime::Builder::new_multi_thread()
        .enable_all()
        .build()
        .expect("tokio runtime");
    let ended = rt.block_on(async move {
        let hello = Hello {
            os: ergane_platform::os::NAME.into(),
            core_version: VERSION.into(),
            app: app(here.paths.root()).await,
        };
        relay::serve(tokio::io::stdin(), tokio::io::stdout(), &hello, here).await
    });
    // 표준 입력을 읽던 스레드를 기다리지 않고 끝낸다.
    std::process::exit(i32::from(ended.is_err()));
}

struct Here {
    paths: Paths,
    dev: bool,
}

fn desktop(root: &Path) -> (PathBuf, PathBuf) {
    (root.join("desktop.sock"), root.join("desktop.json"))
}

/// 살아 있는 데스크톱 앱.
async fn app(root: &Path) -> Option<App> {
    let (sock, info) = desktop(root);
    ipc::connect(&Endpoint::find(&sock, &info).ok()?)
        .await
        .ok()?;
    serde_json::from_slice(&std::fs::read(info).ok()?).ok()
}

async fn tcp(port: u16) -> io::Result<TcpStream> {
    let mut v4 = std::pin::pin!(TcpStream::connect(("127.0.0.1", port)));
    let first = timeout(LOOPBACK_LIMIT, &mut v4).await;
    if let Ok(Ok(s)) = first {
        return Ok(s);
    }
    match TcpStream::connect(("::1", port)).await {
        Ok(s) => Ok(s),
        Err(_) if first.is_err() => v4.await,
        Err(e) => Err(e),
    }
}

impl Door for Here {
    async fn connect(&self, to: To) -> io::Result<BoxPipe> {
        let (sock, info) = match to {
            To::Core => (self.paths.core_sock(), self.paths.core_json()),
            To::Desktop => desktop(self.paths.root()),
            To::Tcp { port } => return Ok(Box::new(tcp(port).await?)),
        };
        Ok(Box::new(
            ipc::connect(&Endpoint::find(&sock, &info)?).await?,
        ))
    }

    async fn launch(&self) -> Result<App, String> {
        // 개발 앱은 이름으로 띄울 수 없다. 설치본을 대신 띄우지 않는다.
        if self.dev {
            return Err(UNSUPPORTED.into());
        }
        imp::launch().await?;
        let up = async {
            loop {
                if let Some(app) = app(self.paths.root()).await {
                    return app;
                }
                sleep(Duration::from_millis(500)).await;
            }
        };
        timeout(LAUNCH_LIMIT, up)
            .await
            .map_err(|_| "app-launch".into())
    }
}
