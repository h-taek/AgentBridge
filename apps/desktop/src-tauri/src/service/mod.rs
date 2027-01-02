//! 파일 · git · GitHub · 커널 · 모바일 명령의 한 진입점(spec/03 14.1절). 이 창이 부른 명령과 다른 기기의 앱이 `desktop.sock`으로
//! 보낸 명령이 모두 `run`을 지난다. 붙은 쪽마다 `Client` 하나를 두어, 한쪽의 감시 · 구독 · 커널이 다른 쪽을 바꾸지 않는다.

use std::path::PathBuf;
use std::str::FromStr;
use std::sync::Arc;

use bytes::Bytes;
use serde::Serialize;
use serde::de::DeserializeOwned;
use serde_json::{Value, json};
use tauri::ipc::{Invoke, InvokeBody, InvokeResponseBody, JavaScriptChannelId, Response};
use tauri::{AppHandle, Manager, Runtime};

use crate::error::{AppError, AppResult, NOT_FOUND};
use crate::remote::Remotes;
use crate::{fs, git, github, kernel, mobile};

/// 명령이 답 말고 흘려보내는 것.
#[derive(Clone, Debug)]
pub enum Event {
    Json(Value),
    Bytes(Bytes),
}

/// 받는 쪽이 사라졌으면 거짓.
pub type Sink = Arc<dyn Fn(Event) -> bool + Send + Sync>;

/// 붙은 쪽 하나가 가진 것.
#[derive(Clone)]
pub struct Client {
    pub fs: fs::Fs,
    pub git: git::Git,
    pub kernels: kernel::Kernels,
    pub mobile: mobile::Streaming,
}

impl Client {
    /// `settings`: core 설정 파일. `id`: 붙은 쪽의 이름(모바일 화면의 탭 이름이 겹치지 않게 한다).
    pub fn new(settings: Option<PathBuf>, mobile: Arc<mobile::Mobile>, id: &str) -> Client {
        let fs = fs::Fs::new(settings);
        Client {
            git: git::Git::new(fs.watcher()),
            fs,
            kernels: kernel::Kernels::default(),
            mobile: mobile::Streaming::new(mobile, id),
        }
    }
}

/// 명령 인자(camelCase 이름의 JSON 객체). 없는 칸은 `null`로 읽는다.
pub struct Args(Value);

impl From<Value> for Args {
    fn from(v: Value) -> Self {
        Args(v)
    }
}

impl Args {
    pub fn get<T: DeserializeOwned>(&self, name: &str) -> AppResult<T> {
        let v = self.0.get(name).cloned().unwrap_or(Value::Null);
        serde_json::from_value(v)
            .map_err(|e| AppError::invalid(format!("인자 {name}이(가) 틀렸다: {e}")))
    }
}

pub fn out<T: Serialize>(r: AppResult<T>) -> AppResult<Value> {
    Ok(serde_json::to_value(r?)?)
}

pub fn unknown(command: &str) -> AppError {
    AppError::new(NOT_FOUND, format!("없는 명령이다: {command}"))
}

/// 이 진입점이 맡는 명령인가.
pub fn handles(command: &str) -> bool {
    ["fs_", "git_", "github_", "kernel_", "mobile_"]
        .iter()
        .any(|p| command.starts_with(p))
}

/// 다른 기기의 앱이 부를 수 있는 명령인가. 이 기기의 화면에만 뜻이 있는 것은 뺀다.
pub fn exposed(command: &str) -> bool {
    handles(command)
        && !matches!(
            command,
            "fs_reveal" | "fs_system_mono_font" | "fs_fits" | "fs_compare"
        )
}

/// 채널을 받는 명령의 채널 인자 이름.
pub fn channel_arg(command: &str) -> Option<&'static str> {
    match command {
        "fs_subscribe" | "git_subscribe" | "mobile_stream_start" => Some("channel"),
        "kernel_start" | "kernel_attach" => Some("onEvent"),
        _ => None,
    }
}

pub async fn run(
    client: &Client,
    command: &str,
    params: Value,
    sink: Option<Sink>,
) -> AppResult<Value> {
    let a = Args(params);
    let sink = || sink.clone().ok_or_else(|| AppError::invalid("채널이 없다"));
    match command.split('_').next() {
        Some("fs") => fs::run(&client.fs, command, a, sink).await,
        Some("git") => git::run(&client.git, command, a, sink).await,
        Some("github") => github::run(&client.git, command, a).await,
        Some("kernel") => kernel::run(&client.kernels, command, a, sink).await,
        Some("mobile") => mobile::run(&client.mobile, command, a, sink).await,
        _ => Err(unknown(command)),
    }
}

/// 몸이 글의 바이트일 때 나머지 인자를 싣는 머리(ASCII로만 적은 JSON). 글은 `content` 인자가 된다.
const ARGS_HEADER: &str = "ergane-args";

/// 명령의 인자. 큰 글은 JSON 글자로 싣지 않고 몸에 바이트로 싣는다(보내는 쪽은 `src/invoke.ts`의 `sendText`) — 웹 엔진이 JSON 글자로
/// 바꾸는 데 글 크기의 몇 배 메모리를 쓴다.
fn read_params(body: &InvokeBody, headers: &tauri::http::HeaderMap) -> Value {
    let args = headers
        .get(ARGS_HEADER)
        .and_then(|h| serde_json::from_slice::<Value>(h.as_bytes()).ok());
    let text = match (body, &args) {
        (InvokeBody::Raw(bytes), Some(_)) => bytes.clone(),
        // 앱 프로토콜이 막혀 Tauri가 다른 길로 보내면 바이트가 숫자 배열로 온다.
        (InvokeBody::Json(v @ Value::Array(_)), Some(_)) => {
            serde_json::from_value(v.clone()).unwrap_or_default()
        }
        (InvokeBody::Json(v), _) => return v.clone(),
        (InvokeBody::Raw(_), None) => return Value::Null,
    };
    let mut args = args.unwrap_or_default();
    if let (Some(args), Ok(text)) = (args.as_object_mut(), String::from_utf8(text)) {
        args.insert("content".into(), Value::String(text));
    }
    args
}

/// 이 창이 부른 명령을 푼다: 채널 인자는 웹뷰 채널로 바꾸고 나머지는 JSON 그대로 둔다.
pub fn take_params<R: Runtime>(invoke: &Invoke<R>) -> (Value, Option<Sink>) {
    let mut params = read_params(invoke.message.payload(), invoke.message.headers());
    let sink = channel_arg(invoke.message.command())
        .and_then(|k| params.as_object_mut()?.remove(k))
        .and_then(|v| JavaScriptChannelId::from_str(v.as_str()?).ok())
        .map(|id| {
            let channel = id.channel_on::<R, InvokeResponseBody>(invoke.message.webview());
            let sink: Sink = Arc::new(move |e| {
                let body = match e {
                    Event::Json(v) => InvokeResponseBody::Json(v.to_string()),
                    Event::Bytes(b) => InvokeResponseBody::Raw(b.to_vec()),
                };
                channel.send(body).is_ok()
            });
            sink
        });
    (params, sink)
}

/// 이보다 큰 답은 로그에 남긴다. 화면의 메모리가 뛴 까닭을 나중에 찾는 데 쓴다.
const BIG_ANSWER: usize = 32 * 1024 * 1024;

/// 파일 내용(글)을 통째로 싣는 답의 칸.
fn text_fields(command: &str) -> &'static [&'static str] {
    match command {
        "fs_read" | "fs_read_more" => &["content"],
        "git_diff_open" | "github_pr_diff_open" | "fs_compare" => &["changes"],
        _ => &[],
    }
}

/// 화면에 보낼 답의 몸. 파일 내용은 JSON 글자로 싣지 않고 바이트로 따로 싣는다: `[머리 길이 u32 LE][머리 JSON][글 바이트…]`, 머리는
/// `{ value, texts: [[칸, 바이트 수]…] }`이다(푸는 쪽은 `src/invoke.ts`). 웹 엔진은 JSON 글자 하나가 2^30자를 넘으면 오류를 내지 않고
/// 웹 프로세스를 끝내고, 그 아래에서도 글 크기의 11배가 넘는 메모리를 쓴다(바이트로 받으면 6배).
fn answer(command: &str, mut value: Value) -> AppResult<InvokeResponseBody> {
    let fields = text_fields(command);
    let body = if fields.is_empty() {
        InvokeResponseBody::Json(value.to_string())
    } else {
        let texts: Vec<(&str, String)> = fields
            .iter()
            .filter_map(|key| match value.get_mut(*key).map(Value::take) {
                Some(Value::String(text)) => Some((*key, text)),
                _ => None,
            })
            .collect();
        let sizes: Vec<(&str, usize)> = texts.iter().map(|(k, t)| (*k, t.len())).collect();
        let head = serde_json::to_vec(&json!({ "value": value, "texts": sizes }))?;
        let size = 4 + head.len() + texts.iter().map(|(_, t)| t.len()).sum::<usize>();
        let mut bytes = Vec::with_capacity(size);
        bytes.extend((head.len() as u32).to_le_bytes());
        bytes.extend(head);
        for (_, text) in texts {
            bytes.extend(text.into_bytes());
        }
        InvokeResponseBody::Raw(bytes)
    };
    let size = match &body {
        InvokeResponseBody::Json(s) => s.len(),
        InvokeResponseBody::Raw(b) => b.len(),
    };
    if size >= BIG_ANSWER {
        tracing::info!("{command}: 답 {}MB", size / 1_000_000);
    }
    Ok(body)
}

/// 이 창의 명령을 돌린다. 인자에 `device`가 있으면 그 호스트의 앱에 보내고, 없으면 이 기기에서 돌린다. 명령 자체는 기기를 모른다.
pub fn handler<R: Runtime>() -> impl Fn(Invoke<R>) -> bool + Send + Sync + 'static {
    |invoke| {
        let command = invoke.message.command().to_string();
        let app = invoke.message.webview_ref().app_handle().clone();
        let (mut params, sink) = take_params(&invoke);
        let device = params
            .as_object_mut()
            .and_then(|p| p.remove("device"))
            .and_then(|d| d.as_str().map(str::to_owned))
            .filter(|d| !d.is_empty());
        invoke.resolver.respond_async(async move {
            let work = async {
                check_document(&app, &command, &params)?;
                if let Some(device) = device {
                    let remotes = app
                        .try_state::<Arc<Remotes>>()
                        .ok_or_else(|| unknown(&command))?
                        .inner()
                        .clone();
                    return remotes.run(&device, &command, params, sink).await;
                }
                let client = app
                    .try_state::<Client>()
                    .ok_or_else(|| unknown(&command))?
                    .inner()
                    .clone();
                Box::pin(run(&client, &command, params, sink)).await
            };
            Ok(Response::new(answer(&command, work.await?)?))
        });
        true
    }
}

/// 다시 로드되기 전 문서가 늦게 보낸 스트림 시작은 받지 않는다(그 문서의 스트림은 이미 멈췄고 채널도 죽어 있다).
pub fn check_document<R: Runtime>(
    app: &AppHandle<R>,
    command: &str,
    params: &Value,
) -> AppResult<()> {
    if command == "mobile_stream_start" {
        let generation = params["generation"].as_u64().unwrap_or_default();
        crate::quit::ensure_current_document(app, generation)?;
    }
    Ok(())
}

/// 앱을 만들 때 한 번 부른다. 이 창의 `Client`를 둔다. 모듈들의 `init`보다 먼저 부른다.
pub fn init<R: Runtime>(app: &AppHandle<R>) -> AppResult<()> {
    let settings = app
        .try_state::<crate::core_link::CoreLink>()
        .map(|link| link.root().join("settings.json"));
    let mobile = Arc::new(mobile::Mobile::for_app(app)?);
    app.manage(Client::new(settings, mobile, "window"));
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::mpsc::{Receiver, channel};
    use std::time::Duration;

    fn sink() -> (Sink, Receiver<Value>) {
        let (tx, rx) = channel();
        let sink: Sink = Arc::new(move |e| match e {
            Event::Json(v) => tx.send(v).is_ok(),
            Event::Bytes(_) => true,
        });
        (sink, rx)
    }

    // 잡는 결함: 파일 내용이 JSON 글자로 실려 큰 파일에서 웹 프로세스가 죽거나, 글의 차례 · 바이트 수가 어긋나 화면에 다른 글이 뜬다.
    // 형식은 화면의 `unpackTexts`(src/invoke.ts)와 같아야 한다.
    #[test]
    fn file_texts_follow_the_head_as_raw_bytes() {
        let answer = answer(
            "fs_read",
            json!({ "version": "v", "content": "\u{feff}가\"\\\n" }),
        )
        .unwrap();
        let InvokeResponseBody::Raw(bytes) = answer else {
            panic!("{answer:?}")
        };
        let end = 4 + u32::from_le_bytes(bytes[..4].try_into().unwrap()) as usize;
        assert_eq!(
            serde_json::from_slice::<Value>(&bytes[4..end]).unwrap(),
            json!({ "value": { "version": "v", "content": null }, "texts": [["content", 9]] })
        );
        assert_eq!(&bytes[end..], b"\xef\xbb\xbf\xea\xb0\x80\"\\\n");
    }

    // 잡는 결함: 바이트로 보낸 글이 다른 인자와 어긋나 저장이 실패하거나 글이 바뀐다. 형식은 화면의 `sendText`(src/invoke.ts)와 같아야 한다.
    #[test]
    fn a_text_sent_as_raw_bytes_becomes_the_content_argument() {
        let mut headers = tauri::http::HeaderMap::new();
        let args = r#"{"id":7,"device":"\ub9e5"}"#;
        headers.insert(ARGS_HEADER, args.parse().unwrap());
        let want = json!({ "id": 7, "device": "맥", "content": "가\n" });
        let bytes = "가\n".as_bytes().to_vec();
        assert_eq!(read_params(&InvokeBody::Raw(bytes.clone()), &headers), want);
        assert_eq!(read_params(&InvokeBody::Json(json!(bytes)), &headers), want);
    }

    fn git(dir: &std::path::Path, args: &[&str]) {
        let ok = std::process::Command::new("git")
            .args(["-c", "user.name=t", "-c", "user.email=t@t"])
            .args(args)
            .current_dir(dir)
            .output()
            .unwrap();
        assert!(ok.status.success(), "{ok:?}");
    }

    // 잡는 결함: 다른 기기의 앱이 구독하거나 감시를 바꾸면 이 창의 git 감시가 풀려 상태가 더는 갱신되지 않는다(거꾸로도).
    #[tokio::test(flavor = "multi_thread")]
    async fn one_client_changing_its_watches_leaves_the_other_ones_alone() {
        let dir = tempfile::tempdir().unwrap();
        git(dir.path(), &["init", "-q"]);
        let mobile = Arc::<mobile::Mobile>::default();
        let window = Client::new(None, mobile.clone(), "window");
        let laptop = Client::new(None, mobile, "laptop");
        let (to_window, seen) = sink();
        let watch = json!({ "items": [{ "cwd": dir.path(), "workTree": false }] });
        run(&window, "git_subscribe", json!({}), Some(to_window))
            .await
            .unwrap();
        run(&window, "git_watch_set", watch.clone(), None)
            .await
            .unwrap();
        run(&laptop, "git_subscribe", json!({}), Some(sink().0))
            .await
            .unwrap();
        run(&laptop, "git_watch_set", watch, None).await.unwrap();
        run(&laptop, "git_watch_set", json!({ "items": [] }), None)
            .await
            .unwrap();

        git(dir.path(), &["commit", "-q", "--allow-empty", "-m", "x"]);
        assert!(seen.recv_timeout(Duration::from_secs(10)).is_ok());
    }
}
