//! 하니스 세션 이름: 하니스가 저장한 이름 읽기와 이름 넣기(spec/02 2.5절, spec/03 7.2절 표). `SessionNames` 구현.
//!
//! 주인: B3-2. 처리기·구현은 `sessions::register`가 공유 상태와 함께 건다.
//!
//! - 표시 이름은 `workspace.json`의 `title`이다. Ergane에서 바꾼 이름은 `title`과 '하니스에 넣지 않은 이름'
//!   (`pendingHarnessTitle`)에 먼저 적고 하니스에 넣는다. 넣을 곳(하니스 세션 id)이 아직 없으면 남겨 두고 생기면 넣는다.
//!   넣기 전에는 하니스 이름으로 덮지 않는다. 넣지 못하면 하니스 이름으로 되돌리고 실패를 알린다.
//! - 턴을 기록한 뒤(`SessionNames::refresh`) 넣지 않은 이름이 있으면 먼저 넣고, 없으면 하니스 이름을 읽어 맞춘다.
//! - 같은 세션의 일은 차례로 한다(읽기와 넣기가 겹치면 넣기 전 이름으로 덮인다).

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use serde_json::{Value, json};

use crate::chat_server::ServerKey;
use crate::cli_dispatch::valid_session_id;
use crate::contracts::SessionNames;
use crate::core::{Core, NewNotice, NoticeTarget};
use crate::error::{CoreError, ErrorKind};
use crate::harness::Harness;
use crate::paths::HomeEnv;
use crate::protocol::{NoticeKind, Text};
use crate::registry::{BoxFuture, Registry};
use crate::sessions::Hub;
use crate::types::SessionMeta;
use crate::workspace_store::{self, SessionPatch};

/// 세션마다 이름 일을 차례로 하는 잠금.
#[derive(Default)]
pub(crate) struct Names {
    locks: Mutex<HashMap<String, Arc<tokio::sync::Mutex<()>>>>,
}

impl Names {
    fn lock_of(&self, sid: &str) -> Arc<tokio::sync::Mutex<()>> {
        self.locks
            .lock()
            .expect("names")
            .entry(sid.to_owned())
            .or_default()
            .clone()
    }
}

// ─── claude ───

/// 기록 파일(`<claude 폴더>/projects/*/<id>.jsonl`).
pub fn find_claude_transcript(home: &HomeEnv, id: &str) -> Option<PathBuf> {
    if !valid_session_id(id) {
        return None;
    }
    let rd = std::fs::read_dir(home.claude_dir().join("projects")).ok()?;
    rd.flatten()
        .map(|d| d.path().join(format!("{id}.jsonl")))
        .find(|p| p.is_file())
}

/// 파일 글. 없으면 `None`(읽을 이름이 없음을 확인한 것)이고, 그 밖의 실패는 오류다.
fn read_if_exists(p: &Path) -> std::io::Result<Option<String>> {
    match std::fs::read_to_string(p) {
        Ok(t) => Ok(Some(t)),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Err(e) => Err(e),
    }
}

/// 기록 파일을 찾는다. 프로젝트 폴더 목록이나 어느 프로젝트 폴더의 그 자리를 조회하지 못했고 다른 폴더에서도 찾지 못하면
/// 오류다(`find_claude_transcript`는 그것도 '없음'이다).
fn find_claude_transcript_checked(home: &HomeEnv, id: &str) -> std::io::Result<Option<PathBuf>> {
    if !valid_session_id(id) {
        return Err(std::io::Error::new(
            std::io::ErrorKind::InvalidInput,
            format!("claude 세션 id 형식이 아니다: {id:?}"),
        ));
    }
    let rd = match std::fs::read_dir(home.claude_dir().join("projects")) {
        Ok(rd) => rd,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(e) => return Err(e),
    };
    let mut failed = None;
    for d in rd {
        let p = d?.path().join(format!("{id}.jsonl"));
        match std::fs::metadata(&p) {
            Ok(m) if m.is_file() => return Ok(Some(p)),
            Ok(_) => {}
            // 프로젝트 폴더가 아닌 항목(`projects/` 아래 파일)과 그 폴더에 없는 기록.
            Err(e)
                if matches!(
                    e.kind(),
                    std::io::ErrorKind::NotFound | std::io::ErrorKind::NotADirectory
                ) => {}
            Err(e) => failed = Some(e),
        }
    }
    failed.map_or(Ok(None), Err)
}

/// 기록 전체에서 마지막 `custom-title`, 없으면 마지막 `ai-title`.
pub fn read_claude_session_name(home: &HomeEnv, id: &str) -> Option<String> {
    read_claude_session_name_checked(home, id).ok().flatten()
}

fn read_claude_session_name_checked(home: &HomeEnv, id: &str) -> std::io::Result<Option<String>> {
    let Some(file) = find_claude_transcript_checked(home, id)? else {
        return Ok(None);
    };
    let Some(text) = read_if_exists(&file)? else {
        return Ok(None);
    };
    let (mut custom, mut ai) = (None, None);
    for line in text.lines() {
        if !line.contains("\"custom-title\"") && !line.contains("\"ai-title\"") {
            continue;
        }
        let Ok(rec) = serde_json::from_str::<Value>(line) else {
            continue;
        };
        let get = |k| {
            rec.get(k)
                .and_then(Value::as_str)
                .filter(|s| !s.trim().is_empty())
        };
        match rec.get("type").and_then(Value::as_str) {
            Some("custom-title") => custom = get("customTitle").map(str::to_owned).or(custom),
            Some("ai-title") => ai = get("aiTitle").map(str::to_owned).or(ai),
            _ => {}
        }
    }
    Ok(custom.or(ai))
}

/// 꺼진 세션: 기록 끝에 `custom-title` 한 줄. 기록이 없으면 넣을 곳이 없다(거짓).
pub fn append_claude_custom_title(home: &HomeEnv, id: &str, name: &str) -> std::io::Result<bool> {
    let Some(file) = find_claude_transcript(home, id) else {
        return Ok(false);
    };
    use std::io::Write;
    let text = std::fs::read(&file)?;
    let line = json!({"type": "custom-title", "customTitle": name, "sessionId": id}).to_string();
    let sep = if text.is_empty() || text.ends_with(b"\n") {
        ""
    } else {
        "\n"
    };
    let mut f = std::fs::OpenOptions::new().append(true).open(&file)?;
    f.write_all(format!("{sep}{line}\n").as_bytes())?;
    Ok(true)
}

/// 켜진 세션: 그 세션의 메시지 소켓에 rename 요청(소켓이 없으면 거짓 — 기록 파일로 쓴다).
async fn rename_claude_via_socket(home: &HomeEnv, id: &str, name: &str) -> Result<bool, CoreError> {
    let dir = home.claude_dir().join("sessions");
    let Ok(rd) = std::fs::read_dir(&dir) else {
        return Ok(false);
    };
    let files: Vec<String> = rd
        .flatten()
        .map(|e| e.file_name().to_string_lossy().into_owned())
        .collect();
    for f in &files {
        let Some(pid) = f
            .strip_suffix(".json")
            .filter(|p| p.bytes().all(|b| b.is_ascii_digit()))
        else {
            continue;
        };
        let Ok(reg) = std::fs::read(dir.join(f)).map(|b| serde_json::from_slice::<Value>(&b))
        else {
            continue;
        };
        let Ok(reg) = reg else { continue };
        let sock = reg.get("messagingSocketPath").and_then(Value::as_str);
        let alive = pid
            .parse::<i32>()
            .is_ok_and(|p| p > 0 && unsafe { libc::kill(p, 0) } == 0);
        if reg.get("sessionId").and_then(Value::as_str) != Some(id) || sock.is_none() || !alive {
            continue;
        }
        let Some(key) = files
            .iter()
            .find(|k| k.starts_with(&format!("{pid}.")) && k.ends_with(".key"))
        else {
            continue;
        };
        let Some(token) = peer_token(&dir.join(key))? else {
            continue;
        };
        let frames = format!(
            "{}\n{}\n",
            json!({"type": "auth", "token": token}),
            json!({"type": "control", "action": "rename", "name": name})
        );
        let send = async {
            use tokio::io::AsyncWriteExt;
            let mut s = tokio::net::UnixStream::connect(sock.unwrap_or_default()).await?;
            s.write_all(frames.as_bytes()).await?;
            s.shutdown().await
        };
        tokio::time::timeout(Duration::from_secs(5), send)
            .await
            .map_err(|_| CoreError::failed("claude 세션 소켓 응답 없음"))??;
        return Ok(true);
    }
    Ok(false)
}

/// claude 세션 소켓 인증에 보낼 `peerToken`. `.key` 파일은 JSON이고 그 값만 보낸다. JSON이 아니거나 값이 없거나 빈 값이면 없다고
/// 본다(키 파일이 없을 때와 같이 그 세션의 소켓을 쓰지 않는다). 값은 로그나 오류 글에 싣지 않는다.
fn peer_token(path: &Path) -> std::io::Result<Option<String>> {
    let raw = std::fs::read(path)?;
    Ok(serde_json::from_slice::<Value>(&raw).ok().and_then(|v| {
        v.get("peerToken")?
            .as_str()
            .filter(|t| !t.is_empty())
            .map(str::to_owned)
    }))
}

/// 소켓으로 넣은 이름이 기록에 보일 때까지 기다린다(소켓은 답이 없고 기록에 쓰는 것은 조금 뒤다, 3초). 기록이 아직 없으면
/// 확인할 곳이 없어 넣은 것으로 본다. 3초 안에 보이지 않으면 실패다.
async fn confirm_claude_name(home: &HomeEnv, id: &str, name: &str) -> Result<(), CoreError> {
    for _ in 0..15 {
        if find_claude_transcript(home, id).is_none()
            || read_claude_session_name(home, id).as_deref() == Some(name)
        {
            return Ok(());
        }
        tokio::time::sleep(Duration::from_millis(200)).await;
    }
    Err(CoreError::failed(
        "claude 세션 소켓으로 보낸 이름이 3초 안에 기록에 보이지 않았다",
    ))
}

// ─── codex ───

/// `session_index.jsonl`에서 그 스레드의 마지막 `thread_name`.
pub fn read_codex_thread_name(home: &HomeEnv, thread: &str) -> Option<String> {
    read_codex_thread_name_checked(home, thread).ok().flatten()
}

fn read_codex_thread_name_checked(home: &HomeEnv, thread: &str) -> std::io::Result<Option<String>> {
    let Some(text) = read_if_exists(&home.codex_dir().join("session_index.jsonl"))? else {
        return Ok(None);
    };
    let mut name = None;
    for line in text.lines().filter(|l| l.contains(thread)) {
        let Ok(rec) = serde_json::from_str::<Value>(line) else {
            continue;
        };
        if rec.get("id").and_then(Value::as_str) == Some(thread)
            && let Some(n) = rec
                .get("thread_name")
                .and_then(Value::as_str)
                .filter(|s| !s.trim().is_empty())
        {
            name = Some(n.to_owned());
        }
    }
    Ok(name)
}

// ─── agy ───

fn agy_annotation_file(home: &HomeEnv, id: &str) -> Option<PathBuf> {
    if !valid_session_id(id) {
        return None;
    }
    Some(agy_annotation_path(home, id))
}

fn agy_annotation_path(home: &HomeEnv, id: &str) -> PathBuf {
    home.gemini_dir()
        .join("antigravity-cli")
        .join("annotations")
        .join(format!("{id}.pbtxt"))
}

/// protobuf 텍스트 형식 문자열(따옴표·역슬래시·제어 문자만 바꾼다).
pub fn format_agy_title_line(title: &str) -> String {
    let body = title
        .replace('\\', "\\\\")
        .replace('"', "\\\"")
        .replace('\n', "\\n")
        .replace('\r', "\\r")
        .replace('\t', "\\t");
    format!("title:\"{body}\"")
}

/// `title:"…"` 한 줄의 값. 8진·16진 이스케이프는 바이트라 UTF-8로 다시 모은다.
pub fn parse_agy_title(pbtxt: &str) -> Option<String> {
    let re = regex::Regex::new(r#"(?m)^title:\s*"((?:[^"\\]|\\.)*)""#).expect("regex");
    let src = re.captures(pbtxt)?.get(1)?.as_str().as_bytes().to_vec();
    let mut out = vec![];
    let mut i = 0;
    while i < src.len() {
        let c = src[i];
        if c != b'\\' || i + 1 >= src.len() {
            out.push(c);
            i += 1;
            continue;
        }
        let n = src[i + 1];
        let simple = match n {
            b'n' => Some(10),
            b'r' => Some(13),
            b't' => Some(9),
            b'\\' => Some(92),
            b'"' => Some(34),
            b'\'' => Some(39),
            _ => None,
        };
        if let Some(b) = simple {
            out.push(b);
            i += 2;
        } else if (b'0'..=b'7').contains(&n) {
            let mut j = i + 1;
            let mut v: u32 = 0;
            while j < src.len() && j < i + 4 && (b'0'..=b'7').contains(&src[j]) {
                v = v * 8 + u32::from(src[j] - b'0');
                j += 1;
            }
            out.push(v as u8);
            i = j;
        } else if n == b'x' {
            let mut j = i + 2;
            let mut v: u32 = 0;
            while j < src.len() && j < i + 4 && src[j].is_ascii_hexdigit() {
                v = v * 16 + (src[j] as char).to_digit(16).unwrap_or(0);
                j += 1;
            }
            out.push(v as u8);
            i = j;
        } else {
            out.push(n);
            i += 2;
        }
    }
    let t = String::from_utf8_lossy(&out).into_owned();
    (!t.trim().is_empty()).then_some(t)
}

pub fn read_agy_conversation_title(home: &HomeEnv, id: &str) -> Option<String> {
    read_agy_conversation_title_checked(home, id).ok().flatten()
}

fn read_agy_conversation_title_checked(
    home: &HomeEnv,
    id: &str,
) -> std::io::Result<Option<String>> {
    let file = agy_annotation_file(home, id).ok_or_else(|| {
        std::io::Error::new(
            std::io::ErrorKind::InvalidInput,
            format!("agy 대화 id 형식이 아니다: {id:?}"),
        )
    })?;
    Ok(read_if_exists(&file)?.and_then(|t| parse_agy_title(&t)))
}

/// 꺼진 세션: annotations 파일의 `title` 줄만 바꾼다(없으면 맨 앞에 넣는다).
pub fn write_agy_title_file(home: &HomeEnv, id: &str, name: &str) -> std::io::Result<()> {
    let file = agy_annotation_file(home, id).ok_or_else(|| {
        std::io::Error::new(
            std::io::ErrorKind::InvalidInput,
            format!("agy 대화 id 형식이 아니다: {id:?}"),
        )
    })?;
    let text = std::fs::read_to_string(&file).unwrap_or_default();
    let line = format_agy_title_line(name);
    let re = regex::Regex::new(r"(?m)^title:.*$").expect("regex");
    let next = if re.is_match(&text) {
        re.replace(&text, regex::NoExpand(&line)).into_owned()
    } else if text.is_empty() {
        line
    } else {
        format!("{line}\n{text}")
    };
    crate::fsutil::atomic_write_preserving(&file, next.as_bytes())
}

/// 켜진 세션: 그 agy 프로세스가 127.0.0.1에 연 포트 중 평문 HTTP 쪽에 `UpdateConversation`.
async fn update_agy_title_via_server(
    pid: u32,
    token: &str,
    id: &str,
    name: &str,
) -> Result<(), CoreError> {
    let mut cmd = tokio::process::Command::new("lsof");
    cmd.args(["-nP", "-a", "-p", &pid.to_string(), "-iTCP", "-sTCP:LISTEN"]);
    let out = crate::proc::capture(&mut cmd, Duration::from_secs(5)).await?;
    let port_re = regex::Regex::new(r":(\d+) \(LISTEN\)").expect("regex");
    let ports: Vec<u16> = String::from_utf8_lossy(&out.stdout)
        .lines()
        .skip(1)
        .filter_map(|l| port_re.captures(l)?.get(1)?.as_str().parse().ok())
        .collect();
    if ports.is_empty() {
        return Err(CoreError::failed("agy 언어 서버 포트를 찾지 못했다"));
    }
    let client = reqwest::Client::builder()
        .redirect(reqwest::redirect::Policy::none())
        .timeout(Duration::from_secs(5))
        .build()
        .map_err(|e| CoreError::failed(e.to_string()))?;
    for port in ports {
        let r = client
            .post(format!(
                "http://127.0.0.1:{port}/product.v1.ConversationService/UpdateConversation"
            ))
            .header("Connect-Protocol-Version", "1")
            .header("x-antigravity-csrf-token", token)
            .header("Content-Type", "application/json")
            .body(json!({"conversationId": id, "annotations": {"title": name}}).to_string())
            .send()
            .await;
        if r.is_ok_and(|r| r.status().as_u16() == 200) {
            return Ok(());
        }
    }
    Err(CoreError::failed(
        "agy 언어 서버가 이름 바꾸기를 받지 않았다",
    ))
}

// ─── 읽기·넣기 ───

/// claude 하니스 세션 id: `modelSessionId`(`/clear`로 바뀐다), 옛 기록(null)이면 `sessionId`.
fn claude_id(m: &SessionMeta) -> &str {
    m.model_session_id.as_deref().unwrap_or(&m.session_id)
}

/// 하니스가 저장한 이름. 하니스 세션 id를 모르면 읽지 않는다. 읽지 못한 것도 `None`이다(이름 없음과 가르려면
/// `read_name_checked`).
pub fn read_name(home: &HomeEnv, m: &SessionMeta) -> Option<String> {
    read_name_checked(home, m).ok().flatten()
}

/// 하니스가 저장한 이름. `Ok(None)`은 하니스에 이름이 없음을 확인한 것이고, 조회·읽기 실패와 하니스 세션 id를 모름은
/// 오류다.
fn read_name_checked(home: &HomeEnv, m: &SessionMeta) -> std::io::Result<Option<String>> {
    let unknown = || std::io::Error::other("하니스 세션 id를 모른다");
    match m.model {
        None => Err(std::io::Error::other("하니스 세션이 아니다")),
        Some(Harness::Claude) => read_claude_session_name_checked(home, claude_id(m)),
        Some(Harness::Codex) => {
            read_codex_thread_name_checked(home, m.model_session_id.as_deref().ok_or_else(unknown)?)
        }
        Some(h @ (Harness::Opencode | Harness::Hermes)) => {
            Err(std::io::Error::other(format!("{h} 이름은 서버에 묻는다")))
        }
        Some(Harness::Agy) => read_agy_conversation_title_checked(
            home,
            m.model_session_id.as_deref().ok_or_else(unknown)?,
        ),
    }
}

/// 하니스가 저장한 이름. opencode와 hermes는 떠 있는 서버에 묻고, 나머지는 파일에서 읽는다.
async fn harness_title(core: &Core, m: &SessionMeta) -> std::io::Result<Option<String>> {
    let Some(key) = ServerKey::of(m) else {
        return read_name_checked(core.home(), m);
    };
    let other = |text: &str| std::io::Error::other(text.to_owned());
    let id = m
        .model_session_id
        .as_deref()
        .ok_or_else(|| other("하니스 세션 id를 모른다"))?;
    let mut server = key
        .connected(core)
        .await
        .ok_or_else(|| other("하니스 서버가 떠 있지 않다"))?;
    match server.title(id).await {
        Ok(title) => Ok(title),
        // 첫 입력 전이라 아직 만들어지지 않았다.
        Err(e) if e.kind == ErrorKind::NotFound => Ok(None),
        Err(e) => Err(other(&e.message)),
    }
}

/// 하니스에 이름을 넣는다. 넣을 곳이 아직 없으면 거짓(실패가 아니다).
async fn write_name(
    core: &Core,
    hub: &Hub,
    m: &SessionMeta,
    name: &str,
) -> Result<bool, CoreError> {
    let home = core.home();
    let live = hub.get(&m.session_id).filter(|l| !l.is_ended());
    match m.model {
        None => Ok(false),
        Some(Harness::Claude) => {
            let id = claude_id(m);
            if live.is_some() && rename_claude_via_socket(home, id, name).await? {
                confirm_claude_name(home, id, name).await?;
                return Ok(true);
            }
            Ok(append_claude_custom_title(home, id, name)?)
        }
        Some(Harness::Codex) => {
            let Some(thread) = &m.model_session_id else {
                return Ok(false);
            };
            crate::codex_app_server::request(
                core.version(),
                Duration::from_secs(15),
                "thread/name/set",
                json!({"threadId": thread, "name": name}),
            )
            .await?;
            Ok(true)
        }
        Some(Harness::Opencode | Harness::Hermes) => {
            let (Some(key), Some(id)) = (ServerKey::of(m), &m.model_session_id) else {
                return Ok(false);
            };
            let mut server = key.attach(core, hub.locator().as_ref()).await?;
            match server.rename(id, name).await {
                Ok(()) => Ok(true),
                // 첫 입력 전이라 아직 만들어지지 않았다. 첫 턴을 기록할 때 넣는다.
                Err(e) if e.kind == ErrorKind::NotFound => Ok(false),
                Err(e) => Err(e),
            }
        }
        Some(Harness::Agy) => {
            let Some(id) = &m.model_session_id else {
                return Ok(false);
            };
            match live
                .as_ref()
                .and_then(|l| l.agy_csrf_token.clone().map(|t| (l.handle.pid(), t)))
            {
                Some((pid, token)) => update_agy_title_via_server(pid, &token, id, name).await?,
                None => write_agy_title_file(home, id, name)?,
            }
            Ok(true)
        }
    }
}

/// 이름 넣기 실패. 하니스에 넣지 못했는지, 넣지 못했다면 하니스 이름으로 실제로 되돌렸는지를 가른다.
enum FlushError {
    /// 하니스에 넣지 못해 기록을 확인한 하니스 이름으로 되돌렸다.
    Reverted(CoreError),
    /// 하니스에 넣지 못했고 되돌리지 않았다(하니스 이름을 읽지 못했거나 기록을 고치지 못함). 기록의 표시 이름과 넣지 않은
    /// 이름이 그대로라 다음 턴 기록 때 다시 넣는다.
    NotPut(CoreError),
    /// 하니스 쪽 실패가 아니다: 기록을 읽지 못했거나, 넣은 뒤 넣지 않은 이름 표시를 지우지 못했다.
    Other(CoreError),
}

impl From<FlushError> for CoreError {
    fn from(e: FlushError) -> CoreError {
        match e {
            FlushError::Reverted(e) | FlushError::NotPut(e) | FlushError::Other(e) => e,
        }
    }
}

/// 넣지 않은 이름을 넣는다. 넣지 못하면 하니스 이름으로 되돌리고 실패를 돌려준다. 세션 이름 잠금 안에서 부른다.
async fn flush_locked(core: &Core, hub: &Hub, ws: &str, sid: &str) -> Result<(), FlushError> {
    let m = workspace_store::get_session(core.paths(), ws, sid).map_err(FlushError::Other)?;
    let Some(name) = m.pending_harness_title.clone() else {
        return Ok(());
    };
    match write_name(core, hub, &m, &name).await {
        Ok(false) => Ok(()),
        Ok(true) => {
            // 넣었으니 하니스 이름은 이 이름이다. 다시 읽어 맞추는 것은 다음 턴 기록 때 한다. 표시를 못 지우면 다음에 같은
            // 이름을 다시 넣는다.
            let patch = SessionPatch {
                pending_harness_title: Some(None),
                ..Default::default()
            };
            workspace_store::update_session(core, ws, sid, patch)
                .await
                .map_err(|e| {
                    FlushError::Other(
                        CoreError::failed(format!(
                            "하니스에 이름을 넣었지만 기록을 고치지 못했다: {}",
                            e.message
                        ))
                        .with_text("rename.failed", []),
                    )
                })
        }
        Err(e) => {
            // 하니스 이름을 확인했을 때만 되돌린다. 읽지 못했으면 기록(표시 이름·넣지 않은 이름)을 그대로 둔다 — 다음
            // 턴 기록 때 다시 넣는다.
            let harness = match harness_title(core, &m).await {
                Ok(name) => name,
                Err(r) => {
                    return Err(FlushError::NotPut(CoreError::failed(format!(
                        "하니스에 이름을 넣지 못했고 하니스 이름도 읽지 못해 되돌리지 않았다: {}; {r}",
                        e.message
                    )).with_text("rename.failed", [])));
                }
            };
            let patch = SessionPatch {
                pending_harness_title: Some(None),
                title: Some(harness),
                ..Default::default()
            };
            if let Err(r) = workspace_store::update_session(core, ws, sid, patch).await {
                return Err(FlushError::NotPut(
                    CoreError::failed(format!(
                        "하니스에 이름을 넣지 못했고 하니스 이름으로 되돌리지도 못했다: {}; {}",
                        e.message, r.message
                    ))
                    .with_text("rename.failed", []),
                ));
            }
            core.session_meta_changed(ws);
            Err(FlushError::Reverted(
                CoreError::failed(format!("하니스에 이름을 넣지 못했다: {}", e.message))
                    .with_text("rename.failed", []),
            ))
        }
    }
}

/// 미뤄 둔 이름 넣기가 실패했다: 로그를 남기고, 하니스에 넣지 못했으면 그 워크스페이스를 연 화면에 알린다(spec/02 2.5절,
/// spec/03 5.5절). 알림 글은 하니스 이름으로 실제로 되돌렸는지에 따라 다르다. 사용자가 바로 부른 `rename`은 오류로
/// 답하므로 여기를 거치지 않는다.
fn notify_deferred_failure(core: &Core, ws: &str, sid: &str, err: FlushError) {
    let (err, code, message) = match err {
        FlushError::Reverted(e) => {
            let m = format!("하니스에 세션 이름을 넣지 못해 하니스 이름으로 되돌렸다. {e}");
            (e, "rename.reverted", m)
        }
        FlushError::NotPut(e) => {
            let m = format!(
                "하니스에 세션 이름을 넣지 못했다. 표시 이름은 그대로 두고 다음 턴 기록 때 다시 넣는다. {e}"
            );
            (e, "rename.deferred", m)
        }
        FlushError::Other(e) => {
            tracing::warn!(session = sid, "이름 넣기: {e}");
            return;
        }
    };
    tracing::warn!(session = sid, "이름 넣기: {err}");
    let harness = workspace_store::get_session(core.paths(), ws, sid)
        .ok()
        .and_then(|m| m.model);
    core.notify(
        NoticeTarget::WorkspaceHosts(ws.to_owned()),
        NewNotice {
            kind: NoticeKind::RenameFailed,
            harness,
            message,
            text: Text::new(code, []),
            actions: vec![],
        },
    );
}

/// 하니스 세션이 생겼을 때 넣지 않은 이름을 넣는다(실패는 로그와 알림).
pub(crate) async fn flush(core: &Core, hub: &Hub, ws: &str, sid: &str) {
    let lock = hub.names.lock_of(sid);
    let _g = lock.lock().await;
    if let Err(e) = flush_locked(core, hub, ws, sid).await {
        notify_deferred_failure(core, ws, sid, e);
    }
}

/// Ergane에서 이름을 바꾼다: 먼저 적고 하니스에 넣는다. 넣지 못하면 되돌리고 `failed`.
pub(crate) async fn rename(
    core: &Core,
    hub: &Hub,
    ws: &str,
    sid: &str,
    title: &str,
) -> Result<(), CoreError> {
    let lock = hub.names.lock_of(sid);
    let _g = lock.lock().await;
    // 셸 세션은 넣을 하니스가 없어 표시 이름만 바꾼다.
    let harness = workspace_store::get_session(core.paths(), ws, sid)?.model;
    let patch = SessionPatch {
        title: Some(Some(title.to_owned())),
        pending_harness_title: harness.map(|_| Some(title.to_owned())),
        ..Default::default()
    };
    workspace_store::update_session(core, ws, sid, patch).await?;
    core.session_meta_changed(ws);
    Ok(flush_locked(core, hub, ws, sid).await?)
}

struct Service(Arc<Hub>);

impl SessionNames for Service {
    fn refresh(&self, core: Core, ws: String, sid: String) -> BoxFuture<'static, ()> {
        let hub = self.0.clone();
        Box::pin(async move {
            let lock = hub.names.lock_of(&sid);
            let _g = lock.lock().await;
            let Ok(m) = workspace_store::get_session(core.paths(), &ws, &sid) else {
                return;
            };
            if m.pending_harness_title.is_some() {
                if let Err(e) = flush_locked(&core, &hub, &ws, &sid).await {
                    notify_deferred_failure(&core, &ws, &sid, e);
                }
                return;
            }
            let Some(name) = harness_title(&core, &m)
                .await
                .ok()
                .flatten()
                .filter(|n| Some(n) != m.title.as_ref())
            else {
                return;
            };
            let patch = SessionPatch {
                title: Some(Some(name)),
                ..Default::default()
            };
            match workspace_store::update_session(&core, &ws, &sid, patch).await {
                Ok(()) => core.session_meta_changed(&ws),
                Err(e) => tracing::warn!(session = sid, "하니스 이름을 반영하지 못했다: {e}"),
            }
        })
    }
}

pub(crate) fn wire(r: &mut Registry, hub: &Arc<Hub>) {
    r.provide_session_names(Arc::new(Service(hub.clone())));
}

/// 처리기는 `sessions::register`가 공유 상태와 함께 건다.
pub fn register(_r: &mut Registry) {}

#[cfg(test)]
mod tests {
    use super::*;

    // 잡는 결함: agy 제목의 이스케이프(따옴표·개행·8진 바이트로 쓴 한글)를 잘못 읽거나 써서 이름이 깨지거나 파일의 다른
    // 줄을 지운다.
    #[test]
    fn agy_title_roundtrip_and_octal() {
        let home = tempfile::tempdir().unwrap();
        let h = HomeEnv::isolated(home.path());
        let name = "이름 \"따옴\"\n\\끝";
        write_agy_title_file(&h, "g1", name).unwrap();
        assert_eq!(read_agy_conversation_title(&h, "g1").as_deref(), Some(name));
        let f = agy_annotation_path(&h, "g1");
        std::fs::write(&f, "other:1\ntitle:\"old\"\nmore:2\n").unwrap();
        write_agy_title_file(&h, "g1", "새").unwrap();
        assert_eq!(
            std::fs::read_to_string(&f).unwrap(),
            "other:1\ntitle:\"새\"\nmore:2\n"
        );
        assert!(
            write_agy_title_file(&h, "../g1", "x").is_err(),
            "경로 조각이 될 수 없는 id는 쓰지 않는다"
        );
        // agy가 바이트로 쓴 한글(`가` = EA B0 80).
        assert_eq!(
            parse_agy_title("title:\"\\352\\260\\200\\x41\"").as_deref(),
            Some("가A")
        );
    }

    // 잡는 결함: claude가 사용자 이름 뒤에 덧붙인 ai-title로 되돌아가거나, 기록 끝에 개행이 없을 때 이름 줄이 앞 줄에 붙는다.
    #[test]
    fn claude_custom_title_wins_and_append_keeps_lines() {
        let home = tempfile::tempdir().unwrap();
        let h = HomeEnv::isolated(home.path());
        let dir = h.claude_dir().join("projects").join("-p");
        std::fs::create_dir_all(&dir).unwrap();
        let f = dir.join("s1.jsonl");
        std::fs::write(&f, "{\"type\":\"ai-title\",\"aiTitle\":\"auto\"}").unwrap();
        assert!(append_claude_custom_title(&h, "s1", "mine").unwrap());
        std::fs::write(
            &f,
            std::fs::read_to_string(&f).unwrap()
                + "{\"type\":\"ai-title\",\"aiTitle\":\"auto2\"}\n",
        )
        .unwrap();
        assert_eq!(read_claude_session_name(&h, "s1").as_deref(), Some("mine"));
        assert_eq!(std::fs::read_to_string(&f).unwrap().lines().count(), 3);
        assert!(
            !append_claude_custom_title(&h, "none", "x").unwrap(),
            "기록이 없으면 넣을 곳이 없다"
        );
    }

    // 잡는 결함: claude 기록이 든 프로젝트 폴더를 조회하지 못한 것(권한 오류)을 '기록 없음'으로 보아 '하니스 이름 없음'을
    // 확인한 것으로 돌려줘, 이름 넣기 실패 때 표시 이름을 비운다. 반대로 다른 프로젝트 폴더에 기록이 있는데 조회 못 한 폴더
    // 하나 때문에 이름을 읽지 못한다.
    // 기대값 출처: spec/02 2.5절 — 되돌릴 하니스 이름을 확인했을 때만 되돌린다(최종 수정 라운드 3 메인 판정 H1-7).
    #[test]
    fn claude_name_lookup_error_is_not_absence() {
        use std::os::unix::fs::PermissionsExt;
        let home = tempfile::tempdir().unwrap();
        let h = HomeEnv::isolated(home.path());
        let projects = h.claude_dir().join("projects");
        let (locked, open) = (projects.join("-locked"), projects.join("-open"));
        std::fs::create_dir_all(&locked).unwrap();
        std::fs::create_dir_all(&open).unwrap();
        std::fs::write(
            locked.join("s1.jsonl"),
            "{\"type\":\"custom-title\",\"customTitle\":\"이름\"}\n",
        )
        .unwrap();
        std::fs::write(
            open.join("s2.jsonl"),
            "{\"type\":\"custom-title\",\"customTitle\":\"다른 이름\"}\n",
        )
        .unwrap();
        let chmod = |m| std::fs::set_permissions(&locked, std::fs::Permissions::from_mode(m));
        chmod(0o000).unwrap();
        let hidden = read_claude_session_name_checked(&h, "s1");
        let elsewhere = read_claude_session_name_checked(&h, "s2");
        chmod(0o755).unwrap();
        assert!(hidden.is_err(), "조회 오류를 없음으로 봤다: {hidden:?}");
        assert_eq!(elsewhere.unwrap().as_deref(), Some("다른 이름"));
    }

    // 잡는 결함(spec/02 2.5): codex가 `session_index.jsonl`에 같은 스레드의 이름을 여러 번 덧붙일 때 첫 이름을 쓰거나,
    // id가 비슷한 다른 스레드·빈 이름·깨진 줄이 섞인 파일에서 엉뚱한 이름을 읽거나 멈춘다.
    #[test]
    fn codex_thread_name_is_the_last_non_empty_one_for_that_exact_thread() {
        let home = tempfile::tempdir().unwrap();
        let h = HomeEnv::isolated(home.path());
        assert_eq!(read_codex_thread_name(&h, "t1"), None, "파일이 없다");
        let dir = h.codex_dir();
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(
            dir.join("session_index.jsonl"),
            [
                r#"{"id":"t1","thread_name":"처음 이름","updated_at":"a"}"#,
                r#"{"id":"t10","thread_name":"다른 스레드"}"#,
                "not json but mentions t1",
                r#"{"id":"t1","thread_name":"   "}"#,
                r#"{"id":"t1","thread_name":"바뀐 이름"}"#,
                r#"{"id":"t1","other":"이름 칸 없음"}"#,
                "",
            ]
            .join("\n"),
        )
        .unwrap();
        assert_eq!(
            read_codex_thread_name(&h, "t1").as_deref(),
            Some("바뀐 이름")
        );
        assert_eq!(
            read_codex_thread_name(&h, "t10").as_deref(),
            Some("다른 스레드")
        );
        assert_eq!(read_codex_thread_name(&h, "t2"), None);
    }

    // 잡는 결함: 세션 소켓 인증에 `.key` 파일 전체(JSON 문자열)를 보내 claude가 인증을 거절하고 이름 바꾸기가 실패한다. 형식이
    // 틀리거나 `peerToken`이 없거나 빈 값이면 그 세션의 소켓에 연결하지 않는다(키 파일이 없을 때와 같다).
    #[tokio::test]
    async fn claude_socket_rename_authenticates_with_peer_token_only() {
        let root = tempfile::tempdir().unwrap();
        let h = HomeEnv::isolated(root.path());
        let dir = h.claude_dir().join("sessions");
        std::fs::create_dir_all(&dir).unwrap();
        let pid = std::process::id();
        let key = dir.join(format!("{pid}.k1.key"));
        let register = |sock: &Path| {
            std::fs::write(
                dir.join(format!("{pid}.json")),
                json!({"sessionId": "sid1", "messagingSocketPath": sock}).to_string(),
            )
            .unwrap();
        };

        // 정상: JSON의 `peerToken`만 첫 프레임으로 간다.
        let sock = root.path().join("ok.sock");
        register(&sock);
        let listener = tokio::net::UnixListener::bind(&sock).unwrap();
        std::fs::write(
            &key,
            json!({"peerToken": "tok-123", "other": 1}).to_string(),
        )
        .unwrap();
        let recv = tokio::spawn(async move {
            let (mut s, _) = listener.accept().await.unwrap();
            let mut buf = String::new();
            tokio::io::AsyncReadExt::read_to_string(&mut s, &mut buf)
                .await
                .unwrap();
            buf
        });
        assert!(
            rename_claude_via_socket(&h, "sid1", "새 이름")
                .await
                .unwrap(),
            "토큰이 맞으면 보냈다고 답한다"
        );
        let frames = recv.await.unwrap();
        let first: Value = serde_json::from_str(frames.lines().next().unwrap()).unwrap();
        assert_eq!(first, json!({"type": "auth", "token": "tok-123"}));

        // 쓸 수 없는 키면 연결하지 않고 보내지 않았다고 답한다.
        let sock = root.path().join("bad.sock");
        register(&sock);
        let listener = tokio::net::UnixListener::bind(&sock).unwrap();
        for bad in [
            "not json tok-raw",
            r#"{"other": 1}"#,
            r#"{"peerToken": ""}"#,
        ] {
            std::fs::write(&key, bad).unwrap();
            assert!(
                !rename_claude_via_socket(&h, "sid1", "새 이름")
                    .await
                    .unwrap(),
                "쓸 수 없는 키면 보내지 않는다: {bad}"
            );
        }
        let connected = tokio::time::timeout(Duration::from_millis(200), listener.accept()).await;
        assert!(
            connected.is_err(),
            "쓸 수 없는 키로는 소켓에 연결하지 않는다"
        );
    }
}
