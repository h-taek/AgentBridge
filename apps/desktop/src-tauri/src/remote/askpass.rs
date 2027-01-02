//! `ssh`의 물음(비밀번호 · 키 암호 · 처음 보는 호스트 키)을 앱으로 가져온다. `ssh`는 터미널 대신 `SSH_ASKPASS`의 프로그램을 부르고, 그
//! 프로그램은 이 앱의 실행 파일이다(`main.rs`가 `ENV`를 보고 앱 대신 `helper`를 돌린다). 답은 소켓으로만 오간다.

use std::future::Future;
use std::io::{BufRead, Write};
use std::path::Path;
use std::sync::Arc;

use ergane_platform::ipc::{self, Endpoint, Listener};
use serde_json::{Value, json};
use tokio::io::{AsyncWriteExt, BufReader};

use super::wire::{line, read_json};

pub const ENV: &str = "ERGANE_ASKPASS_SOCK";

/// `ssh`가 부른 프로그램 노릇. 답을 표준 출력에 쓴다. 답이 없으면 실패로 끝나고 `ssh`는 그 방법을 포기한다.
pub fn helper(sock: &str) -> i32 {
    match ask(sock, &std::env::args().nth(1).unwrap_or_default()) {
        Ok(Some(a)) => {
            println!("{a}");
            0
        }
        _ => 1,
    }
}

pub(super) fn ask(sock: &str, prompt: &str) -> std::io::Result<Option<String>> {
    let mut s = ipc::connect_blocking(&Endpoint::named(sock))?;
    s.write_all(&line(&json!({ "prompt": prompt })))?;
    let mut l = String::new();
    std::io::BufReader::new(s).read_line(&mut l)?;
    let v: Value = serde_json::from_str(&l).unwrap_or(Value::Null);
    Ok(v["answer"].as_str().map(str::to_owned))
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    Secret,
    HostKey,
}

pub fn kind_of(prompt: &str) -> Kind {
    if prompt.contains("(yes/no") {
        Kind::HostKey
    } else {
        Kind::Secret
    }
}

/// 물음을 받기 시작하고 붙을 곳을 돌려준다. `answer`가 `None`이면 답 없이 닫는다. 작업을 끝내면 그만 받는다.
pub fn listen<F, Fut>(
    sock: &Path,
    answer: F,
) -> std::io::Result<(Endpoint, tokio::task::JoinHandle<()>)>
where
    F: Fn(String) -> Fut + Send + Sync + 'static,
    Fut: Future<Output = Option<String>> + Send,
{
    let _ = std::fs::remove_file(sock);
    let mut listener = Listener::bind(sock)?;
    let endpoint = listener.endpoint().clone();
    let answer = Arc::new(answer);
    let task = tokio::spawn(async move {
        // 그만 받으면 답을 기다리던 물음도 함께 버린다.
        let mut open = tokio::task::JoinSet::new();
        while let Ok(s) = listener.accept().await {
            let answer = answer.clone();
            open.spawn(async move {
                let mut s = BufReader::new(s);
                let Ok(Some(v)) = read_json(&mut s).await else {
                    return;
                };
                let prompt = v["prompt"].as_str().unwrap_or_default().to_owned();
                if let Some(a) = answer(prompt).await {
                    let _ = s.write_all(&line(&json!({ "answer": a }))).await;
                }
            });
        }
    });
    Ok((endpoint, task))
}
