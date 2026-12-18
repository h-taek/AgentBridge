//! 모니터 갱신 명령(`monitor watch`, spec/02 6.9절).
//!
//! 명령은 워크스페이스 폴더에서 `/bin/sh -c`로 돌고, 항목 JSON을 표준 출력으로 낸다. 명령은 자기 프로세스 묶음으로 띄우고,
//! 끝나거나 시간을 넘기거나 갱신이 멈출 때 묶음 전체를 끝낸다(명령이 띄운 자식이 남지 않게).
//!
//! 갱신은 그 워크스페이스의 모니터 탭을 연 화면이 하나라도 있는 동안만 돈다(`monitor.open`·`monitor.close`, 탭이 가려져
//! 있어도 열려 있으면 돈다). 워크스페이스마다
//! 감독 작업 하나가 1초마다 `monitors.json`을 읽어 갱신 명령이 있는 항목마다 작업을 하나씩 둔다. 항목 작업은 명령을 돌리고
//! 결과를 넣은 뒤 주기만큼 기다리기를 되풀이한다. 항목이 빠지거나 갱신 명령이 바뀌면 그 작업을 멈춘다. 연 화면이 모두
//! 닫거나 끊기거나 core가 내려가면 감독 작업을 멈추고, 그 안의 항목 작업과 돌던 명령도 함께 멈춘다.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use tokio::io::{AsyncRead, AsyncReadExt};
use tokio::process::Command;
use tokio::task::{AbortHandle, JoinHandle, JoinSet};

use crate::core::{Core, HostId, WeakCore};
use crate::fsutil::now_iso;
use crate::protocol::{MonitorItem, MonitorWatch};

/// 명령 한 번의 시간 상한.
pub const RUN_LIMIT: Duration = Duration::from_secs(30);
/// 주기 상한(초). 하한은 1초.
pub const EVERY_MAX: u32 = 3_600;
/// 명령 길이 상한(UTF-16 단위).
pub const CMD_MAX: usize = 2_000;
/// 표준 출력 상한. 항목 JSON은 이보다 훨씬 작다.
const STDOUT_MAX: usize = 256 * 1024;
/// 실패 문구에 싣는 표준 오류의 끝부분.
const STDERR_TAIL: usize = 400;
/// 감독 작업이 `monitors.json`을 다시 읽는 간격(새로 넣거나 뺀 갱신 명령을 알아챈다).
const SUPERVISE_EVERY: Duration = Duration::from_secs(1);

/// 명령의 프로세스 묶음. 놓일 때 묶음 전체를 끝낸다(정상 종료 뒤 남은 자식, 시간 초과, 갱신 중단 모두).
struct Group(i32);

impl Drop for Group {
    fn drop(&mut self) {
        // SAFETY: 이 묶음은 우리가 띄운 셸이 만든 것이다(process_group(0)이라 묶음 번호 = 셸 pid).
        unsafe { libc::killpg(self.0, libc::SIGKILL) };
    }
}

async fn read_capped(mut pipe: impl AsyncRead + Unpin, max: usize) -> Result<Vec<u8>, String> {
    let mut out = Vec::new();
    let mut buf = [0u8; 8192];
    loop {
        let n = pipe
            .read(&mut buf)
            .await
            .map_err(|e| format!("출력을 읽지 못했다: {e}"))?;
        if n == 0 {
            return Ok(out);
        }
        if out.len() + n > max {
            return Err(format!("출력이 {}KiB를 넘었다", max / 1024));
        }
        out.extend_from_slice(&buf[..n]);
    }
}

fn tail(bytes: &[u8]) -> String {
    let text = String::from_utf8_lossy(bytes);
    let text = text.trim();
    let start = text
        .char_indices()
        .rev()
        .nth(STDERR_TAIL)
        .map(|(i, _)| i)
        .unwrap_or(0);
    text[start..].to_owned()
}

/// 명령을 한 번 돌려 항목을 만든다. 실패하면 무엇이 틀렸는지 적은 문구.
pub async fn run_once(
    cmd: &str,
    cwd: &Path,
    key: &str,
    limit: Duration,
) -> Result<MonitorItem, String> {
    let mut child = Command::new("/bin/sh")
        .arg("-c")
        .arg(cmd)
        .current_dir(cwd)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .process_group(0)
        .kill_on_drop(true)
        .spawn()
        .map_err(|e| format!("명령을 띄우지 못했다: {e}"))?;
    let _group = child.id().map(|pid| Group(pid as i32));
    let stdout = child.stdout.take().expect("piped stdout");
    let stderr = child.stderr.take().expect("piped stderr");
    let run = async {
        let wait = async {
            child
                .wait()
                .await
                .map_err(|e| format!("명령을 기다리지 못했다: {e}"))
        };
        tokio::try_join!(
            wait,
            read_capped(stdout, STDOUT_MAX),
            read_capped(stderr, STDOUT_MAX)
        )
    };
    let (status, out, err) = tokio::time::timeout(limit, run)
        .await
        .map_err(|_| format!("명령이 {}초 안에 끝나지 않았다", limit.as_secs()))??;
    if !status.success() {
        let code = status
            .code()
            .map_or_else(|| "신호".to_owned(), |c| c.to_string());
        let why = tail(&err);
        return Err(if why.is_empty() {
            format!("명령이 {code}로 끝났다")
        } else {
            format!("명령이 {code}로 끝났다: {why}")
        });
    }
    let text = String::from_utf8_lossy(&out);
    super::parse_item(key, text.trim(), &now_iso())
        .map_err(|m| format!("명령 출력이 모니터 항목이 아니다: {m}"))
}

/// 워크스페이스 폴더(명령을 돌릴 곳).
pub fn workspace_folder(core: &Core, ws: &str) -> Option<PathBuf> {
    let doc = crate::workspace_store::read_workspace(core.paths(), ws, &now_iso()).ok()?;
    let path = PathBuf::from(doc.workspace_path()?);
    path.is_dir().then_some(path)
}

/// 항목 하나의 갱신: 돌리고 넣고 주기만큼 기다린다. 항목이 빠지거나 갱신 명령이 바뀌면 끝난다.
async fn watch_item(weak: WeakCore, ws: String, key: String, watch: MonitorWatch) {
    loop {
        let Some(core) = weak.upgrade() else { return };
        let result = match workspace_folder(&core, &ws) {
            Some(cwd) => run_once(&watch.cmd, &cwd, &key, RUN_LIMIT).await,
            None => Err("워크스페이스 폴더를 찾을 수 없다".to_owned()),
        };
        match super::apply_watch(&core, &ws, &key, &watch, result).await {
            Ok(true) => {}
            Ok(false) => return,
            Err(e) => tracing::warn!(ws, key, "모니터 갱신 결과를 넣지 못했다: {e}"),
        }
        drop(core);
        tokio::time::sleep(Duration::from_secs(u64::from(watch.every))).await;
    }
}

/// 워크스페이스 하나의 감독 작업. 갱신 명령이 있는 항목마다 작업을 하나씩 둔다.
async fn supervise(weak: WeakCore, ws: String) {
    let mut set = JoinSet::new();
    let mut running: HashMap<String, (MonitorWatch, AbortHandle)> = HashMap::new();
    loop {
        while set.try_join_next().is_some() {}
        let Some(core) = weak.upgrade() else { return };
        let items = super::list_items(&core, &ws).await.unwrap_or_default();
        drop(core);
        let wanted: HashMap<&str, &MonitorWatch> = items
            .iter()
            .filter_map(|i| i.watch.as_ref().map(|w| (i.key.as_str(), w)))
            .collect();
        running.retain(|key, (w, handle)| {
            let keep = !handle.is_finished() && wanted.get(key.as_str()) == Some(&&*w);
            if !keep {
                handle.abort();
            }
            keep
        });
        for (key, w) in wanted {
            if !running.contains_key(key) {
                let handle = set.spawn(watch_item(
                    weak.clone(),
                    ws.clone(),
                    key.to_owned(),
                    w.clone(),
                ));
                running.insert(key.to_owned(), (w.clone(), handle));
            }
        }
        tokio::time::sleep(SUPERVISE_EVERY).await;
    }
}

/// 모니터 탭을 연 화면과 워크스페이스마다의 감독 작업.
#[derive(Default)]
pub struct Watchers {
    /// 모니터 탭을 연 (화면, 워크스페이스). 한 화면은 워크스페이스마다 모니터 탭이 하나라 같은 짝은 한 번만 센다.
    opens: Vec<(HostId, String)>,
    tasks: HashMap<String, JoinHandle<()>>,
}

pub type Table = Arc<Mutex<Watchers>>;

impl Watchers {
    /// 탭을 연다(이미 열었으면 그대로). 그 워크스페이스의 감독 작업이 없으면 띄운다.
    pub fn open(&mut self, weak: &WeakCore, host: HostId, ws: String) {
        if !self.opens.iter().any(|(h, w)| *h == host && *w == ws) {
            self.opens.push((host, ws.clone()));
        }
        self.tasks
            .entry(ws.clone())
            .or_insert_with(|| tokio::spawn(supervise(weak.clone(), ws)));
    }

    /// 탭을 닫는다. 그 워크스페이스를 연 화면이 남지 않으면 감독 작업을 멈춘다.
    pub fn close(&mut self, host: &str, ws: &str) {
        self.opens.retain(|(h, w)| !(h == host && w == ws));
        self.stop_unwatched();
    }

    /// 끊긴 화면의 탭을 모두 닫는다.
    pub fn detach(&mut self, host: &str) {
        self.opens.retain(|(h, _)| h != host);
        self.stop_unwatched();
    }

    /// 모두 멈춘다(core가 내려갈 때).
    pub fn stop_all(&mut self) {
        self.opens.clear();
        self.stop_unwatched();
    }

    fn stop_unwatched(&mut self) {
        let opens = &self.opens;
        self.tasks.retain(|ws, task| {
            let keep = opens.iter().any(|(_, w)| w == ws);
            if !keep {
                task.abort();
            }
            keep
        });
    }

    /// 감독 작업이 도는 워크스페이스(시험용).
    pub fn running(&self) -> Vec<String> {
        let mut v: Vec<String> = self.tasks.keys().cloned().collect();
        v.sort();
        v
    }
}

/// 갱신 명령을 검사한다.
pub fn validate(cmd: &str, every: u64) -> Result<u32, String> {
    if cmd.trim().is_empty() {
        return Err("--cmd가 비어 있다".into());
    }
    let len = cmd.encode_utf16().count();
    if len > CMD_MAX {
        return Err(format!("--cmd는 {CMD_MAX}자 이하여야 한다 (지금 {len}자)"));
    }
    match u32::try_from(every) {
        Ok(n) if (1..=EVERY_MAX).contains(&n) => Ok(n),
        _ => Err(format!("--every는 1~{EVERY_MAX}초다 (지금 {every})")),
    }
}
