//! Subscription usage, polling, and the compaction quota view.

mod credentials;
mod http;
mod normalize;

#[cfg_attr(windows, path = "win.rs")]
#[cfg_attr(not(windows), path = "mac.rs")]
mod imp;

use std::{
    collections::BTreeMap,
    path::Path,
    pin::Pin,
    sync::{
        Arc, RwLock,
        atomic::{AtomicU64, Ordering},
    },
    time::{Duration, SystemTime, UNIX_EPOCH},
};

use tokio::{
    sync::{Mutex, MutexGuard, watch},
    time::Instant,
};

use crate::{
    codex_app_server,
    contracts::UsageView,
    core::Core,
    env_probe,
    error::{CoreError, ErrorKind},
    harness::Harness,
    paths::HomeEnv,
    proc::{self, QuietError, TimeoutSignal},
    protocol::{ClientKind, Event, Method, UsageResult, methods},
    registry::{BoxFuture, ConnInfo, Ctx, Registry},
    types::{UsageSnapshot, UsageStatus, UsageWindow, UsageWindowId},
};

pub use http::{RefreshInProgress, RefreshOutcome, fetch_one, http_client};
pub use normalize::normalize;

const TTL: Duration = Duration::from_secs(60);
const POLL: Duration = Duration::from_secs(5 * 60);
const REFRESH_LIMIT: Duration = Duration::from_secs(30);

/// Only access credentials used for vendor usage requests. Intentionally has
/// no Debug or serialization implementation.
#[derive(Default)]
pub struct Ticket {
    pub access_token: String,
    pub account_id: Option<String>,
    pub expires_at: Option<u64>,
    pub plan_name: Option<String>,
}

/// Builds a future on the heap. The caller's frame then holds a pointer instead
/// of a slot per call site for the future's full size: in a debug build those
/// slots made one `fetch_one` poll frame about 650 KiB, which overflowed a
/// 2 MiB tokio worker stack once a credential renewal was involved.
fn boxed<T>(make: impl FnOnce() -> T) -> Pin<Box<T>> {
    Box::pin(make())
}

fn now_ms() -> u64 {
    epoch_ms(SystemTime::now())
}

fn epoch_ms(time: SystemTime) -> u64 {
    time.duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_millis() as u64)
}

#[derive(Default)]
struct Slot {
    snapshot: Option<UsageSnapshot>,
    attempted: Option<Instant>,
    generation: u64,
    published: u64,
    inflight: BTreeMap<u64, watch::Receiver<bool>>,
}

enum Reservation {
    Start {
        generation: u64,
        done: watch::Sender<bool>,
        waiting: watch::Receiver<bool>,
    },
    Wait(watch::Receiver<bool>),
    Cached,
}

impl Slot {
    fn reserve(&mut self, now: Instant, force: bool) -> Reservation {
        if !force {
            if let Some((_, inflight)) = self.inflight.last_key_value() {
                return Reservation::Wait(inflight.clone());
            }
            if self
                .attempted
                .is_some_and(|at| now.duration_since(at) < TTL)
            {
                return Reservation::Cached;
            }
        }
        let (done, waiting) = watch::channel(false);
        self.generation += 1;
        self.attempted = Some(now);
        self.inflight.insert(self.generation, waiting.clone());
        Reservation::Start {
            generation: self.generation,
            done,
            waiting,
        }
    }

    fn complete(
        &mut self,
        generation: u64,
        result: Result<Option<UsageSnapshot>, RefreshInProgress>,
    ) -> bool {
        self.inflight.remove(&generation);
        let Ok(snapshot) = result else { return false };
        if generation <= self.published {
            return false;
        }
        self.published = generation;
        let changed = self.snapshot != snapshot;
        self.snapshot = snapshot;
        changed
    }
}

#[derive(Default)]
struct Renewal {
    completed: AtomicU64,
    running: Mutex<()>,
}

impl Renewal {
    fn epoch(&self) -> u64 {
        self.completed.load(Ordering::Acquire)
    }

    // A renewal can replace the credential file. Read under the same lane so
    // a forced lookup cannot publish an absence seen midway through that write.
    async fn read<T>(&self, read: impl Future<Output = T>) -> T {
        let _guard = self.running.lock().await;
        read.await
    }

    /// 줄을 잡은 뒤에도 `due`면 갱신하고, 줄을 쥔 채 돌려준다.
    async fn hold(
        &self,
        due: impl Fn() -> bool,
        run: impl Future<Output = ()>,
    ) -> MutexGuard<'_, ()> {
        let guard = self.running.lock().await;
        if due() {
            run.await;
            self.completed.fetch_add(1, Ordering::Release);
        }
        guard
    }

    async fn complete_since(&self, observed: u64, run: impl Future<Output = ()>) {
        let _guard = self.running.lock().await;
        if self.epoch() == observed {
            run.await;
            self.completed.fetch_add(1, Ordering::Release);
        }
    }
}

#[derive(Default)]
struct Store {
    slots: [RwLock<Slot>; 3],
    renewing: [Renewal; 3],
    client: std::sync::OnceLock<Option<reqwest::Client>>,
    poll: std::sync::Mutex<Option<tokio::task::AbortHandle>>,
}

/// 사용량을 조회하는 하니스. opencode와 hermes는 조회하지 않는다(spec/02 5절).
pub const HARNESSES: [Harness; 3] = [Harness::Claude, Harness::Codex, Harness::Agy];

fn index(cli: Harness) -> usize {
    HARNESSES
        .iter()
        .position(|h| *h == cli)
        .expect("사용량을 조회하는 하니스")
}

impl UsageView for Store {
    fn is_exhausted(&self, harness: Harness, now: SystemTime) -> bool {
        if !HARNESSES.contains(&harness) {
            return false;
        }
        let slot = self.slots[index(harness)].read().expect("usage");
        slot.snapshot.as_ref().is_some_and(|snap| {
            snap.status == UsageStatus::Ok
                && snap.windows.iter().any(|w| {
                    w.used_percent >= 100.0 && w.resets_at.is_none_or(|reset| reset > epoch_ms(now))
                })
        })
    }

    fn codex_login<'a>(
        &'a self,
        version: &'a str,
        codex_home: &'a Path,
        expiring: &'a (dyn Fn() -> bool + Send + Sync),
        command: BoxFuture<'a, Result<tokio::process::Command, CoreError>>,
    ) -> BoxFuture<'a, Option<MutexGuard<'a, ()>>> {
        let renewal = &self.renewing[index(Harness::Codex)];
        let launch = launch_renewal(Harness::Codex, codex_home, version, REFRESH_LIMIT, command);
        Box::pin(async move { Some(renewal.hold(expiring, launch).await) })
    }
}

/// `codex_home`은 만료를 확인하는 codex 홈이다. `command`의 로그인 셸 환경은 `CODEX_HOME`이 다를 수 있어 그 홈을 준다.
async fn launch_renewal(
    cli: Harness,
    codex_home: &Path,
    version: &str,
    limit: Duration,
    command: impl Future<Output = Result<tokio::process::Command, CoreError>>,
) {
    let result = async {
        let mut command = command.await.map_err(|err| match err.kind {
            ErrorKind::NotFound => "executable_not_found",
            _ => "process_failed",
        })?;
        let result = match cli {
            Harness::Claude => {
                command.args([
                    "-p",
                    "/usage",
                    "--output-format",
                    "json",
                    "--tools",
                    "",
                    "--no-session-persistence",
                    "--strict-mcp-config",
                    "--mcp-config",
                    r#"{"mcpServers":{}}"#,
                ]);
                proc::run_quiet_classified(&mut command, None, limit, TimeoutSignal::Kill).await
            }
            Harness::Agy => {
                command.args(["--print", "/usage", "--print-timeout", "25s"]);
                proc::run_quiet_classified(&mut command, None, limit, TimeoutSignal::Kill).await
            }
            Harness::Codex => {
                command.env("CODEX_HOME", codex_home);
                codex_app_server::refresh_command(&mut command, version, limit).await
            }
            Harness::Opencode | Harness::Hermes => unreachable!("사용량을 조회하지 않는다"),
        };
        result.map_err(|err| match err {
            QuietError::Spawn(err) if err.kind() == std::io::ErrorKind::NotFound => {
                "executable_not_found"
            }
            QuietError::TimedOut(_) => "timeout",
            QuietError::Spawn(_) | QuietError::Failed(_) => "process_failed",
        })
    }
    .await;
    if let Err(reason) = result {
        tracing::warn!(harness = %cli, reason, "사용량 토큰 갱신 실패");
    }
}

/// 이 환경 변수가 `off`인 core는 사용량을 조회하지 않는다. 시험이 쓴다: 임시 HOME의 core도 키체인은 사용자의 것을 읽어 실제
/// 계정으로 조회하고, 토큰이 만료됐으면 실제 하니스를 띄운다.
pub const LOOKUP_ENV: &str = "ERGANE_USAGE_LOOKUP";

/// Whether the credential that usage lookups read exists. Local read only, no network request.
pub async fn has_credentials(harness: Harness, home: &HomeEnv) -> bool {
    credentials::read(harness, home).await.is_some()
}

/// One vendor lookup: read the credential, request, and renew it at most once.
async fn lookup_one<R: Future<Output = ()>>(
    cli: Harness,
    renewal: &Renewal,
    home: &HomeEnv,
    request: impl Fn(&Ticket) -> reqwest::RequestBuilder,
    launch: impl FnOnce() -> R,
) -> Result<Option<UsageSnapshot>, RefreshInProgress> {
    let observed = renewal.epoch();
    fetch_one(
        cli,
        || renewal.read(credentials::read(cli, home)),
        || async {
            renewal.complete_since(observed, boxed(launch)).await;
            RefreshOutcome::Finished
        },
        request,
    )
    .await
}

impl Store {
    fn get(&self) -> UsageResult {
        UsageResult {
            snapshots: self
                .slots
                .iter()
                .filter_map(|slot| slot.read().expect("usage").snapshot.clone())
                .map(normalize::for_display)
                .collect(),
        }
    }

    async fn launch_renewal(core: &Core, cli: Harness) {
        if core.readonly_reason().is_some() || core.is_closing() {
            return;
        }
        launch_renewal(
            cli,
            &core.home().codex_dir(),
            core.version(),
            REFRESH_LIMIT,
            boxed(|| env_probe::command(cli)),
        )
        .await;
    }

    fn schedule(
        self: &Arc<Self>,
        core: &Core,
        cli: Harness,
        force: bool,
    ) -> Option<watch::Receiver<bool>> {
        let (generation, done, waiting) = match self.slots[index(cli)]
            .write()
            .expect("usage")
            .reserve(Instant::now(), force)
        {
            Reservation::Start {
                generation,
                done,
                waiting,
            } => (generation, done, waiting),
            Reservation::Wait(waiting) => return Some(waiting),
            Reservation::Cached => return None,
        };
        let core = core.clone();
        let store = self.clone();
        tokio::spawn(async move {
            let lookup = async {
                match store.client.get_or_init(|| http_client().ok()) {
                    Some(client) => {
                        let base = core.process_env().get("CLOUD_CODE_URL").map(String::as_str);
                        lookup_one(
                            cli,
                            &store.renewing[index(cli)],
                            core.home(),
                            |ticket| http::request(client, cli, base, ticket),
                            || Self::launch_renewal(&core, cli),
                        )
                        .await
                    }
                    None => Ok(None),
                }
            };
            let result = tokio::select! {
                result = lookup => result,
                _ = core.wait_stopped() => Err(RefreshInProgress),
            };
            let changed = store.slots[index(cli)]
                .write()
                .expect("usage")
                .complete(generation, result);
            if changed {
                core.emit_all(Event::UsageChanged);
            }
            done.send_replace(true);
        });
        Some(waiting)
    }

    async fn refresh(self: &Arc<Self>, core: &Core, force: bool) -> UsageResult {
        if core
            .process_env()
            .get(LOOKUP_ENV)
            .is_some_and(|v| v == "off")
        {
            return self.get();
        }
        let waiters: Vec<_> = HARNESSES
            .into_iter()
            .filter_map(|cli| self.schedule(core, cli, force))
            .collect();
        for mut waiting in waiters {
            let _ = waiting.wait_for(|done| *done).await;
        }
        self.get()
    }
}

pub fn register(r: &mut Registry) {
    let store = Arc::new(Store::default());
    r.provide_usage_view(store.clone());
    let get = store.clone();
    r.handle::<methods::UsageGet, _, _>(move |_, _| {
        let data = get.get();
        async move { Ok(data) }
    });
    let refresh = store.clone();
    r.handle::<methods::UsageRefresh, _, _>(move |ctx, _| {
        let refresh = refresh.clone();
        async move {
            Ok(refresh
                .refresh(&ctx.core, ctx.conn.conn_id != INTERNAL_CONN_ID)
                .await)
        }
    });
    let poll_store = store.clone();
    r.on_startup(move |core| {
        let store = poll_store.clone();
        async move {
            let weak = core.downgrade();
            let polling = store.clone();
            let task = tokio::spawn(async move {
                let mut interval = tokio::time::interval(POLL);
                interval.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
                loop {
                    interval.tick().await;
                    let Some(core) = weak.upgrade() else { break };
                    if core.is_closing() {
                        break;
                    }
                    tokio::select! {
                        _ = polling.refresh(&core, false) => {}
                        _ = core.wait_stopped() => break,
                    }
                }
            });
            *store.poll.lock().expect("usage poll") = Some(task.abort_handle());
            Ok(())
        }
    });
    r.on_shutdown(move |_, _| {
        let task = store.poll.lock().expect("usage poll").take();
        async move {
            if let Some(task) = task {
                task.abort()
            }
        }
    });
}

// Model-table and CLI consumers use the same handlers and per-core store.
const INTERNAL_CONN_ID: u64 = 0;

async fn read_registered<M>(core: &Core) -> Option<UsageResult>
where
    M: Method<Result = UsageResult>,
{
    let handler = core.0.handlers.requests.get(M::NAME)?;
    let ctx = Ctx::new(
        core.clone(),
        ConnInfo {
            conn_id: INTERNAL_CONN_ID,
            kind: ClientKind::Host,
            host_id: None,
            app: None,
            app_version: None,
            session: None,
        },
        None,
    );
    let result = (handler.f)(ctx, serde_json::json!({})).await.ok()?;
    serde_json::from_value(result).ok()
}

pub(crate) async fn for_model_table(core: &Core) -> UsageResult {
    if let Ok(Some(usage)) = tokio::time::timeout(
        Duration::from_secs(3),
        read_registered::<methods::UsageRefresh>(core),
    )
    .await
    {
        return usage;
    }
    read_registered::<methods::UsageGet>(core)
        .await
        .unwrap_or(UsageResult {
            snapshots: Vec::new(),
        })
}

/// Remaining capacity as an unrounded percentage for meters and tables.
pub fn remaining_percent(window: &UsageWindow) -> f64 {
    (100.0 - window.used_percent).clamp(0.0, 100.0)
}

#[derive(Debug, PartialEq)]
pub struct RemainingUsage {
    pub session: Option<f64>,
    pub weekly: Option<f64>,
    pub resets_in_ms: Option<u64>,
}

impl RemainingUsage {
    pub fn displayed_percent(&self) -> Option<f64> {
        self.session.or(self.weekly)
    }

    pub fn is_low(&self) -> bool {
        self.displayed_percent()
            .is_some_and(|percent| percent < 15.0)
    }
}

/// Uses the session window when present, otherwise the weekly window.
pub fn remaining_usage(snapshot: &UsageSnapshot, now_ms: u64) -> RemainingUsage {
    let window = |id| {
        (snapshot.status == UsageStatus::Ok)
            .then(|| snapshot.windows.iter().find(|w| w.id == id))
            .flatten()
    };
    let session = window(UsageWindowId::Session);
    let weekly = window(UsageWindowId::Weekly);
    RemainingUsage {
        session: session.map(remaining_percent),
        weekly: weekly.map(remaining_percent),
        resets_in_ms: session
            .or(weekly)
            .and_then(|w| w.resets_at)
            .map(|reset| reset.saturating_sub(now_ms)),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::types::{UsageGroup, UsageGroupId, UsageWindow, UsageWindowId};

    #[tokio::test]
    async fn renewal_failures_log_harness_and_fixed_reason_without_secrets() {
        use std::{future::ready, io::Write, sync::Mutex};

        #[derive(Clone)]
        struct Log(Arc<Mutex<Vec<u8>>>);
        impl Write for Log {
            fn write(&mut self, bytes: &[u8]) -> std::io::Result<usize> {
                self.0.lock().unwrap().write(bytes)
            }

            fn flush(&mut self) -> std::io::Result<()> {
                Ok(())
            }
        }

        let bytes = Arc::new(Mutex::new(Vec::new()));
        let log = Log(bytes.clone());
        let subscriber = tracing_subscriber::fmt()
            .without_time()
            .with_ansi(false)
            .with_writer(move || log.clone())
            .finish();
        let _scope = tracing::subscriber::set_default(subscriber);
        let limit = Duration::from_secs(5);

        let codex_home = Path::new("/nonexistent");
        launch_renewal(
            Harness::Claude,
            codex_home,
            "test",
            limit,
            ready(Err(crate::error::CoreError::not_found(
                "fixture-private-path",
            ))),
        )
        .await;
        let mut exits = tokio::process::Command::new("/bin/sh");
        exits.args(["-c", "printf fixture-private-output >&2; exit 9"]);
        launch_renewal(Harness::Agy, codex_home, "test", limit, ready(Ok(exits))).await;
        let mut stalls = tokio::process::Command::new("/bin/sh");
        stalls.args(["-c", "exec /bin/sleep 3"]);
        launch_renewal(
            Harness::Codex,
            codex_home,
            "test",
            Duration::from_millis(100),
            ready(Ok(stalls)),
        )
        .await;

        let logged = String::from_utf8(bytes.lock().unwrap().clone()).unwrap();
        for (harness, reason) in [
            ("claude", "executable_not_found"),
            ("agy", "process_failed"),
            ("codex", "timeout"),
        ] {
            assert!(
                logged.lines().any(|line| {
                    line.contains(&format!("harness={harness}")) && line.contains(reason)
                }),
                "missing {harness}/{reason}: {logged}"
            );
        }
        assert!(!logged.contains("fixture-private"), "{logged}");
    }

    /// Debug builds give `fetch_one` a poll frame of hundreds of KiB, and a
    /// tokio worker has 2 MiB. The lookup must fit in half of that on a worker
    /// thread; an overflow aborts the process, so it runs in a child.
    #[test]
    fn lookup_with_credential_renewal_fits_in_half_a_default_worker_stack() {
        const NAME: &str =
            "usage::tests::lookup_with_credential_renewal_fits_in_half_a_default_worker_stack";
        const CHILD: &str = "ERGANE_USAGE_STACK_CHILD";
        if std::env::var_os(CHILD).is_none() {
            let out = std::process::Command::new(std::env::current_exe().unwrap())
                .args(["--exact", NAME, "--test-threads=1"])
                .env(CHILD, "1")
                .output()
                .unwrap();
            assert!(
                out.status.success(),
                "{:?}\n{}",
                out.status,
                String::from_utf8_lossy(&out.stderr)
            );
            return;
        }
        let home = tempfile::tempdir().unwrap();
        std::fs::create_dir_all(home.path().join(".codex")).unwrap();
        std::fs::write(
            home.path().join(".codex/auth.json"),
            r#"{"tokens":{"access_token":"fixture"}}"#,
        )
        .unwrap();
        let home = HomeEnv {
            home: home.path().to_owned(),
            codex_home: None,
            claude_config_dir: None,
        };
        let runtime = tokio::runtime::Builder::new_multi_thread()
            .worker_threads(2)
            .thread_stack_size(1024 * 1024)
            .enable_all()
            .build()
            .unwrap();
        let (snapshot, renewals) = runtime.block_on(async {
            let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
            let url = format!("http://{}", listener.local_addr().unwrap());
            tokio::spawn(async move {
                use tokio::io::{AsyncReadExt, AsyncWriteExt};
                loop {
                    let (mut conn, _) = listener.accept().await.unwrap();
                    let _ = conn.read(&mut [0; 1024]).await;
                    let _ = conn
                        .write_all(b"HTTP/1.1 401 Unauthorized\r\nConnection: close\r\n\r\n")
                        .await;
                }
            });
            let renewals = Arc::new(AtomicU64::new(0));
            let counted = renewals.clone();
            let snapshot = tokio::spawn(async move {
                let client = http_client().unwrap();
                let renewal = Renewal::default();
                lookup_one(
                    Harness::Codex,
                    &renewal,
                    &home,
                    |_| client.get(&url),
                    || async {
                        // Same shape as the real renewal: the login-shell probe
                        // future is about 17 KiB.
                        let codex_home = home.codex_dir();
                        launch_renewal(Harness::Codex, &codex_home, "test", REFRESH_LIMIT, async {
                            let pad = [0u8; 17_000];
                            tokio::task::yield_now().await;
                            std::hint::black_box(&pad);
                            Ok(tokio::process::Command::new("/usr/bin/true"))
                        })
                        .await;
                        counted.fetch_add(1, Ordering::SeqCst);
                    },
                )
                .await
            })
            .await
            .unwrap();
            (snapshot, renewals.load(Ordering::SeqCst))
        });
        assert_eq!(renewals, 1);
        assert_eq!(
            snapshot.unwrap().unwrap().status,
            UsageStatus::Unauthenticated
        );
    }

    #[test]
    fn normalizes_typescript_golden() {
        let cases: serde_json::Value =
            serde_json::from_str(include_str!("../../tests/golden/usage/normalize.json")).unwrap();
        for case in cases.as_array().unwrap() {
            let cli: Harness = serde_json::from_value(case["expected"]["cli"].clone()).unwrap();
            let actual = normalize(
                cli,
                &case["input"],
                case["expected"]["fetchedAt"].as_u64().unwrap(),
            );
            assert_eq!(
                normalize::for_display(actual),
                serde_json::from_value(case["expected"].clone()).unwrap(),
                "{}",
                case["name"]
            );
        }
    }

    #[test]
    fn cache_joins_inflight_honors_ttl_and_rejects_superseded_results() {
        let now = Instant::now();
        let mut slot = Slot::default();
        let Reservation::Start {
            generation: old, ..
        } = slot.reserve(now, false)
        else {
            panic!("first lookup must start");
        };
        assert!(matches!(slot.reserve(now, false), Reservation::Wait(_)));
        let Reservation::Start {
            generation: latest, ..
        } = slot.reserve(now, true)
        else {
            panic!("manual refresh must bypass TTL");
        };
        let make = |fetched_at| {
            normalize(
                Harness::Claude,
                &serde_json::json!({"five_hour":{"utilization":12}}),
                fetched_at,
            )
        };
        assert!(slot.complete(latest, Ok(Some(make(2)))));
        assert!(!slot.complete(old, Ok(Some(make(1)))));
        assert_eq!(slot.snapshot.as_ref().unwrap().fetched_at, 2);
        assert!(matches!(
            slot.reserve(now + TTL - Duration::from_millis(1), false),
            Reservation::Cached
        ));
        assert!(matches!(
            slot.reserve(now + TTL, false),
            Reservation::Start { .. }
        ));
    }

    #[test]
    fn remaining_usage_prefers_session_and_warns_below_fifteen_percent() {
        let mut snap = normalize(
            Harness::Codex,
            &serde_json::json!({"rate_limit":{
                "primary_window":{"used_percent":85,"reset_at":1},
                "secondary_window":{"used_percent":86,"reset_at":2},
            }}),
            0,
        );
        let view = remaining_usage(&snap, 1001);
        assert_eq!(view.displayed_percent(), Some(15.0));
        assert_eq!(view.resets_in_ms, Some(0));
        assert!(!view.is_low());
        snap.windows.remove(0);
        let view = remaining_usage(&snap, 1001);
        assert_eq!(view.displayed_percent(), Some(14.0));
        assert_eq!(view.resets_in_ms, Some(999));
        assert!(view.is_low());
    }

    #[tokio::test]
    async fn overlapping_lookups_share_one_credential_renewal() {
        use std::{future::poll_fn, pin::pin, sync::atomic::AtomicBool, task::Poll};
        use tokio::sync::oneshot;

        let store = Store::default();
        let renewal = &store.renewing[index(Harness::Codex)];
        let observed = renewal.epoch();
        let refreshed = AtomicBool::new(false);
        let (entered, wait_for_entry) = oneshot::channel();
        let (release, wait_for_release) = oneshot::channel();
        tokio::join!(
            renewal.complete_since(observed, async {
                entered.send(()).unwrap();
                wait_for_release.await.unwrap();
                refreshed.store(true, Ordering::SeqCst);
            }),
            async {
                wait_for_entry.await.unwrap();
                // 요약의 갱신도 같은 줄에 선다. 이미 갱신됐으면 띄우지 않는다.
                let mut summary = pin!(async {
                    let due = || !refreshed.load(Ordering::SeqCst);
                    let command =
                        Box::pin(async { panic!("요약은 갱신을 또 띄우지 않는다") });
                    let codex_home = Path::new("/nonexistent");
                    store.codex_login("test", codex_home, &due, command).await;
                });
                assert!(poll_fn(|cx| Poll::Ready(summary.as_mut().poll(cx).is_pending())).await);
                let mut joined = pin!(async {
                    assert!(
                        renewal
                            .read(async { refreshed.load(Ordering::SeqCst) })
                            .await
                    );
                    renewal
                        .complete_since(observed, async {
                            panic!("the overlapping lookup must reuse the completed renewal");
                        })
                        .await;
                });
                assert!(poll_fn(|cx| Poll::Ready(joined.as_mut().poll(cx).is_pending())).await);
                release.send(()).unwrap();
                summary.await;
                joined.await;
                assert!(refreshed.load(Ordering::SeqCst));
            }
        );

        // 요약이 갱신했으면 그 전에 시작한 조회는 갱신을 다시 띄우지 않는다.
        let observed = renewal.epoch();
        let command = Box::pin(async { Err(CoreError::failed("시험")) });
        let codex_home = Path::new("/nonexistent");
        drop(
            store
                .codex_login("test", codex_home, &|| true, command)
                .await,
        );
        renewal
            .complete_since(observed, async {
                panic!("the lookup must reuse the summary's renewal");
            })
            .await;
    }

    #[test]
    fn skipped_forced_lookup_cannot_discard_the_overlapping_valid_result() {
        let mut slot = Slot::default();
        let now = Instant::now();
        let Reservation::Start {
            generation: refreshing,
            ..
        } = slot.reserve(now, false)
        else {
            panic!("initial lookup must start");
        };
        let Reservation::Start {
            generation: forced, ..
        } = slot.reserve(now, true)
        else {
            panic!("forced lookup must start");
        };
        assert!(!slot.complete(forced, Err(RefreshInProgress)));
        let result = normalize(
            Harness::Claude,
            &serde_json::json!({"five_hour":{"utilization":12}}),
            42,
        );
        assert!(slot.complete(refreshing, Ok(Some(result))));
        assert_eq!(slot.snapshot.unwrap().fetched_at, 42);
    }

    #[test]
    fn normalized_usage_below_one_hundred_does_not_exhaust_the_harness() {
        let store = Store::default();
        let cli = Harness::Claude;
        for (used, exhausted) in [(99.96, false), (100.0, true)] {
            let raw = serde_json::json!({"five_hour":{"utilization":used}});
            store.slots[index(cli)].write().unwrap().snapshot = Some(normalize(cli, &raw, 0));
            assert_eq!(store.get().snapshots[0].windows[0].used_percent, 100.0);
            assert_eq!(store.is_exhausted(cli, UNIX_EPOCH), exhausted, "{used}%");
        }
    }

    #[test]
    fn exhaustion_uses_active_windows_only() {
        let store = Store::default();
        let cli = Harness::Agy;
        let now = UNIX_EPOCH + Duration::from_millis(1000);
        assert!(!store.is_exhausted(cli, now));

        let window = UsageWindow {
            id: UsageWindowId::Weekly,
            used_percent: 100.0,
            resets_at: Some(1001),
        };
        let mut snap = UsageSnapshot {
            cli,
            plan_name: None,
            windows: vec![window.clone()],
            fetched_at: 500,
            status: UsageStatus::Ok,
            groups: Some(vec![UsageGroup {
                id: UsageGroupId::ThirdParty,
                windows: vec![window],
            }]),
        };
        for (used, reset, status, expected) in [
            (99.9, Some(1001), UsageStatus::Ok, false),
            (100.0, Some(1001), UsageStatus::Ok, true),
            (100.0, Some(1000), UsageStatus::Ok, false),
            (100.0, Some(999), UsageStatus::Ok, false),
            (100.0, None, UsageStatus::Ok, true),
            (100.0, None, UsageStatus::Unavailable, false),
        ] {
            snap.windows[0].used_percent = used;
            snap.windows[0].resets_at = reset;
            snap.status = status;
            store.slots[index(cli)].write().unwrap().snapshot = Some(snap.clone());
            assert_eq!(
                store.is_exhausted(cli, now),
                expected,
                "{used} {reset:?} {status:?}"
            );
        }
    }
}
