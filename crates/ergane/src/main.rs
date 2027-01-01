//! 실행 파일 `ergane`(spec/03 4절). core 서버·에이전트용 CLI·훅 헬퍼를 하위 명령으로 둔다.
//!
//! - `serve [--dev]`: core 서버. 잠금을 못 잡으면(다른 core가 뜨는 중이거나 설치 중) 바로 0으로 끝난다.
//!   `--dev`가 아니면 잠금을 잡은 뒤 자기가 설치본이고 설치본 버전이 자기와 같은지 보고, 아니면 0으로 끝난다.
//!   `process::exit`는 core가 수락한 요청을 끝내고(최대 10초) 잠금을 놓은 뒤에만 부른다.
//! - `hook --agent <하니스> --event <이벤트>`: 훅 헬퍼. 종료 코드는 늘 0.
//! - `--version`, `uninstall`, `self-install`, `settings-schema`: core에 붙지 않고 직접 처리한다.
//! - `graph-index`: 코드 색인 프로세스. core가 띄운다(spec/03 3.11절).
//! - `relay`: SSH 원격의 중계. 다른 기기의 데스크톱 앱이 `ssh`로 띄운다(spec/03 14.1절).
//! - 나머지: `cli.run`으로 core에 넘긴다.

mod cli;
mod client;
mod hook;
mod limits;
mod relay;

use std::process::ExitCode;

use ergane_core::paths::HomeEnv;
use ergane_core::protocol::CloseReason;
use ergane_core::{StartError, StartOptions, VERSION};

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let code = match args.first().map(String::as_str) {
        Some("serve") => serve(&args[1..]),
        Some("hook") => hook::run(&args[1..]),
        Some("--version") => {
            println!("{VERSION}");
            0
        }
        Some("uninstall") => uninstall(),
        Some("self-install") => self_install(),
        Some("settings-schema") => {
            let schema = ergane_core::settings::schema_json();
            println!(
                "{}",
                serde_json::to_string_pretty(&schema).expect("schema serializes")
            );
            0
        }
        Some("relay") => relay::run(&args[1..]),
        Some("graph-index") => ergane_core::graph::index::main(&args[1..]),
        _ => cli::run(&args),
    };
    ExitCode::from(code.clamp(0, 255) as u8)
}

fn home_or_exit() -> Result<HomeEnv, i32> {
    HomeEnv::from_env().map_err(|e| {
        eprintln!("ergane: {e}");
        1
    })
}

fn serve(args: &[String]) -> i32 {
    let mut dev = false;
    for a in args {
        match a.as_str() {
            "--dev" => dev = true,
            other => {
                eprintln!("ergane: serve가 모르는 인자다: {other}");
                return 2;
            }
        }
    }
    let home = match home_or_exit() {
        Ok(h) => h,
        Err(c) => return c,
    };
    let rt = tokio::runtime::Builder::new_multi_thread()
        .enable_all()
        .build()
        .expect("tokio runtime");
    let code = rt.block_on(async move {
        // 신호(로그아웃·kill)를 받아도 화면이 모두 떨어졌을 때와 같은 절차로 내려간다(spec/03 2.1절).
        // core를 띄우는 동안 온 신호도 놓치지 않게 먼저 등록한다.
        let (mut sigterm, mut sigint) = match (
            tokio::signal::unix::signal(tokio::signal::unix::SignalKind::terminate()),
            tokio::signal::unix::signal(tokio::signal::unix::SignalKind::interrupt()),
        ) {
            (Ok(t), Ok(i)) => (t, i),
            (Err(e), _) | (_, Err(e)) => {
                eprintln!("ergane: 신호 처리기를 등록하지 못했다: {e}");
                return 1;
            }
        };
        let mut opts = StartOptions::new(home, dev);
        opts.init_log = true;
        if !dev {
            match std::env::current_exe() {
                Ok(p) => opts.require_installed = Some(p),
                Err(e) => {
                    eprintln!("ergane: 실행 파일 위치를 알 수 없다: {e}");
                    return 1;
                }
            }
        }
        match ergane_core::start(opts).await {
            Ok(core) => {
                tokio::select! {
                    () = core.wait_stopped() => {}
                    _ = sigterm.recv() => core.shutdown(CloseReason::Idle).await,
                    _ = sigint.recv() => core.shutdown(CloseReason::Idle).await,
                }
                core.wait_stopped().await;
                0
            }
            Err(StartError::AlreadyRunning) => 0,
            Err(StartError::NotInstalled(why)) => {
                eprintln!("ergane: 설치본이 아니어서 core로 뜨지 않는다: {why}");
                0
            }
            Err(e) => {
                eprintln!("ergane: {e}");
                1
            }
        }
    });
    // 남은 연결 작업을 기다리지 않고 끝낸다.
    std::process::exit(code);
}

fn uninstall() -> i32 {
    let home = match home_or_exit() {
        Ok(h) => h,
        Err(c) => return c,
    };
    match ergane_core::install::uninstall(&home) {
        Ok(report) => {
            for line in report.lines {
                println!("{line}");
            }
            0
        }
        Err(e) => {
            eprintln!("ergane: {e}");
            1
        }
    }
}

fn self_install() -> i32 {
    let home = match home_or_exit() {
        Ok(h) => h,
        Err(c) => return c,
    };
    let exe = match std::env::current_exe() {
        Ok(p) => p,
        Err(e) => {
            eprintln!("ergane: 실행 파일 위치를 알 수 없다: {e}");
            return 1;
        }
    };
    match ergane_core::install::self_install(&home, &exe) {
        Ok(outcome) => {
            println!("{}", outcome.as_str());
            outcome.exit_code()
        }
        Err(e) => {
            eprintln!("ergane: {e}");
            1
        }
    }
}
